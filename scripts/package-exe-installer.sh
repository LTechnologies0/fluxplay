#!/usr/bin/env bash
# Construire un installateur .exe Windows pour FluxPlay avec Inno Setup. Runner Windows uniquement.
# Usage: scripts/package-exe-installer.sh
# Dépendances : iscc (Inno Setup Compiler) dans le PATH.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

ISS="$ROOT/packaging/fluxplay.iss"
EXE_OUT="$ROOT/dist/fluxplay-windows-x86_64-setup-0.4.0.exe"

echo "==> Construction .exe installateur $EXE_OUT"

if ! command -v iscc >/dev/null 2>&1; then
  echo "ERREUR: iscc (Inno Setup) introuvable." >&2
  exit 1
fi

# S'assurer que le dossier source existe (dist/fluxplay-windows-x86_64)
PKG_DIR="$ROOT/dist/fluxplay-windows-x86_64"
if [[ ! -f "$PKG_DIR/fluxplay.exe" ]]; then
  echo "ERREUR: $PKG_DIR/fluxplay.exe introuvable. Construire le binaire Windows d'abord." >&2
  exit 1
fi

iscc "$ISS"

echo "OK: $EXE_OUT"
sha256sum "$EXE_OUT" > "$EXE_OUT.sha256"
echo "   $(sha256sum "$EXE_OUT" | cut -d' ' -f1)  $(basename "$EXE_OUT")"
