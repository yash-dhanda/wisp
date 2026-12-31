#!/bin/sh
# The Worker on this computer, for tests: share links and accounts, with no rate limits and nothing sent to Cloudflare.
#     site/worker/dev.sh [port] [folder for its data]
# With no folder, the data is in a new one and gone when it stops.
set -eu
stop() { echo "dev.sh: $*" >&2; exit 1; }
port="${1:-8799}"
case "$port" in *[!0-9]* | '') stop "$port is not a port" ;; esac
{ [ "$port" -ge 1 ] && [ "$port" -le 65535 ]; } || stop "$port is not a port (1 to 65535)"
# Wrangler would take another port without a word, and a test would ask whatever answers on this one.
if command -v nc > /dev/null && nc -z 127.0.0.1 "$port" 2> /dev/null; then stop "port $port is in use"; fi
command -v npx > /dev/null || stop "it needs Node.js (npx is not on the PATH)"
if [ -n "${2:-}" ]; then
    mkdir -p "$2/empty"
    data="$(cd "$2" && pwd)"
    own=
else
    data="$(mktemp -d "${TMPDIR:-/tmp}/wisp-dev.XXXXXX")"
    own=1
    mkdir "$data/empty"
fi
cd "$(dirname "$0")/../.."
here="$PWD"
folder="$data"
if command -v cygpath >/dev/null; then here="$(cygpath -m "$here")"; data="$(cygpath -m "$data")"; fi # Git Bash on Windows
cat >"$folder/wrangler.json" <<JSON
{ "name": "wisp-test", "main": "$here/site/worker/index.js", "compatibility_date": "2026-12-01",
  "assets": { "directory": "$data/empty", "binding": "ASSETS", "run_worker_first": ["/api/*"] },
  "durable_objects": { "bindings": [{ "name": "SHARES", "class_name": "Share" }, { "name": "ACCOUNTS", "class_name": "Account" }] },
  "migrations": [{ "tag": "v1", "new_sqlite_classes": ["Share", "Account"] }] }
JSON
export WRANGLER_SEND_METRICS=false
set -- --yes wrangler dev --local --config "$data/wrangler.json" --port "$port" --ip 127.0.0.1 --persist-to "$data/state" --show-interactive-dev-session=false
[ -n "$own" ] || exec npx "$@"
npx "$@" &
server=$!
trap 'kill "$server" 2> /dev/null || true' INT TERM HUP
code=0
wait "$server" || code=$?
# A signal ends the first wait at once; the server may still write.
wait "$server" 2> /dev/null || true
rm -rf "$folder"
exit "$code"
