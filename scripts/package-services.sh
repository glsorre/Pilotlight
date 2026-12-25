#!/usr/bin/env bash
# Packs one program with everything that install.sh puts on a device.
# package-services.sh <relay|host-agent> <x86_64|aarch64|armv7|macos-aarch64> <program file> <output folder>
set -euo pipefail
component=$1 arch=$2 program=$3 out=$4
root=$(cd "$(dirname "$0")/.." && pwd)
case $component in
  relay) unit=relay/pilotlight-relay.service ;;
  host-agent) unit=host-agent/pilotlight-host-agent@.service ;;
  *) echo "unknown program: $component" >&2; exit 1 ;;
esac
units=("$root/$unit" "$root/install/pilotlight-update@.service" "$root/install/pilotlight-update@.timer")
if [ "$arch" = macos-aarch64 ]; then
  [ "$component" = host-agent ] || { echo "the relay is not for a Mac" >&2; exit 1; }
  label=studio.flatlock.pilotlight.host-agent
  units=("$root/host-agent/$label.plist" "$root/install/$label-update.plist")
fi

files=$(mktemp -d)
trap 'rm -rf "$files"' EXIT
install -m 755 "$program" "$files/pilotlight-$component"
install -m 755 "$root/install/install.sh" "$files/"
install -m 644 "${units[@]}" "$root/LICENSE" "$files/"
mkdir -p "$out"
# GNU tar on Linux, and Apple's own on a Mac, which would also pack extended attributes.
owner=(--owner=0 --group=0)
[ "$(uname -s)" != Darwin ] || owner=(--uid 0 --gid 0 --no-xattrs)
COPYFILE_DISABLE=1 tar -czf "$out/pilotlight-$component-$arch.tar.gz" "${owner[@]}" -C "$files" .
