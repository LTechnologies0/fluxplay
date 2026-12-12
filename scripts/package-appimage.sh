#!/usr/bin/env bash
# Construire une AppImage pour FluxPlay (linuxdeploy + appimagetool).
# Usage: scripts/package-appimage.sh [path-to-fluxplay-binary]
# Dépendances : linuxdeploy, appimagetool, patchelf (runner Linux).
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
APPDIR="$ROOT/target/pkg/appimage/fluxplay.AppDir"
APP_IMAGE_OUT="$ROOT/dist/fluxplay-0.4.0-x86_64.AppImage"

echo "==> Construction AppImage depuis $BIN"

rm -rf "$APPDIR"; mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/lib" "$APPDIR/usr/share/applications" "$APPDIR/usr/share/icons/hicolor/256x256/apps" "$APPDIR/usr/share/metainfo"

# Binaire + libs
install -m 0755 "$BIN" "$APPDIR/usr/bin/fluxplay"
if [[ -d "$OUT_DIR/lib" ]]; then
  cp -a "$OUT_DIR/lib/." "$APPDIR/usr/lib/"
fi

# Desktop + icône + metainfo
install -m 0644 packaging/fluxplay.desktop "$APPDIR/usr/share/applications/fluxplay.desktop"
if [[ -f "$ROOT/crates/fluxplay/assets/fluxplay-256.png" ]]; then
  install -m 0644 "$ROOT/crates/fluxplay/assets/fluxplay-256.png" \
    "$APPDIR/usr/share/icons/hicolor/256x256/apps/fluxplay.png"
  cp "$ROOT/crates/fluxplay/assets/fluxplay-256.png" "$APPDIR/fluxplay.png"
fi
if [[ -f packaging/fluxplay.xml ]]; then
  install -m 0644 packaging/fluxplay.xml "$APPDIR/usr/share/metainfo/app.fluxplay.FluxPlay.metainfo.xml"
  cp packaging/fluxplay.xml "$APPDIR/fluxplay.metainfo.xml"
fi

# Fichier .desktop à la racine de l'AppDir (convention AppImage)
cp packaging/fluxplay.desktop "$APPDIR/fluxplay.desktop"

mkdir -p "$ROOT/dist"

if command -v appimagetool >/dev/null 2>&1; then
  appimagetool "$APPDIR" "$APP_IMAGE_OUT"
elif command -v linuxdeploy >/dev/null 2>&1 && command -v appimagetool >/dev/null 2>&1; then
  linuxdeploy --appdir "$APPDIR" --output appimage
else
  echo "WARN: appimagetool/linuxdeploy introuvables. AppDir prêt dans $APPDIR." >&2
  echo "      Installer : https://github.com/AppImage/AppImageKit / linuxdeploy" >&2
  exit 0
fi

echo "OK: $APP_IMAGE_OUT"
sha256sum "$APP_IMAGE_OUT" > "$APP_IMAGE_OUT.sha256"
echo "   $(sha256sum "$APP_IMAGE_OUT" | cut -d' ' -f1)  $(basename "$APP_IMAGE_OUT")"
