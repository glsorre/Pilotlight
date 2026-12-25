//! Jupyter servers: see those that run, start one in a project folder from Settings, and stop one. A
//! start works like a task: detached, with its state and log in `STATE`. VS Code opens notebooks on
//! the host itself, so Pilotlight never opens one in the Mac's browser.
//!
//! The access token never leaves the host: the scripts remove it from what they print.

use super::tasks::{
    blocks, detached_start, is_key, key, last_run, state_functions_in, stop_script_in, LastRun,
    State, HAS_DEV_CONTAINER, LOST,
};
use super::{
    find_program, is_recent, plain_text, project_folders, quote, ItemFolders, ItemKind, Plugin,
    QuickAction, QuickActionItem, QuickActionResult, QuickActionTone, ACCOUNT, NOT_FOUND,
};
use crate::settings::HostSettings;
use crate::vitals::{duration, problem};
use std::collections::HashMap;

/// Pilotlight writes nowhere else on a host.
const STATE: &str = "$HOME/.local/state/pilotlight/notebooks";

const START: &str = "Start";
const STOP: &str = "Stop";
const LOG: &str = "Log";

const LABEL: &str = "Jupyter";
// Hard rule: the tasks of a project with a dev container never run on the host.
const NOT_HERE: &str = "Jupyter not found for this project";
const IN_DEV_CONTAINER: &str =
    "not available: the project has a dev container, and Pilotlight starts Jupyter only on the host";

pub struct Notebooks;

impl Plugin for Notebooks {
    fn title(&self) -> &'static str {
        "Notebooks"
    }

    fn list(&self, host: &HostSettings) -> Result<String, String> {
        Ok(list_script(&host.project_folders))
    }

    fn items(&self, output: &str, host: &str) -> Result<Vec<QuickActionItem>, String> {
        let listing = read(output);
        let mut items: Vec<_> = listing
            .projects
            .iter()
            .filter(|p| p.is_shown(&listing))
            .map(|p| project_item(p, &listing, host))
            .collect();
        items.extend(others(&listing).map(|s| server_item(s, listing.home, host)));
        match items.is_empty() {
            true => Err("Jupyter not found in the project folders, and no server runs".into()),
            false => Ok(items),
        }
    }

    fn needs_list(&self, action: &QuickAction) -> bool {
        action.label == START || action.label == STOP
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
        if action.label == STOP {
            return Ok(stop_from_list(action, &listing));
        }
        let project = listing.projects.iter().find(|p| p.key == action.item);
        let Some((project, Ok((program, subcommand)))) = project.map(|p| (p, p.jupyter)) else {
            return Err("This is not a quick action for notebooks.".into());
        };
        let group = project_folders::short(project.folder, listing.home);
        let about = format!(
            "{group}\n{LABEL}\n{}",
            command_of(program, subcommand, listing.home)
        );
        let find = format!(
            "program={}\nif [ ! -x \"$program\" ]; then echo 'jupyter: {NOT_FOUND}'; return 1; fi",
            quote(program)
        );
        let script = start_task(subcommand)?;
        Ok(detached_start(
            STATE,
            &project.key,
            &about,
            project.folder,
            &script,
            &find,
        ))
    }

    fn script(&self, action: &QuickAction) -> Result<String, String> {
        let wrong = || format!("{:?} is not a quick action for notebooks.", action.label);
        if !is_key(&action.item) {
            return Err(wrong());
        }
        match action.label.as_str() {
            LOG => Ok(log_script(&action.item)),
            _ => Err(wrong()),
        }
    }

    fn result(&self, action: &QuickAction, success: bool, output: &str) -> QuickActionResult {
        if !success {
            return QuickActionResult::Failed(problem(output, ACCOUNT));
        }
        match action.label.as_str() {
            LOG => QuickActionResult::Text(plain_text(output)),
            _ => QuickActionResult::Done,
        }
    }
}

/// A project folder where Jupyter can start.
struct Project<'a> {
    /// Names its last run in `STATE`.
    key: String,
    /// As from the project folders in the settings.
    folder: &'a str,
    /// The same folder without links.
    real: &'a str,
    /// The `jupyter` program, and its subcommand. Err = why it cannot start, for the user.
    jupyter: Result<(&'a str, &'a str), &'static str>,
}

impl Project<'_> {
    /// Only with Jupyter, or with something to stop or to read.
    fn is_shown(&self, listing: &Listing) -> bool {
        self.jupyter != Err(NOT_HERE)
            || listing.runs.contains_key(&self.key)
            || listing.servers.iter().any(|s| s.root_dir == self.real)
    }
}

struct Listing<'a> {
    now: u64,
    home: &'a str,
    projects: Vec<Project<'a>>,
    /// By key.
    runs: HashMap<String, LastRun>,
    servers: Vec<Server>,
}

fn read(output: &str) -> Listing<'_> {
    let mut listing = Listing {
        now: 0,
        home: "",
        projects: Vec::new(),
        runs: HashMap::new(),
        servers: Vec::new(),
    };
    let mut has_dev_container = false;
    for (line, text) in blocks(output) {
        match line[..] {
            ["now", time] => listing.now = time.parse().unwrap_or(0),
            ["home", path] => listing.home = path,
            ["project", folder, real] => {
                has_dev_container = false;
                listing.projects.push(Project {
                    key: key("jupyter", real, ""),
                    folder,
                    real,
                    jupyter: Err(NOT_HERE),
                });
            }
            ["dev container"] => has_dev_container = true,
            ["jupyter", program, command] => {
                if let Some(project) = listing.projects.last_mut() {
                    project.jupyter = match has_dev_container {
                        true => Err(IN_DEV_CONTAINER),
                        false => Ok((program, command)),
                    };
                }
            }
            ["server", pid] => {
                let server = serde_json::from_str::<Server>(&text);
                // Each server once, also if two places of runtime files are the same folder.
                let is_new = |s: &Server| !listing.servers.iter().any(|o| o.pid == s.pid);
                let is_its_own = |s: &Server| s.pid.to_string() == pid && !s.root_dir.is_empty();
                let server = server.ok().filter(|s| is_its_own(s) && is_new(s));
                listing.servers.extend(server);
            }
            ["run", key, started, state] => {
                if let Some(run) = last_run(started, state, &text) {
                    listing.runs.insert(key.to_string(), run);
                }
            }
            _ => {}
        }
    }
    listing
}

/// What runs, for the user and in `about`.
fn command_of(program: &str, subcommand: &str, home: &str) -> String {
    format!(
        "{} {subcommand} --no-browser",
        project_folders::short(program, home)
    )
}

fn project_item(project: &Project, listing: &Listing, host: &str) -> QuickActionItem {
    let group = project_folders::short(project.folder, listing.home);
    let name = group.rsplit('/').next().unwrap_or_default();
    let title = format!("{LABEL} in {name}");
    let last = listing.runs.get(&project.key);
    let by_pilotlight = last.is_some_and(|run| run.state.is_running());
    let has_server = listing.servers.iter().any(|s| s.root_dir == project.real);
    let is_running = by_pilotlight || has_server;
    let command = match project.jupyter {
        Ok((program, subcommand)) => Some(command_of(program, subcommand, listing.home)),
        Err(_) => last.map(|run| run.command.clone()),
    };
    let action = |label: &str, question: Option<String>| QuickAction {
        section: Notebooks.title().into(),
        item: project.key.clone(),
        label: label.into(),
        title: title.clone(),
        question,
        command: (label == START).then(|| command.clone()).flatten(),
    };
    let ago = |at| format!("{} ago", duration(listing.now.saturating_sub(at)));
    let mut actions = Vec::new();
    if is_running {
        actions.push(action(STOP, Some(format!("Stop {title} on {host}?"))));
    } else if project.jupyter.is_ok() {
        actions.push(action(START, None));
    }
    if last.is_some() {
        actions.push(action(LOG, None));
    }
    let state = match last.map(|run| (run, &run.state)) {
        _ if is_running && !by_pilotlight => format!(
            "running{}, not started by Pilotlight",
            on_ports(&listing.servers, project.real)
        ),
        Some((run, State::Running | State::Leftover { .. })) => format!(
            "running{}, for {}",
            on_ports(&listing.servers, project.real),
            duration(listing.now.saturating_sub(run.started))
        ),
        Some((run, State::Stopped)) => format!("stopped, started {}", ago(run.started)),
        Some((_, State::Ended { code, at })) => match code {
            0 => format!("ended, {}", ago(*at)),
            _ => format!("ended with exit code {code}, {}", ago(*at)),
        },
        Some((_, State::Lost)) => LOST.into(),
        None => "not running".into(),
    };
    let tone = match last.map(|run| &run.state) {
        Some(State::Ended { code, .. }) if *code != 0 && !is_running => QuickActionTone::Failed,
        _ if is_running => QuickActionTone::Working,
        _ => QuickActionTone::Quiet,
    };
    let ended = last.and_then(|run| match run.state {
        State::Ended { at, .. } => Some(at),
        _ => None,
    });
    QuickActionItem {
        lasting_key: None,
        id: project.key.clone(),
        label: LABEL.into(),
        state,
        tone,
        detail: project.jupyter.err().unwrap_or_default().into(),
        command,
        group: Some(group),
        place: None,
        inside_of: None,
        folders: ItemFolders::First(vec![project.folder.into()]),
        project: None,
        kind: Some(ItemKind::NotebookServer),
        needs_user: tone == QuickActionTone::Failed
            && ended.is_some_and(|at| is_recent(at, listing.now)),
        panel_detail: None,
        listens: false,
        is_active: is_running,
        actions,
    }
}

/// The servers in no project folder of the list, in the order of the list.
fn others<'a>(listing: &'a Listing) -> impl Iterator<Item = &'a Server> {
    let projects: Vec<_> = listing.projects.iter().map(|p| p.real).collect();
    let others = listing.servers.iter();
    others.filter(move |s| !projects.contains(&s.root_dir.as_str()))
}

fn server_item(server: &Server, home: &str, host: &str) -> QuickActionItem {
    let group = project_folders::short(&server.root_dir, home);
    let name = group.rsplit('/').next().unwrap_or_default();
    let title = format!("{LABEL} in {name}");
    let id = server.id();
    let stop = QuickAction {
        section: Notebooks.title().into(),
        item: id.clone(),
        label: STOP.into(),
        question: Some(format!("Stop {title} on {host}?")),
        title,
        command: None,
    };
    QuickActionItem {
        lasting_key: None,
        id,
        label: LABEL.into(),
        state: format!(
            "running{}",
            on_ports(std::slice::from_ref(server), &server.root_dir)
        ),
        tone: QuickActionTone::Working,
        detail: String::new(),
        command: None,
        group: Some(group),
        place: None,
        inside_of: None,
        folders: ItemFolders::First(vec![server.root_dir.clone()]),
        project: None,
        kind: Some(ItemKind::NotebookServer),
        needs_user: false,
        panel_detail: None,
        listens: false,
        is_active: true,
        actions: vec![stop],
    }
}

/// A run that Pilotlight started ends with all that it started. A server that it did not start ends
/// as on Control-C: the signal to end, never a kill.
fn stop_from_list(action: &QuickAction, listing: &Listing) -> String {
    let run = listing.runs.get(&action.item);
    if run.is_some_and(|run| run.state.is_running()) {
        return stop_script_in(STATE, &action.item);
    }
    let project = listing.projects.iter().find(|p| p.key == action.item);
    let pids: Vec<_> = match project {
        Some(project) => listing
            .servers
            .iter()
            .filter(|s| s.root_dir == project.real)
            .map(|s| s.pid)
            .collect(),
        None => others(listing)
            .filter(|s| s.id() == action.item)
            .map(|s| s.pid)
            .collect(),
    };
    end_script(&pids)
}

/// From the runtime file of a Jupyter server, without the token.
#[derive(serde::Deserialize)]
struct Server {
    #[serde(default)]
    pid: u32,
    /// 0 = it listens on a socket.
    #[serde(default)]
    port: u16,
    /// Notebook before version 7 calls it `notebook_dir`.
    #[serde(default, alias = "notebook_dir")]
    root_dir: String,
}

impl Server {
    /// The `item` of its quick action, if it is in no project folder.
    fn id(&self) -> String {
        format!("server/{}", self.pid)
    }
}

/// Filters what Jupyter prints, and its runtime files: removes the access token, also from a URL in a
/// URL. Line by line, so a log gets each line at once.
const WITHOUT_TOKEN: &str = r#"LC_ALL=C awk '{
  gsub(/token(=|%3[Dd])[^&" \t]*/, "token=…")
  gsub(/"token": *"[^"]*"/, "\"token\": \"…\"")
  print
  fflush()
}'"#;

/// The last 100 lines.
fn log_script(key: &str) -> String {
    format!(
        r#"cd "{STATE}/{key}" 2>/dev/null || {{ echo 'there is no log'; return 1; }}
cat log.2 log.1 log 2>/dev/null | tail -n 100 | tail -c 200000
return 0"#
    )
}

/// The task of a start: Jupyter's output, which has the token, is written to the log only through
/// `WITHOUT_TOKEN`, one line at a time: `mawk` waits for more input before it writes. The exit code
/// is Jupyter's. `subcommand` is checked: it goes into the script.
fn start_task(subcommand: &str) -> Result<String, String> {
    if !SUBCOMMANDS.contains(&subcommand) {
        return Err("This is not a quick action for notebooks.".into());
    }
    Ok(format!(
        r#"exec 4>&1
status=$(
  {{
    {{
      "$program" {subcommand} --no-browser 2>&1 3>&- 4>&-
      echo "$?" >&3
    }} | (
      # A stop reaches Jupyter, which then writes its last lines.
      trap '' TERM
      while IFS= read -r line || [ -n "$line" ]; do
        printf '%s\n' "$line" | {WITHOUT_TOKEN} >&4
      done
    )
  }} 3>&1
)
exit "$status""#
    ))
}

/// Of `jupyter`, in this order.
const SUBCOMMANDS: &[&str] = &["lab", "notebook"];

/// Where the servers in this folder listen, for the user. Empty if none does yet.
fn on_ports(servers: &[Server], folder: &str) -> String {
    let ports: Vec<_> = servers
        .iter()
        .filter(|s| s.root_dir == folder)
        .map(|s| match s.port {
            0 => "on a socket".to_string(),
            port => format!("on port {port}"),
        })
        .collect();
    match ports.is_empty() {
        true => String::new(),
        false => format!(" {}", ports.join(" and ")),
    }
}

/// `sh`: `runtime_files`, which prints the runtime file of each server, and `is_server PID`. A file is
/// left when a server was killed or the host lost power, and its number can belong to another process
/// by now, also to a kernel, whose command line names its own runtime file.
pub(super) const SERVERS: &str = r#"runtime_files() {
  # The places of `jupyter --runtime-dir`.
  for runtime in "$JUPYTER_RUNTIME_DIR" "${XDG_DATA_HOME:-$HOME/.local/share}/jupyter/runtime" \
    "$HOME/Library/Jupyter/runtime"; do
    [ -n "$runtime" ] && [ -d "$runtime" ] || continue
    for file in "$runtime"/jpserver-*.json "$runtime"/nbserver-*.json; do
      [ -f "$file" ] && printf '%s\n' "$file"
    done
  done
}

is_server() {
  runtime_files | grep -q -e "/jpserver-$1\.json\$" -e "/nbserver-$1\.json\$" || return 1
  args=$({
    2>/dev/null tr '\0' ' ' <"/proc/$1/cmdline" || ps -ww -o args= -p "$1" 2>/dev/null
  })
  case "$args" in
    *kernel*) return 1 ;;
    *jupyter-lab* | *jupyter-notebook* | *jupyter-server* | *"jupyter lab"* | *"jupyter notebook"* | \
      *"jupyter server"* | *jupyterlab* | *jupyter_server* | *notebook.app*) return 0 ;;
  esac
  return 1
}"#;

/// Like Control-C: the signal to end, never a kill.
fn end_script(pids: &[u32]) -> String {
    let pids: Vec<_> = pids.iter().map(u32::to_string).collect();
    format!(
        r#"{SERVERS}
left() {{
  for pid in {pids}; do
    if is_server "$pid"; then echo "$pid"; fi
  done
}}

all=$(left)
if [ -z "$all" ]; then echo 'it no longer runs'; return 1; fi
kill -TERM $all || return 1
tries=0
while [ -n "$(left)" ] && [ "$tries" -lt 50 ]; do sleep 0.2; tries=$((tries + 1)); done
if [ -n "$(left)" ]; then echo 'it has not stopped after 10 s'; return 1; fi
return 0"#,
        pids = pids.join(" ")
    )
}

/// Only reads.
fn list_script(folders: &[String]) -> String {
    let globs: Vec<_> = folders.iter().map(|f| project_folders::glob(f)).collect();
    format!(
        r#"{find}
{state}
{HAS_DEV_CONTAINER}
{SERVERS}
newline='
'
tab=$(printf '\t')
global=$(find_program jupyter)

# The project's own first.
jupyter_of() {{
  for program in "${{1%/}}/.venv/bin/jupyter" "$global"; do
    [ -x "$program" ] || continue
    for command in {subcommands}; do
      if [ -x "$(dirname "$program")/jupyter-$command" ]; then
        printf 'jupyter\t%s\t%s\n' "$program" "$command"
        return
      fi
    done
  done
}}

project() {{ (
  cd "$1" 2>/dev/null || exit
  real=$(pwd -P)
  case "$1$real" in *"$newline"* | *"$tab"*) exit ;; esac
  printf 'project\t%s\t%s\n' "$1" "$real"
  if has_dev_container; then echo 'dev container'; fi
  jupyter_of "$1"
) }}

printf 'now\t%s\nhome\t%s\n' "$(date +%s)" "$HOME"
for folder in {globs}; do project "$folder"; done
list_runs

runtime_files | while IFS= read -r file; do
  pid=${{file##*-}}
  pid=${{pid%.json}}
  case "$pid" in '' | *[!0-9]*) continue ;; esac
  if is_server "$pid"; then
    printf 'server\t%s\n' "$pid"
    {WITHOUT_TOKEN} "$file" | indented
  fi
done
"#,
        find = find_program(&["jupyter"]),
        state = state_functions_in(STATE),
        subcommands = SUBCOMMANDS.join(" "),
        globs = globs.join(" "),
    )
}
/// The scripts themselves, with real processes and a fake Jupyter.
#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    mod on_a_host {
        use super::*;
        use crate::test_dir::TestDir;
        use std::process::Command;
        use std::time::{Duration, Instant};

        /// Like JupyterLab: writes its runtime file with the token, prints the token, and ends on TERM.
        const JUPYTER: &str = r#"runtime=$HOME/.local/share/jupyter/runtime
mkdir -p "$runtime"
file=$runtime/jpserver-$$.json
trap 'rm -f "$file"; echo "received signal 15, stopping"; exit 0' TERM
printf '{\n  "pid": %s,\n  "port": 8888,\n  "root_dir": "%s",\n  "token": "secret123",\n  "url": "http://localhost:8888/"\n}' "$$" "$(pwd -P)" >"$file"
echo "http://localhost:8888/lab?token=secret123"
echo "http://127.0.0.1:8888/lab?token=secret123&a=b"
echo "http://localhost:8888/login?next=%2Flab%3Ftoken%3Dsecret123"
# Ends by itself after a minute, also if a test fails.
i=0
while [ $i -lt 600 ]; do sleep 0.1; i=$((i + 1)); done"#;

        struct Host {
            dir: TestDir,
            settings: HostSettings,
        }

        impl Host {
            fn new() -> Host {
                Host {
                    dir: TestDir::new(),
                    settings: HostSettings {
                        name: "laptop".into(),
                        project_folders: vec!["~/code/*".into()],
                        ..Default::default()
                    },
                }
            }

            /// A project with JupyterLab in its own `.venv`.
            fn project(&self, name: &str) {
                let bin = format!("code/{name}/.venv/bin");
                std::fs::create_dir_all(self.dir.path(&bin)).unwrap();
                self.dir.script(&format!("{bin}/jupyter"), JUPYTER);
                self.dir.script(&format!("{bin}/jupyter-lab"), "exit 1");
            }

            fn home(&self) -> String {
                self.dir.path("").trim_end_matches('/').into()
            }

            fn run(&self, script: &str) -> (bool, String) {
                let script = format!("main() {{\n{script}\n}}\nmain </dev/null");
                let out = Command::new("sh")
                    .args(["-c", &script])
                    .env("HOME", self.home())
                    .env("SHELL", "/bin/sh")
                    .env("PATH", "/usr/bin:/bin")
                    .output()
                    .unwrap();
                assert!(out.stderr.is_empty(), "{out:?}");
                (out.status.success(), String::from_utf8(out.stdout).unwrap())
            }

            fn list(&self) -> String {
                self.run(&Notebooks.list(&self.settings).unwrap()).1
            }

            fn items(&self) -> Vec<QuickActionItem> {
                Notebooks.items(&self.list(), "laptop").unwrap()
            }

            fn action(&self, label: &str) -> QuickAction {
                let item = self.items().remove(0);
                let found = item.actions.iter().find(|a| a.label == label);
                found.unwrap_or_else(|| panic!("{item:?}")).clone()
            }

            fn act(&self, action: &QuickAction) -> QuickActionResult {
                let script = match Notebooks.needs_list(action) {
                    true => Notebooks.script_from_list(action, &self.list(), "laptop"),
                    false => Notebooks.script(action),
                };
                match script {
                    Ok(script) => {
                        let (success, output) = self.run(&script);
                        Notebooks.result(action, success, &output)
                    }
                    Err(e) => QuickActionResult::Failed(e),
                }
            }

            /// Until the first item has this state.
            fn wait_for(&self, state: &str) -> QuickActionItem {
                let start = Instant::now();
                loop {
                    let item = self.items().remove(0);
                    if item.state.starts_with(state) {
                        return item;
                    }
                    assert!(start.elapsed() < Duration::from_secs(20), "{item:?}");
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        }

        #[test]
        fn offers_to_start_jupyter_of_the_project() {
            let host = Host::new();
            host.project("data");
            let items = host.items();
            assert_eq!(items.len(), 1, "{items:?}");
            let item = &items[0];
            assert_eq!(item.label, "Jupyter");
            assert_eq!(item.group.as_deref(), Some("~/code/data"));
            assert_eq!(item.state, "not running");
            assert!(!item.is_active);
            let labels: Vec<_> = item.actions.iter().map(|a| a.label.as_str()).collect();
            assert_eq!(labels, ["Start"]);
            let command = "~/code/data/.venv/bin/jupyter lab --no-browser";
            assert_eq!(item.command.as_deref(), Some(command));
            assert_eq!(item.actions[0].question, None);
        }

        #[test]
        fn runs_until_the_user_stops_it_and_never_shows_the_token() {
            let host = Host::new();
            host.project("data");
            assert_eq!(host.act(&host.action("Start")), QuickActionResult::Done);
            let item = host.wait_for("running on port 8888");
            assert!(item.is_active);
            assert_eq!(item.tone, QuickActionTone::Working);
            assert!(!host.list().contains("secret123"));

            let QuickActionResult::Text(log) = host.act(&host.action("Log")) else {
                panic!()
            };
            assert!(log.contains("http://localhost:8888/lab?token=…\n"), "{log}");
            assert!(
                log.contains("http://127.0.0.1:8888/lab?token=…&a=b"),
                "{log}"
            );
            assert!(!log.contains("secret123"), "{log}");
            let state = host.dir.path(".local/state/pilotlight");
            let grep = Command::new("grep")
                .args(["-r", "secret123", &state])
                .output();
            assert_eq!(
                grep.unwrap().status.code(),
                Some(1),
                "the token is kept on the host"
            );

            let stop = host.action("Stop");
            let question = "Stop Jupyter in data on laptop?";
            assert_eq!(stop.question.as_deref(), Some(question));
            assert_eq!(host.act(&stop), QuickActionResult::Done);
            let item = host.items().remove(0);
            assert!(item.state.starts_with("stopped, started "), "{item:?}");
            assert!(!item.is_active);
            let log = host.act(&host.action("Log"));
            assert!(matches!(log, QuickActionResult::Text(t) if t.ends_with("stopping")));
            assert!(host.action("Start").question.is_none());
        }

        #[test]
        fn stops_also_the_servers_that_it_did_not_start() {
            let host = Host::new();
            host.project("data");
            let elsewhere = host.dir.path("elsewhere");
            std::fs::create_dir_all(&elsewhere).unwrap();
            let start = |folder: &str| {
                Command::new(host.dir.path("code/data/.venv/bin/jupyter"))
                    .arg("lab")
                    .current_dir(folder)
                    .env("HOME", host.home())
                    .stdout(std::process::Stdio::null())
                    .spawn()
                    .unwrap()
            };
            let started = Instant::now();
            let mut servers = [start(&host.dir.path("code/data")), start(&elsewhere)];
            let items = loop {
                let items = host.items();
                if items.iter().filter(|i| i.is_active).count() == 2 {
                    break items;
                }
                assert!(started.elapsed() < Duration::from_secs(20), "{items:?}");
                std::thread::sleep(Duration::from_millis(50));
            };
            assert!(!host.list().contains("secret123"));
            let [project, other] = &items[..] else {
                panic!("{items:?}")
            };
            assert_eq!(
                project.state,
                "running on port 8888, not started by Pilotlight"
            );
            assert_eq!(other.group.as_deref(), Some("~/elsewhere"));
            let first = |folder: &str| ItemFolders::First(vec![folder.into()]);
            assert_eq!(other.folders, first(&elsewhere));
            assert_eq!(project.folders, first(&host.dir.path("code/data")));
            assert_eq!(other.state, "running on port 8888");
            assert_eq!(other.command, None);
            let question = "Stop Jupyter in elsewhere on laptop?";
            assert_eq!(other.actions[0].question.as_deref(), Some(question));

            assert_eq!(host.act(&other.actions[0]), QuickActionResult::Done);
            assert!(servers[1].wait().unwrap().success());
            assert_eq!(host.act(&project.actions[0]), QuickActionResult::Done);
            assert!(servers[0].wait().unwrap().success());
            let items = host.items();
            assert_eq!(items.len(), 1, "{items:?}");
            assert_eq!(items[0].state, "not running");
            // It ended: the same Stop again does not run.
            let again = host.act(&other.actions[0]);
            assert!(matches!(again, QuickActionResult::Failed(_)), "{again:?}");
        }

        #[test]
        fn never_starts_jupyter_on_the_host_for_a_project_with_a_dev_container() {
            let host = Host::new();
            host.project("web");
            std::fs::create_dir_all(host.dir.path("code/web/.devcontainer")).unwrap();
            let item = host.items().remove(0);
            assert!(item.actions.is_empty(), "{item:?}");
            assert!(item.detail.contains("dev container"), "{item:?}");
            let start = QuickAction {
                section: "Notebooks".into(),
                item: item.id.clone(),
                label: "Start".into(),
                title: "Jupyter in web".into(),
                question: None,
                command: item.command.clone(),
            };
            assert!(matches!(host.act(&start), QuickActionResult::Failed(_)));
        }

        #[test]
        fn refuses_what_is_not_on_the_list() {
            let host = Host::new();
            host.project("data");
            let start = host.action("Start");
            let wrong = |item: &str, label: &str| QuickAction {
                item: item.into(),
                label: label.into(),
                ..start.clone()
            };
            let pid = std::process::id().to_string();
            for action in [
                wrong("server/1", "Stop"),
                wrong(&format!("server/{pid}"), "Stop"),
                wrong("$(reboot)", "Log"),
                wrong(&start.item, "Remove"),
                QuickAction {
                    command: Some("rm -rf ~".into()),
                    ..start.clone()
                },
            ] {
                let result = host.act(&action);
                assert!(matches!(result, QuickActionResult::Failed(_)), "{action:?}");
            }
        }

        #[test]
        fn a_kernel_never_passes_for_a_server_whose_file_was_left() {
            let host = Host::new();
            let runtime = host.dir.path(".local/share/jupyter/runtime");
            std::fs::create_dir_all(&runtime).unwrap();
            // As VS Code starts a kernel on the host.
            let kernel_file = format!("{runtime}/kernel-1.json");
            let mut kernel = Command::new("sh")
                .args(["-c", "sleep 30", "ipykernel_launcher", "-f", &kernel_file])
                .spawn()
                .unwrap();
            let left = |pid: u32, in_file: u32| {
                let text = format!(r#"{{"pid": {in_file}, "port": 8888, "root_dir": "/tmp"}}"#);
                std::fs::write(format!("{runtime}/jpserver-{pid}.json"), text).unwrap();
            };
            left(kernel.id(), kernel.id());
            // Another server's file with this number.
            left(std::process::id(), 1);
            let items = Notebooks.items(&host.list(), "laptop");
            kernel.kill().unwrap();
            kernel.wait().unwrap();
            assert!(items.is_err(), "{items:?}");
        }

        #[test]
        fn a_run_stays_stoppable_when_jupyter_is_gone() {
            let host = Host::new();
            host.project("data");
            assert_eq!(host.act(&host.action("Start")), QuickActionResult::Done);
            host.wait_for("running on port 8888");
            std::fs::remove_dir_all(host.dir.path("code/data/.venv")).unwrap();
            let items = host.items();
            assert_eq!(items.len(), 1, "{items:?}");
            assert!(
                items[0].state.starts_with("running on port 8888"),
                "{items:?}"
            );
            assert_eq!(host.act(&host.action("Stop")), QuickActionResult::Done);
            let item = host.items().remove(0);
            assert!(item.state.starts_with("stopped"), "{item:?}");
            assert_eq!(item.detail, "Jupyter not found for this project");
            let labels: Vec<_> = item.actions.iter().map(|a| a.label.as_str()).collect();
            assert_eq!(labels, ["Log"]);
        }

        #[test]
        fn without_jupyter_says_so() {
            let host = Host::new();
            std::fs::create_dir_all(host.dir.path("code/empty")).unwrap();
            let error = Notebooks.items(&host.list(), "laptop").unwrap_err();
            assert_eq!(
                error,
                "Jupyter not found in the project folders, and no server runs"
            );
        }
    }
}
