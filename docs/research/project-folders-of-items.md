# Which quick action items can be tied to a project folder?

Research for [#95](https://github.com/glsorre/Pilotlight/issues/95), part of the map [#94](https://github.com/glsorre/Pilotlight/issues/94). 25 December 2026, with the code of Pilotlight at `a241720`.

This says only what can be known and how reliably. What counts as a project is for [#97](https://github.com/glsorre/Pilotlight/issues/97).

## Short answer

Almost every kind of item has a folder on the host. Only containers started without Compose and without VS Code, and containers inside others, have none that Pilotlight can use now.

| Item | Where its folder comes from | How reliable | New to read |
|---|---|---|---|
| Task | The project folder in Settings where it was found | **Certain** | Nothing |
| Dev server | The working folder of its process, matched to the innermost project folder in Settings | **High.** One that runs from a folder outside all project folders is not listed at all | Nothing |
| Notebook server | On the host: the `root_dir` in Jupyter's runtime file | **High** for the folder. It matches a project only if it is exactly the project folder, not a subfolder | Nothing. The match is stricter than for dev servers |
| Dev container | Label `devcontainer.local_folder`: the folder that was opened | **High.** The folder can be above or below a project folder, or a worktree | Nothing |
| Compose container, of Docker Compose or podman-compose | Label `com.docker.compose.project.working_dir` | **Good, not certain.** Usually the folder of the first Compose file, which can be a subfolder such as `.devcontainer`. See the cases below | That label, in the `ps` that already runs |
| Other container | Nothing records it | **None.** Mounts would only be a guess | – |
| Container inside another one | At most the same Compose label, with a path inside the outer container | **Low** | The label, and the way back through the mounts of the outer container |
| Claude Code session | `cwd` in `claude agents --json` | **Good.** The docs do not say if it changes when the session moves to a worktree | Nothing for the folder. For a worktree, its `.git` file |
| Codex session | `cwd` of `thread/read` | **Good**, but only for sessions of the shared server | The same |
| opencode session | `location.directory` | **Good**, but only for sessions that run now on the background server | The same. Or `subpath` and `projectID`, already in the reply but dropped |
| Grok Build session | `cwd` in `active_sessions.json` | **Good** | For a worktree, its `.git` file. That fails for a "standalone" worktree |
| Session in a dev container | The same, but as a path in the container | **Good** if that folder is mounted from the host | Nothing: the mounts are already read |

Three things are true for all of them:

1. **A folder is not yet a project.** Sessions, stacks and dev containers report the folder where they were started or opened. That can be a subfolder, a parent or a worktree of a project folder.
2. **Links.** Some sources keep a symbolic link in the path, others resolve it. A comparison is only right after both sides are resolved on the host (`cd` and `pwd -P`). Tasks, dev servers and notebooks already read both forms of a project folder. For the other items this is new.
3. **All of it fits the hard rules** in `AGENTS.md`. See [the last section](#within-the-hard-rules).

How to read this page: "states" is from a source, "observed" is from a test here, "inferred" is a conclusion. No container tool and no coding agent was run for this research, so every behaviour of theirs is from docs or source and is **not tested**.

## What Pilotlight has today

- `group` is text for the user (`core/src/quick_actions.rs:58`). For a container it is the name of the stack or "Dev containers", not a folder (`core/src/quick_actions/containers.rs:422`, `:486`).
- **Tasks:** `group` is the project folder, shortened (`tasks.rs:438`). In a dev container, it is still the folder on the host.
- **Dev servers:** the script reads the working folder of each listening process and takes the innermost project (`dev_servers.rs:521-532`). In a dev container it looks from the inside, and shows the folder on the host (`dev_servers.rs:52`).
- **Notebooks:** a server belongs to a project only if `root_dir` is equal to the project folder without links (`notebooks.rs:216`, `:283`). Any other server gets its own folder as `group`. Servers in dev containers are not listed.
  - Jupyter writes [`os.path.abspath(root_dir)`][jupyter], which does not resolve links. So a server started by hand with a linked `--root-dir` would not match (inferred).
- **Dev containers:** `local_folder` and the mounts are read (`containers.rs:529-533`), but an item keeps the folder only in `detail` and `pin_key` (`containers.rs:485-488`).
- **Sessions:** each has `folder` (`coding_agents.rs:66`), but an item keeps it only in `detail` (`coding_agents.rs:447-451`), with `group: None`.
- **Compose:** only the label with the name of the stack is read (`containers.rs:42-44`).

So for most items, the folder is known but is not a field of its own.

## Compose

### Docker Compose

Read at v5.8.1, with compose-go v2.17.0, the version in its `go.mod`.

The source states:

- Each service container gets [`com.docker.compose.project.working_dir` and `com.docker.compose.project.config_files`][compose-loader]. They are described as [absolute paths][compose-labels] of the project's working directory and its Compose files.
- The working directory is, in this order: [`--project-directory`, the folder of the first Compose file, or the current folder][cgo-wd]. If no file is given, Compose [looks for one in the current folder, then in each parent][cgo-default]. So a start in a subfolder still records the folder of the Compose file.
- The labels of Compose are merged last, so [they win over the same label in the Compose file][compose-merge].

When it is **missing**:

- Containers made by [`pre_start` hooks][compose-hook] get the name of the stack, but no folder.
- [Images that Compose builds][compose-image] get the name of the stack, but no folder. A container started from such an image with plain `docker run` inherits that label, so it looks like a part of the stack (inferred).
- Old versions. The label is in the source of [1.25.0][compose-125], but not in 1.24.1.

When it is **misleading**:

| Case | What the label says | Basis |
|---|---|---|
| Compose file in a subfolder, such as `docker/` or `.devcontainer/` | The subfolder, not the project | Source |
| `--project-directory` | That folder, wherever the files are | Source |
| Compose file from a Git or OCI address | A [folder in Compose's cache][cgo-remote], unless `--project-directory` is set | Source |
| Compose file from standard input (`-f -`) | The current folder | Source |
| Files from several projects | Only the folder of the first file | Source |
| Compose ran in a container, as some management tools do | A path in that container, which may not exist on the host | Inferred |
| The folder was moved or deleted later | The old folder. The label is [not part of the config hash][cgo-custom], so a new `up` does not renew the container for the label alone | Inferred from source |
| Path with a link | It can keep the link: Go's [`os.Getwd`][go-getwd] prefers `$PWD` | Inferred from source |

One stack can have containers with different folders, because each container keeps the label from its own creation (inferred).

### podman-compose

Read at v1.6.0.

- It sets the [same two labels][pc-labels], with the same names, and also its own `io.podman.compose.project`. The folder is in the source of 1.0.3, 1.0.6 and 1.2.0 too. Older versions were not checked.
- The folder is that of the first Compose file, [with links resolved][pc-dirname]. `COMPOSE_PROJECT_DIR` changes the current folder first.
- **Difference:** `config_files` holds the paths [as they were given][pc-dirname], so they are often relative. `working_dir` is the one to use for both tools.
- **Difference:** its own labels are [added after the user's][pc-labels] in the arguments. What Podman does with a label given twice was not checked.
- It does not look in parent folders in the lines read: the default files are searched [in the current folder][pc-dirname].

`podman compose` is only [a wrapper][podman-compose] around `docker-compose` or `podman-compose`, and prefers the first. So its labels are those of the tool it runs (inferred).

### Other ways to start containers

Plain `docker run` and `podman run` have no label for a folder. The sources of bind mounts are in `inspect`, but they show what the container uses, not which project it belongs to: a database can have only a named volume, and a tool can mount the home folder.

## Dev containers

VS Code's extension is not open source. The open [Dev Container CLI][dc-labels], read at `2e62051`, uses the same labels.

- `devcontainer.local_folder` is the opened folder (the CLI: [the workspace folder, made absolute][dc-workspace]). It is not the root of the Git repository, although the CLI can [mount that root][dc-mount]. In a worktree, it is the worktree (inferred).
- With a Compose file, only [the one service][dc-service] of `devcontainer.json` gets this label. The others, such as a database, have only the Compose labels.
- The path of the Compose file is relative to `devcontainer.json`. So for the usual `.devcontainer/docker-compose.yml`, `working_dir` ends with `.devcontainer`: a different folder from `local_folder` for the same stack (inferred from both sources).
- Where a container has both labels, `local_folder` is the closer one to the project. The rest of the stack can be tied to it through the shared name of the stack and the tool.
- Pilotlight already leaves out dev containers whose `local_folder` is not an absolute path (`containers.rs:636`).

## Coding agent sessions

No agent reports "the project" in what Pilotlight reads. Each reports a working folder.

| | Started in a subfolder | In a Git worktree | Changes during a session |
|---|---|---|---|
| **Claude Code** | The subfolder (inferred: the field is ["the working directory"][cc-json]) | Started with `--worktree`: the worktree, by default [`.claude/worktrees/NAME`][cc-worktree] in the repository. Moved there later: not stated | [`/cd`][cc-cd] and worktrees move the session. If `cwd` in the list follows is not stated |
| **Codex** | The subfolder | The worktree, by default [`worktrees` in `$CODEX_HOME`][codex-root], so outside the repository. It [keeps the subfolder][codex-create] | A turn can [set another folder][codex-turn] for itself and later turns. The stored `cwd` [follows new settings][codex-sync] |
| **opencode** | [The subfolder][oc-cwd]. `subpath` is its path [from the root of the checkout][oc-subpath] | The worktree, by default [`worktree/ID` in opencode's data folder][oc-worktree], outside the repository | [Moving a session][oc-move] changes it |
| **Grok Build** | The subfolder (inferred from `cwd` of the session) | The worktree, by default [`~/.grok/worktrees/REPOSITORY`][grok-base], outside the repository | Written when a session [opens][grok-register] or moves to a new worktree. `/cd` in its dashboard is only [for new agents][grok-cd] |

### Claude Code

Docs read on 25 December 2026, when the newest release was 2.1.358. The program is not open source.

- [`cwd` is always there][cc-json], for interactive and background sessions.
- A background session starts in the user's folder, and Claude [moves it to a worktree before it edits files][cc-isolated]. The docs say to find its worktree by attaching to it. This suggests that `cwd` in the list may stay the first folder, but they do not say so. **Not tested.** With the default place, both answers are below the same repository.
- If `~/.claude` is shared between containers, a running session [can be missing][cc-json].

### Codex

Read at 0.180.0. Pilotlight was tested with 0.179.0.

- `cwd` is the ["working directory captured for the thread"][codex-thread].
- The reply also has `gitInfo` with `originUrl`. It could show that two folders are of the same repository, but clones share it, and it can contain a private address. It is not needed for the folder.
- Sessions outside the shared server are not seen at all (`codex.rs:1`), so they have no folder either.

### opencode

Read at 2.6.7. Pilotlight was written from 2.6.6, and was not tested with a real opencode.

- The reply for a session, which Pilotlight already asks for, has [`location.directory`, `subpath` and `projectID`][oc-session]. `location.directory` without `subpath` is the root of the checkout (inferred).
- `GET /api/project` lists each project with its [`canonical` folder][oc-project], normally the main checkout also for a worktree. But [clones share one project][oc-canonical], so it can be another clone. It is one more call.
- Do not use `GET /api/location` for this: it [saves the project][oc-persist] in opencode's own database if it is new. That is not only reading.

### Grok Build

Read at `2bdd1d6`. Pilotlight was not tested with a real Grok Build.

- `active_sessions.json` has only [the id, the process, `cwd` and the time][grok-file].
- Headless runs are in it [only with `GROK_TRACK_HEADLESS`][grok-headless].
- A worktree of the type ["standalone"][grok-standalone] is a copy with its own `.git` folder. Nothing in it that Git defines leads back to the first repository (inferred). The default type is a linked worktree.

### From a worktree to its repository

Git keeps this in files, so no program is needed:

1. Go up from the folder to the first `.git`. If it is a folder, this is the main checkout or a clone.
2. If it is a file, it has a line `gitdir: PATH`. In that folder, [`commondir`][git-layout] leads to the shared `.git` folder, and the main checkout is the folder around it.

Observed here with Git 2.56.1, for a worktree inside the repository and one next to it: the `.git` file had the absolute path, and `commondir` was `../..`.

It gives no answer for a bare repository or a Git folder kept elsewhere. A submodule also has a `.git` file, but should have no `commondir` (inferred, not tested). In a dev container, the path in the `.git` file is that of the host, so it often does not exist there. It is better to map the folder to the host first, then look there.

### In a dev container

- The agent runs in the container, so its folder is a path there, such as `/workspaces/app`. Pilotlight knows which container each session came from (`coding_agents.rs:134`), and does not mix these folders with those of the host (`coding_agents.rs:485-487`).
- `folder_inside` maps the host's folder to the container, through the deepest mount (`containers.rs:571`). The same mounts can be used the other way round. This is new code, but nothing new to read.
- There is no way back for a folder on a named volume, or one that is only in the container. Then the fallback is `local_folder` of the container, which is still a good answer: the container was made for that folder.
- On a Mac host, the form of the mount sources in Docker Desktop and OrbStack was not checked: **not tested**.

## Within the hard rules

| Rule | Reading the folders |
|---|---|
| Read only | Labels, two small Git files and `pwd -P`. No writes. The one trap is opencode's `GET /api/location`, see above |
| No container tool started | The label can come from the `ps` that runs only when the tool already runs (`containers.rs:327`, `:353`). No new command. For Podman it needs the `index .ListContainer.Labels` form, as for the stack (`containers.rs:43`) |
| No command lines | None is needed. Do not use the arguments of `docker compose` processes to find the folder |
| No prompts or titles | The new fields are paths and ids. Serde must keep dropping the rest of the same replies, such as `preview`, `title` and `name` |
| Containers in the vitals show only name, image, state and time | So the folder must be read by the quick actions, not by the host agent or the vitals |
| No shell built from a reported path without quoting | A path from a label or a session is text from the host. To resolve its links, it goes into a script, so it needs `quote` |

A path can contain a tab or a line break, and the list of containers is split at both. Dev servers and notebooks skip such folders (`dev_servers.rs:512`, `notebooks.rs:503`), but the list of containers has no such check now.

## Not tested, to check on a real host

1. Claude Code: `cwd` in `claude agents --json` after `/cd`, and for a background session after it moved to a worktree.
2. The Compose label from Docker Compose and from podman-compose, with a linked folder, and for a dev container with a Compose file.
3. Codex, opencode and Grok Build in a subfolder and in their own worktrees.
4. The sources of mounts on a Mac, with Docker Desktop and OrbStack.
5. The label that VS Code's own extension sets for a worktree, and for a repository cloned in a volume.

[jupyter]: https://github.com/jupyter-server/jupyter_server/blob/b7d09ab84c9c734055dda37942a18c2983c3ad51/jupyter_server/serverapp.py#L2953
[compose-loader]: https://github.com/docker/compose/blob/60046ef6022f64924562cb01806aaee0353ea5a1/internal/projectloader/loader.go#L134-L148
[compose-labels]: https://github.com/docker/compose/blob/60046ef6022f64924562cb01806aaee0353ea5a1/pkg/api/labels.go#L38-L41
[compose-merge]: https://github.com/docker/compose/blob/60046ef6022f64924562cb01806aaee0353ea5a1/pkg/compose/executor_ops.go#L100
[compose-hook]: https://github.com/docker/compose/blob/60046ef6022f64924562cb01806aaee0353ea5a1/pkg/compose/pre_start.go#L333-L339
[compose-image]: https://github.com/docker/compose/blob/60046ef6022f64924562cb01806aaee0353ea5a1/internal/build/build.go#L157-L169
[compose-125]: https://github.com/docker/compose/blob/1.25.0/compose/const.py
[cgo-wd]: https://github.com/compose-spec/compose-go/blob/3423c006297ef92ab8629e491aefd888600c68ff/cli/options.go#L490-L510
[cgo-default]: https://github.com/compose-spec/compose-go/blob/3423c006297ef92ab8629e491aefd888600c68ff/cli/options.go#L213-L251
[cgo-remote]: https://github.com/compose-spec/compose-go/blob/3423c006297ef92ab8629e491aefd888600c68ff/loader/loader.go#L365-L367
[cgo-custom]: https://github.com/compose-spec/compose-go/blob/3423c006297ef92ab8629e491aefd888600c68ff/types/types.go#L85
[go-getwd]: https://github.com/golang/go/blob/go1.25.0/src/os/getwd.go#L18-L26
[pc-labels]: https://github.com/containers/podman-compose/blob/0f6537e9cfa38f6035ac57c1716b6d55dbaf3ca4/podman_compose.py#L2728-L2790
[pc-dirname]: https://github.com/containers/podman-compose/blob/0f6537e9cfa38f6035ac57c1716b6d55dbaf3ca4/podman_compose.py#L2504-L2540
[podman-compose]: https://github.com/containers/podman/blob/v5.8.0/docs/source/markdown/podman-compose.1.md.in
[dc-labels]: https://github.com/devcontainers/cli/blob/2e62051db877ec9fb151f836e25fa685c0283c29/src/spec-node/singleContainer.ts#L18-L19
[dc-workspace]: https://github.com/devcontainers/cli/blob/2e62051db877ec9fb151f836e25fa685c0283c29/src/spec-node/devContainersSpecCLI.ts#L275
[dc-mount]: https://github.com/devcontainers/cli/blob/2e62051db877ec9fb151f836e25fa685c0283c29/src/spec-node/utils.ts#L420-L422
[dc-service]: https://github.com/devcontainers/cli/blob/2e62051db877ec9fb151f836e25fa685c0283c29/src/spec-node/dockerCompose.ts#L555-L574
[cc-json]: https://code.claude.com/docs/en/agent-view#list-sessions-as-json
[cc-isolated]: https://code.claude.com/docs/en/agent-view#how-file-edits-are-isolated
[cc-worktree]: https://code.claude.com/docs/en/worktrees#start-claude-in-a-worktree
[cc-cd]: https://code.claude.com/docs/en/commands
[codex-thread]: https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/app-server-protocol/src/protocol/v2/thread_data.rs#L267-L271
[codex-root]: https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/worktree/src/settings.rs#L43-L51
[codex-create]: https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/worktree/src/lib.rs#L148
[codex-turn]: https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/app-server-protocol/src/protocol/v2/turn.rs#L250-L252
[codex-sync]: https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/thread-store/src/thread_metadata_sync.rs#L344-L356
[oc-cwd]: https://github.com/anomalyco/opencode/blob/e78283a2217c8c7501c5b45a4687ab1781f8e8c2/packages/cli/src/run/run.ts#L63
[oc-session]: https://github.com/anomalyco/opencode/blob/e78283a2217c8c7501c5b45a4687ab1781f8e8c2/packages/schema/src/session.ts#L32-L58
[oc-subpath]: https://github.com/anomalyco/opencode/blob/e78283a2217c8c7501c5b45a4687ab1781f8e8c2/packages/core/src/session.ts#L345
[oc-worktree]: https://github.com/anomalyco/opencode/blob/e78283a2217c8c7501c5b45a4687ab1781f8e8c2/packages/core/src/worktree/strategies.ts#L51
[oc-move]: https://github.com/anomalyco/opencode/blob/e78283a2217c8c7501c5b45a4687ab1781f8e8c2/packages/core/src/session/projector.ts#L1043-L1052
[oc-project]: https://github.com/anomalyco/opencode/blob/e78283a2217c8c7501c5b45a4687ab1781f8e8c2/packages/schema/src/project.ts#L40-L49
[oc-canonical]: https://github.com/anomalyco/opencode/blob/e78283a2217c8c7501c5b45a4687ab1781f8e8c2/packages/core/src/project.ts#L178-L191
[oc-persist]: https://github.com/anomalyco/opencode/blob/e78283a2217c8c7501c5b45a4687ab1781f8e8c2/packages/core/src/location.ts#L29-L32
[grok-file]: https://github.com/xai-org/grok-build/blob/2bdd1d6a6369de0e8c68132ea4539e9abd9e14a8/crates/codegen/xai-grok-active-sessions/src/lib.rs#L15-L21
[grok-headless]: https://github.com/xai-org/grok-build/blob/2bdd1d6a6369de0e8c68132ea4539e9abd9e14a8/crates/codegen/xai-grok-pager/src/headless.rs#L1078-L1086
[grok-register]: https://github.com/xai-org/grok-build/blob/2bdd1d6a6369de0e8c68132ea4539e9abd9e14a8/crates/codegen/xai-grok-pager/src/app/dispatch/session/lifecycle.rs#L1537-L1626
[grok-base]: https://github.com/xai-org/grok-build/blob/2bdd1d6a6369de0e8c68132ea4539e9abd9e14a8/crates/codegen/xai-grok-workspace/src/worktree/mod.rs#L861-L871
[grok-cd]: https://github.com/xai-org/grok-build/blob/2bdd1d6a6369de0e8c68132ea4539e9abd9e14a8/crates/codegen/xai-grok-pager/docs/user-guide/23-dashboard.md#L45-L49
[grok-standalone]: https://github.com/xai-org/grok-build/blob/2bdd1d6a6369de0e8c68132ea4539e9abd9e14a8/crates/codegen/xai-grok-shell/src/util/config/worktree.rs#L10-L18
[git-layout]: https://git-scm.com/docs/gitrepository-layout
