//! Shared logging helpers for all FluxPlay crates.
//!
//! Levels (via `tracing`):
//! - **TRACE** — fine-grained flow (`RUST_LOG=…=trace`)
//! - **PROFILER** — timing / CPU / RSS / FPS (`target: "profiler"`, or `FLUXPLAY_PROFILE=1`)
//! - **DEBUG** — operational detail
//! - **INFO** — milestones
//! - **WARN** — recoverable failures
//! - **ERROR** — hard failures
//!
//! EnvFilter default when `RUST_LOG` is unset.
/// Keep hot paths quiet — enable `FLUXPLAY_PROFILE=1` / `profiler=info` when measuring.
///
/// Verbose native backends (libmpv / libav*):
/// ```text
/// FLUXPLAY_VERBOSE=1 cargo run -p fluxplay
/// # or fine-grained:
/// FLUXPLAY_MPV_LOG=debug FLUXPLAY_FFMPEG_LOG=debug \
///   RUST_LOG=fluxplay=debug,fluxplay_player=debug,iced=info,iced_winit=info \
///   cargo run -p fluxplay
/// ```
/// Logs: stderr + `/tmp/fluxplay-mpv-verbose.log` (libmpv/CLI when verbose).
///
/// Quiet production-ish default (`FLUXPLAY_QUIET=1` forces this even if FULL would apply).
pub const DEFAULT_ENV_FILTER: &str = concat!(
    "fluxplay=info,",
    "fluxplay_core=info,",
    "fluxplay_providers=info,",
    "fluxplay_player=info,",
    "fluxplay_ffi=info,",
    "fluxplay::net=info"
);

/// Full diagnostic filter: every FluxPlay crate + major deps (deps capped to avoid naga flood).
/// Used when `RUST_LOG` is unset and `FLUXPLAY_FULL_LOGS=1`.
pub const FULL_ENV_FILTER: &str = concat!(
    "fluxplay=debug,",
    "fluxplay_core=debug,",
    "fluxplay_providers=debug,",
    "fluxplay_player=debug,",
    "fluxplay_ffi=debug,",
    "fluxplay::ui=debug,",
    "fluxplay::net=debug,",
    "fluxplay::icons=debug,",
    "fluxplay::images=debug,",
    "fluxplay::android=debug,",
    "fluxplay::boot=debug,",
    "iced=info,",
    "iced_winit=info,",
    "iced_wgpu=info,",
    "iced_runtime=info,",
    "iced_graphics=info,",
    "wgpu=info,",
    "wgpu_core=warn,",
    "wgpu_hal=warn,",
    "naga=warn,",
    "reqwest=info,",
    "hyper=info,",
    "h2=warn,",
    "tower=info,",
    "tokio=info,",
    "mio=warn,",
    "rustls=info,",
    "calloop=warn,",
    "sctk=warn,",
    "profiler=trace"
);

/// Opt-in full diagnostics (`FLUXPLAY_FULL_LOGS=1`): FULL_ENV_FILTER + native verbose
/// seeding. Off by default — debug/trace logging and per-frame profiling cost CPU and RAM.
/// `FLUXPLAY_QUIET=1` always wins.
pub fn full_logs_enabled() -> bool {
    let truthy = |k: &str| {
        matches!(
            std::env::var(k).ok().as_deref(),
            Some("1") | Some("true") | Some("yes") | Some("on")
        )
    };
    truthy("FLUXPLAY_FULL_LOGS") && !truthy("FLUXPLAY_QUIET")
}

/// Emit a **profiler** line (TRACE on target `profiler`).
#[macro_export]
macro_rules! profiler {
    ($($tt:tt)*) => {
        ::tracing::trace!(target: "profiler", $($tt)*)
    };
}

/// Instant elapsed helper for ad-hoc profiler logs (wall + CPU + RSS when enabled).
pub struct Stopwatch {
    inner: crate::profiler::ResourceStopwatch,
}

impl Stopwatch {
    pub fn start(name: &'static str) -> Self {
        Self {
            inner: crate::profiler::ResourceStopwatch::start(name),
        }
    }

    pub fn lap(&self, step: &str) {
        self.inner.lap(step);
    }
}

/// Re-export profiler items for convenience.
pub use crate::profiler::{
    disable_profiling, enable_full_profiling, enable_profiling, format_bytes, format_bytes_signed,
    profile_class, profile_class_enabled, profile_start, profiling_enabled, profiling_full,
    FpsCounter, GuiProfiler, InteractionGuard, InteractionSample, ProcSnapshot, ResourceGuard,
    ResourceSnapshot, ResourceStopwatch,
};
