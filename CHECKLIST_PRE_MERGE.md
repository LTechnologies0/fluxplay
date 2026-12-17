# Checklist de pré-merge — FluxPlay (embed natif FFmpeg / libmpv dans Iced)

Cette checklist doit être vérifiée **avant chaque merge sur `main`** et **avant chaque tag de release** `v*`. Elle couvre le code Rust, le code C (embed FFmpeg), la liaison native (libmpv / libav\*), le rpath, et la CI.

---

## 1. Qualité du code (toujours)

| # | Vérification | Commande | Bloquant |
|---|-------------|----------|----------|
| 1.1 | Format Rust | `cargo fmt --check --workspace` | ✅ |
| 1.2 | Clippy strict (toutes crates, tous targets) | `cargo clippy --workspace --all-targets -- -D warnings` | ✅ |
| 1.3 | Check workspace (dégradé, pas de lib C) | `cargo check --workspace` | ✅ |
| 1.4 | Check avec features natives (Linux, si libmpv-dev + ffmpeg-dev installés) | `cargo check -p fluxplay --features native-player` | ✅ |
| 1.5 | Clippy natif strict | `cargo clippy -p fluxplay --features native-player -- -D warnings` | ✅ |
| 1.6 | Tests unitaires (headless sous Xvfb sur Linux) | `xvfb-run -a cargo test --workspace` | ✅ |
| 1.7 | Aucun warning nouveau introduit | Comparer avec la branche `main` | ⚠️ |

> **Note** : les warnings préexistants (`ensure_cached`, `dock_fill` non utilisés) sont connus et non liés à l'embed natif. Ne pas en ajouter de nouveaux.

---

## 2. Embed natif — libmpv (Rust + FFI)

| # | Vérification | Commentaire |
|---|-------------|-------------|
| 2.1 | `fluxplay_has_libmpv` émis par `build.rs` quand libmpv trouvé | Vérifier les logs `cargo build -vv` |
| 2.2 | `vo=libmpv` utilisé en desktop soft-RGBA (défaut) | `start_libmpv` dans `backend.rs` |
| 2.3 | `SoftPump` rend hors thread UI (jamais de blocage iced) | `soft_pump.rs` — `try_lock` uniquement sur le thread UI |
| 2.4 | `/DELOAD:libmpv-2.dll` sur Windows (exe démarre sans la DLL) | `fluxplay/build.rs` + `fluxplay-player/build.rs` |
| 2.5 | Rpath relatif `$ORIGIN/lib` (Linux) / `@loader_path/lib` (macOS) émis **une seule fois** | Dans `fluxplay/build.rs` uniquement (pas de doublon dans `fluxplay-player/build.rs`) |
| 2.6 | `libmpv-2.dll` présente à côté de `fluxplay.exe` (Windows release) | `scripts/fetch-libmpv-windows.ps1` |

---

## 3. Embed natif — FFmpeg / libav\* (Rust + C embed)

| # | Vérification | Commentaire |
|---|-------------|-------------|
| 3.1 | `fluxplay_has_ffmpeg` émis **uniquement** si headers et libs partagent la même ABI majeure | `build.rs` : `include_dir_ok` + `ffmpeg_abi_ok` |
| 3.2 | `ffmpeg_embed.c` compile sans `cuda.h` (CUDA résolu par `dlopen` à l'exécution) | `hwcontext_cuda.h` retiré, `AVCUDADeviceContext` défini manuellement |
| 3.3 | Libs FFmpeg bundlées à côté du binaire (Linux release) | `scripts/bundle-ffmpeg.sh` |
| 3.4 | `patchelf --set-rpath '$ORIGIN'` sur chaque `.so` bundlé (transitive deps) | `bundle-ffmpeg.sh` |
| 3.5 | `LD_LIBRARY_PATH=lib/ ldd fluxplay` ne montre aucun `not found` | Vérification CI `release-desktop.yml` |
| 3.6 | FFmpeg natif = **Linux desktop uniquement** (macOS/Windows : libmpv ou fallback CLI) | Choix de conception documenté dans `build.rs` |

---

## 4. Liaison dynamique & portabilité (rpath)

| # | Vérification | Commentaire |
|---|-------------|-------------|
| 4.1 | Binaire Linux a rpath `$ORIGIN/lib` | `readelf -d fluxplay \| grep RPATH` / `RUNPATH` |
| 4.2 | Binaire macOS a rpath `@loader_path/lib` | `otool -l fluxplay \| grep LC_RPATH` |
| 4.3 | Chaque `.so` dans `lib/` a rpath `$ORIGIN` (pour résolution entre siblings) | `patchelf --set-rpath '$ORIGIN' lib/*.so*` |
| 4.4 | Aucun chemin absolu de la machine de build n'est baked dans le binaire release | Éviter `cargo:rustc-link-arg=-Wl,-rpath,/home/...` dans le build final |
| 4.5 | `/DELOAD` utilisé sur Windows (pas de rpath sur Windows) | `fluxplay/build.rs` |

---

## 4. Embed natif — libmpv / FFmpeg — arrêt propre (use-after-free)

| # | Vérification | Commentaire |
|---|-------------|-------------|
| 4.4 | `FfmpegPump` / `SoftPump` : le thread est **joint** (`join()`) avant la libération du décodeur | `ffmpeg_pump.rs` / `soft_pump.rs` — `stop_inner()` fait `join()` au lieu de `mem::forget(join)` |
| 4.5 | `NativePlayer::stop` : pump arrêté **avant** `drop(LibFfmpeg)` / `mpv.shutdown()` | `backend.rs` — ordre `self.ff_pump = None` avant `self.libffmpeg.take()` ; `stop_soft_pump()` avant `libmpv.take()` |
| 4.6 | Aucun segfault à l'arrêt du lecteur (test manuel avec un fichier vidéo) | Ouvrir une vidéo, fermer le lecteur, vérifier absence de `Erreur de segmentation` |


| # | Vérification | Fichier |
|---|-------------|---------|
| 5.1 | Job `fmt` : `cargo fmt --check --workspace` | `.github/workflows/ci.yml` |
| 5.2 | Job `linux` : `clippy -- -D warnings`, tests sous `xvfb-run` | `.github/workflows/ci.yml` |
| 5.3 | Job `linux-native` : installe `libmpv-dev` + `ffmpeg-dev`, check avec `--features native-player` | `.github/workflows/ci.yml` |
| 5.4 | Job `macos` et `windows` : `clippy -- -D warnings` | `.github/workflows/ci.yml` |
| 5.5 | Job Android : `cargo check` pour `fluxplay-core` et `fluxplay-android` sur `aarch64-linux-android` | `.github/workflows/ci.yml` |
| 5.6 | Release Linux : vérifie `ldd` sans `not found` après bundling | `.github/workflows/release-desktop.yml` |
| 5.7 | Release Windows : vérifie présence de `libmpv-2.dll` | `.github/workflows/release-desktop.yml` |
| 5.8 | `Swatinem/rust-cache@v2` utilisé avec clé spécifique par cible | Les deux workflows |
| 5.9 | `continue-on-error: false` sur le build desktop (tous doivent réussir) | `release-desktop.yml` |
| 5.10 | Paquetages optionnels (deb/rpm/etc.) en `continue-on-error: true` | `release-desktop.yml` |

---

## 6. Release (`git tag v*`)

| # | Vérification | Commentaire |
|---|-------------|-------------|
| 6.1 | Tous les artefacts desktop buildent (Linux x86_64 + aarch64, macOS aarch64, Windows x86_64) | Matrice `release-desktop.yml` |
| 6.2 | `FLUXPLAY_REQUIRE_LIBMPV=1` sur Linux release | Force le natif libmpv |
| 6.3 | `FLUXPLAY_REQUIRE_FFMPEG=1` sur Linux release | Force le natif FFmpeg |
| 6.4 | `lib/` copié dans l'archive `.tar.gz` / `.zip` | `release-desktop.yml` Package steps |
| 6.5 | SHA256SUMS généré pour tous les artefacts | `release-desktop.yml` Release step |

---

## 7. Check rapide avant push (one-liner)

Sur une machine Linux avec `libmpv-dev` et `ffmpeg-dev` installés :

```bash
# 1. Format
cargo fmt --check --workspace

# 2. Clippy strict
cargo clippy --workspace --all-targets -- -D warnings

# 3. Check dégradé
cargo check --workspace

# 4. Check natif (embed libmpv + FFmpeg)
cargo check -p fluxplay --features native-player
cargo clippy -p fluxplay --features native-player -- -D warnings

# 5. Build release + vérification des libs
cargo build -p fluxplay --release --features native-player
LD_LIBRARY_PATH=target/release/lib ldd target/release/fluxplay | grep -E 'libmpv|libav'
# → doit lister les libs, AUCUN "not found"

# 6. Tests headless
xvfb-run -a cargo test --workspace
```

---

## 8. Si une régression est détectée

| Symptôme | Cause probable | Fichier à corriger |
|----------|---------------|--------------------|
| `cargo check -p fluxplay --features native-player` échoue sur le C | `ffmpeg_embed.c` inclut `hwcontext_cuda.h` sans `cuda.h` | `crates/fluxplay-player/native/ffmpeg_embed.c` |
| `fluxplay_has_ffmpeg` non émis malgré FFmpeg installé | Mismatch ABI headers/libs | `crates/fluxplay-player/build.rs` (`include_dir_ok`) |
| Binaire release ne trouve pas `libmpv.so` au runtime | Rpath manquant ou en double | `crates/fluxplay/build.rs` / `crates/fluxplay-player/build.rs` |
| `ldd` montre `not found` sur un `.so` bundlé | `patchelf --set-rpath '$ORIGIN'` manqué | `scripts/bundle-ffmpeg.sh` |
| Windows : `fluxplay.exe` ne démarre pas sans `libmpv-2.dll` | `/DELOAD` absent | `crates/fluxplay/build.rs` |
| Segfault à l'arrêt du lecteur (après `LibFfmpeg closed` / `LibMpv shutdown`) | Thread pump accède au décodeur après `free` (use-after-free) | `ffmpeg_pump.rs` / `soft_pump.rs` (`stop_inner` doit faire `join()`) |

---

## Références (bonnes pratiques observées)

- [Cargo Book — Build Scripts](https://doc.rust-lang.org/cargo/reference/build-scripts.html) — `rustc-link-lib`, `rustc-link-search`, `rustc-link-arg`
- [ffmpeg-sys build.rs](https://docs.rs/crate/ffmpeg-sys/latest/source/build.rs) — découverte 3 niveaux (`FFMPEG_DIR` → pkg-config → build from source)
- [mpv-prebuilt](https://github.com/jason-yau/mpv-prebuilt) — `$ORIGIN` rpath sur les `.so` bundlés, `RUNPATH` vs `RPATH`
- [Concat build-app.yml](https://git.xszz.org/jub0t/concat) — `--disable-new-dtags`, `$ORIGIN/lib` rpath, FFmpeg dev libs sur CI
- [Iced 0.14 Dependencies](https://docs.rs/crate/iced/latest/source/DEPENDENCIES.md) — `libxkbcommon-dev`, `libwayland-dev`, `libasound2-dev`, `libgl1-mesa-dev`, `libgtk-3-dev`, `pkg-config` sur Linux
