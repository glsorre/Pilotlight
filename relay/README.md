# Set up the relay

The relay is a small program on an always-on Linux device on your home LAN. When your Mac is away, it asks the relay over Tailscale to wake a host, and the relay sends the wake packet on the LAN.

It listens only on its Tailscale address, answers only the devices you list, and wakes only the MAC addresses in its own config.

## What you need

- A Linux device with systemd that is always on and on the same LAN as your hosts, such as a Raspberry Pi or a small container. A container must be bridged to the LAN.
- Tailscale running on it, in the same tailnet as your Mac. Tailscale's userspace networking mode does not work, because the relay needs the Tailscale address on the device itself.
- A terminal on it, for example over SSH. Only the setup needs it: the relay and the app do not.
- Wake-on-LAN turned on in each host.
- `curl` and `ssh-keygen` on it. Most systems have both.

By default, Tailscale logs a device out after 180 days. To keep the relay reachable, open the [Machines page](https://console.tailscale.com/admin/machines), open the relay's menu and select **Disable key expiry**.

## 1. Install it

On the relay:

```sh
curl -fsSL https://github.com/glsorre/Pilotlight/releases/latest/download/install.sh | sh -s -- relay
```

It asks for:

- **Your Mac's Tailscale address:** from the Tailscale menu on the Mac.
- **The name of each host:** the same as in the app, with no spaces.
- **The MAC address of each host:** of the interface that is on the home LAN. On a Linux host, `ip link` shows it after `link/ether`. On a Mac, use `networksetup -listallhardwareports`.

Then the relay runs, and it also starts when the device starts. The script uses `sudo` for the installation. It shows the command for the firewall if there is one, but does not run it.

To install without questions, give the answers as options. Repeat `--allow` and `--host` for more devices:

```sh
curl -fsSL https://github.com/glsorre/Pilotlight/releases/latest/download/install.sh | sh -s -- relay --allow 100.64.0.2 --host laptop=aa:bb:cc:dd:ee:01
```

If you installed the relay by hand before, the same command updates it and keeps your config.

## 2. Connect the app

In Pilotlight on the Mac, open Settings:

1. **Hosts:** add each host, if it is not there yet. Its name must be the same as in the relay's config.
2. **Relay:** enter the address from the `listen` line, with the port, and press **Test**. The test wakes nothing.
3. Press **Save**. Without it, Wake does not use the relay.

Then try it: suspend a host and take the Mac off the home LAN, for example with a phone hotspot. When Pilotlight shows the host as unreachable, press **Wake**.

## Change, update or remove it

- **Config:** `/etc/pilotlight/relay.conf`. After a change: `sudo systemctl restart pilotlight-relay`.
- **Updates:** the device asks GitHub once a day for a new release and installs it. It sends nothing about you or the device, but GitHub sees its IP address. It installs only releases with Pilotlight's signature, and goes back to the old version if the new one does not stay up. Your config stays as it is.
- **Update now:** `sudo systemctl start pilotlight-update@relay`. The result is in `journalctl -u pilotlight-update@relay`.
- **No automatic updates:** `sudo systemctl disable --now pilotlight-update@relay.timer`, or add `--no-auto-update` when you install.
- **Changes to the service:** use `sudo systemctl edit pilotlight-relay`. An update replaces the service file itself.
- **Remove it:** `sh /usr/local/lib/pilotlight/install.sh relay --uninstall`. Your config stays in `/etc/pilotlight`.

The lines of the config:

| Line | Value |
|---|---|
| `listen` | The relay's Tailscale address, from `tailscale ip -4` on the relay, and a port: `100.64.0.1:7777` |
| `allow` | Your Mac's Tailscale address. One line for each device |
| `host <name>` | A host's MAC address. The name must be the same as in the app, with no spaces. One line for each host |
| `broadcast` | Optional, see "If it does not work" |

## If it does not work

`journalctl -u pilotlight-relay` shows every request and its answer.

| Log or message | Reason |
|---|---|
| `line …`, or `there is no … line` | The config is wrong. The relay stays stopped until you correct it and restart it |
| `is not a Tailscale address` | `listen` and `allow` take only addresses in `100.64.0.0/10` or `fd7a:115c:a1e0::/48` |
| `Permission denied` | The config is not readable for everyone: `sudo chmod 644 /etc/pilotlight/relay.conf` |
| `cannot listen on …` | Tailscale is not up yet, or the address is not this device's. The relay tries again every 5 seconds |
| `refused: not in the allow list` | Add that address as an `allow` line if it is your device |
| `err unknown host` | The host's name in the app and in the config are not the same |
| The answer is `ok`, but the host does not wake | Check the MAC address and the host's Wake-on-LAN settings. Then set `broadcast` to the LAN's own broadcast address and port 9, for example `192.168.1.255:9`. `ip addr` shows the address after `brd` |

## Build it yourself

Instead of step 1. A relay that you install like this does not update itself. You need a computer with this repository and its devcontainer.

### Build the program

On the relay, run `uname -m` and pick the target:

| `uname -m` | Target |
|---|---|
| `x86_64` | `x86_64-unknown-linux-musl` |
| `aarch64` | `aarch64-unknown-linux-musl` |
| `armv7l` | `armv7-unknown-linux-musleabihf` |

In the devcontainer, in the root of the repository, with your target from the table in the first line:

```sh
TARGET=x86_64-unknown-linux-musl
rustup target add $TARGET
cargo zigbuild --release --bin pilotlight-relay --target $TARGET
```

The result is one file with no dependencies. Copy it to the relay with the example config and the service file. Replace `you@relay` with your login:

```sh
scp target/$TARGET/release/pilotlight-relay relay/relay.example.conf relay/pilotlight-relay.service you@relay:
```

If the devcontainer cannot reach the relay, run the `scp` command outside it, in the same folder. Set `TARGET` there again first.

### Install it

On the relay, in the folder with the three files:

```sh
sudo install -m 755 pilotlight-relay /usr/local/bin/
sudo install -d /etc/pilotlight
sudo install -m 644 relay.example.conf /etc/pilotlight/relay.conf
sudo install -m 644 pilotlight-relay.service /etc/systemd/system/
```

The config must stay readable for everyone, because the service runs as its own user without rights.

### Edit the config

```sh
sudo nano /etc/pilotlight/relay.conf
```

The lines are explained above. Remove the example hosts and addresses that you do not use.

### Start it

```sh
sudo systemctl daemon-reload
sudo systemctl enable --now pilotlight-relay
systemctl status pilotlight-relay
```

The status must say `active (running)`, and the log `listening on 100.…`. The relay now also starts when the device starts.

For a new version, build and copy it again, run the first `install` command, then `sudo systemctl restart pilotlight-relay`. Do not run the command for the config again, because it replaces yours.
