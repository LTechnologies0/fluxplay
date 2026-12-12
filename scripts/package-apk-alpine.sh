#!/usr/bin/env bash
# Construire un paquet .apk Alpine Linux (apk) pour FluxPlay.
# Attention : c'est le format paquets Alpine (APK), NON l'APK Android.
# Usage: scripts/package-apk-alpine.sh [path-to-fluxplay-binary]
# Dépendances : abuild (alpine-sdk) — sur runner Alpine uniquement.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

BIN="${1:-"$ROOT/target/release/fluxplay"}"
if [[ ! -f "$BIN" ]]; then
  echo "ERREUR: binaire introuvable: $BIN" >&2
  echo "Construire d'abord: cargo build -p fluxplay --release" >&2
  exit 1
fi

OUT_DIR="$(cd "$(dirname "$BIN")" && pwd)"
PKG_NAME="fluxplay"
PKG_VERSION="${PKG_VERSION:-0.4.0}"
PKG_REL="${PKG_REL:-0}"
BUILD_ROOT="$ROOT/target/pkg/apk"

echo "==> Construction .apk Alpine $PKG_NAME $PKG_VERSION-r$PKG_REL"

rm -rf "$BUILD_ROOT"; mkdir -p "$BUILD_ROOT/src"
APKBUILD="$BUILD_ROOT/src/APKBUILD"

cat > "$APKBUILD" <<EOF
pkgname=$PKG_NAME
pkgver=$PKG_VERSION
pkgrel=$PKG_REL
pkgdesc="FluxPlay - Lecteur IPTV multimédia cross-platform (mpv/FFmpeg)"
url="https://github.com/LTechnologies0/fluxplay"
arch="all"
license="MIT"
depends="libmpv ffmpeg gtk+3.0 libxkbcommon wayland libgl libasound"
makedepends=""
source="fluxplay-\${pkgver}::file://$BIN"
builddir="\$srcdir"

package() {
  mkdir -p "\$pkgdir/usr/bin" "\$pkgdir/opt/fluxplay/lib"
  install -m 0755 fluxplay-\${pkgver} "\$pkgdir/usr/bin/fluxplay"
  if [ -d "$OUT_DIR/lib" ]; then
    cp -a "$OUT_DIR/lib/." "\$pkgdir/opt/fluxplay/lib/"
  fi
  install -d "\$pkgdir/usr/share/applications"
  install -m 0644 "$ROOT/packaging/fluxplay.desktop" \
    "\$pkgdir/usr/share/applications/fluxplay.desktop"
  if [ -f "$ROOT/crates/fluxplay/assets/fluxplay-256.png" ]; then
    install -d "\$pkgdir/usr/share/icons/hicolor/256x256/apps"
    install -m 0644 "$ROOT/crates/fluxplay/assets/fluxplay-256.png" \
      "\$pkgdir/usr/share/icons/hicolor/256x256/apps/fluxplay.png"
  fi
}
EOF

if command -v abuild >/dev/null 2>&1; then
  ( cd "$BUILD_ROOT/src" && abuild -r )
  echo "OK: paquets apk dans $BUILD_ROOT"
  find "$BUILD_ROOT" -name '*.apk' -exec sh -c '
    for f; do echo "   $f"; sha256sum "$f" > "$f.sha256"; done' _ {} +
else
  echo "WARN: abuild introuvable (runner Alpine requis). APKBUILD généré dans $APKBUILD." >&2
fi
