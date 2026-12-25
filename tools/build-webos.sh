#!/bin/sh
# Cross-build Homecraft for the TV (ARMv7, webOS soft-float ABI).
# Needs the webOS NDK and SDL-webOS under .build/ (tools/setup-webos.sh puts them there).
set -eu
[ -z "${RUSTFLAGS:-}" ] || { echo "unset RUSTFLAGS: it would replace the flags the TV needs" >&2; exit 1; }
ROOT=$(cd "$(dirname "$0")/.." && pwd)
NDK="${WEBOS_NDK:-$ROOT/.build/toolchain/arm-webos-linux-gnueabi_sdk-buildroot}"
SDL="$ROOT/.build/sdl-webos"
CC="$NDK/bin/arm-webos-linux-gnueabi-gcc"
[ -x "$CC" ] || { echo "missing webOS compiler: $CC" >&2; exit 1; }
# The compiler reports a sysroot that does not exist in the relocated SDK.
SYSROOT="$NDK/arm-webos-linux-gnueabi/sysroot"
[ -f "$SYSROOT/usr/include/stdint.h" ] || { echo "missing sysroot: $SYSROOT" >&2; exit 1; }
[ -f "$SDL/lib/libSDL2-2.0.so.0" ] || { echo "missing SDL-webOS in $SDL" >&2; exit 1; }

mkdir -p "$SDL/pkgconfig"
cat > "$SDL/pkgconfig/sdl2.pc" <<PC
prefix=$SDL
libdir=\${prefix}/lib
includedir=\${prefix}/include/SDL2
Name: sdl2
Description: SDL-webOS (Wayland/webOS backend)
Version: 2.30.12
Libs: -L\${libdir} -lSDL2
Cflags: -I\${includedir} -D_REENTRANT
PC

T=ARMV7_UNKNOWN_LINUX_GNUEABI
export CARGO_TARGET_${T}_LINKER="$CC"
# webOS needs the soft-float calling convention but has VFP: match the NDK's
# Cortex-A9 baseline, no NEON, with its denser Thumb-2 instructions. Libraries ship in the app's lib/ directory.
export CARGO_TARGET_${T}_RUSTFLAGS="-C target-cpu=cortex-a9 -C target-feature=+thumb-mode,-neon,-soft-float -C link-arg=--sysroot=$SYSROOT -C link-arg=-Wl,-rpath,\$ORIGIN/lib --remap-path-prefix=$HOME=~ --remap-path-prefix=$ROOT=homecraft"
export CC_armv7_unknown_linux_gnueabi="$CC"
export AR_armv7_unknown_linux_gnueabi="$NDK/bin/arm-webos-linux-gnueabi-ar"
export CFLAGS_armv7_unknown_linux_gnueabi="--sysroot=$SYSROOT"
export PKG_CONFIG_ALLOW_CROSS=1 PKG_CONFIG_PATH= PKG_CONFIG_SYSROOT_DIR=/ PKG_CONFIG_LIBDIR="$SDL/pkgconfig"
echo "Updates from: ${HOMECRAFT_FEED:-nowhere (HOMECRAFT_FEED is not set)}"
exec cargo build --locked --manifest-path "$ROOT/Cargo.toml" -p homecraft --target armv7-unknown-linux-gnueabi --features webos --release
