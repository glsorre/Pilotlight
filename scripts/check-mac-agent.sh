#!/usr/bin/env bash
# For CI: installs the host agent as a LaunchDaemon, like host-agent/README-macos.md, and connects
# to it. Changes the Mac that it runs on.
set -euo pipefail
[ "${CI:-}" = true ] || { echo "only for CI" >&2; exit 1; }
cd "$(dirname "$0")/.."

LABEL=studio.flatlock.pilotlight.host-agent
LOG=/Library/Logs/pilotlight-host-agent.log
CONF=/etc/pilotlight/host-agent.conf
IP=100.64.0.3
trap 'status=$?; [ $status = 0 ] || sudo launchctl print system/$LABEL || true; ls -ld /Library/Logs "$LOG" || true; cat "$LOG" || true; exit $status' EXIT

# Until <seconds> <command>: fails if the command does not work in time.
until_ok() {
  local end=$((SECONDS + $1)); shift
  until "$@"; do [ $SECONDS -lt $end ] || return 1; sleep 0.2; done
}

cargo build --bin pilotlight
cargo build --release --no-default-features --features temperature --bin pilotlight-host-agent
otool -L target/release/pilotlight-host-agent
if otool -L target/release/pilotlight-host-agent | grep -q Security.framework; then
  echo "the host agent contains TLS code" >&2
  exit 1
fi

# Stands in for Tailscale.
sudo ifconfig lo0 alias $IP 255.255.255.255
sudo install -d /usr/local/bin /etc/pilotlight
sudo install -m 755 target/release/pilotlight-host-agent /usr/local/bin/
printf 'listen = %s:7778\nallow = %s\n' $IP $IP | sudo tee $CONF
sudo install -m 644 -o "$USER" /dev/null $LOG
sed "s/YOUR_ACCOUNT/$USER/" host-agent/$LABEL.plist | sudo tee /Library/LaunchDaemons/$LABEL.plist > /dev/null
plutil -lint /Library/LaunchDaemons/$LABEL.plist
sudo launchctl bootstrap system /Library/LaunchDaemons/$LABEL.plist
until_ok 30 grep -q "listening on $IP:7778" $LOG
[ "$(ps -o user= -p "$(pgrep -x pilotlight-host-agent)" | tr -d ' ')" = "$USER" ]

TMP=$(mktemp -d)
echo "{\"hosts\": [{\"id\": \"mac\", \"name\": \"mac\", \"tailnet_name\": \"$IP\", \"agent_port\": 7778}]}" > "$TMP/pilotlight.json"
target/debug/pilotlight --config "$TMP/pilotlight.json" agent mac > "$TMP/out" &
client=$!
until_ok 20 grep -q Heartbeat "$TMP/out" || { cat "$TMP/out"; exit 1; }
kill $client
cat "$TMP/out"
grep -q Hello "$TMP/out"
grep -q ServerBuilds "$TMP/out"
# GPU, temperature and network may be missing on a runner.
grep -q "Usage: " "$TMP/out"
grep -q " Temperature$" "$TMP/out"
grep -q "Used: " "$TMP/out"
grep -q "System.*: total: " "$TMP/out"
grep -q "Codex: not running" "$TMP/out"
grep -q "Since the last start: " "$TMP/out"

# A wrong config: the agent must stay stopped. launchd tries again after 10 s.
echo 'listen = 0.0.0.0:7778' | sudo tee $CONF
sudo launchctl kickstart -k system/$LABEL
until_ok 20 grep -q "not a Tailscale address" $LOG
sleep 15
if pgrep -x pilotlight-host-agent; then echo "still runs with a wrong config" >&2; exit 1; fi
[ "$(grep -c "not a Tailscale address" $LOG)" = 1 ]
echo "the host agent works as a LaunchDaemon"
