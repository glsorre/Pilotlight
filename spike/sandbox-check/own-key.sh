#!/usr/bin/env bash
# Issue #2. Can a sandboxed app use ssh with a key kept in its own folder? macOS only, throwaway.
# Usage: spike/sandbox-check/own-key.sh <ssh name>
# Uses your normal ssh to add a temporary key to ~/.ssh/authorized_keys on that machine,
# and removes it at the end, also after a failure or Ctrl+C.
set -euo pipefail
[ $# -eq 1 ] || { sed -n '3,5p' "$0"; exit 64; }
name=$1
. "$(dirname "$0")/build.sh"

echo "== create a key in the sandbox"
created=$(run_sandboxed own-key create)
echo "$created"
public=$(grep -E '^ssh-ed25519 [A-Za-z0-9+/=]+ pilotlight-sandbox-check$' <<<"$created") ||
  { echo "No key was created: stopping. Nothing was changed on $name."; exit 1; }

clean_up() {
  echo "== clean up"
  ssh -- "$name" 'f=~/.ssh/authorized_keys; t=$(mktemp) &&
    { grep -v " pilotlight-sandbox-check$" "$f" > "$t" || [ $? -eq 1 ]; } &&
    cat "$t" > "$f" && rm "$t" &&
    ! grep -q " pilotlight-sandbox-check$" "$f"' &&
    echo "OK   temporary key removed from $name" ||
    echo "FAIL remove the pilotlight-sandbox-check line from ~/.ssh/authorized_keys on $name yourself"
  run_sandboxed own-key delete
}
trap clean_up EXIT

echo "== add the temporary key to $name"
# `restrict` turns off forwarding and terminals. The key text was checked above.
# The first echo keeps the line separate if the file does not end with a new line.
ssh -- "$name" "umask 077; mkdir -p ~/.ssh; f=~/.ssh/authorized_keys
  if [ -s \$f ] && [ -n \"\$(tail -c 1 \$f)\" ]; then echo >> \$f; fi
  echo 'restrict $public' >> \$f"

echo "== connect from the sandbox with that key"
run_sandboxed own-key test "$name"
