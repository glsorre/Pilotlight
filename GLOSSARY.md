# Pilotlight

Pilotlight tells a developer on a Mac how their more powerful home machines can be reached, and wakes them when they sleep.

## Language

**Host**:
A home machine the developer codes against, running Linux or macOS. There can be several, each on one home LAN.
_Avoid_: Target, server, remote

**Relay**:
The always-on device on a home LAN that sends the wake packet to the hosts of that LAN when the Mac is not on it. Each home LAN has at most one.
_Avoid_: Pi, proxy, gateway

**Host agent**:
The read-only reporter that runs on each host.
_Avoid_: Agent (alone), daemon, server

**Coding agent**:
An AI coding tool running on a host, such as Claude Code or Codex.
_Avoid_: Agent (alone)

**Home LAN**:
A local network that hosts and their relay belong to. There can be several, each with a name; the app calls them LANs. The Mac is on one when Tailscale reaches a host or the relay of that LAN directly on the Mac's own network segment, or at its configured LAN address.
_Avoid_: Home network, local network

**Home** / **Away**:
Whether the Mac is on any home LAN or not.

**Sleep notice**:
The message a host agent sends right before its host suspends or hibernates. Power off and reboot send none.
_Avoid_: Sleep event, sleep signal

**Vitals**:
The state of a host, such as CPU, memory and network. The host agent reports them, or the app reads some of them over SSH from a Linux host without one. Always the current values, never a history. For its graphs, the app keeps the last 10 minutes in memory.
_Avoid_: Metrics, stats, telemetry

**Plugin**:
One source of vitals, or one variant of something Pilotlight supports, built into the program behind a common interface. Never loaded from outside.
_Avoid_: Extension, add-on, module

**Server build**:
One installed version of the VS Code Server on a host, named by its commit. Remote SSH and Dev Containers keep separate ones.
_Avoid_: Server version, remote server

**Pending update**:
A VS Code update that exists but is not installed on the Mac. It may not be downloaded yet.
_Avoid_: New version, available download

**Reminder**:
One notification, asked for by the user while away, that comes the next time the Mac is home if there is still a pending update.
_Avoid_: Alert, snooze

**Asleep**:
The state of a host that announced it was going to sleep, until its host agent says hello again. A host in a dark wake is still asleep.
_Avoid_: Offline, down

**Dark wake**:
A short wake of a sleeping Mac with its display off. It answers Tailscale, then sleeps again.
_Avoid_: Maintenance wake, Power Nap

**Unreachable**:
The state of a host that does not answer and did not announce sleep. It may be asleep, powered off or disconnected.
_Avoid_: Offline, asleep

**Owner's peer**:
A device on the mesh network whose address is on the explicit allow list of the relay or the host agent.
_Avoid_: Trusted device, client

**Mesh network**:
The private network that connects the Mac, the hosts and the relay at home and away: Tailscale or NetBird. One for the whole setup. The app shows its real name.
_Avoid_: VPN, overlay, provider

**SSH route**:
Which address of a host quick actions use, and the app when it reads a host without a host agent: its mesh network address or its address outside the mesh network. Automatic unless the user overrides it for that host. It never includes the Mac's own network settings.
_Avoid_: Connection profile, network profile, VPN profile

**Quick action**:
Something the user starts on a host from Pilotlight, over SSH, such as restarting a container or running a task. Never a command that the user types.
_Avoid_: Command, shortcut, remote command

**Project**:
A Git repository on a host, with its worktrees, or a project folder outside any repository. It only groups what belongs together.
_Avoid_: Workspace, repository (for the group)

**Checkout**:
A folder with the files of one branch of a project: the main one, or a linked worktree.
_Avoid_: Working copy, working tree, clone

**Changes**:
What differs in a checkout from its last commit, staged or not, with new files.
_Avoid_: Diff, dirty, Git status

**Needs you**:
Said of an item that waits for the user or has a problem: a coding agent that waits, a recent failure, or a container in trouble.
_Avoid_: Alert, now, attention

**Compose stack**:
The containers on a host that one Compose file started together. Pilotlight only groups them under the name of the stack: each action is for one container.
_Avoid_: Compose project, app, service (a service is one part of a stack)

**Inner container** / **Outer container**:
A container that runs inside another container, by a container tool in there, and the container of the host around it. Pilotlight looks one level deep.
_Avoid_: Nested container, child, parent

**Project folder**:
A folder on a host that the user approved in Settings, directly or with a glob, so that Pilotlight can run its tasks.
_Avoid_: Workspace, repository

**Task**:
A command that a project defines itself, such as a build or a dev server. It keeps running on the host when the Mac sleeps or changes network.
_Avoid_: Job, script, build (for tasks in general)

**Task runner**:
The tool or file that defines the tasks of a project: mise, `package.json` or VS Code's `tasks.json`.
_Avoid_: Build system, build tool

**Dev server**:
A program that listens on a TCP port from inside a project folder, whoever started it. One that Pilotlight started is shown as its task, and a notebook server under Notebooks.
_Avoid_: Service, process, app

**Notebook server**:
A Jupyter server on the host, of JupyterLab or Notebook. Pilotlight starts one in a project folder, like a task, and stops any of them. Its access token never leaves the host.
_Avoid_: Kernel (a kernel runs the code of one notebook, inside or next to a server)

**Updater**:
The job on a host or on the relay that looks for new releases once a day and installs those of the host agent or the relay. It is not part of either program.
_Avoid_: Auto-update service, installer
