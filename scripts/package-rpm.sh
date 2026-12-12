#!/usr/bin/env bash
# Construire un paquet .rpm Fedora/RHEL/OpenSUSE pour FluxPlay.
# Usage: scripts/package-rpm.sh [path-to-fluxplay-binary]
# Dépendances : rpmbuild (ou fpm en fallback). set -euo pipefail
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
PKG_RELEASE="${PKG_RELEASE:-1%{?dist}}"
BUILD_ROOT="$ROOT/target/pkg/rpm"
RPMBUILD_ROOT="$BUILD_ROOT/rpmbuild"

echo "==> Construction .rpm $PKG_NAME $PKG_VERSION"

rm -rf "$BUILD_ROOT"
mkdir -p "$RPMBUILD_ROOT"/{BUILD,RPMS,SOURCES,SPECS,SRPMS,BUILDROOT}

# --- Sources ---
cp packaging/fluxplay.spec "$RPMBUILD_ROOT/SPECS/fluxplay.spec"
cp "$BIN" "$RPMBUILD_ROOT/SOURCES/fluxplay"
if [[ -d "$OUT_DIR/lib" ]]; then
  tar -czf "$RPMBUILD_ROOT/SOURCES/fluxplay-libs.tar.gz" -C "$OUT_DIR" lib
fi
cp packaging/fluxplay.desktop "$RPMBUILD_ROOT/SOURCES/"
cp packaging/fluxplay.xml "$RPMBUILD_ROOT/SOURCES/"
if [[ -f "$ROOT/crates/fluxplay/assets/fluxplay-256.png" ]]; then
  cp "$ROOT/crates/fluxplay/assets/fluxplay-256.png" "$RPMBUILD_ROOT/SOURCES/fluxplay-256.png"
fi

# Adapter le spec pour utiliser SOURCES (le spec référence ./packaging/ ; on le réécrape pour le build).
SPEC="$RPMBUILD_ROOT/SPECS/fluxplay.spec"
sed -i \
  -e "s#install -m 0644 packaging/fluxplay.desktop#install -m 0644 %{_sourcedir}/fluxplay.desktop#" \
  -e "s#install -m 0644 ../../crates/fluxplay/assets/fluxplay-256.png#install -m 0644 %{_sourcedir}/fluxplay-256.png#" \
  -e "s#install -m 0644 packaging/fluxplay.xml#install -m 0644 %{_sourcedir}/fluxplay.xml#" \
  "$SPEC"

# --- Tentative rpmbuild ---
if command -v rpmbuild >/dev/null 2>&1; then
  rpmbuild --define "_topdir $RPMBUILD_ROOT" -ba "$SPEC"
  echo "OK: rpms dans $RPMBUILD_ROOT/RPMS"
  find "$RPMBUILD_ROOT/RPMS" -name '*.rpm' -exec sh -c '
    for f; do echo "   $f"; sha256sum "$f" > "$f.sha256"; done' _ {} +
else
  echo "WARN: rpmbuild introuvable — tentative fpm (fallback)" >&2
  if command -v fpm >/dev/null 2>&1; then
    STAGING="$BUILD_ROOT/fpm-staging"
    rm -rf "$STAGING"; mkdir -p "$STAGING/usr/bin" "$STAGING/opt/fluxplay/lib"
    install -m 0755 "$BIN" "$STAGING/usr/bin/fluxplay"
    [[ -d "$OUT_DIR/lib" ]] && cp -a "$OUT_DIR/lib/." "$STAGING/opt/fluxplay/lib/"
    fpm -s dir -t rpm -n "$PKG_NAME" -v "$PKG_VERSION" \
      --rpm-os linux --architecture "$(uname -m)" \
      --description "FluxPlay - Lecteur IPTV multimédia cross-platform" \
      --url "https://github.com/LTechnologies0/fluxplay" \
      --license MIT \
      -p "$ROOT/dist/${PKG_NAME}-${PKG_VERSION}.x86_64.rpm" \
      "$STAGING/usr/bin" "$STAGING/opt/fluxplay/lib"
    echo "OK: $ROOT/dist/${PKG_NAME}-${PKG_VERSION}.x86_64.rpm"
    sha256sum "$ROOT/dist/${PKG_NAME}-${PKG_VERSION}.x86_64.rpm" > "$ROOT/dist/${PKG_NAME}-${PKG_VERSION}.x86_64.rpm.sha256"
  else
    echo "ERREUR: ni rpmbuild ni fpm disponibles." >&2
    exit 1
  fi
fi
