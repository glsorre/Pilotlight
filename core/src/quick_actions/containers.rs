//! Start, stop and restart single containers, and show their last log lines. The container tool must
//! already run: asking a stopped one can start it. So each script looks at files and processes first,
//! like the vitals do.

mod inside;

use super::open::{base64, DevContainerTarget, Opening, EDITORS, TERMINAL};
use super::{
    find_program, plain_text, project_folders, quote, ItemFolders, ItemKind, Plugin, QuickAction,
    QuickActionItem, QuickActionResult, QuickActionTone, ACCOUNT, NOT_FOUND,
};
use crate::settings::HostSettings;
use crate::ssh::terminal_line;
use crate::ssh_route::{address_of, SshRoute};
use crate::vitals::problem;
use std::collections::{BTreeMap, BTreeSet};

/// A container tool. To support another one, add it to `TOOLS`. The vitals have the same list, for the
/// host agent: change both. The texts in `sh` use what `PRELUDE`
/// defines.
struct Tool {
    /// For the user. Each is different.
    name: &'static str,
    /// Its command-line program.
    program: &'static str,
    /// `sh`: true if it already runs. Never asks the tool itself.
    runs: &'static str,
    /// `sh`: true if a stopped one is worth a line.
    is_installed: &'static str,
    /// For the user, when it does not run.
    idle: &'static str,
    /// `sh`: what comes between the program and `ps`.
    options: &'static str,
    /// For `ps`: the Compose stack of a container and its folder, or nothing. The same labels for all,
    /// which podman-compose sets too. The folder is only for the quick actions, never for the vitals.
    stack: &'static str,
    /// What comes after `top` and the id, for the number and the name of each process and nothing else.
    /// It must not run anything in the container.
    top: &'static str,
}

const DOCKER_STACK: &str =
    "{{.Label \"com.docker.compose.project\"}}\t{{.Label \"com.docker.compose.project.working_dir\"}}";
/// `.Label` came with Podman 5, and a field that it does not know fails the whole list.
const PODMAN_STACK: &str = "{{index .ListContainer.Labels \"com.docker.compose.project\"}}\t\
     {{index .ListContainer.Labels \"com.docker.compose.project.working_dir\"}}";

/// Docker runs `ps` on the host, and needs the number.
const DOCKER_TOP: &str = "-eo pid,comm";
/// Podman's own names. With options of `ps`, it can run `ps` in a privileged container.
const PODMAN_TOP: &str = "pid comm";

const TOOLS: &[Tool] = &[
    Tool {
        name: "Docker",
        program: "docker",
        runs: r#"is_alive "$system_run/docker.pid" dockerd"#,
        is_installed: "find_program dockerd >/dev/null",
        idle: "not running",
        options: r#"--config /nonexistent --host "unix://$system_run/docker.sock""#,
        stack: DOCKER_STACK,
        top: DOCKER_TOP,
    },
    Tool {
        name: "Rootless Docker",
        program: "docker",
        runs: r#"is_alive "$user_run/docker.pid" dockerd"#,
        is_installed: "false",
        idle: "not running",
        options: r#"--config /nonexistent --host "unix://$user_run/docker.sock""#,
        stack: DOCKER_STACK,
        top: DOCKER_TOP,
    },
    Tool {
        name: "Podman",
        program: "podman",
        // Podman keeps one process for each account, from its first use until the host stops.
        runs: r#"is_alive "$user_run/libpod/tmp/pause.pid" catatonit "podman pause" podman"#,
        is_installed: "find_program podman >/dev/null",
        idle: "not used since the start of the host",
        options: "--remote=false",
        stack: PODMAN_STACK,
        top: PODMAN_TOP,
    },
    Tool {
        name: "OrbStack",
        program: "docker",
        runs: r#"has_program '^/Applications/OrbStack\.app/.*/OrbStack Helper$'"#,
        is_installed: "[ -d /Applications/OrbStack.app ]",
        idle: "not running",
        options: r#"--config /nonexistent --host "unix://$HOME/.orbstack/run/docker.sock""#,
        stack: DOCKER_STACK,
        top: DOCKER_TOP,
    },
    Tool {
        name: "Docker Desktop",
        program: "docker",
        runs: r#"has_program '^/Applications/Docker\.app/.*/com\.docker\.backend$'"#,
        is_installed: "[ -d /Applications/Docker.app ]",
        idle: "not running",
        options: r#"--config /nonexistent --host "unix://$HOME/.docker/run/docker.sock""#,
        stack: DOCKER_STACK,
        top: DOCKER_TOP,
    },
];

const PROGRAMS: &[&str] = &["docker", "dockerd", "podman"];

/// After `find_program`.
const PRELUDE: &str = r#"
user_run=${XDG_RUNTIME_DIR:-/run/user/$(id -u)}

# The file can be left over, and its number can belong to another process by now.
is_alive() {
  pid=$(cat "$1" 2>/dev/null) && [ -n "$pid" ] || return 1
  name=$(cat "/proc/$pid/comm" 2>/dev/null) || return 1
  shift
  for expected; do [ "$name" = "$expected" ] && return 0; done
  return 1
}

# On a Mac, this prints only the paths of the programs.
has_program() { ps -axo comm= 2>/dev/null | grep -q "$1"; }

# Without the other variables: DOCKER_HOST and CONTAINER_HOST could point to another computer.
call() {
  env -i HOME="$HOME" PATH="$PATH" XDG_RUNTIME_DIR="$user_run" \
    ${bus:+"DBUS_SESSION_BUS_ADDRESS=$bus"} "$@" 2>&1
}
"#;

/// Otherwise Podman asks systemd for a new scope each time. Only starting a container and `exec`
/// need that.
const ONLY_READS: &str = "bus=unix:path=/dev/null";
const CHANGES: &str = "bus=${DBUS_SESSION_BUS_ADDRESS:-}";
/// Rootless Podman moves what `exec` runs into the cgroup of the container, which the user's systemd
/// manages. Over SSH, only systemd can put it in a place from which that move is allowed. A login over
/// SSH may not have the address of the user's bus, so this also looks for it.
const EXEC: &str = r#"bus=${DBUS_SESSION_BUS_ADDRESS:-}
if [ -z "$bus" ] && [ -S "$user_run/bus" ]; then bus=unix:path=$user_run/bus; fi"#;

const SYSTEM_RUN: &str = "/run";

struct Verb {
    /// For the user.
    label: &'static str,
    command: &'static str,
    asks: bool,
    /// Only reads, and the user sees the output.
    shows_output: bool,
}

const START: Verb = Verb {
    label: "Start",
    command: "start",
    asks: false,
    shows_output: false,
};
const STOP: Verb = Verb {
    label: "Stop",
    command: "stop",
    asks: true,
    shows_output: false,
};
const RESTART: Verb = Verb {
    label: "Restart",
    command: "restart",
    asks: true,
    shows_output: false,
};
const LOG: Verb = Verb {
    label: "Log",
    command: "logs --tail 100",
    asks: false,
    shows_output: true,
};

fn verb(action: &QuickAction) -> Option<Verb> {
    let verbs = [START, STOP, RESTART, LOG];
    verbs.into_iter().find(|v| v.label == action.label)
}

pub struct Containers;

impl Plugin for Containers {
    fn title(&self) -> &'static str {
        "Containers"
    }

    fn list(&self, _: &HostSettings) -> Result<String, String> {
        Ok(list_script(SYSTEM_RUN))
    }

    /// The containers inside others.
    fn list_inside(&self, output: &str) -> Option<String> {
        let items = self.items(output, "").ok()?;
        inside::list_script(SYSTEM_RUN, &items, &dev_containers(output), output)
    }

    fn shows_without_inside(&self) -> bool {
        true
    }

    fn items(&self, output: &str, host: &str) -> Result<Vec<QuickActionItem>, String> {
        let (output, from_inside) = inside::split(output);
        let mut items = Vec::new();
        for part in output.split("\ntool\t").skip(1) {
            let (head, text) = part.split_once('\n').unwrap_or((part, ""));
            let Some((tool, state)) = head.split_once('\t') else {
                continue;
            };
            let line = |state: String| QuickActionItem {
                id: tool.into(),
                lasting_key: None,
                label: tool.into(),
                state,
                tone: QuickActionTone::Quiet,
                detail: String::new(),
                command: None,
                group: None,
                place: None,
                inside_of: None,
                folders: ItemFolders::NONE,
                project: None,
                kind: None,
                needs_user: false,
                panel_detail: None,
                listens: false,
                is_active: false,
                actions: vec![],
            };
            if state != "runs" {
                items.push(line(state.into()));
                continue;
            }
            match text.trim_end().rsplit_once("end\t") {
                Some((text, "0")) => {
                    let containers = text.lines().filter_map(|l| container(tool, l, host));
                    let before = items.len();
                    items.extend(containers);
                    if items.len() == before {
                        items.push(line("no containers".into()));
                    }
                }
                Some((text, _)) => {
                    let why = problem(text, ACCOUNT);
                    items.push(line(format!("not available: {why}")));
                }
                None => items.push(line("not available: no answer".into())),
            }
        }
        if items.is_empty() {
            return Err(format!("Docker and Podman: {NOT_FOUND}"));
        }
        let home = output.lines().find_map(|l| l.strip_prefix("home\t"));
        let devs = dev_containers(output);
        set_folders(&mut items, &devs);
        name_stacks(&mut items);
        mark_dev_containers(&mut items, &devs, home.unwrap_or_default());
        sort_groups(&mut items);
        let inside = inside::items(&items, &devs, output, from_inside, host);
        items.extend(inside);
        Ok(items)
    }

    fn script(&self, action: &QuickAction) -> Result<String, String> {
        action_script(SYSTEM_RUN, action)
    }

    fn opens(&self, action: &QuickAction) -> bool {
        action.label == TERMINAL || EDITORS.iter().any(|e| e.open_label() == action.label)
    }

    fn open(
        &self,
        action: &QuickAction,
        list: &str,
        ssh: (&str, &HostSettings, SshRoute),
    ) -> Result<Opening, String> {
        let (ssh_folder, host, route) = ssh;
        let items = self.items(list, &host.name)?;
        let item = items.iter().find(|i| i.id == action.item);
        if !item.is_some_and(|i| i.actions.iter().any(|a| a.label == action.label)) {
            return Err(format!("{} no longer runs.", action.title));
        }
        let (tool, id) = action.item.split_once('/').unwrap_or_default();
        let dev = dev_containers(list)
            .into_iter()
            .find(|d| d.container.tool == tool && d.container.id == id);
        if action.label == TERMINAL {
            let (container, folder) = match &dev {
                Some(dev) => (dev.container.clone(), dev.folder_inside()),
                None => {
                    let container = Container::from_tag(&format!("{tool}/{id}/"));
                    (container.ok_or("Not a container.")?, None)
                }
            };
            let remote = as_one_line(&container.terminal(folder.as_deref()));
            let command = terminal_line(ssh_folder, host, route, &remote)?;
            return Ok(Opening::Terminal { command });
        }
        let editor = EDITORS.iter().find(|e| e.open_label() == action.label);
        let editor = editor.ok_or("This is not a quick action.")?;
        let dev = dev.ok_or("Not a dev container.")?;
        let folder = dev
            .folder_inside()
            .ok_or("Its folder is not in the container.")?;
        let target = DevContainerTarget {
            host_folder: &dev.local_folder,
            config_file: dev.config_file.as_deref(),
            folder: &folder,
            ssh: &address_of(host, route)?,
        };
        Ok(Opening::Link {
            url: editor.dev_container_link(&target),
        })
    }

    fn result(&self, action: &QuickAction, success: bool, output: &str) -> QuickActionResult {
        if !success {
            return QuickActionResult::Failed(problem(output, ACCOUNT));
        }
        match verb(action).is_some_and(|v| v.shows_output) {
            true => QuickActionResult::Text(plain_text(output)),
            false => QuickActionResult::Done,
        }
    }
}

/// The home folder, then one block for each tool: a line with its state, and if it runs also its
/// containers, the lines of its dev containers, those with a container tool inside, and the exit status.
/// Nothing for a tool that is not there.
fn list_script(system_run: &str) -> String {
    // The dev containers only name their project: the list is there also if they fail.
    let command = format!(
        "if tool ps --all --no-trunc --format '{FORMAT}\t'\"$stack\"; then\n  {{\n{}\n  }} || true\n  {{\n{}\n  }} || true\nelse\n  false\nfi",
        dev_containers_command(),
        inside::seen_command()
    );
    let script = ask_each(system_run, &command);
    format!("printf 'home\\t%s\\n' \"$HOME\"\n{script}")
}

/// `command`: fixed `sh`. `tool` calls the tool with its options, and `$stack` is its `stack`,
/// `$top` its `top`.
fn ask_each(system_run: &str, command: &str) -> String {
    let find = find_program(PROGRAMS);
    let mut script = format!("system_run='{system_run}'\n{find}\n{PRELUDE}\n{ONLY_READS}\n");
    for tool in TOOLS {
        let Tool {
            name,
            program,
            runs,
            is_installed,
            idle,
            options,
            stack,
            top,
        } = tool;
        script += &format!(
            r#"
if {runs}; then
  if program=$(find_program {program}); then
    printf '\ntool\t{name}\truns\n'
    tool() {{ call "$program" {options} "$@"; }}
    stack='{stack}'
    top='{top}'
    {command}
    printf '\nend\t%s\n' "$?"
  else
    printf '\ntool\t{name}\t{NOT_FOUND}\n'
  fi
elif {is_installed}; then
  printf '\ntool\t{name}\t{idle}\n'
fi
"#
        );
    }
    script
}

/// The Compose stack and its folder come after it.
const FORMAT: &str = "{{.ID}}\t{{.State}}\t{{.Names}}\t{{.Image}}\t{{.Status}}";

fn container(tool: &str, line: &str, host: &str) -> Option<QuickActionItem> {
    let parts: Vec<&str> = line.split('\t').collect();
    let &[id, state, name, image, status, ref stack @ ..] = &parts[..] else {
        return None;
    };
    let (stack, stack_folder) = match stack {
        [] => (None, None),
        [stack, folder] => (Some(stack), Some(folder)),
        // A folder with a tab in its name is left out.
        [stack, ..] => (Some(stack), None),
    };
    let stack = stack.filter(|s| !s.is_empty());
    let stack_folder = stack.and(stack_folder).filter(|f| !f.is_empty());
    if !is_id(id) {
        return None;
    }
    let verbs: &[Verb] = match state {
        "running" | "paused" | "restarting" => &[STOP, RESTART, LOG],
        "exited" | "created" | "stopped" | "configured" | "initialized" => &[START, LOG],
        _ => &[LOG],
    };
    let item = format!("{tool}/{id}");
    let action = |verb: &Verb| QuickAction {
        section: Containers.title().into(),
        item: item.clone(),
        label: verb.label.into(),
        title: name.into(),
        question: verb
            .asks
            .then(|| format!("{} the container {name} on {host}?", verb.label)),
        command: None,
    };
    let mut actions: Vec<_> = verbs.iter().map(action).collect();
    if state == "running" {
        actions.push(QuickAction {
            label: TERMINAL.into(),
            ..action(&LOG)
        });
    }
    let is_active = matches!(state, "running" | "paused" | "restarting");
    // From the health check of the container.
    let is_unhealthy = state == "running" && status.contains("(unhealthy)");
    let tone = match state {
        _ if is_unhealthy => QuickActionTone::Failed,
        "running" | "restarting" => QuickActionTone::Working,
        _ => QuickActionTone::Quiet,
    };
    let details = [tool, image].into_iter().filter(|d| !d.is_empty());
    Some(QuickActionItem {
        label: name.into(),
        state: if status.is_empty() { state } else { status }.into(),
        tone,
        detail: details.collect::<Vec<_>>().join(", "),
        command: None,
        group: stack.map(|s| s.to_string()),
        place: None,
        inside_of: None,
        folders: ItemFolders::Same(stack_folder.iter().map(|f| f.to_string()).collect()),
        project: None,
        kind: Some(ItemKind::Container),
        needs_user: state == "restarting" || is_unhealthy,
        panel_detail: None,
        listens: false,
        is_active,
        actions,
        // A recreated container keeps its name, not its id. Each tool has its own names.
        lasting_key: Some(format!("{tool}/{name}")),
        id: item,
    })
}

/// A whole stack is in one project: that of its dev container if it has one, otherwise the folder in its
/// label. Before `name_stacks`. The mounts of any other container would only be a guess.
fn set_folders(items: &mut [QuickActionItem], devs: &[DevContainer]) {
    let mut stacks: BTreeMap<_, [BTreeSet<String>; 2]> = BTreeMap::new();
    let stack_of = |i: &QuickActionItem| Some((i.group.clone()?, tool_of(i)));
    for item in &mut *items {
        let dev = devs.iter().find(|d| d.is(item));
        let Some(stack) = stack_of(item) else {
            let folder = dev.map(|d| d.local_folder.clone());
            item.folders = ItemFolders::First(folder.into_iter().collect());
            continue;
        };
        let [of_devs, of_labels] = stacks.entry(stack).or_default();
        of_devs.extend(dev.map(|d| d.local_folder.clone()));
        of_labels.extend(item.folders.all().iter().cloned());
    }
    for item in items {
        let found = stack_of(item).and_then(|stack| stacks.get(&stack));
        if let Some([of_devs, of_labels]) = found {
            let folders = if of_devs.is_empty() {
                of_labels
            } else {
                of_devs
            };
            item.folders = ItemFolders::Same(folders.iter().cloned().collect());
        }
    }
}

/// `name` of its tool.
fn tool_of(item: &QuickActionItem) -> String {
    item.id.split('/').next().unwrap_or_default().into()
}

/// For the user: the group of the dev containers without a Compose stack.
pub(super) const DEV_CONTAINERS: &str = "Dev containers";

/// Two tools can each have a stack of the same name, and these are not one group. So the tool is added
/// where the name alone is not clear.
fn name_stacks(items: &mut [QuickActionItem]) {
    let stacks: BTreeSet<_> = items
        .iter()
        .filter_map(|i| Some((i.group.clone()?, tool_of(i))))
        .collect();
    for item in items {
        let Some(stack) = &item.group else { continue };
        let same = stacks.iter().filter(|(s, _)| s == stack).count();
        if same > 1 || stack == DEV_CONTAINERS {
            item.group = Some(format!("{stack} ({})", tool_of(item)));
        }
    }
}

/// The app shows the groups in the order of the items. The tools list the newest container first, so
/// without this a stack would move each time one of its containers is made again. First what has no
/// group, then the stacks that run, the others, and the dev containers.
fn sort_groups(items: &mut [QuickActionItem]) {
    let active: BTreeSet<_> = items
        .iter()
        .filter(|i| i.is_active)
        .filter_map(|i| i.group.clone())
        .collect();
    items.sort_by_cached_key(|i| {
        let rank = match &i.group {
            None => 0,
            Some(g) if g == DEV_CONTAINERS => 3,
            Some(g) if active.contains(g) => 1,
            Some(_) => 2,
        };
        (rank, i.group.clone())
    });
}

/// A dev container says which project it is for, with the folder that names the project's tasks, and
/// its random name. Its image is left out: VS Code makes it and names it after a hash. One that is part of
/// a Compose stack stays with its stack.
fn mark_dev_containers(items: &mut [QuickActionItem], devs: &[DevContainer], home: &str) {
    for item in items {
        let Some(dev) = devs.iter().find(|d| d.is(item)) else {
            continue;
        };
        let folder = project_folders::short(&dev.local_folder, home);
        item.kind = Some(ItemKind::DevContainer);
        item.detail = format!("for {folder}, {}", dev.container.tool);
        item.group.get_or_insert(DEV_CONTAINERS.into());
        // Its name is random, and VS Code makes it again for the same folder.
        item.lasting_key = Some(format!("dev container {}", dev.local_folder));
        // Only as the user that VS Code uses in it.
        if dev.has_unknown_user {
            item.actions.retain(|a| a.label != TERMINAL);
        }
        if dev.is_running && dev.folder_inside().is_some() {
            for editor in EDITORS {
                item.actions.push(QuickAction {
                    section: Containers.title().into(),
                    item: item.id.clone(),
                    label: editor.open_label(),
                    title: item.label.clone(),
                    question: None,
                    command: None,
                });
            }
        }
    }
}

/// `sh` for the host's login shell: it runs `script`, which can be long, with no quoting that some
/// shell would read differently.
fn as_one_line(script: &str) -> String {
    format!(
        "sh -c 'eval \"$(printf %s {} | base64 -d)\"'",
        base64(script.as_bytes())
    )
}

/// In the container: the login shell of its user, else `sh`.
const LOGIN_SHELL: &str = r#"user=$(id -un 2>/dev/null)
shell=$(getent passwd "$user" 2>/dev/null | cut -d: -f7)
[ -n "$shell" ] || shell=$(grep "^$user:" /etc/passwd 2>/dev/null | cut -d: -f7)
[ -x "$shell" ] || shell=/bin/sh
exec "$shell" -l"#;

/// VS Code gives each dev container the folder on the host that it was made for.
const LOCAL_FOLDER: &str = "devcontainer.local_folder";

/// For `inspect`: a line for the container, one for its `devcontainer.json`, one for each mount, and its
/// settings as one JSON text.
const DEV_CONTAINER_FORMAT: &str = "dev container\t{{.Id}}\t{{.State.Running}}\t{{.Name}}\t\
     {{index .Config.Labels \"devcontainer.local_folder\"}}\n\
     config\t{{index .Config.Labels \"devcontainer.config_file\"}}\n\
     {{range .Mounts}}mount\t{{.Source}}\t{{.Destination}}\n{{end}}\
     metadata\t{{json (index .Config.Labels \"devcontainer.metadata\")}}";

/// The dev containers of the tools that run, also the stopped ones. Only reads.
pub(super) fn dev_containers_script() -> String {
    ask_each(SYSTEM_RUN, &dev_containers_command())
}

/// `sh` for `ask_each`: the lines that `dev_containers` reads.
fn dev_containers_command() -> String {
    format!(
        r#"if out=$(tool ps --all --quiet --no-trunc --filter label={LOCAL_FOLDER}); then
      ids=$(printf '%s\n' "$out" | grep -xE '[0-9a-f]{{12,64}}')
      [ -z "$ids" ] || tool container inspect --format '{DEV_CONTAINER_FORMAT}' $ids
    else
      printf '%s\n' "$out"; false
    fi"#
    )
}

/// A container that VS Code made for a project. Pilotlight never creates or builds one.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct DevContainer {
    pub container: Container,
    /// For the user.
    pub name: String,
    pub is_running: bool,
    /// The folder on the host that it was made for.
    pub local_folder: String,
    /// Its `devcontainer.json` on the host, if the container says.
    pub config_file: Option<String>,
    /// Each a folder of the host, and where it is in the container.
    pub mounts: Vec<(String, String)>,
    /// Pilotlight cannot tell which user VS Code uses in it, so nothing runs there.
    pub has_unknown_user: bool,
}

impl DevContainer {
    fn is(&self, item: &QuickActionItem) -> bool {
        item.id == format!("{}/{}", self.container.tool, self.container.id)
    }

    /// The folder on the host for `inside`, a folder in the container, through the deepest mount.
    pub fn folder_outside(&self, inside: &str) -> Option<String> {
        let of_mount = |(from, to): &(String, String)| {
            let to = to.trim_end_matches('/');
            let rest = inside.strip_prefix(to)?;
            let is_inside = rest.is_empty() || rest.starts_with('/');
            is_inside.then(|| (to.len(), format!("{}{rest}", from.trim_end_matches('/'))))
        };
        let found = self.mounts.iter().filter_map(of_mount);
        found.max_by_key(|m| m.0).map(|(_, folder)| folder)
    }

    /// Of an item in the container whose folder there is `inside`: this folder on the host, and if that
    /// says nothing, the one that the container was made for.
    pub fn folders_of(&self, inside: &str) -> Vec<String> {
        let folder = self.folder_outside(inside);
        folder
            .into_iter()
            .chain([self.local_folder.clone()])
            .collect()
    }

    /// Where `local_folder` is in the container, through the deepest mount that holds it.
    pub fn folder_inside(&self) -> Option<String> {
        let inside_mount = |(from, to): &(String, String)| {
            let from = from.trim_end_matches('/');
            let rest = self.local_folder.strip_prefix(from)?;
            let is_inside = rest.is_empty() || rest.starts_with('/');
            is_inside.then(|| (from.len(), format!("{}{rest}", to.trim_end_matches('/'))))
        };
        let (_, folder) = self
            .mounts
            .iter()
            .filter_map(inside_mount)
            .max_by_key(|m| m.0)?;
        Some(if folder.is_empty() {
            "/".into()
        } else {
            folder
        })
    }
}

/// Reads the output of `dev_containers_script`.
pub(super) fn dev_containers(output: &str) -> Vec<DevContainer> {
    let mut found: Vec<DevContainer> = Vec::new();
    // Each block starts a line, and the first one may also start the output.
    let output = format!("\n{output}");
    for part in output.split("\ntool\t").skip(1) {
        let Some((tool, text)) = part.split_once("\truns\n") else {
            continue;
        };
        let Some(tool) = TOOLS.iter().find(|t| t.name == tool) else {
            continue;
        };
        let start = found.len();
        for line in text.lines() {
            let parts: Vec<_> = line.split('\t').collect();
            match (&parts[..], found[start..].last_mut()) {
                (["dev container", id, running, name, folder], _) if is_id(id) => {
                    found.push(DevContainer {
                        container: Container {
                            tool: tool.name,
                            id: id.to_string(),
                            user: None,
                        },
                        name: name.trim_start_matches('/').into(),
                        is_running: *running == "true",
                        local_folder: folder.trim_end_matches('/').into(),
                        config_file: None,
                        mounts: vec![],
                        has_unknown_user: false,
                    })
                }
                (["config", file], Some(last)) if file.starts_with('/') => {
                    last.config_file = Some(file.to_string())
                }
                (["mount", from, to], Some(last)) => {
                    last.mounts.push((from.to_string(), to.to_string()))
                }
                (["metadata", json], Some(last)) => match user_of(json) {
                    Ok(user) => last.container.user = user,
                    Err(()) => last.has_unknown_user = true,
                },
                _ => {}
            }
        }
    }
    found.retain(|c| c.local_folder.starts_with('/'));
    found
}

/// The user that VS Code uses in the container, from the settings that it keeps in a label: a list,
/// and the last one wins. None = the container's own default.
fn user_of(json: &str) -> Result<Option<String>, ()> {
    let text: String = serde_json::from_str(json).map_err(|_| ())?;
    if text.is_empty() {
        return Ok(None);
    }
    let settings: serde_json::Value = serde_json::from_str(&text).map_err(|_| ())?;
    let settings = match settings {
        serde_json::Value::Array(list) => list,
        one => vec![one],
    };
    let find = |key: &str| {
        settings
            .iter()
            .rev()
            .find_map(|s| s.get(key).and_then(|v| v.as_str()))
    };
    match find("remoteUser").or_else(|| find("containerUser")) {
        None => Ok(None),
        Some(user) if is_user(user) => Ok(Some(user.into())),
        Some(_) => Err(()),
    }
}

/// A name or a number, maybe with a group. Goes into a script, so nothing else is accepted.
fn is_user(user: &str) -> bool {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | ':');
    (1..=64).contains(&user.len()) && !user.starts_with('-') && user.chars().all(is_plain)
}

/// A container on the host, and the user that scripts in it run as.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Container {
    /// `name` of its tool.
    tool: &'static str,
    id: String,
    /// None = the container's own default.
    user: Option<String>,
}

impl Container {
    /// Names it in the `id` of an item: `TOOL/ID/USER`. `from_tag` reads it.
    pub fn tag(&self) -> String {
        let user = self.user.as_deref().unwrap_or_default();
        format!("{}/{}/{user}", self.tool, self.id)
    }

    /// Only what `tag` makes.
    pub fn from_tag(tag: &str) -> Option<Container> {
        let mut parts = tag.split('/');
        let (tool, id, user) = (parts.next()?, parts.next()?, parts.next()?);
        let tool = TOOLS.iter().find(|t| t.name == tool)?;
        let user = (!user.is_empty()).then(|| user.to_string());
        let is_fine = parts.next().is_none() && is_id(id) && user.as_deref().is_none_or(is_user);
        is_fine.then(|| Container {
            tool: tool.name,
            id: id.into(),
            user,
        })
    }

    /// `sh` that runs `script` once in the container, as its user, if it is a running dev container and
    /// its tool runs. `script` may end with `return`. Its output and errors come out together.
    pub fn exec(&self, script: &str) -> String {
        let (tool, id) = (self.tool(), &self.id);
        let user = match &self.user {
            Some(user) => format!(" --user '{user}'"),
            None => String::new(),
        };
        let inner = quote(&format!("main() {{\n{script}\n}}\nmain"));
        format!(
            r#"{start}
tool() {{ call "$program" {options} "$@"; }}
case $(tool container inspect --format '{{{{.State.Running}}}} {{{{index .Config.Labels "{LOCAL_FOLDER}"}}}}' '{id}') in
  'true '?*) ;;
  *) echo 'its dev container does not run'; return 1 ;;
esac
tool exec{user} '{id}' sh -c {inner} sh"#,
            start = tool_start(SYSTEM_RUN, tool, EXEC),
            options = tool.options,
        )
    }

    /// `sh` for a list that goes on after it, whatever happened. It prints a line with `ANSWER`, the
    /// tag and `name`, the name for the user. Then what `script` printed in the container, after a line
    /// `ANSWERED`. If it did not get that far, a line `NO_ANSWER` and the end of what came back, each
    /// line after a space.
    pub fn list_in(&self, name: &str, script: &str) -> String {
        let name: String = name.chars().filter(|c| !c.is_control()).collect();
        format!(
            r#"printf '\n{ANSWER}\t%s\t%s\n' {tag} {name}
inside() {{
{exec}
}}
answer=$(inside 2>&1)
if printf '%s\n' "$answer" | grep -qx '{ANSWERED}'; then
  printf '%s\n' "$answer"
else
  echo '{NO_ANSWER}'
  printf '%s\n' "$answer" | tail -n 5 | sed 's/^/ /'
fi
"#,
            tag = quote(&self.tag()),
            name = quote(&name),
            exec = self.exec(&format!("echo '{ANSWERED}'\n{script}")),
        )
    }

    /// `sh` that starts the container, if its tool runs.
    pub fn start_script(&self) -> String {
        let tool = self.tool();
        format!(
            "{}\ncall \"$program\" {} {} '{}'",
            tool_start(SYSTEM_RUN, tool, CHANGES),
            tool.options,
            START.command,
            self.id
        )
    }

    /// `sh` for a terminal on the host: a shell in the container, if it runs, as `user` and in `folder`.
    /// The terminal's input goes to the shell. Nothing else runs in the container.
    fn terminal(&self, folder: Option<&str>) -> String {
        let tool = self.tool();
        let user = match &self.user {
            Some(user) => format!(" --user '{user}'"),
            None => String::new(),
        };
        let folder = folder.map(|f| format!(" --workdir {}", quote(f)));
        format!(
            r#"main() {{
{start}
case $(call "$program" {options} container inspect --format '{{{{.State.Running}}}}' '{id}') in
  true) ;;
  *) echo 'The container does not run.'; return 1 ;;
esac
exec env -i HOME="$HOME" PATH="$PATH" XDG_RUNTIME_DIR="$user_run" TERM="${{TERM:-xterm-256color}}" \
  ${{bus:+"DBUS_SESSION_BUS_ADDRESS=$bus"}} "$program" {options} exec -it{user}{folder} '{id}' sh -c {shell}
}}
main"#,
            start = tool_start(SYSTEM_RUN, tool, EXEC),
            options = tool.options,
            id = self.id,
            folder = folder.unwrap_or_default(),
            shell = quote(LOGIN_SHELL),
        )
    }

    fn tool(&self) -> &'static Tool {
        TOOLS.iter().find(|t| t.name == self.tool).unwrap()
    }
}

/// The lines of `list_in`.
pub(super) const ANSWER: &str = "in dev container";
pub(super) const ANSWERED: &str = "answered";
pub(super) const NO_ANSWER: &str = "no answer";

/// The `id` of an item without its container, and the container if it has one. `item` as from `in_item`.
pub(super) fn place_of(item: &str) -> Option<(&str, Option<Container>)> {
    match item.split_once('@') {
        None => Some((item, None)),
        Some((rest, tag)) => Some((rest, Some(Container::from_tag(tag)?))),
    }
}

/// `script` itself on the host, or `exec` of it in the container.
pub(super) fn in_place(script: String, place: Option<&Container>) -> String {
    match place {
        None => script,
        Some(container) => container.exec(&script),
    }
}

/// The `id` of an item, with the container where it is.
pub(super) fn in_item(id: &str, container: Option<&Container>) -> String {
    match container {
        None => id.into(),
        Some(container) => format!("{id}@{}", container.tag()),
    }
}

/// Goes into a script, so nothing else is accepted.
fn is_id(id: &str) -> bool {
    (12..=64).contains(&id.len()) && id.chars().all(|c| c.is_ascii_hexdigit())
}

/// Looks again whether the tool runs: it may have stopped since the list.
fn action_script(system_run: &str, action: &QuickAction) -> Result<String, String> {
    let unknown = || format!("{:?} is not a quick action for containers.", action.label);
    let verb = verb(action).ok_or_else(unknown)?;
    let (item, outer) = place_of(&action.item).ok_or_else(unknown)?;
    if let Some(outer) = outer {
        return inside::action_script(system_run, item, &outer, &verb).ok_or_else(unknown);
    }
    let (name, id) = item.split_once('/').ok_or_else(unknown)?;
    let tool = TOOLS.iter().find(|t| t.name == name).ok_or_else(unknown)?;
    if !is_id(id) {
        return Err(unknown());
    }
    let bus = match verb.shows_output {
        true => ONLY_READS,
        false => CHANGES,
    };
    Ok(format!(
        "{}\n{}",
        tool_start(system_run, tool, bus),
        call_verb(tool.options, &verb, id)
    ))
}

/// `sh` that ends with `return`. `call` and `$program` are there already.
fn call_verb(options: &str, verb: &Verb, id: &str) -> String {
    // 100 lines can still be long. The end of them matters most.
    format!(
        r#"output=$(call "$program" {options} {command} '{id}')
status=$?
printf '%s\n' "$output" | tail -c 200000
return "$status""#,
        command = verb.command
    )
}

/// `sh` that finds the program of the tool if the tool runs, and otherwise returns 1. `bus` is
/// `ONLY_READS`, `CHANGES` or `EXEC`.
fn tool_start(system_run: &str, tool: &Tool, bus: &str) -> String {
    let Tool {
        name,
        program,
        runs,
        idle,
        ..
    } = tool;
    format!(
        r#"system_run='{system_run}'
{find}
{PRELUDE}
{bus}
if ! {runs}; then echo '{name}: {idle}'; return 1; fi
if ! program=$(find_program {program}); then echo '{name}: {NOT_FOUND}'; return 1; fi"#,
        find = find_program(PROGRAMS),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn action(item: &str, label: &str) -> QuickAction {
        QuickAction {
            section: "Containers".into(),
            item: item.into(),
            label: label.into(),
            title: "db".into(),
            question: None,
            command: None,
        }
    }

    #[test]
    fn offers_what_fits_the_state_of_each_container() {
        let output = format!(
            "\ntool\tDocker\truns\na warning\n\
             {ID}\trunning\tdb\tpostgres:17\tUp 3 hours\n\
             {ID}\texited\told\talpine\tExited (0) 2 days ago\n\
             --help\trunning\tbad\talpine\tUp 3 hours\n\
             \nend\t0\n\
             \ntool\tPodman\tnot used since the start of the host\n"
        );
        let items = Containers.items(&output, "laptop").unwrap();
        let labels = |i: &QuickActionItem| {
            let labels: Vec<_> = i.actions.iter().map(|a| a.label.clone()).collect();
            labels.join(" ")
        };
        let rows: Vec<_> = items
            .iter()
            .map(|i| {
                (
                    i.label.as_str(),
                    i.state.as_str(),
                    i.detail.as_str(),
                    labels(i),
                )
            })
            .collect();
        let expected = [
            (
                "db",
                "Up 3 hours",
                "Docker, postgres:17",
                "Stop Restart Log Terminal",
            ),
            (
                "old",
                "Exited (0) 2 days ago",
                "Docker, alpine",
                "Start Log",
            ),
            ("Podman", "not used since the start of the host", "", ""),
        ];
        assert_eq!(rows, expected.map(|(a, b, c, d)| (a, b, c, d.to_string())));
        let active: Vec<_> = items.iter().map(|i| i.is_active).collect();
        assert_eq!(active, [true, false, false]);
        let tone = |state: &str, status: &str| {
            let line = format!("{ID}\t{state}\tdb\talpine\t{status}");
            container("Docker", &line, "laptop").unwrap().tone
        };
        assert_eq!(tone("running", "Up 3 hours"), QuickActionTone::Working);
        let unhealthy = tone("running", "Up 3 hours (unhealthy)");
        assert_eq!(unhealthy, QuickActionTone::Failed);
        // Also after a normal stop, the exit code is often not 0.
        assert_eq!(tone("exited", "Exited (137)"), QuickActionTone::Quiet);
        let questions: Vec<_> = items[0].actions.iter().map(|a| &a.question).collect();
        let stop = Some("Stop the container db on laptop?".to_string());
        let restart = Some("Restart the container db on laptop?".to_string());
        assert_eq!(questions, [&stop, &restart, &None, &None]);
        assert!(items[1].actions.iter().all(|a| a.question.is_none()));
    }

    #[test]
    fn says_why_there_are_no_containers() {
        let detail = |output: &str| Containers.items(output, "laptop").unwrap()[0].state.clone();
        let closed = "\ntool\tDocker\truns\npermission denied while trying to connect to the \
                      docker API at unix:///run/docker.sock\n\nend\t1\n";
        let text = "not available: this SSH account has no access to it";
        assert_eq!(detail(closed), text);
        assert_eq!(detail("\ntool\tDocker\truns\n\nend\t0\n"), "no containers");
        let none = Containers.items("", "laptop").unwrap_err();
        assert!(none.contains("not found on this host"), "{none}");
    }

    #[test]
    fn says_which_project_a_dev_container_is_for() {
        let other = ID.replace('0', "f");
        let output = format!(
            "home\t/home/me\n\
             \ntool\tPodman\truns\n\
             {ID}\trunning\trecursing_hugle\tlocalhost/vsc-web-1a2b-uid\tUp 2 hours\n\
             {other}\trunning\tdb\tpostgres:17\tUp 3 hours\n\
             dev container\t{ID}\ttrue\t/recursing_hugle\t/home/me/code/web\n\
             mount\t/home/me/code/web\t/workspaces/web\n\
             \nend\t0\n"
        );
        let items = Containers.items(&output, "laptop").unwrap();
        let rows: Vec<_> = items
            .iter()
            .map(|i| (i.label.as_str(), i.detail.as_str(), i.group.as_deref()))
            .collect();
        let expected = [
            ("db", "Podman, postgres:17", None),
            (
                "recursing_hugle",
                "for ~/code/web, Podman",
                Some("Dev containers"),
            ),
        ];
        assert_eq!(rows, expected);
        // The actions of any container, and it opens in an IDE.
        let labels: Vec<_> = items[1].actions.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Stop",
                "Restart",
                "Log",
                "Terminal",
                "Open in VS Code",
                "Open in VS Code Insiders",
                "Open in Cursor"
            ]
        );
    }

    #[test]
    fn groups_the_containers_of_a_compose_stack() {
        let id = |c: &str| ID.replace('0', c);
        let (app, db, old, dev) = (id("a"), id("b"), id("c"), id("d"));
        let output = format!(
            "home\t/home/me\n\
             \ntool\tDocker\truns\n\
             {dev}\trunning\tadmiring_wu\tvsc-api\tUp 1 hour\t\n\
             {old}\texited\tblog-web-1\tnginx\tExited (0) 2 days ago\tblog\n\
             {app}\trunning\tshop-app-1\tvsc-shop\tUp 2 hours\tshop\n\
             {ID}\trunning\tplain\talpine\tUp 3 hours\t\n\
             {db}\texited\tshop-db-1\tpostgres:17\tExited (0) 1 hour ago\tshop\n\
             dev container\t{app}\ttrue\t/shop-app-1\t/home/me/shop\n\
             mount\t/home/me/shop\t/workspaces/shop\n\
             dev container\t{dev}\ttrue\t/admiring_wu\t/home/me/api\n\
             \nend\t0\n"
        );
        let rows = |output: &str| -> Vec<(String, Option<String>)> {
            let items = Containers.items(output, "laptop").unwrap();
            items.into_iter().map(|i| (i.label, i.group)).collect()
        };
        let row = |name: &str, group: Option<&str>| (name.into(), group.map(String::from));
        let expected = [
            row("plain", None),
            // It runs, also if only in part.
            row("shop-app-1", Some("shop")),
            row("shop-db-1", Some("shop")),
            row("blog-web-1", Some("blog")),
            row("admiring_wu", Some("Dev containers")),
        ];
        assert_eq!(rows(&output), expected);
        // A dev container in a stack is still one.
        let items = Containers.items(&output, "laptop").unwrap();
        assert_eq!(items[1].detail, "for ~/shop, Docker");
        assert!(items[1]
            .actions
            .iter()
            .any(|a| a.label == "Open in VS Code"));

        let both = format!(
            "\ntool\tDocker\truns\n{app}\trunning\tweb-1\tnginx\tUp\tweb\n\
             {old}\trunning\tx\tnginx\tUp\tDev containers\n\nend\t0\n\
             \ntool\tPodman\truns\n{db}\trunning\tweb_1\tnginx\tUp\tweb\n\nend\t0\n"
        );
        let expected = [
            row("x", Some("Dev containers (Docker)")),
            row("web-1", Some("web (Docker)")),
            row("web_1", Some("web (Podman)")),
        ];
        assert_eq!(rows(&both), expected);
    }

    #[test]
    fn only_a_container_in_trouble_needs_the_user() {
        for (state, status, expected) in [
            ("running", "Up 1 hour (healthy)", false),
            ("running", "Up 1 hour (unhealthy)", true),
            ("restarting", "Restarting (1) 5 seconds ago", true),
            ("exited", "Exited (1) 2 hours ago", false),
        ] {
            let line = format!("{ID}\t{state}\tdb\tpostgres\t{status}");
            let item = container("Docker", &line, "laptop").unwrap();
            assert_eq!(item.needs_user, expected, "{status}");
        }
    }

    #[test]
    fn a_stack_is_where_its_dev_container_or_its_label_says() {
        use ItemFolders::{First, Same};
        let id = |c: &str| ID.replace('0', c);
        let (app, db, blog, old, alone, dev) =
            (id("a"), id("b"), id("c"), id("d"), id("e"), id("f"));
        let output = format!(
            "home\t/home/me\n\
             \ntool\tDocker\truns\n\
             {app}\trunning\tapp\tx\tUp\tshop\t/home/me/shop/.devcontainer\n\
             {db}\trunning\tdb\tx\tUp\tshop\t/home/me/shop/.devcontainer\n\
             {blog}\trunning\tblog\tx\tUp\tblog\t/home/me/blog\n\
             {old}\texited\told\tx\tExited\tblog\t/home/me/old blog\n\
             {ID}\trunning\thook\tx\tUp\tblog\t\n\
             {alone}\trunning\talone\tx\tUp\t\t/home/me/blog\n\
             {dev}\trunning\twu\tx\tUp\t\t\n\
             dev container\t{app}\ttrue\t/app\t/home/me/shop\n\
             dev container\t{dev}\ttrue\t/wu\t/home/me/api\n\
             \nend\t0\n\
             \ntool\tPodman\truns\n\
             {ID}\trunning\tother\tx\tUp\tblog\t/srv/blog\n\nend\t0\n"
        );
        let items = Containers.items(&output, "laptop").unwrap();
        let folders = |name: &str| {
            items
                .iter()
                .find(|i| i.label == name)
                .unwrap()
                .folders
                .clone()
        };
        let all = |folders: &[&str]| folders.iter().map(|f| f.to_string()).collect::<Vec<_>>();
        // Its database has no folder of its own that says so.
        for name in ["app", "db"] {
            assert_eq!(folders(name), Same(all(&["/home/me/shop"])), "{name}");
        }
        for name in ["blog", "old", "hook"] {
            assert_eq!(
                folders(name),
                Same(all(&["/home/me/blog", "/home/me/old blog"])),
                "{name}"
            );
        }
        assert_eq!(folders("other"), Same(all(&["/srv/blog"])));
        assert_eq!(folders("alone"), ItemFolders::NONE);
        assert_eq!(folders("wu"), First(all(&["/home/me/api"])));
    }

    #[test]
    fn opens_only_what_still_runs() {
        let output = format!(
            "home\t/home/me\n\
             \ntool\tPodman\truns\n\
             {ID}\trunning\trecursing_hugle\tlocalhost/vsc-web-1a2b-uid\tUp 2 hours\n\
             dev container\t{ID}\ttrue\t/recursing_hugle\t/home/me/code/web\n\
             config\t/home/me/code/web/.devcontainer/devcontainer.json\n\
             mount\t/home/me/code\t/workspaces\n\
             \nend\t0\n"
        );
        let host = HostSettings {
            id: "1".into(),
            name: "laptop".into(),
            ssh_name: Some("me@laptop".into()),
            ..Default::default()
        };
        let open = |label: &str, list: &str| {
            let action = QuickAction {
                title: "recursing_hugle".into(),
                ..action(&format!("Podman/{ID}"), label)
            };
            assert!(Containers.opens(&action));
            Containers.open(&action, list, ("/k", &host, SshRoute::Mesh))
        };
        let Ok(Opening::Link { url }) = open("Open in VS Code", &output) else {
            panic!("no link");
        };
        assert!(
            url.starts_with("vscode://vscode-remote/dev-container+"),
            "{url}"
        );
        assert!(url.ends_with("/workspaces/web"), "{url}");
        let Ok(Opening::Terminal { command }) = open("Terminal", &output) else {
            panic!("no terminal");
        };
        assert!(command.contains(" -t ") && command.contains(" -- me@laptop 'sh -c "));
        // Stopped since the list that the user saw.
        let stopped = output
            .replace("\trunning\t", "\texited\t")
            .replace("\ttrue\t", "\tfalse\t");
        for label in ["Open in VS Code", "Terminal"] {
            let e = open(label, &stopped).unwrap_err();
            assert_eq!(e, "recursing_hugle no longer runs.");
        }
        assert!(!Containers.opens(&action(&format!("Podman/{ID}"), "Stop")));
    }

    #[test]
    fn a_container_made_again_keeps_its_key() {
        let keys = |db: &str, dev: &str, dev_name: &str| {
            let output = format!(
                "home\t/home/me\n\
                 \ntool\tDocker\truns\n\
                 {dev}\trunning\t{dev_name}\tvsc-web-1a2b-uid\tUp 2 hours\n\
                 {db}\trunning\tdb\tpostgres:17\tUp 3 hours\n\
                 dev container\t{dev}\ttrue\t/{dev_name}\t/home/me/code/web\n\
                 \nend\t0\n"
            );
            let items = Containers.items(&output, "laptop").unwrap();
            items
                .iter()
                .filter_map(|i| i.lasting_key.clone())
                .collect::<Vec<_>>()
        };
        let before = keys(ID, &ID.replace('0', "f"), "recursing_hugle");
        // Also the random name of a dev container changes when it is made again.
        let after = keys(&ID.replace('0', "e"), &ID.replace('0', "d"), "admiring_wu");
        assert_eq!(before, after);
        assert_eq!(before, ["Docker/db", "dev container /home/me/code/web"]);
    }

    /// Tasks read the list with the empty lines left out, so it can start with the first tool.
    #[test]
    fn reads_the_dev_containers_of_the_first_tool_too() {
        let metadata = r#""[{\"remoteUser\":\"root\"},{\"remoteUser\":\"vscode\"}]""#;
        let output = format!(
            "tool\tDocker\truns\ndev container\t{ID}\ttrue\t/web\t/home/me/web/\n\
             mount\t/home/me/web\t/workspaces/web\nmetadata\t{metadata}\nend\t0\n"
        );
        let found = dev_containers(&output);
        assert_eq!(found.len(), 1, "{found:?}");
        let tag = format!("Docker/{ID}/vscode");
        assert_eq!(found[0].container.tag(), tag);
        assert_eq!(
            (found[0].name.as_str(), found[0].local_folder.as_str()),
            ("web", "/home/me/web")
        );
        let mount = ("/home/me/web".to_string(), "/workspaces/web".to_string());
        assert_eq!(found[0].mounts, [mount]);
    }

    #[test]
    fn refuses_what_is_not_on_the_list() {
        let item = format!("Docker/{ID}");
        assert!(Containers.script(&action(&item, "Stop")).is_ok());
        for (item, label) in [
            (item.as_str(), "rm"),
            ("Docker/x'; reboot; '", "Stop"),
            ("Docker/--all", "Stop"),
            ("Other/0123456789ab", "Stop"),
            ("0123456789ab", "Stop"),
        ] {
            let result = Containers.script(&action(item, label));
            assert!(result.is_err(), "{item} {label}");
        }
    }

    #[test]
    fn a_log_is_shown_without_terminal_codes() {
        let log = |success, text| Containers.result(&action("", "Log"), success, text);
        let shown = log(true, "\x1b[1;31mred\x1b[0m\té\r\n  two\n");
        assert_eq!(shown, QuickActionResult::Text("red\té\n  two".into()));
        let failed = log(false, "a warning\nError: no such container\n");
        let text = "Error: no such container";
        assert_eq!(failed, QuickActionResult::Failed(text.into()));
        // The last line of Docker has only the id.
        let start = "Error response from daemon: port is already allocated\nError: failed to start containers: 0123\n";
        let failed = Containers.result(&action("", "Start"), false, start);
        let text = "Error response from daemon: port is already allocated";
        assert_eq!(failed, QuickActionResult::Failed(text.into()));
    }

    /// The scripts themselves, with fake tools.
    #[cfg(target_os = "linux")]
    mod on_a_host {
        use super::*;
        use crate::test_dir::TestDir;
        use std::process::{Child, Command, Stdio};

        struct Host(TestDir);

        impl Host {
            fn new() -> Host {
                let dir = TestDir::new();
                std::fs::create_dir_all(dir.path("libpod/tmp")).unwrap();
                let tool = format!(
                    r#"echo "$(basename "$0") $*" >> "$HOME/calls"
[ -z "$DOCKER_HOST$CONTAINER_HOST" ] || echo "wrong host" >> "$HOME/calls"
case " $* " in
  *" ps "*) printf '{ID}\trunning\tdb\tpostgres\tUp 1 hour\n' ;;
  *" logs "*) echo out; echo err >&2 ;;
  *" inspect "*) cat "$HOME/running" 2>/dev/null ;;
  *" stop "*) echo 'Error: no' >&2; exit 125 ;;
esac"#
                );
                for name in ["docker", "podman"] {
                    dir.script(name, &tool);
                }
                // The name of the process is the name of the script.
                for name in ["dockerd", "catatonit"] {
                    dir.script(name, "read -r line");
                }
                let shell = r#"echo welcome
for name in docker dockerd podman; do echo "$HOME/$name"; done"#;
                dir.script("login-shell", shell);
                Host(dir)
            }

            fn start(&self, program: &str, pid_file: &str) -> Child {
                let child = Command::new(self.0.path(program))
                    .stdin(Stdio::piped())
                    .spawn()
                    .unwrap();
                std::fs::write(self.0.path(pid_file), child.id().to_string()).unwrap();
                child
            }

            fn run(&self, script: &str) -> (bool, String) {
                let script = format!("main() {{\n{script}\n}}\nmain");
                let out = Command::new("sh")
                    .args(["-c", &script])
                    .env("HOME", self.0.path(""))
                    .env("SHELL", self.0.path("login-shell"))
                    .env("XDG_RUNTIME_DIR", self.0.path(""))
                    .env("DOCKER_HOST", "tcp://elsewhere")
                    .env("CONTAINER_HOST", "tcp://elsewhere")
                    .output()
                    .unwrap();
                assert!(out.stderr.is_empty(), "{out:?}");
                let text = String::from_utf8(out.stdout).unwrap();
                (out.status.success(), text)
            }

            fn list(&self) -> Vec<(String, String)> {
                let (_, output) = self.run(&list_script(&self.0.path("system")));
                let items = Containers.items(&output, "laptop").unwrap();
                let row = |i: QuickActionItem| match i.detail.is_empty() {
                    true => (i.label, i.state),
                    false => (i.label, format!("{}, {}", i.state, i.detail)),
                };
                items.into_iter().map(row).collect()
            }

            fn act(&self, tool: &str, label: &str) -> QuickActionResult {
                let action = action(&format!("{tool}/{ID}"), label);
                let script = action_script(&self.0.path("system"), &action).unwrap();
                let (success, output) = self.run(&script);
                Containers.result(&action, success, &output)
            }

            /// The calls since the last time.
            fn calls(&self) -> String {
                let file = self.0.path("calls");
                let calls = std::fs::read_to_string(&file).unwrap_or_default();
                let _ = std::fs::remove_file(file);
                calls
            }
        }

        fn end(mut child: Child) {
            child.kill().unwrap();
            child.wait().unwrap();
        }

        #[test]
        fn a_tool_that_does_not_run_is_never_asked() {
            let host = Host::new();
            // Left over from a tool that has ended: the number belongs to another process.
            let other = std::process::id().to_string();
            std::fs::create_dir_all(host.0.path("system")).unwrap();
            for file in ["system/docker.pid", "docker.pid", "libpod/tmp/pause.pid"] {
                std::fs::write(host.0.path(file), &other).unwrap();
            }
            let expected = [
                ("Docker", "not running"),
                ("Podman", "not used since the start of the host"),
            ];
            assert_eq!(host.list(), expected.map(|(a, b)| (a.into(), b.into())));
            for label in ["Start", "Stop", "Restart", "Log"] {
                let failed = QuickActionResult::Failed("Docker: not running".into());
                assert_eq!(host.act("Docker", label), failed);
                let result = host.act("Podman", label);
                assert!(matches!(result, QuickActionResult::Failed(_)), "{result:?}");
            }
            assert_eq!(host.calls(), "");
        }

        #[test]
        fn runs_each_action_once_on_the_right_tool() {
            let host = Host::new();
            std::fs::create_dir_all(host.0.path("system")).unwrap();
            let docker = host.start("dockerd", "system/docker.pid");
            let podman = host.start("catatonit", "libpod/tmp/pause.pid");
            let db = |tool: &str| ("db".to_string(), format!("Up 1 hour, {tool}, postgres"));
            assert_eq!(host.list(), [db("Docker"), db("Podman")]);
            let calls = host.calls();
            let docker_stack = format!("{FORMAT}\t{DOCKER_STACK}\n");
            let podman_stack = format!("{FORMAT}\t{PODMAN_STACK}\n");
            assert!(calls.contains(&docker_stack), "{calls}");
            assert!(calls.contains(&podman_stack), "{calls}");

            let socket = format!("unix://{}/docker.sock", host.0.path("system"));
            let docker_call = |command: &str| {
                format!("docker --config /nonexistent --host {socket} {command} {ID}\n")
            };
            assert_eq!(host.act("Docker", "Start"), QuickActionResult::Done);
            assert_eq!(host.calls(), docker_call("start"));
            assert_eq!(host.act("Docker", "Restart"), QuickActionResult::Done);
            assert_eq!(host.calls(), docker_call("restart"));
            let failed = QuickActionResult::Failed("Error: no".into());
            assert_eq!(host.act("Docker", "Stop"), failed);
            assert_eq!(host.calls(), docker_call("stop"));
            let log = QuickActionResult::Text("out\nerr".into());
            assert_eq!(host.act("Podman", "Log"), log);
            let call = format!("podman --remote=false logs --tail 100 {ID}\n");
            assert_eq!(host.calls(), call);
            end(docker);
            end(podman);
        }

        #[test]
        fn the_terminal_opens_a_shell_only_in_a_running_container() {
            let host = Host::new();
            let podman = host.start("catatonit", "libpod/tmp/pause.pid");
            let container = Container::from_tag(&format!("Podman/{ID}/me")).unwrap();
            // As the host's login shell gets it.
            let line = as_one_line(&container.terminal(Some("/workspaces/my web")));
            assert!(
                !line.contains('\\') && line.matches('\'').count() == 2,
                "{line}"
            );
            let open = || {
                let out = Command::new("sh")
                    .args(["-c", &line])
                    .env("HOME", host.0.path(""))
                    .env("SHELL", host.0.path("login-shell"))
                    .env("XDG_RUNTIME_DIR", host.0.path(""))
                    .output()
                    .unwrap();
                (
                    out.status.success(),
                    String::from_utf8_lossy(&out.stdout).into_owned(),
                )
            };
            let inspect = format!(
                "podman --remote=false container inspect --format {{{{.State.Running}}}} {ID}\n"
            );

            std::fs::write(host.0.path("running"), "false\n").unwrap();
            assert_eq!(open(), (false, "The container does not run.\n".into()));
            assert_eq!(host.calls(), inspect);

            std::fs::write(host.0.path("running"), "true\n").unwrap();
            assert!(open().0);
            let calls = host.calls();
            let exec = format!(
                "podman --remote=false exec -it --user me --workdir /workspaces/my web {ID} sh -c {LOGIN_SHELL}\n"
            );
            assert_eq!(calls, format!("{inspect}{exec}"));
            end(podman);
        }
    }
}
