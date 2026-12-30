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
  <a href="#how-it-works">How it works</a> ·
  <a href="#get-started">Get started</a> ·
  <a href="#private-by-design">Privacy</a> ·
  <a href="#contributing">Contributing</a>
</p>

> **Early version.** [Join the beta on TestFlight](https://testflight.apple.com/join/dEuXSXnV), or [build it yourself](docs/DEVELOPMENT.md#build-on-a-mac).

<p align="center">
  <img src="docs/images/overview.png" width="800" alt="The main window: how the Mac reaches a host, what waits for you, pinned containers and vitals">
</p>

## Why Pilotlight

You code on a Mac, but the real work runs on a bigger Linux or macOS machine at home, over VS Code Remote. Then you are in a café. Is that machine asleep, or is the network down? Will the next VS Code update cost you a long download? Which coding agent is waiting for you?

Pilotlight answers from the menu bar. It runs entirely on your own devices and your [Tailscale](https://tailscale.com) network.

## What you get

### Know how you are connected

See how your Mac reaches each machine right now: home LAN, Tailscale direct or relayed, another VPN, or the internet. If it does not answer, see whether it is asleep or unreachable.

<p align="center">
  <img src="docs/images/panel.png" width="340" alt="The menu-bar panel with two hosts, a waiting coding agent and a running container">
</p>

### Wake it from anywhere

One click, at home or away, and a notification when the machine is up.

### No surprise downloads

Know before you connect whether the server that your editor needs is already there, for Remote SSH and Dev Containers. Away from home, Pilotlight warns you before an update and can remind you when you are back. It works with VS Code, VS Code Insiders and Cursor.

### Keep an eye on your coding agents

See what your Claude Code, Codex and opencode sessions are doing, and which ones wait for you. When opencode asks to run a command or edit a file, allow it once or deny it. For Grok Build, see which sessions are open.

<p align="center">
  <img src="docs/images/agents.png" width="800" alt="The Agents tab, with a Claude Code session that waits for input">
</p>

### Act without opening your editor

- Start, stop and restart containers, even those inside another container, and read their last log lines.
- Open a terminal in a container, or a dev container in your editor.
- Run the tasks of your projects, from mise, `package.json` or `tasks.json`.
- See and stop dev servers and Jupyter servers.

### See how it is doing

CPU, memory, GPU, temperature, disk, network, uptime and containers, with graphs of the last 10 minutes.

<p align="center">
  <img src="docs/images/vitals.png" width="800" alt="The Vitals tab: graphs of CPU, memory, GPU and temperature">
</p>

## How it works

Pilotlight has three parts, all on your own devices. Only the Mac app is required.

```mermaid
flowchart LR
    accTitle: The parts of Pilotlight
    accDescr: The Mac app runs quick actions on a host over SSH, and gets the state of the host from the host agent over Tailscale. Away from home, the Mac app asks the relay over Tailscale to wake a host, and the relay sends the wake packet on the home LAN.

    subgraph mac["Your Mac, at home or away"]
        app["<b>Mac app</b><br>in the menu bar"]
    end

    subgraph lan["Your home LAN"]
        relay["<b>Relay</b> (optional)<br>on an always-on device"]
        subgraph host["Host (one or more)"]
            machine["<b>Your dev machine</b><br>containers, tasks, coding agents"]
            agent["<b>Host agent</b> (optional)<br>read-only"]
        end
    end

    app -->|"quick actions, over SSH"| machine
    agent -->|"state, over Tailscale"| app
    app -.->|"wake request, over Tailscale"| relay
    relay -.->|"wake packet, on the LAN"| machine
```

The dotted lines show a wake while you are away. A wake packet works only inside your home LAN, and Tailscale cannot carry it, so the relay sends it for you. At home, your Mac sends it straight to the host.

| Part | Runs on | What it does | Without it |
|---|---|---|---|
| **Mac app** | your Mac | Shows your hosts, wakes them and runs quick actions | |
| **Host agent** | each host | Reports vitals, installed editor servers and when the host goes to sleep. Read-only | A sleeping host shows as "unreachable". The app reads the main vitals and the editor servers of a Linux host over SSH, only while its window is in front, without GPU and temperature. A Mac host shows neither |
| **Relay** | an always-on Linux device at home, such as a Raspberry Pi | Wakes your hosts while you are away | You can wake hosts only from home |

## Private by design

- **Nothing goes to us.** There is no Pilotlight server and no telemetry. Only two kinds of request go to anyone else: the app asks your editor's update service, VS Code's or Cursor's, whether an update exists, and the installer and the updater download releases from GitHub.
- **Closed by default.** The relay and the host agent listen only on their Tailscale address and answer only the devices that you list.
- **The relay does one thing.** It wakes only the machines in its own config.
- **The host agent changes nothing.** It can only delay the host's sleep, by 2 seconds at most, to tell your Mac about it.
- **No free commands.** Quick actions run over SSH, with a key that you add to the host yourself. They come from a fixed list, or from the tasks of project folders that you approved. They never use `sudo`, and ask before they stop something.

## Get started

### What you need

- A Mac with Apple silicon and macOS 14 or later.
- One or more hosts (the home machines you code on) with Linux or macOS. They can be on several LANs, such as home and office, if those are not linked to each other by a router or a VPN.
- Tailscale on the Mac, the hosts and the relay.
- For wake: Wake-on-LAN turned on in each host. A MacBook used as a host may wake only on AC power.
- For quick actions, and for vitals without the host agent: SSH access to the host.

Set up the parts in this order. The host agent and the relay are optional: skip the steps that you do not need.

### 1. Set up Tailscale

Install [Tailscale](https://tailscale.com/download) on the Mac, on each host and on the relay, and sign them all in to the same tailnet.

### 2. Install the host agent (optional)

On each host, Linux or a Mac with Apple silicon:

```sh
curl -fsSL https://github.com/glsorre/Pilotlight/releases/latest/download/install.sh | sh -s -- host-agent
```

All steps, including the firewall: [for Linux](host-agent/README.md) and [for a Mac](host-agent/README-macos.md). For an Intel Mac, [build it yourself](host-agent/README-macos.md#build-it-yourself).

### 3. Install the relay (optional)

On an always-on Linux device on your home LAN:

```sh
curl -fsSL https://github.com/glsorre/Pilotlight/releases/latest/download/install.sh | sh -s -- relay
```

[All steps for the relay](relay/README.md). If your hosts are on several LANs, install one relay on each.

The host agent and the relay update themselves once a day from signed releases, unless you built them yourself.

### 4. Get the Mac app

- **Join the beta:** open the [Pilotlight beta on TestFlight](https://testflight.apple.com/join/dEuXSXnV) on your Mac, install Apple's TestFlight app if it asks, then install Pilotlight from it.
- **Or build it yourself:** [build it with Xcode](docs/DEVELOPMENT.md#build-on-a-mac).

Then add your hosts in its Settings.

### 5. Add Pilotlight's public key to each host

Quick actions, and vitals without the host agent, use SSH with Pilotlight's own key, not the keys in your `~/.ssh`. Copy the key from Settings, under "Pilotlight's public key", and add it to the allowed keys of the SSH account on each host. That is often `~/.ssh/authorized_keys`, but some SSH servers read only a system file, so check where yours looks.

## Project status

Pilotlight is young. Some features are not tested on every kind of device: [HARDWARE-TESTS.md](docs/HARDWARE-TESTS.md) lists what was seen working.

## Contributing

Bug reports and ideas are welcome in the [issues](https://github.com/glsorre/Pilotlight/issues). [DEVELOPMENT.md](docs/DEVELOPMENT.md) explains how to build and test, and [GLOSSARY.md](GLOSSARY.md) the terms. Pilotlight has a Rust core and a SwiftUI front end.

## Licence

[MIT](LICENSE). Made by Giuseppe Sorrentino, Flatlock studio.

Pilotlight is not affiliated with Microsoft or Tailscale.
