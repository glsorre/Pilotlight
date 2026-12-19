# Set up the host agent

The host agent is a small program on each host. It tells your Mac that the host is awake, and when the host is about to suspend or hibernate. Without it, connection status and wake still work, but a sleeping host shows as "unreachable".

It listens only on the host's Tailscale address, answers only the devices you list, and never acts on anything they send. It changes nothing on the host. It only holds back a suspend for a moment, 2 seconds at most, so that the message gets out.

## What you need

- A Linux host with systemd. macOS hosts are not supported yet.
- Tailscale running on it, in the same tailnet as your Mac. Tailscale's userspace networking mode does not work.
- A computer with this repository and its devcontainer, to build the program. It can be the host itself.

On a connection without Wake-on-LAN, such as most Wi-Fi, the host may drop its network before the message is out. It then shows as "unreachable".

## 1. Build the program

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

## 2. Install it

On the host, in the `host-agent` folder, with your normal account:

```sh
sudo install -m 755 pilotlight-host-agent /usr/local/bin/
sudo install -d /etc/pilotlight
sudo install -m 644 host-agent.example.conf /etc/pilotlight/host-agent.conf
sudo install -m 644 pilotlight-host-agent@.service /etc/systemd/system/
```

## 3. Edit the config

```sh
sudo nano /etc/pilotlight/host-agent.conf
```

| Line | Value |
|---|---|
| `listen` | The host's Tailscale address, from `tailscale ip -4` on the host, and a port: `100.64.0.3:7778` |
| `allow` | Your Mac's Tailscale address, from the Tailscale menu on the Mac. One line for each device |

## 4. Start it

The name after the `@` is the account that the agent runs as. `$USER` is yours, so run this without `sudo -i`:

```sh
sudo systemctl daemon-reload
sudo systemctl enable --now pilotlight-host-agent@$USER
systemctl status pilotlight-host-agent@$USER
```

The status must say `active (running)`, and the log `listening on 100.…`. `systemd-inhibit --list` must show a line with `Pilotlight`, `sleep` and `delay`. The agent now also starts when the host starts.

## 5. Try it from the Mac

The app does not use the agent yet, but the command line does. In the Mac's checkout, with `"agent_port": 7778` added to the host in `pilotlight.json`:

```sh
cargo run --bin pilotlight -- agent laptop
```

It prints `Hello`, then a `Heartbeat` every 5 seconds. Suspend the host: it must print `Sleep`, then `the host goes to sleep`.

## Change or update it

- After a change to the config: `sudo systemctl restart pilotlight-host-agent@$USER`.
- New version: build it as in step 1, run the first `install` command of step 2, then restart. Do not run the command for the config again, because it replaces yours.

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
| The Mac prints `cannot be reached`, and the log shows no connection | A firewall on the host may block the port. With firewalld: `sudo firewall-cmd --permanent --add-port=7778/tcp && sudo firewall-cmd --reload`. With ufw: `sudo ufw allow in on tailscale0 to any port 7778 proto tcp` |
