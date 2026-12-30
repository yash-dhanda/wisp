#!/bin/sh
# The Worker on this computer, for tests: share links and accounts, with no rate limits and nothing sent to Cloudflare.
#     site/worker/dev.sh [port] [folder for its data]
# With no folder, the data is in a new one and gone when it stops.
set -e
cd "$(dirname "$0")/../.."
port="${1:-8799}"
data="${2:-$(mktemp -d)}"
mkdir -p "$data/empty"
here="$PWD"
if command -v cygpath >/dev/null; then here="$(cygpath -m "$here")"; data="$(cygpath -m "$data")"; fi # Git Bash on Windows
cat >"$data/wrangler.json" <<JSON
{ "name": "wisp-test", "main": "$here/site/worker/index.js", "compatibility_date": "2026-12-01",
  "assets": { "directory": "$data/empty", "binding": "ASSETS", "run_worker_first": ["/api/*"] },
  "durable_objects": { "bindings": [{ "name": "SHARES", "class_name": "Share" }, { "name": "ACCOUNTS", "class_name": "Account" }] },
  "migrations": [{ "tag": "v1", "new_sqlite_classes": ["Share", "Account"] }] }
JSON
export WRANGLER_SEND_METRICS=false
exec npx --yes wrangler dev --local --config "$data/wrangler.json" --port "$port" --ip 127.0.0.1 --persist-to "$data/state" --show-interactive-dev-session=false
