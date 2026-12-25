#!/bin/sh
# Installs the Pilotlight relay or host agent as a service, updates it, and removes it. On Linux
# with systemd, and the host agent also on a Mac, with launchd.
#
#   curl -fsSL https://github.com/glsorre/Pilotlight/releases/latest/download/install.sh | sh -s -- relay
#
# A copy stays in /usr/local/lib/pilotlight. A systemd timer runs it once a day as root, with
# "update". On a Mac, launchd runs it every hour, with "scheduled": see there. Setup steps:
# relay/README.md, host-agent/README.md and host-agent/README-macos.md.
set -eu

RELEASES=https://github.com/glsorre/Pilotlight/releases
PROTOCOLS='=https'
# The public half of the key that signs every release.
RELEASE_KEY='ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAILuNMPD580UxeiRgNmt4K3OJwqNmuwNVKycawO/23Xcw'

BIN=/usr/local/bin
LIB=/usr/local/lib/pilotlight
ETC=/etc/pilotlight
# On a Mac: see choose.
UNITS=/etc/systemd/system
STATE=/var/lib/pilotlight
# Only on a Mac: the names of the two LaunchDaemons, and their logs.
LABEL=studio.flatlock.pilotlight.host-agent
UPDATE_LABEL=$LABEL-update
LOG=/Library/Logs/pilotlight-host-agent.log
UPDATE_LOG=/Library/Logs/pilotlight-update.log

say() { printf '%s\n' "$@"; }
die() {
  printf 'pilotlight: %s\n' "$*" >&2
  exit 1
}

on_mac() { [ "$SYSTEM" = Darwin ]; }

usage() {
  cat <<'END'
Usage: install.sh relay|host-agent [options]

  --allow <address>      Tailscale address of a Mac that may connect. Can be repeated.
  --host <name>=<MAC>    Relay only: a host that it may wake. Can be repeated.
  --user <account>       Host agent only: the account that it runs as. Yours by default.
  --listen <address>:<port>
                         Where it listens. This device's Tailscale address by default,
                         with port 7777 for the relay and 7778 for the host agent.
  --no-auto-update       Do not look for updates once a day.
  --uninstall            Remove it. Your config stays.

Without --allow and --host, the script asks. If there is a config already, it stays as it is.
END
}

# --- Which program ---------------------------------------------------------------------------

choose() {
  COMPONENT=$1
  PROGRAM=pilotlight-$COMPONENT
  CONFIG=$ETC/$COMPONENT.conf
  case $COMPONENT in
    relay) PORT=7777 OTHER=pilotlight-host-agent UNIT=$PROGRAM.service SERVICES=$UNIT ;;
    # One service for each account, though only one can use the port.
    host-agent) PORT=7778 OTHER=pilotlight-relay UNIT=$PROGRAM@.service SERVICES="$PROGRAM@*.service" ;;
    *) die "\"$COMPONENT\" must be relay or host-agent" ;;
  esac
  SERVICE_FILES="$UNIT pilotlight-update@.service pilotlight-update@.timer"
  if on_mac; then
    [ "$COMPONENT" = host-agent ] || die "the relay is for Linux only, not for a Mac"
    UNITS=/Library/LaunchDaemons STATE=/var/db/pilotlight
    UNIT=$LABEL.plist SERVICES=$LABEL
    SERVICE_FILES="$UNIT $UPDATE_LABEL.plist"
  fi
}

# The services of this program that run now.
running() {
  if on_mac; then
    [ -z "$(process_of "$LABEL")" ] || say "$LABEL"
    return
  fi
  systemctl list-units --plain --no-legend --state=active "$SERVICES" | cut -d' ' -f1
}

# The services of this program that start with the device.
enabled() {
  for link in "$UNITS"/multi-user.target.wants/$SERVICES; do
    [ ! -L "$link" ] || say "${link##*/}"
  done
}

# The process of a service, or nothing.
process_of() {
  if on_mac; then
    launchctl print "system/$1" 2> /dev/null | sed -n 's/^[[:space:]]*pid = \([0-9]*\)$/\1/p' | head -n 1
  else
    systemctl show -p MainPID --value "$1" | grep -vx 0 || true
  fi
}

installed_version() {
  [ -x "$BIN/$PROGRAM" ] || return 0
  # Older programs do not know --version.
  "$BIN/$PROGRAM" --version 2>/dev/null | sed -n "s/^$PROGRAM //p"
}

# Whether version $1 is older than version $2.
older() {
  [ "$1" != "$2" ] && [ "$(printf '%s\n%s\n' "$1" "$2" | sort -V | head -n 1)" = "$1" ]
}

# --- Download --------------------------------------------------------------------------------

download() {
  curl -fsSL --proto "$PROTOCOLS" --connect-timeout 20 --max-time 600 -o "$2" "$RELEASES/$1" ||
    die "cannot download $RELEASES/$1"
}

# Sets VERSION to the version of the latest release. The signature covers the version and the
# checksums of the archives.
fetch_manifest() {
  [ -n "$RELEASE_KEY" ] || die "this copy of install.sh is not from a release"
  download latest/download/manifest "$WORK/manifest"
  download latest/download/manifest.sig "$WORK/manifest.sig"
  say "pilotlight namespaces=\"pilotlight-release\" $RELEASE_KEY" > "$WORK/signers"
  ssh-keygen -Y verify -f "$WORK/signers" -I pilotlight -n pilotlight-release \
    -s "$WORK/manifest.sig" < "$WORK/manifest" > /dev/null 2>&1 ||
    die "the signature of the release is wrong, so nothing was installed"
  VERSION=$(sed -n 's/^version //p' "$WORK/manifest")
  say "$VERSION" | grep -Eqx '[0-9]+\.[0-9]+\.[0-9]+' || die "the release has no valid version"
}

# sha256sum is not on every Mac.
check_sum() {
  if command -v sha256sum > /dev/null; then sha256sum -c "$1"; else shasum -a 256 -c "$1"; fi
}

# Puts the files of the release in $WORK/new.
fetch_files() {
  case $(uname -m) in
    x86_64 | amd64) arch=x86_64 ;;
    aarch64 | arm64) arch=aarch64 ;;
    armv7l) arch=armv7 ;;
    *) die "there is no version for this processor: $(uname -m)" ;;
  esac
  # check_mac has checked the processor.
  ! on_mac || arch=macos-aarch64
  archive=$PROGRAM-$arch.tar.gz
  grep "^[0-9a-f]\{64\}  $archive\$" "$WORK/manifest" > "$WORK/checksum" ||
    die "release $VERSION has no $PROGRAM for this device: $archive"
  # Not "latest": that may be another release by now.
  download "download/services-v$VERSION/$archive" "$WORK/$archive"
  (cd "$WORK" && check_sum checksum > /dev/null 2>&1) ||
    die "the download is damaged, so nothing was installed"
  mkdir "$WORK/new"
  tar -xzf "$WORK/$archive" -C "$WORK/new" --no-same-owner
}

# --- Files -----------------------------------------------------------------------------------

# put <mode> <from> <to>: replaces a file in one step, also while it runs.
put() {
  $SUDO install -m "$1" "$2" "$3.new.$$"
  $SUDO mv -f "$3.new.$$" "$3"
}

# Installs the files in the folder $1. The program comes last: an update that stops half way still
# has the old version, so the next one repeats it.
put_files() {
  $SUDO install -d "$BIN" "$LIB" "$UNITS"
  for file in $SERVICE_FILES; do
    # Only the files for a Mac have something to fill in. The minute spreads the downloads.
    sed -e "s/YOUR_ACCOUNT/$ACCOUNT/" -e "s/UPDATE_MINUTE/$(($$ % 60))/" "$1/$file" > "$WORK/service"
    put 644 "$WORK/service" "$UNITS/$file"
  done
  put 755 "$1/install.sh" "$LIB/install.sh"
  put 755 "$1/$PROGRAM" "$BIN/$PROGRAM"
  on_mac || $SUDO systemctl daemon-reload
}

restart() {
  if on_mac; then
    unload "$1"
    load "$1"
  else
    $SUDO systemctl restart "$1"
  fi
}

# Whether a service still has the same process 10 seconds after its start.
stays_up() {
  # launchd does not wait until the program runs.
  ! on_mac || sleep 1
  pid=$(process_of "$1")
  [ -n "$pid" ] || return 1
  sleep 10
  on_mac || systemctl is-active --quiet "$1" || return 1
  [ "$(process_of "$1")" = "$pid" ]
}

# Restarts the services in $1. Fails if one does not stay up.
restart_all() {
  for service in $1; do
    restart "$service" && stays_up "$service" || return 1
  done
}

# --- Only on a Mac ---------------------------------------------------------------------------

check_mac() {
  # Not uname: it says x86_64 in a terminal that runs under Rosetta.
  [ "$(sysctl -n hw.optional.arm64 2> /dev/null)" = 1 ] ||
    die "on a Mac, this needs Apple silicon. For an Intel Mac, build it: host-agent/README-macos.md"
  [ "$(sw_vers -productVersion | cut -d. -f1)" -ge 14 ] || die "this needs macOS 14 or later"
  # The updater runs these files as root, so nobody else may replace them. Homebrew on an Intel Mac
  # gave some of these folders to the user, and they can move to a new Mac.
  for folder in /usr/local "$BIN" /usr/local/lib "$LIB"; do
    [ -e "$folder" ] || continue
    [ -z "$(find "$folder" -maxdepth 0 \( ! -user root -o -perm -020 -o -perm -002 \))" ] ||
      die "not only root can change $folder, so automatic updates are not safe there. To correct it:
  sudo chown root:wheel $folder && sudo chmod 755 $folder"
  done
}

loaded() { launchctl print "system/$1" > /dev/null 2>&1; }

load() {
  $SUDO launchctl enable "system/$1"
  $SUDO launchctl bootstrap system "$UNITS/$1.plist"
}

# launchd may need a moment to stop a service, and cannot load it again before that.
unload() {
  loaded "$1" || return 0
  $SUDO launchctl bootout "system/$1" 2> /dev/null || true
  for _ in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15; do
    loaded "$1" || return 0
    sleep 1
  done
  return 1
}

# The account in the LaunchDaemon file that is installed.
account_on_mac() {
  [ ! -e "$UNITS/$UNIT" ] || plutil -extract UserName raw -o - "$UNITS/$UNIT" 2> /dev/null || true
}

# Whether this is a dark wake: the Mac works for a moment, with the screen off, and sleeps again. An
# agent that starts then says hello, and the app would show a sleeping host as awake. If macOS does
# not say it in the way that is known here, this is false.
dark_wake() {
  can=$(pmset -g systemstate 2> /dev/null | grep 'Capabilities are:') || return 1
  case $can in
    *Graphics*) return 1 ;;
    *CPU*) return 0 ;;
    *) return 1 ;;
  esac
}

# Keeps the end of a log of more than 1 MB. In place, because launchd keeps the file open.
shorten() {
  [ -f "$1" ] && [ "$(wc -c < "$1")" -gt 1000000 ] || return 0
  tail -n 2000 "$1" > "$WORK/log"
  cat "$WORK/log" > "$1"
}

# Every hour, from launchd: a Mac that mostly sleeps would miss one fixed time in the day. Without a
# full day since the last look, or in a dark wake, it ends without network traffic.
scheduled() {
  on_mac || die "\"scheduled\" is only for a Mac"
  shorten "$LOG"
  shorten "$UPDATE_LOG"
  [ -z "$(find "$STATE/$COMPONENT.looked" -mmin -1440 2> /dev/null)" ] || return 0
  ! dark_wake || return 0
  update
}

# After this, "scheduled" waits a day. Not after a failed download: that is tried again in an hour.
looked() {
  on_mac || return 0
  mkdir -p "$STATE"
  : > "$STATE/$COMPONENT.looked"
}

# --- Update ----------------------------------------------------------------------------------

update() {
  [ "$(id -u)" = 0 ] || die "an update needs root: $UPDATE_NOW"
  [ -x "$BIN/$PROGRAM" ] || die "$PROGRAM is not installed"
  if on_mac; then
    ACCOUNT=$(account_on_mac)
    [ -n "$ACCOUNT" ] || die "there is no account in $UNITS/$UNIT. Run the install command again"
  fi
  before=$(installed_version)
  fetch_manifest
  if [ "$before" = "$VERSION" ] || { [ -n "$before" ] && older "$VERSION" "$before"; }; then
    looked
    say "$PROGRAM $before is up to date"
    return
  fi
  failed=$STATE/$COMPONENT.failed
  if [ -f "$failed" ] && [ "$(cat "$failed")" = "$VERSION" ]; then
    looked
    say "$PROGRAM $VERSION did not work here, so $before stays until the next release"
    return
  fi
  fetch_files
  looked

  # One step back.
  previous=$STATE/$COMPONENT.previous
  rm -rf "$previous"
  mkdir -p "$previous"
  cp -p "$BIN/$PROGRAM" "$LIB/install.sh" "$previous/"
  for file in $SERVICE_FILES; do
    cp -p "$UNITS/$file" "$previous/"
  done

  # A service that does not run stays like that: maybe the user stopped it.
  services=$(running)
  put_files "$WORK/new"
  if [ "$(installed_version)" = "$VERSION" ] && restart_all "$services"; then
    rm -f "$failed"
    say "updated $PROGRAM from ${before:-an unknown version} to $VERSION"
    return
  fi
  put_files "$previous"
  if restart_all "$services"; then
    say "$VERSION" > "$failed"
    die "$PROGRAM $VERSION does not work here, so ${before:-the old version} is back"
  fi
  # Then the cause is something else, such as Tailscale, and the next update tries again.
  die "$PROGRAM does not start, with $VERSION and with ${before:-the old version}"
}

# --- Install ---------------------------------------------------------------------------------

# ask <question>: the answer goes to ANSWER. The script itself comes through standard input.
ask() {
  printf '%s ' "$1" > /dev/tty
  IFS= read -r ANSWER < /dev/tty || die "no answer"
}

can_ask() { (: < /dev/tty) 2> /dev/null; }

# On a Mac, the command is often only inside the app.
tailscale() {
  app=/Applications/Tailscale.app/Contents/MacOS/Tailscale
  if ! (unset -f tailscale && command -v tailscale > /dev/null) && [ -x $app ]; then
    TAILSCALE_BE_CLI=1 $app "$@"
  else
    command tailscale "$@"
  fi
}

find_address() {
  [ -z "$LISTEN" ] || return 0
  address=$(tailscale ip -4 2> /dev/null | head -n 1) || true
  if on_mac && [ -z "$address" ] && can_ask; then
    ask "Tailscale address of this Mac, from its Tailscale menu:"
    address=$ANSWER
  fi
  if [ -z "$address" ] && ! on_mac; then
    (unset -f tailscale && command -v tailscale > /dev/null) || die "Tailscale is not installed on this device"
  fi
  [ -n "$address" ] || die "Tailscale has no address. Is it connected? See: tailscale status"
  LISTEN=$address:$PORT
}

ask_missing() {
  if [ -z "$ALLOW" ]; then
    macs=$(tailscale status 2> /dev/null | awk '$4 == "macOS" { print "  " $1 "  " $2 }') || true
    [ -z "$macs" ] || say "Macs in your tailnet:" "$macs"
    ask "Tailscale address of your Mac:"
    ALLOW="allow = $ANSWER
"
  fi
  [ "$COMPONENT" = relay ] && [ -z "$HOSTS" ] || return 0
  while :; do
    ask "Name of a host to wake, the same as in the app (empty: no more hosts):"
    [ -n "$ANSWER" ] || return 0
    name=$ANSWER
    ask "MAC address of $name on the home LAN:"
    HOSTS="${HOSTS}host $name = $ANSWER
"
  done
}

# Makes $WORK/config from the options and answers. The program itself checks it.
make_config() {
  given=$LISTEN$ALLOW$HOSTS
  find_address
  while :; do
    if [ -z "$ALLOW" ] || { [ "$COMPONENT" = relay ] && [ -z "$HOSTS" ]; }; then
      can_ask || die "there is no terminal to ask in. Use the options: see --help"
      ask_missing
    fi
    printf '# Setup steps and all options: %s/README.md in the repository.\nlisten = %s\n%s%s' \
      "$COMPONENT" "$LISTEN" "$ALLOW" "$HOSTS" > "$WORK/config"
    if problem=$("$WORK/new/$PROGRAM" --check "$WORK/config" 2>&1); then return; fi
    problem=$(say "$problem" | sed "s|^$PROGRAM: $WORK/config: ||")
    # Asks again only if every value came from an answer.
    [ -z "$given" ] || die "wrong config: $problem"
    say "That does not work: $problem" "Again, please."
    ALLOW='' HOSTS=''
    # On a Mac, this address may have been an answer too.
    if on_mac; then
      LISTEN=''
      find_address
    fi
  done
}

choose_service() {
  if [ "$COMPONENT" = relay ]; then
    SERVICE=$UNIT
    return
  fi
  if on_mac; then
    old=''
    [ -n "$ACCOUNT" ] || ACCOUNT=$(account_on_mac)
  else
    old=$(enabled | head -n 1)
  fi
  if [ -z "$ACCOUNT" ]; then
    if [ -n "$old" ]; then
      ACCOUNT=${old#"$PROGRAM@"}
      ACCOUNT=${ACCOUNT%.service}
    elif [ "$(id -u)" != 0 ]; then
      ACCOUNT=$(id -un)
    else
      ACCOUNT=${SUDO_USER:-}
    fi
  fi
  [ -n "$ACCOUNT" ] || die "choose the account that you connect to this host with: --user <account>"
  id "$ACCOUNT" > /dev/null 2>&1 || die "there is no account \"$ACCOUNT\""
  SERVICE=$PROGRAM@$ACCOUNT.service
  ! on_mac || SERVICE=$LABEL
}

firewall_hint() {
  if on_mac; then
    firewall=/usr/libexec/ApplicationFirewall/socketfilterfw
    case $($firewall --getglobalstate 2> /dev/null) in
      *enabled*)
        say "" "This Mac has its firewall on. If your own Mac cannot connect, allow the program:" \
          "  sudo $firewall --add $BIN/$PROGRAM" \
          "  sudo $firewall --unblockapp $BIN/$PROGRAM"
        ;;
    esac
    return
  fi
  port=$(sed -n 's/^[[:space:]]*listen[[:space:]]*=.*:\([0-9]*\)[[:space:]]*$/\1/p' "$CONFIG")
  if systemctl is-active --quiet firewalld; then
    say "" "This device has a firewall. If your Mac cannot connect, open the port:" \
      "  sudo firewall-cmd --permanent --zone=\"\$(sudo firewall-cmd --get-zone-of-interface=tailscale0 2>/dev/null || sudo firewall-cmd --get-default-zone)\" --add-port=$port/tcp" \
      "  sudo firewall-cmd --reload"
  elif systemctl is-active --quiet ufw; then
    say "" "This device has a firewall. If your Mac cannot connect, open the port:" \
      "  sudo ufw allow in on tailscale0 to any port $port proto tcp"
  fi
}

install_program() {
  choose_service
  before=$(installed_version)
  fetch_manifest
  if [ -n "$before" ] && older "$VERSION" "$before"; then
    die "$PROGRAM $before is installed, and the latest release is older: $VERSION"
  fi
  say "Downloading $PROGRAM $VERSION"
  fetch_files

  if [ -e "$CONFIG" ]; then
    say "Your config stays as it is: $CONFIG"
    [ -z "$ALLOW$HOSTS$LISTEN" ] || say "So --allow, --host and --listen were not used."
  else
    make_config
  fi

  [ -z "$SUDO" ] || say "Installing it needs sudo."
  put_files "$WORK/new"
  if [ ! -e "$CONFIG" ]; then
    $SUDO install -d "$ETC"
    # Readable for everyone: the relay runs as its own user.
    put 644 "$WORK/config" "$CONFIG"
  fi

  $SUDO rm -f "$STATE/$COMPONENT.failed"
  if on_mac; then
    # launchd opens the log as the agent's account, which cannot make files there.
    [ -e "$LOG" ] || $SUDO install -m 644 /dev/null "$LOG"
    $SUDO chown "$ACCOUNT" "$LOG"
  else
    # The host agent now runs as another account.
    for old in $(enabled) $(running); do
      [ "$old" = "$SERVICE" ] || $SUDO systemctl disable --now "$old"
    done
    $SUDO systemctl enable "$SERVICE"
  fi
  if ! restart_all "$SERVICE"; then
    if on_mac; then
      tail -n 10 "$LOG" || true
    else
      $SUDO journalctl -u "$SERVICE" -n 10 --no-pager -o cat || true
    fi
    die "$PROGRAM is installed, but does not stay up. The reason is above"
  fi

  log="journalctl -u $SERVICE"
  if on_mac; then
    log=$LOG
    unload "$UPDATE_LABEL" || die "launchd does not stop the updater. Run the install command again"
    if [ "$AUTO_UPDATE" = yes ]; then
      load "$UPDATE_LABEL"
      updates="It updates itself once a day. To turn that off, install it again with --no-auto-update"
    else
      # Stays off after a restart too.
      $SUDO launchctl disable "system/$UPDATE_LABEL"
      updates="It does not update itself. To update it: $UPDATE_NOW"
    fi
  elif [ "$AUTO_UPDATE" = yes ]; then
    $SUDO systemctl enable --now "pilotlight-update@$COMPONENT.timer"
    updates="It updates itself once a day. To turn that off: sudo systemctl disable --now pilotlight-update@$COMPONENT.timer"
  else
    $SUDO systemctl disable --now "pilotlight-update@$COMPONENT.timer"
    updates="It does not update itself. To update it: $UPDATE_NOW"
  fi
  say "" "$PROGRAM $VERSION runs, and starts with this device." "$updates" \
    "Config: $CONFIG" "Log: $log" \
    "Address for the app: $(sed -n 's/^[[:space:]]*listen[[:space:]]*=[[:space:]]*//p' "$CONFIG")"
  firewall_hint
}

# --- Uninstall -------------------------------------------------------------------------------

uninstall() {
  [ -e "$BIN/$PROGRAM" ] || [ -e "$UNITS/$UNIT" ] || die "$PROGRAM is not installed"
  if on_mac; then
    for service in "$UPDATE_LABEL" "$LABEL"; do
      unload "$service" || die "launchd does not stop $service. Try again"
    done
    for file in $SERVICE_FILES; do
      $SUDO rm -f "$UNITS/$file"
    done
    $SUDO rm -f "$BIN/$PROGRAM" "$LOG" "$UPDATE_LOG"
    $SUDO rm -rf "$LIB" "$STATE"
    removed
    return
  fi
  [ ! -e "$UNITS/pilotlight-update@.timer" ] ||
    $SUDO systemctl disable --now "pilotlight-update@$COMPONENT.timer"
  for service in $(enabled) $(running); do
    $SUDO systemctl disable --now "$service"
  done
  $SUDO rm -f "$BIN/$PROGRAM" "$UNITS/$UNIT" "$STATE/$COMPONENT.failed"
  $SUDO rm -rf "$STATE/$COMPONENT.previous"
  # The other program may be on the same device.
  if [ ! -e "$BIN/$OTHER" ]; then
    $SUDO rm -f "$UNITS/pilotlight-update@.service" "$UNITS/pilotlight-update@.timer"
    $SUDO rm -rf "$LIB" "$STATE"
  fi
  $SUDO systemctl daemon-reload
  removed
}

removed() {
  say "$PROGRAM is removed."
  [ ! -e "$CONFIG" ] || say "Your config is still there: $CONFIG"
}

# --- Start -----------------------------------------------------------------------------------

# Everything is in functions, so a download that stops half way runs nothing.
main() {
  SYSTEM=$(uname -s)
  ACTION=install AUTO_UPDATE=yes COMPONENT='' LISTEN='' ALLOW='' HOSTS='' ACCOUNT=''
  while [ $# -gt 0 ]; do
    case $1 in
      --allow | --host | --user | --listen) [ $# -gt 1 ] || die "$1 needs a value" ;;
    esac
    case $1 in
      -h | --help)
        usage
        exit
        ;;
      --allow)
        ALLOW="${ALLOW}allow = $2
"
        shift
        ;;
      --host)
        case $2 in *=*) ;; *) die "--host needs <name>=<MAC address>" ;; esac
        HOSTS="${HOSTS}host ${2%%=*} = ${2#*=}
"
        shift
        ;;
      --user)
        ACCOUNT=$2
        shift
        ;;
      --listen)
        LISTEN=$2
        shift
        ;;
      --no-auto-update) AUTO_UPDATE=no ;;
      --uninstall) ACTION=uninstall ;;
      # For the systemd timer.
      update) ACTION=update ;;
      # For launchd.
      scheduled) ACTION=scheduled ;;
      -*) die "unknown option $1. See --help" ;;
      *)
        [ -z "$COMPONENT" ] || die "one program at a time"
        COMPONENT=$1
        ;;
    esac
    shift
  done
  if [ -z "$COMPONENT" ]; then
    usage >&2
    exit 1
  fi
  choose "$COMPONENT"
  [ "$COMPONENT" = relay ] || [ -z "$HOSTS" ] || die "--host is for the relay only"
  [ "$COMPONENT" = host-agent ] || [ -z "$ACCOUNT" ] || die "--user is for the host agent only"

  case $SYSTEM in
    Linux)
      [ -d /run/systemd/system ] || die "this device does not use systemd"
      UPDATE_NOW="sudo systemctl start pilotlight-update@$COMPONENT"
      ;;
    Darwin)
      [ $ACTION = uninstall ] || check_mac
      UPDATE_NOW="sudo sh $LIB/install.sh update $COMPONENT"
      ;;
    *) die "this script is for Linux, and for a host that is a Mac" ;;
  esac
  SUDO=''
  if [ "$(id -u)" != 0 ]; then
    command -v sudo > /dev/null || die "there is no sudo here. Run this as root"
    SUDO=sudo
  fi
  if [ $ACTION != uninstall ]; then
    sum=sha256sum
    ! on_mac || sum=shasum
    for tool in curl tar $sum; do
      command -v "$tool" > /dev/null || die "$tool is missing. Install it first"
    done
    command -v ssh-keygen > /dev/null ||
      die "ssh-keygen is missing. Install openssh-client (Debian, Ubuntu) or openssh (Fedora, Arch) first"
  fi

  WORK=$(mktemp -d)
  trap 'rm -rf "$WORK"' EXIT
  trap 'exit 1' HUP INT TERM
  case $ACTION in
    install) install_program ;;
    update) update ;;
    scheduled) scheduled ;;
    uninstall) uninstall ;;
  esac
}

main "$@"
