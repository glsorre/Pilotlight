#!/bin/sh
# Issue #56. launch.sh copies this into the Application Scripts folder of the sandbox check, as a
# user would save it there for Pilotlight. It runs outside the sandbox and asks Terminal.app to run
# its one argument in a new window. Throwaway.
[ $# -eq 1 ] || { echo "one argument: the command" >&2; exit 64; }
exec /usr/bin/osascript - "$1" <<'EOF'
on run argv
  tell application "Terminal"
    activate
    do script (item 1 of argv)
  end tell
end run
EOF
