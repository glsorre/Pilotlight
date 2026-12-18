#!/usr/bin/env bash
# Issue #2. Runs the same checks without and with the App Sandbox. macOS only, throwaway.
# Usage: spike/sandbox-check/run.sh <tailnet name> <ssh name> <broadcast ip> <tcp host:port>
# Needs the Xcode command line tools. Signs locally: no Apple account needed.
set -euo pipefail
[ $# -eq 4 ] || { sed -n '3,4p' "$0"; exit 64; }
here=$(cd "$(dirname "$0")" && pwd)

ts=${TAILSCALE:-}
if [ -z "$ts" ]; then
  ts=/Applications/Tailscale.app/Contents/MacOS/Tailscale
  [ -x "$ts" ] || ts=$(command -v tailscale || echo /usr/local/bin/tailscale)
fi

. "$here/build.sh"

echo "tailscale: $ts"
echo "== control (no sandbox)"
"$out/control" "$ts" "$@"
echo "== app with the sandbox"
run_sandboxed "$ts" "$@"
