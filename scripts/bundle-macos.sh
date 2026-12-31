#!/usr/bin/env bash
# Package wisp as a double-clickable macOS app: target/release/wisp.app, signed ad hoc.
# Ad hoc means it runs on the Mac that built it; it is not notarized for other Macs.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

# Homebrew's rustup puts no cargo on the PATH, but knows where it is.
cargo="$(command -v cargo || rustup which cargo 2>/dev/null || /opt/homebrew/bin/rustup which cargo 2>/dev/null || echo "$HOME/.cargo/bin/cargo")"
if [[ ! -x "$cargo" ]]; then
    echo "bundle-macos: Rust is missing: no cargo on the PATH and none from rustup (https://rustup.rs)" >&2
    exit 1
fi
# rustup's cargo looks for rustc on the PATH.
PATH="$(dirname "$cargo"):$PATH"
export PATH

# Rust writes the paths of its sources into the app: they must not tell whose Mac this is.
# Of several that fit, rustc takes the last one.
flags="--remap-path-prefix=$HOME=home"
flags="$flags"$'\x1f'"--remap-path-prefix=$root=wisp"
flags="$flags"$'\x1f'"--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=cargo"
CARGO_ENCODED_RUSTFLAGS="$flags" "$cargo" build --release --locked

# The version line inside [package], so a dependency's version is never picked up.
version="$(awk -F'"' '/^\[/ { pkg = ($0 == "[package]") } pkg && /^version *=/ { print $2; exit }' Cargo.toml)"
if [[ -z "$version" ]]; then
    echo "bundle-macos: no package version found in Cargo.toml" >&2
    exit 1
fi

release="${CARGO_TARGET_DIR:-target}/release"
if grep -aqF -e "$HOME/" "$release/wisp"; then
    echo "bundle-macos: the app names this Mac's user folder ($HOME)" >&2
    exit 1
fi
# Made beside the last one, and in its place only when it is whole and signed.
done="$(cd "$release" && pwd)/wisp.app"
new="$(mktemp -d "$done.XXXXXX")"
trap 'rm -rf "$new"' EXIT
app="$new/wisp.app"
mkdir -p "$app/Contents/MacOS"
cp "$release/wisp" "$app/Contents/MacOS/wisp"

cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>wisp</string>
    <key>CFBundleDisplayName</key>
    <string>wisp</string>
    <key>CFBundleIdentifier</key>
    <string>dev.wisp.browser</string>
    <key>CFBundleExecutable</key>
    <string>wisp</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>$version</string>
    <key>CFBundleVersion</key>
    <string>$version</string>
    <key>LSMinimumSystemVersion</key>
    <string>14.0</string>
    <!-- A browser opens plain http pages, which macOS otherwise refuses in an app bundle. Pages only: nothing else in
         the app gets the exception, and a profile's proxy applies to them as to https. -->
    <key>NSAppTransportSecurity</key>
    <dict>
        <key>NSAllowsArbitraryLoadsInWebContent</key>
        <true/>
    </dict>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>LSApplicationCategoryType</key>
    <string>public.app-category.productivity</string>
</dict>
</plist>
EOF

codesign --force --sign - --timestamp=none "$app"
rm -rf "$done"
mv "$app" "$done"

echo "built $done (version $version)"
echo "open it with: open \"$done\""
echo "or double-click it in Finder; drag it to /Applications to keep it"
