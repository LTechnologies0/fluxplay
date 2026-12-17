//! Several ranged connections filling one preallocated `.part`.
//!
//! The missing bytes are a list of spans. A connection owns one span at a
//! time and writes at its offset (positional writes, no shared cursor); an
//! idle connection takes an unowned span, or splits the largest owned one in
//! two — the owner simply stops at the new end. Spans are capped at
//! [`Tuning::max_span`] so connection slots rotate between concurrent
//! downloads of the same account.
//!
//! Every connection holds one of the account's slots ([`Account`]); the file
//! keeps connections waiting for more, which is what lets the account try
//! one more slot. All of them talk to one pinned server at a time, sharing
//! its stream token: each server of the account would be one more stream.
//! The pin only moves once that server has drained and failed.
//!
//! Busy CDN nodes throttle each request to about 1 MB/s after a first burst
//! at full speed, while a new request starts at full speed again: a
//! connection that falls well below its own best speed reopens at the same
//! position, keeping its span and slot.
//!
//! Progress reaches the sidecar only after `sync_data`: the holes are
//! snapshotted, the file synced, then the sidecar replaced atomically. A crash
//! can lose recent progress (re-downloaded), never mark unwritten bytes done.

use std::sync::atomic::{AtomicUsize, Ordering};

use tokio::task::JoinSet;

use super::*;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Tuning {
    /// Remaining bytes below this stay on one connection.
    pub segmented_min: u64,
    /// Never split a span into pieces smaller than this.
    pub min_split: u64,
    /// Longest span one connection takes before giving its slot back.
    pub max_span: u64,
    /// How often synced progress is written to the sidecar.
    pub checkpoint: Duration,
    /// First wait before reusing a server that failed.
    pub server_backoff: Duration,
    /// How often the account settles a trial slot or tries one more.
    pub probe_every: Duration,
    /// A connection's speed is measured over this long…
    pub recycle_window: Duration,
    /// …and once it is at least this old, a clear drop reopens it.
    pub recycle_age: Duration,
}

impl Tuning {
    pub const DEFAULT: Self = Self {
        segmented_min: 32 * 1024 * 1024,
        min_split: 8 * 1024 * 1024,
        max_span: 256 * 1024 * 1024,
        checkpoint: Duration::from_secs(5),
        server_backoff: Duration::from_secs(3),
        probe_every: Duration::from_secs(8),
        recycle_window: Duration::from_secs(2),
        recycle_age: Duration::from_secs(4),
    };
}

/// The sequential attempt's `206` answer, handed over as the first connection.
pub(crate) struct FirstResponse {
    pub resp: reqwest::Response,
    pub url_idx: usize,
    pub slot: Slot,
    pub pos: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Span {
    id: u64,
    pos: u64,
    end: u64,
    owned: bool,
}

/// Missing byte ranges and who is fetching them.
#[derive(Debug, Default)]
struct Work {
    spans: Vec<Span>,
    next_id: u64,
}

impl Work {
    fn new(holes: &[(u64, u64)]) -> Self {
        let mut w = Work::default();
        for &(pos, end) in holes.iter().filter(|(s, e)| s < e) {
            w.push(pos, end, false);
        }
        w
    }

    fn push(&mut self, pos: u64, end: u64, owned: bool) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.spans.push(Span {
            id,
            pos,
            end,
            owned,
        });
        id
    }

    /// Claim work: the first unowned span (its head, at most `max_span`), or
    /// the back half of the largest owned span.
    fn take(&mut self, t: &Tuning) -> Option<(u64, u64, u64)> {
        if let Some(i) = self
            .spans
            .iter()
            .enumerate()
            .filter(|(_, s)| !s.owned)
            .min_by_key(|(_, s)| s.pos)
            .map(|(i, _)| i)
        {
            let s = self.spans[i];
            let cut = s.pos.saturating_add(t.max_span);
            if cut < s.end {
                self.spans[i].end = cut;
                self.push(cut, s.end, false);
            }
            self.spans[i].owned = true;
            let s = self.spans[i];
            return Some((s.id, s.pos, s.end));
        }
        let i = self
            .spans
            .iter()
            .enumerate()
            .max_by_key(|(_, s)| s.end - s.pos)
            .map(|(i, _)| i)?;
        let s = self.spans[i];
        let left = s.end - s.pos;
        if left < 2 * t.min_split {
            return None;
        }
        let mid = s.pos + left / 2;
        self.spans[i].end = mid;
        let id = self.push(mid, s.end, true);
        Some((id, mid, s.end))
    }

    /// Whether a new connection would find something to do.
    fn has_work(&self, t: &Tuning) -> bool {
        self.spans
            .iter()
            .any(|s| !s.owned || s.end - s.pos >= 2 * t.min_split)
    }

    /// How many of `len` bytes at the span's position still belong to it.
    fn clamp(&self, id: u64, len: u64) -> u64 {
        self.spans
            .iter()
            .find(|s| s.id == id)
            .map_or(0, |s| len.min(s.end - s.pos))
    }

    /// `len` bytes of span `id` are written; `true` once the span is complete.
    fn commit(&mut self, id: u64, len: u64) -> bool {
        let Some(i) = self.spans.iter().position(|s| s.id == id) else {
            return true;
        };
        let s = &mut self.spans[i];
        s.pos = (s.pos + len).min(s.end);
        if s.pos >= s.end {
            self.spans.remove(i);
            return true;
        }
        false
    }

    /// Give span `id` back (its connection failed).
    fn release(&mut self, id: u64) {
        if let Some(s) = self.spans.iter_mut().find(|s| s.id == id) {
            s.owned = false;
        }
    }

    fn holes_of(&self, id: u64) -> Option<(u64, u64)> {
        self.spans
            .iter()
            .find(|s| s.id == id)
            .map(|s| (s.pos, s.end))
    }

    fn holes(&self) -> Vec<(u64, u64)> {
        let mut h: Vec<(u64, u64)> = self.spans.iter().map(|s| (s.pos, s.end)).collect();
        h.sort_unstable();
        h
    }

    fn missing(&self) -> u64 {
        self.spans.iter().map(|s| s.end - s.pos).sum()
    }
}

#[derive(Debug, Default, Clone)]
pub(crate) struct ServerState {
    /// Cannot serve this file (missing, no byte ranges, other size).
    bad: bool,
    active: usize,
    failures: u32,
    retry_at: Option<Instant>,
}

struct Shared {
    total: u64,
    /// Opened without `O_APPEND` (positional writes ignore offsets on an
    /// appending descriptor on Linux).
    file: std::fs::File,
    work: Mutex<Work>,
    /// Health shared with the [`Plan`], so backoff/bad survive between runs
    /// of one download instead of resetting every retry.
    servers: Arc<Mutex<Vec<ServerState>>>,
    /// The one server every connection of this run talks to (one stream
    /// token). Advances only once it has drained (`active == 0`) and failed
    /// or went bad.
    current: Mutex<usize>,
    /// `If-Range` validator and the only server it may be sent to.
    validator: Option<(usize, String)>,
    account: Arc<Account>,
    /// Connections whose server answered and that are transferring.
    flowing: AtomicUsize,
    last_error: Mutex<Option<String>>,
    /// A server answered 200 to a range request (switch back to sequential).
    lost_ranges: std::sync::atomic::AtomicBool,
    tuning: Tuning,
}

impl Shared {
    fn work(&self) -> std::sync::MutexGuard<'_, Work> {
        self.work.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn servers(&self) -> std::sync::MutexGuard<'_, Vec<ServerState>> {
        self.servers.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn done(&self) -> u64 {
        self.total.saturating_sub(self.work().missing())
    }

    fn note_error(&self, e: String) {
        *self.last_error.lock().unwrap_or_else(|p| p.into_inner()) = Some(e);
    }

    fn usable(s: &ServerState, now: Instant) -> bool {
        !s.bad && s.retry_at.is_none_or(|t| t <= now)
    }

    /// The pinned server for this run: the handed-over/preferred one until
    /// it has drained and failed or went bad, then the first usable server.
    /// Never a second server while connections of the current one still flow
    /// (that would mint a second stream token and revoke the first).
    fn pick_server(&self) -> Option<usize> {
        let now = Instant::now();
        let mut servers = self.servers();
        if servers.is_empty() {
            return None;
        }
        let mut current = self.current.lock().unwrap_or_else(|p| p.into_inner());
        let cur = (*current).min(servers.len() - 1);
        if Self::usable(&servers[cur], now) {
            servers[cur].active += 1;
            return Some(cur);
        }
        if servers[cur].active > 0 {
            return None;
        }
        let next = servers.iter().position(|s| Self::usable(s, now))?;
        *current = next;
        servers[next].active += 1;
        Some(next)
    }

    fn server_available(&self) -> bool {
        let now = Instant::now();
        let servers = self.servers();
        if servers.is_empty() {
            return false;
        }
        let current = self.current.lock().unwrap_or_else(|p| p.into_inner());
        let cur = (*current).min(servers.len() - 1);
        Self::usable(&servers[cur], now)
            || (servers[cur].active == 0 && servers.iter().any(|s| Self::usable(s, now)))
    }

    fn all_bad(&self) -> bool {
        self.servers().iter().all(|s| s.bad)
    }

    fn server_done(&self, i: usize, outcome: ServerOutcome) {
        let mut servers = self.servers();
        let Some(s) = servers.get_mut(i) else {
            return;
        };
        s.active = s.active.saturating_sub(1);
        match outcome {
            ServerOutcome::Ok => {
                s.failures = 0;
                s.retry_at = None;
            }
            ServerOutcome::Failed => {
                s.failures += 1;
                let factor = 1u32 << (s.failures - 1).min(4);
                let wait = self.tuning.server_backoff.saturating_mul(factor);
                s.retry_at = Some(Instant::now() + wait.min(Duration::from_secs(30)));
            }
            ServerOutcome::Bad => s.bad = true,
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum ServerOutcome {
    Ok,
    Failed,
    Bad,
}

/// Decrements [`Shared::flowing`] however the transfer ends.
struct Flowing<'a>(&'a AtomicUsize);

impl Drop for Flowing<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Fill the holes of the segmented `.part` in `d`. `Ok` once none is left;
/// `Retry` when every connection stopped with holes remaining.
pub(crate) async fn run(
    client: &reqwest::Client,
    plan: &Plan,
    d: &mut Dest,
    first: Option<FirstResponse>,
    preferred: usize,
    validator: Option<(usize, String)>,
    tx: &mut mpsc::Sender<DownloadEvent>,
) -> Result<(), AttemptError> {
    use AttemptError::{Fatal, Retry};

    let total = d.meta.total.ok_or(Fatal("taille inconnue".into()))?;
    let holes = d.meta.todo.clone().unwrap_or_default();
    if holes.is_empty() {
        return Ok(());
    }
    // Clone of the locked handle: on Windows a second open of the `.part` cannot
    // write through the exclusive `LockFileEx` lock (positional writes only).
    let file = d
        .lock
        .try_clone()
        .map_err(|e| Fatal(format!("écriture disque : {e}")))?;
    if file.metadata().map(|m| m.len()).unwrap_or(0) < total {
        file.set_len(total)
            .map_err(|e| Fatal(format!("écriture disque : {e}")))?;
    }
    // No connection of a previous run survives into this one: start drained
    // (an aborted run may have left `active` counts behind), keeping the
    // learned bad/failures/backoff.
    {
        let mut servers = plan.servers.lock().unwrap_or_else(|p| p.into_inner());
        for s in servers.iter_mut() {
            s.active = 0;
        }
    }
    let current = first
        .as_ref()
        .map(|f| f.url_idx)
        .unwrap_or(preferred)
        .min(plan.links.len().saturating_sub(1));
    let sh = Arc::new(Shared {
        total,
        file,
        work: Mutex::new(Work::new(&holes)),
        servers: Arc::clone(&plan.servers),
        current: Mutex::new(current),
        validator,
        account: Arc::clone(&plan.account),
        flowing: AtomicUsize::new(0),
        last_error: Mutex::new(None),
        lost_ranges: Default::default(),
        tuning: plan.tuning,
    });
    let mut set = JoinSet::new();
    let spawn = |set: &mut JoinSet<Result<(), String>>, handed: Option<Handed>| {
        set.spawn(connection(
            Arc::clone(&sh),
            client.clone(),
            Arc::clone(&plan.links),
            handed,
        ));
    };
    if let Some(f) = first {
        // Claim its span now, before any other connection can.
        let claimed = sh.work().take(&sh.tuning);
        match claimed {
            Some((id, pos, _)) if pos == f.pos => {
                sh.servers()[f.url_idx].active += 1;
                spawn(
                    &mut set,
                    Some(Handed {
                        resp: f.resp,
                        idx: f.url_idx,
                        slot: f.slot,
                        id,
                    }),
                );
            }
            Some((id, ..)) => sh.work().release(id),
            None => {}
        }
    }

    let mut meter = RateMeter::new(sh.done());
    let _ = tx
        .send(DownloadEvent::Progress {
            done: sh.done(),
            total: Some(total),
            rate: 0,
            connections: 0,
        })
        .await;
    let mut ticker = tokio::time::interval(PROGRESS_EVERY);
    let mut last_checkpoint = Instant::now();

    let result = loop {
        // Connections beyond the account's slots wait for one: that demand is
        // what lets the account try another.
        while set.len() < MAX_CONNECTIONS && sh.work().has_work(&sh.tuning) && sh.server_available()
        {
            spawn(&mut set, None);
        }
        if set.is_empty() {
            break if sh.work().spans.is_empty() {
                Ok(())
            } else if sh.lost_ranges.load(Ordering::SeqCst) && sh.all_bad() {
                Err(Retry("reprise refusée — redémarrage du fichier".into()))
            } else if sh.all_bad() {
                Err(Fatal(
                    sh.last_error
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .clone()
                        .unwrap_or_else(|| "aucun serveur ne fournit ce fichier".into()),
                ))
            } else {
                let e = sh
                    .last_error
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .clone();
                Err(Retry(e.unwrap_or_else(|| "connexion interrompue".into())))
            };
        }
        tokio::select! {
            joined = set.join_next() => {
                if let Some(Ok(Err(fatal))) = joined {
                    break Err(Fatal(fatal));
                }
            }
            _ = ticker.tick() => {
                let done = sh.done();
                if let Some(rate) = meter.tick(done) {
                    let connections = sh.flowing.load(Ordering::SeqCst);
                    let _ = tx
                        .send(DownloadEvent::Progress { done, total: Some(total), rate, connections })
                        .await;
                }
                sh.account.probe(sh.tuning.probe_every);
                if last_checkpoint.elapsed() >= sh.tuning.checkpoint {
                    checkpoint(&sh, d).await;
                    last_checkpoint = Instant::now();
                }
            }
        }
    };
    set.abort_all();
    while set.join_next().await.is_some() {}
    // Dropped/aborted connections never reported back: nobody is flowing now.
    for s in sh.servers().iter_mut() {
        s.active = 0;
    }
    checkpoint(&sh, d).await;
    if matches!(result, Err(Retry(ref m)) if m.starts_with("reprise refusée")) {
        d.truncate().map_err(Fatal)?;
        d.save_meta();
    }
    result
}

/// Record synced progress: snapshot the holes, sync the data, then replace
/// the sidecar.
async fn checkpoint(sh: &Arc<Shared>, d: &mut Dest) {
    let holes = sh.work().holes();
    let file = Arc::clone(sh);
    let synced = tokio::task::spawn_blocking(move || file.file.sync_data()).await;
    if matches!(synced, Ok(Ok(()))) {
        d.meta.todo = Some(holes);
        d.save_meta();
    }
}

/// The first connection: already open, its span already claimed.
struct Handed {
    resp: reqwest::Response,
    idx: usize,
    slot: Slot,
    id: u64,
}

/// One connection: take a span, fetch it, write it, repeat until no work is
/// left. Transient failures end the connection (the span goes back to the
/// pool; the coordinator opens another when a server is available).
/// `Err` only when retrying cannot help.
async fn connection(
    sh: Arc<Shared>,
    client: reqwest::Client,
    links: Arc<Links>,
    mut handed: Option<Handed>,
) -> Result<(), String> {
    // A slowed-down connection's slot and span, to reopen.
    let mut reopen: Option<(Slot, u64)> = None;
    loop {
        let (slot, id, pos, resp, idx) = if let Some(h) = handed.take() {
            let Some((pos, _)) = sh.work().holes_of(h.id) else {
                // Span vanished (should not happen: claimed before spawn).
                // Never fetch into offset 0 on a guess.
                sh.server_done(h.idx, ServerOutcome::Ok);
                return Ok(());
            };
            (h.slot, h.id, pos, h.resp, h.idx)
        } else {
            let (slot, id, pos) = match reopen.take() {
                Some((slot, id)) => {
                    let Some((pos, _)) = sh.work().holes_of(id) else {
                        continue;
                    };
                    (slot, id, pos)
                }
                None => {
                    let slot = sh.account.acquire().await;
                    let claimed = sh.work().take(&sh.tuning);
                    let Some((id, pos, _)) = claimed else {
                        return Ok(());
                    };
                    (slot, id, pos)
                }
            };
            match open(&sh, &client, &links, id, pos).await? {
                Some((resp, idx)) => (slot, id, pos, resp, idx),
                None => return Ok(()),
            }
        };
        sh.flowing.fetch_add(1, Ordering::SeqCst);
        let flowing = Flowing(&sh.flowing);

        let fetched = fetch(&sh, resp, id, pos).await;
        drop(flowing);
        match fetched {
            Err(fatal) => {
                sh.server_done(idx, ServerOutcome::Ok);
                sh.work().release(id);
                return Err(fatal);
            }
            Ok(Ended::Complete) => sh.server_done(idx, ServerOutcome::Ok),
            Ok(Ended::Slowed) => {
                sh.server_done(idx, ServerOutcome::Ok);
                reopen = Some((slot, id));
            }
            Ok(Ended::Dropped(outcome)) => {
                sh.server_done(idx, outcome);
                sh.work().release(id);
                return Ok(());
            }
        }
    }
}

/// Request span `id` from `pos` on the first usable server. `Ok(None)`: the
/// span went back to the pool (no server now, or this one failed).
async fn open(
    sh: &Shared,
    client: &reqwest::Client,
    links: &Links,
    id: u64,
    pos: u64,
) -> Result<Option<(reqwest::Response, usize)>, String> {
    let Some(idx) = sh.pick_server() else {
        sh.work().release(id);
        return Ok(None);
    };
    // Open-ended: CDN nodes let such a request run at full speed for ~256 MiB
    // but a bounded one for ~16 MiB. The connection stops at its span's end.
    let sent = links
        .send(client, idx, |req| {
            let req = req.header(header::RANGE, format!("bytes={pos}-"));
            match &sh.validator {
                Some((owner, v)) if *owner == idx => req.header(header::IF_RANGE, v.as_str()),
                _ => req,
            }
        })
        .await;
    let fail = |outcome: ServerOutcome, e: String| {
        sh.note_error(e);
        sh.server_done(idx, outcome);
        sh.work().release(id);
    };
    let (resp, fresh) = match sent {
        Ok(s) => (s.resp, s.fresh),
        Err(e) => {
            fail(ServerOutcome::Failed, fluxplay_providers::redact_error(&e));
            return Ok(None);
        }
    };
    let status = resp.status();
    if status == StatusCode::PARTIAL_CONTENT {
        let range = resp
            .headers()
            .get(header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(parse_content_range);
        if range_matches_total(range, pos, sh.total) {
            return Ok(Some((resp, idx)));
        }
        fail(ServerOutcome::Bad, "plage inattendue".into());
    } else if status.is_success() {
        sh.lost_ranges.store(true, Ordering::SeqCst);
        fail(
            ServerOutcome::Bad,
            "le serveur ne découpe pas le fichier".into(),
        );
    } else {
        let msg = format!("HTTP {status}");
        match status.as_u16() {
            400 | 401 | 404 | 405 | 410 | 416 | 451 if fresh => fail(ServerOutcome::Bad, msg),
            // How panels say the account has no free connection.
            403 | 429 | 458 | 503 | 509 if fresh => {
                if sh.account.in_use() > 1 {
                    sh.account.refused();
                }
                fail(ServerOutcome::Failed, msg);
            }
            _ => fail(ServerOutcome::Failed, msg),
        }
    }
    if sh.all_bad() && !sh.lost_ranges.load(Ordering::SeqCst) {
        let e = sh
            .last_error
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        return Err(e.unwrap_or_else(|| "aucun serveur ne fournit ce fichier".into()));
    }
    Ok(None)
}

/// A `206` answer is usable when it starts at `pos` and its total, if the
/// server reports one, is the known file size. A `*` total is fine: the size
/// was already validated by the sequential attempt.
fn range_matches_total(range: Option<(u64, Option<u64>)>, pos: u64, total: u64) -> bool {
    match range {
        Some((start, None)) => start == pos,
        Some((start, Some(t))) => start == pos && t == total,
        None => false,
    }
}

/// How a transfer into a span ended.
enum Ended {
    /// The span is complete (stolen tail included).
    Complete,
    /// Far slower than it was: reopen at the same position.
    Slowed,
    /// Connection lost; how the server behaved.
    Dropped(ServerOutcome),
}

/// Stream `resp` into span `id` from `pos`; `Err` on a disk error.
async fn fetch(
    sh: &Arc<Shared>,
    mut resp: reqwest::Response,
    id: u64,
    mut pos: u64,
) -> Result<Ended, String> {
    let mut buf: Vec<u8> = Vec::with_capacity(WRITE_BUFFER);
    let mut moved = 0u64;
    let opened = Instant::now();
    let mut window = (opened, 0u64);
    let mut best = 0u64;
    loop {
        let chunk = match resp.chunk().await {
            Ok(Some(c)) => Some(c),
            Ok(None) => None,
            Err(e) => {
                sh.note_error(fluxplay_providers::redact_error(&e));
                if flush(sh, id, &mut pos, &mut buf).await? {
                    return Ok(Ended::Complete);
                }
                return Ok(Ended::Dropped(outcome_after(moved)));
            }
        };
        let eof = chunk.is_none();
        let mut slowed = false;
        if let Some(c) = chunk {
            buf.extend_from_slice(&c);
            moved += c.len() as u64;
            window.1 += c.len() as u64;
            sh.account.add_bytes(c.len() as u64);
            let span = window.0.elapsed();
            if span >= sh.tuning.recycle_window {
                let rate = (window.1 as f64 / span.as_secs_f64()) as u64;
                best = best.max(rate);
                window = (Instant::now(), 0);
                slowed = opened.elapsed() >= sh.tuning.recycle_age
                    && rate.saturating_mul(10) < best.saturating_mul(4);
                if slowed {
                    tracing::debug!(rate, best, "downloads: connection slowed down, reopening");
                }
            }
        }
        if eof || slowed || buf.len() >= WRITE_BUFFER {
            if flush(sh, id, &mut pos, &mut buf).await? {
                return Ok(Ended::Complete);
            }
            if eof {
                sh.note_error("connexion interrompue".into());
                return Ok(Ended::Dropped(outcome_after(moved)));
            }
            if slowed {
                return Ok(Ended::Slowed);
            }
        }
    }
}

/// A connection that moved real data is not the server's fault.
fn outcome_after(moved: u64) -> ServerOutcome {
    if moved >= PROGRESS_RESETS_RETRIES {
        ServerOutcome::Ok
    } else {
        ServerOutcome::Failed
    }
}

/// Write the buffered bytes that still belong to span `id` at `pos`.
/// `Ok(true)` once the span is complete.
async fn flush(
    sh: &Arc<Shared>,
    id: u64,
    pos: &mut u64,
    buf: &mut Vec<u8>,
) -> Result<bool, String> {
    let n = sh.work().clamp(id, buf.len() as u64) as usize;
    if n == 0 {
        buf.clear();
        return Ok(sh.work().clamp(id, 1) == 0);
    }
    let data = std::mem::take(buf);
    let at = *pos;
    let file = Arc::clone(sh);
    let (written, mut data) = tokio::task::spawn_blocking(move || {
        let r = write_at(&file.file, &data[..n], at);
        (r, data)
    })
    .await
    .map_err(|e| e.to_string())?;
    written.map_err(|e| format!("écriture disque : {e}"))?;
    *pos += n as u64;
    let finished = sh.work().commit(id, n as u64);
    data.clear();
    *buf = data;
    Ok(finished)
}

#[cfg(unix)]
fn write_at(file: &std::fs::File, data: &[u8], offset: u64) -> std::io::Result<()> {
    use std::os::unix::fs::FileExt;
    file.write_all_at(data, offset)
}

#[cfg(windows)]
fn write_at(file: &std::fs::File, data: &[u8], offset: u64) -> std::io::Result<()> {
    use std::os::windows::fs::FileExt;
    let mut done = 0;
    while done < data.len() {
        let n = file.seek_write(&data[done..], offset + done as u64)?;
        if n == 0 {
            return Err(std::io::ErrorKind::WriteZero.into());
        }
        done += n;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: Tuning = Tuning {
        segmented_min: 0,
        min_split: 10,
        max_span: 100,
        checkpoint: Duration::from_secs(5),
        server_backoff: Duration::from_millis(1),
        probe_every: Duration::from_secs(60),
        recycle_window: Duration::from_secs(3),
        recycle_age: Duration::from_secs(3600),
    };

    #[test]
    fn range_total_star_or_absent_is_accepted() {
        assert!(range_matches_total(Some((10, Some(100))), 10, 100));
        assert!(range_matches_total(Some((10, None)), 10, 100));
        assert!(
            !range_matches_total(Some((10, Some(99))), 10, 100),
            "different total"
        );
        assert!(
            !range_matches_total(Some((9, None)), 10, 100),
            "wrong start"
        );
        assert!(!range_matches_total(None, 10, 100));
    }

    #[test]
    fn take_caps_spans_then_splits_the_largest() {
        let mut w = Work::new(&[(0, 250)]);
        assert_eq!(w.take(&T), Some((0, 0, 100)));
        assert_eq!(w.take(&T), Some((1, 100, 200)));
        assert_eq!(w.take(&T), Some((2, 200, 250)));
        // Everything owned: split the largest remaining (span 1, 100 bytes).
        let (_, start, end) = w.take(&T).unwrap();
        assert_eq!((start, end), (150, 200));
        assert_eq!(w.clamp(1, 80), 50, "owner stops at the thief's start");
        assert_eq!(w.missing(), 250);
    }

    #[test]
    fn commit_release_and_holes() {
        let mut w = Work::new(&[(0, 40), (60, 100)]);
        let (a, ..) = w.take(&T).unwrap();
        assert!(!w.commit(a, 15));
        w.release(a);
        assert_eq!(w.holes(), vec![(15, 40), (60, 100)]);
        let (b, pos, end) = w.take(&T).unwrap();
        assert_eq!((pos, end), (15, 40));
        assert!(w.commit(b, 25));
        assert_eq!(w.holes(), vec![(60, 100)]);
        assert!(w.has_work(&T));
        let (c, ..) = w.take(&T).unwrap();
        assert!(w.has_work(&T), "40 bytes left: splittable");
        assert!(w.commit(c, 40));
        assert!(w.spans.is_empty());
        assert!(!w.has_work(&T));
    }
}
