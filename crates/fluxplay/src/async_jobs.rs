//! Shared async job progress (atomics) + chunked `spawn_blocking` helpers.
//! Keeps iced `update` off heavy SQLite / CPU work while reporting precise progress.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// Default row batch size for chunked SQLite upserts / index builds.
pub const DEFAULT_CHUNK: usize = 4_000;

/// Lock-free progress pair for status bar / logs.
#[derive(Debug, Default)]
pub struct JobProgress {
    pub done: AtomicU64,
    pub total: AtomicU64,
}

impl JobProgress {
    pub fn new(total: u64) -> Self {
        Self {
            done: AtomicU64::new(0),
            total: AtomicU64::new(total),
        }
    }

    pub fn set_total(&self, total: u64) {
        self.total.store(total, Ordering::Relaxed);
    }

    pub fn reset(&self, total: u64) {
        self.total.store(total, Ordering::Relaxed);
        self.done.store(0, Ordering::Relaxed);
    }

    pub fn add_done(&self, n: u64) {
        self.done.fetch_add(n, Ordering::Relaxed);
    }

    pub fn set_done(&self, n: u64) {
        self.done.store(n, Ordering::Relaxed);
    }

    pub fn tick(&self) {
        self.done.fetch_add(1, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> (u64, u64) {
        (
            self.done.load(Ordering::Relaxed),
            self.total.load(Ordering::Relaxed),
        )
    }

}

/// Process-wide job meters (UI reads snapshots; workers bump atomics).
#[derive(Debug, Clone, Default)]
pub struct JobMeters {
    pub ingest: Arc<JobProgress>,
    pub browse_index: Arc<JobProgress>,
    pub images: Arc<JobProgress>,
    pub browse_gen: Arc<AtomicU64>,
}

impl JobMeters {
    pub fn new() -> Self {
        Self {
            ingest: Arc::new(JobProgress::new(0)),
            browse_index: Arc::new(JobProgress::new(0)),
            images: Arc::new(JobProgress::new(0)),
            browse_gen: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn bump_browse_gen(&self) -> u64 {
        self.browse_gen.fetch_add(1, Ordering::Relaxed) + 1
    }

    pub fn browse_gen(&self) -> u64 {
        self.browse_gen.load(Ordering::Relaxed)
    }

}

/// Run CPU-bound work on Tokio's blocking pool.
pub async fn run_blocking<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| format!("spawn_blocking: {e}"))
}
