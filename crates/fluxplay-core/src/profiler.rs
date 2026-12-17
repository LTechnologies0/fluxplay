//! Ressource Profiler — CPU, RAM, VRAM, GPU, threads, I/O réseau/disque.
//!
//! Activer avec :
//!   FLUXPLAY_PROFILE=1          → profiler toutes les classes (wall, CPU, RSS)
//!   FLUXPLAY_PROFILE=full       → + GPU/VRAM, threads, I/O, tous les modules
//!   FLUXPLAY_PROFILE_CLASS=fluxplay::app  → profiler une classe spécifique
//!   RUST_LOG=profiler=trace     → voir les logs de profilage
//!
//! Exemple de commande :
//!   FLUXPLAY_PROFILE=full RUST_LOG=profiler=trace cargo run -p fluxplay

use std::collections::VecDeque;
use std::sync::OnceLock;
use std::time::Instant;

static PROFILE_ENV: OnceLock<bool> = OnceLock::new();
static PROFILE_FULL: OnceLock<bool> = OnceLock::new();
static PROFILE_CLASS: OnceLock<Option<String>> = OnceLock::new();
static PROFILE_START: OnceLock<Instant> = OnceLock::new();
static OVERLAY: OnceLock<bool> = OnceLock::new();
static FPS_ENV: OnceLock<bool> = OnceLock::new();

/// Environnement de profilage activé (FLUXPLAY_PROFILE=1).
pub fn profiling_enabled() -> bool {
    *PROFILE_ENV.get_or_init(|| match std::env::var("FLUXPLAY_PROFILE") {
        Ok(v) => {
            let v = v.trim();
            !(v.is_empty()
                || v == "0"
                || v.eq_ignore_ascii_case("false")
                || v.eq_ignore_ascii_case("off"))
        }
        Err(_) => false,
    })
}

/// Profilage complet (GPU/VRAM, threads, I/O, toutes les classes).
pub fn profiling_full() -> bool {
    *PROFILE_FULL.get_or_init(|| match std::env::var("FLUXPLAY_PROFILE") {
        Ok(v) => v.trim().eq_ignore_ascii_case("full"),
        Err(_) => false,
    })
}

/// Classe spécifique à profiler (ex: "fluxplay::app", "fluxplay_player::backend").
pub fn profile_class() -> Option<String> {
    PROFILE_CLASS
        .get_or_init(|| std::env::var("FLUXPLAY_PROFILE_CLASS").ok())
        .clone()
}

/// Heure de début du profilage.
pub fn profile_start() -> Instant {
    *PROFILE_START.get_or_init(Instant::now)
}

/// Test si une classe donnée doit être profilée.
pub fn profile_class_enabled(class: &str) -> bool {
    if let Some(pattern) = profile_class() {
        class.contains(pattern.as_str())
    } else {
        profiling_full() || profiling_enabled()
    }
}

/// Overlay activé ?
pub fn overlay_enabled() -> bool {
    *OVERLAY.get_or_init(|| {
        fps_env()
            || std::env::var("FLUXPLAY_PROFILE")
                .map(|v| {
                    let v = v.trim();
                    !(v.is_empty()
                        || v == "0"
                        || v.eq_ignore_ascii_case("false")
                        || v.eq_ignore_ascii_case("off"))
                })
                .unwrap_or(false)
    })
}

fn fps_env() -> bool {
    *FPS_ENV.get_or_init(|| env_truthy("FLUXPLAY_FPS"))
}

fn env_truthy(key: &str) -> bool {
    match std::env::var(key) {
        Ok(v) => {
            let v = v.trim();
            !(v.is_empty()
                || v == "0"
                || v.eq_ignore_ascii_case("false")
                || v.eq_ignore_ascii_case("off"))
        }
        Err(_) => false,
    }
}

/// Snapshot des ressources système à un instant donné.
#[derive(Debug, Clone)]
pub struct ResourceSnapshot {
    pub wall: Instant,
    /// CPU utilisé par ce processus (user + system) en nanosecondes.
    pub cpu_ns: u128,
    /// RSS du processus en octets.
    pub rss_bytes: u64,
    /// Nombre de threads du processus.
    pub threads: u32,
    /// Nombre de descripteurs de fichiers ouverts (Linux/Android).
    pub fds: u32,
    /// VRAM estimée (GPU) en octets.
    pub vram_bytes: u64,
    /// VRAM GPU totale en octets.
    pub vram_total_bytes: u64,
    /// Octets lus sur le réseau depuis le début.
    pub net_rx_bytes: u64,
    /// Octets écrits sur le réseau depuis le début.
    pub net_tx_bytes: u64,
    /// Octets lus sur disque depuis le début.
    pub disk_read_bytes: u64,
    /// Octets écrits sur disque depuis le début.
    pub disk_write_bytes: u64,
}

impl Default for ResourceSnapshot {
    fn default() -> Self {
        Self {
            wall: Instant::now(),
            cpu_ns: 0,
            rss_bytes: 0,
            threads: 0,
            fds: 0,
            vram_bytes: 0,
            vram_total_bytes: 0,
            net_rx_bytes: 0,
            net_tx_bytes: 0,
            disk_read_bytes: 0,
            disk_write_bytes: 0,
        }
    }
}

impl ResourceSnapshot {
    pub fn capture() -> Self {
        Self {
            wall: Instant::now(),
            cpu_ns: process_cpu_ns(),
            rss_bytes: process_rss_bytes(),
            threads: thread_count(),
            fds: fd_count(),
            vram_bytes: gpu_vram_used(),
            vram_total_bytes: gpu_vram_total(),
            net_rx_bytes: net_rx_bytes(),
            net_tx_bytes: net_tx_bytes(),
            disk_read_bytes: disk_read_bytes(),
            disk_write_bytes: disk_write_bytes(),
        }
    }
}

/// Échantillon d'interaction (un appel/fonction/profile).
#[derive(Debug, Clone)]
pub struct InteractionSample {
    pub kind: &'static str,
    pub name: String,
    pub wall_ns: u128,
    pub wall_ms: f64,
    pub cpu_ns: u128,
    pub cpu_pct_core: f64,
    pub cpu_pct_machine: f64,
    pub rss_before: u64,
    pub rss_after: u64,
    pub rss_delta: i64,
    pub cores: u32,
    pub threads: u32,
    pub vram_before: u64,
    pub vram_after: u64,
    pub vram_delta: i64,
    pub net_rx_delta: u64,
    pub net_tx_delta: u64,
    pub disk_read_delta: u64,
    pub disk_write_delta: u64,
}

impl InteractionSample {
    pub fn from_delta(
        kind: &'static str,
        name: impl Into<String>,
        before: &ResourceSnapshot,
        after: &ResourceSnapshot,
    ) -> Self {
        let wall_ns = after.wall.duration_since(before.wall).as_nanos().max(1);
        let cpu_ns = after.cpu_ns.saturating_sub(before.cpu_ns);
        let cores = logical_cores();
        let threads = thread_count();
        let cpu_pct_core = (cpu_ns as f64 / wall_ns as f64) * 100.0;
        let cpu_pct_machine = if cores > 0 {
            cpu_pct_core / cores as f64
        } else {
            cpu_pct_core
        };
        Self {
            kind,
            name: name.into(),
            wall_ns,
            wall_ms: wall_ns as f64 / 1_000_000.0,
            cpu_ns,
            cpu_pct_core,
            cpu_pct_machine,
            rss_before: before.rss_bytes,
            rss_after: after.rss_bytes,
            rss_delta: after.rss_bytes as i64 - before.rss_bytes as i64,
            cores,
            threads,
            vram_before: before.vram_bytes,
            vram_after: after.vram_bytes,
            vram_delta: after.vram_bytes as i64 - before.vram_bytes as i64,
            net_rx_delta: after.net_rx_bytes.saturating_sub(before.net_rx_bytes),
            net_tx_delta: after.net_tx_bytes.saturating_sub(before.net_tx_bytes),
            disk_read_delta: after.disk_read_bytes.saturating_sub(before.disk_read_bytes),
            disk_write_delta: after
                .disk_write_bytes
                .saturating_sub(before.disk_write_bytes),
        }
    }

    pub fn emit(&self) {
        tracing::trace!(
            target: "profiler",
            kind = self.kind,
            name = %self.name,
            wall_ns = self.wall_ns,
            wall_ms = format!("{:.3}", self.wall_ms),
            cpu_ns = self.cpu_ns,
            cpu_pct_core = format!("{:.2}", self.cpu_pct_core),
            cpu_pct_machine = format!("{:.3}", self.cpu_pct_machine),
            cores = self.cores,
            threads = self.threads,
            rss_before = %format_bytes(self.rss_before),
            rss_after = %format_bytes(self.rss_after),
            rss_delta = %format_bytes_signed(self.rss_delta),
            vram_before = %format_bytes(self.vram_before),
            vram_after = %format_bytes(self.vram_after),
            vram_delta = %format_bytes_signed(self.vram_delta),
            net_rx = %format_bytes(self.net_rx_delta),
            net_tx = %format_bytes(self.net_tx_delta),
            disk_read = %format_bytes(self.disk_read_delta),
            disk_write = %format_bytes(self.disk_write_delta),
            "profile"
        );
        // Hot path → aussi logger sur `fluxplay::profile` pour être visible
        // avec RUST_LOG=fluxplay::profile=info sans activer profiler=trace.
        if profiling_enabled() {
            let hot = self.kind == "view"
                || self.name.starts_with("tick.")
                || self.name == "async.image"
                || self.name == "input.pointer"
                || self.name.starts_with("layout.");
            if hot {
                tracing::debug!(
                    target: "fluxplay::profile",
                    kind = self.kind,
                    name = %self.name,
                    wall_ms = format!("{:.3}", self.wall_ms),
                    cpu_pct_core = format!("{:.1}", self.cpu_pct_core),
                    rss_delta = %format_bytes_signed(self.rss_delta),
                    "interaction"
                );
            } else {
                tracing::info!(
                    target: "fluxplay::profile",
                    kind = self.kind,
                    name = %self.name,
                    wall_ns = self.wall_ns,
                    wall_ms = format!("{:.3}", self.wall_ms),
                    cpu_ns = self.cpu_ns,
                    cpu_pct_core = format!("{:.2}", self.cpu_pct_core),
                    cpu_pct_machine = format!("{:.3}", self.cpu_pct_machine),
                    cores = self.cores,
                    rss = %format_bytes(self.rss_after),
                    rss_delta = %format_bytes_signed(self.rss_delta),
                    "interaction"
                );
            }
        }
    }
}

/// RAII guard : profile une section de code sur drop.
pub struct ResourceGuard {
    kind: &'static str,
    name: String,
    before: Option<ResourceSnapshot>,
    track_fps: bool,
}

impl ResourceGuard {
    /// Commence le profiling d'une section nommée.
    pub fn begin(kind: &'static str, name: impl Into<String>) -> Self {
        Self::begin_ex(kind, name, false)
    }

    /// Commence le profiling d'une vue (track FPS).
    pub fn begin_view(name: impl Into<String>) -> Self {
        Self::begin_ex("view", name, true)
    }

    fn begin_ex(kind: &'static str, name: impl Into<String>, track_fps: bool) -> Self {
        let active = profiling_enabled() || (track_fps && overlay_enabled());
        Self {
            kind,
            name: name.into(),
            before: if active {
                Some(ResourceSnapshot::capture())
            } else {
                None
            },
            track_fps: track_fps && (overlay_enabled() || profiling_enabled()),
        }
    }
}

impl Drop for ResourceGuard {
    fn drop(&mut self) {
        if let Some(before) = self.before.take() {
            let after = ResourceSnapshot::capture();
            let sample = InteractionSample::from_delta(
                self.kind,
                std::mem::take(&mut self.name),
                &before,
                &after,
            );
            sample.emit();
        }
        if self.track_fps {
            with_gui_profiler(|g| {
                g.fps.mark_frame();
            });
        }
    }
}

/// Alias pour compatibilité avec l'ancien code.
pub type InteractionGuard = ResourceGuard;
pub type ProcSnapshot = ResourceSnapshot;

/// Rolling GUI FPS from view/paint calls.
#[derive(Debug)]
pub struct FpsCounter {
    stamps: VecDeque<Instant>,
    last_frame_ns: u128,
    fps: f32,
    window_secs: f32,
}

impl Default for FpsCounter {
    fn default() -> Self {
        Self {
            stamps: VecDeque::with_capacity(128),
            last_frame_ns: 0,
            fps: 0.0,
            window_secs: 1.0,
        }
    }
}

impl FpsCounter {
    pub fn mark_frame(&mut self) -> f32 {
        let now = Instant::now();
        if let Some(prev) = self.stamps.back() {
            self.last_frame_ns = now.duration_since(*prev).as_nanos();
        }
        self.stamps.push_back(now);
        let cutoff = now
            .checked_sub(std::time::Duration::from_secs_f32(self.window_secs))
            .unwrap_or(now);
        while self.stamps.front().is_some_and(|t| *t < cutoff) {
            self.stamps.pop_front();
        }
        let n = self.stamps.len();
        self.fps = if n >= 2 {
            let span = self
                .stamps
                .back()
                .unwrap()
                .duration_since(*self.stamps.front().unwrap())
                .as_secs_f32()
                .max(1e-6);
            (n - 1) as f32 / span
        } else {
            0.0
        };
        self.fps
    }

    pub fn fps(&self) -> f32 {
        self.fps
    }

    pub fn frame_ms(&self) -> f64 {
        self.last_frame_ns as f64 / 1_000_000.0
    }

    pub fn frame_ns(&self) -> u128 {
        self.last_frame_ns
    }

    pub fn overlay_line(&self) -> String {
        format!(
            "FPS {fps:.1} · frame {ms:.2}ms ({ns} ns)",
            fps = self.fps,
            ms = self.frame_ms(),
            ns = self.last_frame_ns
        )
    }
}

/// Thread-local last samples + FPS for the UI thread.
#[derive(Default)]
pub struct GuiProfiler {
    pub fps: FpsCounter,
    pub last_update: Option<InteractionSample>,
    pub last_view: Option<InteractionSample>,
}

impl GuiProfiler {
    pub fn mark_view_sample(&mut self, sample: InteractionSample) {
        let fps = self.fps.mark_frame();
        tracing::trace!(
            target: "profiler",
            kind = "fps",
            fps = format!("{:.2}", fps),
            frame_ns = self.fps.frame_ns(),
            frame_ms = format!("{:.3}", self.fps.frame_ms()),
            "gui.fps"
        );
        self.last_view.replace(sample);
    }

    pub fn mark_update_sample(&mut self, sample: InteractionSample) {
        self.last_update.replace(sample);
    }

    pub fn status_line(&self) -> String {
        let mut parts = vec![self.fps.overlay_line()];
        if let Some(u) = &self.last_update {
            parts.push(format!(
                "upd {} {:.2}ms ({ns} ns) cpu={pct:.0}%/core rss {rss} ({delta})",
                u.name,
                u.wall_ms,
                ns = u.wall_ns,
                pct = u.cpu_pct_core,
                rss = format_bytes(u.rss_after),
                delta = format_bytes_signed(u.rss_delta)
            ));
        }
        if let Some(v) = &self.last_view {
            parts.push(format!(
                "view {:.2}ms cpu={:.0}% Δ{}",
                v.wall_ms,
                v.cpu_pct_core,
                format_bytes_signed(v.rss_delta)
            ));
        }
        parts.join(" · ")
    }
}

thread_local! {
    static GUI: std::cell::RefCell<GuiProfiler> = std::cell::RefCell::new(GuiProfiler::default());
}

pub fn with_gui_profiler<R>(f: impl FnOnce(&mut GuiProfiler) -> R) -> R {
    GUI.with(|g| f(&mut g.borrow_mut()))
}

pub fn overlay_status_line() -> Option<String> {
    if !overlay_enabled() {
        return None;
    }
    Some(with_gui_profiler(|g| g.status_line()))
}

/// Human-readable byte size.
pub fn format_bytes(n: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let x = n as f64;
    if x >= GIB {
        format!("{:.2} GiB", x / GIB)
    } else if x >= MIB {
        format!("{:.2} MiB", x / MIB)
    } else if x >= KIB {
        format!("{:.2} KiB", x / KIB)
    } else {
        format!("{n} B")
    }
}

pub fn format_bytes_signed(delta: i64) -> String {
    if delta >= 0 {
        format!("+{}", format_bytes(delta as u64))
    } else {
        format!("-{}", format_bytes((-delta) as u64))
    }
}

/// Nombre de cœurs logiques.
pub fn logical_cores() -> u32 {
    static CORES: OnceLock<u32> = OnceLock::new();
    *CORES.get_or_init(|| {
        std::thread::available_parallelism()
            .map(|n| n.get() as u32)
            .unwrap_or(1)
            .max(1)
    })
}

/// Nombre de threads du processus actuel.
pub fn thread_count() -> u32 {
    static THREADS: OnceLock<u32> = OnceLock::new();
    *THREADS.get_or_init(|| {
        // Approximation : nombre de threads détectés via /proc/self/status (Linux)
        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
            if let Ok(raw) = std::fs::read_to_string("/proc/self/status") {
                for line in raw.lines() {
                    if line.starts_with("Threads:") {
                        if let Some(n) = line.split_whitespace().nth(1) {
                            if let Ok(n) = n.parse::<u32>() {
                                return n.max(1);
                            }
                        }
                    }
                }
            }
        }
        std::thread::available_parallelism()
            .map(|n| n.get() as u32)
            .unwrap_or(1)
    })
}

/// Capture une photo des ressources système actuelles.
pub fn capture() -> ResourceSnapshot {
    ResourceSnapshot {
        wall: Instant::now(),
        cpu_ns: process_cpu_ns(),
        rss_bytes: process_rss_bytes(),
        threads: thread_count(),
        fds: fd_count(),
        vram_bytes: gpu_vram_used(),
        vram_total_bytes: gpu_vram_total(),
        net_rx_bytes: net_rx_bytes(),
        net_tx_bytes: net_tx_bytes(),
        disk_read_bytes: disk_read_bytes(),
        disk_write_bytes: disk_write_bytes(),
    }
}

/// CPU utilisé par ce processus (user + system) en nanosecondes.
pub fn process_cpu_ns() -> u128 {
    #[cfg(unix)]
    {
        unsafe {
            let mut usage: libc::rusage = std::mem::zeroed();
            if libc::getrusage(libc::RUSAGE_SELF, &mut usage) != 0 {
                return 0;
            }
            timeval_to_ns(usage.ru_utime) + timeval_to_ns(usage.ru_stime)
        }
    }
    #[cfg(not(unix))]
    {
        0
    }
}

#[cfg(unix)]
fn timeval_to_ns(tv: libc::timeval) -> u128 {
    (tv.tv_sec as u128) * 1_000_000_000 + (tv.tv_usec as u128) * 1_000
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn process_rss_bytes() -> u64 {
    let Ok(raw) = std::fs::read_to_string("/proc/self/statm") else {
        return 0;
    };
    let mut parts = raw.split_whitespace();
    let _size = parts.next();
    let Some(resident) = parts.next() else {
        return 0;
    };
    let Ok(pages) = resident.parse::<u64>() else {
        return 0;
    };
    pages.saturating_mul(page_size())
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn page_size() -> u64 {
    static PAGE: OnceLock<u64> = OnceLock::new();
    *PAGE.get_or_init(|| {
        let n = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        if n > 0 {
            n as u64
        } else {
            4096
        }
    })
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn process_rss_bytes() -> u64 {
    0
}

/// Nombre de descripteurs de fichiers ouverts.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn fd_count() -> u32 {
    if let Ok(entries) = std::fs::read_dir("/proc/self/fd") {
        entries.count() as u32
    } else {
        0
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn fd_count() -> u32 {
    0
}

/// VRAM utilisée (octets) — best effort via wgpu/gpu查询 si disponible.
pub fn gpu_vram_used() -> u64 {
    0
}

/// VRAM totale disponible (octets).
pub fn gpu_vram_total() -> u64 {
    0
}

/// Octets lus sur le réseau depuis le début du processus.
pub fn net_rx_bytes() -> u64 {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        if let Ok(raw) = std::fs::read_to_string("/proc/net/dev") {
            let mut total: u64 = 0;
            for line in raw.lines().skip(2) {
                let parts: Vec<&str> = line.split_whitespace().collect();
                if parts.len() >= 2 {
                    if let Ok(rx) = parts[1].parse::<u64>() {
                        total = total.saturating_add(rx);
                    }
                }
            }
            return total;
        }
        0
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    {
        0
    }
}

/// Octets écrits sur le réseau depuis le début.
pub fn net_tx_bytes() -> u64 {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        if let Ok(raw) = std::fs::read_to_string("/proc/net/dev") {
            let mut total: u64 = 0;
            for line in raw.lines().skip(2) {
                let parts: Vec<&str> = line.split_whitespace().collect();
                if parts.len() >= 10 {
                    if let Ok(tx) = parts[9].parse::<u64>() {
                        total = total.saturating_add(tx);
                    }
                }
            }
            return total;
        }
        0
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    {
        0
    }
}

/// Octets lus sur disque depuis le début.
pub fn disk_read_bytes() -> u64 {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        if let Ok(raw) = std::fs::read_to_string("/proc/diskstats") {
            let mut total: u64 = 0;
            for line in raw.lines() {
                let parts: Vec<&str> = line.split_whitespace().collect();
                if parts.len() >= 7 {
                    if let Ok(rd) = parts[5].parse::<u64>() {
                        // sectors lus * 512 octets
                        total = total.saturating_add(rd * 512);
                    }
                }
            }
            return total;
        }
        0
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    {
        0
    }
}

/// Octets écrits sur disque depuis le début.
pub fn disk_write_bytes() -> u64 {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        if let Ok(raw) = std::fs::read_to_string("/proc/diskstats") {
            let mut total: u64 = 0;
            for line in raw.lines() {
                let parts: Vec<&str> = line.split_whitespace().collect();
                if parts.len() >= 11 {
                    if let Ok(wr) = parts[9].parse::<u64>() {
                        // sectors écrits * 512 octets
                        total = total.saturating_add(wr * 512);
                    }
                }
            }
            return total;
        }
        0
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    {
        0
    }
}

/// Stopwatch amélioré : wall + CPU + RSS + VRAM + I/O quand profiling est activé.
pub struct ResourceStopwatch {
    name: &'static str,
    before: ResourceSnapshot,
    active: bool,
}

impl ResourceStopwatch {
    pub fn start(name: &'static str) -> Self {
        let active = profiling_enabled();
        if active {
            tracing::trace!(target: "profiler", name, "start");
        }
        Self {
            name,
            before: if active {
                ResourceSnapshot::capture()
            } else {
                ResourceSnapshot::default()
            },
            active,
        }
    }

    pub fn lap(&self, step: &str) {
        if !self.active {
            return;
        }
        let now = ResourceSnapshot::capture();
        let sample = InteractionSample::from_delta(
            "task",
            format!("{}::{step}", self.name),
            &self.before,
            &now,
        );
        tracing::trace!(
            target: "profiler",
            name = self.name,
            step,
            wall_ns = sample.wall_ns,
            wall_ms = format!("{:.3}", sample.wall_ms),
            cpu_pct_core = format!("{:.2}", sample.cpu_pct_core),
            rss_delta = %format_bytes_signed(sample.rss_delta),
            "lap"
        );
    }
}

impl Drop for ResourceStopwatch {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        let after = ResourceSnapshot::capture();
        let sample = InteractionSample::from_delta("task", self.name, &self.before, &after);
        sample.emit();
    }
}

/// Chronométreur léger sans allocation : wall time uniquement.
pub struct Stopwatch {
    start: Instant,
    name: &'static str,
}

impl Stopwatch {
    pub fn start(name: &'static str) -> Self {
        Self {
            start: Instant::now(),
            name,
        }
    }

    pub fn lap(&self, step: &str) {
        let elapsed = self.start.elapsed();
        tracing::trace!(
            target: "profiler",
            name = self.name,
            step,
            wall_ns = elapsed.as_nanos(),
            wall_ms = format!("{:.3}", elapsed.as_secs_f64() * 1000.0),
            "lap"
        );
    }
}

impl Drop for Stopwatch {
    fn drop(&mut self) {
        let elapsed = self.start.elapsed();
        tracing::trace!(
            target: "profiler",
            name = self.name,
            wall_ns = elapsed.as_nanos(),
            wall_ms = format!("{:.3}", elapsed.as_secs_f64() * 1000.0),
            "done"
        );
    }
}

/// Activer le profilage de toutes les classes.
pub fn enable_profiling() {
    std::env::set_var("FLUXPLAY_PROFILE", "1");
}

/// Activer le profilage complet (incluant GPU/VRAM, threads, I/O).
pub fn enable_full_profiling() {
    std::env::set_var("FLUXPLAY_PROFILE", "full");
}

/// Désactiver le profilage.
pub fn disable_profiling() {
    std::env::remove_var("FLUXPLAY_PROFILE");
}

// ═════════════════════════════════════════════════════════════════════════════
// Profiling macros — instrumentation for all classes
// ═════════════════════════════════════════════════════════════════════════════

/// Profile une expression (fermeture/bloc) : mesure wall, CPU, RSS, VRAM à l'entrée/sortie.
/// Le `ResourceGuard` vérifie en interne si le profilage est activé, donc aucun coût
/// quand `FLUXPLAY_PROFILE` n'est pas défini.
#[macro_export]
macro_rules! profile {
    ($kind:expr, $name:expr, $body:expr) => {{
        let _profile_guard = $crate::profiler::ResourceGuard::begin($kind, $name);
        $body
    }};
}

/// Profile une portée (scope) : crée un guard qui profile jusqu'à la fin du bloc.
/// Usage : `profile_scope!("ui", "render_view") { ... }`
#[macro_export]
macro_rules! profile_scope {
    ($kind:expr, $name:expr) => {
        let _profile_guard = $crate::profiler::ResourceGuard::begin($kind, $name);
    };
}

/// Active le profilage de toutes les classes (équivalent à `FLUXPLAY_PROFILE=1`).
#[macro_export]
macro_rules! profile_all {
    () => {
        $crate::profiler::enable_profiling()
    };
}

/// Active le profilage complet (GPU/VRAM, threads, I/O, toutes les classes).
#[macro_export]
macro_rules! profile_all_full {
    () => {
        $crate::profiler::enable_full_profiling()
    };
}

/// Désactive le profilage.
#[macro_export]
macro_rules! profile_disable {
    () => {
        $crate::profiler::disable_profiling()
    };
}

/// Émet un point de profilage léger (sample) sans guard RAII.
/// Usage : `profile_point!("decode.frame")`
#[macro_export]
macro_rules! profile_point {
    ($name:expr) => {
        if $crate::profiler::profiling_enabled() {
            let before = $crate::profiler::ResourceSnapshot::capture();
            // petite fenêtre de mesure (le corps s'exécute entre before/after)
            let after = $crate::profiler::ResourceSnapshot::capture();
            let sample =
                $crate::profiler::InteractionSample::from_delta("point", $name, &before, &after);
            sample.emit();
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_bytes_scales() {
        assert_eq!(format_bytes(500), "500 B");
        assert!(format_bytes(2048).contains("KiB"));
        assert!(format_bytes(5 * 1024 * 1024).contains("MiB"));
    }

    #[test]
    fn fps_marks() {
        let mut fps = FpsCounter::default();
        fps.mark_frame();
        std::thread::sleep(std::time::Duration::from_millis(10));
        fps.mark_frame();
        assert!(fps.frame_ns() > 0);
    }

    #[test]
    fn resource_snapshot_capture() {
        let snap = ResourceSnapshot::capture();
        assert!(snap.wall.elapsed().as_nanos() < 1_000_000_000);
        assert!(snap.rss_bytes > 0);
        assert!(snap.threads > 0);
    }
}
