# Set up the host agent

These steps are for Linux. For a host that is a Mac: [README-macos.md](README-macos.md).

The host agent is a small program on each host. It tells your Mac that the host is awake, when the host is about to suspend or hibernate, which VS Code Server builds are installed, and the host's vitals, such as CPU and memory. Without it, connection status and wake still work, but a sleeping host shows as "unreachable".

It listens only on the host's Tailscale address, answers only the devices you list, and never acts on anything they send. It changes nothing on the host. It only holds back a suspend for a moment, 2 seconds at most, so that the message gets out.

## What you need

- A Linux host with systemd.
- Tailscale running on it, in the same tailnet as your Mac. Tailscale's userspace networking mode does not work.
- `curl` and `ssh-keygen` on it. Most systems have both.

On a connection without Wake-on-LAN, such as most Wi-Fi, the host may drop its network before the message is out. It then shows as "unreachable".

## 1. Install it

On the host, with the account that you connect with:

```sh
curl -fsSL https://github.com/glsorre/Pilotlight/releases/latest/download/install.sh | sh -s -- host-agent
```

It asks for your Mac's Tailscale address, which is in the Tailscale menu on the Mac. Then the agent runs, and it also starts when the host starts. The script uses `sudo` for the installation, but the agent runs as your account.

To install without questions, add `--allow 100.64.0.2` with your Mac's address. As `root`, also add `--user <account>`.

If you installed the agent by hand before, the same command updates it and keeps your config.

## 2. Open the port in the firewall

Skip this if the host has no firewall. `systemctl is-active firewalld ufw` shows which one runs.

With firewalld, the default on Fedora (replace `7778` if your `listen` line has another port):

```sh
ZONE=$(sudo firewall-cmd --get-zone-of-interface=tailscale0 2>/dev/null || sudo firewall-cmd --get-default-zone)
sudo firewall-cmd --permanent --zone="$ZONE" --add-port=7778/tcp
sudo firewall-cmd --reload
```

With ufw:

```sh
sudo ufw allow in on tailscale0 to any port 7778 proto tcp
```

The agent still listens only on the Tailscale address and answers only the devices in its `allow` lines.

## 3. Connect the app

In Pilotlight on the Mac, open Settings, then **Hosts**, and select the host:

1. Enter the port from the `listen` line in **Host agent port**.
2. Press **Test** next to **Host agent**. It must say "Works".
3. Press **Save**.

The main window now shows "Host agent" with "connected" under the host's state. Suspend the host: within about 10 seconds, Pilotlight must show "Asleep".

The command line shows the single messages. In the Mac's checkout, with `"agent_port": 7778` added to the host in `pilotlight.json`:

```sh
cargo run --bin pilotlight -- agent laptop
```

## Server builds

The agent reports the builds that Remote SSH and Dev Containers installed for VS Code and VS Code Insiders. It reads only folder names, every 30 seconds while a Mac is connected. The app compares them with VS Code on the Mac and shows the result in the main window. The command line shows the same, in the Mac's checkout with `agent_port` set as in step 3:

```sh
cargo run --bin pilotlight -- vscode laptop
```

- **Dev Containers are "unknown" on most Docker hosts.** Docker keeps its volumes where only root can read them. This is normal, and everything else works. With rootless Docker or Podman, the agent can read them.
- It looks only in the default folders. Builds in a folder from `remote.SSH.serverInstallPath`, or in a moved Docker or Podman storage folder, do not show up.
- It sees only the builds of the account that it runs as. Use the account that you connect with.

## Vitals

The main window shows the host's CPU, memory, GPU, temperature, disk, network, coding agents, containers and uptime while the agent is connected. `pilotlight agent laptop`, as in step 3, prints the same.

- The agent reads them only while a Mac is connected.
- "Used" memory is everything that is not "available" in `free`.
- GPU values come from AMD GPUs only. The agent built with these steps cannot load NVIDIA's library, and Intel does not report them.
- Temperature is the hottest sensor of the CPU and of the GPU.
- Disk shows the disks with the system and with the home folder, or one line if they are the same.
- Coding agents are Claude Code and Codex. The agent looks only at the names of running programs, never at their command lines. "Running" does not mean busy. Sessions in containers count too.
- Containers come from `docker ps` and `podman ps`, at most every 15 seconds. The agent never starts Docker or Podman: "not running" and "not used since the start of the host" mean that it did not ask.
- Containers show only if the agent's account can already list them. With a normal Docker installation it often cannot, and the app then says "not available". This is normal, and everything else works. Containers that Podman runs as root do not show.
- Network shows the interface of the default route, and Tailscale's interface. Do not add them up: Tailscale's traffic passes through both. If all traffic goes through an exit node, only Tailscale's may show.
- Totals count from the start of the interface, usually the start of the host.

## Change, update or remove it

- **Config:** `/etc/pilotlight/host-agent.conf`. After a change: `sudo systemctl restart pilotlight-host-agent@$USER`.
- **Updates:** the device asks GitHub once a day for a new release and installs it. It sends nothing about you or the device, but GitHub sees its IP address. It installs only releases with Pilotlight's signature, and goes back to the old version if the new one does not stay up. Your config stays as it is.
- **Update now:** `sudo systemctl start pilotlight-update@host-agent`. The result is in `journalctl -u pilotlight-update@host-agent`.
- **No automatic updates:** `sudo systemctl disable --now pilotlight-update@host-agent.timer`, or add `--no-auto-update` when you install.
- **Changes to the service:** use `sudo systemctl edit pilotlight-host-agent@$USER`. An update replaces the service file itself.
- **Remove it:** `sh /usr/local/lib/pilotlight/install.sh host-agent --uninstall`. Your config stays in `/etc/pilotlight`.

The lines of the config:

| Line | Value |
|---|---|
| `listen` | The host's Tailscale address, from `tailscale ip -4` on the host, and a port: `100.64.0.3:7778` |
| `allow` | Your Mac's Tailscale address, from the Tailscale menu on the Mac. One line for each device |
| `vitals_every` | Optional: how often your Mac gets the vitals, in seconds, from 1 to 60. The default is 5 |

## If it does not work

`journalctl -u pilotlight-host-agent@$USER` shows every connection and every sleep.

| Log or message | Reason |
|---|---|
| `line …`, or `there is no … line` | The config is wrong. The agent stays stopped until you correct it and restart it |
| `is not a Tailscale address` | `listen` and `allow` take only addresses in `100.64.0.0/10` or `fd7a:115c:a1e0::/48` |
| `cannot listen on …` | Tailscale is not up yet, or the address is not this host's. The agent tries again every 5 seconds |
| `cannot hear from logind` | The host does not use systemd-logind, or its policy does not let this account delay sleep |
| `refused: not in the allow list` | Add that address as an `allow` line if it is your device |
| `did not confirm the sleep notice` | The network went down first, or the Mac was asleep |
| The Mac says "Connection refused", but the agent runs and its log shows no connection | The firewall blocks the port: see step 2. Or the host's name leads to its LAN address on the Mac: use the Tailscale address as the Tailscale name in Settings |

## Build it yourself

Instead of step 1. An agent that you install like this does not update itself. You need a computer with this repository and its devcontainer. It can be the host itself.

### Build the program

On the host, run `uname -m` and pick the target:

| `uname -m` | Target |
|---|---|
| `x86_64` | `x86_64-unknown-linux-musl` |
| `aarch64` | `aarch64-unknown-linux-musl` |

In the devcontainer, in the root of the repository, with your target from the table in the first line:

```sh
TARGET=x86_64-unknown-linux-musl
rustup target add $TARGET
cargo zigbuild --release --bin pilotlight-host-agent --target $TARGET
cp target/$TARGET/release/pilotlight-host-agent host-agent/
```

The result is one file with no dependencies. If the host is another computer, copy the folder to it. Replace `you@host` with your login:

```sh
scp -r host-agent you@host:
```

### Install it

On the host, in the `host-agent` folder, with your normal account:

```sh
sudo install -m 755 pilotlight-host-agent /usr/local/bin/
sudo install -d /etc/pilotlight
sudo install -m 644 host-agent.example.conf /etc/pilotlight/host-agent.conf
sudo install -m 644 pilotlight-host-agent@.service /etc/systemd/system/
```

### Edit the config

```sh
sudo nano /etc/pilotlight/host-agent.conf
```

The lines are explained above.

### Start it

The name after the `@` is the account that the agent runs as. `$USER` is yours, so run this without `sudo -i`:

```sh
sudo systemctl daemon-reload
sudo systemctl enable --now pilotlight-host-agent@$USER
systemctl status pilotlight-host-agent@$USER
```

The status must say `active (running)`, and the log `listening on 100.…`. `systemd-inhibit --list` must show a line with `Pilotlight`, `sleep` and `delay`. The agent now also starts when the host starts.

For a new version, build and copy it again, run the first `install` command, then `sudo systemctl restart pilotlight-host-agent@$USER`. Do not run the command for the config again, because it replaces yours.
