//! Disk-backed cache + shared HTTP client for Xtream `player_api` calls.
//! Cuts 429 / "too many requests" by serving stale JSON and limiting concurrency.
//!
//! **Toutes les opérations disque sont asynchrones (`tokio::fs`) pour ne jamais
//! bloquer le runtime Tokio.** Les appels sync publics du passé (`get_fresh`,
//! `get_stale`, `put`, `clear_all`) sont devenus `async`.

use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fluxplay_core::Stopwatch;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::fs;
use tokio::io::AsyncWriteExt;
use tokio::sync::Semaphore;
use tracing::{debug, error, trace, warn};

use crate::{ProviderError, Result};

pub use crate::http_client::{
    app_http, apply_network_settings, current_network_settings, probe_dns, set_socks_proxy,
    shared_http, socks_proxy,
};

/// Max simultaneous portal HTTP calls (auth + catalog + EPG share this).
/// 2 unlocks real overlap for `tokio::join!` dumps while staying panel-friendly.
const PORTAL_CONCURRENCY: usize = 2;

static PORTAL_SEM: OnceLock<Semaphore> = OnceLock::new();

fn portal_sem() -> &'static Semaphore {
    PORTAL_SEM.get_or_init(|| {
        debug!(slots = PORTAL_CONCURRENCY, "portal semaphore created");
        Semaphore::new(PORTAL_CONCURRENCY)
    })
}

pub async fn with_portal_limit<T, F, Fut>(f: F) -> Result<T>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<T>>,
{
    let _prof = Stopwatch::start("portal_limit");
    trace!("acquiring portal semaphore");
    let _permit = portal_sem()
        .acquire()
        .await
        .map_err(|_| {
            error!("portal semaphore closed");
            ProviderError::Message("portal semaphore closed".into())
        })?;
    trace!("portal semaphore acquired");
    f().await
}

fn cache_root() -> PathBuf {
    if let Some(over) = CACHE_ROOT_OVERRIDE.get() {
        return over.clone();
    }
    let base = dirs::cache_dir().unwrap_or_else(std::env::temp_dir);
    base.join("fluxplay").join("xtream-api")
}

static CACHE_ROOT_OVERRIDE: OnceLock<PathBuf> = OnceLock::new();

/// Point Xtream disk cache at app-private storage (Android `internal_data`).
pub fn set_cache_root(path: PathBuf) {
    let _ = CACHE_ROOT_OVERRIDE.set(path);
}

fn hash_key(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p.as_bytes());
        h.update([0u8]);
    }
    hex::encode(h.finalize())
}

/// Stable cache key for a portal user + action (+ optional extras like category_id).
pub fn key(portal: &str, user: &str, action: &str, extras: &[&str]) -> String {
    let mut parts = vec![portal, user, action];
    parts.extend_from_slice(extras);
    let k = hash_key(&parts);
    trace!(%action, extras = extras.len(), key_prefix = &k[..8.min(k.len())], "cache key");
    k
}

pub fn ttl_for_action(action: Option<&str>) -> Duration {
    match action {
        None => Duration::from_secs(2 * 3600), // auth
        Some("get_live_categories")
        | Some("get_vod_categories")
        | Some("get_series_categories") => Duration::from_secs(24 * 3600),
        Some("get_live_streams") => Duration::from_secs(12 * 3600),
        Some("get_vod_streams") | Some("get_series") => Duration::from_secs(12 * 3600),
        Some("get_series_info") | Some("get_vod_info") => Duration::from_secs(24 * 3600),
        Some("get_short_epg") | Some("get_simple_data_table") => Duration::from_secs(45 * 60),
        _ => Duration::from_secs(6 * 3600),
    }
}

fn path_for(key: &str) -> PathBuf {
    cache_root().join(format!("{key}.json"))
}

fn meta_path(key: &str) -> PathBuf {
    cache_root().join(format!("{key}.meta"))
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Read cached JSON if younger than `ttl`. If expired, returns `None` (caller may still use stale).
pub async fn get_fresh(key: &str, ttl: Duration) -> Option<Value> {
    let (value, age) = read_entry(key).await?;
    if age <= ttl.as_secs() {
        debug!(%key, age_secs = age, "xtream cache hit");
        Some(value)
    } else {
        debug!(%key, age_secs = age, ttl_secs = ttl.as_secs(), "xtream cache expired");
        None
    }
}

/// Stale-but-present entry (for 429 fallback).
pub async fn get_stale(key: &str) -> Option<Value> {
    let entry = read_entry(key).await.map(|(v, age)| {
        debug!(%key, age_secs = age, "xtream stale cache available");
        v
    });
    if entry.is_none() {
        trace!(%key, "xtream stale cache miss");
    }
    entry
}

async fn read_entry(key: &str) -> Option<(Value, u64)> {
    let path = path_for(key);
    let meta = meta_path(key);
    let stored = fs::read_to_string(&meta).await.ok()?.parse::<u64>().ok()?;
    let age = now_secs().saturating_sub(stored);
    let bytes = fs::read(&path).await.ok()?;
    let value = serde_json::from_slice(&bytes).ok()?;
    Some((value, age))
}

/// Write via a unique temp file + rename, so a concurrent reader (or a crash
/// mid-write) never sees a truncated entry. The `.meta` rename lands last:
/// it is the freshness witness `read_entry` trusts.
async fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("tmp{}-{seq}", std::process::id()));
    let write = async {
        let mut f = fs::File::create(&tmp).await?;
        f.write_all(bytes).await?;
        f.sync_data().await?;
        drop(f);
        fs::rename(&tmp, path).await
    };
    match write.await {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = fs::remove_file(&tmp).await;
            Err(e)
        }
    }
}

/// Write a cache entry asynchronously. Never blocks the Tokio runtime.
pub async fn put(key: &str, value: &Value) {
    let root = cache_root();
    if let Err(e) = fs::create_dir_all(&root).await {
        warn!(error = %e, "xtream cache mkdir failed");
        return;
    }
    let path = path_for(key);
    let meta = meta_path(key);
    match serde_json::to_vec(value) {
        Ok(bytes) => {
            if let Err(e) = write_atomic(&path, &bytes).await {
                warn!(error = %e, "xtream cache write failed");
                return;
            }
            if let Err(e) = write_atomic(&meta, now_secs().to_string().as_bytes()).await {
                warn!(error = %e, "xtream cache meta write failed");
                return;
            }
            trace!(%key, "xtream cache put");
        }
        Err(e) => warn!(error = %e, "xtream cache serialize failed"),
    }
}

/// After HTTP 429, keep the portal quiet so the next call does not extend the ban.
static PORTAL_QUIET_UNTIL_MS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Remember that the portal refused a call. Background calls must not hit it yet.
pub fn note_portal_backoff() {
    let until = now_ms().saturating_add(30_000);
    let _ = PORTAL_QUIET_UNTIL_MS.try_update(
        std::sync::atomic::Ordering::Relaxed,
        std::sync::atomic::Ordering::Relaxed,
        |cur| Some(cur.max(until)),
    );
    warn!(quiet_secs = 30, "portal backoff");
}

pub fn portal_quiet_remaining() -> Duration {
    let until = PORTAL_QUIET_UNTIL_MS.load(std::sync::atomic::Ordering::Relaxed);
    let now = now_ms();
    if until > now {
        Duration::from_millis(until - now)
    } else {
        Duration::ZERO
    }
}

/// Block until the quiet window opened by a 429 has elapsed.
pub async fn wait_portal_quiet() {
    let wait = portal_quiet_remaining();
    if !wait.is_zero() {
        debug!(wait_ms = wait.as_millis() as u64, "waiting out portal backoff");
        tokio::time::sleep(wait).await;
    }
}

/// Drop all cached Xtream API responses (manual reload). Asynchronous.
pub async fn clear_all() {
    let _prof = Stopwatch::start("xtream_cache_clear");
    let root = cache_root();
    if root.is_dir() {
        match fs::remove_dir_all(&root).await {
            Ok(()) => debug!(path = %root.display(), "xtream API cache cleared"),
            Err(e) => warn!(error = %e, path = %root.display(), "xtream cache clear failed"),
        }
    } else {
        debug!("xtream API cache already empty");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn put_then_get_fresh_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        CACHE_ROOT_OVERRIDE.set(tmp.path().to_path_buf()).ok();
        let key = "test-portal|test-user|get_live_streams|";
        let v = serde_json::json!({"ok": true});
        put(key, &v).await;
        let got = get_fresh(key, Duration::from_secs(60)).await;
        assert!(got.is_some());
    }
}
