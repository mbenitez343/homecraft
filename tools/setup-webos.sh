#!/bin/sh
# Download what tools/build-webos.sh needs into .build/: the webOS NDK and
# SDL-webOS, both pinned by sha256. Run it once per checkout. The path of the
# checkout must not contain spaces.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
case "$ROOT" in *" "*) echo "the NDK does not work in a path with spaces: $ROOT" >&2; exit 1 ;; esac

NDK_RELEASE=https://github.com/webosbrew/native-toolchain/releases/download/webos-d7ed7ee.6
NDK_NAME=arm-webos-linux-gnueabi_sdk-buildroot
case "$(uname -s)-$(uname -m)" in
Darwin-arm64)
    NDK_URL=$NDK_RELEASE/${NDK_NAME}_darwin-arm64.tar.bz2
    NDK_SHA=954333694ab1fe1f7737e81a0be1e3188cdfffc1a119c81c86f5fcebf1857c45 ;;
Darwin-x86_64)
    NDK_URL=$NDK_RELEASE/${NDK_NAME}_darwin-x86_64.tar.bz2
    NDK_SHA=75e7451ac39604872ae7f07894cbe8edb62b2091664a1781cb193e7ebe56aa75 ;;
Linux-aarch64)
    NDK_URL=$NDK_RELEASE/${NDK_NAME}_linux-aarch64.tar.bz2
    NDK_SHA=45a2d12ff557457d92cde4fddaa77a6f1090fca03adc43bb74397e5e0c379501 ;;
Linux-x86_64)
    NDK_URL=https://github.com/openlgtv/buildroot-nc4/releases/download/webos-b17b4cc/$NDK_NAME.tar.gz
    NDK_SHA=1f69af43caac4b6898d8f0323c975be60af04abdd1e1c144773072b28c961c20 ;;
*) echo "no webOS NDK for $(uname -s) $(uname -m)" >&2; exit 1 ;;
esac
SDL_URL=https://github.com/webosbrew/SDL-webOS/releases/download/release-2.30.12-webos.5/SDL2-2.30.12-webos.tar.gz
SDL_SHA=4ad566453d113bdd9ee96878176b97d28d9fa70503a62d83d55a351545abb334

sha256() {
    if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1
}

# installed DIR SHA256: this very version, unpacked to the end
installed() {
    [ "$(cat "$1/.installed" 2>/dev/null)" = "$2" ]
}

# fetch URL SHA256 FILE
fetch() {
    echo "Downloading $1"
    curl --fail --location --retry 3 --silent --show-error --output "$3" "$1"
    [ "$(sha256 "$3")" = "$2" ] || { rm -f "$3"; echo "checksum mismatch: $1" >&2; exit 1; }
}

TOOLCHAIN=$ROOT/.build/toolchain
if ! installed "$TOOLCHAIN" "$NDK_SHA"; then
    rm -rf "$TOOLCHAIN"
    mkdir -p "$TOOLCHAIN"
    fetch "$NDK_URL" "$NDK_SHA" "$TOOLCHAIN/ndk.tar"
    tar -xf "$TOOLCHAIN/ndk.tar" -C "$TOOLCHAIN"
    rm "$TOOLCHAIN/ndk.tar"
    sh "$TOOLCHAIN/$NDK_NAME/relocate-sdk.sh"
    echo "$NDK_SHA" > "$TOOLCHAIN/.installed"
fi

SDL=$ROOT/.build/sdl-webos
if ! installed "$SDL" "$SDL_SHA"; then
    rm -rf "$SDL"
    mkdir -p "$SDL"
    fetch "$SDL_URL" "$SDL_SHA" "$SDL/sdl.tar.gz"
    tar -xf "$SDL/sdl.tar.gz" -C "$SDL"
    rm "$SDL/sdl.tar.gz"
    echo "$SDL_SHA" > "$SDL/.installed"
fi
echo "Ready: tools/build-webos.sh"
