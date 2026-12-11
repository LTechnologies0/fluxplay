//! C ABI for Android (JNI/UniFFI) and iOS (Swift) shells.
//!
//! Desktop apps use `fluxplay` (iced). Mobile apps link this crate and call
//! into playlist / EPG logic while decoding with ExoPlayer / AVPlayer.

use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Mutex, MutexGuard};

use fluxplay_core::m3u;
use fluxplay_core::models::PlaylistBundle;
use fluxplay_core::Stopwatch;
use fluxplay_player::{target_profile, Platform};
use tracing::{debug, error, info, warn};

static LAST_ERROR: Mutex<Option<CString>> = Mutex::new(None);
static BUNDLE_JSON: Mutex<Option<CString>> = Mutex::new(None);
static CHANNEL_COUNT: AtomicI32 = AtomicI32::new(0);

/// FFI entry points must never panic across the C boundary (release builds
/// use `panic = "abort"`): recover the guard from a poisoned lock instead
/// of unwrapping it — the payload is still a valid `Option<CString>`.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn set_err(msg: impl Into<String>) {
    let s = msg.into();
    warn!(%s, "ffi set_err");
    let c = CString::new(s).unwrap_or_else(|_| CString::new("error").unwrap());
    *lock(&LAST_ERROR) = Some(c);
}

/// Returns last error message (borrowed; valid until next call), or null.
#[no_mangle]
pub extern "C" fn fluxplay_last_error() -> *const c_char {
    lock(&LAST_ERROR)
        .as_ref()
        .map(|s| s.as_ptr())
        .unwrap_or(std::ptr::null())
}

/// Platform id: 0 linux, 1 macos, 2 windows, 3 android, 4 ios, 255 unknown.
#[no_mangle]
pub extern "C" fn fluxplay_platform_id() -> u32 {
    let id = match Platform::current() {
        Platform::Linux => 0,
        Platform::MacOs => 1,
        Platform::Windows => 2,
        Platform::Android => 3,
        Platform::Ios => 4,
        Platform::Unknown => 255,
    };
    debug!(id, "fluxplay_platform_id");
    id
}

/// Recommended native decoder name for this target (static C string).
#[no_mangle]
pub extern "C" fn fluxplay_recommended_decoder() -> *const c_char {
    let p = target_profile();
    let name = p.preferred_backends.first().copied().unwrap_or("external");
    info!(decoder = name, "fluxplay_recommended_decoder");
    match name {
        "mpv" => c"mpv".as_ptr(),
        "ffmpeg" => c"ffmpeg".as_ptr(),
        "exoplayer" => c"exoplayer".as_ptr(),
        "avplayer" => c"avplayer".as_ptr(),
        _ => c"external".as_ptr(),
    }
}

/// Parse M3U body → JSON playlist cached internally. Returns 0 on success.
///
/// # Safety
/// `body` must be a valid NUL-terminated UTF-8 C string.
#[no_mangle]
pub unsafe extern "C" fn fluxplay_parse_m3u(body: *const c_char) -> i32 {
    let _prof = Stopwatch::start("ffi_parse_m3u");
    if body.is_null() {
        set_err("null body");
        return -1;
    }
    let cstr = unsafe { CStr::from_ptr(body) };
    let text = match cstr.to_str() {
        Ok(s) => s,
        Err(e) => {
            set_err(e.to_string());
            return -2;
        }
    };
    debug!(bytes = text.len(), "fluxplay_parse_m3u");
    match m3u::parse_m3u(text, None) {
        Ok(bundle) => {
            let n = bundle.channels.len();
            let rc = store_bundle(bundle);
            if rc == 0 {
                info!(channels = n, "fluxplay_parse_m3u ok");
            }
            rc
        }
        Err(e) => {
            error!(error = %e, "fluxplay_parse_m3u failed");
            set_err(e.to_string());
            -3
        }
    }
}

fn store_bundle(bundle: PlaylistBundle) -> i32 {
    let channel_count = bundle.channels.len() as i32;
    match serde_json::to_string(&bundle) {
        Ok(json) => match CString::new(json) {
            Ok(c) => {
                *lock(&BUNDLE_JSON) = Some(c);
                CHANNEL_COUNT.store(channel_count, Ordering::Relaxed);
                0
            }
            Err(e) => {
                set_err(e.to_string());
                -4
            }
        },
        Err(e) => {
            set_err(e.to_string());
            -5
        }
    }
}

/// Pointer to last parsed playlist JSON (NUL-terminated). Valid until next parse.
#[no_mangle]
pub extern "C" fn fluxplay_playlist_json() -> *const c_char {
    lock(&BUNDLE_JSON)
        .as_ref()
        .map(|s| s.as_ptr())
        .unwrap_or(std::ptr::null())
}

/// Channel count of last parsed playlist. Counted once in `store_bundle` —
/// re-parsing the whole bundle JSON here just to count channels was wasteful.
#[no_mangle]
pub extern "C" fn fluxplay_channel_count() -> i32 {
    let n = CHANNEL_COUNT.load(Ordering::Relaxed);
    debug!(channels = n, "fluxplay_channel_count");
    n
}
