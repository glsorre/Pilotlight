# Pilotlight host agent

**Tells your Mac how your home machine is doing.**

The host agent is a small program on each host. With it, Pilotlight shows:

- that a host is **asleep**, and not just "unreachable"
- the host's **vitals**, such as CPU, memory and containers
- whether the **VS Code Server** that your Mac needs is already installed

Connection status, wake and quick actions work without it.

It is read-only: it changes nothing on the host, and never acts on anything that it receives. It only holds back a suspend for 2 seconds at most, so that the message to your Mac gets out. It listens only on the host's Tailscale address and answers only the devices that you list.

**These steps are for Linux.** For a Mac, see [Host agent on a Mac](README-macos.md).

## What you need

- **A Linux host** with systemd.
- **Tailscale** on it, in the same tailnet as your Mac. Userspace networking mode does not work.
- **`curl` and `ssh-keygen`** on it. Most systems have both.

## Set it up

### 1. Install the host agent

On the host, with the account that you connect with:

```sh
curl -fsSL https://github.com/glsorre/Pilotlight/releases/latest/download/install.sh | sh -s -- host-agent
```

It uses `sudo` and asks for your Mac's Tailscale address, which is in the Tailscale menu on the Mac. The agent then runs as your account, and starts with the host.

<details>
<summary>Install without questions, or as root</summary>

Add `--allow` with your Mac's address. As `root`, also add `--user` with the account that you connect with:

```sh
curl -fsSL https://github.com/glsorre/Pilotlight/releases/latest/download/install.sh | sh -s -- host-agent --allow 100.64.0.2 --user me
```

</details>

### 2. Open the port in the firewall

Skip this if the host has no firewall. If it has one, the script showed the commands at the end, but did not run them.

With firewalld, the default on Fedora:

```sh
ZONE=$(sudo firewall-cmd --get-zone-of-interface=tailscale0 2>/dev/null || sudo firewall-cmd --get-default-zone)
sudo firewall-cmd --permanent --zone="$ZONE" --add-port=7778/tcp
sudo firewall-cmd --reload
```

With ufw:

```sh
sudo ufw allow in on tailscale0 to any port 7778 proto tcp
```

### 3. Connect the app

In Pilotlight on the Mac, open Settings, then **Hosts**, and select the host:

1. Enter `7778` in **Host agent port**.
2. Press **Test** next to **Host agent**. It must say "Works".
3. Press **Save**.

The main window now shows the host agent as "connected". To try it, suspend the host: Pilotlight shows "Asleep" within about 10 seconds.

## What it reports

### Vitals

The agent reads them only while a Mac is connected.

| Vital | Good to know |
|---|---|
| Memory | "Used" is everything that is not "available" in `free` |
| GPU | AMD only. NVIDIA and Intel do not show |
| Temperature | The hottest sensor of the CPU and of the GPU |
| Disk | The disks with the system and with your home folder, or one line if they are the same |
| Network | The interface of the default route, and Tailscale's. Do not add them up: Tailscale's traffic passes through both. If all traffic goes through an exit node, only Tailscale's may show. Totals usually count from the start of the host |
| Coding agents | Whether Claude Code and Codex run, also in containers. "Running" does not mean busy. The agent looks only at the names of programs, never at their command lines |
| Containers | From Docker and Podman, at most every 15 seconds. Containers that Podman runs as root do not show |

**Containers "not available"** is normal with many Docker installations: the agent's account may not list them. Everything else works.

**"Not running" or "not used since the start of the host"** means that the agent did not ask, because asking could start Docker or Podman.

### VS Code Server builds

The agent looks for the servers that Remote SSH and Dev Containers installed, for VS Code and VS Code Insiders. It reads only folder names, every 30 seconds while a Mac is connected.

- **Dev Containers are "unknown" on most Docker hosts.** Only root can read Docker's volumes there. This is normal. With rootless Docker or Podman, the agent can read them.
- **Only the default folders count.** It does not find builds in a folder from `remote.SSH.serverInstallPath`, or in a moved Docker or Podman storage folder.
- **Only the agent's own account counts.** So install it with the account that you connect with.

## Settings

The config is `/etc/pilotlight/host-agent.conf`. After a change, run `sudo systemctl restart pilotlight-host-agent@$USER`.

| Line | Value |
|---|---|
| `listen` | The host's Tailscale address and a port: `100.64.0.3:7778`. `tailscale ip -4` shows the address. For another port, also change it in the firewall and in the app |
| `allow` | The Tailscale address of a Mac that may connect. One line for each |
| `vitals_every` | Optional. How often your Mac gets the vitals, in seconds, from 1 to 60. The default is 5 |

To change the service itself, use `sudo systemctl edit pilotlight-host-agent@$USER`. Updates replace the service file, but keep these changes.

`$USER` in these commands is the account that the agent runs as. Write its name instead if you are logged in as another one.

## Updates

The host agent updates itself once a day. It installs only releases with Pilotlight's signature, keeps your config, and goes back to the old version if the new one does not stay up. The download comes from GitHub, which sees the host's IP address. Nothing else about you or the host is sent.

| To | Run |
|---|---|
| Update now | `sudo systemctl start pilotlight-update@host-agent` |
| See what the updates did | `journalctl -u pilotlight-update@host-agent` |
| Turn automatic updates off | `sudo systemctl disable --now pilotlight-update@host-agent.timer` |
| Turn them on again | `sudo systemctl enable --now pilotlight-update@host-agent.timer` |

To install without automatic updates, add `--no-auto-update` to the install command.

## Remove it

```sh
sh /usr/local/lib/pilotlight/install.sh host-agent --uninstall
```

Your config stays in `/etc/pilotlight`.

## If it does not work

`journalctl -u pilotlight-host-agent@$USER` shows every connection and every sleep.

| Log or message | What to do |
|---|---|
| `line …`, or `there is no … line` | The config is wrong. Correct that line, then restart the agent |
| `is not a Tailscale address` | Use only addresses in `100.64.0.0/10` or `fd7a:115c:a1e0::/48` for `listen` and `allow` |
| `cannot listen on …` | Check that Tailscale is up, and that the address is this host's. The agent tries again every 5 seconds |
| `refused: not in the allow list` | If it is your device, add its address as an `allow` line |
| The Mac says "Connection refused", and the agent's log shows no connection | Open the port in the firewall, as in step 2. If that does not help, the host's name may lead to its LAN address: enter its Tailscale address as the Tailscale name in Settings |
| `cannot hear from logind` | The host does not use systemd-logind, or its policy does not let this account delay sleep. The agent cannot tell your Mac about sleep |
| `did not confirm the sleep notice` | The network went down first, or the Mac was asleep. The host then shows as "unreachable". This can happen on a connection without Wake-on-LAN, such as most Wi-Fi |

## More

- **Installed by hand before?** The install command updates the agent and keeps your config.
- **Prefer to build it?** See [Build the relay and the host agent](../docs/BUILD-SERVICES.md).
