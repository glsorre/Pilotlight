# Pilotlight relay

**Wakes your home machines while you are away.**

A wake packet works only inside your home LAN, and Tailscale cannot carry it. So a small always-on device at home, the relay, sends it for you: your Mac asks the relay over Tailscale, and the relay wakes the host.

- It listens only on its Tailscale address.
- It answers only the devices that you list.
- It wakes only the machines in its own config.

You do not need a relay if you wake your hosts only from home.

## What you need

- **An always-on Linux device** with systemd, on the same LAN as your hosts. A Raspberry Pi or a small container is enough. A container must be bridged to the LAN.
- **Tailscale** on it, in the same tailnet as your Mac. Userspace networking mode does not work, because the relay needs the Tailscale address on the device itself.
- **`curl` and `ssh-keygen`** on it. Most systems have both.
- **Wake-on-LAN** turned on in each host.

> **Keep the relay logged in.** By default, Tailscale logs a device out after 180 days. On the [Machines page](https://console.tailscale.com/admin/machines), open the relay's menu and select **Disable key expiry**.

## Set it up

### 1. Install the relay

In a terminal on the relay:

```sh
curl -fsSL https://github.com/glsorre/Pilotlight/releases/latest/download/install.sh | sh -s -- relay
```

It uses `sudo` and asks for:

| Question | Where to find it |
|---|---|
| Your Mac's Tailscale address | The Tailscale menu on the Mac |
| The name of each host | Choose one with no spaces, and use the same name in the app |
| The MAC address of each host | On Linux, `ip link` shows it after `link/ether`. On a Mac, use `networksetup -listallhardwareports`. Take the interface that is on the home LAN |

The relay then runs, and starts with the device. If the device has a firewall, the script shows the command that opens the port, but does not run it.

<details>
<summary>Install without questions</summary>

Give the answers as options. Repeat `--allow` and `--host` for more devices:

```sh
curl -fsSL https://github.com/glsorre/Pilotlight/releases/latest/download/install.sh | sh -s -- relay --allow 100.64.0.2 --host laptop=aa:bb:cc:dd:ee:01
```

</details>

### 2. Connect the app

In Pilotlight on the Mac, open Settings:

1. **Hosts:** add each host, with the same name as in step 1.
2. **LANs:** enter the "Address for the app" that the script showed at the end, such as `100.64.0.1:7777`.
3. Press **Test**. It wakes nothing.
4. Press **Save**.

If your hosts are on several LANs, install a relay on each. In **LANs**, press **Add LAN** and enter its relay, then choose the LAN of each host in **Hosts**.

### 3. Try it

Suspend a host, and connect the Mac to a phone hotspot. When Pilotlight shows the host as asleep or unreachable, press **Wake**.

## Settings

The config is `/etc/pilotlight/relay.conf`. After a change, run `sudo systemctl restart pilotlight-relay`.

| Line | Value |
|---|---|
| `listen` | The relay's Tailscale address and a port: `100.64.0.1:7777`. `tailscale ip -4` shows the address |
| `allow` | The Tailscale address of a Mac that may use the relay. One line for each |
| `host <name>` | The MAC address of a host. One line for each |
| `broadcast` | Optional. Where the wake packet goes, `255.255.255.255:9` by default |

To change the service itself, use `sudo systemctl edit pilotlight-relay`. Updates replace the service file, but keep these changes.

## Updates

The relay updates itself once a day. It installs only releases with Pilotlight's signature, keeps your config, and goes back to the old version if the new one does not stay up. The download comes from GitHub, which sees the device's IP address. Nothing else about you or the device is sent.

| To | Run |
|---|---|
| Update now | `sudo systemctl start pilotlight-update@relay` |
| See what the updates did | `journalctl -u pilotlight-update@relay` |
| Turn automatic updates off | `sudo systemctl disable --now pilotlight-update@relay.timer` |
| Turn them on again | `sudo systemctl enable --now pilotlight-update@relay.timer` |

To install without automatic updates, add `--no-auto-update` to the install command.

## Remove it

```sh
sh /usr/local/lib/pilotlight/install.sh relay --uninstall
```

Your config stays in `/etc/pilotlight`.

## If it does not work

`journalctl -u pilotlight-relay` shows every request and its answer.

| Log or message | What to do |
|---|---|
| `line …`, or `there is no … line` | The config is wrong. Correct that line, then restart the relay |
| `is not a Tailscale address` | Use only addresses in `100.64.0.0/10` or `fd7a:115c:a1e0::/48` for `listen` and `allow` |
| `Permission denied` | Make the config readable for everyone: `sudo chmod 644 /etc/pilotlight/relay.conf` |
| `cannot listen on …` | Check that Tailscale is up, and that the address is this device's. The relay tries again every 5 seconds |
| `refused: not in the allow list` | If it is your device, add its address as an `allow` line |
| `err unknown host` | Use the same name for the host in the app and in the config |
| `ok`, but the host does not wake | Check the MAC address and the host's Wake-on-LAN settings. Then set `broadcast` to your LAN's own broadcast address, for example `192.168.1.255:9`. `ip addr` shows it after `brd` |

## More

- **Installed by hand before?** The install command updates the relay and keeps your config.
- **Prefer to build it?** See [Build the relay and the host agent](../docs/BUILD-SERVICES.md).
