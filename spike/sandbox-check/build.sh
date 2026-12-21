# Sourced by run.sh, own-key.sh, netbird.sh and launch.sh. Builds the check with and without the sandbox.
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
out=$(mktemp -d)
app=$out/SandboxCheck.app
mkdir -p "$app/Contents/MacOS"
cp "$here/Info.plist" "$app/Contents/Info.plist"
swiftc -O "$here"/*.swift -o "$out/control"
cp "$out/control" "$app/Contents/MacOS/SandboxCheck"
codesign --force --sign - --options runtime \
  --entitlements "$here/SandboxCheck.entitlements" "$app" 2>/dev/null

# `open` starts it like a real app, so it does not inherit Terminal's permissions.
run_sandboxed() {
  : > "$out/log"
  open -n -W --stdout "$out/log" --stderr "$out/log" "$app" --args "$@" || true
  tr -d '\r' < "$out/log"
  grep -q '^done' "$out/log" || echo "The sandboxed app did not finish. Look in Console.app for SandboxCheck."
}
