#!/usr/bin/env bash
# For release-services.yml, on GitHub's Mac: signs the host agent with Developer ID and checks the
# signature. The certificate and its password come from CERTIFICATE (a .p12 in base64) and PASSWORD.
# sign-mac-agent.sh <program file>
#
# The firewall knows the program again after an update by this signature. Not notarised: curl does
# not quarantine what it downloads. The timestamp keeps it valid when the certificate ends.
set -euo pipefail
[ "${CI:-}" = true ] || { echo "only for CI: it changes the list of keychains" >&2; exit 1; }
program=$1
identifier=studio.flatlock.pilotlight.host-agent
[ -n "${CERTIFICATE:-}" ] || { echo "the secret DEVELOPER_ID_P12 is missing" >&2; exit 1; }
[ -n "${PASSWORD:-}" ] || { echo "the secret DEVELOPER_ID_PASSWORD is missing" >&2; exit 1; }

# Both files go away with the runner.
keychain=$RUNNER_TEMP/sign.keychain-db
keychain_password=$(uuidgen)
(umask 077 && printf '%s' "$CERTIFICATE" | base64 -D > "$RUNNER_TEMP/certificate.p12")
security create-keychain -p "$keychain_password" "$keychain"
security unlock-keychain -p "$keychain_password" "$keychain"
security import "$RUNNER_TEMP/certificate.p12" -k "$keychain" -P "$PASSWORD" -T /usr/bin/codesign
security set-key-partition-list -S apple-tool:,apple: -s -k "$keychain_password" "$keychain" > /dev/null
security list-keychains -d user -s "$keychain" login.keychain-db
codesign --sign "Developer ID Application" --keychain "$keychain" --timestamp \
  --identifier "$identifier" "$program"

codesign --verify --strict --verbose=2 "$program"
details=$(codesign -dvv -r- "$program" 2>&1)
# has <text> <what is missing without it>
has() { grep -qF -- "$1" <<< "$details" || { echo "$2" >&2; exit 1; }; }
has "Authority=Developer ID Application: " "not signed with a Developer ID Application certificate"
has "Timestamp=" "no timestamp from Apple"
# With a cdhash here, every update would be a new program.
has "designated => identifier \"$identifier\" and anchor apple generic" "the requirement is not the identifier and the team"
echo "the signature is right"
