# Pilotlight

A native Mac app: Rust core, SwiftUI front end, joined by [UniFFI](https://mozilla.github.io/uniffi-rs/).

- `core/`: Rust logic. Mark a function with `#[uniffi::export]` and Swift can call it.
- `apple/`: SwiftUI app. `project.yml` (XcodeGen) makes the Xcode project.
- `relay/`: [how to set up the relay](relay/README.md), which wakes hosts while the Mac is away.
- `host-agent/`: how to set up the host agent [on Linux](host-agent/README.md) and [on a Mac](host-agent/README-macos.md), which tells the Mac when a host goes to sleep and which VS Code Server builds it has.
- `install/`: the script that installs and updates the relay and the host agent on Linux, and its systemd timer.
- `scripts/build-apple.sh`: builds Rust + Swift bindings into `apple/Generated` (macOS only).

## Install the relay and the host agent

On Linux with systemd and Tailscale. Both start with the device and update themselves once a day.

On an always-on device on the home LAN, to wake hosts while the Mac is away:

```sh
curl -fsSL https://github.com/glsorre/Pilotlight/releases/latest/download/install.sh | sh -s -- relay
```

On each host:

```sh
curl -fsSL https://github.com/glsorre/Pilotlight/releases/latest/download/install.sh | sh -s -- host-agent
```

All steps, and how to remove them: [relay](relay/README.md), [host agent](host-agent/README.md). For a host that is a Mac: [host agent on a Mac](host-agent/README-macos.md).

## Work on Linux

Open the folder in the devcontainer (VS Code: "Reopen in Container"; with podman, set `dev.containers.dockerPath` to `podman`).

```sh
cargo test
cargo clippy --all-targets
# Check that the Swift bindings generate (needs the .so from cargo build):
cargo build
cargo run -p pilotlight-core --features cli --bin uniffi-bindgen -- \
  generate --library target/debug/libpilotlight_core.so --language swift --out-dir /tmp/bindings
```

## Build on a Mac

```sh
brew install xcodegen
scripts/build-apple.sh
xcodegen --spec apple/project.yml
open apple/Pilotlight.xcodeproj
```

## CI

- `ci.yml`: Rust checks on Linux, and `install.sh` under systemd; on macOS, an unsigned app build and the host agent as a service. The macOS job is off for now. No secrets.
- `release.yml`: on a `v*` tag (or run by hand), signs and uploads to App Store Connect. The build then shows up in TestFlight.

### Setup for releases (once)

1. App Store Connect: create the app with bundle ID `studio.flatlock.pilotlight`.
2. App Store Connect → Users and Access → Integrations → Keys: create a key with the **Admin** role (cloud-managed signing needs it). Download the `.p8` (only possible once).
3. GitHub → Settings → Secrets and variables → Actions:

| Secret | Value |
|---|---|
| `ASC_KEY_ID` | Key ID |
| `ASC_ISSUER_ID` | Issuer ID |
| `ASC_KEY_P8` | Full `.p8` file content |
| `TEAM_ID` | Team ID from developer.apple.com → Membership |

4. Add a real app icon to `apple/Pilotlight/Assets.xcassets/AppIcon.appiconset` before the first upload.
