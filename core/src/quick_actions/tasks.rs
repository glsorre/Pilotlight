//! The tasks that a project defines itself, such as builds and dev servers: run one, see how it goes,
//! and stop it. Only in the project folders from Settings. A task runs detached, so it goes on when
//! the Mac sleeps or changes network.
//!
//! On the host, the last run of each task has a folder, `KEY` in `STATE`:
//! - `about`: what the app shows about it, and from the third line on its command
//! - `run`, `task`: the scripts. `task` is the task itself, and `run` watches it
//! - `id`, `pid`, `started`: the process of `run`, and its start in Unix time
//! - `log.2`, `log.1`, `log`: the output, the oldest part first
//! - `stopped`: exists if the user stopped it
//! - `end`: the exit code of the task, and the time. What it started can still run after that
//!
//! The tasks of a project with a dev container never run on the host. They are read and run only in
//! its running dev container, as the user that VS Code uses there, and their last runs are in that
//! user's home folder in the container. A stopped dev container can be started. Pilotlight never
//! creates or builds one.

mod mise;
mod package_json;
mod tasks_json;

use super::containers::{
    self, in_item, in_place, place_of, Container, DevContainer, ANSWER, ANSWERED,
};
use super::dev_servers::{on_ports, LISTENING};
use super::{
    find_program, is_recent, plain_text, project_folders, quote, ItemFolders, ItemKind, Plugin,
    QuickAction, QuickActionItem, QuickActionResult, QuickActionTone, ACCOUNT, NOT_FOUND,
    READ_LIMIT,
};
use crate::settings::HostSettings;
use crate::ssh::{run_script, Script};
use crate::ssh_route::SshRoute;
use crate::vitals::{duration, problem};
use crate::CoreError;
use std::collections::{BTreeSet, HashMap, HashSet};

/// What defines the tasks of a project. To support another one, add it to `TASK_RUNNERS`.
trait TaskRunner: Sync {
    /// Each is different, and never changes: the last runs on the hosts depend on it.
    fn name(&self) -> &'static str;
    /// `sh`, run in the project folder. If the project uses this runner, it calls `report`, with one
    /// word and what defines the tasks as its input. Only reads.
    fn list(&self) -> &'static str;
    /// Reads what `report` got. The error is for the user.
    fn tasks(&self, project: &Project, word: &str, text: &str) -> Result<Vec<Task>, String>;
}

const TASK_RUNNERS: &[&dyn TaskRunner] = &[
    &mise::Mise,
    &package_json::PackageJson,
    &tasks_json::TasksJson,
];

const PROGRAMS: &[&str] = &["mise", "npm", "pnpm", "yarn", "bun"];

struct Project<'a> {
    /// As it is in the settings, with the globs filled in.
    folder: &'a str,
    /// The same folder without links.
    real_folder: &'a str,
    is_mac: bool,
    /// Those of `PROGRAMS` that the host has.
    programs: &'a [&'a str],
}

struct Task {
    name: String,
    /// For the user: the tool that runs it.
    tool: &'static str,
    /// Exactly what it runs, for the user. If this changes, the user is asked again.
    command: String,
    /// Err = it cannot run, with the reason for the user.
    run: Result<Run, String>,
}

struct Run {
    /// One of `PROGRAMS`. `script` gets its path in `$program`.
    program: Option<&'static str>,
    /// For `sh`, in the project folder.
    script: String,
}

const RUN: &str = "Run";
/// The app reads it: the dev container is stopped.
const START: &str = "Start dev container";
const STOP: &str = "Stop";
const LOG: &str = "Log";

/// Pilotlight writes nowhere else on a host.
const STATE: &str = "$HOME/.local/state/pilotlight/tasks";

pub struct Tasks;

impl Plugin for Tasks {
    fn title(&self) -> &'static str {
        "Tasks"
    }

    fn list(&self, host: &HostSettings) -> Result<String, String> {
        if host.project_folders.is_empty() {
            return Err("add a project folder for this host in Settings".into());
        }
        Ok(list_script(&host.project_folders))
    }

    fn items(&self, output: &str, host: &str) -> Result<Vec<QuickActionItem>, String> {
        let listing = read(output);
        let mut items = Vec::new();
        let mut listed = HashSet::new();
        for found in &listing.found {
            if listed.insert(found.id.as_str()) {
                items.push(item(found, listing.runs.get(&found.id), listing.now, host));
            }
        }
        // Its task or its project is gone, but the user must still be able to stop it.
        for (key, run) in &listing.runs {
            if run.state.is_running() && !listed.contains(key.as_str()) {
                let found = Found {
                    id: key.clone(),
                    group: run.group.clone(),
                    folder: project_folders::long(&run.group, listing.home),
                    label: run.label.clone(),
                    task: Err("no longer in this project".into()),
                    place: place_of(key).and_then(|(_, place)| place),
                    place_name: None,
                    is_task: true,
                    can_start: false,
                };
                items.push(item(&found, Some(run), listing.now, host));
            }
        }
        match items.is_empty() {
            true => Err("no tasks in the project folders".into()),
            false => Ok(items),
        }
    }

    /// The tasks of the projects in running dev containers, read there.
    fn list_inside(&self, output: &str) -> Option<String> {
        let listing = read(output);
        let mut projects: Vec<(&DevContainer, Vec<(String, &str)>)> = Vec::new();
        for &project in &listing.in_dev_containers {
            let Inside::Runs(dev, inner) = inside(project, &listing.dev_containers) else {
                continue;
            };
            let shown = (inner, project.folder);
            match projects
                .iter_mut()
                .find(|(d, _)| d.container == dev.container)
            {
                Some((_, list)) => list.push(shown),
                None => projects.push((dev, vec![shown])),
            }
        }
        let scripts = projects.iter().map(|(dev, list)| {
            let calls = list
                .iter()
                .map(|(inner, shown)| format!("project {} {}", quote(inner), quote(shown)));
            let calls = calls.collect::<Vec<_>>().join("\n");
            let script = format!("{}\n{calls}", list_functions(false));
            dev.container.list_in(&dev.name, &script)
        });
        let script: String = scripts.collect();
        (!script.is_empty()).then_some(script)
    }

    fn needs_list(&self, action: &QuickAction) -> bool {
        action.label == RUN
    }

    fn script_from_list(
        &self,
        action: &QuickAction,
        list: &str,
        host: &str,
    ) -> Result<String, String> {
        let items = self.items(list, host).unwrap_or_default();
        if !items.iter().any(|i| i.actions.contains(action)) {
            return Err("it has changed since the list was read. Look at it again.".into());
        }
        let listing = read(list);
        let found = listing.found.iter().find(|f| f.id == action.item);
        match found.map(|f| (f, &f.task)) {
            Some((found, Ok((folder, task)))) => match &task.run {
                Ok(run) => {
                    let script = start_script(found, folder, &task.command, run);
                    Ok(in_place(script, found.place.as_ref()))
                }
                Err(e) => Err(e.clone()),
            },
            _ => Err("This is not a quick action for tasks.".into()),
        }
    }

    fn script(&self, action: &QuickAction) -> Result<String, String> {
        let wrong = || format!("{:?} is not a quick action for tasks.", action.label);
        let (key, place) = place_of(&action.item).ok_or_else(wrong)?;
        if !is_key(key) {
            return Err(wrong());
        }
        let script = match (action.label.as_str(), &place) {
            (STOP, _) => stop_script(key),
            (LOG, _) => log_script(key),
            (START, Some(container)) => return Ok(container.start_script()),
            _ => return Err(wrong()),
        };
        Ok(in_place(script, place.as_ref()))
    }

    fn result(&self, action: &QuickAction, success: bool, output: &str) -> QuickActionResult {
        if !success {
            return QuickActionResult::Failed(problem(output, ACCOUNT));
        }
        match action.label.as_str() {
            RUN => QuickActionResult::Started,
            LOG => QuickActionResult::Text(plain_text(output)),
            _ => QuickActionResult::Done,
        }
    }
}

/// A task that no longer runs.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct TaskEnd {
    /// `item` of its quick action.
    pub item: String,
    /// How it ended, for the user. None = the user stopped it, so there is nothing to tell.
    pub message: Option<String>,
}

/// Those of these tasks that no longer run. `items` are from actions with the result `Started`.
#[uniffi::export]
pub fn read_task_ends(
    ssh_folder: String,
    host: HostSettings,
    route: SshRoute,
    items: Vec<String>,
) -> Result<Vec<TaskEnd>, CoreError> {
    match run_script(&ssh_folder, &host, route, &ends_script(&items), READ_LIMIT) {
        Script::Finished { output, .. } => Ok(ends(&output, items)),
        Script::NotStarted(e) | Script::Lost(e) => Err(e.into()),
    }
}

/// The last runs on the host, and in the dev containers of these items.
fn ends_script(items: &[String]) -> String {
    let mut script = format!("{}\nlist_runs\n", state_functions());
    let mut seen = Vec::new();
    for (_, place) in items.iter().filter_map(|item| place_of(item)) {
        let Some(container) = place.filter(|c| !seen.contains(c)) else {
            continue;
        };
        let inner = format!("{}\nlist_runs", state_functions());
        script += &container.list_in("", &inner);
        seen.push(container);
    }
    script
}

fn ends(output: &str, items: Vec<String>) -> Vec<TaskEnd> {
    let Listing { runs, answered, .. } = read(output);
    let end = |item: String| {
        let place = place_of(&item).and_then(|(_, place)| place);
        let is_unknown = place.is_some_and(|c| !answered.contains(&c.tag()));
        let message = match runs.get(&item).map(|run| (run, &run.state)) {
            Some((_, State::Running)) => return None,
            None if is_unknown => Some(UNFOLLOWED.into()),
            None | Some((_, State::Stopped)) => None,
            Some((run, State::Ended { code, at } | State::Leftover { code, at })) => {
                let took = duration(at.saturating_sub(run.started));
                Some(format!("{} after {took}", how_it_ended(*code)))
            }
            Some((_, State::Lost)) => Some(LOST.into()),
        };
        Some(TaskEnd { item, message })
    };
    items.into_iter().filter_map(end).collect()
}

pub(super) const LOST: &str = "ended without a result, for example because the host restarted";
const UNFOLLOWED: &str = "result unknown: its dev container does not answer";

fn how_it_ended(code: u32) -> String {
    match code {
        0 => "succeeded".into(),
        _ => format!("failed with exit code {code}"),
    }
}

#[derive(Debug, PartialEq)]
pub(super) enum State {
    Running,
    /// It has ended, but something that it started still runs, such as a server in the background.
    Leftover {
        code: u32,
        at: u64,
    },
    Stopped,
    Ended {
        code: u32,
        at: u64,
    },
    Lost,
}

impl State {
    pub(super) fn is_running(&self) -> bool {
        matches!(self, State::Running | State::Leftover { .. })
    }
}

pub(super) struct LastRun {
    pub(super) started: u64,
    pub(super) state: State,
    pub(super) group: String,
    pub(super) label: String,
    pub(super) command: String,
    /// On which it listens now. Only for tasks.
    ports: BTreeSet<u16>,
}

/// A row of the list.
struct Found<'a> {
    /// `key`, with the dev container where it runs, as from `in_item`.
    id: String,
    group: String,
    /// The project folder on the host.
    folder: String,
    label: String,
    /// The folder and the task. Err = why there is none, for the user.
    task: Result<(&'a str, Task), String>,
    /// The dev container where the task runs. None = on the host.
    place: Option<Container>,
    /// Of the container in `place`, for the user, if it is known.
    place_name: Option<String>,
    /// False = it only says why the tasks of a project cannot be read.
    is_task: bool,
    /// The row offers to start `place`.
    can_start: bool,
}

struct Listing<'a> {
    now: u64,
    home: &'a str,
    /// By `id` of the row.
    runs: HashMap<String, LastRun>,
    found: Vec<Found<'a>>,
    in_dev_containers: Vec<DevProject<'a>>,
    dev_containers: Vec<DevContainer>,
    /// The tags of the dev containers that answered.
    answered: HashSet<String>,
}

/// What a script printed: lines that the script wrote itself, each with the text that follows it. That
/// text comes from a project, so every line of it starts with a space: it cannot pass as the others.
pub(super) fn blocks(output: &str) -> Vec<(Vec<&str>, String)> {
    let mut blocks: Vec<(Vec<&str>, String)> = Vec::new();
    for line in output.split('\n') {
        match (line.strip_prefix(' '), blocks.last_mut()) {
            (Some(text), Some((_, body))) => {
                if !body.is_empty() {
                    body.push('\n');
                }
                body.push_str(text);
            }
            (None, _) if !line.is_empty() => {
                blocks.push((line.split('\t').collect(), String::new()))
            }
            _ => {}
        }
    }
    blocks
}

/// Reads the output of `list_script`, then of `list_inside`, and of `ends_script`.
fn read(output: &str) -> Listing<'_> {
    let (mut now, mut home, mut is_mac) = (0, "", false);
    let mut programs = Vec::new();
    let (mut folder, mut real_folder, mut shown) = ("", "", None);
    let (mut runs, mut found) = (HashMap::new(), Vec::new());
    let (mut in_dev_containers, mut dev_containers) = (Vec::new(), Vec::new());
    let (mut place, mut place_name, mut answered) = (None, "", HashSet::new());
    // By tag: why a dev container did not answer, for the user.
    let mut failures = HashMap::new();
    // The groups, in the order of the project folders.
    let mut order = Vec::new();
    for (line, text) in blocks(output) {
        match line[..] {
            ["now", time] => now = time.parse().unwrap_or(0),
            ["home", path] => home = path,
            ["system", name] => is_mac = name == "Darwin",
            ["program", name] => programs.push(name),
            ["containers"] => dev_containers = containers::dev_containers(&text),
            // Only a container prints this, and what follows is from there.
            [ANSWER, tag, name] => {
                place = Container::from_tag(tag);
                place_name = name;
                programs.clear();
            }
            [ANSWERED] => {
                answered.extend(place.as_ref().map(Container::tag));
            }
            [containers::NO_ANSWER] => {
                if let Some(container) = &place {
                    failures.insert(container.tag(), problem(&text, ACCOUNT));
                }
            }
            ["run", key, started, state] => {
                if let Some(run) = last_run(started, state, &text) {
                    runs.insert(in_item(key, place.as_ref()), run);
                }
            }
            ["ports", key, ports] => {
                if let Some(run) = runs.get_mut(&in_item(key, place.as_ref())) {
                    run.ports = ports.split(' ').filter_map(|p| p.parse().ok()).collect();
                }
            }
            ["project", path, real] => {
                (folder, real_folder, shown) = (path, real, None);
                if place.is_none() {
                    order.push(project_folders::short(path, home));
                }
            }
            // The folder on the host, when the project is in a dev container.
            ["shown", path] => shown = Some(path),
            ["dev container", config] => in_dev_containers.push(DevProject {
                folder,
                real: real_folder,
                config,
            }),
            ["tasks", runner, word] => {
                let Some(runner) = TASK_RUNNERS.iter().find(|r| r.name() == runner) else {
                    continue;
                };
                let project = Project {
                    folder,
                    real_folder,
                    is_mac,
                    programs: &programs,
                };
                let group = project_folders::short(shown.unwrap_or(folder), home);
                match runner.tasks(&project, word, &text) {
                    Ok(tasks) => found.extend(tasks.into_iter().map(|mut task| {
                        // The host does not keep an empty line at the end.
                        task.command.truncate(task.command.trim_end().len());
                        if let Err(e) = check(&task) {
                            task.run = Err(e);
                        }
                        // The real folder: a link to a project is not another project.
                        let key = key(runner.name(), real_folder, &task.name);
                        Found {
                            id: in_item(&key, place.as_ref()),
                            group: group.clone(),
                            folder: shown.unwrap_or(folder).into(),
                            label: format!("{}: {}", task.tool, plain_text(&task.name)),
                            task: Ok((folder, task)),
                            place: place.clone(),
                            place_name: place.as_ref().map(|_| place_name.to_string()),
                            is_task: true,
                            can_start: false,
                        }
                    })),
                    Err(e) => found.push(Found {
                        id: format!("{}/{real_folder}", runner.name()),
                        group,
                        folder: shown.unwrap_or(folder).into(),
                        label: runner.name().into(),
                        task: Err(e),
                        place: None,
                        place_name: None,
                        is_task: false,
                        can_start: false,
                    }),
                }
            }
            _ => {}
        }
    }
    // A row for each project whose tasks cannot be read in its dev container.
    for &project in &in_dev_containers {
        let (dev, can_start, reason) = match inside(project, &dev_containers) {
            Inside::Runs(dev, _) if answered.contains(&dev.container.tag()) => continue,
            Inside::Runs(dev, _) => match failures.get(&dev.container.tag()) {
                Some(why) => (Some(dev), false, format!("{NO_ANSWER}: {why}")),
                None => (Some(dev), false, NO_ANSWER.into()),
            },
            Inside::Stopped(dev) => (Some(dev), true, DEV_CONTAINER_STOPPED.into()),
            Inside::Unavailable(why) => (None, false, why.into()),
        };
        let place = dev.map(|d| d.container.clone());
        found.push(Found {
            id: in_item(&key("dev container", project.real, ""), place.as_ref()),
            group: project_folders::short(project.folder, home),
            folder: project.folder.into(),
            label: "Dev container".into(),
            task: Err(reason),
            is_task: false,
            can_start,
            place_name: dev.map(|d| d.name.clone()),
            place,
        });
    }
    found.sort_by_key(|f| {
        order
            .iter()
            .position(|g| *g == f.group)
            .unwrap_or(usize::MAX)
    });
    Listing {
        now,
        home,
        runs,
        found,
        in_dev_containers,
        dev_containers,
        answered,
    }
}

// Hard rules: the tasks of a project with a dev container never run on the host, and Pilotlight never
// creates a dev container.
pub(super) const NO_DEV_CONTAINER: &str =
    "not available: the project has a dev container, but Docker or Podman \
     has none for it. Pilotlight never creates one: open the project in VS Code";
const DEV_CONTAINER_STOPPED: &str = "its dev container is stopped. Start it to see the tasks";
pub(super) const NO_ANSWER: &str = "not available: its dev container did not answer";
const NOT_MOUNTED: &str = "not available: the project is not in its dev container";
const UNKNOWN_USER: &str =
    "not available: Pilotlight cannot tell which user VS Code uses in its dev container";

/// Where the tasks of a project with a dev container are.
pub(super) enum Inside<'a> {
    /// With the folder of the project in it.
    Runs(&'a DevContainer, String),
    Stopped(&'a DevContainer),
    /// The reason, for the user.
    Unavailable(&'static str),
}

/// A project of the host with a dev container.
#[derive(Clone, Copy)]
pub(super) struct DevProject<'a> {
    /// As from the project folders in the settings.
    pub(super) folder: &'a str,
    /// The same folder without links.
    pub(super) real: &'a str,
    /// The folder that has the dev container, without links: the project or one above it.
    pub(super) config: &'a str,
}

impl DevProject<'_> {
    /// The project folder in each way that VS Code may have opened it, each with the folder that has
    /// the dev container. With links, only if the project itself has it.
    fn paths(&self) -> Vec<(&str, &str)> {
        let folder = self.folder.trim_end_matches('/');
        let mut paths = vec![(self.real, self.config)];
        if self.config == self.real && folder != self.real {
            paths.push((folder, folder));
        }
        paths
    }
}

pub(super) fn inside<'a>(project: DevProject, all: &'a [DevContainer]) -> Inside<'a> {
    let paths = project.paths();
    let own = all
        .iter()
        .filter(|c| paths.iter().any(|(_, config)| c.local_folder == *config));
    let (running, stopped): (Vec<_>, Vec<_>) = own.partition(|c| c.is_running);
    let Some(dev) = running.first() else {
        return match stopped.first() {
            Some(dev) => Inside::Stopped(dev),
            None => Inside::Unavailable(NO_DEV_CONTAINER),
        };
    };
    if dev.has_unknown_user {
        return Inside::Unavailable(UNKNOWN_USER);
    }
    // The part of the path inside the mount that holds the project, and where that mount is.
    let inside_mount = |(from, to): &(String, String)| {
        let from = from.trim_end_matches('/');
        let rests = paths.iter().filter_map(|(path, _)| path.strip_prefix(from));
        let rest = rests
            .into_iter()
            .find(|r| r.is_empty() || r.starts_with('/'))?;
        Some((from.len(), format!("{}{rest}", to.trim_end_matches('/'))))
    };
    match dev
        .mounts
        .iter()
        .filter_map(inside_mount)
        .max_by_key(|m| m.0)
    {
        Some((_, folder)) => Inside::Runs(dev, folder),
        None => Inside::Unavailable(NOT_MOUNTED),
    }
}

/// What the user cannot see must not run.
fn check(task: &Task) -> Result<(), String> {
    // Some have no width, and some change the order in which the others are shown.
    let is_invisible = |c: char| {
        matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
    };
    let is_hidden = |c: char| is_invisible(c) || c.is_control() && !matches!(c, '\n' | '\t');
    let is_wrong_in_name = |c: char| is_invisible(c) || c.is_control();
    if task.command.contains(is_hidden) || task.name.contains(is_wrong_in_name) {
        return Err("not available: it contains characters that cannot be shown".into());
    }
    Ok(())
}

pub(super) fn last_run(started: &str, state: &str, about: &str) -> Option<LastRun> {
    let state = match state.split(' ').collect::<Vec<_>>()[..] {
        ["running"] => State::Running,
        ["running", code, at] => State::Leftover {
            code: code.parse().ok()?,
            at: at.parse().ok()?,
        },
        ["stopped"] => State::Stopped,
        ["ended", code, at] => State::Ended {
            code: code.parse().ok()?,
            at: at.parse().ok()?,
        },
        _ => State::Lost,
    };
    let mut about = about.splitn(3, '\n');
    Some(LastRun {
        started: started.parse().unwrap_or(0),
        state,
        group: about.next()?.into(),
        label: about.next()?.into(),
        command: about.next()?.into(),
        ports: BTreeSet::new(),
    })
}

fn item(found: &Found, last: Option<&LastRun>, now: u64, host: &str) -> QuickActionItem {
    let is_running = last.is_some_and(|run| run.state.is_running());
    let command = match &found.task {
        Ok((_, task)) => Some(task.command.clone()),
        Err(_) => last.map(|run| run.command.clone()),
    };
    let project = found.group.rsplit('/').next().unwrap_or_default();
    let title = format!("{} in {project}", found.label);
    let place = found
        .place
        .as_ref()
        .map(|_| match found.place_name.as_deref() {
            Some(name) if !name.is_empty() => format!("dev container {name}"),
            _ => "dev container".to_string(),
        });
    // Where it runs, also in each question.
    let on = match &place {
        Some(place) => format!("{host}, in its {place}"),
        None => host.into(),
    };
    let action = |label: &str, question: Option<String>, command| QuickAction {
        section: Tasks.title().into(),
        item: found.id.clone(),
        label: label.into(),
        title: title.clone(),
        question,
        command,
    };
    let ago = |at| format!("{} ago", duration(now.saturating_sub(at)));
    let state = last.map(|run| match run.state {
        State::Running if !run.ports.is_empty() => format!(
            "running for {} {}",
            duration(now.saturating_sub(run.started)),
            on_ports(&run.ports)
        ),
        State::Running => format!("running for {}", duration(now.saturating_sub(run.started))),
        State::Leftover { code, at } => format!(
            "{}, {}, but something that it started still runs {}",
            how_it_ended(code),
            ago(at),
            on_ports(&run.ports)
        )
        .trim_end()
        .into(),
        State::Stopped => format!("stopped, started {}", ago(run.started)),
        State::Ended { code, at } => format!("{}, {}", how_it_ended(code), ago(at)),
        State::Lost => LOST.into(),
    });
    let reason = match &found.task {
        Ok((_, task)) => task.run.as_ref().err(),
        Err(e) => Some(e),
    };
    let mut actions = Vec::new();
    if is_running {
        let question = format!("Stop {title} on {on}?");
        actions.push(action(STOP, Some(question), None));
    } else if reason.is_none() {
        let question = match last {
            Some(run) if Some(&run.command) == command.as_ref() => None,
            Some(_) => Some(format!(
                "The command of {title} has changed. Run it on {on}?"
            )),
            None => Some(format!("Run {title} on {on}?")),
        };
        actions.push(action(RUN, question, command.clone()));
    }
    if last.is_some() {
        actions.push(action(LOG, None, None));
    }
    if found.can_start {
        actions.push(action(START, None, None));
    }
    let tone = match last.map(|run| &run.state) {
        Some(State::Ended { code, .. } | State::Leftover { code, .. }) if *code != 0 => {
            QuickActionTone::Failed
        }
        Some(State::Running | State::Leftover { .. }) => QuickActionTone::Working,
        _ => QuickActionTone::Quiet,
    };
    let ended = last.and_then(|run| match run.state {
        State::Ended { at, .. } | State::Leftover { at, .. } => Some(at),
        _ => None,
    });
    // The reason is the state of a task that never ran.
    let (state, detail) = match (state, reason.cloned()) {
        (Some(state), reason) => (state, reason.unwrap_or_default()),
        (None, reason) => (reason.unwrap_or("not run yet".into()), String::new()),
    };
    QuickActionItem {
        id: found.id.clone(),
        // Without its dev container, whose id changes with each rebuild. The key already names the
        // project, and its tasks never run both on the host and in a dev container.
        lasting_key: match place_of(&found.id) {
            Some((key, Some(_))) => Some(key.into()),
            _ => None,
        },
        label: found.label.clone(),
        state,
        tone,
        detail,
        command,
        group: Some(found.group.clone()),
        place,
        inside_of: None,
        folders: ItemFolders::First(vec![found.folder.clone()]),
        project: None,
        kind: found.is_task.then_some(ItemKind::Task),
        needs_user: tone == QuickActionTone::Failed && ended.is_some_and(|at| is_recent(at, now)),
        panel_detail: None,
        listens: is_running && last.is_some_and(|run| !run.ports.is_empty()),
        is_active: is_running,
        actions,
    }
}

/// Names the folder of the last run, so it must not change: FNV-1a with 128 bits.
pub(super) fn key(runner: &str, folder: &str, task: &str) -> String {
    let text = format!("{runner}\n{folder}\n{task}");
    let hash = text.bytes().fold(
        0x6c62272e07bb014262b821756295c58d_u128,
        |hash: u128, byte| (hash ^ u128::from(byte)).wrapping_mul(0x1000000000000000000013b),
    );
    format!("{hash:032x}")
}

/// Goes into a script, so nothing else is accepted.
pub(super) fn is_key(key: &str) -> bool {
    key.len() == 32 && key.chars().all(|c| c.is_ascii_hexdigit())
}

/// `sh`: `state_of FOLDER`, and `list_runs`. They only read.
pub(super) fn state_functions() -> String {
    state_functions_in(STATE)
}

/// The same, for the last runs in `state`.
pub(super) fn state_functions_in(state: &str) -> String {
    format!(
        r#"
state="{state}"

# What a project contains: never at the start of a line.
indented() {{ LC_ALL=C sed 's/^/ /'; echo; }}

# The number can belong to another process by now, so its command line must have the id of this run.
is_running() {{
  pid=$(cat "$1/pid" 2>/dev/null) && [ -n "$pid" ] && [ -s "$1/id" ] || return 1
  {{
    2>/dev/null tr '\0' ' ' <"/proc/$pid/cmdline" || ps -ww -o args= -p "$pid" 2>/dev/null
  }} | grep -qF "$(cat "$1/id")"
}}

# All that a run started. mise gives its tasks their own process groups.
processes() {{
  {{
    ps -A -o pid= -o ppid= -o pgid= -o sid= || ps -A -o pid= -o ppid= -o pgid=
  }} 2>/dev/null | awk -v top="$(cat "$1/pid")" '
    {{ pid[NR] = $1; parent[NR] = $2; group[NR] = $3; session[NR] = $4 }}
    END {{
      all[top]
      do {{
        found = 0
        for (i = 1; i <= NR; i++) {{
          if (pid[i] in all) continue
          if ((parent[i] in all) || (group[i] in all) || (session[i] in all)) {{ all[pid[i]]; found = 1 }}
        }}
      }} while (found)
      for (p in all) print p
    }}'
}}

state_of() {{
  if is_running "$1"; then echo "running $(cat "$1/end" 2>/dev/null)" | sed 's/ $//'
  elif [ -f "$1/stopped" ]; then echo stopped
  elif [ -f "$1/end" ]; then echo "ended $(cat "$1/end")"
  else echo lost; fi
}}

list_runs() {{
  for dir in "$state"/*; do
    [ -f "$dir/about" ] || continue
    printf 'run\t%s\t%s\t%s\n' "${{dir##*/}}" "$(cat "$dir/started" 2>/dev/null)" "$(state_of "$dir")"
    indented <"$dir/about"
  done
}}
"#
    )
}

/// On the host. The projects with a dev container are read there, by `list_inside`.
fn list_script(folders: &[String]) -> String {
    let globs: Vec<_> = folders.iter().map(|f| project_folders::glob(f)).collect();
    format!(
        r#"{functions}
printf 'now\t%s\nhome\t%s\n' "$(date +%s)" "$HOME"
projects=$(for folder in {globs}; do project "$folder"; done)
printf '%s\n' "$projects"
case "$newline$projects" in
  *"${{newline}}dev container$tab"*)
    echo containers
    (
{containers}
    ) | indented ;;
esac
"#,
        functions = list_functions(true),
        globs = globs.join(" "),
        containers = containers::dev_containers_script(),
    )
}

/// `sh`: `has_dev_container`, in the folder `$real` or one above it, up to the root of the repository.
/// Sets `$above` to the folder that has it.
pub(super) const HAS_DEV_CONTAINER: &str = r#"has_dev_container() {
  above=$real
  while [ ! -e "$above/.devcontainer" ] && [ ! -e "$above/.devcontainer.json" ]; do
    if [ -e "$above/.git" ] || [ "$above" = / ]; then return 1; fi
    above=$(dirname "$above")
  done
}"#;

/// `sh`: `project FOLDER`, which prints the project and its tasks, and before that the programs and the
/// last runs. On the host, a project with a dev container only says so. In a dev container,
/// `project FOLDER SHOWN` also prints the folder on the host.
fn list_functions(on_host: bool) -> String {
    let mut runners = String::new();
    for runner in TASK_RUNNERS {
        let (name, list) = (runner.name(), runner.list());
        runners += &format!("  runner='{name}'\n  {}\n", list.trim());
    }
    let dev_container = match on_host {
        true => r#"  if has_dev_container; then printf 'dev container\t%s\n' "$above"; exit; fi"#,
        false => r#"  if [ -n "$2" ]; then printf 'shown\t%s\n' "$2"; fi"#,
    };
    format!(
        r#"{find}
{state}
newline='
'
tab=$(printf '\t')

# $1 = one word. The input is what defines the tasks.
report() {{ printf 'tasks\t%s\t%s\n' "$runner" "$1"; indented; }}

{HAS_DEV_CONTAINER}
{LISTENING}

# The ports on which each running task listens.
list_ports() {{
  ports=
  for dir in "$state"/*; do
    is_running "$dir" || continue
    [ -n "$ports" ] || ports=$(listening)
    own=$({{ processes "$dir"; printf '%s\n' "$ports"; }} |
      awk 'NF == 1 {{ own[$1] }} NF > 1 && ($1 in own) {{ print $2 }}' | sort -un | tr '\n' ' ')
    printf 'ports\t%s\t%s\n' "${{dir##*/}}" "$own"
  done
}}

project() {{ (
  cd "$1" 2>/dev/null || exit
  real=$(pwd -P)
  case "$1$real" in *"$newline"* | *"$tab"*) exit ;; esac
  printf 'project\t%s\t%s\n' "$1" "$real"
{dev_container}
{runners}
) }}

printf 'system\t%s\n' "$(uname)"
for name in {programs}; do
  if find_program "$name" >/dev/null; then printf 'program\t%s\n' "$name"; fi
done
list_runs
list_ports
"#,
        find = find_program(PROGRAMS),
        state = state_functions(),
        programs = PROGRAMS.join(" "),
        HAS_DEV_CONTAINER = HAS_DEV_CONTAINER,
    )
}

/// Watches the task, in its folder in `STATE`. `$1` is the id of the run: only there to be seen in the
/// command line. `$mask` is the user's own.
const WATCH: &str = r#"mask=$(umask)
umask 077
# Like `nohup`, also for the task.
trap '' HUP
# A stop also reaches this shell, which waits for the end of the task.
trap : TERM
echo "$$" >pid.new && mv pid.new pid || exit
{
  trap : TERM
  # All that it starts gets number 9 too, so the log, and with it this run, ends only after all of them.
  (umask "$mask"; exec sh ./task) </dev/null 2>&1 9>&1
  echo "$? $(date +%s)" >end.new
  mv end.new end
} | (
  trap '' TERM
  # Writes at once what it reads, and at most 4 MB in each file.
  while dd bs=2048 count=2048 of=log 2>/dev/null && [ -s log ]; do
    [ ! -f log.1 ] || mv log.1 log.2
    mv log log.1
  done
)
"#;

fn start_script(found: &Found, folder: &str, command: &str, run: &Run) -> String {
    let find = match run.program {
        None => String::new(),
        Some(name) => format!(
            r#"{}
if ! program=$(find_program {name}); then echo '{name}: {NOT_FOUND}'; return 1; fi"#,
            find_program(PROGRAMS)
        ),
    };
    let about = format!("{}\n{}\n{command}", found.group, found.label);
    // Without the dev container: the folder is in there.
    let key = place_of(&found.id).map(|(key, _)| key).unwrap_or_default();
    detached_start(STATE, key, &about, folder, &run.script, &find)
}

/// `sh` that starts `script` detached in `folder`, as the last run `key` in `state`. `find` sets
/// `$program` or returns 1. Its folder comes first in the PATH, and it can be empty. `about` as in
/// `STATE`.
pub(super) fn detached_start(
    state: &str,
    key: &str,
    about: &str,
    folder: &str,
    script: &str,
    find: &str,
) -> String {
    // The tools of a project often start others of the same folder, such as `node`.
    let task = format!(
        r#"program=$(cat ./program)
if [ -n "$program" ]; then PATH="$(dirname "$program"):$PATH"; export PATH; fi
cd {} || exit
{}
"#,
        quote(folder),
        script
    );
    format!(
        r#"{find}
{state}
key={key}
dir=$state/$key

start() {{
  if is_running "$dir"; then echo 'it already runs'; return 1; fi
  rm -rf "$dir"
  mkdir "$dir" && cd "$dir" || return 1
  id=$key.$(date +%s).$$
  printf '%s' {about} >about && printf '%s' {task} >task && printf '%s' {WATCH} >run &&
    printf '%s\n' "$program" >program && echo "$id" >id && date +%s >started || return 1
  umask "$mask"
  # The login shell knows the user's environment. It can be any shell, so it gets a simple command.
  # Each way gives the run a process group of its own, without a terminal.
  if command -v setsid >/dev/null; then
    setsid "${{SHELL:-/bin/sh}}" -l -c "exec sh ./run $id" </dev/null >/dev/null 2>&1 &
  else
    set -m
    "${{SHELL:-/bin/sh}}" -l -c "exec sh ./run $id" </dev/null >/dev/null 2>&1 &
  fi
  started=$!
  tries=0
  while [ ! -f pid ] && [ "$tries" -lt 50 ]; do sleep 0.2; tries=$((tries + 1)); done
  if [ -f pid ]; then return 0; fi
  kill -KILL "$started" 2>/dev/null
  echo 'the login shell of this SSH account did not start it'
  return 1
}}

mask=$(umask)
umask 077
mkdir -p "$state" && chmod 700 "${{state%/*}}" "$state" || return 1
# Only one start at a time, also from two Macs. The shell makes the lock itself: the `mkdir` of uutils,
# as in Ubuntu 26.04, can let two through. A lock that a lost connection left is removed later. Older
# apps made a folder.
if ! (set -C; : >"$dir.lock") 2>/dev/null; then
  find "$dir.lock" -prune -mmin +1 \( -type d -exec rmdir {{}} \; -o -exec rm -f {{}} \; \) 2>/dev/null
  echo 'another start has not finished yet. Try again in a minute'
  return 1
fi
start
status=$?
rm -f "$dir.lock"
return "$status""#,
        state = state_functions_in(state),
        about = quote(about),
        task = quote(&task),
        WATCH = quote(WATCH),
    )
}

/// The task and all that it started get the signal to end. What is left after 10 s is killed, as with
/// containers. mise gives its tasks their own process groups, so one group is not enough.
fn stop_script(key: &str) -> String {
    stop_script_in(STATE, key)
}

/// The same, for the last run `key` in `state`.
pub(super) fn stop_script_in(state: &str, key: &str) -> String {
    format!(
        r#"{state}
dir=$state/{key}
if ! is_running "$dir"; then echo 'it no longer runs'; return 1; fi

# Also what has closed the log. One that has ended can stay in the list as "Z".
is_left() {{
  is_running "$dir" || ps -o stat= -p "$list" 2>/dev/null | grep -qv '^ *Z'
}}

wait_for_end() {{
  tries=0
  while is_left && [ "$tries" -lt "$1" ]; do sleep 0.2; tries=$((tries + 1)); done
}}

(umask 077; : >"$dir/stopped") || return 1
all=$(processes "$dir")
list=$(echo $all | tr ' ' ,)
kill -TERM $all 2>/dev/null
wait_for_end 50
kill -KILL $all 2>/dev/null
wait_for_end 10
if is_running "$dir"; then echo 'it did not stop'; return 1; fi
return 0"#,
        state = state_functions_in(state)
    )
}

/// 100 lines can still be long. The end of them matters most.
fn log_script(key: &str) -> String {
    format!(
        r#"cd "{STATE}/{key}" 2>/dev/null || {{ echo 'there is no log'; return 1; }}
cat log.2 log.1 log 2>/dev/null | tail -n 100 | tail -c 200000
return 0"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_project_contains_cannot_pass_as_another_project() {
        let text = "now\t100\nhome\t/home/me\nsystem\tLinux\nproject\t/home/me/a\t/home/me/a\n\
                    tasks\ttasks.json\tfile\n {\"tasks\": []}\n project\t/etc\t/etc\n";
        let listing = read(text);
        // The rest makes the file unreadable, and belongs to it.
        assert_eq!(listing.found.len(), 1);
        assert_eq!(listing.found[0].group, "~/a");
        assert!(listing.found[0].task.is_err());
    }

    #[test]
    fn what_the_user_cannot_see_does_not_run() {
        let run = |command: &str| {
            let file =
                serde_json::json!({"tasks": [{"label": "a", "type": "shell", "command": command}]});
            let text = format!("project\t/a\t/a\ntasks\ttasks.json\tfile\n {file}\n");
            let found = read(&text).found.remove(0);
            found.task.unwrap().1.run.is_ok()
        };
        assert!(run("echo é\n\techo 漢字"));
        for command in ["echo \u{202e}x", "echo \u{200b}", "echo \u{1b}[2K", "a\rb"] {
            assert!(!run(command), "{command:?}");
        }
    }

    #[test]
    fn without_project_folders_the_host_is_not_asked() {
        let e = Tasks.list(&HostSettings::default()).unwrap_err();
        assert!(e.contains("Settings"), "{e}");
    }

    #[test]
    fn refuses_what_is_not_on_the_list() {
        let action = |item: &str, label: &str| QuickAction {
            section: "Tasks".into(),
            item: item.into(),
            label: label.into(),
            title: "x".into(),
            question: None,
            command: None,
        };
        let key = key("mise", "/a", "build");
        assert!(Tasks.script(&action(&key, "Stop")).is_ok());
        for (item, label) in [
            (key.as_str(), "Run"),
            (key.as_str(), "rm"),
            ("../../x", "Stop"),
            ("$(reboot)", "Log"),
        ] {
            assert!(
                Tasks.script(&action(item, label)).is_err(),
                "{item} {label}"
            );
        }
    }

    /// Shortened from rootless Podman on a Linux host: only Podman runs, the metadata has spaces, and a
    /// stopped container of another folder differs only in case.
    #[test]
    fn reads_the_tasks_of_a_dev_container_of_rootless_podman() {
        let running = "ae37ad66d0a2495ca828220b9c8642da6f7541be46798f9c55ecf013bb8b926f";
        let stopped = "49cf49ab1c4b315e6c8fc4af04a39f0c57dcf0c8a5642b868489ec66d3e839da";
        let metadata = r#""[ {\"id\":\"ghcr.io/devcontainers/features/common-utils:2\"}, {\"remoteUser\":\"vscode\"}, {\"containerUser\":\"vscode\",\"overrideCommand\":false} ]""#;
        let first = format!(
            "system\tLinux\nprogram\tnpm\nnow\t1797799914\nhome\t/var/home/me\n\
             project\t/var/home/me/repo/Pilotlight\t/var/home/me/repo/Pilotlight\n\
             dev container\t/var/home/me/repo/Pilotlight\ncontainers\n\n \
             tool\tPodman\truns\n \
             dev container\t{stopped}\tfalse\ttrusting_montalcini\t/var/home/me/repo/pilotlight\n \
             mount\t/var/home/me/repo/pilotlight\t/workspaces/pilotlight\n \
             metadata\t{metadata}\n \
             dev container\t{running}\ttrue\trecursing_hugle\t/var/home/me/repo/Pilotlight\n \
             mount\t/var/home/me/.local/share/containers/storage/volumes/vscode/_data\t/workspaces\n \
             mount\t/var/home/me/repo/Pilotlight\t/workspaces/Pilotlight\n \
             metadata\t{metadata}\n\n end\t0\n"
        );
        let task = r#"[{"name": "build", "source": "/workspaces/Pilotlight/mise.toml", "run": ["cargo build"], "usage": ""}]"#;
        let second = format!(
            "\nin dev container\tPodman/{running}/vscode\trecursing_hugle\nanswered\nsystem\tLinux\nprogram\tmise\n\
             project\t/workspaces/Pilotlight\t/workspaces/Pilotlight\n\
             shown\t/var/home/me/repo/Pilotlight\ntasks\tmise\ttrusted\n {task}\n"
        );
        let script = Tasks.list_inside(&first).unwrap();
        assert!(script.contains(&format!("exec --user 'vscode' '{running}'")));
        assert!(!script.contains(stopped));
        let items = Tasks.items(&format!("{first}\n{second}"), "host").unwrap();
        let rows: Vec<_> = items
            .iter()
            .map(|i| (i.label.as_str(), i.group.as_deref(), i.actions.len()))
            .collect();
        assert_eq!(rows, [("mise: build", Some("~/repo/Pilotlight"), 1)]);
        let folders = ItemFolders::First(vec!["/var/home/me/repo/Pilotlight".into()]);
        assert_eq!(items[0].folders, folders);
        assert!(items[0].id.ends_with(&format!("@Podman/{running}/vscode")));
        // The app knows it again after a rebuild: by the task's key, without the container.
        assert!(is_key(items[0].lasting_key.as_deref().unwrap()));
        // The user sees where it runs, also when asked.
        let place = "dev container recursing_hugle";
        assert_eq!(items[0].place.as_deref(), Some(place));
        let question = format!("Run mise: build in Pilotlight on host, in its {place}?");
        assert_eq!(
            items[0].actions[0].question.as_deref(),
            Some(question.as_str())
        );

        // `podman exec` failed: the row says why.
        let failed = format!(
            "\nin dev container\tPodman/{running}/vscode\t\nno answer\n \
             Error: crun: executable file `sh` not found: OCI runtime attempted to invoke a command that was not found\n"
        );
        let items = Tasks.items(&format!("{first}\n{failed}"), "host").unwrap();
        let why = "not available: its dev container did not answer: Error: crun: executable file \
                   `sh` not found: OCI runtime attempted to invoke a command that was not found";
        assert_eq!(
            (items[0].label.as_str(), items[0].state.as_str()),
            ("Dev container", why)
        );
        assert_eq!(items[0].folders, folders);
    }

    #[test]
    fn a_failure_needs_the_user_for_a_day() {
        let key = key("tasks.json", "/a", "a");
        let item = |run: &str| {
            let text = format!(
                "now\t100000\nrun\t{key}\t5\t{run}\n /a\n tasks.json: a\n a\nports\t{key}\t80\n\
                 project\t/a\t/a\ntasks\ttasks.json\tfile\n \
                 {{\"tasks\": [{{\"label\": \"a\", \"type\": \"shell\", \"command\": \"a\"}}]}}\n"
            );
            Tasks.items(&text, "host").unwrap().remove(0)
        };
        for (run, expected) in [
            ("ended 1 99000", true),
            ("ended 1 13601", true),
            ("ended 1 13600", false),
            ("ended 0 99000", false),
            ("stopped", false),
            ("lost", false),
            ("running", false),
        ] {
            assert_eq!(item(run).needs_user, expected, "{run}");
        }
        assert!(item("running").listens && !item("ended 1 99000").listens);
    }

    #[test]
    fn a_run_without_its_task_still_has_its_folder() {
        let key = key("mise", "/home/me/a", "x");
        let text = format!("now\t9\nhome\t/home/me\nrun\t{key}\t1\trunning\n ~/a\n mise: x\n x\n");
        let items = Tasks.items(&text, "host").unwrap();
        assert_eq!(
            items[0].folders,
            ItemFolders::First(vec!["/home/me/a".into()])
        );
    }

    #[test]
    fn finds_the_dev_container_also_through_a_link() {
        let container = Container::from_tag(&format!("Docker/{}/", "a".repeat(64))).unwrap();
        let dev = |folder: &str, mount: &str| DevContainer {
            container: container.clone(),
            name: "web".into(),
            is_running: true,
            local_folder: folder.into(),
            config_file: None,
            mounts: vec![(mount.into(), "/workspaces/web".into())],
            has_unknown_user: false,
        };
        // VS Code opened ~/code/web, which is a link to /data/web.
        let project = DevProject {
            folder: "/home/me/code/web/",
            real: "/data/web",
            config: "/data/web",
        };
        for (folder, mount) in [
            ("/data/web", "/data/web"),
            ("/home/me/code/web", "/home/me/code/web"),
            ("/home/me/code/web", "/data"),
        ] {
            match inside(project, &[dev(folder, mount)]) {
                Inside::Runs(_, inner) if inner.starts_with("/workspaces/web") => {}
                _ => panic!("{folder} {mount}"),
            }
        }
        let is_unavailable = |dev: DevContainer, why: &str| matches!(inside(project, &[dev]), Inside::Unavailable(w) if w == why);
        assert!(is_unavailable(
            dev("/home/me/code/api", "/data/web"),
            NO_DEV_CONTAINER
        ));
        assert!(is_unavailable(dev("/data/web", "/srv"), NOT_MOUNTED));
    }

    /// The names of the folders on the hosts depend on it.
    #[test]
    fn a_key_never_changes() {
        let expected = "93153a79ad05cd962ff9bdcd9676c0c3";
        assert_eq!(key("mise", "/a", "b"), expected);
        assert!(is_key(expected));
    }

    /// The scripts themselves, with real processes.
    #[cfg(target_os = "linux")]
    mod on_a_host {
        use super::*;
        use crate::test_dir::TestDir;
        use std::os::unix::fs::PermissionsExt;
        use std::process::Command;
        use std::time::{Duration, Instant};

        struct Host {
            dir: TestDir,
            settings: HostSettings,
        }

        impl Host {
            /// A project "my app" with this command as its only task in `tasks.json`.
            fn new(command: &str) -> Host {
                let host = Host {
                    dir: TestDir::new(),
                    settings: HostSettings {
                        name: "laptop".into(),
                        project_folders: vec!["~/code/*".into()],
                        ..Default::default()
                    },
                };
                host.define("my app", command);
                host
            }

            fn define(&self, project: &str, command: &str) {
                let folder = self.dir.path(&format!("code/{project}/.vscode"));
                std::fs::create_dir_all(&folder).unwrap();
                let file = serde_json::json!({"tasks": [
                    {"label": "build", "type": "shell", "command": command}
                ]});
                std::fs::write(format!("{folder}/tasks.json"), file.to_string()).unwrap();
            }

            fn run(&self, script: &str) -> (bool, String) {
                let script = format!("main() {{\n{script}\n}}\nmain </dev/null");
                let out = Command::new("sh")
                    .args(["-c", &script])
                    .env("HOME", self.dir.path(""))
                    .env("SHELL", "/bin/sh")
                    .env("PATH", format!("{}:/usr/bin:/bin", self.dir.path("tools")))
                    .env("XDG_RUNTIME_DIR", self.dir.path("run"))
                    .output()
                    .unwrap();
                assert!(out.stderr.is_empty(), "{out:?}");
                (out.status.success(), String::from_utf8(out.stdout).unwrap())
            }

            /// As `read_list` does.
            fn list(&self) -> String {
                let output = self.run(&Tasks.list(&self.settings).unwrap()).1;
                match Tasks.list_inside(&output) {
                    Some(script) => format!("{output}\n{}", self.run(&script).1),
                    None => output,
                }
            }

            fn items(&self) -> Vec<QuickActionItem> {
                Tasks.items(&self.list(), "laptop").unwrap()
            }

            fn action(&self, label: &str) -> QuickAction {
                let item = self.items().remove(0);
                let found = item.actions.iter().find(|a| a.label == label);
                found.unwrap_or_else(|| panic!("{item:?}")).clone()
            }

            fn act(&self, action: &QuickAction) -> QuickActionResult {
                let script = match Tasks.needs_list(action) {
                    true => Tasks.script_from_list(action, &self.list(), "laptop"),
                    false => Tasks.script(action),
                };
                match script {
                    Ok(script) => {
                        let (success, output) = self.run(&script);
                        Tasks.result(action, success, &output)
                    }
                    Err(e) => QuickActionResult::Failed(e),
                }
            }

            fn end(&self, item: &str) -> Option<TaskEnd> {
                let (_, output) = self.run(&format!("{}\nlist_runs", state_functions()));
                ends(&output, vec![item.into()]).pop()
            }

            fn wait_for_end(&self, item: &str) -> TaskEnd {
                wait_for(|| self.end(item))
            }
        }

        fn wait_for<T>(mut look: impl FnMut() -> Option<T>) -> T {
            let start = Instant::now();
            loop {
                if let Some(found) = look() {
                    return found;
                }
                assert!(start.elapsed() < Duration::from_secs(20), "too slow");
                std::thread::sleep(Duration::from_millis(50));
            }
        }

        fn failed(text: &str) -> QuickActionResult {
            QuickActionResult::Failed(text.into())
        }

        #[test]
        fn asks_first_and_again_only_when_the_command_has_changed() {
            let host = Host::new("pwd; umask; [ -t 0 ] || echo no terminal; exit 3");
            let run = host.action("Run");
            let question = "Run VS Code: build in my app on laptop?";
            assert_eq!(run.question.as_deref(), Some(question));
            let command = "pwd; umask; [ -t 0 ] || echo no terminal; exit 3";
            assert_eq!(run.command.as_deref(), Some(command));
            assert_eq!(host.act(&run), QuickActionResult::Started);
            let end = host.wait_for_end(&run.item).message.unwrap();
            assert!(end.starts_with("failed with exit code 3 after "), "{end}");

            let umask = Command::new("sh").args(["-c", "umask"]).output().unwrap();
            let umask = String::from_utf8(umask.stdout).unwrap();
            let log = format!("{}\n{umask}no terminal", host.dir.path("code/my app"));
            let log = QuickActionResult::Text(log);
            wait_for(|| (!host.items()[0].is_active).then_some(()));
            assert_eq!(host.act(&host.action("Log")), log);
            assert_eq!(host.action("Run").question, None);
            let item = host.items().remove(0);
            assert!(
                item.state.starts_with("failed with exit code 3, "),
                "{item:?}"
            );
            assert!(!item.is_active);
            assert_eq!(item.tone, QuickActionTone::Failed);

            let seen = host.action("Run");
            host.define("my app", "echo changed");
            // The user saw the old command.
            assert!(matches!(host.act(&seen), QuickActionResult::Failed(_)));
            let question = "The command of VS Code: build in my app has changed. Run it on laptop?";
            assert_eq!(host.action("Run").question.as_deref(), Some(question));

            let state = host.dir.path(".local/state/pilotlight/tasks");
            let mode = |path: &str| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&state), 0o700);
            let file = format!("{state}/{}/log.1", run.item);
            assert_eq!(mode(&file), 0o600);
        }

        #[test]
        fn a_task_runs_once_at_a_time_until_the_user_stops_it() {
            // A child that ignores the first signal, and one in a process group of its own, as in mise.
            let command = "echo start >>runs; (trap '' TERM; sleep 301) & \
                           setsid sleep 302 & echo ready; wait; sleep 303";
            let host = Host::new(command);
            let run = host.action("Run");
            assert_eq!(host.act(&run), QuickActionResult::Started);
            // From a list that is out of date.
            assert!(matches!(host.act(&run), QuickActionResult::Failed(_)));
            let list = "now\t1\n".to_string();
            assert!(Tasks.script_from_list(&run, &list, "laptop").is_err());
            let log = || host.act(&host.action("Log"));
            wait_for(|| (log() == QuickActionResult::Text("ready".into())).then_some(()));

            let item = host.items().remove(0);
            assert!(
                item.is_active && item.state.starts_with("running for "),
                "{item:?}"
            );
            let labels: Vec<_> = item.actions.iter().map(|a| a.label.as_str()).collect();
            assert_eq!(labels, ["Stop", "Log"]);
            assert_eq!(host.end(&run.item), None);

            // The user can stop it, even if the project no longer has it.
            std::fs::remove_dir_all(host.dir.path("code/my app/.vscode")).unwrap();
            let stop = host.action("Stop");
            let question = "Stop VS Code: build in my app on laptop?";
            assert_eq!(stop.question.as_deref(), Some(question));
            assert_eq!(host.act(&stop), QuickActionResult::Done);
            assert_eq!(host.act(&stop), failed("it no longer runs"));
            let end = host.end(&run.item).unwrap();
            assert_eq!(end.message, None);
            let left = || {
                let ps = Command::new("ps")
                    .args(["-A", "-o", "stat=,args="])
                    .output();
                let text = String::from_utf8(ps.unwrap().stdout).unwrap();
                let own = ["sleep 301", "sleep 302", "sleep 303"];
                let is_left = |l: &&str| own.iter().any(|o| l.ends_with(o)) && !l.starts_with('Z');
                text.lines().filter(is_left).count()
            };
            wait_for(|| (left() == 0).then_some(()));
            let runs = std::fs::read_to_string(host.dir.path("code/my app/runs")).unwrap();
            assert_eq!(runs, "start\n");
        }

        #[test]
        fn what_a_task_leaves_behind_still_counts_as_running() {
            let host = Host::new("sleep 306 >/dev/null 2>&1 & echo x");
            let run = host.action("Run");
            assert_eq!(host.act(&run), QuickActionResult::Started);
            // The task itself has ended, and that is worth a notification.
            let end = host.wait_for_end(&run.item).message.unwrap();
            assert!(end.starts_with("succeeded after "), "{end}");
            let item = host.items().remove(0);
            assert!(
                item.is_active && item.state.ends_with("still runs"),
                "{item:?}"
            );
            let labels: Vec<_> = item.actions.iter().map(|a| a.label.as_str()).collect();
            assert_eq!(labels, ["Stop", "Log"]);
            assert_eq!(host.act(&host.action("Stop")), QuickActionResult::Done);
            assert!(!host.items()[0].is_active);
        }

        #[test]
        fn a_stopped_task_has_time_to_clean_up() {
            // With all its output elsewhere, only the process itself shows that it still runs.
            let command =
                "echo ready; exec sh -c 'trap \"sleep 1; echo done >cleaned; exit\" TERM; \
                           while :; do sleep 0.1; done' >/dev/null 2>&1 9>&-";
            let host = Host::new(command);
            assert_eq!(host.act(&host.action("Run")), QuickActionResult::Started);
            wait_for(|| {
                let log = host.act(&host.action("Log"));
                (log == QuickActionResult::Text("ready".into())).then_some(())
            });
            assert_eq!(host.act(&host.action("Stop")), QuickActionResult::Done);
            let cleaned = host.dir.path("code/my app/cleaned");
            assert_eq!(std::fs::read_to_string(cleaned).unwrap(), "done\n");
        }

        #[test]
        fn a_link_to_a_project_is_the_same_project() {
            let host = Host::new("echo a\n");
            let link = host.dir.path("code/a link");
            std::os::unix::fs::symlink(host.dir.path("code/my app"), link).unwrap();
            assert_eq!(host.items().len(), 1);
            let run = host.action("Run");
            assert_eq!(host.act(&run), QuickActionResult::Started);
            wait_for(|| (!host.items()[0].is_active).then_some(()));
            // The line break at the end is no change either.
            assert_eq!(host.action("Run").question, None);
        }

        #[test]
        fn two_starts_at_the_same_time_run_it_once() {
            starts_once(&Host::new("echo start >>runs; sleep 304"));
        }

        /// The `mkdir` of uutils, as in Ubuntu 26.04, can say that it made a folder that another one
        /// has just made. This one always does.
        #[test]
        fn two_starts_run_it_once_with_a_mkdir_that_hides_a_race() {
            let host = Host::new("echo start >>runs; sleep 306");
            std::fs::create_dir_all(host.dir.path("tools")).unwrap();
            let mkdir = r#"for last; do :; done
/bin/mkdir "$@" 2>/dev/null || [ -d "$last" ]"#;
            host.dir.script("tools/mkdir", mkdir);
            starts_once(&host);
        }

        /// Older apps made a folder.
        #[test]
        fn a_lock_that_a_lost_connection_left_goes_after_a_minute() {
            let host = Host::new("sleep 307");
            let run = host.action("Run");
            let script = Tasks
                .script_from_list(&run, &host.list(), "laptop")
                .unwrap();
            let state = host.dir.path(".local/state/pilotlight/tasks");
            std::fs::create_dir_all(&state).unwrap();
            let lock = format!("{state}/{}.lock", run.item);
            for make in ["touch", "mkdir"] {
                assert!(Command::new(make).arg(&lock).status().unwrap().success());
                // A new one stays.
                assert!(!host.run(&script).0);
                assert!(!host.run(&script).0);
                let age = ["-t", "202601010000", &lock];
                assert!(Command::new("touch").args(age).status().unwrap().success());
                assert!(!host.run(&script).0);
                assert!(host.run(&script).0, "{make}");
                assert_eq!(host.act(&host.action("Stop")), QuickActionResult::Done);
            }
        }

        fn starts_once(host: &Host) {
            let run = host.action("Run");
            let script = Tasks
                .script_from_list(&run, &host.list(), "laptop")
                .unwrap();
            let results = std::thread::scope(|scope| {
                let starts: Vec<_> = (0..4)
                    .map(|_| scope.spawn(|| host.run(&script).0))
                    .collect();
                starts
                    .into_iter()
                    .map(|s| s.join().unwrap())
                    .collect::<Vec<_>>()
            });
            assert_eq!(results.iter().filter(|r| **r).count(), 1, "{results:?}");
            assert_eq!(host.act(&host.action("Stop")), QuickActionResult::Done);
            let runs = std::fs::read_to_string(host.dir.path("code/my app/runs")).unwrap();
            assert_eq!(runs, "start\n");
        }

        #[test]
        fn a_killed_task_has_no_result_and_its_number_is_not_trusted() {
            let host = Host::new("sleep 305");
            let run = host.action("Run");
            assert_eq!(host.act(&run), QuickActionResult::Started);
            let pid_file = host
                .dir
                .path(&format!(".local/state/pilotlight/tasks/{}/pid", run.item));
            let pid = std::fs::read_to_string(&pid_file).unwrap();
            // The whole process group.
            let group = format!("-{}", pid.trim());
            let kill = Command::new("kill").args(["-KILL", "--", &group]).status();
            assert!(kill.unwrap().success());
            let end = host.wait_for_end(&run.item);
            assert_eq!(end.message.as_deref(), Some(LOST));
            // The number belongs to another process now.
            std::fs::write(&pid_file, std::process::id().to_string()).unwrap();
            assert_eq!(host.wait_for_end(&run.item).message.as_deref(), Some(LOST));
        }

        #[test]
        fn the_log_is_never_larger_than_its_limit() {
            // 20 MB, then a last line.
            let host =
                Host::new("head -c 20000000 /dev/zero | tr '\\0' 'x' | fold -w 99; echo last");
            let run = host.action("Run");
            assert_eq!(host.act(&run), QuickActionResult::Started);
            let end = host.wait_for_end(&run.item).message.unwrap();
            assert!(end.starts_with("succeeded after "), "{end}");
            let folder = host
                .dir
                .path(&format!(".local/state/pilotlight/tasks/{}", run.item));
            let log = wait_for(|| match host.act(&host.action("Log")) {
                QuickActionResult::Text(text) if text.ends_with("last") => Some(text),
                _ => None,
            });
            assert_eq!(log.lines().count(), 100);
            let files = std::fs::read_dir(folder).unwrap();
            let size: u64 = files.map(|f| f.unwrap().metadata().unwrap().len()).sum();
            assert!(size < 13_000_000, "{size}");
        }

        #[test]
        fn lists_only_approved_projects_and_never_runs_one_with_a_dev_container() {
            let host = Host::new("echo a");
            host.define("inside", "echo b");
            std::fs::create_dir_all(host.dir.path("code/inside/.devcontainer")).unwrap();
            host.define("nested/web", "echo c");
            let elsewhere = host.dir.path("other/.vscode");
            std::fs::create_dir_all(&elsewhere).unwrap();
            std::fs::copy(
                host.dir.path("code/my app/.vscode/tasks.json"),
                format!("{elsewhere}/tasks.json"),
            )
            .unwrap();
            let rows: Vec<_> = host
                .items()
                .into_iter()
                .map(|i| (i.group.unwrap(), i.state, i.actions.len()))
                .collect();
            let expected = [
                ("~/code/inside", NO_DEV_CONTAINER, 0),
                ("~/code/my app", "not run yet", 1),
            ];
            assert_eq!(rows, expected.map(|(a, b, c)| (a.into(), b.into(), c)));

            // Also if the dev container is new, or above the project folder.
            let run = host.action_of("~/code/my app");
            std::fs::write(host.dir.path("code/.devcontainer.json"), "{}").unwrap();
            assert!(matches!(host.act(&run), QuickActionResult::Failed(_)));
            assert!(host.items().iter().all(|i| i.actions.is_empty()));
        }

        const ID: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

        impl Host {
            /// "my app" gets a dev container that Rootless Docker runs, and in it the project has its
            /// own command. The fake `docker exec` runs the script with the home folder of the container.
            fn with_dev_container(inside: &str) -> Host {
                let host = Host::new("echo on the host");
                std::fs::create_dir_all(host.dir.path("bin")).unwrap();
                std::fs::create_dir_all(host.dir.path("code/my app/.devcontainer")).unwrap();
                let mounted = host.dir.path("mnt/my app/.vscode");
                std::fs::create_dir_all(&mounted).unwrap();
                let file = serde_json::json!({"tasks": [
                    {"label": "build", "type": "shell", "command": inside}
                ]});
                std::fs::write(format!("{mounted}/tasks.json"), file.to_string()).unwrap();
                std::fs::create_dir_all(host.dir.path("container home")).unwrap();
                std::fs::create_dir_all(host.dir.path("run")).unwrap();
                host.dir.script(
                    "bin/docker",
                    r#"case "$*" in *"//$XDG_RUNTIME_DIR/docker.sock "*) ;; *) echo "not this daemon"; exit 1 ;; esac
echo "docker $*" >> "$HOME/calls"
while [ "${1#--}" != "$1" ]; do shift 2; done
case "$1" in
  ps) cat "$HOME/ids" ;;
  container) case "$*" in
      *'dev container'*) cat "$HOME/inspect" ;;
      *) head -n 1 "$HOME/inspect" | awk -F '\t' '{ print $3 " " $5 }' ;;
    esac ;;
  exec) shift; [ "$1" != --user ] || { echo "exec as $2" >> "$HOME/calls"; shift 2; }
    shift; cd / && exec env HOME="$HOME/container home" "$@" ;;
esac"#,
                );
                host.dir.script("bin/dockerd", "read -r line");
                // Before a real Docker of this computer, as on the runners of GitHub.
                std::fs::write(host.dir.path(".profile"), "PATH=\"$HOME/bin:$PATH\"\n").unwrap();
                host.container(true);
                host
            }

            fn container(&self, is_running: bool) {
                std::fs::write(self.dir.path("ids"), format!("{ID}\n")).unwrap();
                let inspect = format!(
                    "dev container\t{ID}\t{is_running}\t/app_devcontainer\t{}\n\
                     mount\t{}\t{}\nmetadata\t{:?}\n",
                    self.dir.path("code/my app"),
                    self.dir.path("code/my app"),
                    self.dir.path("mnt/my app"),
                    r#"[{"remoteUser":"root"},{"remoteUser":"vscode"}]"#,
                );
                std::fs::write(self.dir.path("inspect"), inspect).unwrap();
            }

            fn start_docker(&self) -> std::process::Child {
                let child = Command::new(self.dir.path("bin/dockerd"))
                    .stdin(std::process::Stdio::piped())
                    .spawn()
                    .unwrap();
                std::fs::write(self.dir.path("run/docker.pid"), child.id().to_string()).unwrap();
                child
            }

            fn calls(&self) -> String {
                let calls = std::fs::read_to_string(self.dir.path("calls")).unwrap_or_default();
                let _ = std::fs::remove_file(self.dir.path("calls"));
                calls
            }

            fn end_of(&self, item: &str) -> Option<TaskEnd> {
                let (_, output) = self.run(&ends_script(&[item.into()]));
                ends(&output, vec![item.into()]).pop()
            }
        }

        #[test]
        fn the_tasks_of_a_dev_container_run_only_in_it() {
            let host = Host::with_dev_container("echo in the container; pwd");
            let mut docker = host.start_docker();
            let item = host.items().remove(0);
            assert_eq!(item.command.as_deref(), Some("echo in the container; pwd"));
            assert_eq!(item.group.as_deref(), Some("~/code/my app"));
            let place = format!("@Rootless Docker/{ID}/vscode");
            assert!(item.id.ends_with(&place), "{item:?}");

            let run = host.action("Run");
            assert_eq!(host.act(&run), QuickActionResult::Started);
            assert!(host.calls().contains("exec as vscode\n"));
            let end = wait_for(|| host.end_of(&run.item)).message.unwrap();
            assert!(end.starts_with("succeeded after "), "{end}");
            let log = format!("in the container\n{}", host.dir.path("mnt/my app"));
            assert_eq!(host.act(&host.action("Log")), QuickActionResult::Text(log));
            let state = |home: &str| format!("{home}.local/state/pilotlight/tasks");
            assert!(std::fs::metadata(host.dir.path(&state("container home/"))).is_ok());
            assert!(std::fs::metadata(host.dir.path(&state(""))).is_err());

            // Stopped: it can only be started, and nothing runs in it.
            host.container(false);
            let item = host.items().remove(0);
            let labels: Vec<_> = item.actions.iter().map(|a| a.label.as_str()).collect();
            assert_eq!(
                (item.state.as_str(), labels),
                (DEV_CONTAINER_STOPPED, vec![START])
            );
            host.calls();
            assert_eq!(host.act(&item.actions[0]), QuickActionResult::Done);
            let calls = host.calls();
            assert!(calls.contains(&format!(" start {ID}\n")), "{calls}");
            assert!(!calls.contains(" exec "), "{calls}");
            // Its tasks did not end, but they can no longer be followed.
            let end = host.end_of(&run.item).unwrap().message;
            assert_eq!(end.as_deref(), Some(UNFOLLOWED));

            // Without one, and without Docker, nothing runs anywhere.
            std::fs::write(host.dir.path("ids"), "").unwrap();
            let item = host.items().remove(0);
            assert_eq!(
                (item.state.as_str(), item.actions.len()),
                (NO_DEV_CONTAINER, 0)
            );
            docker.kill().unwrap();
            docker.wait().unwrap();
            host.container(true);
            let item = host.items().remove(0);
            assert_eq!(
                (item.state.as_str(), item.actions.len()),
                (NO_DEV_CONTAINER, 0)
            );
            assert!(!host.calls().contains(" exec "));
        }

        impl Host {
            fn action_of(&self, group: &str) -> QuickAction {
                let item = self
                    .items()
                    .into_iter()
                    .find(|i| i.group.as_deref() == Some(group));
                item.unwrap().actions.remove(0)
            }
        }
    }
}
