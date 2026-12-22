#!/usr/bin/env bash
# Makes a release of the host agent for a Mac in a folder, with its own key, to test install.sh and
# the updates before a public release. Runs on a Mac with Apple silicon.
# mac-test-release.sh <version> <folder> ["Developer ID Application: ..."]
#
# Install it:  sh -s -- host-agent < <folder>/releases/latest/download/install.sh
# For an update, run this script again with a higher version. The folder must stay until the
# uninstall. With PROGRAM=<file>, it packs that file and builds nothing. SETTLE=<seconds> changes how
# long install.sh watches a service after its start.
set -euo pipefail
version=$1 identity=${3:-}
mkdir -p "$2"
folder=$(cd "$2" && pwd)
root=$(cd "$(dirname "$0")/.." && pwd)

[ -e "$folder/key" ] || ssh-keygen -q -t ed25519 -N '' -C test -f "$folder/key"

# A copy, so that the version, the key and the address do not change in the repository.
copy=$folder/repo
rm -rf "$copy"
mkdir "$copy"
cp -R "$root/Cargo.toml" "$root/Cargo.lock" "$root/core" "$root/install" "$root/relay" \
  "$root/host-agent" "$root/scripts" "$root/LICENSE" "$copy/"
sed -e "s|^RELEASES=.*|RELEASES=file://$folder/releases|" -e "s|^PROTOCOLS=.*|PROTOCOLS='=file'|" \
  -e "s|^RELEASE_KEY=.*|RELEASE_KEY='$(cut -d' ' -f1,2 "$folder/key.pub")'|" \
  -e "s|sleep 10$|sleep ${SETTLE:-10}|" "$root/install/install.sh" > "$copy/install/install.sh"

if [ -z "${PROGRAM:-}" ]; then
  sed "s/^version = .*/version = \"$version\"/" "$root/core/Cargo.toml" > "$copy/core/Cargo.toml"
  (cd "$copy" && MACOSX_DEPLOYMENT_TARGET=14.0 CARGO_TARGET_DIR=$folder/target cargo build --release \
    --no-default-features --features temperature --bin pilotlight-host-agent)
  PROGRAM=$folder/target/release/pilotlight-host-agent
  [ -z "$identity" ] || codesign --force --sign "$identity" --timestamp \
    --identifier studio.flatlock.pilotlight.host-agent "$PROGRAM"
fi

out=$folder/releases/download/services-v$version
rm -rf "$out"
"$copy/scripts/package-services.sh" host-agent macos-aarch64 "$PROGRAM" "$out"
"$copy/scripts/sign-services.sh" "$version" "$out" "$folder/key" > /dev/null
mkdir -p "$folder/releases/latest"
ln -sfn "$out" "$folder/releases/latest/download"
echo "release $version is in $folder/releases"
