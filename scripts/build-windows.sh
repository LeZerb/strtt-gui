#!/usr/bin/env bash
# Builds strtt-gui.exe for Windows x64 on Linux (Debian/Ubuntu) with mingw-w64.
set -euo pipefail
LIBUSB_VER=1.0.29
PREFIX="${LIBUSB_DIR:-$HOME/.cache/strtt-gui/libusb-mingw}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"

if [ ! -f "$PREFIX/lib/libusb-1.0.a" ]; then
  tmp="$(mktemp -d)"
  curl -fsSL -o "$tmp/libusb.tar.bz2" "https://github.com/libusb/libusb/releases/download/v$LIBUSB_VER/libusb-$LIBUSB_VER.tar.bz2"
  tar -C "$tmp" -xjf "$tmp/libusb.tar.bz2"
  (cd "$tmp/libusb-$LIBUSB_VER" && ./configure --host=x86_64-w64-mingw32 --prefix="$PREFIX" --enable-static --disable-shared && make -j"$(nproc)" && make install)
  rm -rf "$tmp"
fi

rustup target add x86_64-pc-windows-gnu
cd "$ROOT/src-tauri"
LIBUSB_DIR="$PREFIX" cargo build --release --target x86_64-pc-windows-gnu
echo "Done: $ROOT/src-tauri/target/x86_64-pc-windows-gnu/release/strtt-gui.exe (+ WebView2Loader.dll)"

# stlink-forward.exe: makes the local ST-LINK server reachable from the network (for Android)
cd "$ROOT/tools/stlink-forward"
cargo build --release --target x86_64-pc-windows-gnu
echo "Done: $ROOT/tools/stlink-forward/target/x86_64-pc-windows-gnu/release/stlink-forward.exe"
