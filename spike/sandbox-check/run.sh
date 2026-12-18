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

out=$(mktemp -d)
app=$out/SandboxCheck.app
mkdir -p "$app/Contents/MacOS"
cp "$here/Info.plist" "$app/Contents/Info.plist"
swiftc -O "$here/main.swift" -o "$out/control"
cp "$out/control" "$app/Contents/MacOS/SandboxCheck"
codesign --force --sign - --options runtime \
  --entitlements "$here/SandboxCheck.entitlements" "$app"

echo "tailscale: $ts"
echo "== control (no sandbox)"
"$out/control" "$ts" "$@"
echo "== app with the sandbox"
# `open` starts it like a real app, so it does not inherit Terminal's permissions.
touch "$out/log"
open -n -W --stdout "$out/log" --stderr "$out/log" "$app" --args "$ts" "$@" || true
cat "$out/log"
grep -q '^done' "$out/log" || echo "The sandboxed app did not finish. Look in Console.app for SandboxCheck."
