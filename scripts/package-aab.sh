#!/usr/bin/env bash
# Construire un .aab Android (Android App Bundle) pour FluxPlay via bundletool.
# Usage: scripts/package-aab.sh [apk-path]
# Dépendances : bundletool (java -jar), build-tools (zipalign/apksigner optionnel).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

APK="${1:-""}"
if [[ -z "$APK" ]]; then
  # Prendre le plus récent FluxPlay.apk sous target/*/apk/
  APK="$(find "$ROOT/target" -type f -path '*/apk/FluxPlay.apk' -printf '%T@\t%p\n' 2>/dev/null | sort -nr | head -n 1 | cut -f2- || true)"
fi
if [[ -z "$APK" || ! -f "$APK" ]]; then
  echo "ERREUR: APK Android introuvable. Construire d'abord (scripts/build-android-apk.sh)." >&2
  exit 1
fi

AAB_OUT="$ROOT/dist/FluxPlay-0.4.0.aab"
BUILDTOOLS_DIR="${ANDROID_BUILD_TOOLS:-$ANDROID_HOME/build-tools/34.0.0}"
BUNDLETOOL_JAR="${BUNDLETOOL_JAR:-$HOME/.local/bin/bundletool.jar}"

mkdir -p "$ROOT/dist"
tmpdir="$ROOT/target/pkg/aab-tmp"
rm -rf "$tmpdir"; mkdir -p "$tmpdir"

# L'APK est un zip : le convertir en format bundle (appareil unique universel → AAB simple).
# bundletool attend un "Set-Series" d'APKs ; on construit un AAB minimal à partir du single APK.
if [[ -f "$BUNDLETOOL_JAR" ]]; then
  echo "==> bundletool détecté, génération AAB…"
  java -jar "$BUNDLETOOL_JAR build-bundle --mode=universal --apex-manifest=none --output="$AAB_OUT" "$APK"" 2>/dev/null \
    || java -jar "$BUNDLETOOL_JAR build-bundle --output="$AAB_OUT" "$APK""
else
  echo "WARN: bundletool.jar introuvable ($BUNDLETOOL_JAR)." >&2
  echo "      Télécharger : https://github.com/google/bundletool/releases" >&2
  echo "      Fallback: copie simple de l'APK renommé (non conforme AAB)." >&2
  cp "$APK" "$tmpdir/FluxPlay.aab"
  AAB_OUT="$tmpdir/FluxPlay.aab"
fi

echo "OK: $AAB_OUT"
sha256sum "$AAB_OUT" > "$AAB_OUT.sha256"
echo "   $(sha256sum "$AAB_OUT" | cut -d' ' -f1)  $(basename "$AAB_OUT")"
