#!/usr/bin/env bash
# For CI: installs, updates and removes the relay and the host agent with install.sh, under the
# real systemd. Changes the computer that it runs on.
set -euo pipefail
[ "${CI:-}" = true ] || { echo "only for CI" >&2; exit 1; }
cd "$(dirname "$0")/.."

T=/opt/pilotlight-test
IP=100.64.0.1
ARCH=$(uname -m)
CONF=/etc/pilotlight/relay.conf
UPDATE=pilotlight-update@relay
finish() {
  local status=$?
  [ $status = 0 ] || sudo journalctl -n 80 --no-pager -u "pilotlight-*"
  exit $status
}
trap finish EXIT

step() { echo "== $*"; }
fail() { echo "FAILED: $*" >&2; exit 1; }
# has <text> <command>: the output, with errors, must contain the text.
has() {
  local text=$1 out; shift
  out=$("$@" 2>&1) || true
  grep -qF -- "$text" <<< "$out" || { echo "$out"; fail "no \"$text\" in: $*"; }
}
version() { "/usr/local/bin/pilotlight-$1" --version | cut -d' ' -f2; }
is() { [ "$1" = "$2" ] || fail "\"$1\" is not \"$2\""; }
answers() { [ "$(echo 'wake nobody' | timeout 5 nc -s $IP $IP "$(sed -n 's/^listen = .*://p' $CONF)")" = "err unknown host" ] || fail "the relay does not answer"; }
# The update, also right after another one.
update() { sudo systemctl reset-failed "$UPDATE" 2> /dev/null || true; sudo systemctl start "$UPDATE"; }

cargo build --bins
sudo install -d -o "$USER" $T
# A stand-in for Tailscale.
sudo ip address add $IP/32 dev lo
mkdir $T/bin
# shellcheck disable=SC2016
printf '#!/bin/sh\n[ "$1" != ip ] || echo %s\n' $IP > $T/bin/tailscale
chmod +x $T/bin/tailscale
export PATH=$T/bin:$PATH

# A copy of the repository's files with its own key, and a folder instead of GitHub.
KEYS=$(mktemp -d)
ssh-keygen -q -t ed25519 -N '' -C test -f "$KEYS/key"
ssh-keygen -q -t ed25519 -N '' -C other -f "$KEYS/other"
mkdir $T/repo
cp -R install relay host-agent scripts LICENSE $T/repo/
sed -i -e "s|^RELEASES=.*|RELEASES=file://$T/releases|" -e "s|^PROTOCOLS=.*|PROTOCOLS='=file'|" \
  -e "s|sleep 10|sleep 3|" \
  -e "s|^RELEASE_KEY=.*|RELEASE_KEY='$(cut -d' ' -f1,2 "$KEYS/key.pub")'|" $T/repo/install/install.sh
install -m 755 target/debug/pilotlight-relay target/debug/pilotlight-host-agent $T/

# release <version> [broken]: both programs, with that version. A broken one stops at once.
release() {
  local out=$T/releases/download/services-v$1 component
  for component in relay host-agent; do
    { echo '#!/bin/sh'
      echo "[ \"\$1\" != --version ] || { echo pilotlight-$component $1; exit; }"
      [ "${2:-}" != broken ] || echo 'exit 1'
      echo "exec $T/pilotlight-$component \"\$@\""; } > $T/program
    $T/repo/scripts/package-services.sh $component "$ARCH" $T/program "$out"
  done
  $T/repo/scripts/sign-services.sh "$1" "$out" "$KEYS/key" > /dev/null
  mkdir -p $T/releases/latest
  ln -sfn "$out" $T/releases/latest/download
}
installer() { sh -s -- "$@" < $T/releases/latest/download/install.sh; }
RELAY=(relay --allow "$IP" --host laptop=aa:bb:cc:dd:ee:01)

step "the release key in install.sh is a valid public key"
grep -q '(ED25519)$' <<< "$(sed -n "s/^RELEASE_KEY='\(.*\)'$/\1/p" install/install.sh | ssh-keygen -lf -)" ||
  fail "RELEASE_KEY in install/install.sh is not an ed25519 public key"

step "a copy without a release key installs nothing"
sed "s|^RELEASE_KEY=.*|RELEASE_KEY=''|" install/install.sh > $T/no-key.sh
has "is not from a release" sh $T/no-key.sh "${RELAY[@]}"

step "a signature with another key"
release 0.9.1
ssh-keygen -q -Y sign -f "$KEYS/other" -n pilotlight-release < $T/releases/latest/download/manifest > $T/sig
cp $T/sig $T/releases/latest/download/manifest.sig
has "signature of the release is wrong" installer "${RELAY[@]}"
release 0.9.1

step "a damaged archive"
echo x >> "$T/releases/latest/download/pilotlight-relay-$ARCH.tar.gz"
has "the download is damaged" installer "${RELAY[@]}"
release 0.9.1

step "wrong options"
has "wrong config: line" installer relay --allow $IP --host laptop=nonsense
has "is not a Tailscale address" installer relay --allow 192.168.1.10 --host laptop=aa:bb:cc:dd:ee:01
has "no terminal to ask in" setsid sh $T/releases/latest/download/install.sh relay
[ ! -e /usr/local/bin/pilotlight-relay ] && [ ! -e $CONF ] || fail "something was installed"

step "install the relay with questions, the first MAC address is wrong"
(printf '%s\n' $IP laptop nonsense '' $IP laptop aa:bb:cc:dd:ee:01 ''; sleep 12) |
  script -qec "cat $T/releases/latest/download/install.sh | sh -s -- relay" /dev/null | tee $T/out
has "That does not work: line" cat $T/out
has "Address for the app: $IP:7777" cat $T/out
is "$(version relay)" 0.9.1
systemctl is-active pilotlight-relay
systemctl is-enabled pilotlight-relay "$UPDATE.timer"
answers

step "install again: the config stays"
echo '# mine' | sudo tee -a $CONF > /dev/null
installer relay --no-auto-update
has '# mine' cat $CONF
has disabled systemctl is-enabled "$UPDATE.timer"
installer relay
systemctl is-enabled "$UPDATE.timer"

step "nothing new"
update
has "relay 0.9.1 is up to date" journalctl -u "$UPDATE" -o cat

step "update"
release 0.10.0
update
is "$(version relay)" 0.10.0
answers
has '# mine' cat $CONF

step "an older release"
ln -sfn $T/releases/download/services-v0.9.1 $T/releases/latest/download
update
is "$(version relay)" 0.10.0
has "is older" installer relay

step "an update with a wrong signature"
release 0.10.1
cp $T/sig $T/releases/latest/download/manifest.sig
if update; then fail "the update worked"; fi
sudo systemctl stop "$UPDATE"
is "$(version relay)" 0.10.0

step "a broken update goes back, and is not repeated"
release 0.11.0 broken
if update; then fail "the update worked"; fi
sudo systemctl stop "$UPDATE"
is "$(version relay)" 0.10.0
answers
update
has "0.11.0 did not work here" journalctl -u "$UPDATE" -o cat
is "$(version relay)" 0.10.0

step "the next release works again, and a stopped relay stays stopped"
sudo systemctl stop pilotlight-relay
release 0.11.1
update
is "$(version relay)" 0.11.1
has inactive systemctl is-active pilotlight-relay
sudo systemctl start pilotlight-relay

step "the host agent next to the relay, first for another account"
sudo useradd --create-home other
installer host-agent --allow $IP --user other
systemctl is-active pilotlight-host-agent@other
sudo env "PATH=$PATH" sh $T/releases/latest/download/install.sh host-agent --user "$USER"
systemctl is-active "pilotlight-host-agent@$USER"
has inactive systemctl is-active pilotlight-host-agent@other
is "$(ps -o user= -p "$(systemctl show -p MainPID --value "pilotlight-host-agent@$USER")" | tr -d ' ')" "$USER"
release 0.12.0
sudo systemctl start pilotlight-update@host-agent
is "$(version host-agent)" 0.12.0
is "$(version relay)" 0.11.1
systemctl is-active "pilotlight-host-agent@$USER"

step "uninstall"
installer host-agent --uninstall
[ -e /usr/local/lib/pilotlight/install.sh ] || fail "the relay lost its updater"
answers
sh /usr/local/lib/pilotlight/install.sh relay --uninstall
has "is not installed" installer relay --uninstall
left=$(find /usr/local/bin /usr/local/lib/pilotlight /var/lib/pilotlight /etc/systemd/system -name '*pilotlight*' 2> /dev/null || true)
is "$left" ""
has '# mine' cat $CONF
echo "install.sh works"
