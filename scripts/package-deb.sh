#!/usr/bin/env bash
# Construire un paquet .deb Debian/Ubuntu pour FluxPlay.
# Usage: scripts/package-deb.sh [path-to-fluxplay-binary]
# Dépendances : dpkg-deb (dpkg-dev)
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
PKG_ARCH="${PKG_ARCH:-amd64}"
BUILD_ROOT="$ROOT/target/pkg/deb"
STAGING="$BUILD_ROOT/staging"
DEBIAN="$STAGING/DEBIAN"

echo "==> Construction .deb $PKG_NAME $PKG_VERSION ($PKG_ARCH) depuis $BIN"

rm -rf "$BUILD_ROOT"
mkdir -p "$DEBIAN" \
  "$STAGING/usr/bin" \
  "$STAGING/opt/fluxplay/lib" \
  "$STAGING/usr/share/applications" \
  "$STAGING/usr/share/icons/hicolor/256x256/apps" \
  "$STAGING/usr/share/metainfo"

# --- Binaire ---
install -m 0755 "$BIN" "$STAGING/usr/bin/fluxplay"

# --- Librairies bundlées (libmpv + FFmpeg) si présentes ---
if [[ -d "$OUT_DIR/lib" ]]; then
  cp -a "$OUT_DIR/lib/." "$STAGING/opt/fluxplay/lib/"
  echo "   libs bundlées copiées dans opt/fluxplay/lib"
fi

# --- Entrée bureau ---
install -m 0644 packaging/fluxplay.desktop "$STAGING/usr/share/applications/fluxplay.desktop"

# --- Icône ---
if [[ -f "$ROOT/crates/fluxplay/assets/fluxplay-256.png" ]]; then
  install -m 0644 "$ROOT/crates/fluxplay/assets/fluxplay-256.png" \
    "$STAGING/usr/share/icons/hicolor/256x256/apps/fluxplay.png"
fi

# --- Metainfo / AppData ---
if [[ -f packaging/fluxplay.xml ]]; then
  install -m 0644 packaging/fluxplay.xml "$STAGING/usr/share/metainfo/app.fluxplay.FluxPlay.metainfo.xml"
fi

# --- control ---
cp packaging/control "$DEBIAN/control"
# Remplacer Version/Architecture par les valeurs de build si besoin (garder la source).
sed -i -e "s/^Version:.*/Version: $PKG_VERSION/" -e "s/^Architecture:.*/Architecture: $PKG_ARCH/" "$DEBIAN/control"

# Permissions des scripts de maintenance (si présents) — aucun par défaut.
chmod 0755 "$DEBIAN" 2>/dev/null || true

# --- dpkg-deb ---
DEB_OUT="$ROOT/dist/${PKG_NAME}_${PKG_VERSION}_${PKG_ARCH}.deb"
mkdir -p "$ROOT/dist"
dpkg-deb --root-owner-group -b "$STAGING" "$DEB_OUT"

echo "OK: $DEB_OUT"
dpkg-deb -I "$DEB_OUT" || true
dpkg-deb -c "$DEB_OUT" || true

# Checksum SHA256
( cd "$ROOT/dist" && sha256sum "$(basename "$DEB_OUT")" > "$(basename "$DEB_OUT").sha256" )
echo "   $(sha256sum "$DEB_OUT" | cut -d' ' -f1)  $(basename "$DEB_OUT")"
