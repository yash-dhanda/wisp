#!/usr/bin/env bash
# Package wisp as a double-clickable macOS app: target/release/wisp.app, signed ad hoc.
# Ad hoc means it runs on the Mac that built it; it is not notarized for other Macs.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

cargo="$(command -v cargo || echo "$HOME/.cargo/bin/cargo")"
"$cargo" build --release --locked

# The version line inside [package], so a dependency's version is never picked up.
version="$(awk -F'"' '/^\[/ { pkg = ($0 == "[package]") } pkg && /^version *=/ { print $2; exit }' Cargo.toml)"
if [[ -z "$version" ]]; then
    echo "bundle-macos: no package version found in Cargo.toml" >&2
    exit 1
fi

release="${CARGO_TARGET_DIR:-target}/release"
app="$(cd "$release" && pwd)/wisp.app"
rm -rf "$app"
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

echo "built $app (version $version)"
echo "open it with: open \"$app\""
echo "or double-click it in Finder; drag it to /Applications to keep it"
