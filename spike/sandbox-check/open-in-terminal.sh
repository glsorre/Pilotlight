#!/bin/sh
# Issue #56. launch.sh copies this into the Application Scripts folder of the sandbox check, as a
# user would save it there for Pilotlight. It runs outside the sandbox and asks a terminal app to
# run a command in a new window. Throwaway.
# Arguments: Terminal|iTerm <command>
[ $# -eq 2 ] || { echo "arguments: Terminal|iTerm <command>" >&2; exit 64; }
case $1 in
  Terminal)
    exec /usr/bin/osascript - "$2" <<'EOF'
on run argv
  tell application "Terminal"
    activate
    do script (item 1 of argv)
  end tell
end run
EOF
    ;;
  iTerm)
    # The window's shell reads the line, like a typed one.
    exec /usr/bin/osascript - "$2" <<'EOF'
on run argv
  tell application "iTerm"
    activate
    set w to (create window with default profile)
    tell current session of w to write text (item 1 of argv)
  end tell
end run
EOF
    ;;
  *) echo "unknown app: $1" >&2; exit 64 ;;
esac
