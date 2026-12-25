//! Dev servers: the programs that listen on a TCP port from inside a project folder from Settings,
//! whoever started them, on the host and in its running dev containers. See which ones run, and stop
//! one. What Tasks and Notebooks already show is left out here.
//!
//! Hard rule: their arguments never leave the host, because they can contain secrets. The scripts
//! report only a short name.

use super::coding_agents::is_coding_agent;
use super::containers::{self, in_item, in_place, Container, ANSWER, ANSWERED};
use super::notebooks::SERVERS;
use super::tasks::{
    blocks, inside, state_functions, DevProject, Inside, HAS_DEV_CONTAINER, NO_ANSWER,
    NO_DEV_CONTAINER,
};
use super::{
    plain_text, project_folders, quote, ItemFolders, ItemKind, Plugin, QuickAction,
    QuickActionItem, QuickActionResult, QuickActionTone, ACCOUNT,
};
use crate::settings::HostSettings;
use crate::vitals::{duration, problem};
use std::collections::BTreeSet;

const STOP: &str = "Stop";

/// In the path of a program that belongs to VS Code itself.
const VSCODE_SERVER: &[&str] = &["/.vscode-server", "/vscode/vscode-server/"];
/// A kernel belongs to a notebook, and listens on several ports.
const KERNEL: &str = "ipykernel_launcher";

pub struct DevServers;

impl Plugin for DevServers {
    fn title(&self) -> &'static str {
        "Dev servers"
    }

    fn list(&self, host: &HostSettings) -> Result<String, String> {
        if host.project_folders.is_empty() {
            return Err("add a project folder for this host in Settings".into());
        }
        Ok(list_script(&host.project_folders))
    }

    /// The servers in the running dev containers of the projects.
    fn list_inside(&self, output: &str) -> Option<String> {
        let listing = read(output);
        let mut found: Vec<(&containers::DevContainer, Vec<String>)> = Vec::new();
        for &project in &listing.in_dev_containers {
            let Inside::Runs(dev, inner) = inside(project, &listing.dev_containers) else {
                continue;
            };
            let call = format!("project {} {}", quote(&inner), quote(project.folder));
            match found.iter_mut().find(|(d, _)| d.container == dev.container) {
                Some((_, calls)) => calls.push(call),
                None => found.push((dev, vec![call])),
            }
        }
        let scripts = found.iter().map(|(dev, calls)| {
            let script = servers_script(&calls.join("\n"), "");
            dev.container.list_in(&dev.name, &script)
        });
        let script: String = scripts.collect();
        (!script.is_empty()).then_some(script)
    }

    fn items(&self, output: &str, host: &str) -> Result<Vec<QuickActionItem>, String> {
        let listing = read(output);
        let mut items: Vec<_> = listing.servers.iter().map(|s| item(s, host)).collect();
        items.extend(unread(&listing));
        items.sort_by_key(|i| {
            let group = i.group.as_ref();
            let position = listing.order.iter().position(|g| Some(g) == group);
            position.unwrap_or(usize::MAX)
        });
        match items.is_empty() {
            true => Err("no dev servers in the project folders".into()),
            false => Ok(items),
        }
    }

    fn needs_list(&self, _: &QuickAction) -> bool {
        true
    }

    fn script_from_list(
        &self,
        action: &QuickAction,
        list: &str,
        host: &str,
    ) -> Result<String, String> {
        let listing = read(list);
        let server = listing
            .servers
            .iter()
            .find(|s| item(s, host).actions.contains(action));
        let server = server.ok_or("it has changed since the list was read. Look at it again.")?;
        Ok(in_place(stop_script(server), server.place.as_ref()))
    }

    fn script(&self, action: &QuickAction) -> Result<String, String> {
        Err(format!(
            "{:?} is not a quick action for dev servers.",
            action.label
        ))
    }

    fn result(&self, _: &QuickAction, success: bool, output: &str) -> QuickActionResult {
        match success {
            true => QuickActionResult::Done,
            false => QuickActionResult::Failed(problem(output, ACCOUNT)),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Process {
    id: u32,
    parent: u32,
    /// When it started, only to tell it from another process with the same number. ASCII letters and
    /// digits: it goes into a script.
    start: String,
}

/// A row of the list.
#[derive(Debug, Clone)]
struct Server {
    /// Of the processes that listen on its ports, those that started the others. Never empty.
    top: Vec<Process>,
    /// Never empty.
    ports: BTreeSet<u16>,
    seconds: u64,
    name: String,
    /// It listens on more than `localhost`.
    is_open: bool,
    /// The project folder, for the user.
    group: String,
    /// On the host: the one it runs in, then the project folder. Not without links.
    folders: Vec<String>,
    /// The dev container where it runs, with its name for the user. None = on the host.
    place: Option<Container>,
    place_name: String,
}

impl Server {
    /// Workers share the port of the process that started them.
    fn is_same(&self, other: &Server) -> bool {
        let related = self.top.iter().any(|a| {
            let mut others = other.top.iter();
            others.any(|b| a.parent == b.id || b.parent == a.id || a.parent == b.parent)
        });
        related && self.place == other.place && !self.ports.is_disjoint(&other.ports)
    }

    fn add(&mut self, other: Server) {
        let is_child = |of: &[Process], p: &Process| of.iter().any(|o| o.id == p.parent);
        if other.top.iter().any(|p| is_child(&self.top, p)) {
            // Already known by the process that started it.
        } else if self.top.iter().any(|p| is_child(&other.top, p)) {
            self.top = other.top;
            self.name = other.name;
            self.group = other.group;
            self.folders = other.folders;
            self.seconds = other.seconds;
        } else {
            self.top.extend(other.top);
            self.seconds = self.seconds.max(other.seconds);
        }
        self.ports.extend(other.ports);
        self.is_open |= other.is_open;
    }
}

struct Listing<'a> {
    servers: Vec<Server>,
    in_dev_containers: Vec<DevProject<'a>>,
    dev_containers: Vec<containers::DevContainer>,
    /// The tags of the dev containers that answered.
    answered: Vec<String>,
    /// By tag: why a dev container did not answer, for the user.
    failures: Vec<(String, String)>,
    home: &'a str,
    /// The groups, in the order of the project folders.
    order: Vec<String>,
}

/// Reads the output of `list_script`, then of `list_inside`.
fn read(output: &str) -> Listing<'_> {
    let mut listing = Listing {
        servers: Vec::new(),
        in_dev_containers: Vec::new(),
        dev_containers: Vec::new(),
        answered: Vec::new(),
        failures: Vec::new(),
        home: "",
        order: Vec::new(),
    };
    let (mut folder, mut real) = ("", "");
    let (mut place, mut place_name) = (None, "");
    // The process that the next lines are about.
    let mut current: Option<Server> = None;
    for (line, text) in blocks(output) {
        match line[..] {
            ["home", path] => listing.home = path,
            ["project", path, path_without_links] => {
                (folder, real) = (path, path_without_links);
                listing
                    .order
                    .push(project_folders::short(path, listing.home));
            }
            ["dev container", config] => listing.in_dev_containers.push(DevProject {
                folder,
                real,
                config,
            }),
            ["containers"] => listing.dev_containers = containers::dev_containers(&text),
            // Only a container prints this, and what follows is from there.
            [ANSWER, tag, name] => (place, place_name) = (Container::from_tag(tag), name),
            [ANSWERED] => listing.answered.extend(place.as_ref().map(Container::tag)),
            [containers::NO_ANSWER] => {
                if let Some(container) = &place {
                    let why = problem(&text, ACCOUNT);
                    listing.failures.push((container.tag(), why));
                }
            }
            // `shown`: the project folder on the host.
            ["server", id, parent, start, seconds, shown] => {
                current = process(id, parent, start).map(|process| Server {
                    top: vec![process],
                    ports: BTreeSet::new(),
                    // Negative if the clock of a container is its own.
                    seconds: seconds.parse().unwrap_or(0),
                    name: String::new(),
                    is_open: false,
                    group: project_folders::short(shown, listing.home),
                    folders: vec![shown.into()],
                    place: place.clone(),
                    place_name: place_name.into(),
                });
            }
            ["folder", folder] => {
                if let Some(server) = &mut current {
                    let dev =
                        |c: &Container| listing.dev_containers.iter().find(|d| d.container == *c);
                    let on_host = match &server.place {
                        None => Some(folder.to_string()),
                        Some(container) => dev(container).and_then(|d| d.folder_outside(folder)),
                    };
                    server.folders.splice(0..0, on_host);
                }
            }
            ["port", port, reach] => {
                if let (Some(server), Ok(port)) = (&mut current, port.parse()) {
                    server.ports.insert(port);
                    // In a dev container, this says nothing about the network of the host.
                    server.is_open |= reach == "network" && server.place.is_none();
                }
            }
            ["program"] => {
                let (name, program) = text.split_once('\n').unwrap_or((&text, ""));
                if let Some(mut server) = current.take() {
                    server.name = plain_text(name);
                    if !server.ports.is_empty() && !is_left_out(name, program) {
                        add(&mut listing.servers, server);
                    }
                }
            }
            _ => {}
        }
    }
    listing
}

fn process(id: &str, parent: &str, start: &str) -> Option<Process> {
    let is_fine = !start.is_empty() && start.chars().all(|c| c.is_ascii_alphanumeric());
    Some(Process {
        id: id.parse().ok().filter(|id| *id > 1)?,
        parent: parent.parse().ok()?,
        start: is_fine.then(|| start.into())?,
    })
}

fn is_left_out(name: &str, program: &str) -> bool {
    VSCODE_SERVER.iter().any(|folder| program.contains(folder))
        || is_coding_agent(program)
        // One that `node` runs.
        || is_coding_agent(name)
        || name == KERNEL
}

fn add(servers: &mut Vec<Server>, mut new: Server) {
    // It can join two that were apart until now.
    while let Some(at) = servers.iter().position(|s| s.is_same(&new)) {
        let mut old = servers.remove(at);
        old.add(new);
        new = old;
    }
    servers.push(new);
}

/// "on port 1", "on ports 1 and 2".
pub(super) fn on_ports(ports: &BTreeSet<u16>) -> String {
    let ports: Vec<_> = ports.iter().map(u16::to_string).collect();
    match &ports[..] {
        [] => String::new(),
        [port] => format!("on port {port}"),
        [first @ .., last] => format!("on ports {} and {last}", first.join(", ")),
    }
}

fn item(server: &Server, host: &str) -> QuickActionItem {
    let port = server.ports.first().copied().unwrap_or_default();
    let ids: Vec<_> = server
        .top
        .iter()
        .map(|p| format!("{}.{}", p.id, p.start))
        .collect();
    let id = format!("{}:{port}", ids.join("+"));
    let id = in_item(&id, server.place.as_ref());
    let project = server.group.rsplit('/').next().unwrap_or_default();
    let ports = on_ports(&server.ports);
    let title = format!("{} {ports} in {project}", server.name);
    let place = server
        .place
        .as_ref()
        .map(|_| format!("dev container {}", server.place_name));
    let on = match &place {
        Some(place) => format!("{host}, in its {place}"),
        None => host.into(),
    };
    let stop = QuickAction {
        section: DevServers.title().into(),
        item: id.clone(),
        label: STOP.into(),
        question: Some(format!("Stop {title} on {on}?")),
        title,
        command: None,
    };
    QuickActionItem {
        id,
        // The same after the server starts again.
        lasting_key: Some(format!("{}:{port}", server.group)),
        label: server.name.clone(),
        state: format!("running for {} {ports}", duration(server.seconds)),
        tone: QuickActionTone::Working,
        detail: match server.is_open {
            true => "open to the network".into(),
            false => String::new(),
        },
        command: None,
        group: Some(server.group.clone()),
        place,
        inside_of: None,
        folders: ItemFolders::First(server.folders.clone()),
        project: None,
        kind: Some(ItemKind::DevServer),
        needs_user: false,
        panel_detail: None,
        listens: false,
        is_active: true,
        actions: vec![stop],
    }
}

/// A row for each project whose dev container may run servers that Pilotlight cannot see.
fn unread<'a>(listing: &'a Listing) -> impl Iterator<Item = QuickActionItem> + 'a {
    listing.in_dev_containers.iter().filter_map(|&project| {
        let (place, why) = match inside(project, &listing.dev_containers) {
            Inside::Runs(dev, _) => {
                let tag = dev.container.tag();
                if listing.answered.contains(&tag) {
                    return None;
                }
                let why = listing.failures.iter().find(|(t, _)| *t == tag);
                let why = match why {
                    Some((_, why)) => format!("{NO_ANSWER}: {why}"),
                    None => NO_ANSWER.into(),
                };
                (Some(format!("dev container {}", dev.name)), why)
            }
            // Nothing runs in it.
            Inside::Stopped(_) | Inside::Unavailable(NO_DEV_CONTAINER) => return None,
            Inside::Unavailable(why) => (None, why.into()),
        };
        Some(QuickActionItem {
            id: format!("dev container/{}", project.real),
            lasting_key: None,
            label: "Dev container".into(),
            state: why,
            tone: QuickActionTone::Quiet,
            detail: String::new(),
            command: None,
            group: Some(project_folders::short(project.folder, listing.home)),
            place,
            inside_of: None,
            folders: ItemFolders::First(vec![project.folder.into()]),
            project: None,
            kind: None,
            needs_user: false,
            panel_detail: None,
            listens: false,
            is_active: false,
            actions: vec![],
        })
    })
}

/// `sh`: `listening`, which prints a line `PID PORT localhost` or `PID PORT network` for each TCP port on
/// which a process of this account listens. On Linux it needs no other tool: a dev container often has
/// neither `ss` nor `lsof`.
pub(super) const LISTENING: &str = r#"
listening() {
  if [ -r /proc/net/tcp ]; then
    { cat /proc/net/tcp /proc/net/tcp6; ls -ln /proc/[0-9]*/fd; } 2>/dev/null | LC_ALL=C awk '
      function number(hex, n, i) {
        n = 0
        for (i = 1; i <= length(hex); i++) n = n * 16 + index("0123456789ABCDEF", substr(hex, i, 1)) - 1
        return n
      }
      # The address is in the byte order of the processor: 127.0.0.1 ends with 7F.
      function is_local(address) {
        if (length(address) == 8) return address ~ /7F$/
        if (substr(address, 1, 24) == "0000000000000000FFFF0000") return address ~ /7F$/
        return address == "00000000000000000000000001000000"
      }
      $4 == "0A" && $2 ~ /^[0-9A-F]+:[0-9A-F]+$/ {
        split($2, at, ":")
        port[$10] = number(at[2])
        reach[$10] = is_local(at[1]) ? "localhost" : "network"
        next
      }
      /^\/proc\/[0-9]+\/fd:$/ { split($0, path, "/"); pid = path[3]; next }
      match($0, /socket:\[[0-9]+\]$/) {
        socket = substr($0, RSTART + 8, RLENGTH - 9)
        if (socket in port) print pid, port[socket], reach[socket]
      }' | sort -u
  else
    "$(command -v lsof || echo /usr/sbin/lsof)" -nP -a -u "$(id -u)" -iTCP -sTCP:LISTEN -Fpn \
      2>/dev/null | awk '
      /^p/ { pid = substr($0, 2) }
      /^n/ {
        port = $0
        sub(/.*:/, "", port)
        print pid, port, ($0 ~ /^n(127\.|\[::1\])/ ? "localhost" : "network")
      }' | sort -u
  fi
}"#;

/// `sh`: `look PID` sets `parent`, `start` and `seconds`. `start` is empty if it does not run.
const LOOK: &str = r#"
look() {
  parent='' start='' seconds=''
  if [ -d /proc/self ]; then
    stat=$(cat "/proc/$1/stat" 2>/dev/null) || return 1
    # After the name, which can contain anything: the state, the parent and so on.
    set -- ${stat##*") "}
    parent=$2
    start=${20}
    read -r uptime rest </proc/uptime
    seconds=$((${uptime%%.*} - start / $(getconf CLK_TCK 2>/dev/null || echo 100)))
  else
    parent=$(ps -o ppid= -p "$1" | tr -d ' ')
    start=$(LC_ALL=C ps -o lstart= -p "$1" | tr -dc '0-9A-Za-z')
    seconds=$(ps -o etime= -p "$1" | awk -F '[-:]' '{
      split("1 60 3600 86400", unit, " ")
      for (i = 0; i < NF; i++) all += $(NF - i) * unit[i + 1]
      print all + 0
    }')
  fi
  [ -n "$start" ]
}"#;

/// `sh`: `name_of PID PROGRAM`, a short name for the user. Hard rule: no other argument gets out than
/// the file that an interpreter runs, or the module that Python runs.
const NAME_OF: &str = r#"
arguments() {
  if [ -d /proc/self ]; then tr '\0\n' '\n ' <"/proc/$1/cmdline"
  else ps -ww -o args= -p "$1" | tr ' ' '\n'; fi 2>/dev/null
}

name_of() {
  program=${2% (deleted)}
  program=${program##*/}
  case "$program" in
    node | nodejs | bun | deno | [Pp]ython* | ruby* | php* | perl* | java | dotnet) ;;
    *) printf '%s\n' "$program"; return ;;
  esac
  arguments "$1" | (
    IFS= read -r first
    case "${first##*/}" in
      node | nodejs | bun | deno | [Pp]ython* | ruby* | php* | perl* | java | dotnet) ;;
      # It has given itself a title, such as "next-server (v15)" or "puma 6".
      /* | '') echo "$program"; exit ;;
      *) first=${first%% *}; first=${first%:}; echo "${first##*/}"; exit ;;
    esac
    while IFS= read -r argument; do
      case "$program $argument" in
        # The next one is the module.
        [Pp]ython*' -m') IFS= read -r module; printf '%s\n' "$module"; exit ;;
        # What follows is code.
        *' -c' | *' -e' | *' -p' | *' --eval' | *' --print') break ;;
        # These have a value.
        *' -r' | *' --require' | *' --import' | *' --loader' | *' --env-file' | *' -W' | *' -X' | \
          *' -cp' | *' -classpath' | *' --class-path' | *' -d' | *' -I') IFS= read -r argument ;;
        'bun run' | 'deno run' | 'deno serve') ;;
        *' -'*) ;;
        *)
          # Not a file: it can be anything, so it stays here.
          if [ -f "$argument" ] || [ -f "$folder/$argument" ]; then
            argument=${argument##*/}
            case "$argument" in *.js | *.mjs | *.cjs) argument=${argument%.*} ;; esac
            printf '%s\n' "$argument"
            exit
          fi
          break ;;
      esac
    done
    echo "$program"
  )
}"#;

/// `sh`: prints the servers in the projects that `projects` finds, with calls of `project FOLDER SHOWN`.
/// `is_other PID` in `functions` is true for what another section shows.
fn servers_script(projects: &str, functions: &str) -> String {
    format!(
        r#"{state}
{LISTENING}
{LOOK}
{NAME_OF}
is_other() {{ return 1; }}
{functions}
newline='
'
tab=$(printf '\t')

# "FOLDER WITHOUT LINKS<tab>SHOWN"
project() {{ (
  cd "$1" 2>/dev/null || exit
  real=$(pwd -P)
  case "$2$real" in *"$newline"* | *"$tab"*) exit ;; esac
  printf '%s\t%s\n' "$real" "$2"
) }}

server() {{ (
  if [ -d /proc/self ]; then
    # Not of another user, and not in a container that shares the network of this host.
    [ -O "/proc/$1" ] || exit
    [ "$(readlink "/proc/$1/ns/pid")" = "$(readlink /proc/self/ns/pid)" ] || exit
    folder=$(readlink "/proc/$1/cwd") || exit
    program=$(readlink "/proc/$1/exe")
  else
    folder=$("$(command -v lsof || echo /usr/sbin/lsof)" -a -p "$1" -d cwd -Fn 2>/dev/null | sed -n 's/^n//p')
    program=$(ps -ww -o comm= -p "$1")
  fi
  # The innermost project.
  shown=$(printf '%s\n' "$projects" | while IFS=$tab read -r real shown; do
    [ -n "$real" ] || continue
    case "$folder/" in "${{real%/}}"/*) printf '%s\t%s\n' "${{#real}}" "$shown" ;; esac
  done | sort -rn | head -n 1 | cut -f 2-)
  [ -n "$shown" ] || exit
  case "$newline$tasks$newline" in *"$newline$1$newline"*) exit ;; esac
  if is_other "$1"; then exit; fi
  look "$1" || exit
  printf 'server\t%s\t%s\t%s\t%s\t%s\n' "$1" "$parent" "$start" "$seconds" "$shown"
  case "$folder" in *"$newline"* | *"$tab"*) ;; *) printf 'folder\t%s\n' "$folder" ;; esac
  printf '%s\n' "$ports" | awk -v pid="$1" '$1 == pid {{ print "port\t" $2 "\t" $3 }}'
  echo program
  # In a shell of its own: it has a `program` too.
  {{ (name_of "$1" "$program"); printf '%s\n' "$program"; }} | indented
) }}

projects=$(
{projects}
)
ports=$(listening)
# What Pilotlight started is in Tasks.
tasks=$(for dir in "$state"/*; do if is_running "$dir"; then processes "$dir"; fi; done)
for pid in $(printf '%s\n' "$ports" | cut -d ' ' -f 1 | sort -un); do server "$pid"; done
return 0
"#,
        state = state_functions(),
    )
}

/// On the host. Only reads.
fn list_script(folders: &[String]) -> String {
    let globs: Vec<_> = folders.iter().map(|f| project_folders::glob(f)).collect();
    let globs = globs.join(" ");
    let servers = servers_script(
        &format!("for folder in {globs}; do project \"$folder\" \"$folder\"; done"),
        // Notebooks shows those on the host only.
        &format!("{SERVERS}\nis_other() {{ is_server \"$1\"; }}"),
    );
    format!(
        r#"{HAS_DEV_CONTAINER}
newline='
'
tab=$(printf '\t')
describe() {{ (
  cd "$1" 2>/dev/null || exit
  real=$(pwd -P)
  case "$1$real" in *"$newline"* | *"$tab"*) exit ;; esac
  printf 'project\t%s\t%s\n' "$1" "$real"
  if has_dev_container; then printf 'dev container\t%s\n' "$above"; fi
) }}
printf 'home\t%s\n' "$HOME"
found=$(for folder in {globs}; do describe "$folder"; done)
printf '%s\n' "$found"
case "$newline$found" in
  *"${{newline}}dev container$tab"*)
    echo containers
    (
{containers}
    ) | LC_ALL=C sed 's/^/ /'
    echo ;;
esac
{servers}"#,
        containers = containers::dev_containers_script(),
    )
}

/// The signal to end, never a kill, and only if it is still the same process on the same port.
fn stop_script(server: &Server) -> String {
    let checks: Vec<_> = server
        .top
        .iter()
        .map(|p| format!("is_same {} {}", p.id, p.start))
        .collect();
    let ids: Vec<_> = server.top.iter().map(|p| p.id.to_string()).collect();
    let ports: Vec<_> = server.ports.iter().map(u16::to_string).collect();
    format!(
        r#"{LISTENING}
{LOOK}
ports=$(listening)
is_same() {{
  look "$1" && [ "$start" = "$2" ] && printf '%s\n' "$ports" | grep -q "^$1 "
}}
# Those of its ports that are in use.
used() {{
  listening | awk -v ports='{ports}' '
    BEGIN {{ split(ports, all, " "); for (i in all) own[all[i]] }}
    $2 in own {{ print $2 }}' | sort -un | tr '\n' ' '
}}

if ! {{ {checks}; }}; then echo 'it no longer runs as in the list. Look at it again'; return 1; fi
kill -TERM {ids} || return 1
end=$(($(date +%s) + 10))
while left=$(used) && [ -n "$left" ] && [ "$(date +%s)" -lt "$end" ]; do sleep 0.2; done
if [ -n "$left" ]; then
  echo "still in use after 10 s: port ${{left% }}. It has not stopped, or something has started it again"
  return 1
fi
return 0"#,
        checks = checks.join(" && "),
        ids = ids.join(" "),
        ports = ports.join(" "),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "home\t/home/me\nproject\t/home/me/code/app\t/home/me/code/app\n";

    fn server(id: u32, parent: u32, ports: &[&str], program: &str) -> String {
        let ports: String = ports.iter().map(|p| format!("port\t{p}\n")).collect();
        format!(
            "server\t{id}\t{parent}\t77\t7300\t/home/me/code/app\n{ports}program\n {}\n {program}\n\n",
            program.rsplit('/').next().unwrap()
        )
    }

    fn items(servers: &[String]) -> Vec<QuickActionItem> {
        let output = format!("{HEAD}{}", servers.concat());
        DevServers.items(&output, "laptop").unwrap_or_default()
    }

    #[test]
    fn a_row_names_the_server_its_ports_and_who_can_reach_it() {
        let ports = ["5173\tlocalhost", "24678\tnetwork"];
        let item = items(&[server(20, 10, &ports, "/usr/bin/vite")]).remove(0);
        assert_eq!(
            (item.label.as_str(), item.state.as_str()),
            ("vite", "running for 2 h 1 min on ports 5173 and 24678")
        );
        assert_eq!(item.detail, "open to the network");
        assert_eq!(item.group.as_deref(), Some("~/code/app"));
        assert_eq!(item.lasting_key.as_deref(), Some("~/code/app:5173"));
        assert_eq!(
            item.actions[0].question.as_deref(),
            Some("Stop vite on ports 5173 and 24678 in app on laptop?")
        );
    }

    #[test]
    fn workers_and_the_process_that_started_them_are_one_server() {
        let port = ["8000\tlocalhost"];
        let of = |id, parent| server(id, parent, &port, "/usr/bin/web");
        // In any order, also if the first process does not listen itself.
        for all in [
            [of(20, 10), of(21, 20), of(22, 20)],
            [of(21, 20), of(22, 20), of(20, 10)],
            [of(21, 20), of(22, 20), of(23, 20)],
        ] {
            assert_eq!(items(&all).len(), 1);
        }
        let first = items(&[of(21, 20), of(20, 10)]).remove(0);
        assert_eq!(first.id, "20.77:8000");
        // One on 127.0.0.1 and one on ::1, or one that another started with its own port.
        assert_eq!(items(&[of(20, 10), of(40, 30)]).len(), 2);
        let other = server(21, 20, &["9000\tlocalhost"], "/usr/bin/web");
        assert_eq!(items(&[of(20, 10), other]).len(), 2);
    }

    #[test]
    fn coding_agents_and_vscode_are_left_out() {
        let extension =
            "/home/me/.vscode-server/extensions/anthropic.claude-code-2.1.353-linux-x64";
        for program in [
            &format!("{extension}/resources/native-binary/claude"),
            "/home/me/.local/share/claude/versions/2.1.353",
            "/usr/bin/codex",
            "/vscode/vscode-server/bin/linux-x64/533/node",
            "/home/me/.vscode-server-insiders/bin/1/node",
        ] {
            let found = items(&[server(20, 10, &["1\tlocalhost"], program)]);
            assert!(found.is_empty(), "{found:?}");
        }
    }

    #[test]
    fn a_host_cannot_put_something_else_into_the_script() {
        for start in ["", "7;id", "$(id)", "7 7"] {
            assert_eq!(process("20", "10", start), None, "{start:?}");
        }
        assert_eq!(process("1", "0", "7"), None);
        assert_eq!(process("-1", "0", "7"), None);
    }

    /// The scripts themselves, with real processes.
    #[cfg(target_os = "linux")]
    mod on_a_host {
        use super::*;
        use crate::quick_actions::tasks::Tasks;
        use crate::test_dir::TestDir;
        use std::process::{Child, Command, Stdio};
        use std::time::{Duration, Instant};

        /// Listens on a free port, writes it to the file `port`, and ends by itself after a minute.
        const LISTEN: &str = r#"use Socket;
$SIG{TERM} = 'IGNORE' if grep { $_ eq 'stubborn' } @ARGV;
socket(my $s, PF_INET, SOCK_STREAM, 0) or die;
bind($s, sockaddr_in(0, INADDR_LOOPBACK)) or die;
listen($s, 5) or die;
my ($port) = sockaddr_in(getsockname($s));
open(my $f, '>', 'port.new') or die;
print $f $port;
close $f;
rename 'port.new', 'port';
sleep 1 for 1 .. 60;
"#;

        struct Host {
            dir: TestDir,
            settings: HostSettings,
        }

        /// Ends with the test, also if it fails. Reaped at once, so its number is free.
        struct Running(Child);

        impl Drop for Running {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }

        impl Host {
            fn new() -> Host {
                let host = Host {
                    dir: TestDir::new(),
                    settings: HostSettings {
                        name: "laptop".into(),
                        project_folders: vec!["~/code/*".into(), "~/code/app/web".into()],
                        ..Default::default()
                    },
                };
                for folder in ["code/app/web/src", "code/api", "other"] {
                    std::fs::create_dir_all(host.dir.path(folder)).unwrap();
                    std::fs::write(host.dir.path(&format!("{folder}/serve.pl")), LISTEN).unwrap();
                }
                host
            }

            fn start(&self, folder: &str, arguments: &[&str]) -> (Running, u16) {
                let child = Command::new("perl")
                    .arg("serve.pl")
                    .args(arguments)
                    .current_dir(self.dir.path(folder))
                    .stdin(Stdio::null())
                    .spawn()
                    .unwrap();
                (Running(child), self.port(folder))
            }

            fn port(&self, folder: &str) -> u16 {
                let file = self.dir.path(&format!("{folder}/port"));
                let start = Instant::now();
                loop {
                    if let Ok(port) = std::fs::read_to_string(&file) {
                        return port.parse().unwrap();
                    }
                    assert!(start.elapsed() < Duration::from_secs(20), "too slow");
                    std::thread::sleep(Duration::from_millis(50));
                }
            }

            fn run(&self, script: &str) -> (bool, String) {
                let script = format!("main() {{\n{script}\n}}\nmain </dev/null");
                let out = Command::new("sh")
                    .args(["-c", &script])
                    .env("HOME", self.dir.path("").trim_end_matches('/'))
                    .env("SHELL", "/bin/sh")
                    .env("PATH", "/usr/bin:/bin")
                    .env("XDG_RUNTIME_DIR", self.dir.path("run"))
                    .output()
                    .unwrap();
                assert!(out.stderr.is_empty(), "{out:?}");
                (out.status.success(), String::from_utf8(out.stdout).unwrap())
            }

            fn list(&self) -> String {
                let output = self.run(&DevServers.list(&self.settings).unwrap()).1;
                match DevServers.list_inside(&output) {
                    Some(script) => format!("{output}\n{}", self.run(&script).1),
                    None => output,
                }
            }

            fn items(&self) -> Vec<QuickActionItem> {
                DevServers.items(&self.list(), "laptop").unwrap_or_default()
            }

            fn stop(&self, action: &QuickAction) -> QuickActionResult {
                match DevServers.script_from_list(action, &self.list(), "laptop") {
                    Ok(script) => {
                        let (success, output) = self.run(&script);
                        DevServers.result(action, success, &output)
                    }
                    Err(e) => QuickActionResult::Failed(e),
                }
            }
        }

        #[test]
        fn lists_what_listens_in_a_project_without_its_arguments() {
            let host = Host::new();
            let (_web, web) = host.start("code/app/web/src", &["--token", "secret123"]);
            let (_api, api) = host.start("code/api", &[]);
            let (_other, _) = host.start("other", &[]);
            let list = host.list();
            assert!(!list.contains("secret123"));
            // The whole path: it tells which programs belong to VS Code.
            assert!(list
                .lines()
                .any(|l| l.starts_with(" /") && l.contains("perl")));
            let rows: Vec<_> = host
                .items()
                .into_iter()
                .map(|i| (i.label, i.group.unwrap(), i.lasting_key.unwrap(), i.detail))
                .collect();
            // The innermost project, and nothing outside the projects.
            let expected = [("~/code/api", api), ("~/code/app/web", web)].map(|(group, port)| {
                let key = format!("{group}:{port}");
                (
                    "serve.pl".to_string(),
                    group.to_string(),
                    key,
                    String::new(),
                )
            });
            assert_eq!(rows, expected);
        }

        #[test]
        fn a_server_belongs_to_the_folder_that_it_runs_in() {
            let host = Host::new();
            let _server = host.start("code/app/web/src", &[]);
            let folders = ["code/app/web/src", "code/app/web"].map(|f| host.dir.path(f));
            assert_eq!(host.items()[0].folders, ItemFolders::First(folders.into()));
        }

        #[test]
        fn stops_only_the_server_that_the_user_saw() {
            let host = Host::new();
            let (mut api, _) = host.start("code/api", &[]);
            let stop = host.items().remove(0).actions.remove(0);
            // `script_from_list` accepted it, but it is another process by then.
            let list = host.list();
            let server = &read(&list).servers[0];
            let mut other = server.clone();
            other.top[0].start = "1".into();
            assert!(!host.run(&stop_script(&other)).0);
            assert!(api.0.try_wait().unwrap().is_none());

            assert_eq!(host.stop(&stop), QuickActionResult::Done);
            api.0.wait().unwrap();
            assert!(host.items().is_empty());
            assert!(matches!(host.stop(&stop), QuickActionResult::Failed(_)));
        }

        #[test]
        fn a_server_that_does_not_end_is_not_killed() {
            let host = Host::new();
            let (mut api, port) = host.start("code/api", &["stubborn"]);
            let stop = host.items().remove(0).actions.remove(0);
            let QuickActionResult::Failed(why) = host.stop(&stop) else {
                panic!("it was stopped");
            };
            assert!(why.contains(&format!("port {port}")), "{why}");
            assert!(api.0.try_wait().unwrap().is_none());
        }

        #[test]
        fn a_task_is_only_in_tasks_with_its_port() {
            let host = Host::new();
            std::fs::create_dir_all(host.dir.path("code/api/.vscode")).unwrap();
            let file =
                r#"{"tasks": [{"label": "dev", "type": "shell", "command": "perl serve.pl"}]}"#;
            std::fs::write(host.dir.path("code/api/.vscode/tasks.json"), file).unwrap();
            let list = || host.run(&Tasks.list(&host.settings).unwrap()).1;
            let act = |label: &str| {
                let list = list();
                let mut actions = Tasks.items(&list, "laptop").unwrap().remove(0).actions;
                let at = actions.iter().position(|a| a.label == label).unwrap();
                let action = actions.remove(at);
                let script = match Tasks.needs_list(&action) {
                    true => Tasks.script_from_list(&action, &list, "laptop"),
                    false => Tasks.script(&action),
                };
                assert!(host.run(&script.unwrap()).0);
            };
            act("Run");
            let port = host.port("code/api");
            let state = Tasks.items(&list(), "laptop").unwrap().remove(0).state;
            assert!(state.ends_with(&format!(" on port {port}")), "{state}");
            assert!(host.items().is_empty());
            act("Stop");
        }

        #[test]
        fn finds_and_stops_a_server_in_a_dev_container() {
            const ID: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
            let host = Host::new();
            for folder in ["bin", "run", "code/api/.devcontainer", "mnt/api"] {
                std::fs::create_dir_all(host.dir.path(folder)).unwrap();
            }
            std::fs::write(host.dir.path("mnt/api/serve.pl"), LISTEN).unwrap();
            // As in the tests of tasks: "in the container" is only another folder.
            let docker = r#"case "$*" in *"//$XDG_RUNTIME_DIR/docker.sock "*) ;; *) echo "not this daemon"; exit 1 ;; esac
while [ "${1#--}" != "$1" ]; do shift 2; done
case "$1" in
  ps) echo ID ;;
  container) case "$*" in
      *'dev container'*) cat "$HOME/inspect" ;;
      *) echo "true x" ;;
    esac ;;
  exec) [ ! -f "$HOME/broken" ] || { echo "it is broken"; exit 1; }
    shift 4; cd / && exec "$@" ;;
esac"#;
            host.dir.script("bin/docker", &docker.replace("ID", ID));
            host.dir.script("bin/dockerd", "read -r line");
            // Before a real Docker of this computer, as on the runners of GitHub.
            std::fs::write(host.dir.path(".profile"), "PATH=\"$HOME/bin:$PATH\"\n").unwrap();
            let folder = host.dir.path("code/api");
            let inspect = format!(
                "dev container\t{ID}\ttrue\t/api_1\t{folder}\nmount\t{folder}\t{}\n\
                 metadata\t{:?}\n",
                host.dir.path("mnt/api"),
                r#"[{"remoteUser":"vscode"}]"#
            );
            std::fs::write(host.dir.path("inspect"), inspect).unwrap();
            let daemon = Command::new(host.dir.path("bin/dockerd"))
                .stdin(Stdio::piped())
                .spawn();
            let daemon = Running(daemon.unwrap());
            std::fs::write(host.dir.path("run/docker.pid"), daemon.0.id().to_string()).unwrap();

            let (mut server, port) = host.start("mnt/api", &[]);
            let mut item = host.items().remove(0);
            assert_eq!(item.place.as_deref(), Some("dev container api_1"));
            assert_eq!(item.group.as_deref(), Some("~/code/api"));
            // The same folder of the host twice: from its working folder, and the project folder.
            assert_eq!(
                item.folders,
                ItemFolders::First(vec![folder.clone(), folder.clone()])
            );
            assert_eq!(item.lasting_key, Some(format!("~/code/api:{port}")));
            assert_eq!(host.stop(&item.actions.remove(0)), QuickActionResult::Done);
            server.0.wait().unwrap();
            assert!(host.items().is_empty());

            // It must not look as if nothing runs.
            std::fs::write(host.dir.path("broken"), "").unwrap();
            let state = host.items().remove(0).state;
            assert_eq!(state, format!("{NO_ANSWER}: it is broken"));
        }

        #[test]
        fn names_what_an_interpreter_runs_and_nothing_else() {
            let host = Host::new();
            let folder = host.dir.path("code/api");
            std::fs::write(format!("{folder}/server.js"), "").unwrap();
            for (program, arguments, expected) in [
                ("/usr/bin/node", "node|--inspect|server.js|secret", "server"),
                ("/usr/bin/node", "node|-r|dotenv/config|server.js", "server"),
                ("/usr/bin/node", "node|-e|secret|server.js", "node"),
                ("/usr/bin/node", "node|secret|server.js", "node"),
                ("/usr/bin/node", "next-server (v15)", "next-server"),
                (
                    "/usr/bin/python3",
                    "python3|-m|http.server|secret",
                    "http.server",
                ),
                (
                    "/usr/bin/python3",
                    "/my v/bin/python3|serve.pl|secret",
                    "serve.pl",
                ),
                ("/usr/bin/python3", "python3|-c|secret", "python3"),
                ("/code/target/debug/api (deleted)", "api|secret", "api"),
            ] {
                let script = format!(
                    "{NAME_OF}\narguments() {{ printf '%s\\n' {arguments:?} | tr '|' '\\n'; }}\n\
                     folder={}\nname_of 1 {}",
                    quote(&folder),
                    quote(program)
                );
                assert_eq!(host.run(&script).1.trim(), expected, "{arguments}");
            }
        }
    }
}
