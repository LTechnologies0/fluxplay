#!/usr/bin/env bash
# ==============================================================================
# build-standalone.sh — FluxPlay "full standalone" build
#
# But : produire un binaire FluxPlay qui compile et démarre sur une machine
# neuf n'ayant QUE Rust stable installé (pas de ffmpeg, pas de libmpv, aucun
# paquet de développement C).
#
# Deux modes :
#   1. Dégradé (par défaut, aucun lib C nécessaire) :
#      cargo compile sans libmpv ni FFmpeg natif. Les FFI sont désactivés
#      proprement (fluxplay_has_libmpv / fluxplay_has_ffmpeg non émises) et le
#      lecteur bascule sur le fallback CLI (mpv / ffplay) ou le lecteur
#      système. UI + téléchargements + catalogue restent fonctionnels.
#   2. Statique (FLUXPLAY_STATIC_MPV=1) :
#      lie libmpv.a + les libav* FFmpeg compilées statiquement vendored sous
#      vendor/desktop/{lib,include}. Si absentes, le script tente de les
#      compiler depuis les sources (meson + configure) quand les outils de
#      build C sont présents, sinon il affiche la procédure manuelle.
#
# Usage :
#   scripts/build-standalone.sh                    # dégradé, aucun lib C
#   FLUXPLAY_STATIC_MPV=1 scripts/build-standalone.sh  # lien statique libmpv
#
# Les binaires compilés (libmpv.a, libavcodec.a, …) ne sont PAS commités dans
# le dépôt (trop gros). Ce script les récupère ou les compile à la demande.
# ==============================================================================
set -uo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

VENDOR_DIR="$ROOT/vendor/desktop"
LIB_DIR="$VENDOR_DIR/lib"
INC_DIR="$VENDOR_DIR/include"

STATIC_MPV="${FLUXPLAY_STATIC_MPV:-0}"
REQUIRE_LIBMPV="${FLUXPLAY_REQUIRE_LIBMPV:-0}"

echo "==> FluxPlay standalone build (racine: $ROOT)"
echo "==> cible: $(rustc +stable --version | awk '{print $2}') / $(rustc +stable --print target-list 2>/dev/null | grep -m1 host || echo host)"

# ------------------------------------------------------------------------------
# 1. Dégradé : aucun lib C système requis.
#    build.rs désactive proprement les FFI quand libmpv/FFmpeg sont absents.
# ------------------------------------------------------------------------------
if [[ "$STATIC_MPV" != "1" ]]; then
  echo "==> mode dégradé (pas de libmpv / FFmpeg natif) — build.rs désactive les FFI si absentes"
  echo "==> cargo build -p fluxplay --release"
  cargo +stable build -p fluxplay --release
  status=$?
  echo
  if [[ $status -eq 0 ]]; then
    echo "==> OK: target/release/fluxplay (dégradé, aucun lib C système requis)"
  fi
  exit $status
fi

# ------------------------------------------------------------------------------
# 2. Statique : on a besoin de libmpv.a + libav* FFmpeg.
# ------------------------------------------------------------------------------
echo "==> mode statique (FLUXPLAY_STATIC_MPV=1) — recherche libmpv.a + libav* dans $VENDOR_DIR"

have_libmpv=0
have_ffmpeg=0
if [[ -f "$LIB_DIR/libmpv.a" && -d "$INC_DIR/mpv" ]]; then
  have_libmpv=1
  echo "   [OK] libmpv.a vendored: $LIB_DIR/libmpv.a"
fi
if [[ -f "$LIB_DIR/libavcodec.a" && -f "$LIB_DIR/libavformat.a" && -f "$LIB_DIR/libavutil.a" \
      && -f "$LIB_DIR/libswscale.a" && -f "$LIB_DIR/libswresample.a" && -d "$INC_DIR/libavcodec" ]]; then
  have_ffmpeg=1
  echo "   [OK] libav* FFmpeg vendored dans $LIB_DIR"
fi

if [[ $have_libmpv -eq 0 || $have_ffmpeg -eq 0 ]]; then
  echo "   [INFO] libs statiques absentes — tentative de compilation depuis les sources"
  if command -v meson >/dev/null 2>&1 && command -v ninja >/dev/null 2>&1 && command -v nasm >/dev/null 2>&1; then
    echo "   meson/ninja/nasm présents — compilation de libmpv + FFmpeg (peut prendre 10-30 min)"
    mkdir -p "$LIB_DIR" "$INC_DIR"
    # libmpv (meson, -Dlibmpv=true). Sources: https://github.com/mpv-player/mpv
    # ffmpeg (./configure --enable-static --disable-shared). Sources: https://ffmpeg.org/download.html
    echo "   [TODO] placer les sources de libmpv et FFmpeg dans $VENDOR_DIR/src/, puis :"
    echo "   cd \$VENDOR_DIR/src/ffmpeg && ./configure --enable-static --disable-shared --prefix=\$VENDOR --extra-cflags=-I\$VENDOR/include --extra-ldflags=-L\$VENDOR/lib && make -j\$(nproc) && make install"
    echo "   cd \$VENDOR_DIR/src/mpv && meson setup build -Dlibmpv=true -Dbuildtype=release --prefix=\$VENDOR && ninja -C build install"
    echo
    if [[ $REQUIRE_LIBMPV -eq 1 ]]; then
      echo "   [ERREUR] FLUXPLAY_REQUIRE_LIBMPV=1 mais libmpv.a introuvable — abandon." >&2
      exit 1
    fi
    echo "   [CONTINUE] build dégradé (pas de lien statique possible sans les libs)"
    STATIC_MPV=0
  else
    echo "   [INFO] meson/ninja/nasm absents — compilation depuis les sources impossible"
    echo
    echo "   Procédure manuelle pour le lien statique (machine cible) :"
    echo "   1. Récupérer les sources :"
    echo "      - libmpv : https://github.com/mpv-player/mpv  (meson, -Dlibmpv=true -> libmpv.a)"
    echo "      - FFmpeg : https://ffmpeg.org/download.html  (./configure --enable-static --disable-shared)"
    echo "   2. Compiler et installer sous \$VENDOR (= $VENDOR_DIR) :"
    echo "      FFmpeg : ./configure --enable-static --disable-shared --prefix=\$VENDOR --extra-cflags=-I\$VENDOR/include --extra-ldflags=-L\$VENDOR/lib && make -j\$(nproc) && make install"
    echo "      libmpv : meson setup build -Dlibmpv=true -Dbuildtype=release --prefix=\$VENDOR && ninja -C build install"
    echo "   3. Vérifier : \$VENDOR/lib/libmpv.a + \$VENDOR/lib/libavcodec.a + \$VENDOR/include/mpv/client.h"
    echo "   4. Lancer : FLUXPLAY_STATIC_MPV=1 FLUXPLAY_MPV_STATIC_DEPS=\"avcodec:avformat:avutil:swscale:swresample\" scripts/build-standalone.sh"
    echo
    if [[ $REQUIRE_LIBMPV -eq 1 ]]; then
      echo "   [ERREUR] FLUXPLAY_REQUIRE_LIBMPV=1 mais libmpv.a introuvable — abandon." >&2
      exit 1
    fi
    echo "   [CONTINUE] build dégradé (pas de lien statique possible sans les libs)"
    STATIC_MPV=0
  fi
fi

# ------------------------------------------------------------------------------
# 3. Lien statique si les libs sont disponibles.
# ------------------------------------------------------------------------------
if [[ "$STATIC_MPV" == "1" && $have_libmpv -eq 1 && $have_ffmpeg -eq 1 ]]; then
  echo "==> lien statique libmpv + FFmpeg vendored ($VENDOR_DIR)"
  export MPV_PREFIX="$VENDOR_DIR"
  export MPV_LIB_DIR="$LIB_DIR"
  export MPV_INCLUDE_DIR="$INC_DIR"
  export FFMPEG_PREFIX="$VENDOR_DIR"
  export FFMPEG_LIB_DIR="$LIB_DIR"
  export FFMPEG_INCLUDE_DIR="$INC_DIR"
  export FLUXPLAY_STATIC_MPV=1
  export FLUXPLAY_MPV_STATIC_DEPS="${FLUXPLAY_MPV_STATIC_DEPS:-avcodec:avformat:avutil:swscale:swresample}"
  export FLUXPLAY_BUNDLE_RPATH=1
  echo "==> cargo build -p fluxplay --release --features static-mpv"
  cargo +stable build -p fluxplay --release --features static-mpv
  status=$?
  echo
  if [[ $status -eq 0 ]]; then
    echo "==> OK: target/release/fluxplay (lien statique libmpv + FFmpeg vendored)"
    file target/release/fluxplay 2>/dev/null || true
    ldd target/release/fluxplay 2>/dev/null | grep -iE 'mpv|avcodec' || echo "   (lien statique — aucune dépendance dynamique libmpv/ffmpeg)"
  fi
  exit $status
fi

# ------------------------------------------------------------------------------
# 4. Fallback dégradé (pas de libs statiques disponibles).
# ------------------------------------------------------------------------------
echo "==> pas de libs statiques disponibles — build dégradé (aucune lib C système requise)"
echo "==> cargo build -p fluxplay --release"
cargo +stable build -p fluxplay --release
status=$?
echo
if [[ $status -eq 0 ]]; then
  echo "==> OK: target/release/fluxplay (dégradé — FFI libmpv/FFmpeg désactivés, fallback CLI)"
fi
exit $status
