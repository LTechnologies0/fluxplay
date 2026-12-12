#!/usr/bin/env bash
# Construire un .msi Windows pour FluxPlay avec WiX Toolset. Runner Windows uniquement.
# Usage: scripts/package-msi.sh
# Dépendances : heat.exe, candle.exe, light.exe (WiX) dans le PATH.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

if [[ "$(uname -s | tr '[:upper:]' '[:lower:]')" != *"mingw"* ]] && [[ "$(uname -s)" != "Windows"* ]]; then
  # Sur GitHub runner Windows (Git Bash), uname retourne MINGW.../CYGWIN...
  if [[ "${OSTYPE:-}" != msys ]] && [[ "${OSTYPE:-}" != cygwin ]]; then
    echo "WARN: ce script est destiné au runner Windows (WiX)." >&2
  fi
fi

MSI_OUT="$ROOT/dist/fluxplay-windows-x86_64-0.4.0.msi"
BUILD_DIR="$ROOT/target/pkg/msi"
WXS="$ROOT/packaging/fluxplay.wxs"

echo "==> Construction .msi $MSI_OUT"

rm -rf "$BUILD_DIR"; mkdir -p "$BUILD_DIR"

# harvest les fichiers du package windows (si répertoire présent)
PKG_DIR="$ROOT/dist/fluxplay-windows-x86_64"
if [[ -d "$PKG_DIR" ]]; then
  heat.exe dir "$PKG_DIR" -dr INSTALLDIR -cg FluxPlayFiles -var var.PackageDir -gg -sfx -srd -sfrag \
    -o "$BUILD_DIR/Files.wxs" -nologo || true
fi

# compiler le wxs (référencé en dur vers dist/ ; heat complète si besoin)
candle.exe -nologo -ext WixUtilExtension -ext WixUIExtension \
  -o "$BUILD_DIR/FluxPlay.wixobj" "$WXS"

light.exe -nologo -ext WixUtilExtension -ext WixUIExtension \
  -o "$MSI_OUT" "$BUILD_DIR/FluxPlay.wixobj" "${BUILD_DIR}/Files.wxs" 2>/dev/null \
  || light.exe -nologo -ext WixUtilExtension -o "$MSI_OUT" "$BUILD_DIR/FluxPlay.wixobj"

echo "OK: $MSI_OUT"
sha256sum "$MSI_OUT" > "$MSI_OUT.sha256"
echo "   $(sha256sum "$MSI_OUT" | cut -d' ' -f1)  $(basename "$MSI_OUT")"
