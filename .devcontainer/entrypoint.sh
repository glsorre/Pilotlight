#!/usr/bin/env bash
set -e

REPO_DIR="/workspaces/Pilotlight"
XERJ="/home/vscode/.local/bin/xerj"
DATA_DIR="/home/vscode/.xerj"

if [ -x "$XERJ" ]; then
  "$XERJ" --insecure --data-dir "$DATA_DIR" >/tmp/xerj.log 2>&1 &

  # Wait up to 5s for xerj to listen on port 9200 before indexing
  for _ in $(seq 1 50); do
    if (echo >/dev/tcp/127.0.0.1/9200) >/dev/null 2>&1; then
      break
    fi
    sleep 0.1
  done

  "$XERJ" autoindex "$REPO_DIR" --fresh >/tmp/xerj-autoindex.log 2>&1 || true
fi

exec "$@"
