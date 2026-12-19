#!/bin/bash
# Build ArduPilot SITL (arducopter, arduplane) for arm64 Android with the NDK and put it in
# src-tauri/sitl/android/arm64-v8a as libarducopter.so and libarduplane.so. The binaries are committed:
# the Android CI copies them into the APK and does not build them. Android lets an app start a
# program only from its native library folder, so they are packaged as libraries.
# Run on Linux or in WSL. The ArduPilot commit is `sitl_wasm.commit` in scripts/check-upstream.mjs,
# the same source as the WebAssembly build.
# Usage: scripts/build-sitl-android.sh [work dir]   (default: ~/arduloops-android)
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DEST="$ROOT/src-tauri/sitl/android"
WORK="${1:-$HOME/arduloops-android}"
NDK_VERSION="${NDK_VERSION:-r27c}"
NDK="${ANDROID_NDK:-$WORK/android-ndk-$NDK_VERSION}"
API=24
SRC="$WORK/ardupilot"

SHA="$(awk '/^  sitl_wasm: \{/,/^  \},/' "$ROOT/scripts/check-upstream.mjs" | sed -n "s/^ *commit: '\([0-9a-f]\{40\}\)'.*/\1/p")"
if [ -z "$SHA" ]; then
  echo "no sitl_wasm.commit in scripts/check-upstream.mjs" >&2
  exit 2
fi

mkdir -p "$WORK"
if [ ! -d "$NDK" ]; then
  curl -sSfL -o "$WORK/ndk.zip" "https://dl.google.com/android/repository/android-ndk-$NDK_VERSION-linux.zip"
  unzip -q -d "$WORK" "$WORK/ndk.zip"
  rm "$WORK/ndk.zip"
fi
BIN="$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin"

if [ ! -d "$SRC/.git" ]; then
  git init -q "$SRC"
  git -C "$SRC" remote add origin https://github.com/ArduPilot/ardupilot.git
fi
git -C "$SRC" fetch -q --depth 1 origin "$SHA"
git -C "$SRC" checkout -q --force "$SHA"
git -C "$SRC" submodule update --init --recursive --depth 1

# Two glibc names that bionic spells differently, so the source builds unchanged:
# picolibc-sitl calls __errno_location (bionic: __errno), and sparse-endian.h calls __bswap_16/32/64.
SHIM="$WORK/errno_shim.o"
printf 'extern int *__errno(void);\nint *__errno_location(void) { return __errno(); }\n' > "$WORK/errno_shim.c"
"$BIN/aarch64-linux-android$API-clang" -O2 -c "$WORK/errno_shim.c" -o "$SHIM"

export CC="$BIN/aarch64-linux-android$API-clang"
export CXX="$BIN/aarch64-linux-android$API-clang++"
export AR="$BIN/llvm-ar"
export CFLAGS="-D__bswap_16=__builtin_bswap16 -D__bswap_32=__builtin_bswap32 -D__bswap_64=__builtin_bswap64"
export CXXFLAGS="$CFLAGS"
# libc++ inside the binary: it then needs only the system libc, libm and libdl.
export LDFLAGS="-static-libstdc++ $SHIM"

cd "$SRC"
./waf configure --board sitl --out build-android
./waf --out build-android copter plane

mkdir -p "$DEST/arm64-v8a"
for v in arducopter arduplane; do
  "$BIN/llvm-strip" -o "$DEST/arm64-v8a/lib$v.so" "build-android/sitl/bin/$v"
  chmod 755 "$DEST/arm64-v8a/lib$v.so"
done
cp -f COPYING.txt "$DEST/COPYING.txt"
cat > "$DEST/NOTICE.txt" <<NOTICE
arm64-v8a/libarducopter.so and libarduplane.so are the arducopter and arduplane SITL programs
(not libraries), built for Android $API+ with NDK $NDK_VERSION
from https://github.com/ArduPilot/ardupilot/tree/$SHA (board sitl).
ArduPilot is licensed under the GPLv3 in COPYING.txt.
Rebuild with scripts/build-sitl-android.sh.
NOTICE
file "$DEST/arm64-v8a/libarducopter.so" | grep -q "ARM aarch64"
ls -l "$DEST/arm64-v8a"
