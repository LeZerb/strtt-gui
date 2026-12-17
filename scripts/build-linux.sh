#!/usr/bin/env bash
# Builds strtt-gui for Linux (the machine's own architecture) on Debian/Ubuntu.
# Plain binary:          ./scripts/build-linux.sh
# Also .deb + AppImage:  ./scripts/build-linux.sh --bundle   (needs Node.js for the Tauri CLI)
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT/src-tauri"
if [ "${1:-}" = "--bundle" ]; then
  BUNDLES="${BUNDLES:-deb,appimage}"
  npx --yes @tauri-apps/cli@2 build --bundles "$BUNDLES" --config '{"bundle":{"active":true}}'
  echo "Done: $ROOT/src-tauri/target/release/bundle/"
else
  cargo build --release
  echo "Done: $ROOT/src-tauri/target/release/strtt-gui"
fi
