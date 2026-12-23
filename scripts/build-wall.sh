#!/bin/sh
# Builds android/app/src/main/cpp/wall.c into the three libwall.so files the Android app carries. They are in the repo, so this
# is only needed after wall.c changed. Needs clang and an ELF linker: ld.lld from the PATH, or the one that comes with Rust.
set -eu
cd "$(dirname "$0")/../android/app/src/main"
LD=$(command -v ld.lld || true)
if [ -z "$LD" ]; then
    PATH="$HOME/.cargo/bin:$PATH"
    LD=$(ls "$(rustc --print sysroot)"/lib/rustlib/*/bin/gcc-ld/ld.lld | head -1)
fi
TMP=$(mktemp -d)
trap 'rm -r "$TMP"' EXIT
for pair in arm64-v8a:aarch64-linux-android26 armeabi-v7a:armv7a-linux-androideabi26:-marm x86_64:x86_64-linux-android26; do
    abi=${pair%%:*}; rest=${pair#*:}; target=${rest%%:*}; more=${rest#"$target"}
    clang -target "$target" ${more#:} -c -Os -Wall -Wextra -Werror -ffreestanding -fPIC -fvisibility=hidden -fomit-frame-pointer \
        -fno-stack-protector -fno-unwind-tables -fno-asynchronous-unwind-tables cpp/wall.c -o "$TMP/wall.o"
    mkdir -p "jniLibs/$abi"
    "$LD" -shared -soname libwall.so -z max-page-size=16384 -z noexecstack --build-id=none --strip-all --no-undefined "$TMP/wall.o" -o "jniLibs/$abi/libwall.so"
    ls -l "jniLibs/$abi/libwall.so"
done
