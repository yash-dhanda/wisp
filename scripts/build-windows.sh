#!/usr/bin/env bash
# Build wisp for 64-bit Windows from Linux or a Mac and pack it as target/wisp-windows-x64.zip.
#
# Needs: rustup with the nightly toolchain and the x86_64-pc-windows-gnu target, zig,
# cargo-zigbuild (cargo install cargo-zigbuild), llvm-rc, zip.
#
# The GNU target links WebView2's loader as a DLL (only MSVC builds can link it statically), so
# WebView2Loader.dll goes in the zip next to wisp.exe. Windows 10 and 11 already have the
# WebView2 runtime itself.
set -euo pipefail
cd "$(dirname "$0")/.."
root="$PWD"
export PATH="$HOME/.cargo/bin:$PATH"

stop() { echo "build-windows: $*" >&2; exit 1; }
for tool in cargo zig cargo-zigbuild llvm-rc zip; do
    command -v "$tool" > /dev/null || stop "it needs $tool, which is not on the PATH (see the top of this script)"
done

version="$(awk -F'"' '/^\[/ { pkg = ($0 == "[package]") } pkg && /^version *=/ { print $2; exit }' Cargo.toml)"
[ -n "$version" ] || stop "no package version found in Cargo.toml"

# All is made in here, and takes the place of the last build only when it is whole.
mkdir -p target
new="$(mktemp -d "$root/target/wisp-windows.XXXXXX")"
trap 'rm -rf "$new" "$root/assets/wisp.rc"' EXIT

cargo +nightly fetch --locked --target x86_64-pc-windows-gnu
loader=""
for file in "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/webview2-com-sys-0.39.*/x64/WebView2Loader.dll; do
    [ -f "$file" ] && loader="$file"
done
[ -n "$loader" ] || stop "WebView2Loader.dll is not among the fetched crates (webview2-com-sys 0.39)"

sed -e "s/@VERSION_COMMAS@/${version//./,}/g" -e "s/@VERSION@/$version/g" assets/wisp.rc.in > assets/wisp.rc
(cd assets && llvm-rc -no-preprocess /fo wisp.res wisp.rc)

# Rust writes the paths of its sources into the exe: they must not tell whose computer this is.
# Of several that fit, rustc takes the last one.
flags="--remap-path-prefix=$HOME=home"
flags="$flags"$'\x1f'"--remap-path-prefix=$root=wisp"
flags="$flags"$'\x1f'"--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=cargo"
CARGO_ENCODED_RUSTFLAGS="$flags" cargo +nightly zigbuild --release --locked --target x86_64-pc-windows-gnu

exe="${CARGO_TARGET_DIR:-target}/x86_64-pc-windows-gnu/release/wisp.exe"
[ -f "$exe" ] || stop "the build made no $exe"
if grep -aqF -e "$HOME/" "$exe"; then
    stop "the exe names this computer's user folder ($HOME)"
fi

mkdir "$new/wisp-windows-x64"
cp "$exe" "$loader" "$new/wisp-windows-x64/"
(cd "$new" && zip -qr wisp-windows-x64.zip wisp-windows-x64)
out=target/wisp-windows-x64
rm -rf "$out"
mv "$new/wisp-windows-x64" "$out"
mv -f "$new/wisp-windows-x64.zip" "$out.zip"
echo "built $out.zip (wisp $version)"
