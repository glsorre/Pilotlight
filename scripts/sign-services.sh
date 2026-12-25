#!/usr/bin/env bash
# Writes the signed list of a release: its version and the checksum of each archive.
# sign-services.sh <version> <folder with the archives> <private key file>
set -euo pipefail
version=$1 out=$2 key=$3
root=$(cd "$(dirname "$0")/.." && pwd)

cp "$root/install/install.sh" "$out/"
cd "$out"
# sha256sum is not on every Mac.
sum=(sha256sum)
command -v sha256sum > /dev/null || sum=(shasum -a 256)
{ echo "version $version"; "${sum[@]}" ./*.tar.gz | sed 's|  \./|  |'; } > manifest
rm -f manifest.sig
ssh-keygen -q -Y sign -f "$key" -n pilotlight-release manifest

# The devices check the signature with the key in install.sh, so it must be the other half.
signers=$(mktemp)
trap 'rm -f "$signers"' EXIT
sed -n "s/^RELEASE_KEY='\(.*\)'$/pilotlight namespaces=\"pilotlight-release\" \1/p" install.sh > "$signers"
ssh-keygen -Y verify -f "$signers" -I pilotlight -n pilotlight-release -s manifest.sig < manifest
cat manifest
