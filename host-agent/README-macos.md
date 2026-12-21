# Pilotlight host agent on a Mac

**For a home machine that is a Mac.** For Linux, and for what the host agent does, see [Pilotlight host agent](README.md).

On a Mac, you build the agent yourself, and it does not update itself. It changes nothing on the Mac. It only holds back its sleep for 2 seconds at most, so that the message to your own Mac gets out.

> **Not tested on a real Mac yet:** sleep, wake and OrbStack. After a wake, the app may go on showing "Asleep" while the host is in use.

In this guide, the **host** is the Mac at home, and **your own Mac** is the one with the Pilotlight app.

## What you need

- **Tailscale** on the host, in the same tailnet as your own Mac. If it starts only when you log in, the agent waits for it.
- **An administrator account** on the host.
- **Apple's command line tools and [Rust](https://rustup.rs)** on the host:

  ```sh
  xcode-select --install
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
  ```

- **A copy of this repository** on the host.

You can also build on another Mac with the same kind of processor, and copy the program to `target/release/` in the host's copy of the repository.

## Set it up

Run steps 1 and 2 on the host, in the root of the repository, with your normal account. Do not use `sudo -i`: your account owns the log and runs the agent.

### 1. Build the host agent

```sh
cargo build --release --no-default-features --features temperature --bin pilotlight-host-agent
```

### 2. Install it

```sh
PLIST=studio.flatlock.pilotlight.host-agent.plist
sudo install -d /usr/local/bin /etc/pilotlight
sudo install -m 755 target/release/pilotlight-host-agent /usr/local/bin/
sudo install -m 644 host-agent/host-agent.example.conf /etc/pilotlight/host-agent.conf
sudo install -m 644 -o "$USER" /dev/null /Library/Logs/pilotlight-host-agent.log
sed "s/YOUR_ACCOUNT/$USER/" host-agent/$PLIST | sudo tee /Library/LaunchDaemons/$PLIST > /dev/null
```

### 3. Edit the config

```sh
sudo nano /etc/pilotlight/host-agent.conf
```

| Line | Value |
|---|---|
| `listen` | The host's Tailscale address, from its Tailscale menu, and a port: `100.64.0.3:7778` |
| `allow` | The Tailscale address of your own Mac, from its Tailscale menu. One line for each Mac |
| `vitals_every` | Optional. How often your own Mac gets the vitals, in seconds, from 1 to 60. The default is 5 |

### 4. Allow it in the firewall

Skip this if `/usr/libexec/ApplicationFirewall/socketfilterfw --getglobalstate` says that the firewall is disabled.

```sh
sudo /usr/libexec/ApplicationFirewall/socketfilterfw --add /usr/local/bin/pilotlight-host-agent
sudo /usr/libexec/ApplicationFirewall/socketfilterfw --unblockapp /usr/local/bin/pilotlight-host-agent
```

### 5. Start it

```sh
sudo launchctl bootstrap system /Library/LaunchDaemons/studio.flatlock.pilotlight.host-agent.plist
tail /Library/Logs/pilotlight-host-agent.log
```

The log must say `listening on 100.…`. The agent now also starts with the host.

### 6. Connect the app

Follow [Connect the app](README.md#3-connect-the-app) on your own Mac.

## What it reports

### Vitals

As [on Linux](README.md#vitals), with these differences:

| Vital | On a Mac |
|---|---|
| Memory | "Used" is close to "Memory Used" in Activity Monitor |
| GPU | Only its usage, because it has no memory of its own |
| Temperature | May show as "Chip", because newer Macs do not tell which part of the chip a sensor is in |
| Coding agents | Only those of the account that the agent runs as, and not in containers |
| Containers | From OrbStack and Docker Desktop, only while they run. Podman, Colima and others do not show |

### VS Code Server builds

Remote SSH works as on Linux. For Dev Containers, it depends on the container product:

| Product | What the app shows |
|---|---|
| OrbStack | The builds, while OrbStack runs |
| Docker Desktop | "unknown", because its volumes are in a virtual machine. This is normal |
| Podman, Colima, Rancher Desktop and others | Nothing |

The agent finds OrbStack and Docker Desktop only in `/Applications`.

## Change, update or remove it

**After a change to the config**, restart the agent:

```sh
sudo launchctl kickstart -k system/studio.flatlock.pilotlight.host-agent
```

**For a new version**, get the new code and build it as in step 1. Then replace the program, repeat step 4, and restart the agent with the command above:

```sh
sudo install -m 755 target/release/pilotlight-host-agent /usr/local/bin/
```

Do not repeat all of step 2, because it replaces your config.

**To remove it**, stop it first:

```sh
sudo launchctl bootout system/studio.flatlock.pilotlight.host-agent
```

Then delete these files:

- `/Library/LaunchDaemons/studio.flatlock.pilotlight.host-agent.plist`
- `/usr/local/bin/pilotlight-host-agent`
- `/Library/Logs/pilotlight-host-agent.log`
- `/etc/pilotlight/host-agent.conf`

## If it does not work

`/Library/Logs/pilotlight-host-agent.log` shows every connection, and every message from macOS about sleep.

| Log or message | What to do |
|---|---|
| `line …`, or `there is no … line` | The config is wrong. Correct that line, then restart the agent |
| `is not a Tailscale address` | Use only addresses in `100.64.0.0/10` or `fd7a:115c:a1e0::/48` for `listen` and `allow` |
| `cannot listen on …` | Check that Tailscale is up, and that the address is this host's. The agent tries again about every 10 seconds |
| `refused: not in the allow list` | If it is your device, add its address as an `allow` line |
| Your own Mac cannot connect, and the agent's log shows no connection | The firewall blocks the program. Repeat step 4 |
| `did not confirm the sleep notice` | The network went down first, or your own Mac was asleep. The host then shows as "unreachable" |
