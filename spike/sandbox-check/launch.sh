#!/usr/bin/env bash
# Issue #56. Can a sandboxed app open a terminal app with a command, or a link in VS Code?
# macOS only, throwaway. Changes nothing on the host. Usage:
#   launch.sh default                                       the app macOS uses for ssh:// links
#   launch.sh terminal <host id> <user@address> <command>   Terminal.app, through a .command file
#   launch.sh ghostty  <host id> <user@address> <command>   Ghostty, with -e
#   launch.sh terminal-file   <host id> <user@address> <command>   Terminal.app, .terminal file
#   launch.sh terminal-script <host id> <user@address> <command>   Terminal.app, user script
#   launch.sh iterm-script    <host id> <user@address> <command>   iTerm2, user script
#   launch.sh url <link>                                    any link, e.g. vscode://...
# <host id> is the host's id in Pilotlight's settings.json, not shown in Settings. The terminal logs in
# with Pilotlight's own key and known hosts, then runs <command> on the host with a terminal, e.g.
# 'docker exec -it NAME sh'.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
usage() { sed -n '3,13p' "$0"; exit 64; }
[ $# -ge 1 ] || usage

# The folder of the real, sandboxed Pilotlight.
folder="$HOME/Library/Containers/studio.flatlock.pilotlight/Data/Library/Application Support/Pilotlight/ssh"

# One line of sh that the terminal runs.
ssh_line() {
  [ -r "$folder/id_ed25519" ] || { echo "No key in $folder: open Pilotlight once first." >&2; exit 1; }
  printf 'exec /usr/bin/ssh -t -F /dev/null -i %q -o IdentitiesOnly=yes -o IdentityAgent=none' "$folder/id_ed25519"
  printf ' -o GlobalKnownHostsFile=/dev/null -o %q -o StrictHostKeyChecking=yes' "UserKnownHostsFile=\"$folder/known_hosts\""
  printf ' -o HostKeyAlias=%q -- %q %q\n' "$1" "$2" "$3"
}

. "$here/build.sh"
case $1 in
  default) [ $# -eq 1 ] || usage; run_sandboxed launch default ;;
  terminal)
    [ $# -eq 4 ] || usage
    line=$(ssh_line "$2" "$3" "$4")
    echo "command: $line"
    run_sandboxed launch command-file /System/Applications/Utilities/Terminal.app "$line" ;;
  ghostty)
    [ $# -eq 4 ] || usage
    line=$(ssh_line "$2" "$3" "$4")
    echo "command: $line"
    run_sandboxed launch app /Applications/Ghostty.app -e /bin/sh -c "$line" ;;
  terminal-file)
    [ $# -eq 4 ] || usage
    line=$(ssh_line "$2" "$3" "$4")
    echo "command: $line"
    run_sandboxed launch terminal-file "$line" ;;
  terminal-script|iterm-script)
    [ $# -eq 4 ] || usage
    [ "$1" = terminal-script ] && target=Terminal || target=iTerm
    line=$(ssh_line "$2" "$3" "$4")
    echo "command: $line"
    # As the user would save it for Pilotlight. macOS may ask once whether it may control the app.
    scripts="$HOME/Library/Application Scripts/studio.flatlock.pilotlight.sandboxcheck"
    mkdir -p "$scripts"
    install -m 755 "$here/open-in-terminal.sh" "$scripts/open-in-terminal.sh"
    run_sandboxed launch user-script open-in-terminal.sh "$target" "$line" ;;
  url) [ $# -eq 2 ] || usage; run_sandboxed launch url "$2" ;;
  *) usage ;;
esac
