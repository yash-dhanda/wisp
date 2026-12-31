#!/bin/sh
# Builds android/app/src/main/cpp/wall.c into the three libwall.so files the Android app carries. They are in the repo, so this
# is only needed after wall.c changed. Needs clang and an ELF linker: ld.lld from the PATH, or the one that comes with Rust.
set -eu
cd "$(dirname "$0")/../android/app/src/main"
LD=$(command -v ld.lld || true)
if [ -z "$LD" ]; then
    PATH="$HOME/.cargo/bin:$PATH"
    LD=$(ls "$(rustc --print sysroot)"/lib/rustlib/*/bin/gcc-ld/ld.lld 2> /dev/null | head -1 || true)
fi
[ -n "$LD" ] || { echo "build-wall: no ELF linker: install lld, or Rust with rustup" >&2; exit 1; }
command -v clang > /dev/null || { echo "build-wall: it needs clang" >&2; exit 1; }
TMP=$(mktemp -d)
trap 'rm -r "$TMP"' EXIT
# The phone's own libdl.so has these; here only the names count, so that a misspelt one is an error now and not on the phone.
echo 'void dlopen(void) {} void dlsym(void) {} void dl_iterate_phdr(void) {}' > "$TMP/dl.c"
for pair in arm64-v8a:aarch64-linux-android26 armeabi-v7a:armv7a-linux-androideabi26:-marm x86_64:x86_64-linux-android26; do
    abi=${pair%%:*}; rest=${pair#*:}; target=${rest%%:*}; more=${rest#"$target"}
    clang -target "$target" ${more#:} -c -Os -Wall -Wextra -Werror -ffreestanding -fPIC -fvisibility=hidden -fomit-frame-pointer \
        -fno-stack-protector -fno-unwind-tables -fno-asynchronous-unwind-tables cpp/wall.c -o "$TMP/wall.o"
    clang -target "$target" ${more#:} -c -Os -ffreestanding -fPIC "$TMP/dl.c" -o "$TMP/dl.o"
    "$LD" -shared -soname libdl.so "$TMP/dl.o" -o "$TMP/libdl.so"
    mkdir -p "jniLibs/$abi"
    "$LD" -shared -soname libwall.so -z max-page-size=16384 -z noexecstack --build-id=none --strip-all --no-undefined "$TMP/wall.o" "$TMP/libdl.so" -o "jniLibs/$abi/libwall.so"
    ls -l "jniLibs/$abi/libwall.so"
done
