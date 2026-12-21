# Pilotlight

**See, wake and manage your remote dev machine from the Mac menu bar.**

Pilotlight is for developers who work on a Mac but code on a more powerful Linux or macOS machine at home, over VS Code Remote. It shows whether that machine is reachable, wakes it when it sleeps, and warns you before a VS Code update costs you a long download on the road.

It runs entirely on your own devices and your [Tailscale](https://tailscale.com) network. No account, no cloud server, no tracking.

> **Early version.** There is no ready-made app to download yet: you build it yourself. Some features are not tested on every kind of device. [HARDWARE-TESTS.md](docs/HARDWARE-TESTS.md) lists what was seen working.

## What it does

- **Connection status:** how your Mac reaches each host right now: home LAN, Tailscale direct or relayed, another VPN, or the internet. It also shows if the host is asleep or unreachable.
- **Wake-on-LAN, also when you are away:** at home, the Mac wakes the host itself. Away, a small relay on your home LAN does it. You get a notification when the host is up.
- **VS Code update timing:** whether the host already has the server that your editor needs, for Remote SSH and Dev Containers. It works with VS Code, VS Code Insiders and Cursor: choose yours in Settings. Away from home, it warns you before an update and can remind you when you are back.
- **Host vitals:** CPU, memory, GPU, temperature, disk, network, uptime and containers.
- **Quick actions, without opening VS Code:**
  - start, stop and restart containers, read their last log lines, and open a terminal or a dev container in them
  - see what your Claude Code, Codex and opencode sessions are doing, and which ones wait for you, and which Grok Build sessions are open; allow or deny a command or an edit of opencode, once
  - run the tasks of your projects, from mise, `package.json` or `tasks.json`
  - see and stop dev servers and Jupyter servers

## How it works

| Part | Runs on | What it does |
|---|---|---|
| **Mac app** | your Mac | The menu-bar app |
| **Host agent** | each home machine | Reports its state. Read-only |
| **Relay** | an always-on Linux device at home, such as a Raspberry Pi | Wakes your hosts while you are away |

The host agent and the relay are optional. Without the host agent, there are no vitals and no VS Code server check, and a sleeping host shows as "unreachable". Without the relay, you can wake hosts only from home.

## What you need

- A Mac with Apple silicon and macOS 14 or later.
- One or more hosts with Linux or macOS, on one home LAN.
- Tailscale on the Mac, the hosts and the relay.
- For wake: Wake-on-LAN turned on in each host. A MacBook used as a host may wake only on AC power.
- For quick actions: SSH access to the host.

## Get started

### 1. Build the Mac app

You need Xcode, [Rust](https://rustup.rs) and [Homebrew](https://brew.sh). In a copy of this repository:

```sh
brew install xcodegen
scripts/build-apple.sh
xcodegen --spec apple/project.yml
open apple/Pilotlight.xcodeproj
```

In Xcode, choose your team under **Signing & Capabilities**, then run the app. Add your hosts in its Settings.

### 2. Install the host agent

On each Linux host:

```sh
curl -fsSL https://github.com/glsorre/Pilotlight/releases/latest/download/install.sh | sh -s -- host-agent
```

[All steps for Linux](host-agent/README.md), including the firewall. For a host that is a Mac, [build it yourself](host-agent/README-macos.md).

### 3. Install the relay

On an always-on Linux device on your home LAN:

```sh
curl -fsSL https://github.com/glsorre/Pilotlight/releases/latest/download/install.sh | sh -s -- relay
```

[All steps for the relay](relay/README.md).

On Linux, both need systemd, start with the device, and update themselves once a day from signed releases. To turn that off, add `--no-auto-update`. You can read [the install script](install/install.sh) first.

## Privacy and security

- **Nothing goes to us.** There is no Pilotlight server and no telemetry. Only two kinds of request go to anyone else: the app asks the update service of your editor, VS Code's or Cursor's, whether an update exists, and the installer and the updater download releases from GitHub.
- **Closed by default.** The relay and the host agent listen only on their Tailscale address and answer only the devices that you list.
- **The relay does one thing.** It wakes only the machines in its own config.
- **The host agent changes nothing.** It can only delay the host's sleep, by 2 seconds at most, to tell your Mac about it. Quick actions do not use it: they run over SSH, with a key that you add to the host yourself.
- **No free commands.** Quick actions come from a fixed list, or from the tasks of project folders that you approved. They never use `sudo`, and ask before they stop something.

## Contributing

Bug reports and ideas are welcome in the [issues](https://github.com/glsorre/Pilotlight/issues). [DEVELOPMENT.md](docs/DEVELOPMENT.md) explains how to build and test, and [GLOSSARY.md](GLOSSARY.md) the terms. Pilotlight has a Rust core and a SwiftUI front end.

## Licence

[MIT](LICENSE). Made by Giuseppe Sorrentino, Flatlock studio.

Pilotlight is not affiliated with Microsoft or Tailscale.
