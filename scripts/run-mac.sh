#!/usr/bin/env bash
# Builds the whole app on a Mac, signs it with your team, and starts it: `mise run app`.
set -euo pipefail
cd "$(dirname "$0")/.."

# XcodeGen makes the project anew each time, so the team is not kept in it.
team_file=apple/Local.xcconfig
if [ ! -f "$team_file" ]; then
  team=$(security find-certificate -c "Apple Development" -p 2>/dev/null |
    openssl x509 -noout -subject 2>/dev/null | sed -nE 's/.*OU ?= ?([A-Z0-9]{10}).*/\1/p' || true)
  if [ -z "$team" ]; then
    echo "No Apple Development certificate. Add your account in Xcode > Settings > Accounts," >&2
    echo "or write DEVELOPMENT_TEAM = YOURTEAMID to $team_file." >&2
    exit 1
  fi
  echo "DEVELOPMENT_TEAM = $team" > "$team_file"
  echo "Signing with team $team, from $team_file"
fi

scripts/build-apple.sh
xcodegen --spec apple/project.yml

# In the same place as Xcode's own builds, so that there is only one copy of the app.
app_build=(xcodebuild -project apple/Pilotlight.xcodeproj -scheme Pilotlight -configuration Debug
  -destination "platform=macOS,arch=arm64")
"${app_build[@]}" -quiet -allowProvisioningUpdates build
products=$("${app_build[@]}" -showBuildSettings 2>/dev/null | sed -n 's/^ *BUILT_PRODUCTS_DIR = //p' | head -n 1)
app=$products/Pilotlight.app
codesign --verify --strict "$app"

# An older one that still runs would stay in front.
if pkill -x Pilotlight; then sleep 1; fi
open "$app"
echo "Started $(git log -1 --format='%h %s') from $app"
