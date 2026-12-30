#!/bin/sh
# One account on two kinds of device: wisp on this Mac makes it, wisp in the iOS Simulator logs in, opens the profiles and
# adds one, and the Mac takes them back. The account server runs on this Mac (nothing goes to Cloudflare).
# Usage: ios/mactest.sh [simulator name or id]
set -e
cd "$(dirname "$0")"
sim="${1:-iPhone 18 Pro}"
port="${WISP_PORT:-8803}"
case "$sim" in *-*-*-*-*) dest="id=$sim" ;; *) dest="platform=iOS Simulator,name=$sim" ;; esac
if curl -s -m 3 -o /dev/null "http://127.0.0.1:$port/"; then echo "something is using port $port already" >&2; exit 1; fi
(cd .. && cargo build --release)
command -v xcodegen >/dev/null || PATH="$PATH:/opt/homebrew/bin"
xcodegen generate >/dev/null
xcodebuild build-for-testing -quiet -project Wisp.xcodeproj -scheme Wisp -destination "$dest" -derivedDataPath build/dd

data="$(mktemp -d)"
api="http://127.0.0.1:$port/api/account"
user="meet-$(od -An -N6 -tx1 /dev/urandom | tr -d ' \n')"
set -m # a group each, so that all of it can be stopped
../site/worker/dev.sh "$port" "$data/server" >"$data/server.txt" 2>&1 &
server=$!
set +m
trap 'kill -- -$server 2>/dev/null || true; kill $mac 2>/dev/null || true; rm -rf "$data"' EXIT # wisp has ended by then
wait_for() { # <what> <command>
    n=0
    until eval "$2"; do
        n=$((n + 1))
        if [ $n -gt 90 ]; then echo "waited too long for $1" >&2; cat "$data"/*.txt >&2; exit 1; fi
        sleep 1
    done
}
wait_for "the account server" '[ "$(curl -s -m 2 -o /dev/null -w "%{http_code}" "$api/state")" = 401 ]'
WISP_MEET="$user" WISP_ACCOUNT_API="$api" ../target/release/wisp --apptest iphone >"$data/mac.txt" 2>&1 &
mac=$!
wait_for "wisp on this Mac" 'grep -q "^ready for the iPhone" "$data/mac.txt" || ! kill -0 $mac 2>/dev/null'
status=0
TEST_RUNNER_WISP_MEET="$user" TEST_RUNNER_WISP_MEET_API="$api" xcodebuild test-without-building -project Wisp.xcodeproj -scheme Wisp \
    -destination "$dest" -derivedDataPath build/dd -only-testing:WispTests/MacTests || status=$?
[ $status = 0 ] || kill $mac 2>/dev/null || true
wait $mac || status=$?
cat "$data/mac.txt"
exit $status
