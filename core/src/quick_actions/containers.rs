//! Start, stop and restart single containers, and show their last log lines. The container tool must
//! already run: asking a stopped one can start it. So each script looks at files and processes first,
//! like the vitals do.

use super::{
    find_program, plain_text, Plugin, QuickAction, QuickActionItem, QuickActionResult,
    QuickActionTone, ACCOUNT, NOT_FOUND,
};
use crate::settings::HostSettings;
use crate::vitals::problem;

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
}

const TOOLS: &[Tool] = &[
    Tool {
        name: "Docker",
        program: "docker",
        runs: r#"is_alive "$system_run/docker.pid" dockerd"#,
        is_installed: "find_program dockerd >/dev/null",
        idle: "not running",
        options: r#"--config /nonexistent --host "unix://$system_run/docker.sock""#,
    },
    Tool {
        name: "Rootless Docker",
        program: "docker",
        runs: r#"is_alive "$user_run/docker.pid" dockerd"#,
        is_installed: "false",
        idle: "not running",
        options: r#"--config /nonexistent --host "unix://$user_run/docker.sock""#,
    },
    Tool {
        name: "Podman",
        program: "podman",
        // Podman keeps one process for each account, from its first use until the host stops.
        runs: r#"is_alive "$user_run/libpod/tmp/pause.pid" catatonit "podman pause" podman"#,
        is_installed: "find_program podman >/dev/null",
        idle: "not used since the start of the host",
        options: "--remote=false",
    },
    Tool {
        name: "OrbStack",
        program: "docker",
        runs: r#"has_program '^/Applications/OrbStack\.app/.*/OrbStack Helper$'"#,
        is_installed: "[ -d /Applications/OrbStack.app ]",
        idle: "not running",
        options: r#"--config /nonexistent --host "unix://$HOME/.orbstack/run/docker.sock""#,
    },
    Tool {
        name: "Docker Desktop",
        program: "docker",
        runs: r#"has_program '^/Applications/Docker\.app/.*/com\.docker\.backend$'"#,
        is_installed: "[ -d /Applications/Docker.app ]",
        idle: "not running",
        options: r#"--config /nonexistent --host "unix://$HOME/.docker/run/docker.sock""#,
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

/// Otherwise Podman asks systemd for a new scope each time. Only starting a container needs that.
const ONLY_READS: &str = "bus=unix:path=/dev/null";
const CHANGES: &str = "bus=${DBUS_SESSION_BUS_ADDRESS:-}";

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

    fn items(&self, output: &str, host: &str) -> Result<Vec<QuickActionItem>, String> {
        let mut items = Vec::new();
        for part in output.split("\ntool\t").skip(1) {
            let (head, text) = part.split_once('\n').unwrap_or((part, ""));
            let Some((tool, state)) = head.split_once('\t') else {
                continue;
            };
            let line = |state: String| QuickActionItem {
                id: tool.into(),
                label: tool.into(),
                state,
                tone: QuickActionTone::Quiet,
                detail: String::new(),
                command: None,
                group: None,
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
        match items.is_empty() {
            true => Err(format!("Docker and Podman: {NOT_FOUND}")),
            false => Ok(items),
        }
    }

    fn script(&self, action: &QuickAction) -> Result<String, String> {
        action_script(SYSTEM_RUN, action)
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

/// One block for each tool: a line with its state, and if it runs also its containers and the exit
/// status. Nothing for a tool that is not there.
fn list_script(system_run: &str) -> String {
    ask_each(
        system_run,
        &format!("ps --all --no-trunc --format '{FORMAT}'"),
    )
}

/// `command`: fixed text.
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
        } = tool;
        script += &format!(
            r#"
if {runs}; then
  if program=$(find_program {program}); then
    printf '\ntool\t{name}\truns\n'
    call "$program" {options} {command}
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

const FORMAT: &str = "{{.ID}}\t{{.State}}\t{{.Names}}\t{{.Image}}\t{{.Status}}";

fn container(tool: &str, line: &str, host: &str) -> Option<QuickActionItem> {
    let parts: Vec<&str> = line.splitn(5, '\t').collect();
    let &[id, state, name, image, status] = &parts[..] else {
        return None;
    };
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
    let actions = verbs.iter().map(action).collect();
    let is_active = matches!(state, "running" | "paused" | "restarting");
    let tone = match state {
        // From the health check of the container.
        "running" if status.contains("(unhealthy)") => QuickActionTone::Failed,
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
        group: None,
        is_active,
        actions,
        id: item,
    })
}

/// The folders on the host that its dev containers were made for.
pub(super) fn dev_container_folders_script() -> String {
    let label = "devcontainer.local_folder";
    let format = format!("folder\t{{{{.Label \"{label}\"}}}}");
    ask_each(
        SYSTEM_RUN,
        &format!("ps --all --filter label={label} --format '{format}'"),
    )
}

/// Reads the output of `dev_container_folders_script`.
pub(super) fn dev_container_folders(output: &str) -> Vec<String> {
    let folders = output.lines().filter_map(|l| l.strip_prefix("folder\t"));
    folders.map(String::from).collect()
}

/// Goes into a script, so nothing else is accepted.
fn is_id(id: &str) -> bool {
    (12..=64).contains(&id.len()) && id.chars().all(|c| c.is_ascii_hexdigit())
}

/// Looks again whether the tool runs: it may have stopped since the list.
fn action_script(system_run: &str, action: &QuickAction) -> Result<String, String> {
    let unknown = || format!("{:?} is not a quick action for containers.", action.label);
    let verb = verb(action).ok_or_else(unknown)?;
    let (name, id) = action.item.split_once('/').ok_or_else(unknown)?;
    let tool = TOOLS.iter().find(|t| t.name == name).ok_or_else(unknown)?;
    if !is_id(id) {
        return Err(unknown());
    }
    let Tool {
        program,
        runs,
        idle,
        options,
        ..
    } = tool;
    let bus = match verb.shows_output {
        true => ONLY_READS,
        false => CHANGES,
    };
    // 100 lines can still be long. The end of them matters most.
    Ok(format!(
        r#"system_run='{system_run}'
{find}
{PRELUDE}
{bus}
if ! {runs}; then echo '{name}: {idle}'; return 1; fi
if ! program=$(find_program {program}); then echo '{name}: {NOT_FOUND}'; return 1; fi
output=$(call "$program" {options} {command} '{id}')
status=$?
printf '%s\n' "$output" | tail -c 200000
return "$status""#,
        find = find_program(PROGRAMS),
        command = verb.command
    ))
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
                "Stop Restart Log",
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
        assert_eq!(questions, [&stop, &restart, &None]);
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
            host.calls();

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
    }
}
