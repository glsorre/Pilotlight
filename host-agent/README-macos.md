# Pilotlight host agent on a Mac

**For a home machine that is a Mac.** For Linux, and for what the host agent does, see [Pilotlight host agent](README.md).

One command installs the agent and keeps it up to date. The agent itself changes nothing on the host. It only holds back its sleep for 2 seconds at most, so that the message to your own Mac gets out.

> **Not tested on a real Mac yet:** installing and updating with this command, the firewall, sleep, wake and OrbStack. After a wake, the app may go on showing "Asleep" while the host is in use.

In this guide, the **host** is the Mac at home, and **your own Mac** is the one with the Pilotlight app.

## What you need

- **Apple silicon and macOS 14 or later** on the host. For an Intel Mac, [build it yourself](#build-it-yourself).
- **Tailscale** on the host, in the same tailnet as your own Mac. If it starts only when you log in, the agent waits for it.
- **An administrator account** on the host.

## Set it up

### 1. Install the host agent

On the host, with the account that you connect with:

```sh
curl -fsSL https://github.com/glsorre/Pilotlight/releases/latest/download/install.sh | sh -s -- host-agent
```

It uses `sudo` and asks for the Tailscale address of your own Mac, which is in the Tailscale menu there. If it cannot find the host's own address, it asks for that too. The agent then runs as your account, and starts with the host.

If you built and installed the agent by hand before, the same command takes it over and keeps your config.

<details>
<summary>Install without questions, or as root</summary>

Add `--allow` with the address of your own Mac. As `root`, also add `--user` with the account that you connect with:

```sh
curl -fsSL https://github.com/glsorre/Pilotlight/releases/latest/download/install.sh | sh -s -- host-agent --allow 100.64.0.2 --user me
```

If the script cannot find the host's own address, also add `--listen` with that address and the port, such as `100.64.0.3:7778`. If there is a config already, `--allow` and `--listen` change nothing.

</details>

### 2. Allow it in the firewall

Skip this if the host's firewall is off. If it is on, the script showed these commands at the end, but did not run them:

```sh
sudo /usr/libexec/ApplicationFirewall/socketfilterfw --add /usr/local/bin/pilotlight-host-agent
sudo /usr/libexec/ApplicationFirewall/socketfilterfw --unblockapp /usr/local/bin/pilotlight-host-agent
```

### 3. Connect the app

Follow [Connect the app](README.md#3-connect-the-app) on your own Mac.

## What it reports

### Vitals

As [on Linux](README.md#vitals), with these differences:

| Vital | On a Mac |
|---|---|
| Memory | "Used" is close to "Memory Used" in Activity Monitor |
| GPU | Only its usage, because it has no memory of its own |
| Temperature | May show as "Chip", because newer Macs do not tell which part of the chip a sensor is in |
| Containers | From OrbStack and Docker Desktop, only while they run. Podman, Colima and others do not show |

### VS Code Server builds

Remote SSH works as on Linux. For Dev Containers, it depends on the container product:

| Product | What the app shows |
|---|---|
| OrbStack | The builds, while OrbStack runs |
| Docker Desktop | "unknown", because its volumes are in a virtual machine. This is normal |
| Podman, Colima, Rancher Desktop and others | Nothing |

The agent finds OrbStack and Docker Desktop only in `/Applications`.

## Settings

The config is `/etc/pilotlight/host-agent.conf`. To change it, run `sudo nano /etc/pilotlight/host-agent.conf`.

| Line | Value |
|---|---|
| `listen` | The host's Tailscale address, from its Tailscale menu, and a port: `100.64.0.3:7778`. For another port, also change it in the app |
| `allow` | The Tailscale address of your own Mac, from its Tailscale menu. One line for each Mac |
| `vitals_every` | Optional. How often your own Mac gets the vitals, in seconds, from 1 to 60. The default is 5 |

After a change, restart the agent:

```sh
sudo launchctl kickstart -k system/studio.flatlock.pilotlight.host-agent
```

Do not change the LaunchDaemon files in `/Library/LaunchDaemons`: updates replace them.

## Updates

The host agent updates itself once a day, but not while the host sleeps or wakes only for a moment with its screen off. It installs only releases with Pilotlight's signature, never an older version, keeps your config, and goes back to the old version if the new one does not stay up. The download comes from GitHub, which sees the host's IP address. Nothing else about you or the host is sent.

| To | Do this |
|---|---|
| Update now | `sudo sh /usr/local/lib/pilotlight/install.sh update host-agent` |
| See what the automatic updates did | `cat /Library/Logs/pilotlight-update.log` |
| Turn automatic updates off | Run the install command again with `--no-auto-update` at the end |
| Turn them on again | Run the install command again |

The updater also keeps the log of the agent small. Without automatic updates, empty it yourself from time to time, with the account that the agent runs as:

```sh
: > /Library/Logs/pilotlight-host-agent.log
```

## Remove it

```sh
sh /usr/local/lib/pilotlight/install.sh host-agent --uninstall
```

Your config stays in `/etc/pilotlight`.

## If it does not work

`/Library/Logs/pilotlight-host-agent.log` shows every connection, and every message from macOS about sleep.

**If the install command stopped with an error**, correct the cause, then run it again. Otherwise automatic updates may stay off.

| Log or message | What to do |
|---|---|
| `not only root can change …` | The install command stopped, because automatic updates are not safe with that folder. Run the command that it shows, then install again |
| `line …`, or `there is no … line` | The config is wrong. Correct that line, then restart the agent |
| `is not a Tailscale address` | Use only addresses in `100.64.0.0/10` or `fd7a:115c:a1e0::/48` for `listen` and `allow` |
| `cannot listen on …` | Check that Tailscale is up, and that the address is this host's. The agent tries again about every 10 seconds |
| `refused: not in the allow list` | If it is your device, add its address as an `allow` line |
| Your own Mac cannot connect, and the agent's log shows no connection | The firewall blocks the program. [Allow it in the firewall](#2-allow-it-in-the-firewall) again |
| `did not confirm the sleep notice` | The network went down first, or your own Mac was asleep. The host then shows as "unreachable" |

## Build it yourself

For an Intel Mac, or if you prefer it. **An agent that you install like this does not update itself.** On a Mac with Apple silicon, run the install command later to change to the version that does. It keeps your config.

You need Apple's command line tools and [Rust](https://rustup.rs) on the host, and a copy of this repository:

```sh
xcode-select --install
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

You can also build on another Mac with the same kind of processor, and copy the program to `target/release/` in the host's copy of the repository.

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

### 3. Edit the config and start it

Change `listen` and `allow` as in [Settings](#settings):

```sh
sudo nano /etc/pilotlight/host-agent.conf
```

Then [allow the program in the firewall](#2-allow-it-in-the-firewall), and start it:

```sh
sudo launchctl bootstrap system /Library/LaunchDaemons/studio.flatlock.pilotlight.host-agent.plist
tail /Library/Logs/pilotlight-host-agent.log
```

The log must say `listening on 100.…`. The agent now also starts with the host. Then [connect the app](README.md#3-connect-the-app).

### New version

Get the new code and build it as in step 1. Replace only the program, because step 2 would replace your config. Then allow it in the firewall again, and restart the agent:

```sh
sudo install -m 755 target/release/pilotlight-host-agent /usr/local/bin/
sudo launchctl kickstart -k system/studio.flatlock.pilotlight.host-agent
```

### Remove it

```sh
sudo launchctl bootout system/studio.flatlock.pilotlight.host-agent
sudo rm /Library/LaunchDaemons/studio.flatlock.pilotlight.host-agent.plist \
  /usr/local/bin/pilotlight-host-agent /Library/Logs/pilotlight-host-agent.log
```

Your config stays in `/etc/pilotlight`.
