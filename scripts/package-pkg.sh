#!/usr/bin/env bash
# Construire un .pkg macOS (productbuild) pour FluxPlay. Runner macOS uniquement.
# Usage: scripts/package-pkg.sh [path-to-fluxplay-binary]
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "ERREUR: ce script s'exécute sur un runner macOS (productbuild)." >&2
  exit 1
fi

BIN="${1:-"$ROOT/target/release/fluxplay"}"
if [[ ! -f "$BIN" ]]; then
  echo "ERREUR: binaire introuvable: $BIN" >&2
  exit 1
fi

PKG_OUT="$ROOT/dist/FluxPlay-0.4.0-macos.pkg"
PKG_ROOT="$ROOT/target/pkg/pkgroot"
APP_CONTENTS="$PKG_ROOT/Applications/FluxPlay.app/Contents"

echo "==> Construction .pkg $PKG_OUT"

rm -rf "$PKG_ROOT" "$PKG_OUT"
mkdir -p "$(dirname "$PKG_OUT")"
mkdir -p "$APP_CONTENTS/MacOS" "$APP_CONTENTS/Resources" "$APP_CONTENTS/Frameworks"

cp packaging/Info.plist "$APP_CONTENTS/Info.plist"
install -m 0755 "$BIN" "$APP_CONTENTS/MacOS/fluxplay"

BIN_DIR="$(cd "$(dirname "$BIN")" && pwd)"
if [[ -d "$BIN_DIR/lib" ]]; then
  cp -a "$BIN_DIR/lib/." "$APP_CONTENTS/Frameworks/"
fi
if [[ -f "$ROOT/crates/fluxplay/assets/fluxplay.icns" ]]; then
  cp "$ROOT/crates/fluxplay/assets/fluxplay.icns" "$APP_CONTENTS/Resources/fluxplay.icns"
fi

# Identifier le bundle / produit
productbuild --root "$PKG_ROOT" \
  --identifier "app.fluxplay.macos" \
  --version "0.4.0" \
  "$PKG_OUT"

echo "OK: $PKG_OUT"
# macOS : sha256sum (coreutils) n'est pas garanti présent ; shasum -a 256 l'est.
if command -v sha256sum >/dev/null 2>&1; then
  (cd "$(dirname "$PKG_OUT")" && sha256sum "$(basename "$PKG_OUT")" > "$(basename "$PKG_OUT").sha256")
else
  (cd "$(dirname "$PKG_OUT")" && shasum -a 256 "$(basename "$PKG_OUT")" > "$(basename "$PKG_OUT").sha256")
fi
echo "   $(awk '{print $1}' "$PKG_OUT.sha256")  $(basename "$PKG_OUT")"
