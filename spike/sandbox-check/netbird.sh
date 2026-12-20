#!/usr/bin/env bash
# Issue #34. Can a sandboxed app use NetBird? macOS only, throwaway.
# Usage: spike/sandbox-check/netbird.sh <host name or NetBird IP> <port that answers, such as 22>
# Needs the Xcode command line tools. Signs locally: no Apple account needed.
set -euo pipefail
[ $# -eq 2 ] || { sed -n '3,4p' "$0"; exit 64; }
nb=${NETBIRD:-$(command -v netbird || echo /Applications/NetBird.app/Contents/MacOS/netbird)}
[ -x "$nb" ] || { echo "NetBird is not installed: no program at $nb. If it is somewhere else, set NETBIRD to its path."; exit 1; }
. "$(dirname "$0")/build.sh"

echo "netbird: $nb, $("$nb" version)"
echo "== control (no sandbox)"
"$out/control" netbird "$nb" "$@"
echo "== app with the sandbox"
run_sandboxed netbird "$nb" "$@"
