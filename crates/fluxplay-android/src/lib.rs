//! FluxPlay Android entry — boots the same iced desktop UI via NativeActivity.

#[cfg(target_os = "android")]
#[no_mangle]
fn android_main(app: android_activity::AndroidApp) {
    if let Err(e) = fluxplay::run_android(app) {
        log::error!("FluxPlay iced exited: {e:?}");
    }
}

// Référence `fluxplay` sur les plateformes non-Android pour éviter
// l'avertissement "unused dependency" dans Cargo.toml (la dépendance est
// nécessaire pour activer les features `native-mpv` / `native-player`).
#[cfg(not(target_os = "android"))]
use fluxplay as _;
