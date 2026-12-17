//! FluxPlay core: models, playlist formats, stream URL schemes, and EPG types.

pub mod error;
pub mod log;
pub mod m3u;
pub mod models;
pub mod profiler;
pub mod protocol;
pub mod xmltv;

pub use error::{Error, Result};
pub use log::{full_logs_enabled, Stopwatch, DEFAULT_ENV_FILTER, FULL_ENV_FILTER};
pub use models::*;
pub use profiler::{disable_profiling, enable_full_profiling, enable_profiling};
pub use profiler::{
    format_bytes, format_bytes_signed, overlay_enabled, overlay_status_line, profile_class,
    profile_class_enabled, profile_start, profiling_enabled, profiling_full, FpsCounter,
    GuiProfiler, InteractionGuard, InteractionSample, ProcSnapshot, ResourceGuard,
    ResourceSnapshot, ResourceStopwatch,
};
pub use protocol::{DeliveryKind, IngestKind, StreamScheme, StreamUrl};
