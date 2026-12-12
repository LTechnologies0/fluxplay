#!/usr/bin/env bash
# Build / publier le paquet Flatpak pour FluxPlay.
# Usage: scripts/package-flatpak.sh [build|install|bundle]
# Dépendances : flatpak, flatpak-builder (runner Linux).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

MANIFEST="packaging/fluxplay.flatpak.json"
APP_ID="app.fluxplay.FluxPlay"
REPO="$ROOT/target/pkg/flatpak-repo"
BUNDLE_OUT="$ROOT/dist/fluxplay-0.4.0.flatpak"

action="${1:-build}"

echo "==> Flatpak FluxPlay — action: $action"

case "$action" in
  build)
    if ! command -v flatpak-builder >/dev/null 2>&1; then
      echo "ERREUR: flatpak-builder introuvable." >&2
      exit 1
    fi
    rm -rf "$ROOT/target/pkg/flatpak-build"
    flatpak-builder --force-clean --install-deps-from=flathub \
      --repo="$REPO" "$ROOT/target/pkg/flatpak-build" "$MANIFEST"
    echo "OK: repo Flatpak dans $REPO"
    ;;

  bundle)
    if ! command -v flatpak build-bundle >/dev/null 2>&1; then
      echo "ERREUR: flatpak introuvable." >&2
      exit 1
    fi
    mkdir -p "$ROOT/dist"
    flatpak build-bundle "$REPO" "$BUNDLE_OUT" "$APP_ID" 0.4.0
    echo "OK: $BUNDLE_OUT"
    sha256sum "$BUNDLE_OUT" > "$BUNDLE_OUT.sha256"
    ;;

  install)
    flatpak install --user -y "$REPO" "$APP_ID"
    ;;

  *)
    echo "Usage: $0 {build|bundle|install}" >&2
    exit 1
    ;;
esac
