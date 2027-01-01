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
| Tailscale off, public `outside_address` set | host `internet` | as expected in the app, reported by Giuseppe (19 December 2026) |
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

## The app (issue #4)

First run on the Mac, 19 December 2026, reported by Giuseppe: apart from the Settings problem below, "everything seems to work properly". He confirmed these cases: home LAN, phone hotspot, forced DERP, host suspended and internet. The macOS version and exact timings are not recorded.

| Check | Expected | Result on the Mac |
|---|---|---|
| Each case in the first table above | the same state in the menu bar, the panel and the main window | right state for home LAN, phone hotspot, forced DERP, host suspended and internet (19 December 2026). Not recorded: whether all three places agreed. Other cases not tested |
| Switch from Wi-Fi to a phone hotspot | new state within seconds | "seems to work properly", reported by Giuseppe (19 December 2026). Direct or relayed not recorded |
| Wake the Mac | new state within seconds | as expected (19 December 2026) |
| Forced DERP | `Tailscale relayed` after the first answer | `Tailscale relayed` (19 December 2026). Time not recorded |
| Remove the DERP block while relayed | corrected to the direct state | "seems to work properly", reported by Giuseppe (19 December 2026) |
| Open, then close the main window | Dock icon shows, then goes; the app keeps running | not tested |
| Open Settings from the panel, with the main window closed | the window comes to the front | as expected (19 December 2026), since Settings became a normal window. Before that, it could not be opened |
| Open Settings from the panel, with the main window open | the window comes to the front | not tested |
| Close the main window while Settings is open | Settings stays visible | not tested |
| Leave the app alone for 10 minutes, then change network | new state within seconds | "seems to work properly", reported by Giuseppe (19 December 2026) |
| Save, quit, open again | hosts, relay and primary host are still there | not tested |
| Settings, SSH login test on a Linux host with the key added | "Works", also the second time | the login works (19 December 2026). Second time not recorded |
| Settings, relay test: relay on, relay program stopped, this Mac not allowed | works, then one message for each failure | not tested |
| Open at login | off at first; on opens the app after a login | "seems to work properly", reported by Giuseppe (19 December 2026) |

## Wake (issue #5)

In the app, or with `pilotlight --config pilotlight.json wake <host>`. The command line uses your own SSH setup, the app uses Pilotlight's key. For a Mac host, turn on "This host is a Mac" in Settings (`"is_mac": true` in the file). Before the app's first wake at home, macOS may ask to allow the local network.

| Case | Expected | Result on the Mac |
|---|---|---|
| Home, Linux host suspended, by cable | "This Mac sent the wake packet", then "is up" | wake from home works in the app, reported by Giuseppe (19 December 2026). Sleep state, connection, message and time not recorded |
| Home, Mac host asleep, on Wi-Fi, AC power | the same, and it stays awake | not tested: no Mac host available |
| Home, Mac host asleep, on a cable, with the MAC address of the cable's interface | the same | not tested: no Mac host available |
| Away, relay on, Linux host suspended | "The relay sent the wake packet", then "is up" | wake from away through the relay works, reported by Giuseppe (19 December 2026). Sleep state, connection, message and time not recorded |
| Away, relay on, Mac host asleep | the same, and it stays awake | not tested: no Mac host available |
| Away, relay program stopped | "The relay cannot be reached, and the direct attempt got no answer" after 3 minutes | works, reported by Giuseppe (19 December 2026). Exact message and time not recorded |
| Home, host unplugged | "did not answer within 180 seconds" | works, reported by Giuseppe (19 December 2026). Exact message and time not recorded |
| Mac host asleep, SSH name removed from its settings | "went back to sleep" | not tested: no Mac host available |
| Cancel while waiting | the progress goes away at once, no notification | not tested |
| Result with the main window in front, then with another app in front | no notification, then one | "notifications work", reported by Giuseppe (19 December 2026). Not recorded: whether none showed with the main window in front |
| Local network not allowed for Pilotlight, home, no relay | a message that names the Local Network setting | not tested |

## Relay (issue #6)

Setup steps: `relay/README.md`.

| Case | Expected | Result |
|---|---|---|
| Fresh relay, set up from the written steps alone | the app's relay test works | install completed, reported by Giuseppe (19 December 2026). He needed extra help to set up SSH for the copy step, which the steps did not mention; they now list it. The app's relay test works |
| Wake from away through the new relay version | "The relay sent the wake packet", then "is up" | works, reported by Giuseppe (19 December 2026). Host, sleep state, message and time not recorded |
| Restart the device that the relay runs on | the relay runs again without help | not tested |
| A tailnet device that is not in the allow list | refused, and the log says so | not tested |
| `listen = 0.0.0.0:7777` | the service stays stopped, and the log says why | not tested |

## Host agent on Linux (issue #7)

Setup steps: `host-agent/README.md`. On the Mac, `pilotlight --config pilotlight.json agent <host>` prints each message with its time. On the host, `journalctl -u "pilotlight-host-agent@*"` shows whether the Mac confirmed the notice.

| Case | Expected | Result |
|---|---|---|
| Fresh host, set up from the written steps alone | `Hello`, then a `Heartbeat` every 5 s | works, reported by Giuseppe (19 December 2026), but not from the steps alone: firewalld blocked the port, and the Mac printed "connection refused". The steps now open the port |
| Suspend, wired, Wake-on-LAN on | `Sleep` on the Mac; "going to sleep" without unconfirmed connections in the log | works, reported by Giuseppe (19 December 2026). Exact output, log and time not recorded |
| Hibernate, wired, Wake-on-LAN on | the same | works, reported by Giuseppe (19 December 2026). Exact output, log and time not recorded |
| Suspend, Wi-Fi without Wake-on-LAN | unknown: the network may go down first | not tested |
| Suspend with the Mac away, over Tailscale | `Sleep` on the Mac | not tested |
| Power off | no `Sleep`; the connection is lost | not tested |
| Pull the network cable | "no message in time" after about 12 s | not tested |
| Wake the host, connect again | `Hello` | not tested |
| A tailnet device that is not in the allow list | refused, and the log says so | not tested |

### In the app

Set the host agent port in Settings first. Keep the main window open.

| Case | Expected | Result |
|---|---|---|
| Settings, host agent test | "Works" | not tested |
| Same test, agent stopped on the host | a message that it cannot be reached | not tested |
| Port saved, host awake | "Host agent" with "connected" in the main window | not tested |
| Suspend the host | "Asleep" with the time of the notice, within about 10 s, in all three places | works, reported by Giuseppe (19 December 2026). Exact time and whether all three places agreed not recorded |
| Suspend and wake the host, with the rule that only the agent's hello ends "Asleep" (#8) | "Asleep", then the connection state within about 10 s of the wake | works with a Linux host, woken from the app, reported by Giuseppe (20 December 2026). Exact times not recorded |
| Stop the agent while "Asleep" shows, then wake the host | the connection state, because the agent's port refuses | works with a Linux host, reported by Giuseppe (20 December 2026). The agent was stopped right after the wake, not during the sleep, so it may have said hello first |
| Hibernate the host | the same | not tested |
| Wake the host | the connection state again, and "Host agent: connected" | works, reported by Giuseppe (19 December 2026) |
| Pull the host's network cable | "Unreachable" within about 20 s | works, reported by Giuseppe (19 December 2026). Exact time not recorded |
| Power off the host | "Unreachable" | not tested |
| Host asleep, then sleep and wake the Mac | still "Asleep", with the same time | not tested |
| Mac asleep, then suspend the host, then wake the Mac | "Unreachable" | works, reported by Giuseppe (19 December 2026) |
| Stop the agent, host awake | connection state as before, and the agent line gives the reason | not tested |

## Host agent on macOS (issue #8)

Setup steps: `host-agent/README-macos.md`. The host is a second Mac, on AC power and on Wi-Fi. The client is the Mac with the app, on the home LAN. Waiting for that second Mac (20 December 2026): the steps are in #19. On the Mac, `/Library/Logs/pilotlight-host-agent.log` shows each message from macOS with its time.

CI runs the agent as a LaunchDaemon on GitHub's macOS 15 runner, without Tailscale and without sleep. That is not a substitute for the cases below.

| Case | Expected | Result |
|---|---|---|
| Set up from the written steps alone | `Hello`, then a `Heartbeat` every 5 s | not tested |
| Firewall on, steps followed | the same | not tested |
| Sleep from the Apple menu | `Sleep` on the client; "will sleep" and "going to sleep" without unconfirmed connections in the log | not tested |
| Let the Mac fall asleep by itself | the same | not tested |
| Dark wake: `wake` without an SSH name | the wake says "went back to sleep"; no `Hello`, and no "has powered on" in the log | not tested |
| Full wake: `wake` with an SSH name, so with `caffeinate` | "has powered on" in the log, then `Hello`. No source confirms it | not tested |
| Wake by hand | the same | not tested |
| Wi-Fi off on the Mac | "no message in time" after about 12 s | not tested |
| A tailnet device that is not in the allow list | refused, and the log says so | not tested |
| Restart the Mac | the agent runs again without help | not tested |
| Remote SSH, server installed on the Mac | the same builds as in `~/.vscode-server/cli/servers` | not tested |
| OrbStack running, with a devcontainer | the same builds as in the `vscode` volume | not tested |
| OrbStack stopped | "Is it running?", and heartbeats go on | not tested |
| The app shows this host as "Asleep" | "Asleep", also during a dark wake | not tested |

## Installing and updating the host agent on a Mac (issue #85)

The Mac is the host, and the Linux laptop is the client, so nothing here shows the app with a sleeping Mac host. CI runs `install.sh` under launchd on GitHub's macOS 15 runner, without Tailscale, sleep or firewall. Install and update with a test release: "Test the Mac installer without a release" in `docs/DEVELOPMENT.md`.

| Case | Expected | Result |
|---|---|---|
| `pmset -g systemstate` with the Mac in use | a line "Capabilities are:" with "Graphics" | not tested |
| The same with the Mac in use and the display off | the same | not tested |
| The same in a dark wake | the line without "Graphics" | not tested |
| Install over the agent installed by hand | it runs, the config stays, and the client gets `Hello` | not tested |
| Install on a Mac without a config | it finds the Tailscale address, asks for the other one, and runs | not tested |
| Firewall on, program allowed as the script shows | the client gets `Hello` | not tested |
| Firewall on, after an update, both signed with Developer ID | the client gets `Hello`, and macOS does not ask | not tested |
| Automatic updates on, for a day with some sleep | `/Library/Logs/pilotlight-update.log` shows one look for an update | not tested |
| Uninstall | nothing left but the config | not tested |

## Server builds (issue #9)

On the Mac, `pilotlight --config pilotlight.json vscode <host>` shows the builds that the host agent reports. On the host, `spike/watch-vscode-server.sh` lists them independently.

| Case | Expected | Result |
|---|---|---|
| Remote SSH, the Mac's version installed | "ready", and the same number of builds as in the host's folders | "ready for 1.144.1", 3 builds (20 December 2026), from the Mac, which the command called away. The number was not compared with the host's folders. Later, after an update, the commit of the Mac's VS Code was in the host's folders, reported by Giuseppe (20 December 2026) |
| `pilotlight agent <host>` open during the first connection after a VS Code update | a new `ServerBuilds` message within about 35 s of the install | not tested |
| Dev Containers, normal Docker | "unknown: the agent's account cannot read Docker's volumes" | not tested |
| Dev Containers, rootless Docker or Podman | the same builds as in the `vscode` volume | rootless Podman: "will download for 1.144.1", 1 build (20 December 2026). A devcontainer with that volume showed one build, of 1.151.0, so both fit. Assumes that the devcontainer runs on the same host |
| VS Code Insiders | its builds are found. The folder names are not confirmed on a host yet | not tested |
| Older host agent | "Update the host agent" | not tested |
| App from before this change, new host agent | "Host agent: connected" and "Asleep" work as before | not tested |

### In the app

For the cases with an update: set `update.mode` to `manual` and keep an older VS Code installed. The app looks for updates when it starts, so restart it after changing VS Code.

| Case | Expected | Result |
|---|---|---|
| The sandboxed app starts with an older VS Code, away | the warning shows, so the update check works in the sandbox. No "update check failed" line | works, reported by Giuseppe (20 December 2026) for the test steps as a whole. Exact texts and times not recorded |
| Home, server installed | "Remote SSH: server ready", and no warning | works, reported by Giuseppe (20 December 2026) for the test steps as a whole. Exact texts and times not recorded |
| Home, VS Code updated, not connected yet | "server will download at the next connection" within about 30 s of the update | works, reported by Giuseppe (20 December 2026). Exact time not recorded |
| Then connect with Remote SSH | "server ready" within about 35 s of the install | works, reported by Giuseppe (20 December 2026). Exact time not recorded |
| Away, update pending | one warning in the panel and the main window, with the right host names | works, reported by Giuseppe (20 December 2026) for the test steps as a whole. Exact texts and times not recorded |
| Away, host asleep | the warning says "may need" | works, reported by Giuseppe (20 December 2026). Exact text not recorded |
| Home, all hosts asleep, relay running | no warning | not tested |
| VS Code and Insiders installed | separate lines for each | not tested |
| No VS Code in `/Applications` | "VS Code not found in Applications" | not tested |
| Stop the host agent | "unknown: host agent not reachable" | not tested |

### Reminder

| Case | Expected | Result |
|---|---|---|
| Away, press "Remind me at home" for the first time | macOS asks to allow notifications, then "Reminder set" | works, reported by Giuseppe (20 December 2026) for the test steps as a whole. Exact texts and times not recorded |
| Quit and reopen the app away, then come home | "Reminder set" after the restart, then exactly one notification within about a minute of coming home | works, reported by Giuseppe (20 December 2026) for the test steps as a whole. Exact texts and times not recorded |
| Set it, update VS Code while away, then come home | no notification | works, reported by Giuseppe (20 December 2026) |
| Set it, press Cancel, then come home | no notification | not tested |
| Notifications not allowed | a message to allow them, and no reminder | not tested |

## Vitals (issue #10)

`pilotlight --config pilotlight.json agent <host>` prints the vitals, and the app's main window shows them. Compare while the host is busy with something, such as a build. Small differences are normal.

| Case | Expected | Result |
|---|---|---|
| Linux, CPU with four busy cores of 24 | about four full bars, and usage near 17 %, as in `top` | works, reported by Giuseppe (20 December 2026). Numbers not recorded |
| Linux, load | as in `uptime` | not recorded |
| Linux, memory | as in `free -h`: "Used" is total minus available | works, reported by Giuseppe (20 December 2026) |
| Linux, network, during a download limited to 5 MB/s | about that speed on the default interface | works, reported by Giuseppe (20 December 2026). Exact speed not recorded |
| Linux, network totals | as in `ip -s link` | shown, but not compared |
| Linux, through Tailscale | "Tailscale" counts the same traffic separately | its own values show (20 December 2026), but they were not compared during traffic |
| Linux, GPU under load | usage as in `cat /sys/class/drm/card*/device/gpu_busy_percent` | works, reported by Giuseppe (20 December 2026), with an AMD GPU. Numbers not recorded |
| Linux, temperature under load | CPU and GPU as in `sensors`, and the CPU gets hotter under load | works, reported by Giuseppe (20 December 2026). Numbers not recorded |
| Linux, disk | as in `df -h / ~` | works, reported by Giuseppe (20 December 2026) |
| Linux, uptime | as in `uptime` | works, reported by Giuseppe (20 December 2026) |
| Linux, Claude Code | as many sessions as in `ps`, with the longest time. One more after a start in a terminal, one less after quitting it | works, reported by Giuseppe (20 December 2026) |
| Linux, Claude Code in VS Code and in a container | each session counts once | works, reported by Giuseppe (21 December 2026) |
| Linux, `podman ps` under the agent's service, which makes the home folder read-only | it lists the containers, or "not available" with a reason | it lists the containers, reported by Giuseppe (20 December 2026) |
| Linux, Podman containers | names, images and times as in `podman ps`, and the count of stopped ones as in `podman ps -a` | they show (20 December 2026). Whether names, images, times and the count of stopped ones match is not recorded |
| Linux, Podman not used since the start of the host | "not used since the start of the host", and no `pause.pid` in `/run/user/<id>/libpod/tmp` | not tested |
| Linux, Docker stopped, `docker.socket` active | "not running", and Docker stays stopped | not tested |
| Linux, Docker running, account with access | as in `docker ps` | not tested |
| Linux, Docker running, account without access | "not available: the agent's account has no access to it" | not tested |
| Mac, OrbStack or Docker Desktop running | as in `docker ps` | not tested |
| Mac, OrbStack or Docker Desktop quit | "not running", and it stays closed | not tested |
| Mac, OrbStack or Docker Desktop idle | it still saves energy while a Mac is connected to the agent | not tested |
| Linux, Codex | the same | not tested |
| NVIDIA or Intel GPU | "Not available", and the rest works | not tested |
| Mac, GPU | as in Activity Monitor, Window > GPU History | works, reported by Giuseppe (20 December 2026). Numbers not recorded |
| Mac, temperature | "CPU" and "GPU", or "Chip", with a plausible value | works, reported by Giuseppe (20 December 2026). Which of them showed is not recorded |
| Mac, disk and uptime | close to Disk Utility and `uptime` | works, reported by Giuseppe (20 December 2026) |
| Mac, Claude Code in a terminal | it is found and counted | works, reported by Giuseppe (20 December 2026) |
| Mac, Codex | the same | not tested |
| App from #30, new host agent | the new sections show, without the values of a new kind (temperature, uptime) | works, reported by Giuseppe (20 December 2026) |
| `vitals_every = 1` | new values every second | not tested |
| The Mac runs the agent for itself, with its own address as `listen` and `allow` | it can connect to itself | works, reported by Giuseppe (20 December 2026) |
| Mac, memory | "Used" is close to "Memory Used" in Activity Monitor | works, reported by Giuseppe (20 December 2026). Numbers not recorded |
| Mac, CPU and network | as in Activity Monitor | not tested |
| Suspend the host | vitals disappear, and come back after the wake | works, reported by Giuseppe (20 December 2026), with the app's Wake button |
| Stop the host agent | vitals disappear | not tested |
| Older host agent | "Update the host agent to see vitals", after about 5 s | not tested |
| App from before this change, new host agent | "Host agent: connected", "Asleep" and the server lines work as before | not tested |
| Main window, host with many cores | one bar for each core, all readable | 24 bars, readable (screenshot, 20 December 2026). The host was idle there. Bars under load: see the first case |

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
| The Mac, to a Linux host | works, in the app (19 December 2026) | works, in the app | not recorded |

The Linux host used in these tests ignores `~/.ssh/authorized_keys`: its SSH server reads only a system file. So the setup steps cannot assume where a host keeps its allowed keys.

## NetBird in a sandboxed app (issue #34)

If the sandbox blocks NetBird, stop: another second mesh network has to be chosen. The other cases are then not needed.

### Prepare

1. Install NetBird on the Mac, with the installer from <https://pkgs.netbird.io/macos/arm64>, and on one Linux host. Log in on both with `netbird up`, with the same account.
2. Be at home, and keep a way into the host that does not use Tailscale, such as its keyboard or its LAN address: the next step ends every connection over Tailscale, also VS Code's.
3. On the host run `sudo tailscale down`, and quit Tailscale on the Mac. Both networks use the same address range, and on Linux NetBird's traffic is reported to be blocked while Tailscale runs.
4. `HOST` below is the host's NetBird name or address, and 22 a port that answers on it.

Afterwards: `netbird down` on both, `sudo tailscale up` on the host, and start Tailscale on the Mac.

### Sandbox

Command, on the Mac: `spike/sandbox-check/netbird.sh HOST 22`. Only "host in the JSON" proves that NetBird's service answers: `netbird status` can also succeed without a login. If `--json` fails, the last two checks print nothing: write "not reached".

| Check | No sandbox | Sandbox |
|---|---|---|
| `netbird status --detail` | not tested | not tested |
| `netbird status --json` | not tested | not tested |
| Host in the JSON | not tested | not tested |
| TCP connection to the host's NetBird address | not tested | not tested |

### What NetBird reports

Command: `spike/sandbox-check/netbird-watch.pl example HOST`. It replaces names and addresses, so its output can go below this table. Only the JSON is kept, because the app would read that.

| Case | How | Result |
|---|---|---|
| LAN | both at home | not tested |
| Direct | the Mac on a phone hotspot. If it says `Relayed`, try another network | not tested |
| Relayed | on the Mac `sudo netbird service reconfigure --service-env NB_FORCE_RELAY=true`. Afterwards the same with `false` | not tested |
| Host asleep | at home, two minutes after the host suspended | not tested |

### How long a sleeping host shows as connected

Command: `spike/sandbox-check/netbird-watch.pl watch HOST 22`. Wait until it says "answers", suspend the host, and leave it running until the state is no longer `Connected`, or for 10 minutes. Each "NO ANSWER" line gives the seconds since the last answer, so the last one with `Connected` is the result, to within about 30 seconds.

| Case | Result |
|---|---|
| Home, suspend the host | not tested |
| Phone hotspot, suspend the host | not tested |
| Wake the host: time until "answers" | not tested |

## Tailscale behind the mesh network interface (issue #35)

Nothing visible should change. On the Mac, with the app built from this change:

| Case | Expected | Result |
|---|---|---|
| Home | `LAN` | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Phone hotspot | `Tailscale direct` or `Tailscale relayed` | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Tailscale off, with an SSH address outside Tailscale | `Internet`, or `Other VPN` on a VPN | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Settings, "Test" for the connection and the relay | both work | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Home, host asleep: Wake | "This Mac sent the wake packet", then "is up" | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Phone hotspot, host asleep: Wake | "The relay sent the wake packet", then "is up" | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |

## SSH route for quick actions (issue #11)

### On Linux, without a Mac

`check_ssh` in the devcontainer against real SSH servers on one machine, each with its own host key (OpenSSH 10.0, 20 December 2026). It is the code behind the app's "SSH login" tests. Port 22 was not free to use, so the login that stores the key ran `ssh` itself, with the options of the mesh route and another port.

| Case | Result |
|---|---|
| First login, at the outside address | refused, with the hint to log in over the mesh network first |
| First login, with the options of the mesh route | works, and the key is stored under the host's `id` |
| Same machine, then at the outside address | works |
| Another machine at the address, key of the same type | refused: "Host key verification failed" |
| Another machine at the address, with only a key of another type | refused: "Host key verification failed" |

### On the Mac

Prepare, with the app built from this change:

1. The host needs an SSH name and an SSH address outside Tailscale in Settings, and Pilotlight's public key.
2. Open Pilotlight's main window and select the host. The line below "SSH route" shows the address in use.

| Case | How | Expected | Result |
|---|---|---|---|
| Login on both addresses | Settings, "Test" for "SSH login" first, because only this one accepts a new host key, then for "SSH login outside Tailscale" | both work | tested, reported by Giuseppe (20 December 2026) for the issue as a whole. Result of this case not recorded |
| Home | route on Automatic | the SSH name | tested, reported by Giuseppe (20 December 2026) for the issue as a whole. Result of this case not recorded |
| Phone hotspot | route on Automatic | the SSH name | tested, reported by Giuseppe (20 December 2026) for the issue as a whole. Result of this case not recorded |
| Tailscale off on the Mac | route on Automatic | the outside address and its port | tested, reported by Giuseppe (20 December 2026) for the issue as a whole. Result of this case not recorded |
| Host asleep | route on Automatic | "No address while the host does not answer." | tested, reported by Giuseppe (20 December 2026) for the issue as a whole. Result of this case not recorded |
| Override, network change | choose "Outside Tailscale", then switch to the hotspot and back | the outside address stays, the connection status is as without the override | tested, reported by Giuseppe (20 December 2026) for the issue as a whole. Result of this case not recorded |
| Override, restart | quit and open Pilotlight | the outside address stays, and the panel shows "Back to automatic" | tested, reported by Giuseppe (20 December 2026) for the issue as a whole. Result of this case not recorded |
| Settings open during a change | open Settings, change the route in the main window, then change and save something in Settings | the new route stays | tested, reported by Giuseppe (20 December 2026) for the issue as a whole. Result of this case not recorded |
| Back to automatic | press it in the panel | the line disappears, the main window shows Automatic | tested, reported by Giuseppe (20 December 2026) for the issue as a whole. Result of this case not recorded |
| A different machine | after a login that worked, enter the address of another machine with an SSH server as the outside address. Test "SSH login outside Tailscale" | "Host key verification failed", with the address used | tested, reported by Giuseppe (20 December 2026) for the issue as a whole. Result of this case not recorded |

## Quick actions: containers (issue #39)

### On Linux, without a Mac

The code behind the app, in the devcontainer, against a real SSH server on the same machine (OpenSSH 10.0, 20 December 2026). `docker` and `dockerd` were fake programs, at the place of a rootless Docker. No real Docker or Podman was used.

| Case | Result |
|---|---|
| Docker stopped | "not running", and `docker` was not called |
| List, log, restart, stop | work, each with one call of `docker` |
| Connection ended on the host during a stop | "Result unknown", and `docker stop` was called once |
| Another host key | refused, and `docker` was not called |

### On the Mac

Prepare, with the app built from this change:

1. The host needs an SSH name in Settings, and Pilotlight's public key. The SSH account must be able to use Docker or Podman without `sudo`.
2. On the host, make a container for the test: `docker run -d --name pilotlight-test alpine sh -c 'while true; do date; sleep 1; done'`. For Podman, use `podman` in the same command.
3. Open Pilotlight's main window and select the host.

| Case | How | Expected | Result |
|---|---|---|---|
| List | compare with `docker ps --all` on the host | the same containers and states | tested, reported by Giuseppe (20 December 2026) for the list as a whole. Result of this case not recorded |
| Each section once | keep the host selected for a minute, press Refresh twice, select another host and come back | CPU, memory and the other vitals show once each. The containers show only under "Quick actions", and in the vitals if they could not be read over SSH | in the first build of this change, every section showed twice, reported by Giuseppe (20 December 2026). The fix was tested, reported by Giuseppe (20 December 2026) for the list as a whole. Result of this case not recorded |
| Home, all four actions | Log, Stop, Start and Restart on `pilotlight-test` | Stop and Restart name the container and the host and ask first. Log shows the last 100 lines. The state changes after each action | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Phone hotspot, all four actions | as above | as above | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Cancel | Stop, then Cancel | the container still runs | tested, reported by Giuseppe (20 December 2026) for the list as a whole. Result of this case not recorded |
| Connection lost | press Stop and confirm, then turn the Mac's Wi-Fi off at once. `docker stop` needs about 10 s for this container | "Result unknown" after about 15 s. With Wi-Fi on again, the list shows the real state. `docker events --since 5m --until 0s --filter container=pilotlight-test` on the host shows one stop | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Docker stopped | `sudo systemctl stop docker.service`, leave `docker.socket` running, then Refresh | "Docker: not running", and `systemctl is-active docker.service` still says `inactive` | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Docker stopped after the list | stop Docker as above without Refresh, then press Start | "Docker: not running", and Docker stays stopped | tested, reported by Giuseppe (20 December 2026) for the list as a whole. Result of this case not recorded |
| No access | an SSH account that is not in the `docker` group | "not available: this SSH account has no access to it" | tested, reported by Giuseppe (20 December 2026) for the list as a whole. Result of this case not recorded |
| Podman, container started by Pilotlight | Start, then wait a minute with no other login on the host | it still runs. Without lingering (`loginctl show-user $USER -p Linger`), systemd may stop it when the last login ends | tested, reported by Giuseppe (20 December 2026) for the list as a whole. Result of this case not recorded |
| Host asleep | suspend the host | "Not available while the host does not answer." | tested, reported by Giuseppe (20 December 2026) for the list as a whole. Result of this case not recorded |

A Mac as the host is not tested, see issue #19.

## Quick actions: coding agents (issue #40)

### On Linux, without a Mac

The script that the app sends, run in the devcontainer by `dash` and `bash`, without SSH (20 December 2026). Claude Code 2.1.325 with real sessions. Codex 0.179.0 from npm, with its real shared server, a home folder of its own and a fake model, so without an account.

| Case | Result |
|---|---|
| Claude Code, list | the same states as, and for sessions in a terminal the same names as, `claude agents --json`, for five idle sessions and a busy one |
| Claude Code, no session | `claude agents --json` prints an empty list and starts no background process |
| Claude Code, background session | not tested: a new one needs a person to trust its folder. The stop was tested only with a fake `claude` |
| Codex, three sessions | "waiting for permission", "busy" and "idle", each for the right one |
| Codex, prompts | each reply contains the first prompt. It does not appear in the result |
| Codex, shared server stopped | "its shared server does not run", and no server was started |
| Codex, server killed, its socket left over | "its shared server did not answer", and no server was started |

What Codex 0.179.0 needs: `codex app-server proxy` passes on bytes, and the server speaks WebSocket. Frames that arrive together with the handshake are lost. A pause of 50 ms was enough, the script waits 300 ms, and 2 s in a second try.

### On the Mac

Prepare, with the app built from this change:

1. The host needs an SSH name in Settings, and Pilotlight's public key. Claude Code and Codex must be installed for the SSH account.
2. On the host, in a folder that Claude Code already trusts: `claude --bg --name pilotlight-test "Run the command: touch /tmp/pilotlight-test"`. It should wait for permission.
3. For Codex: `codex app-server daemon start`, then a session that uses this server.
4. Open Pilotlight's main window and select the host.

| Case | How | Expected | Result |
|---|---|---|---|
| Claude Code, states | compare with `claude agents --json` on the host | the same sessions and states | not tested |
| Waiting for permission | look at the session with the id that `claude --bg` printed | "waiting for permission, background" | not tested |
| Stop, then Cancel | on `pilotlight-test` | it asks first, with the session and the host. After Cancel the session still runs | not tested |
| Stop | on `pilotlight-test` | it disappears from the list. `claude attach <id>` on the host shows the conversation | not tested |
| Sessions in a terminal | start `claude` in a terminal on the host, then Refresh | it has no Stop | not tested |
| Codex, states | compare with the sessions in Codex, one of them waiting for an approval | the same states, without Stop | not tested |
| Codex, shared server stopped | `codex app-server daemon stop`, then Refresh | "its shared server does not run", and it stays stopped. The vitals still count the sessions | not tested |
| No prompts | look at every row | no prompt and no output. A background session of Claude Code shows its folder and id, because its name can be the whole prompt. A session in a terminal shows its name, which can be a short label that Claude Code made from the conversation | not tested |
| Phone hotspot | Refresh | as at home | not tested |

A Mac as the host is not tested, see issue #19. Sessions in dev containers come with issue #42.

## Quick actions: project folders and tasks (issue #41)

### On Linux, without a Mac

The code behind the app, in the devcontainer, against a real SSH server on the same machine (OpenSSH 10.0, 20 December 2026), with a home folder of its own, mise 2026.12.14 and a real npm.

| Case | Result |
|---|---|
| List of two projects in `~/code/*` | the tasks of mise, `package.json` and `tasks.json`, each with its command. A mise task that needs an argument says so, without Run |
| mise project without trust | its tasks are shown without Run, and `mise trust --show` still says "untrusted" afterwards |
| mise task with a dependency, then every SSH connection and the server ended | it still runs, and after a new login it shows as running, with its log |
| Stop on it | ended in less than a second, and none of its processes was left |
| npm script, and a `tasks.json` task with exit code 4 | "succeeded" and "failed with exit code 4", with their logs |

After that run, a review changed the scripts. The table was not repeated over SSH. With the changed scripts and the real mise, without SSH:

| Case | Result |
|---|---|
| A trusted project whose `[env]` runs a command while mise reads it | reading the list did not run it |
| A task that depends on a task of the folder above the project | no Run: it is not in this project |
| A task that is a file, after a change in the file | the last run no longer counts as approval: it asks again |

The tests in `core/src/quick_actions/tasks.rs` run the same scripts with real processes. Run once by hand with `bash` as `sh` and without `setsid`, as on a Mac, they passed too. That is no test on a Mac.

What mise 2026.12.14 does: `mise run` trusts the project and the folders above it by itself, and so does every command if `CI` is set. So Pilotlight runs the tasks only if `mise trust --show` reports no "untrusted". `mise tasks ls` runs commands in the templates of a trusted project, except with `MISE_SAFE=1`. Pilotlight needs that, so mise must be 2026.7.12 or newer. `mise tasks ls` does not report that a task has `confirm`: such a task starts, and fails with "there was nobody to ask".

### On the Mac

The Swift code was written without a Mac. The app builds on a Mac, reported by Giuseppe (20 December 2026). Prepare, with the app built from this change:

1. The host needs an SSH name in Settings, and Pilotlight's public key.
2. On the host, make a project: `mkdir -p ~/pilotlight-test/app && cd ~/pilotlight-test/app`, then write this to `mise.toml` and run `mise trust --all`:

   ```toml
   [tasks.build]
   run = "for i in $(seq 180); do echo step $i; sleep 1; done"
   [tasks.dev]
   run = "while true; do date; sleep 1; done"
   ```

3. In Settings, under the host, add the project folder `~/pilotlight-test/*` and save.

| Case | How | Expected | Result |
|---|---|---|---|
| List | select the host, open the project under "Quick actions" | `mise: build` and `mise: dev`, each with its command and "not run yet" | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| First run | Run on `build` | it asks first, and shows the whole command. After Cancel nothing runs | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Away, Mac asleep | on the phone hotspot, Run `build`, then close the Mac's lid for four minutes | after the Mac wakes and the host answers, within about a minute a notification: "mise: build in app on HOST", "succeeded after 3 min" | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Window closed | Run `build`, close the main window | the notification still comes | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| App restarted | Run `build`, quit Pilotlight and open it again | the notification still comes | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Dev server | Run `dev`, then Log, then Stop | it shows as running, the log has the last 100 lines, Stop asks first. `pgrep -f pilotlight/tasks` on the host finds nothing. No notification | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Connection lost | Run `build` and turn the Mac's Wi-Fi off at once, then on again | "Result unknown" or a normal start. The list shows the real state, the task ran at most once, and the notification comes if it runs | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Second run | Run `build` again after it ended | it does not ask | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Changed command | change `build` in `mise.toml`, then Run, once with and once without Refresh | with Refresh, it says that the command has changed, and asks. Without, it refuses and reads the list again | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Two Macs, or a click on an old list | start `dev` on the host's list twice | the second one says that it changed or already runs. `pgrep -fc 'sleep 1'` shows one | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Dev container | `mkdir .devcontainer` in the project, then Refresh | the tasks have no Run, and say why | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Not approved | a project outside the folders in Settings | it does not show | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Wrong folder | add `~/code/**`, then Save | Settings says why not | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Suggestions | Settings, "Look", with a dev container and a Claude Code session in other projects | their folders, each with Add. Nothing is approved before Add and Save | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Host restarted | restart the host while `dev` runs | "ended without a result, for example because the host restarted" | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Last login ends | Run `dev`, with no other login on the host for a minute, then Refresh | it still runs. With `KillUserProcesses=yes` in `logind.conf`, systemd ends it with the login | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |

A Mac as the host is not tested, see issue #19. The tasks of projects with a dev container come with issue #42.

## Quick actions: dev containers (issue #42)

### On Linux, without a Mac

The scripts that the app sends, run by `sh` in the devcontainer, without SSH, with a fake `docker` and `dockerd` at the place of a rootless Docker (20 December 2026). Its `exec` ran the script on the same machine with another home folder. No real Docker or Podman was used, so the `inspect` templates are not tested.

| Case | Result |
|---|---|
| Task of a project with a running dev container | read and run through `docker exec --user vscode`, with the command of the copy in the container. Its last run is in the container's home folder, none on the host |
| The same dev container stopped | only "Start dev container", which called `docker start` and no `exec` |
| No dev container, or Docker stopped | the reason, and nothing runs |
| Claude Code session in a dev container | listed with the others, and Stop goes through `docker exec` |

On the Linux host, with rootless Podman and the dev container of this repository, 20 December 2026. The scripts of the app were run by hand on the host, first from a terminal, then through `ssh localhost`, as the app sends them. Not through the app.

| Case | Result |
|---|---|
| List of the dev containers | the running one of the project, with `remoteUser` `vscode` and the project mounted at `/workspaces/Pilotlight`, and a stopped one of another folder |
| Tasks in the dev container, from a terminal | the five mise tasks of the project, trusted |
| The same through SSH, with Podman cut off from D-Bus | "Permission denied" on the `cgroup.procs` of the container, from `crun`. An SSH login is outside the user's systemd, which manages the cgroup of a rootless container |
| The same through SSH, with the user's D-Bus | the five mise tasks |

Not tested on Linux by hand: a run, a log and a stop of a task in the dev container, and a Claude Code session there. Through the app on the Mac, see below.

### On the Mac

Prepare, with the app built from this change:

1. The host needs an SSH name in Settings, and Pilotlight's public key. The SSH account must be able to use Docker without `sudo`.
2. On the host, make a project with a dev container: `mkdir -p ~/pilotlight-test/web/.devcontainer && cd ~/pilotlight-test/web`. Write this to `.devcontainer/devcontainer.json`:

   ```json
   {
     "image": "mcr.microsoft.com/devcontainers/javascript-node:22",
     "remoteUser": "node",
     "features": { "ghcr.io/anthropics/devcontainer-features/claude-code:1": {} }
   }
   ```

   and this to `package.json`:

   ```json
   { "scripts": { "build": "for i in $(seq 60); do echo step $i; sleep 1; done; whoami; hostname" } }
   ```

3. Open the folder in VS Code on the Mac with Remote SSH, then "Dev Containers: Reopen in Container". In its terminal, start a background session of Claude Code: `claude --bg --name pilotlight-test "Run the command: touch /tmp/pilotlight-test"`.
4. Close VS Code. In Settings, under the host, add the project folder `~/pilotlight-test/*` and save.

| Case | How | Expected | Result |
|---|---|---|---|
| List | select the host, open `~/pilotlight-test/web` under "Tasks" | `npm: build`, with its command | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Where it runs | look at the line of `~/pilotlight-test/web`, then press Run on `build` | the line shows a box and "dev container" with the name of the container, also while folded. The question says "in its dev container" with that name. A session in the container shows the same under its state | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Run in the container | Run `build`, then Log after it ended | the log ends with `node` and the id of the container, not the host's name. `ls ~/.local/state/pilotlight/tasks` on the host does not list it | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Notification | Run `build`, close the main window | "succeeded after 1 min" | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Stop | Run `build`, then Stop | it asks first, then stops. `docker exec <container> pgrep -f pilotlight` finds nothing | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Tools of features | a task that needs a program which a dev container feature puts on the PATH, such as `nvm` or `mise` | it runs. Pilotlight uses `sh -l` in the container, not VS Code's `remoteEnv` or its probe of the user's shell | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Claude Code session | look under "Coding agent sessions" | `pilotlight-test` shows with "dev container" and the container's name, and Stop works as on the host | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Container stopped | `docker stop <container>`, then Refresh | under "Tasks", "its dev container is stopped" with "Start dev container". No task runs on the host | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Start | press "Start dev container", then Refresh | the container runs, and `build` shows again with Run | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| No container | `docker rm -f <container>`, then Refresh | "Pilotlight never creates one", no Run, and `docker ps -a` shows no new container | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Docker stopped | `sudo systemctl stop docker.service`, then Refresh | the same reason, and Docker stays stopped | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Podman | the same with Podman's Dev Containers setting | as with Docker | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |
| Phone hotspot | Run and Log | as at home | works, reported by Giuseppe (20 December 2026) for the issue as a whole. Details of this case not recorded |

Not done: a task that runs in a dev container whose project folder was later removed from Settings does not show, so it cannot be stopped from Pilotlight. A Mac as the host is not tested, see issue #19.

## Quick actions: notebooks (issue #43)

### On Linux, without a Mac

The scripts that the app sends, run by `sh` in the devcontainer, without SSH, 20 December 2026. With JupyterLab 4.7.0 and Jupyter Server 2.21.3 in a project's `.venv`, installed with `uv`:

| Case | Result |
|---|---|
| List | the project with `~/code/real/.venv/bin/jupyter lab --no-browser` and Start |
| Start | "running on port 8888" within a second |
| Log | Jupyter's lines, with each URL as `token=…`. The token, 48 characters, was in neither the list nor the log, nor in any file of `~/.local/state/pilotlight` |
| Stop | "stopped", and the server's runtime file was gone |

The tests in `core/src/quick_actions/notebooks.rs` run the same scripts with a fake Jupyter: also servers that Pilotlight did not start, a kernel whose number is in a runtime file that was left, a project with a dev container, a `.venv` removed while its server runs, and actions that are not on the list. On a SIGTERM, the real JupyterLab ended at once and removed its runtime file.

### On the Mac

Prepare, with the app built from this change:

1. The host needs an SSH name in Settings, and Pilotlight's public key.
2. On the host: `mkdir -p ~/pilotlight-test/nb && cd ~/pilotlight-test/nb && python3 -m venv .venv && .venv/bin/pip install jupyterlab`.
3. In Settings, under the host, add the project folder `~/pilotlight-test/*` and save.

| Case | How | Expected | Result |
|---|---|---|---|
| List | select the host, look under "Notebooks" | `~/pilotlight-test/nb` with "not running", its command, and Start | not tested |
| Start | press Start, then Refresh | "running on port 8888, for …". `ss -ltnp \| grep 8888` on the host shows it on `127.0.0.1` only | not tested |
| Token | press Log | the URLs end with `token=…`. Compare with `jupyter server list` on the host: its token is nowhere in the app | not tested |
| Mac sleeps | sleep the Mac for a minute, wake it, Refresh | still running | not tested |
| Stop | press Stop | it asks first, then "stopped". `jupyter server list` shows no server | not tested |
| Not by Pilotlight | on the host: `cd /tmp && ~/pilotlight-test/nb/.venv/bin/jupyter lab --no-browser &`, then Refresh | a row for `/tmp`, "running on port …", with Stop and no Log. Stop asks, then the server ends | not tested |
| Same project, not by Pilotlight | the same in `~/pilotlight-test/nb`, then Refresh | its row says "not started by Pilotlight", with Stop instead of Start | not tested |
| Dev container | `mkdir ~/pilotlight-test/nb/.devcontainer`, then Refresh | no Start, and the reason. Remove the folder afterwards | not tested |
| Phone hotspot | Start, Log and Stop | as at home | not tested |

Not done: Jupyter in a dev container. A Mac as the host is not tested, see issue #19.

## Quick actions: dev servers (issue #58)

### On Linux, without a Mac

The list script that the app sends, run by `sh` in the devcontainer, without SSH, 21 December 2026:

| Case | Result |
|---|---|
| Node server on `0.0.0.0`, started with `node web.js --token SECRET` | one server, "web", with its port and "network". `SECRET` was not in the output |
| This repository, open in VS Code | 6 processes of Claude Code listened on `localhost`, all with the path of their program, by which the app leaves them out |

The tests in `core/src/quick_actions/dev_servers.rs` run the same scripts with real processes: also Stop, a server that ignores it, a task with its port, and a dev container with a fake Docker.

### On the Mac

With the app built from this change and a Linux host. In Settings, add the project folder of each case.

All cases work, reported by Giuseppe (21 December 2026).

| Case | How | Expected | Result |
|---|---|---|---|
| VS Code terminal | start a dev server in a terminal of VS Code, close VS Code, look under "Dev servers" | its short name, port and time | works, reported by Giuseppe (21 December 2026) |
| Coding agent | let Claude Code start a dev server in a project | a row for the server, none for Claude Code or VS Code | works, reported by Giuseppe (21 December 2026) |
| Dev container | start one in a running dev container | a row with "dev container …" | works, reported by Giuseppe (21 December 2026) |
| Stop | press Stop, on the host and in the dev container | it asks first, then the row goes. `ss -ltn` no longer shows the port | works, reported by Giuseppe (21 December 2026) |
| Watcher | stop a server that `nodemon` runs | the server ends or, if the port is used again, a message names the port | works, reported by Giuseppe (21 December 2026) |
| Task | run a dev server from "Tasks" | its row there says "on port …", and "Dev servers" does not have it | works, reported by Giuseppe (21 December 2026) |
| Notebook | run Jupyter in a project | only under "Notebooks", also with an open notebook | works, reported by Giuseppe (21 December 2026) |

A Mac as the host is not tested, see issue #19.

## Host page: the new layout

On the Mac, in the main window. The layout was written without a Mac.

| Case | How | Expected | Result |
|---|---|---|---|
| Order | select a host | status, vitals, quick actions, SSH route | tested, reported by Giuseppe (20 December 2026) for the list as a whole. Result of this case not recorded |
| Vitals | compare with the values of `pilotlight agent <host>` | one row for each section. CPU, memory, GPU and disk have a meter, and the meters line up at the right edge | tested, reported by Giuseppe (20 December 2026) for the list as a whole. Result of this case not recorded |
| Details | click "CPU" and "Network" | cores, load and totals open below the row, and close again | tested, reported by Giuseppe (20 December 2026) for the list as a whole. Result of this case not recorded |
| Almost full | a host with a disk at 90 % or more | orange meter and a warning sign | tested, reported by Giuseppe (20 December 2026) for the list as a whole. Result of this case not recorded |
| Containers | a host with more than three stopped containers and a running one | the running ones show, the others are behind "… not running" | tested, reported by Giuseppe (20 December 2026) for the list as a whole. Result of this case not recorded |
| Buttons | hold the pointer over Start, Stop and Restart | the name of the action and the container | tested, reported by Giuseppe (20 December 2026) for the list as a whole. Result of this case not recorded |
| Asleep | suspend the host | "Wake" is the one prominent button | tested, reported by Giuseppe (20 December 2026) for the list as a whole. Result of this case not recorded |
| Small window | the smallest size of the window, in light and dark | no text is cut off or overlaps | tested, reported by Giuseppe (20 December 2026) for the list as a whole. Result of this case not recorded |
| VoiceOver | move through the page | each vitals row is read with its value, each button with its container | tested, reported by Giuseppe (20 December 2026) for the list as a whole. Result of this case not recorded |

## Host page: tabs

"works on the mac", reported by Giuseppe (21 December 2026) for the feature as a whole. The single cases were not recorded, so the rows below stay as they are.

On the Mac, in the main window. The layout was written without a Mac.

| Case | How | Expected | Result |
|---|---|---|---|
| Tabs | click each tab, then ⌘1 to ⌘5 | Overview, Containers, Agents, Projects and Vitals. The number is how many run. After a restart of the app, the last tab opens | not tested |
| Marks | an unhealthy container, and a coding agent that waits | red on Containers, orange on Agents | not tested |
| Buttons | look at the rows of each tab | Start, Stop or Run with a label, Log and Terminal as icons in one column, the others behind "…" | not tested |
| Groups | unfold a stack, go to another tab and back | it is still unfolded | not tested |
| Vitals | click the vitals on Overview | the Vitals tab opens, with all values of `pilotlight agent <host>` | not tested |
| Almost full | a host with a disk at 90 % or more | orange on Overview too | not tested |
| Small window | the smallest size of the window, in light and dark | the tabs lose their symbols, the vitals are below the quick actions, and no text is cut off or overlaps | not tested |
| No SSH | a host without an SSH address in Settings | no tabs: the state and the vitals | not tested |
| VoiceOver | move through the page | each tab says its name, what runs and whether it is selected; each button names its item | not tested |

## The menu-bar panel: what needs you, and "Continue"

On the Mac, with a Linux host. #102, step 3. The layout was written without a Mac.

| Case | How | Expected | Result |
|---|---|---|---|
| A coding agent waits | let one wait on the host, and one in a dev container | a row for each at the top, with the agent, its folder and its dev container | not tested |
| Permission | a request of opencode | Approve and Deny. Approve asks first, below the row | not tested |
| Failed task | let a task fail, run it again. Look at another one after 24 hours | a row with Log, and Run behind "…". It leaves after the new run, and after 24 hours | not tested |
| Container in trouble | an unhealthy container that was never used in the app | a row with Log. It leaves when it recovers or stops | not tested |
| Many | five items that need the user | three rows, then "2 more need you", which opens the overview | not tested |
| Build | run a build, then a dev server | the build has a row until it ends. The server is only counted in "Running" | not tested |
| Continue | use something of a project with a dev container, then open it in the editor and in a terminal | both open. The row has the name of the project | not tested |
| Continue, made again | rebuild that dev container | the same row, and both still open | not tested |
| Continue, stopped | stop that dev container | Start, and Log behind "…" | not tested |
| Editor and terminal off | turn off one in Settings, then both | only the other one. With both off, no row | not tested |
| A click on a row | rows of each kind, with the main window closed and open | the main window at that host, on the tab that lists the item | not tested |
| One question or log | open a log on one host, then ask a question on another | the log closes | not tested |
| Two hosts | two busy hosts, on the screen of a MacBook | two columns. It fits on the screen, or the hosts scroll below the three commands | not tested |
| One host | one host | as wide as before | not tested |
| Old pins | start this version with settings that have pins | the settings load, and nothing shows about pins | not tested |
| VoiceOver | move through the panel | each row says its type, its name and its state, each button its item | not tested |

## Host page: the overview by project

On the Mac, with a Linux host. #102, steps 1 and 2. The layout and the symbols were chosen without a Mac.

| Case | How | Expected | Result |
|---|---|---|---|
| One project | a dev container, a coding agent in a worktree, a task in a subfolder and a Compose stack of one repository | all in one project. The row of the coding agent names the worktree | not tested |
| Not approved | a coding agent in a repository that is not in Settings | it shows as a project, and none of its tasks can run | not tested |
| Order | with several projects, let a coding agent of a lower one wait | its project moves to the top. Nothing else moves while the overview is open, also after an action | not tested |
| Failed task | let a task fail, then run it again | first in its project with a red badge, until it runs again or 24 hours have passed | not tested |
| Compose stack | a stack with a stopped container | one line, such as "2 of 3 running". A click shows its containers | not tested |
| Last used | stop a task that was started from the app | it stays in its project, after what runs | not tested |
| Other | a container without Compose and without a dev container | in "Other", at the end | not tested |
| New user | a host without project folders | a line about them at the end, with a button to Settings | not tested |
| Nothing | a host where nothing runs, never used in the app | "Nothing is running on this host." | not tested |
| Icons | look at each type of item, in light and dark | each has its icon, with the state as a badge. The symbols fit | not tested |
| Claude Code moves | `cwd` in `claude agents --json` after `/cd`, and for a background session that moved to a worktree | known if it follows the session | not tested |
| Compose label | `docker ps` and `podman ps` for a stack started in a folder behind a link, and one with a dev container | the label with its folder | not tested |
| Other coding agents | Codex, opencode and Grok Build in a subfolder and in their own worktrees | in the project of the main repository | not tested |
| Worktree in VS Code | the label `devcontainer.local_folder` of a worktree, and of a repository cloned in a volume | the worktree. For the volume it is not known | not tested |
| Mac as the host | the sources of mounts with Docker Desktop and OrbStack | folders of the Mac | not tested |

## Host page: the branch and changes of each checkout

On the Mac, with the overview open. #114. Compare each line with `git status -sb` and `git diff --shortstat HEAD` in that folder on the host. `git diff` leaves out new files, and the line counts them. The layout was chosen without a Mac.

### Without a Mac

`cargo test` runs the script that the app sends, in a local `sh`, with real repositories, also with configs that try to run a program. On 1 January 2027 it passed on Linux with `bash`, `gawk` and Git 2.98.0. In the devcontainer image, with `dash`, `mawk` and Git 2.56.1, the same tests passed, except the one with a fake Mac without the command line tools: that image has a second Git, so the test is skipped there.

### On the Mac

| Case | How | Expected | Linux host | Mac host |
|---|---|---|---|---|
| Clean | a checkout without changes, in step with its upstream | the branch and "no changes" | not tested | not tested |
| Changed | change, stage, add, delete and rename files | the same files and line counts as Git itself. A click shows them, and a second one hides them | not tested | not tested |
| To push and to pull | commit on the host, and push from elsewhere, then `git fetch` on the host | "1 to push, 1 to pull" only after the fetch. The tooltip says "as of the last fetch" | not tested | not tested |
| Worktree | a coding agent in a linked worktree, and a container of the main checkout | each row shows the branch of its own checkout, and that of the agent names the worktree | not tested | not tested |
| No upstream | a new branch | "no upstream" | not tested | not tested |
| Detached HEAD | `git checkout --detach` | the short commit | not tested | not tested |
| Conflict | a merge with a conflict | an orange mark on the line, and "1 conflict" in it. The project does not move, and the menu-bar panel does not change | not tested | not tested |
| Many | 62 changed files | 50, then "and 12 more" | not tested | not tested |
| Dev container | a repository used in a dev container | the same as Git on the host says | not tested | not tested |
| Worktree of a dev container | a worktree made inside the dev container, with something running in it | its branch, and "made in a dev container" | not tested | not tested |
| Other user | a repository that root owns | its branch, and "it belongs to another user". `git config --global --get-all safe.directory` on the host did not change | not tested | not tested |
| Git LFS | change a file that Git LFS tracks | the branch, and "a changed file uses a filter" | not tested | not tested |
| Very large | a repository where `git status` takes more than 2 s | the projects and their rows show as fast as without it. Then its branch and "too large to check". It is tried again only after Refresh, or when the overview opens again | not tested | not tested |
| No command line tools | a Mac without them, and without Homebrew's Git | "Git not found on this host", and no install dialog opens | does not apply | not tested |
| Overview | open it, with items in several projects | the branch and changes below the text of each row. A Compose stack shows them once, on its own line | not tested | not tested |
| Containers, Agents and Projects tabs | open each, with items in several projects | the same below each agent and container. A project or Compose stack shows them once, on its own line, if all in it is in one checkout. Each dev container has its own. A container inside another shows none | not tested | not tested |
| Only where it shows | open the Vitals tab, then put the window behind others, and look at the logins with `journalctl -f` | one login less for each read than with another tab open. None while the window is behind | not tested | not tested |
| Opened from the panel | open the panel, wait until it shows the host, then "Open Pilotlight" | the lines show within seconds, without Refresh | not tested | not tested |
| Nothing written | `stat .git/index` before and after a minute with the overview open | the same time | not tested | not tested |
| Look | light and dark, a narrow window, a long branch name | the branch is a badge in the column of the names. The number of files and the commits to push stand out, and "no changes" does not. The bar is green for new lines and red for removed ones. Without room, the rest goes below the branch, and a long branch or path is cut in the middle | not tested | not tested |
| Containers inside a container | one in a dev container with changes, then open its changed files | the line from the mark of the outer container goes past the changes to the first inner one, without a gap | not tested | not tested |
| Another tab | open Agents, then Containers, then Agents again | the rows of Agents show their changes at once | not tested | not tested |
| VoiceOver | move over a line with a conflict, then open it | it says the line with the number of conflicts, and whether the files show | not tested | not tested |

## Host page: keeps its content while a host is checked again

"works on the mac", reported by Giuseppe (21 December 2026) for the change as a whole. The single cases were not recorded, so the rows below stay as they are.

On the Mac, with the main window open on a host with a host agent, SSH and containers.

| Case | How | Expected | Result |
|---|---|---|---|
| Small network change | `tailscale down`, then `tailscale up` within 2 s; or switch between two Wi-Fi networks at home | the page stays: only the line below the state says "Checking again…" and the buttons of the quick actions are off for a moment. The graphs go on | not tested |
| Host gone | Wi-Fi off on the Mac, and no other network | at most 10 s later the vitals and quick actions are gone, and the state is not the old one | not tested |
| Host asleep | put the host to sleep | "Asleep" as before, without old vitals | not tested |
| Mac wakes | let the Mac sleep for 10 minutes, wake it at another place | the old state shows with "Checking again…" for at most 10 s, then the right one. The graphs start again | not tested |
| Agent restarts | restart the host agent | the vitals stay, or are back within seconds | not tested |
| Other machine | in Settings, change the Tailscale name of the host | nothing of the old machine stays on the page | not tested |

## Quick actions: read again while open (issue #54)

On the Mac, with the app built from this change and a Linux host with an SSH name in Settings and a container. To see each read, on the host: `journalctl -f -u ssh -u sshd | grep Accepted`.

| Case | How | Expected | Result |
|---|---|---|---|
| Panel | open the panel, then on the host: `docker stop <container>` | the panel shows it stopped within about 15 s, without a spinner | not tested |
| Window | select the host in the main window, keep it in front, `docker start <container>` on the host | it shows running within about 15 s | not tested |
| Closed | close the panel, and put the main window behind another app or close it, for a minute | no new `Accepted` line on the host | not tested |
| After an action | in the panel, stop a container from the app | one read after the action, then the next about 15 s later, not at once | not tested |
| Question | press Stop on a container, leave the question open for 30 s | no new `Accepted` line, and the list does not change under the question | works, reported by Giuseppe (20 December 2026) |
| Host lost | with the panel open, pull the host's network cable | the last list stays, and "Read at" stops changing. When the host shows as unreachable, the list goes away as before | not tested |

## Spike: terminal and VS Code in containers (issue #56)

On the Mac, with `spike/sandbox-check/launch.sh`: a sandboxed, locally signed app, not Pilotlight itself. Not a build signed for TestFlight.

| Case | How | Expected | Result |
|---|---|---|---|
| Default terminal | `launch.sh default` | the path of the app for `ssh://` links | not tested |
| Terminal.app, `.command` file | `launch.sh terminal <id> <user>@<address> '<tool> exec -it <container> sh'` | a Terminal window with a shell in the container | fails: "pilotlight-test.command is damaged and cannot be opened", reported by Giuseppe (21 December 2026). The quarantine flag was not recorded |
| Quarantine | the `quarantine` line of the `terminal` and `terminal-file` steps | whether the sandboxed app can clear the flag | not tested |
| Terminal.app, `.terminal` file | `launch.sh terminal-file <id> <user>@<address> '<command>'` | a Terminal window with a shell in the container | fails, reported by Giuseppe (21 December 2026). What it showed was not recorded |
| Terminal.app, user script | `launch.sh terminal-script <id> <user>@<address> '<command>'` | maybe a question whether the app may control Terminal, then a Terminal window with a shell in the container | works: a Terminal window with a shell in the container, reported by Giuseppe (21 December 2026). The first try failed only because the host id was wrong. Whether macOS asked to control Terminal was not recorded |
| iTerm2, user script | `launch.sh iterm-script <id> <user>@<address> '<command>'` | maybe a question whether the app may control iTerm2, then an iTerm2 window with a shell in the container | works: an iTerm2 window with a shell in the container, reported by Giuseppe (21 December 2026). Whether macOS asked to control iTerm2, and whether an extra window opened, was not recorded |
| Ghostty | `launch.sh ghostty <id> <user>@<address> '<command>'`, plain and dev container | a Ghostty window with a shell in the container, as the right user and in the right folder | not tested |
| VS Code, alias | `launch.sh url 'vscode://vscode-remote/ssh-remote+<alias>/<folder>'` | VS Code opens the folder on the host | works with the alias, reported by Giuseppe (21 December 2026) |
| VS Code, hex `hostName` | the same with `ssh-remote+<hex of {"hostName":"<user>@<address>"}>` | the same, without an alias | works, reported by Giuseppe (21 December 2026) |
| VS Code, dev container | the link from `storage.json`, as `vscode://vscode-remote/dev-container+<hex>@ssh-remote+<alias>/<path>` | VS Code opens the dev container | works with the alias, reported by Giuseppe (21 December 2026). The decoded JSON was not recorded |
| VS Code, dev container, hex `hostName` | the link VS Code saved in `storage.json`, with `ssh-remote+<hex of {"hostName":"<host>","user":"<user>"}>` | VS Code opens the dev container | first try failed: it had `"hostName":"<user>@<host>"` only after the `@`, and the error was not recorded. With `hostName` and `user` as separate keys: "seems to work", reported by Giuseppe (21 December 2026) |

The JSON in a dev container link, as VS Code saved it for a dev container on a Linux host with rootless Podman. Decoded from hex, with placeholders:

```json
{"hostPath":"<folder on the host>","localDocker":false,
 "settings":{"host":"unix:///run/user/<uid>/podman/podman.sock"},
 "configFile":{"$mid":1,"path":"<folder on the host>/.devcontainer/devcontainer.json","scheme":"vscode-fileHost"}}
```

After the `@`: `ssh-remote+<hex of {"hostName":"<host>","user":"<user>"}>`, or `ssh-remote+<alias>`. Then the folder in the container, here `/workspaces/<name>`. `storage.json` is in `~/Library/Application Support/Code/User/globalStorage/`, and there `+` is written `%2B`.

## Quick actions: terminal and VS Code in containers (issue #56)

On the Mac, with the app built from this change, a Linux host with rootless Podman or Docker, a running plain container and a running dev container. To change the default terminal app: in iTerm2, the menu iTerm2 > Make iTerm2 Default Term, and back with Make Terminal Default Term.

| Case | How | Expected | Result |
|---|---|---|---|
| Buttons | look at the rows | a running container has Terminal; a running dev container also has Open in VS Code; a stopped one has neither | not tested |
| First time | click Terminal on a plain container | a Save panel in the Application Scripts folder of Pilotlight, with the name `open-in-terminal.sh`. After Save, the terminal opens | works: after the script changed, the Save panel appeared once and then the terminal opened, reported by Giuseppe (21 December 2026) |
| Saved script runs | the same | the script that Pilotlight saved runs, although the sandbox wrote it. If it is quarantined and refused, the message says so | works: the script that Pilotlight saved runs, reported by Giuseppe (21 December 2026) |
| Cancel | delete the script, click Terminal, then Cancel | nothing opens, and no message | not tested |
| Other folder | save the script somewhere else | a message: it must be saved in that folder | not tested |
| Plain container | Terminal | a shell in the container, as its default user | not tested |
| Dev container | Terminal | the login shell of `remoteUser`, in the workspace folder | not tested |
| Terminal.app | as default terminal app | a Terminal window | not tested |
| iTerm2 | as default terminal app | an iTerm2 window, and no second empty one | not tested |
| Not supported | another app as default for `ssh://`, such as Ghostty | a message that names it, and the apps that work | not tested |
| Stopped meanwhile | stop the container on the host, then at once click Terminal | "… no longer runs." | not tested |
| Long command | Terminal, with the build of `3621570` | a shell in the container | the ssh command hangs, reported by Giuseppe (21 December 2026). Likely cause: the terminal types the command, several KB, and macOS takes at most 1024 characters on a typed line until the shell has started. Since `642d595` the script writes the command to a file and the terminal types only `/bin/sh <file>`: works, a shell opens in the container, reported by Giuseppe (21 December 2026) |
| Exit | `exit` in the shell | the connection ends; the window keeps the shell of the Mac | not tested |
| VS Code, mesh | Open in VS Code | VS Code opens the dev container, with no alias in `~/.ssh/config` and without `settings.host` in the link | "works properly", reported by Giuseppe (21 December 2026) |
| VS Code, outside | with the SSH route on Outside, Open in VS Code | VS Code connects to the outside address and port | not tested |
| Panel | the same from "Continue" in the menu-bar panel, for a dev container | the same | not tested |

### Settings: terminal app and editor

On the Mac, with the app built from the change that added them. Each new app needs to be installed for its row. The script changed, so the first Terminal asks to save it again.

| Case | How | Expected | Result |
|---|---|---|---|
| Lists | Settings > General > Containers | Terminal app: "System default (<app>)", the installed ones of Terminal, iTerm2, Ghostty, WezTerm, kitty and Alacritty, and Off. Editor: the installed ones of VS Code and Cursor, and Off. VS Code is chosen at first | "settings show the apps", reported by Giuseppe (21 December 2026). Which apps, and the first choice of Editor, were not recorded |
| Off | Terminal app and Editor on Off, Save | the buttons go from the panel and the main window. Under Terminal app, the path of the saved script | the buttons go from the panel and the main window, reported by Giuseppe (21 December 2026). The path under Terminal app was not recorded |
| Removed | choose an app, then remove it from /Applications | Settings shows it as "(not installed)". The button says it is not installed, and opens no other app | not tested |
| Ghostty | Terminal app: Ghostty, 1.3 or later | a Ghostty window with a shell in the container, which stays after `exit` | not tested |
| Ghostty, old | Ghostty before 1.3 | "Ghostty 1.3 or later is needed." | not tested |
| WezTerm | Terminal app: WezTerm, running and not running | a WezTerm window with a shell in the container | not tested |
| kitty | Terminal app: kitty, running and not running | a kitty window with a shell in the container | not tested |
| Alacritty | Terminal app: Alacritty, running and not running | an Alacritty window with a shell in the container | not tested |
| Cursor | Editor: Cursor, Open in Cursor on a dev container | Cursor opens the dev container over SSH | not tested |

## Quick actions: containers by Compose stack (issue #61)

"works on the host", reported by Giuseppe (21 December 2026) for the feature as a whole. The container tool, its version and the single cases were not recorded, so the rows below stay as they are. The same for folding a whole stack, on the Mac: "works on the mac" (21 December 2026).

With the app built from this change, and a Linux host with Docker or rootless Podman. A test stack, in an empty folder on the host: `printf 'services:\n  a:\n    image: alpine\n    command: sleep 600\n  b:\n    image: alpine\n    command: sleep 600\n' > compose.yaml`, then `docker compose -p pilotlight-test up -d` or `podman-compose -p pilotlight-test up -d`. To remove it: the same with `down`.

| Case | How | Expected | Result |
|---|---|---|---|
| Docker Compose | start the test stack | a group `pilotlight-test` with two containers, each with its own buttons | not tested |
| podman-compose, Podman before 5 | the same with Podman 3 or 4 | the same, and the list does not fail | not tested |
| podman-compose, Podman 5 or later | the same | the same | not tested |
| Without a stack | also run a plain container | it is above the groups, in no group | not tested |
| Partly stopped | Stop on one of the two | the group stays among the running ones and says "1 of 2 running" | not tested |
| Folded | look at the section, then click the line of the stack twice | at first one line for each stack and for "Dev containers", such as "2 of 2 running", with no containers below. The first click shows all its containers, the second hides them | not tested |
| Unhealthy | add `healthcheck: {test: "false", interval: 2s, retries: 1}` to `a`, `up -d`, wait 10 s, refresh | folded, the line has a red mark. Unfolded, the mark is on the container | not tested |
| Other sections | fold a project in Tasks with a running task | the running task still shows below it | not tested |
| Order | make one container again: `up -d --force-recreate a` | the groups keep their places | not tested |
| Dev container in a stack | open a dev container that uses `dockerComposeFile` | it is in the group of its stack, with Terminal and Open in VS Code, and not under "Dev containers" | not tested |
| Made again | use a container of the stack from the app, stop it, then make it again without starting it | the overview still shows it as used last, with its full name | not tested |

## Installing and updating the relay and the host agent (issue #65)

CI runs `scripts/check-install.sh` with systemd on Ubuntu, a stand-in for Tailscale and a folder instead of GitHub. The rows below need real devices and a published release. Commands are in `relay/README.md` and `host-agent/README.md`.

| Case | How | Expected | Result |
|---|---|---|---|
| Relay, installed by hand before | run the install command on the relay | it keeps the config, and **Test** in the app's settings works | works, reported by Giuseppe (22 December 2026), with `services-v0.1.0`. The update timer is active |
| Relay, new | the same on a device without a config | it asks, then runs. A wake from away works | not tested |
| Host agent, installed by hand before | run the install command on a Linux host | it keeps the config and the account, and the app shows "connected" | works, reported by Giuseppe (22 December 2026), with `services-v0.1.0`. The update timer is active |
| SELinux | the same on Fedora | the service and `sudo systemctl start pilotlight-update@host-agent` work, with no denials in `sudo ausearch -m avc -ts recent` | not tested |
| aarch64 and armv7 | the install command on such a device | it runs | not tested |
| Update | publish a second release, then wait a day | `--version` shows it, and the app connects again without help | not tested |
| Update after sleep | suspend the host over midnight, then wake it | the update runs, even if the network comes up late | not tested |

## The editor in Settings chooses the server status, and Cursor

The editor in Settings now also chooses which servers the app shows. It is in its own section, Settings > General > Editor, with VS Code, VS Code Insiders and Cursor. Cursor's folders and update endpoint come from its forum and its release files, not from a host: nothing below has been seen on real hardware yet.

On the Mac, with the app built from this change, and a host with the host agent built from it too. For the cases with an update: set `update.mode` to `manual` in the editor and keep an older version installed.

This changes two rows of the VS Code update timing tests: with VS Code and Insiders installed, only the chosen one shows, unless the editor is Off. Without the chosen editor, the line says "<editor>: not installed".

| Case | How | Expected | Result |
|---|---|---|---|
| Default | no editor saved in Settings, only Insiders installed | the picker shows VS Code Insiders, and the host page shows its server lines, without "VS Code Insiders, " in front | not tested |
| Chosen | Editor: VS Code, with VS Code and Insiders installed | only VS Code's lines, and only VS Code's update warning | not tested |
| Off | Editor: Off | a line for each installed editor, with its name in front, and no Open button | not tested |
| Not installed | choose Cursor, then remove it | "Cursor: not installed", and no line of another editor | not tested |
| Grok Build | Cursor installed as `Grok Build.app`, or outside /Applications | Cursor is found | not tested |
| Cursor, Remote SSH | connect to the host with Cursor's Remote SSH, then look at the host page | "Remote SSH: server ready", and no Dev Containers line. Note the folders with `ls ~/.cursor-server ~/.cursor-server/bin` on the host | not tested |
| Cursor, updated | home, update Cursor, before connecting | "server will download at the next connection" | not tested |
| Cursor, away | away, with an older Cursor | the warning for Cursor, "Remind me at home", and no "update check failed" line | not tested |
| Cursor, up to date | the newest Cursor, away | no warning, and no "update check failed" line | not tested |
| Older host agent | a host agent from before this change, with Cursor chosen | "Cursor Server: unknown: update the host agent" | not tested |
| Insiders | Editor: VS Code Insiders, Open in VS Code Insiders on a dev container | Insiders opens the dev container | not tested |

## Host vitals without coding agents (issue #69)

| Case | How | Expected | Result |
|---|---|---|---|
| New host agent | install this build on the Linux host, open the host page | the vitals have no "Coding agents" section. The Agents tab is as before | not tested |
| Older host agent | keep the previous release on a host, open the host page with this app | no "Coding agents" section either, and no error | not tested |
| Dev servers | let Claude Code start a dev server in a project | a row for the server, none for Claude Code, as before | not tested |
| Containers | start and stop Docker on the Linux host | the "Containers" vitals follow, as before | not tested |

## Quick actions: opencode, with Approve and Deny (issue #69)

Tested only against opencode's source (2.6.6) and a fake `opencode` in the unit tests. On the Linux host, install opencode for the SSH account with `curl -fsSL https://opencode.ai/v2/install | bash`, start it once in a project so that its background server runs, and check that `~/.local/state/opencode/service.json` exists. In opencode's config, leave `shell` and `edit` on "ask".

| Case | How | Expected | Result |
|---|---|---|---|
| No server | `opencode service stop`, then look under "Coding agent sessions" | "opencode: not available: its background server does not run", and no server starts: `opencode service status` still says stopped | not tested |
| Busy | ask opencode for a long task that needs no permission | a row "busy" with the folder and a short id, never the session's title | not tested |
| Command | ask it to run `ls` | a row "waiting for permission to run a command" with `ls`, at the top of the menu-bar panel too | not tested |
| Approve | Approve, then confirm | the question shows `ls`. opencode runs it once, and asks again for the next `ls` | not tested |
| Deny | ask for another command, then Deny | no question. opencode gets a plain denial, with no message | not tested |
| Edit | ask it to change a file | "waiting for permission to edit files" with the path, never the diff | not tested |
| Other kind | ask it to read a folder outside the project | only Deny | not tested |
| Answered in the TUI | answer in opencode first, then Approve in Pilotlight | "This request was already answered, or is gone.", and nothing runs | not tested |
| Changed | wait for a second command in the same session, with Pilotlight showing the first | Approve answers only the request that the question showed | not tested |
| Away | the same Approve over Tailscale | as at home | not tested |
| Dev container | the same in a dev container with opencode | the row says "dev container" and its name | not tested |
| Dev servers | with opencode's background server running | no row for it under dev servers | not tested |

## Quick actions: Grok Build (issue #69)

Tested only against Grok Build's source and a fake `grok` in the unit tests. On the Linux host, install it for the SSH account with `curl -fsSL https://x.ai/cli/install.sh | bash`. Pilotlight never runs `grok`: it only reads `~/.grok/active_sessions.json`.

| Case | How | Expected | Result |
|---|---|---|---|
| Open | start `grok` in a project | a row "open, state unknown" with the folder and a short id, never the title, and no buttons | not tested |
| Two | start a second one in another project | two rows | not tested |
| Closed | quit one with `/exit` | its row goes at the next refresh | not tested |
| Crashed | `kill -9` one | its row goes too, although the file still lists it | not tested |
| Never run | on the host, `ls -l ~/.grok` before and after a refresh in Pilotlight | no new files from a run of `grok` | not tested |
| Dev servers | with a session open | no row for Grok Build under dev servers | not tested |

## First TestFlight build (issue #79)

The first build signed for distribution, installed from TestFlight, and the first run of the app since `uniffi` 0.33 (#77). Before, the app was built by hand and signed for development. The relay and the Linux host run `services-v0.1.0`. Remove the app built by hand first, so that only the TestFlight copy is installed.

"Build 13" below is the run number of the workflow. The app installed from TestFlight says **1.0 (1)**: the version settings did not reach the app until 1.0.1.

A failure blocks the beta, except on the Mac host: that one goes into #19.

| Case | How | Expected | Result |
|---|---|---|---|
| Install | install from TestFlight, open it | the menu-bar icon, no warning about a damaged app | works: installed from TestFlight and opened, reported by Giuseppe (22 December 2026), build 13 |
| Settings kept | open Settings | the hosts and the relay of the app built by hand. If they are gone, the new signature got a new folder: write that down, and enter them again | works: the hosts and the relay are kept, reported by Giuseppe (22 December 2026), build 13 |
| Own SSH key | Settings → Pilotlight's public key | the same public key as before. If it is new, add it to each host | works: the same key, reported by Giuseppe (22 December 2026), build 13 |
| Status, home | Mac and hosts at home | LAN for each host, the host agent "connected" | works, reported by Giuseppe (22 December 2026), build 13 |
| Status, away | the Mac on a phone hotspot | Tailscale direct or relayed, within seconds of the change | works: Tailscale direct, reported by Giuseppe (22 December 2026), build 13 |
| Wake the Linux host, home | suspend it, then wake from the app | "This Mac sent the wake packet", then "is up" and a notification | works, reported by Giuseppe (22 December 2026), build 13 |
| Wake the Linux host, away | the same on the hotspot | "The relay sent the wake packet", then "is up" | works, reported by Giuseppe (22 December 2026), build 13 |
| Wake the Mac host, home | on AC power, let it sleep, then wake from the app | "is up", and it stays awake | works, reported by Giuseppe (22 December 2026), build 13 |
| Wake the Mac host, away | the same on the hotspot | the same | works, reported by Giuseppe (22 December 2026), build 13 |
| SSH | a quick action that reads, such as the containers of a host | the list shows, with no SSH error | works, reported by Giuseppe (22 December 2026), build 13 |
| VS Code | the host page | "server ready" or "server will download at the next connection" for the chosen editor | works, reported by Giuseppe (22 December 2026), build 13 |
| Quick action | stop and start one container, or run one task | asks first, then works | works, reported by Giuseppe (22 December 2026), build 13 |

## Quick actions: containers inside containers, spike (issue #87)

`spike/inner-containers.sh` looks for Docker and Podman inside the running containers of a Linux host. It was run in the devcontainer only with a fake `podman` (24 December 2026), so everything about real containers is from the host below.

### On the Linux host

Use an account that can use Docker or Podman without `sudo`. `T` is the outer tool: `podman` or `docker`. The test containers with a tool inside run with `--privileged`, so remove them after the test.

```sh
T=podman
$T run -d --name pl-dind --privileged docker.io/library/docker:dind
$T run -d --name pl-podman --privileged quay.io/podman/stable sleep infinity
$T run -d --name pl-podman-user --user podman --privileged quay.io/podman/stable sleep infinity
$T run -d --name pl-init --init docker.io/library/alpine sleep infinity
sleep 15
$T exec pl-dind docker run -d --name inner alpine sleep infinity
$T exec pl-podman podman run -d --name inner docker.io/library/alpine sleep infinity
$T exec pl-podman-user podman run -d --name inner docker.io/library/alpine sleep infinity
```

For the dev container, make a folder with this `.devcontainer/devcontainer.json` and open it with "Dev Containers: Reopen in Container". In its terminal, run `docker run -d --name inner alpine sleep infinity`:

```json
{
  "image": "mcr.microsoft.com/devcontainers/base:ubuntu-24.04",
  "remoteUser": "vscode",
  "features": { "ghcr.io/devcontainers/features/docker-in-docker:2": { "moby": false } }
}
```

With `base:ubuntu` and without `"moby": false`, Giuseppe reported a Moby error (24 December 2026). Its text is not recorded.

Then run it twice. First in a terminal on the host, in the folder of this repository:

```sh
sh spike/inner-containers.sh
```

Then through SSH from the Mac, as the app does, with the host's SSH name and the full path of the repository on the host:

```sh
ssh <host> "sh '<repository>/spike/inner-containers.sh'"
```

Remove the test containers: `$T rm -f -v pl-dind pl-podman pl-podman-user pl-init`. Remove the dev container by its own name.

Results with rootless Podman 6.2.1 as the outer tool, 24 December 2026:

| Case | Expected | Outer Podman | Outer Docker |
|---|---|---|---|
| `pl-dind`, way 1 and way 2 | `dockerd` seen, and both ways name the same container | as expected | not tested |
| `pl-dind`, list as the default user | `inner`, exit 0 | as expected, as `root` | not tested |
| `pl-podman`, Podman as root | `conmon` seen, `inner` listed | as expected | not tested |
| `pl-podman-user`, Podman without root | `conmon` or the pause process seen, `inner` listed | as expected, both seen. The pause process is `catatonit`, and `pause.pid` is in `/run/user/1000/libpod/tmp`, although `XDG_RUNTIME_DIR` is not set | not tested |
| `pl-init`, no tool inside | "not entered". With Podman, `catatonit` may show because of `--init`: then `podman ps` is not run | "not entered". No `catatonit` seen | not tested |
| Dev container, as `vscode` | `dockerd` seen, `inner` listed without `sudo` | as expected. `vscode` is in the `docker` group, and `dockerd` runs as `root` | not tested |
| Processes after `podman ps` | the same as before it | the same, in both containers with Podman | not tested |
| Time of each `top` | short enough for a read every 15 s | 37 to 50 ms for each of 6 containers, in three runs. Way 1 took 734 to 818 ms for the whole host, with one `cat` for each process | not tested |
| All of it through SSH | the same | as expected, from an SSH login and with `ssh` from the Mac with the script as its command, as the app does. Not tested: a terminal on the host itself | not tested |

## Quick actions: containers inside containers (issue #87)

### On Linux, without a Mac

The tests in `core/src/quick_actions/containers/inside.rs` run the scripts that the app sends, with fake tools, 24 December 2026. The outer tool was a fake Podman, with Docker and Podman inside. No real Docker or Podman was used.

### On the Mac

Prepare, with the app built from this change:

1. The host needs an SSH name in Settings, and Pilotlight's public key.
2. On the host, make the test containers and the dev container of the spike above, each with its container `inner`. Do it once with Podman as the outer tool, and once with Docker.

On 25 December 2026, Giuseppe reported that it works in the Mac app. Which outer tool and which cases is not recorded. The inner containers were then still in groups of their own, "Inside …", at the end of the list. The rows below are for the version that shows them below their outer container.

| Case | How | Expected | Outer Podman | Outer Docker |
|---|---|---|---|---|
| List | select the host, look under "Containers" | `inner` right below each outer container, joined to it by a line | not tested | not tested |
| No tool inside | look for `pl-init` | the container itself, and nothing below it | not tested | not tested |
| Log, Stop, Start, Restart | on each `inner` | Stop and Restart ask first, and name `inner`, the outer container and the host. The state changes after each action | not tested | not tested |
| Stopped container | `podman stop inner` in `pl-podman-user`, then Refresh | `inner` as "Exited". In `pl-podman`, where Podman runs as root, `inner` goes away: no process is left to see | not tested | not tested |
| No access | `chmod 600 /run/docker.sock` as root in the dev container, then Refresh | below the dev container, "Docker inside", "not available: the container's user has no access to it". The other containers stay | not tested | not tested |
| Tool stopped after the list | end `dockerd` in the dev container without Refresh, then press Stop on `inner` | "Docker no longer runs in the container", and `dockerd` stays stopped | not tested | not tested |
| Outer container stopped | stop `pl-dind`, then Refresh | its `inner` goes away | not tested | not tested |
| Made again | use `inner` of `pl-dind` from the app, make it again with the same name and leave it stopped, then Refresh | the overview still shows it as used last, with "container pl-dind" | not tested | not tested |
| Connection lost | as for issue #39, with Stop on an `inner` | "Result unknown", and it ran once | not tested | not tested |
| Many | more than three stopped containers in `pl-dind`, and one that runs | "4 not running" below it, which opens them. The line goes on to the last row | not tested | not tested |
| Look | light and dark appearance, a narrow window, and a row whose text wraps | the line starts below the mark of the outer container and meets the mark of each row. The buttons of all rows line up | not tested | not tested |
| Time | compare Refresh with and without the test containers | still a few seconds | not tested | not tested |
| Phone hotspot | List, Log and Stop | as at home | not tested | not tested |

A Mac as the host is not tested, see issue #19.

## Vitals and server builds over SSH, without the host agent (issue #88)

### On Linux, without a Mac

`cargo test` runs the script that the app sends, in a local `sh`, and compares it with what a host agent reads on the same computer. On 25 December 2026, in the devcontainer, without SSH: memory, disk and uptime matched `free`, `df` and `uptime` within normal variation. The output has the same form in `dash` and `bash`, and the script takes about 1.1 s. The devcontainer has no Tailscale interface, so its traffic is not tested there. `top` was not compared.

### On the Mac

Prepare, with the app built from this change: a Linux host with an SSH name in Settings and Pilotlight's public key, and an empty "Host agent port". The host agent may still run on the host.

| Case | How | Expected | Result |
|---|---|---|---|
| CPU | keep `top` open on the host during a build | the same usage, within normal variation | not tested |
| Memory | `free -b` on the host | total and available are the same, within normal variation | not tested |
| Disk | `df -B1 / "$HOME"` on the host. On a host with `/sysroot`, that instead of `/` | the same used and total | not tested |
| Network | download something on the host | the default interface and Tailscale show, with the speed of the download | not tested |
| Uptime | `uptime` on the host | the same | not tested |
| Server builds | `ls ~/.vscode-server/cli/servers ~/.vscode-server/bin` on the host | "server ready" only if the commit of the Mac's editor is there | not tested |
| Dev Containers with system Docker | a host with Docker's normal installation | "unknown: this SSH account cannot read Docker's volumes" | not tested |
| Texts | open the Overview and Vitals tabs | "No host agent", with what "Asleep" needs. The Vitals tab says "Read over SSH" and the time | not tested |
| Every 15 s | keep the window in front | the time moves on every 15 to 20 s, and the graphs grow without gaps | not tested |
| App closed | close the main window, then `journalctl -f _COMM=sshd _COMM=sshd-session` on the host | no login while only the menu-bar icon shows. The open panel logs in only for quick actions | not tested |
| Window behind another | put another app in front for a minute, then come back | no new values meanwhile, then new ones within seconds, and new graphs | not tested |
| Nothing changes | `ps -u "$USER"` on the host after the window is closed | nothing of Pilotlight runs | not tested |
| Host asleep | suspend the host | "Unreachable", without vitals. After the wake they come back | not tested |
| Port that does not answer | set the port, and stop the host agent | the host agent's problem as before, and no values over SSH | not tested |
| SSH login fails | remove the public key from the host | the reason, in "No host agent" and in the Vitals tab. The last values stay, with their time. The next logins come after 1, 2, 4, 8 and then every 10 minutes: see them in `journalctl` | not tested |
| Host that is a Mac | turn on "This host is a Mac", without a port | "The vitals come from the host agent. This host has none in Settings." | not tested |
| Mac without that setting | a Mac host with the setting off, without a port | "This host does not run Linux", and no values | not tested |
| Phone hotspot | with an SSH address outside Tailscale, Tailscale off | as at home, over the outside route | not tested |

## Several home LANs (issue #91)

Needs two LANs that are not linked, "Home" and "Office", each with a host. The first two rows need only one LAN.

| Case | Expected | Result |
|---|---|---|
| Update the app with a relay and hosts already in Settings | the LANs tab shows the same relay, and wake still works at home and away | not tested |
| Settings: add a LAN, move a host to it, then remove the LAN | refused, with the host's name; works after the host is moved back | not tested |
| Mac on Home, wake a host on Office, relay on Office | "The relay sent the wake packet", then "is up" | not tested |
| Mac on Home, wake a host on Office, no relay on Office | stops within seconds: Office has no relay, and this Mac is on Home | not tested |
| Mac on Home, wake a host on Office, its relay program stopped | "The relay cannot be reached", within seconds, and the Mac sends nothing | not tested |
| Mac on Office, wake a host on Office | "This Mac sent the wake packet", then "is up" | not tested |
| Mac away from both, wake one host on each | each relay wakes its own host | not tested |
| Mac on Office, with an editor update | no update warning, and a reminder shows | not tested |
