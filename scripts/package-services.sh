#!/usr/bin/env bash
# Packs one program with everything that install.sh puts on a device.
# package-services.sh <relay|host-agent> <x86_64|aarch64|armv7> <program file> <output folder>
set -euo pipefail
component=$1 arch=$2 program=$3 out=$4
root=$(cd "$(dirname "$0")/.." && pwd)
case $component in
  relay) unit=relay/pilotlight-relay.service ;;
  host-agent) unit=host-agent/pilotlight-host-agent@.service ;;
  *) echo "unknown program: $component" >&2; exit 1 ;;
esac

files=$(mktemp -d)
trap 'rm -rf "$files"' EXIT
install -m 755 "$program" "$files/pilotlight-$component"
install -m 755 "$root/install/install.sh" "$files/"
install -m 644 "$root/$unit" "$root/install/pilotlight-update@.service" \
  "$root/install/pilotlight-update@.timer" "$root/LICENSE" "$files/"
mkdir -p "$out"
tar -czf "$out/pilotlight-$component-$arch.tar.gz" --owner=0 --group=0 -C "$files" .
