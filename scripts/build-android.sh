#!/usr/bin/env bash
# Builds the Android app (arm64 APK) on Linux. Only the "ST-LINK server" connection works on
# Android (see README). Needs: Rust, Node.js, Java 17, the Android SDK (ANDROID_HOME) and NDK (NDK_HOME).
#
# Signing: set ANDROID_KEYSTORE (path to a .jks/.keystore), ANDROID_KEYSTORE_PASSWORD and
# ANDROID_KEY_ALIAS to sign with your own key. Otherwise a key in ~/.cache/strtt-gui is created once
# and reused (fine for your own phone; an APK signed with another key cannot update it).
set -euo pipefail
LIBUSB_VER=1.0.29
API=24
TARGET=aarch64-linux-android
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
CACHE="$HOME/.cache/strtt-gui"
PREFIX="${LIBUSB_DIR_aarch64_linux_android:-$CACHE/libusb-android-arm64}"
: "${ANDROID_HOME:?set ANDROID_HOME to the Android SDK}"
: "${NDK_HOME:?set NDK_HOME to the Android NDK}"
TC="$NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin"

# libusb, statically for Android (USB itself is not used on Android, but the core links it)
if [ ! -f "$PREFIX/lib/libusb-1.0.a" ]; then
  tmp="$(mktemp -d)"
  curl -fsSL -o "$tmp/libusb.tar.bz2" "https://github.com/libusb/libusb/releases/download/v$LIBUSB_VER/libusb-$LIBUSB_VER.tar.bz2"
  tar -C "$tmp" -xjf "$tmp/libusb.tar.bz2"
  (cd "$tmp/libusb-$LIBUSB_VER" && ./configure --host="$TARGET" --prefix="$PREFIX" --enable-static --disable-shared \
     --disable-udev CC="$TC/$TARGET$API-clang" AR="$TC/llvm-ar" RANLIB="$TC/llvm-ranlib" && make -j"$(nproc)" && make install)
  rm -rf "$tmp"
fi

rustup target add "$TARGET"
cd "$ROOT/src-tauri"
CLI=(npx --yes @tauri-apps/cli@2)
[ -d gen/android ] || "${CLI[@]}" android init --ci
# The generated Gradle task runs "npm run -- tauri ..." (there is no package.json): call the CLI through npx instead
find gen/android/buildSrc -name BuildTask.kt -exec sed -i \
  -e 's|val executable = """npm""";|val executable = """npx""";|' \
  -e 's|listOf("run", "--", "tauri", "android"|listOf("--yes", "@tauri-apps/cli@2", "android"|' {} +
# Our MainActivity keeps the app clear of the status and navigation bars (see the file)
cp "$ROOT/packaging/android/MainActivity.kt" gen/android/app/src/main/java/de/bridge/strttgui/MainActivity.kt
# The app targets Android 17 (API 37): from there an app may only reach the local network (the PC
# with stlink-forward) with the ACCESS_LOCAL_NETWORK permission, which MainActivity asks for
manifest=gen/android/app/src/main/AndroidManifest.xml
grep -q ACCESS_LOCAL_NETWORK "$manifest" || sed -i \
  's|\(<uses-permission android:name="android.permission.INTERNET" />\)|\1\n    <uses-permission android:name="android.permission.ACCESS_LOCAL_NETWORK" />|' "$manifest"
# Launcher icon (adaptive from Android 8, plain images before) instead of Tauri's default one
cp -r "$ROOT/packaging/android/res/." gen/android/app/src/main/res/
grep -q android:roundIcon "$manifest" || sed -i \
  's|\( *\)android:icon="@mipmap/ic_launcher"|&\n\1android:roundIcon="@mipmap/ic_launcher_round"|' "$manifest"
LIBUSB_DIR_aarch64_linux_android="$PREFIX" "${CLI[@]}" android build --apk --target aarch64

# Sign (Tauri builds an unsigned release APK)
unsigned="$(find gen/android/app/build/outputs/apk -name '*-release-unsigned.apk' | head -1)"
[ -n "$unsigned" ] || { echo "no unsigned APK found" >&2; exit 1; }
BT="$(ls -d "$ANDROID_HOME"/build-tools/* | sort -V | tail -1)"
if [ -z "${ANDROID_KEYSTORE:-}" ]; then
  ANDROID_KEYSTORE="$CACHE/android-release.keystore"
  ANDROID_KEYSTORE_PASSWORD="strtt-gui"
  ANDROID_KEY_ALIAS="strtt-gui"
  if [ ! -f "$ANDROID_KEYSTORE" ]; then
    mkdir -p "$CACHE"
    keytool -genkeypair -keystore "$ANDROID_KEYSTORE" -storepass "$ANDROID_KEYSTORE_PASSWORD" -alias "$ANDROID_KEY_ALIAS" \
      -keyalg RSA -keysize 2048 -validity 10000 -dname "CN=strtt-gui" >/dev/null
  fi
fi
export ANDROID_KEYSTORE_PASSWORD
OUT="$ROOT/src-tauri/target/android"
mkdir -p "$OUT"
"$BT/zipalign" -f -p 4 "$unsigned" "$OUT/strtt-gui-aligned.apk"
"$BT/apksigner" sign --ks "$ANDROID_KEYSTORE" --ks-pass env:ANDROID_KEYSTORE_PASSWORD --ks-key-alias "$ANDROID_KEY_ALIAS" \
  --out "$OUT/strtt-gui-android-arm64.apk" "$OUT/strtt-gui-aligned.apk"
rm -f "$OUT/strtt-gui-aligned.apk"
echo "Done: $OUT/strtt-gui-android-arm64.apk"
