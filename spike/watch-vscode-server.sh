#!/bin/sh
# Kill gate watcher (AGENTS.md §2.3). Run on the host. Read-only: it only lists
# VS Code Server build directories and prints a timestamped line on any change.
# Usage: sh watch-vscode-server.sh [interval-seconds]   (stop with Ctrl-C)
interval=${1:-5}

list() {
  ls -1 "$HOME/.vscode-server/cli/servers" "$HOME/.vscode-server/bin" 2>/dev/null
  # Dev Containers keep their server in the "vscode" Docker volume.
  if command -v docker >/dev/null 2>&1 && docker volume inspect vscode >/dev/null 2>&1; then
    echo "[docker volume vscode]"
    # Layout is bin/<platform>/<commit>, so list two levels deep.
    docker run --rm -v vscode:/vscode:ro alpine find /vscode/vscode-server/bin -mindepth 2 -maxdepth 2 2>/dev/null
  fi
}

prev=$(list)
echo "$(date '+%F %T') start:"
echo "$prev"
while sleep "$interval"; do
  now=$(list)
  if [ "$now" != "$prev" ]; then
    echo "$(date '+%F %T') CHANGED:"
    echo "$now"
    prev=$now
  fi
done
