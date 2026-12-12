#!/usr/bin/env bash
# Construire le paquet Snap pour FluxPlay.
# Usage: scripts/package-snap.sh
# Dépendances : snapcraft (runner Linux).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

SNAP_YAML="packaging/fluxplay.snap"

echo "==> Construction Snap FluxPlay"

if ! command -v snapcraft >/dev/null 2>&1; then
  echo "ERREUR: snapcraft introuvable. Installer : sudo snap install snapcraft --classic" >&2
  exit 1
fi

rm -rf "$ROOT/target/pkg/snap"
snapcraft --snap-build-dir="$ROOT/target/pkg/snap" --output="$ROOT/dist"

echo "OK: .snap dans $ROOT/dist"
ls -1 "$ROOT/dist"/*.snap 2>/dev/null || true
for f in "$ROOT/dist"/*.snap; do
  [[ -f "$f" ]] && sha256sum "$f" > "$f.sha256" && echo "   $(sha256sum "$f" | cut -d' ' -f1)  $(basename "$f")"
done
