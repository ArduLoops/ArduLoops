#!/usr/bin/env bash
# Build ArduPilot SITL (arducopter, arduplane and ardurover) for one platform and pack it as <out dir>/sitl-<platform>.tar.gz.
# The ArduPilot release is `commit` in src-tauri/sitl/sitl.json, the same for every platform.
# .github/workflows/sitl.yml runs this for all of them when a tag `sitl-*` is pushed; scripts/fetch-sitl.mjs
# brings the result into the app.
# Usage: scripts/build-sitl.sh <platform> <work dir> <out dir>
#   linux-x64      on Linux; the program needs that system's glibc or a later one
#   windows-x64    in Cygwin with gcc-g++, python3, pip and git
#   macos-arm64    on a Mac
#   macos-x64      on an Intel Mac
#   android-arm64  on Linux; downloads the Android NDK unless ANDROID_NDK is set
#   wasm           on Linux; downloads Emscripten
set -euo pipefail

PLATFORM="${1:-}"
case "$PLATFORM" in
  linux-x64 | windows-x64 | macos-arm64 | macos-x64 | android-arm64 | wasm) ;;
  *)
    sed -n '/^# Usage/,/^set/p' "$0" | sed '$d' >&2
    exit 2
    ;;
esac
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
mkdir -p "$2" "$3"
WORK="$(cd "$2" && pwd)"
OUT="$(cd "$3" && pwd)"
SRC="$WORK/ardupilot"
JOBS="$(getconf _NPROCESSORS_ONLN)"

SHA="$(sed -n 's/^ *"commit": *"\([0-9a-f]\{40\}\)".*/\1/p' "$ROOT/src-tauri/sitl/sitl.json")"
if [ -z "$SHA" ]; then
  echo "no commit in src-tauri/sitl/sitl.json" >&2
  exit 2
fi

# Downloads fail now and then, so each gets three tries. A build that fails is not repeated.
retry() {
  local n
  for n in 1 2 3; do
    if "$@"; then return 0; fi
    echo "try $n of 3 failed: $*" >&2
    [ "$n" = 3 ] || sleep $((n * 15))
  done
  return 1
}

if [ ! -d "$SRC/.git" ]; then
  git init -q "$SRC"
  git -C "$SRC" remote add origin https://github.com/ArduPilot/ardupilot.git
fi
retry git -C "$SRC" fetch -q --depth 1 origin "$SHA"
git -C "$SRC" reset -q --hard "$SHA"
git -C "$SRC" clean -qfd libraries Tools
retry git -C "$SRC" submodule update -q --init --recursive --depth 1

PY_PACKAGES=(empy==3.3.4 pyserial pexpect future setuptools)
if [ "$PLATFORM" = windows-x64 ]; then
  retry python3 -m pip install -q "${PY_PACKAGES[@]}"
else
  python3 -m venv "$WORK/py"
  PATH="$WORK/py/bin:$PATH"
  retry pip install -q "${PY_PACKAGES[@]}"
fi

BOARD=sitl
CONFIGURE=()
HOW=""
ADDED=""
case "$PLATFORM" in
  linux-x64) HOW="for $(getconf GNU_LIBC_VERSION) and later" ;;
  windows-x64)
    CONFIGURE=(--toolchain x86_64-pc-cygwin)
    HOW="with Cygwin"
    ;;
  macos-*)
    command -v gawk >/dev/null || retry brew install gawk
    # The oldest macOS the programs start on.
    export MACOSX_DEPLOYMENT_TARGET=11.0
    HOW="for macOS $MACOSX_DEPLOYMENT_TARGET and later"
    ;;
  android-arm64)
    API=24
    NDK_VERSION=r27c
    NDK="${ANDROID_NDK:-$WORK/android-ndk-$NDK_VERSION}"
    if [ ! -d "$NDK" ]; then
      retry curl -sSfL -o "$WORK/ndk.zip" "https://dl.google.com/android/repository/android-ndk-$NDK_VERSION-linux.zip"
      unzip -q -d "$WORK" "$WORK/ndk.zip"
      rm "$WORK/ndk.zip"
    fi
    BIN="$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin"
    export CC="$BIN/aarch64-linux-android$API-clang"
    export CXX="$BIN/aarch64-linux-android$API-clang++"
    export AR="$BIN/llvm-ar"
    SHIM="$WORK/errno_shim.o"
    printf 'extern int *__errno(void);\nint *__errno_location(void) { return __errno(); }\n' > "$WORK/errno_shim.c"
    "$CC" -O2 -c "$WORK/errno_shim.c" -o "$SHIM"
    export CFLAGS="-D__bswap_16=__builtin_bswap16 -D__bswap_32=__builtin_bswap32 -D__bswap_64=__builtin_bswap64"
    export CXXFLAGS="$CFLAGS"
    # libc++ inside the binary: it then needs only the system libc, libm and libdl.
    # Phones with 16 KB memory pages do not start a program whose segments are aligned to 4 KB, which is
    # what this NDK does by default (NDK r28 and later align to 16 KB).
    export LDFLAGS="-static-libstdc++ -Wl,-z,max-page-size=16384 $SHIM"
    HOW="for Android $API and later with NDK $NDK_VERSION"
    ;;
  wasm)
    BOARD=wasm
    EMSCRIPTEN_VERSION=6.0.8
    if [ ! -d "$WORK/emsdk/.git" ]; then
      retry git clone -q --depth 1 https://github.com/emscripten-core/emsdk.git "$WORK/emsdk"
    fi
    retry "$WORK/emsdk/emsdk" install "$EMSCRIPTEN_VERSION"
    "$WORK/emsdk/emsdk" activate "$EMSCRIPTEN_VERSION"
    # shellcheck disable=SC1091
    source "$WORK/emsdk/emsdk_env.sh" >/dev/null
    HOW="with Emscripten $EMSCRIPTEN_VERSION"
    # The wasm board came with ArduPilot 4.8.
    if [ ! -d "$SRC/libraries/AP_HAL_SITL/hwdef/wasm" ]; then
      git -C "$SRC" apply "$ROOT/src-tauri/sitl/wasm-4.7.patch"
      ADDED="with https://github.com/ArduPilot/ardupilot/pull/34206 and pull/34070, as in src-tauri/sitl/wasm-4.7.patch."
    fi
    ;;
esac

cd "$SRC"
python3 ./waf configure --board "$BOARD" --no-submodule-update ${CONFIGURE[@]+"${CONFIGURE[@]}"}
python3 ./waf -j"$JOBS" copter plane rover

PACK="$WORK/pack"
rm -rf "$PACK"
mkdir -p "$PACK"
FILES=()
for v in arducopter arduplane ardurover; do
  built="build/$BOARD/bin/$v"
  case "$PLATFORM" in
    linux-x64) strip -o "$PACK/$v" "$built" && FILES+=("$v") ;;
    macos-*) cp "$built" "$PACK/$v" && FILES+=("$v") ;;
    # Android starts a program only from the app's native library folder, so the programs are named as libraries.
    android-arm64) "$BIN/llvm-strip" -o "$PACK/lib$v.so" "$built" && FILES+=("lib$v.so") ;;
    wasm) cp "$built.js" "$built.wasm" "$PACK/" && FILES+=("$v.wasm") ;;
    windows-x64)
      [ -f "$built" ] || built="$built.exe"
      strip -o "$PACK/$v.exe" "$built" && FILES+=("$v.exe")
      # The Cygwin libraries the program loads, and theirs.
      cygcheck "$PACK/$v.exe" | tr -d '\r' | sed -n 's/.*\\\(cyg[^\\]*\.dll\)$/\1/p' | sort -u | while read -r dll; do
        cp "/usr/bin/$dll" "$PACK/"
      done
      ;;
  esac
done
for file in "${FILES[@]}"; do
  chmod 755 "$PACK/$file"
  # The program says which commit it is; a stale build would say another one.
  grep -a -q "${SHA:0:8}" "$PACK/$file" || { echo "$file is not from ${SHA:0:8}" >&2; exit 1; }
  if [ "$PLATFORM" = android-arm64 ]; then
    align="$("$BIN/llvm-readelf" -lW "$PACK/$file" | awk '$1 == "LOAD" { print $NF }' | sort -u)"
    [ "$align" = 0x4000 ] || { echo "$file: segments are aligned to $align, not to 16 KB (0x4000)" >&2; exit 1; }
  fi
done

cp COPYING.txt "$PACK/COPYING.txt"
{
  echo "arducopter, arduplane and ardurover are ArduPilot SITL, built $HOW"
  echo "from https://github.com/ArduPilot/ardupilot/tree/$SHA (board $BOARD)."
  [ -z "$ADDED" ] || echo "$ADDED"
  echo "ArduPilot is licensed under the GPLv3 in COPYING.txt."
  if [ "$PLATFORM" = windows-x64 ]; then
    echo "The cyg*.dll files are unchanged Cygwin libraries. cygwin1.dll is under the LGPLv3 or later;"
    echo "their licenses and sources are at https://cygwin.com/packages/ ."
  fi
  echo "Built by scripts/build-sitl.sh of https://github.com/ArduLoops/ArduLoops ."
} > "$PACK/NOTICE.txt"

ls -l "$PACK"
tar -czf "$OUT/sitl-$PLATFORM.tar.gz" -C "$PACK" .
ls -l "$OUT/sitl-$PLATFORM.tar.gz"
