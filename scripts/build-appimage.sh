#!/usr/bin/env bash
# Wrapper de build AppImage pour FluxPlay (alias vers package-appimage.sh).
# Usage: scripts/build-appimage.sh [path-to-fluxplay-binary]
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
exec "$ROOT/scripts/package-appimage.sh" "$@"
