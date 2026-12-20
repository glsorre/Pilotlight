//! The containers on this host, as listed by `docker ps` and `podman ps`. Only the names, images,
//! states and times: never ports, commands, environment or labels.
//!
//! Listing can change the host: with systemd, asking a stopped Docker starts it, and the first
//! `podman ps` after a start of the host creates a background process. So a tool is asked only if it
//! already runs.

use super::processes::{self, Process};
use super::{reading, Plugin, VitalsReading, VitalsValue};
use crate::wake::run_limited;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

/// However often the vitals are read.
const LIST_EVERY: Duration = Duration::from_secs(15);
/// The other vitals wait for the list.
const LIST_LIMIT: Duration = Duration::from_secs(3);
const FORMAT: &str = "{{.State}}\t{{.Names}}\t{{.Image}}\t{{.Status}}";

/// A container tool. To support another one, add it to `TOOLS`, and to those of the quick actions.
struct Tool {
    /// For the user. Each is different, because the app tells the rows apart by their labels.
    name: &'static str,
    /// Looks only at files and processes, and never asks the tool itself.
    find: fn(&[Process]) -> Found,
}

enum Found {
    Nothing,
    /// The tool is there, but asking would start something. The text is for the user.
    Idle(&'static str),
    /// The command that comes before `ps`.
    Running(Command),
}

#[cfg(target_os = "linux")]
const TOOLS: &[Tool] = &[
    Tool {
        name: "Docker",
        find: |processes| {
            let running = linux::docker("/run".as_ref(), processes);
            match running {
                Some(command) => Found::Running(command),
                None if linux::is_installed("dockerd") => Found::Idle("not running"),
                None => Found::Nothing,
            }
        },
    },
    Tool {
        name: "Rootless Docker",
        find: |processes| match linux::docker(&linux::runtime_folder(), processes) {
            Some(command) => Found::Running(command),
            None => Found::Nothing,
        },
    },
    Tool {
        name: "Podman",
        find: |processes| {
            if !linux::is_installed("podman") {
                Found::Nothing
            } else if linux::podman_is_in_use(&linux::runtime_folder(), processes) {
                Found::Running(linux::podman())
            } else {
                Found::Idle("not used since the start of the host")
            }
        },
    },
];

#[cfg(target_os = "macos")]
const TOOLS: &[Tool] = &[
    Tool {
        name: "OrbStack",
        find: |processes| {
            let app = macos::App {
                folder: "/Applications/OrbStack.app",
                runs: "OrbStack Helper",
                docker: "Contents/MacOS/xbin/docker",
                socket: ".orbstack/run/docker.sock",
            };
            app.find(processes)
        },
    },
    Tool {
        name: "Docker Desktop",
        find: |processes| {
            let app = macos::App {
                folder: "/Applications/Docker.app",
                runs: "com.docker.backend",
                docker: "Contents/Resources/bin/docker",
                socket: ".docker/run/docker.sock",
            };
            app.find(processes)
        },
    },
];

/// Docker at exactly this socket. The user's own settings could point to another computer.
fn docker(program: impl AsRef<Path>, socket: &Path) -> Command {
    let mut command = Command::new(program.as_ref());
    clear_settings(&mut command);
    // Without this folder, Docker uses its defaults.
    command.args(["--config", "/nonexistent", "--host"]);
    command.arg(format!("unix://{}", socket.display()));
    command
}

/// Variables such as DOCKER_HOST and CONTAINER_HOST could point to another computer.
fn clear_settings(command: &mut Command) {
    command.env_clear();
    for name in ["PATH", "HOME"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::path::PathBuf;

    /// Where the programs of this account keep their sockets. A service does not get the variable.
    pub fn runtime_folder() -> PathBuf {
        match std::env::var_os("XDG_RUNTIME_DIR") {
            Some(folder) => folder.into(),
            // SAFETY: the call has no conditions and cannot fail.
            None => format!("/run/user/{}", unsafe { libc::geteuid() }).into(),
        }
    }

    pub fn is_installed(program: &str) -> bool {
        let path = std::env::var_os("PATH").unwrap_or_default();
        std::env::split_paths(&path).any(|folder| folder.join(program).is_file())
    }

    /// The socket alone proves nothing: systemd also listens on it while Docker is stopped.
    pub fn docker(folder: &Path, processes: &[Process]) -> Option<Command> {
        let runs = is_alive(&folder.join("docker.pid"), &["dockerd"], processes);
        runs.then(|| super::docker("docker", &folder.join("docker.sock")))
    }

    /// Podman keeps one process for each account, from its first use until the host stops.
    pub fn podman_is_in_use(folder: &Path, processes: &[Process]) -> bool {
        let file = folder.join("libpod/tmp/pause.pid");
        is_alive(&file, &["catatonit", "podman pause", "podman"], processes)
    }

    pub fn podman() -> Command {
        let mut command = Command::new("podman");
        clear_settings(&mut command);
        command.env("XDG_RUNTIME_DIR", runtime_folder());
        // Otherwise Podman asks systemd for a new scope each time. Without systemd it lists as well.
        command.env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/dev/null");
        command.arg("--remote=false");
        command
    }

    /// The file can be left over, and its number can belong to another process by now.
    fn is_alive(file: &Path, programs: &[&str], processes: &[Process]) -> bool {
        let id = std::fs::read_to_string(file).ok();
        let id: Option<i32> = id.and_then(|id| id.trim().parse().ok());
        processes
            .iter()
            .any(|p| Some(p.id) == id && programs.contains(&p.program.as_str()))
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;

    pub struct App {
        pub folder: &'static str,
        /// The file name of the program that runs as long as the app's virtual machine can.
        pub runs: &'static str,
        /// In the app.
        pub docker: &'static str,
        /// In the home folder.
        pub socket: &'static str,
    }

    impl App {
        pub fn find(&self, processes: &[Process]) -> Found {
            let folder = Path::new(self.folder);
            let is_running = |p: &Process| {
                let program = Path::new(&p.program);
                program.starts_with(folder) && program.ends_with(self.runs)
            };
            match std::env::home_dir() {
                Some(home) if processes.iter().any(is_running) => {
                    let socket = home.join(self.socket);
                    Found::Running(docker(folder.join(self.docker), &socket))
                }
                _ if folder.exists() => Found::Idle("not running"),
                _ => Found::Nothing,
            }
        }
    }
}

type Listed = Result<Vec<VitalsReading>, String>;

struct Containers {
    last: Option<(Instant, Listed)>,
}

pub fn start() -> Result<Box<dyn Plugin>, String> {
    Ok(Box::new(Containers { last: None }))
}

impl Plugin for Containers {
    fn read(&mut self) -> Listed {
        match &self.last {
            Some((at, listed)) if at.elapsed() < LIST_EVERY => listed.clone(),
            _ => {
                let listed = list_all();
                self.last = Some((Instant::now(), listed.clone()));
                listed
            }
        }
    }
}

fn list_all() -> Listed {
    let processes = processes::all().ok_or("cannot list the processes")?;
    let mut readings = Vec::new();
    for tool in TOOLS {
        match (tool.find)(&processes) {
            Found::Nothing => {}
            Found::Idle(state) => {
                readings.push(reading(tool.name, VitalsValue::Text(state.into())));
            }
            Found::Running(mut command) => match list(&mut command) {
                Ok(text) => readings.extend(describe(tool.name, &text)),
                Err(e) => {
                    let text = VitalsValue::Text(format!("not available: {e}"));
                    readings.push(reading(tool.name, text));
                }
            },
        }
    }
    match readings.is_empty() {
        true => Err("no supported container tool found".into()),
        false => Ok(readings),
    }
}

fn list(command: &mut Command) -> Result<String, String> {
    command.args(["ps", "--all", "--format", FORMAT]);
    // Room for several hundred containers: more than 64 KiB of text would reach the time limit.
    let out = run_limited(command, LIST_LIMIT).map_err(|e| format!("cannot run it: {e}"))?;
    let out = out.ok_or_else(|| format!("no answer within {} s", LIST_LIMIT.as_secs()))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into());
    }
    Err(problem(
        &String::from_utf8_lossy(&out.stderr),
        "the agent's account",
    ))
}

/// The tools write warnings first and the error last. `account`: who asked, for the user.
pub(crate) fn problem(stderr: &str, account: &str) -> String {
    if stderr.contains("permission denied while trying to connect") {
        return format!("{account} has no access to it");
    }
    // When a start fails, Docker writes one more line, with only the id.
    let cause = stderr
        .lines()
        .find(|l| l.starts_with("Error response from daemon"));
    let line = cause.or_else(|| stderr.lines().rfind(|l| !l.trim().is_empty()));
    let line = line.unwrap_or("it failed without a message").trim();
    line.chars().take(200).collect()
}

/// One row with the counts, then one for each running container.
fn describe(tool: &str, text: &str) -> Vec<VitalsReading> {
    let (mut rows, mut stopped) = (Vec::new(), 0);
    for line in text.lines() {
        let parts: Vec<&str> = line.splitn(4, '\t').collect();
        let &[state, name, image, status] = &parts[..] else {
            continue;
        };
        if !matches!(state, "running" | "paused" | "restarting") {
            stopped += 1;
            continue;
        }
        // "Up 3 hours", in the words of the tool.
        let status = status.to_lowercase();
        let text = match image {
            "" => status,
            _ => format!("{image}, {status}"),
        };
        rows.push(reading(format!("{tool}: {name}"), VitalsValue::Text(text)));
    }
    let counts = format!("{} running, {stopped} stopped", rows.len());
    rows.insert(0, reading(tool, VitalsValue::Text(counts)));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(readings: &[VitalsReading]) -> Vec<(&str, &str)> {
        readings
            .iter()
            .map(|r| match &r.value {
                VitalsValue::Text(text) => (r.label.as_str(), text.as_str()),
                other => panic!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn shows_running_containers_and_counts_the_others() {
        let text = "running\tdb\tpostgres:17\tUp 3 hours (healthy)\n\
                    exited\told\talpine\tExited (0) 2 days ago\n\
                    paused\tslow\t\tPaused\n\
                    created\tnew\talpine\tCreated\n";
        let expected = [
            ("Podman", "2 running, 2 stopped"),
            ("Podman: db", "postgres:17, up 3 hours (healthy)"),
            ("Podman: slow", "paused"),
        ];
        assert_eq!(rows(&describe("Podman", text)), expected);
        let none = describe("Docker", "");
        assert_eq!(rows(&none), [("Docker", "0 running, 0 stopped")]);
    }

    #[test]
    fn gives_the_reason_when_a_tool_fails() {
        // Everything after the script becomes its arguments.
        let sh = |script| list(Command::new("sh").args(["-c", script]));
        assert_eq!(sh("printf '%s' \"$1\"").unwrap(), "--all");
        let failed = sh("echo a warning >&2; echo 'Error: no' >&2; echo >&2; exit 125");
        assert_eq!(failed.unwrap_err(), "Error: no");
        let closed = sh("echo 'permission denied while trying to connect to x' >&2; exit 1");
        assert!(closed.unwrap_err().contains("no access"));
        assert!(sh("sleep 60").unwrap_err().contains("within 3 s"));
        let missing = list(&mut Command::new("/does/not/exist"));
        assert!(missing.unwrap_err().contains("cannot run it"));
    }

    #[test]
    fn lists_again_only_after_a_while() {
        let old = Ok(vec![reading("old", VitalsValue::Count(1))]);
        let mut plugin = Containers {
            last: Some((Instant::now(), old.clone())),
        };
        assert_eq!(plugin.read(), old);
        let before = Instant::now().checked_sub(LIST_EVERY).unwrap();
        plugin.last = Some((before, old.clone()));
        assert_ne!(plugin.read(), old);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn asks_only_a_tool_that_already_runs() {
        let dir = crate::test_dir::TestDir::new();
        let folder = dir.path("run");
        let folder = Path::new(&folder);
        std::fs::create_dir_all(folder.join("libpod/tmp")).unwrap();
        let process = |id, program: &str| Process {
            id,
            parent: 1,
            program: program.into(),
            seconds: 1,
        };
        let processes = [process(7, "dockerd"), process(8, "catatonit")];
        let docker = || linux::docker(folder, &processes);
        let podman = || linux::podman_is_in_use(folder, &processes);

        // A socket without Docker, as systemd makes it.
        std::fs::write(folder.join("docker.sock"), "").unwrap();
        assert!(docker().is_none() && !podman());
        // Left over: the numbers belong to other processes, or to none.
        std::fs::write(folder.join("docker.pid"), "8").unwrap();
        std::fs::write(folder.join("libpod/tmp/pause.pid"), "9").unwrap();
        assert!(docker().is_none() && !podman());

        std::fs::write(folder.join("docker.pid"), "7").unwrap();
        std::fs::write(folder.join("libpod/tmp/pause.pid"), "8\n").unwrap();
        assert!(podman());
        let command = docker().unwrap();
        let args: Vec<_> = command.get_args().map(|a| a.to_string_lossy()).collect();
        let host = format!("unix://{}/docker.sock", folder.display());
        assert_eq!(args, ["--config", "/nonexistent", "--host", &host]);
    }
}
