#!/bin/sh
# Account tests in the iOS Simulator: starts the account server on this Mac (nothing goes to Cloudflare), runs the tests of
# two devices against it, and stops it.
# Usage: ios/accounttest.sh [simulator name or id]   (WISP_PORT: the server's port, if 8802 is taken)
set -e
cd "$(dirname "$0")"
sim="${1:-iPhone 18 Pro}"
case "$sim" in *-*-*-*-*) dest="id=$sim" ;; *) dest="platform=iOS Simulator,name=$sim" ;; esac
port="${WISP_PORT:-8802}"
if curl -s -m 3 -o /dev/null "http://127.0.0.1:$port/"; then echo "something is using port $port already" >&2; exit 1; fi
data="$(mktemp -d)"
set -m # a group of its own, so that all of it can be stopped
../site/worker/dev.sh "$port" "$data" >"$data/log.txt" 2>&1 &
server=$!
set +m
trap 'kill -- -$server 2>/dev/null; rm -rf "$data"' EXIT
n=0
until [ "$(curl -s -m 2 -o /dev/null -w '%{http_code}' "http://127.0.0.1:$port/api/account/state")" = 401 ]; do
    n=$((n + 1))
    if [ $n -gt 60 ] || ! kill -0 $server 2>/dev/null; then cat "$data/log.txt" >&2; exit 1; fi
    sleep 1
done
command -v xcodegen >/dev/null || PATH="$PATH:/opt/homebrew/bin"
xcodegen generate >/dev/null
TEST_RUNNER_WISP_TEST_API="http://127.0.0.1:$port/api/account" xcodebuild test -project Wisp.xcodeproj -scheme Wisp -destination "$dest" -derivedDataPath build/dd \
  -only-testing:WispTests/AccountWorkerTests
