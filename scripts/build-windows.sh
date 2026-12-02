#!/usr/bin/env bash
# Build wisp for 64-bit Windows from Linux and pack it as target/wisp-windows-x64.zip.
#
# Needs: rustup with the nightly toolchain and the x86_64-pc-windows-gnu target, zig,
# cargo-zigbuild (cargo install cargo-zigbuild), llvm-rc, zip.
#
# The GNU target links WebView2's loader as a DLL (only MSVC builds can link it statically), so
# WebView2Loader.dll goes in the zip next to wisp.exe. Windows 10 and 11 already have the
# WebView2 runtime itself.
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
sed -e "s/@VERSION_COMMAS@/${version//./,}/g" -e "s/@VERSION@/$version/g" assets/wisp.rc.in > assets/wisp.rc
(cd assets && llvm-rc -no-preprocess /fo wisp.res wisp.rc)
rm assets/wisp.rc

cargo +nightly zigbuild --release --target x86_64-pc-windows-gnu

loader=$(ls -d "$HOME"/.cargo/registry/src/*/webview2-com-sys-0.39.*/x64/WebView2Loader.dll | tail -1)
out=target/wisp-windows-x64
rm -rf "$out" "$out.zip"
mkdir -p "$out"
cp target/x86_64-pc-windows-gnu/release/wisp.exe "$loader" "$out/"
(cd target && zip -qr wisp-windows-x64.zip wisp-windows-x64)
echo "built $out.zip (wisp $version)"
