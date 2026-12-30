#!/bin/sh
# Does HTTP/3 (UDP) get around a profile's proxy? Needs a certificate the browser trusts, so this makes a throwaway
# certificate and a throwaway simulator, runs the one test there, and deletes both.
set -e
cd "$(dirname "$0")/.."
ip="$(ipconfig getifaddr en0 || ipconfig getifaddr en1)" || { echo "no local network address: join Wi-Fi or Ethernet" >&2; exit 1; }
name="$(scutil --get LocalHostName).local"
dir="$(mktemp -d)"
sim="$(xcrun simctl create wisp-http3 "${1:-iPhone 18 Pro}")"
server=""
trap 'test -z "$server" || kill $server 2>/dev/null; xcrun simctl shutdown "$sim" >/dev/null 2>&1 || true; xcrun simctl delete "$sim"; rm -rf "$dir"' EXIT

openssl req -x509 -newkey rsa:2048 -nodes -days 7 -subj "/CN=wisp leak test CA" -keyout "$dir/ca.key" -out "$dir/ca.pem" \
  -addext "basicConstraints=critical,CA:TRUE" -addext "keyUsage=critical,keyCertSign,cRLSign" 2>/dev/null
openssl req -newkey rsa:2048 -nodes -subj "/CN=$name" -keyout "$dir/leaf.key" -out "$dir/leaf.csr" 2>/dev/null
printf 'subjectAltName=DNS:%s,DNS:*.wisp-test\nextendedKeyUsage=serverAuth\nbasicConstraints=CA:FALSE\n' "$name" > "$dir/ext"
openssl x509 -req -in "$dir/leaf.csr" -CA "$dir/ca.pem" -CAkey "$dir/ca.key" -CAcreateserial -days 7 -extfile "$dir/ext" -out "$dir/leaf.pem" 2>/dev/null
rm "$dir/ca.key"

xcrun simctl boot "$sim"
xcrun simctl bootstatus "$sim" >/dev/null
xcrun simctl keychain "$sim" add-root-cert "$dir/ca.pem"
python3 leaktest/server.py "$ip" "$dir" &
server=$!
sleep 1
kill -0 $server
command -v xcodegen >/dev/null || PATH="$PATH:/opt/homebrew/bin"
xcodegen generate >/dev/null
TEST_RUNNER_WISP_LEAK_SITE="$name" TEST_RUNNER_WISP_LEAK_TLS=1 xcodebuild test -project Wisp.xcodeproj -scheme Wisp \
  -destination "id=$sim" -only-testing:WispTests/ProxyLeakTests/testNoHTTP3GoesAroundTheProxy \
  -only-testing:WispTests/ProxyLeakHelperTests/testNoHTTP3GoesAroundTheProxy
