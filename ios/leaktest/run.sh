#!/bin/sh
# Proxy leak tests in the iOS Simulator: starts the stand-in site and proxies on this Mac, runs ProxyLeakTests, and then
# the same with every page going through wisp's helper (ProxyLeakHelperTests).
# Usage: ios/leaktest/run.sh [simulator name or id]
set -e
cd "$(dirname "$0")/.."
sim="${1:-iPhone 18 Pro}"
case "$sim" in *-*-*-*-*) dest="id=$sim" ;; *) dest="platform=iOS Simulator,name=$sim" ;; esac
ip="$(ipconfig getifaddr en0 || ipconfig getifaddr en1)" || { echo "no local network address: join Wi-Fi or Ethernet" >&2; exit 1; }
python3 leaktest/server.py "$ip" &
server=$!
trap 'kill $server 2>/dev/null' EXIT
sleep 1
kill -0 $server
command -v xcodegen >/dev/null || PATH="$PATH:/opt/homebrew/bin"
xcodegen generate >/dev/null
TEST_RUNNER_WISP_LEAK_SITE="$(scutil --get LocalHostName).local" xcodebuild test -project Wisp.xcodeproj -scheme Wisp -destination "$dest" \
  -only-testing:WispTests/ProxyLeakTests -only-testing:WispTests/ProxyLeakHelperTests
