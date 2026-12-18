# Hardware tests

Results observed on real devices. Use placeholders for hostnames and addresses. Anything not observed is "not tested".

## Connection detection (issue #3)

Command: `pilotlight --config pilotlight.json status`. An example file is in `spike/pilotlight.example.json`. The results below were observed with the older `pilotlight.conf` version.

| Case | Expected | Result on the Mac |
|---|---|---|
| Home, host awake | host `LAN`, home LAN `yes` | as expected, 3 of 3 runs, 0.1 s each, with the direct path already open (18 December 2026). See the note on the first run |
| Home, host asleep, relay on | host `unreachable`, home LAN `yes` | not tested |
| Phone hotspot only | host `Tailscale direct` or `Tailscale relayed`, home LAN `not confirmed` | host `Tailscale direct`, reported by Giuseppe (18 December 2026). Home LAN line not recorded |
| Phone hotspot on Wi-Fi, network cable still on the home LAN | host `LAN` | host `LAN`, reported by Giuseppe (18 December 2026). The host still reached the Mac at its LAN address in under 1 ms |
| Forced DERP | host `Tailscale relayed` | as expected, home LAN `not confirmed`, 14.7 s (18 December 2026) |
| Same LAN, host suspended, no relay configured | host `unreachable`, home LAN `not confirmed` | as expected, 6.1 s (18 December 2026) |
| Another VPN on, Tailscale on | the Tailscale state | not tested |
| Another VPN on, Tailscale off, `outside_address` set | host `other VPN` | not tested |
| Tailscale off, public `outside_address` set | host `internet` | not tested |
| Another network with the same address range | not `LAN`, home LAN `not confirmed` | not tested |

First run on the same LAN, 18 December 2026: `Tailscale relayed`, 3.6 s, after three pongs over DERP. It is not recorded whether the DERP block below was active. The check now looks longer for a direct path before it says "relayed". Not tested yet: the new version after a quiet period.

To force DERP, block Tailscale's UDP port on a Linux host, then undo it:

```sh
for t in iptables ip6tables; do sudo $t -I OUTPUT -p udp --sport 41641 -j DROP; sudo $t -I INPUT -p udp --dport 41641 -j DROP; done
for t in iptables ip6tables; do sudo $t -D OUTPUT -p udp --sport 41641 -j DROP; sudo $t -D INPUT -p udp --dport 41641 -j DROP; done
```

### Run from Linux, 18 December 2026

Tailscale 1.106.6, away from the relay's LAN. Not a substitute for the Mac.

| Case | Result |
|---|---|
| Device on the same LAN, no LAN address configured | `LAN` |
| Two devices on a remote network, reached over public IPv6 | `Tailscale direct` |
| Offline device, public SSH address answers | `internet` |
| Offline device, a local private address answers SSH | `unreachable`: nothing proves it is the host |
| Offline device, no SSH address | `unreachable` |

One run with eight devices took 6.5 s. An offline device needs about that long, because three pings have to time out.

## Sandbox (issue #2)

Command: `spike/sandbox-check/run.sh`.

### On the Mac, 18 December 2026

Ad-hoc signed, on the same LAN as a Linux host. Tailscale is the app in `/Applications`.

| Check | No sandbox | Sandbox |
|---|---|---|
| `tailscale status` | works | works |
| `tailscale ping` | works | works |
| `ssh` with the user's keys and config | works | **fails**: reading `~/.ssh/known_hosts` gives "Operation not permitted" |
| `route -n get` | works | works |
| UDP broadcast | arrived on the host | arrived on the host |
| TCP connection to a tailnet address | works | works |
| Read VS Code's `product.json` | works | works |

Not tested: a build signed for TestFlight. For `ssh` with the app's own key, see below.

The two runs were seconds apart on the same LAN, yet `tailscale ping` used a public IPv6 address in the first and the private IPv4 address in the second. So a configured IPv4 LAN address alone cannot show that the Mac is home.

### On GitHub's runner

GitHub's macOS 15 runner, 18 December 2026, ad-hoc signed. Tailscale and VS Code are not installed there.

| Check | No sandbox | Sandbox |
|---|---|---|
| Run `ssh` | starts, reads `~/.ssh` | starts, but reading `~/.ssh/known_hosts` gives "Operation not permitted" |
| Run `route -n get` | works | works |
| TCP connection out | works | works |
| UDP broadcast | "No route to host" | "No route to host" (says nothing about the sandbox) |
| `tailscale`, VS Code's `product.json` | not tested | not tested |

### SSH with the app's own key

Command: `spike/sandbox-check/own-key.sh <ssh name>`. The sandboxed app creates a key in its own folder and connects with it, without `~/.ssh`.

| Where | Create the key | First connection | Second connection, host key now known |
|---|---|---|---|
| GitHub's macOS 15 runner, to itself | works | works | works |
| The Mac, to itself, 18 December 2026 | works | works | works |
| The Mac, to a Linux host | not tested | not tested | not tested |

The Linux host used in these tests ignores `~/.ssh/authorized_keys`: its SSH server reads only a system file. So the setup steps cannot assume where a host keeps its allowed keys.
