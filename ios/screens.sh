#!/bin/sh
# Walks through every screen on the iPhones wisp is made for, all at once. Pictures end up in the folder named
# as the first argument (default: build/screens). Simulators are made if missing, and wisp with everything in it is
# taken off these five first: what an earlier walk left would change what this one sees.
set -e
cd "$(dirname "$0")"
out="${1:-build/screens}"
runtime=$(xcrun simctl list runtimes | sed -n 's/^iOS .* - //p' | tail -1)
dest=""
for name in "iPhone 15" "iPhone 16" "iPhone 17" "iPhone 17 Pro" "iPhone 17 Pro Max"; do
    xcrun simctl list devices available | grep -q "^    $name (" ||
        xcrun simctl create "$name" "com.apple.CoreSimulator.SimDeviceType.$(echo "$name" | tr ' ' '-')" "$runtime" >/dev/null
    dest="$dest -destination 'platform=iOS Simulator,name=$name'"
    { xcrun simctl bootstatus "$name" -b && xcrun simctl uninstall "$name" xyz.yashnas.wisp; } >/dev/null &
done
wait
xcodegen generate -q
rm -rf "$out"; mkdir -p "$out"
status=0
eval xcodebuild test -project Wisp.xcodeproj -scheme WispScreens $dest -derivedDataPath "$out/derived" \
    -test-timeouts-enabled YES -maximum-test-execution-time-allowance 600 \
    -resultBundlePath "$out/result.xcresult" >"$out/log.txt" 2>&1 || status=$?
grep -E "error:|Test Case .*(passed|failed)|\*\* TEST" "$out/log.txt" || true
xcrun xcresulttool export attachments --path "$out/result.xcresult" --output-path "$out/pictures" >/dev/null
exit $status
