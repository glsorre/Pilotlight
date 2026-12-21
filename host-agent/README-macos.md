# Set up the host agent on a Mac

For a host that is a Mac. What the agent does, and the steps for Linux, are in [README.md](README.md).

**Not tested on a real Mac yet:** sleep, wake and OrbStack. After a wake, the app may go on showing "Asleep" while the Mac is in use.

The agent changes nothing on the Mac. It only holds back its sleep for a moment, 2 seconds at most, so that the message gets out.

## What you need

- Tailscale running on the host, in the same tailnet as your own Mac. If Tailscale starts only when you log in, the agent waits for it.
- An administrator account on the host.
- Apple's command line tools and Rust on the host, to build the program:

```sh
xcode-select --install
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

You can also build on another Mac with the same kind of processor, and copy the program to `target/release/` on the host.

## 1. Build the program

On the host, in the root of this repository:

```sh
cargo build --release --no-default-features --features temperature --bin pilotlight-host-agent
```

## 2. Install it

In the same folder, with your normal account. Your account owns the log file and goes into the service file, so run this without `sudo -i`:

```sh
PLIST=studio.flatlock.pilotlight.host-agent.plist
sudo install -d /usr/local/bin /etc/pilotlight
sudo install -m 755 target/release/pilotlight-host-agent /usr/local/bin/
sudo install -m 644 host-agent/host-agent.example.conf /etc/pilotlight/host-agent.conf
sudo install -m 644 -o "$USER" /dev/null /Library/Logs/pilotlight-host-agent.log
sed "s/YOUR_ACCOUNT/$USER/" host-agent/$PLIST | sudo tee /Library/LaunchDaemons/$PLIST > /dev/null
```

## 3. Edit the config

```sh
sudo nano /etc/pilotlight/host-agent.conf
```

| Line | Value |
|---|---|
| `listen` | The host's Tailscale address, from the Tailscale menu on the host, and a port: `100.64.0.3:7778` |
| `allow` | Your own Mac's Tailscale address, from its Tailscale menu. One line for each device |
| `vitals_every` | Optional: how often your own Mac gets the vitals, in seconds, from 1 to 60. The default is 5 |

## 4. Allow it in the firewall

Skip this if `/usr/libexec/ApplicationFirewall/socketfilterfw --getglobalstate` says that the firewall is disabled.

```sh
sudo /usr/libexec/ApplicationFirewall/socketfilterfw --add /usr/local/bin/pilotlight-host-agent
sudo /usr/libexec/ApplicationFirewall/socketfilterfw --unblockapp /usr/local/bin/pilotlight-host-agent
```

The agent still listens only on the Tailscale address and answers only the devices in its `allow` lines.

## 5. Start it

```sh
sudo launchctl bootstrap system /Library/LaunchDaemons/studio.flatlock.pilotlight.host-agent.plist
tail /Library/Logs/pilotlight-host-agent.log
```

The log must say `listening on 100.…`. The agent now also starts when the Mac starts.

## 6. Connect the app

Follow step 3 in [README.md](README.md#3-connect-the-app).

## Server builds

Remote SSH works as on Linux. For Dev Containers, it depends on the container product:

| Product | What the app shows |
|---|---|
| OrbStack | The builds, while OrbStack runs |
| Docker Desktop | "unknown": its volumes are in a virtual machine. This is normal, and everything else works |
| Podman, Colima, Rancher Desktop and others | Nothing. Their builds are not looked for |

It finds OrbStack and Docker Desktop only in `/Applications`.

## Vitals

As [on Linux](README.md#vitals), with these differences:

- "Used" memory is close to "Memory Used" in Activity Monitor.
- A GPU has no memory of its own, so only its usage shows.
- Temperature may show as "Chip", because newer Macs do not tell which part of the chip a sensor is in.
- Coding agents count only under the account that the agent runs as, and not in containers.
- Containers come from OrbStack and Docker Desktop in `/Applications`, and only while they run. Podman, Colima and others are not looked for.

## Change or update it

- After a change to the config: `sudo launchctl kickstart -k system/studio.flatlock.pilotlight.host-agent`.
- New version: build it as in step 1, run the second `install` command of step 2, repeat step 4, then restart with the command above. Do not run the command for the config again, because it replaces yours.
- Stop it, and keep it from starting again: `sudo launchctl bootout system/studio.flatlock.pilotlight.host-agent`, then delete its file in `/Library/LaunchDaemons`.

## If it does not work

`/Library/Logs/pilotlight-host-agent.log` shows every connection, and every message from macOS about sleep.

| Log or message | Reason |
|---|---|
| `line …`, or `there is no … line` | The config is wrong. The agent stays stopped until you correct it and restart it |
| `is not a Tailscale address` | `listen` and `allow` take only addresses in `100.64.0.0/10` or `fd7a:115c:a1e0::/48` |
| `cannot listen on …` | Tailscale is not up yet, or the address is not this host's. The agent tries again about every 10 seconds |
| `refused: not in the allow list` | Add that address as an `allow` line if it is your device |
| `did not confirm the sleep notice` | The network went down first, or your own Mac was asleep |
| Your own Mac cannot connect, but the agent runs and its log shows no connection | The firewall blocks the program: see step 4 |
