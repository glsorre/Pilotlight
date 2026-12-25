#!/usr/bin/env bash
# For CI: installs, updates and removes the host agent with install.sh, under the real launchd.
# Changes the Mac that it runs on.
set -euo pipefail
[ "${CI:-}" = true ] || { echo "only for CI" >&2; exit 1; }
cd "$(dirname "$0")/.."

IP=100.64.0.3
LABEL=studio.flatlock.pilotlight.host-agent
UPDATE=$LABEL-update
CONF=/etc/pilotlight/host-agent.conf
LOG=/Library/Logs/pilotlight-host-agent.log
UPDATE_LOG=/Library/Logs/pilotlight-update.log
LOOKED=/var/db/pilotlight/host-agent.looked
INSTALLED=/usr/local/lib/pilotlight/install.sh
# Not in /var/folders: root and the agent's account read it too.
T=/Users/Shared/pilotlight-test
finish() {
  local status=$?
  if [ $status != 0 ]; then
    sudo launchctl print system/$LABEL || true
    tail -n 40 $LOG $UPDATE_LOG || true
  fi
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
is() { [ "$1" = "$2" ] || fail "\"$1\" is not \"$2\""; }
until_ok() {
  local end=$((SECONDS + $1)); shift
  until "$@"; do [ $SECONDS -lt $end ] || return 1; sleep 0.2; done
}
version() { /usr/local/bin/pilotlight-host-agent --version | cut -d' ' -f2; }
update() { sudo sh $INSTALLED update host-agent; }
loaded() { launchctl print "system/$1" > /dev/null 2>&1; }
installer() { sh -s -- "$@" < $T/releases/latest/download/install.sh; }

cargo build --bin pilotlight
cargo build --release --no-default-features --features temperature --bin pilotlight-host-agent
mkdir -p $T/bin
cp target/release/pilotlight-host-agent $T/agent
echo "{\"hosts\": [{\"id\": \"mac\", \"name\": \"mac\", \"tailnet_name\": \"$IP\", \"agent_port\": 7778}]}" > $T/pilotlight.json
# The client tries only once, and launchd does not wait until the agent listens: so try again.
answers() {
  local client end=$((SECONDS + 20))
  while [ $SECONDS -lt $end ]; do
    : > $T/out
    target/debug/pilotlight --config $T/pilotlight.json agent mac > $T/out 2>&1 &
    client=$!
    while [ $SECONDS -lt $end ] && kill -0 $client 2> /dev/null; do
      if grep -q Hello $T/out; then
        kill $client || true
        return
      fi
      sleep 0.2
    done
    kill $client 2> /dev/null || true
    sleep 0.2
  done
  cat $T/out
  fail "the agent does not answer"
}
# release <version> [broken]: a program with that version. A broken one stops at once.
release() {
  { echo '#!/bin/sh'
    echo "[ \"\$1\" != --version ] || { echo pilotlight-host-agent $1; exit; }"
    [ "${2:-}" != broken ] || echo 'exit 1'
    echo "exec $T/agent \"\$@\""; } > $T/program
  SETTLE=3 PROGRAM=$T/program scripts/mac-test-release.sh "$1" $T
}
# Stands in for Tailscale.
sudo ifconfig lo0 alias $IP 255.255.255.255
# shellcheck disable=SC2016
printf '#!/bin/sh\n[ "$1" != ip ] || echo %s\n' $IP > $T/bin/tailscale
chmod +x $T/bin/tailscale
export PATH=$T/bin:$PATH
sudo install -d /usr/local/bin /usr/local/lib /etc/pilotlight
sudo chown root:wheel /usr/local /usr/local/bin /usr/local/lib
sudo chmod 755 /usr/local /usr/local/bin /usr/local/lib

step "a folder that others can change"
release 0.9.1
sudo chmod 775 /usr/local/lib
has "not only root can change /usr/local/lib" installer host-agent --allow $IP
sudo chmod 755 /usr/local/lib
has "the relay is for Linux only" installer relay

step "takes over an agent that was installed by hand, with its config"
printf '# mine\nlisten = %s:7778\nallow = %s\n' $IP $IP | sudo tee $CONF
installer host-agent
is "$(version)" 0.9.1
has '# mine' cat $CONF
answers
loaded $UPDATE || fail "the updater does not run"
plutil -lint /Library/LaunchDaemons/$LABEL.plist /Library/LaunchDaemons/$UPDATE.plist
is "$(plutil -extract UserName raw -o - /Library/LaunchDaemons/$LABEL.plist)" "$USER"

step "remove it, then install it new"
sh $INSTALLED host-agent --uninstall
if loaded $LABEL || loaded $UPDATE; then fail "a service still runs"; fi
left=$(sudo find /usr/local/bin /usr/local/lib /var/db/pilotlight /Library/LaunchDaemons /Library/Logs -maxdepth 1 -name '*pilotlight*' 2> /dev/null || true)
is "$left" ""
has '# mine' cat $CONF
has "is not installed" installer host-agent --uninstall
sudo rm $CONF
installer host-agent --allow $IP | tee $T/installed
has "Address for the app: $IP:7778" cat $T/installed
answers
is "$(ps -o user= -p "$(launchctl print system/$LABEL | sed -n 's/^[[:space:]]*pid = //p' | head -n 1)" | tr -d ' ')" "$USER"

step "without automatic updates"
installer host-agent --no-auto-update
if loaded $UPDATE; then fail "the updater still runs"; fi
has "$UPDATE\" => disabled" launchctl print-disabled system
installer host-agent
loaded $UPDATE || fail "the updater does not run"

step "launchd looks for an update, but only once a day"
sudo launchctl kickstart system/$UPDATE
until_ok 30 grep -q "0.9.1 is up to date" $UPDATE_LOG
release 0.10.0
sudo sh $INSTALLED scheduled host-agent
is "$(version)" 0.9.1

step "no update in a dark wake"
pmset -g systemstate || true
mkdir -p $T/dark
printf '#!/bin/sh\necho "Current System Capabilities are: CPU Network"\n' > $T/dark/pmset
chmod +x $T/dark/pmset
sudo rm $LOOKED
sudo env PATH="$T/dark:$PATH" sh $INSTALLED scheduled host-agent
is "$(version)" 0.9.1

step "launchd installs an update"
sudo launchctl kickstart system/$UPDATE
until_ok 90 grep -q "updated pilotlight-host-agent from 0.9.1 to 0.10.0" $UPDATE_LOG
is "$(version)" 0.10.0
answers
is "$(plutil -extract UserName raw -o - /Library/LaunchDaemons/$LABEL.plist)" "$USER"

step "an older release"
ln -sfn $T/releases/download/services-v0.9.1 $T/releases/latest/download
has "0.10.0 is up to date" update
has "is older" installer host-agent

step "an update with a wrong signature"
release 0.10.1
cp $T/releases/download/services-v0.9.1/manifest.sig $T/releases/latest/download/manifest.sig
has "the signature of the release is wrong" update
is "$(version)" 0.10.0

step "a broken update goes back, and is not repeated"
release 0.11.0 broken
has "0.11.0 does not work here, so 0.10.0 is back" update
is "$(version)" 0.10.0
answers
has "0.11.0 did not work here" update

step "a stopped agent stays stopped"
sudo launchctl bootout system/$LABEL
until_ok 15 eval "! loaded $LABEL"
release 0.11.1
update
is "$(version)" 0.11.1
if loaded $LABEL; then fail "the agent runs again"; fi
sudo launchctl bootstrap system /Library/LaunchDaemons/$LABEL.plist
answers

step "a long log becomes short, and the agent goes on writing to it"
# Not "yes | head": with pipefail, that fails.
awk 'BEGIN { for (i = 0; i < 60000; i++) print "a line to fill the log" }' | sudo tee -a $LOG > /dev/null
sudo sh $INSTALLED scheduled host-agent
[ "$(wc -c < $LOG)" -lt 100000 ] || fail "the log is still long"
answers
until_ok 10 eval "tail -n 3 $LOG | grep -q $IP"
# Without append mode, the agent would write at its old place, after a hole of zeros.
[ "$(wc -c < $LOG)" -lt 100000 ] || fail "the log has a hole"

step "uninstall"
sh $INSTALLED host-agent --uninstall
if loaded $LABEL || loaded $UPDATE; then fail "a service still runs"; fi
echo "install.sh works on a Mac"
