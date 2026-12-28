# Build the relay and the host agent

For Linux, instead of the install command in the guides of the [relay](../relay/README.md) and the [host agent](../host-agent/README.md). For a host that is a Mac, see [Build it yourself](../host-agent/README-macos.md#build-it-yourself).

**What you install like this does not update itself.** To change to the version that does, run the install command later. It keeps your config.

You need a computer with this repository and its devcontainer. For the host agent, it can be the host itself.

## 1. Build

Run `uname -m` on the device, and pick the target:

| `uname -m` | Target | Relay | Host agent |
|---|---|---|---|
| `x86_64` | `x86_64-unknown-linux-musl` | yes | yes |
| `aarch64` | `aarch64-unknown-linux-musl` | yes | yes |
| `armv7l` | `armv7-unknown-linux-musleabihf` | yes | no |

In the devcontainer, in the root of the repository, with your target in the first line:

```sh
TARGET=x86_64-unknown-linux-musl
rustup target add $TARGET
cargo zigbuild --release --target $TARGET --bin pilotlight-relay --bin pilotlight-host-agent
```

Each program is one file with no dependencies.

## 2. Copy

Replace `you@device` with your login. If the devcontainer cannot reach the device, run this outside it, in the same folder, and set `TARGET` there again first.

The relay:

```sh
scp target/$TARGET/release/pilotlight-relay relay/relay.example.conf relay/pilotlight-relay.service you@device:
```

The host agent:

```sh
scp target/$TARGET/release/pilotlight-host-agent host-agent/host-agent.example.conf host-agent/pilotlight-host-agent@.service you@device:
```

## 3. Install

On the device, in the folder with the three files, with your normal account.

The relay:

```sh
sudo install -m 755 pilotlight-relay /usr/local/bin/
sudo install -d /etc/pilotlight
sudo install -m 644 relay.example.conf /etc/pilotlight/relay.conf
sudo install -m 644 pilotlight-relay.service /etc/systemd/system/
sudo nano /etc/pilotlight/relay.conf
```

The host agent:

```sh
sudo install -m 755 pilotlight-host-agent /usr/local/bin/
sudo install -d /etc/pilotlight
sudo install -m 644 host-agent.example.conf /etc/pilotlight/host-agent.conf
sudo install -m 644 pilotlight-host-agent@.service /etc/systemd/system/
sudo nano /etc/pilotlight/host-agent.conf
```

The lines of the config are explained in the guides: [relay](../relay/README.md#settings), [host agent](../host-agent/README.md#settings). Remove the examples that you do not use. The relay's config must stay readable for everyone, because the relay runs as its own user without rights.

## 4. Start

The relay:

```sh
sudo systemctl daemon-reload
sudo systemctl enable --now pilotlight-relay
systemctl status pilotlight-relay
```

The host agent. The name after the `@` is the account that it runs as, so run this without `sudo -i`:

```sh
sudo systemctl daemon-reload
sudo systemctl enable --now pilotlight-host-agent@$USER
systemctl status pilotlight-host-agent@$USER
```

The status must say `active (running)`, and the log `listening on 100.…`. For the host agent, `systemd-inhibit --list` must also show a line with `Pilotlight`, `sleep` and `delay`.

Then go on with the guide: [relay](../relay/README.md#2-connect-the-app), [host agent](../host-agent/README.md#2-open-the-port-in-the-firewall).

## New version

Build and copy it again. Then replace only the program, because the other commands would replace your config, and restart it. The relay:

```sh
sudo install -m 755 pilotlight-relay /usr/local/bin/
sudo systemctl restart pilotlight-relay
```

The host agent:

```sh
sudo install -m 755 pilotlight-host-agent /usr/local/bin/
sudo systemctl restart pilotlight-host-agent@$USER
```
