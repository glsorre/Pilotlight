#!/bin/sh
# Installs the Pilotlight relay or host agent as a systemd service, updates it, and removes it.
#
#   curl -fsSL https://github.com/glsorre/Pilotlight/releases/latest/download/install.sh | sh -s -- relay
#
# A copy stays in /usr/local/lib/pilotlight. A systemd timer runs it once a day as root, with
# "update". Setup steps: relay/README.md and host-agent/README.md.
set -eu

RELEASES=https://github.com/glsorre/Pilotlight/releases
PROTOCOLS='=https'
# The public half of the key that signs every release.
RELEASE_KEY='ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAILuNMPD580UxeiRgNmt4K3OJwqNmuwNVKycawO/23Xcw'

BIN=/usr/local/bin
LIB=/usr/local/lib/pilotlight
ETC=/etc/pilotlight
UNITS=/etc/systemd/system
STATE=/var/lib/pilotlight

say() { printf '%s\n' "$@"; }
die() {
  printf 'pilotlight: %s\n' "$*" >&2
  exit 1
}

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
}

# The services of this program that run now.
running() {
  systemctl list-units --plain --no-legend --state=active "$SERVICES" | cut -d' ' -f1
}

# The services of this program that start with the device.
enabled() {
  for link in "$UNITS"/multi-user.target.wants/$SERVICES; do
    [ ! -L "$link" ] || say "${link##*/}"
  done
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

# Puts the files of the release in $WORK/new.
fetch_files() {
  case $(uname -m) in
    x86_64 | amd64) arch=x86_64 ;;
    aarch64 | arm64) arch=aarch64 ;;
    armv7l) arch=armv7 ;;
    *) die "there is no version for this processor: $(uname -m)" ;;
  esac
  archive=$PROGRAM-$arch.tar.gz
  grep "^[0-9a-f]\{64\}  $archive\$" "$WORK/manifest" > "$WORK/checksum" ||
    die "there is no $PROGRAM for this processor: $(uname -m)"
  # Not "latest": that may be another release by now.
  download "download/services-v$VERSION/$archive" "$WORK/$archive"
  (cd "$WORK" && sha256sum -c checksum > /dev/null 2>&1) ||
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
  put 644 "$1/$UNIT" "$UNITS/$UNIT"
  put 644 "$1/pilotlight-update@.service" "$UNITS/pilotlight-update@.service"
  put 644 "$1/pilotlight-update@.timer" "$UNITS/pilotlight-update@.timer"
  put 755 "$1/install.sh" "$LIB/install.sh"
  put 755 "$1/$PROGRAM" "$BIN/$PROGRAM"
  $SUDO systemctl daemon-reload
}

# Whether a service still has the same process 10 seconds after its start.
stays_up() {
  pid=$(systemctl show -p MainPID --value "$1")
  [ "$pid" != 0 ] || return 1
  sleep 10
  systemctl is-active --quiet "$1" && [ "$(systemctl show -p MainPID --value "$1")" = "$pid" ]
}

# Restarts the services in $1. Fails if one does not stay up.
restart_all() {
  for service in $1; do
    $SUDO systemctl restart "$service" && stays_up "$service" || return 1
  done
}

# --- Update ----------------------------------------------------------------------------------

update() {
  [ "$(id -u)" = 0 ] || die "an update needs root: sudo systemctl start pilotlight-update@$COMPONENT"
  [ -x "$BIN/$PROGRAM" ] || die "$PROGRAM is not installed"
  before=$(installed_version)
  fetch_manifest
  if [ "$before" = "$VERSION" ] || { [ -n "$before" ] && older "$VERSION" "$before"; }; then
    say "$PROGRAM $before is up to date"
    return
  fi
  failed=$STATE/$COMPONENT.failed
  if [ -f "$failed" ] && [ "$(cat "$failed")" = "$VERSION" ]; then
    say "$PROGRAM $VERSION did not work here, so $before stays until the next release"
    return
  fi
  fetch_files

  # One step back.
  previous=$STATE/$COMPONENT.previous
  rm -rf "$previous"
  mkdir -p "$previous"
  for file in "$BIN/$PROGRAM" "$LIB/install.sh" "$UNITS/$UNIT" \
    "$UNITS/pilotlight-update@.service" "$UNITS/pilotlight-update@.timer"; do
    cp -p "$file" "$previous/"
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

find_address() {
  [ -z "$LISTEN" ] || return 0
  command -v tailscale > /dev/null || die "Tailscale is not installed on this device"
  address=$(tailscale ip -4 2> /dev/null | head -n 1) || true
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
  done
}

choose_service() {
  if [ "$COMPONENT" = relay ]; then
    SERVICE=$UNIT
    return
  fi
  old=$(enabled | head -n 1)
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
}

firewall_hint() {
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

  # The host agent now runs as another account.
  for old in $(enabled) $(running); do
    [ "$old" = "$SERVICE" ] || $SUDO systemctl disable --now "$old"
  done
  $SUDO rm -f "$STATE/$COMPONENT.failed"
  $SUDO systemctl enable "$SERVICE"
  if ! restart_all "$SERVICE"; then
    $SUDO journalctl -u "$SERVICE" -n 10 --no-pager -o cat || true
    die "$PROGRAM is installed, but does not stay up. The reason is above"
  fi

  if [ "$AUTO_UPDATE" = yes ]; then
    $SUDO systemctl enable --now "pilotlight-update@$COMPONENT.timer"
    updates="It updates itself once a day. To turn that off: sudo systemctl disable --now pilotlight-update@$COMPONENT.timer"
  else
    $SUDO systemctl disable --now "pilotlight-update@$COMPONENT.timer"
    updates="It does not update itself. To update it: sudo systemctl start pilotlight-update@$COMPONENT"
  fi
  say "" "$PROGRAM $VERSION runs, and starts with this device." "$updates" \
    "Config: $CONFIG" "Log: journalctl -u $SERVICE" \
    "Address for the app: $(sed -n 's/^[[:space:]]*listen[[:space:]]*=[[:space:]]*//p' "$CONFIG")"
  firewall_hint
}

# --- Uninstall -------------------------------------------------------------------------------

uninstall() {
  [ -e "$BIN/$PROGRAM" ] || [ -e "$UNITS/$UNIT" ] || die "$PROGRAM is not installed"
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
  say "$PROGRAM is removed."
  [ ! -e "$CONFIG" ] || say "Your config is still there: $CONFIG"
}

# --- Start -----------------------------------------------------------------------------------

# Everything is in functions, so a download that stops half way runs nothing.
main() {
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

  [ "$(uname -s)" = Linux ] || die "this script is for Linux. For a Mac: host-agent/README-macos.md"
  [ -d /run/systemd/system ] || die "this device does not use systemd"
  SUDO=''
  if [ "$(id -u)" != 0 ]; then
    command -v sudo > /dev/null || die "there is no sudo here. Run this as root"
    SUDO=sudo
  fi
  if [ $ACTION != uninstall ]; then
    for tool in curl tar sha256sum; do
      command -v $tool > /dev/null || die "$tool is missing. Install it first"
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
    uninstall) uninstall ;;
  esac
}

main "$@"
