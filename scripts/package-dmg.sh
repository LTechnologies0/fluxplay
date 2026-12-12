#!/usr/bin/env bash
# Construire un .dmg macOS pour FluxPlay (hdiutil). Runner macOS uniquement.
# Usage: scripts/package-dmg.sh [path-to-fluxplay-binary]
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "ERREUR: ce script s'exécute sur un runner macOS (hdiutil)." >&2
  exit 1
fi

BIN="${1:-"$ROOT/target/release/fluxplay"}"
if [[ ! -f "$BIN" ]]; then
  echo "ERREUR: binaire introuvable: $BIN" >&2
  exit 1
fi

APP_NAME="FluxPlay.app"
APP_CONTENTS="$ROOT/target/pkg/dmg/$APP_NAME/Contents"
DMG_OUT="$ROOT/dist/FluxPlay-0.4.0-macos.dmg"
VOL_NAME="FluxPlay"

echo "==> Construction .dmg $DMG_OUT"

rm -rf "$DMG_OUT" "$ROOT/target/pkg/dmg"
mkdir -p "$(dirname "$DMG_OUT")"
mkdir -p "$APP_CONTENTS/MacOS" "$APP_CONTENTS/Resources" "$APP_CONTENTS/Frameworks"

# Info.plist
cp packaging/Info.plist "$APP_CONTENTS/Info.plist"

# Binaire
install -m 0755 "$BIN" "$APP_CONTENTS/MacOS/fluxplay"

# Libs bundlées (libmpv + FFmpeg) si présentes
BIN_DIR="$(cd "$(dirname "$BIN")" && pwd)"
if [[ -d "$BIN_DIR/lib" ]]; then
  cp -a "$BIN_DIR/lib/." "$APP_CONTENTS/Frameworks/"
fi

# Icône
if [[ -f "$ROOT/crates/fluxplay/assets/fluxplay.icns" ]]; then
  cp "$ROOT/crates/fluxplay/assets/fluxplay.icns" "$APP_CONTENTS/Resources/fluxplay.icns"
elif [[ -f "$ROOT/crates/fluxplay/assets/fluxplay-256.png" ]]; then
  echo "NOTE: pas de .icns, icône PNG en fallback (le .dmg l'affichera comme document générique)." >&2
fi

# Bundle ID / executable name cohérents avec Info.plist (déjà renseignés).

# Création du dmg (dossier en lecture seule, puis compression)
hdiutil create -srcfolder "$ROOT/target/pkg/dmg" -volname "$VOL_NAME" -ov -format UDZO "$DMG_OUT"

echo "OK: $DMG_OUT"
# macOS : sha256sum (coreutils) n'est pas garanti présent ; shasum -a 256 l'est.
if command -v sha256sum >/dev/null 2>&1; then
  (cd "$(dirname "$DMG_OUT")" && sha256sum "$(basename "$DMG_OUT")" > "$(basename "$DMG_OUT").sha256")
else
  (cd "$(dirname "$DMG_OUT")" && shasum -a 256 "$(basename "$DMG_OUT")" > "$(basename "$DMG_OUT").sha256")
fi
echo "   $(awk '{print $1}' "$DMG_OUT.sha256")  $(basename "$DMG_OUT")"
