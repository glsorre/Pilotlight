# Developing Pilotlight

A native Mac app: Rust core, SwiftUI front end, joined by [UniFFI](https://mozilla.github.io/uniffi-rs/).

- `core/`: Rust logic. Mark a function with `#[uniffi::export]` and Swift can call it.
- `apple/`: SwiftUI app. `project.yml` (XcodeGen) makes the Xcode project.
- `relay/`: [how to set up the relay](../relay/README.md), which wakes hosts while the Mac is away.
- `host-agent/`: how to set up the host agent [on Linux](../host-agent/README.md) and [on a Mac](../host-agent/README-macos.md), which tells the Mac when a host goes to sleep and which VS Code Server builds it has.
- `install/`: the script that installs and updates the relay and the host agent on Linux, and the host agent on a Mac. Also the systemd timer and the LaunchDaemon that run it for updates.
- `scripts/build-apple.sh`: builds Rust + Swift bindings into `apple/Generated` (macOS only).

## Install the relay and the host agent

On Linux with systemd and Tailscale, and the host agent also on a Mac with Apple silicon. Both start with the device and update themselves once a day from signed releases. To turn that off, add `--no-auto-update`. You can read [the install script](../install/install.sh) first.

On an always-on device on the home LAN, to wake hosts while the Mac is away:

```sh
curl -fsSL https://github.com/glsorre/Pilotlight/releases/latest/download/install.sh | sh -s -- relay
```

On each host:

```sh
curl -fsSL https://github.com/glsorre/Pilotlight/releases/latest/download/install.sh | sh -s -- host-agent
```

All steps, and how to remove them: [relay](../relay/README.md), [host agent](../host-agent/README.md). For a host that is a Mac: [host agent on a Mac](../host-agent/README-macos.md).

## Work on Linux

Open the folder in the devcontainer (VS Code: "Reopen in Container"; with podman, set `dev.containers.dockerPath` to `podman`).
Tools and variables only for the devcontainer go in `mise.devcontainer.toml`: mise loads it when `MISE_ENV` is `devcontainer`, which `devcontainer.json` sets.

```sh
cargo test
cargo clippy --all-targets
# Check that the Swift bindings generate (needs the .so from cargo build):
cargo build
cargo run -p pilotlight-core --features cli --bin uniffi-bindgen -- \
  generate --library target/debug/libpilotlight_core.so --language swift --out-dir /tmp/bindings
```

## Check a host agent from the command line

On the Mac, with the hosts in `pilotlight.json`, and `"agent_port": 7778` for the host. An example file is `spike/pilotlight.example.json`.

```sh
# Each message of the host agent, with the vitals:
cargo run --bin pilotlight -- agent laptop
# The VS Code Server builds, compared with VS Code on the Mac:
cargo run --bin pilotlight -- vscode laptop
```

To build and install the relay and the host agent by hand: [BUILD-SERVICES.md](BUILD-SERVICES.md).

## Build on a Mac

You need Xcode, [Rust](https://rustup.rs) and [mise](https://mise.jdx.dev), which installs XcodeGen. In a copy of this repository:

```sh
mise trust
mise install
mise run app
```

This builds the Rust core and the app, signs it with the team of your Apple Development certificate, quits a Pilotlight that runs, and starts the new one. Run it again after each change or `git pull`. Without a certificate, add your account in Xcode → Settings → Accounts first.

The team is in `apple/Local.xcconfig`, which Git ignores, so Xcode uses it too: `open apple/Pilotlight.xcodeproj` after the first `mise run app`. Add your hosts in the app's Settings.

## CI

- `ci.yml`: Rust checks on Linux, and `install.sh` under systemd; on macOS, an unsigned app build and the host agent as a service. Runs for pull requests and pushes to `main`. No secrets.
- `security.yml`: `cargo deny check` (see `deny.toml`), CodeQL for Rust and the workflows, and dependency review. Runs for pull requests, pushes to `main`, and every Monday. Results are on the **Security** tab.
- `release.yml`: on a `v*` tag (or run by hand), signs and uploads to App Store Connect. The build then shows up in TestFlight.
- `release-services.yml`: on a `services-v*` tag, builds, signs and publishes the relay and the host agent on GitHub Releases. Every device with automatic updates installs it within about a day.

### Setup for TestFlight releases (once)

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

### Release the app on TestFlight

1. Once: App Store Connect → the app → TestFlight → an internal group, with automatic distribution on. Every uploaded build then reaches its testers without a click.
2. Check `MARKETING_VERSION` in `apple/project.yml`, then tag it with the same version:

   ```sh
   git tag v1.0.1
   git push origin v1.0.1
   ```

3. `release.yml` builds, signs and uploads. The build number is the run number of the workflow, so it always increases. Before the upload, the workflow checks that the archive has this number and the right version. When App Store Connect has processed the build, add its **What to Test** text.
4. A fix for the same version: merge it, then **Actions** → **Release to TestFlight** → **Run workflow** on `main`. It uploads the same version with a higher build number. A new tag only for a new version.
5. Run the TestFlight checks in `docs/HARDWARE-TESTS.md` on the build before it goes to anyone else.

If the host agent's protocol changed, release the app before the relay and the host agent: hosts update themselves within a day.

### Setup for releases of the relay and the host agent (once)

The repository must be public: before that, devices cannot download a release, and GitHub does not offer the approval step.

1. On your computer, outside this folder, make the signing key. It has no passphrase, because GitHub Actions uses it:

   ```sh
   ssh-keygen -t ed25519 -N '' -C pilotlight-release -f ~/pilotlight-release
   ```

2. Copy the first two words of `~/pilotlight-release.pub` into `RELEASE_KEY` in `install/install.sh`, like `RELEASE_KEY='ssh-ed25519 AAAA…'`, and merge that.
3. Make the environment. Only `services-v*` tags can use it, and it waits for your approval:

   ```sh
   gh api -X PUT repos/glsorre/Pilotlight/environments/services-release --input - <<END
   {"reviewers": [{"type": "User", "id": $(gh api user -q .id)}],
    "deployment_branch_policy": {"protected_branches": false, "custom_branch_policies": true}}
   END
   gh api -X POST repos/glsorre/Pilotlight/environments/services-release/deployment-branch-policies \
     -f name='services-v*' -f type=tag
   gh secret set SERVICES_SIGNING_KEY --repo glsorre/Pilotlight --env services-release < ~/pilotlight-release
   ```

4. Move `~/pilotlight-release` to a safe place, such as a password manager. Without it, installed devices accept no more updates, and each one needs the install command again.

### Setup for the host agent on Macs (once)

The Mac agent is signed with a Developer ID certificate, so that the firewall of a Mac can know the program again after an update. Only the account holder of the Apple Developer team can make one.

1. On the Mac: Xcode → Settings → Accounts → your team → Manage Certificates → **+** → **Developer ID Application**.
2. In Keychain Access, under **My Certificates**, export "Developer ID Application: …" as `~/developer-id.p12`, with a password.
3. Add both to the environment that only `services-v*` tags can use. The second command asks for the password:

   ```sh
   base64 -i ~/developer-id.p12 | gh secret set DEVELOPER_ID_P12 --repo glsorre/Pilotlight --env services-release
   gh secret set DEVELOPER_ID_PASSWORD --repo glsorre/Pilotlight --env services-release
   ```

4. Move the file to a safe place, such as a password manager.
5. Test the signing on GitHub. A `services-vtest-*` tag publishes nothing. Open the run under **Actions** → **Review deployments** and approve it; it must end with "the signature is right". Then remove the tag:

   ```sh
   git tag services-vtest-1
   git push origin services-vtest-1
   git push --delete origin services-vtest-1 && git tag -d services-vtest-1
   ```

6. Done on 28 December 2026, for 0.1.1 (#93). From then on, every release has the Mac agent, and Macs update themselves:

   ```sh
   gh variable set MAC_HOST_AGENT --repo glsorre/Pilotlight --body yes
   ```

### Test the Mac installer without a release

On a Mac with Apple silicon and Rust, in the root of the repository. The release stays in a folder on that Mac, with its own key. `security find-identity -v -p codesigning` shows the name of the certificate:

```sh
ID="Developer ID Application: YOUR NAME (TEAMID)"
scripts/mac-test-release.sh 0.1.1 ~/pilotlight-test "$ID"
sh -s -- host-agent < ~/pilotlight-test/releases/latest/download/install.sh
# An update:
scripts/mac-test-release.sh 0.1.2 ~/pilotlight-test "$ID"
sudo sh /usr/local/lib/pilotlight/install.sh update host-agent
# At the end, before the folder goes. The config stays:
sh /usr/local/lib/pilotlight/install.sh host-agent --uninstall
```

### Release the relay and the host agent

1. Set `version` in `core/Cargo.toml`, run `cargo build`, and merge both changed files. If the host agent's protocol changed, release the app first.
2. Tag it. The tag must have the same version:

   ```sh
   git tag services-v0.1.0
   git push origin services-v0.1.0
   ```

3. On GitHub, open the run under **Actions**, select **Review deployments** and approve it.
