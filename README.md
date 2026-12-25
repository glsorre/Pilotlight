<p align="center">
  <img src="apple/Pilotlight/Assets.xcassets/AppIcon.appiconset/icon_128x128@2x.png" width="128" alt="">
</p>

<h1 align="center">Pilotlight</h1>

<p align="center">
  <b>Your powerful dev machines, one click away.</b><br>
  See, wake and manage them from the Mac menu bar, at home or on the road.
</p>

<p align="center">
  Free and MIT-licensed · No account · No cloud server · No tracking
</p>

<p align="center">
  <a href="#get-started">Get started</a> ·
  <a href="#private-by-design">Privacy</a> ·
  <a href="#contributing">Contributing</a>
</p>

> **Early version.** There is no ready-made app to download yet: you [build it yourself](#1-build-the-mac-app).

<p align="center">
  <img src="docs/images/overview.png" width="800" alt="The main window: how the Mac reaches a host, what waits for you, pinned containers and vitals">
</p>

## Why Pilotlight

You code on a Mac, but the real work runs on a bigger Linux or macOS machine at home, over VS Code Remote. Then you are in a café. Is that machine asleep, or is the network down? Will the next VS Code update cost you a long download? Which coding agent is waiting for you?

Pilotlight answers from the menu bar. It runs entirely on your own devices and your [Tailscale](https://tailscale.com) network.

## What you get

### Know how you are connected

See how your Mac reaches each machine right now: home LAN, Tailscale direct or relayed, another VPN, or the internet. You also see if it is asleep or unreachable.

<p align="center">
  <img src="docs/images/panel.png" width="340" alt="The menu-bar panel with two hosts, a waiting coding agent and a running container">
</p>

### Wake it from anywhere

At home, your Mac wakes the machine itself. Away, a small relay on your home LAN does it. You get a notification when the machine is up.

### No surprise downloads

Know before you connect whether the server that your editor needs is already there, for Remote SSH and Dev Containers. Away from home, Pilotlight warns you before an update and can remind you when you are back. It works with VS Code, VS Code Insiders and Cursor.

### Keep an eye on your coding agents

See what your Claude Code, Codex and opencode sessions are doing, which ones wait for you, and which Grok Build sessions are open. Allow or deny a command or an edit of opencode, once.

<p align="center">
  <img src="docs/images/agents.png" width="800" alt="The Agents tab, with a Claude Code session that waits for input">
</p>

### Act without opening your editor

- Start, stop and restart containers, read their last log lines, and open a terminal or a dev container in them.
- Run the tasks of your projects, from mise, `package.json` or `tasks.json`.
- See and stop dev servers and Jupyter servers.

### See how it is doing

CPU, memory, GPU, temperature, disk, network, uptime and containers, with graphs of the last 10 minutes.

<p align="center">
  <img src="docs/images/vitals.png" width="800" alt="The Vitals tab: graphs of CPU, memory, GPU and temperature">
</p>

## Private by design

- **Nothing goes to us.** There is no Pilotlight server and no telemetry. Only two kinds of request go to anyone else: the app asks your editor's update service, VS Code's or Cursor's, whether an update exists, and the installer and the updater download releases from GitHub.
- **Closed by default.** The relay and the host agent listen only on their Tailscale address and answer only the devices that you list.
- **The relay does one thing.** It wakes only the machines in its own config.
- **The host agent changes nothing.** It can only delay the host's sleep, by 2 seconds at most, to tell your Mac about it.
- **No free commands.** Quick actions run over SSH, with a key that you add to the host yourself. They come from a fixed list, or from the tasks of project folders that you approved. They never use `sudo`, and ask before they stop something.

## Get started

### What you need

- A Mac with Apple silicon and macOS 14 or later.
- One or more hosts (the home machines you code on) with Linux or macOS, on one home LAN.
- Tailscale on the Mac, the hosts and the relay.
- For wake: Wake-on-LAN turned on in each host. A MacBook used as a host may wake only on AC power.
- For quick actions, and for vitals without the host agent: SSH access to the host.

Pilotlight has three parts:

| Part | Runs on | What it does |
|---|---|---|
| **Mac app** | your Mac | The menu-bar app |
| **Host agent** | each host | Reports its state. Read-only |
| **Relay** | an always-on Linux device at home, such as a Raspberry Pi | Wakes your hosts while you are away |

The host agent and the relay are optional. Without the host agent, the app reads the main vitals and the VS Code server check of a Linux host over SSH, only while its window is in front. GPU and temperature need the host agent, and a sleeping host shows as "unreachable". A Mac host without it has no vitals and no server check. Without the relay, you can wake hosts only from home.

### 1. Build the Mac app

[Build it with Xcode](docs/DEVELOPMENT.md#build-on-a-mac), then add your hosts in its Settings.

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

On Linux, both update themselves once a day from signed releases.

## Project status

Pilotlight is young. Some features are not tested on every kind of device: [HARDWARE-TESTS.md](docs/HARDWARE-TESTS.md) lists what was seen working.

## Contributing

Bug reports and ideas are welcome in the [issues](https://github.com/glsorre/Pilotlight/issues). [DEVELOPMENT.md](docs/DEVELOPMENT.md) explains how to build and test, and [GLOSSARY.md](GLOSSARY.md) the terms. Pilotlight has a Rust core and a SwiftUI front end.

## Licence

[MIT](LICENSE). Made by Giuseppe Sorrentino, Flatlock studio.

Pilotlight is not affiliated with Microsoft or Tailscale.
