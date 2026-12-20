//! Which coding agents run, and for how long. They are known by the name of their program. The
//! command line is never read, because it can contain a prompt. That is also why sysinfo is not used
//! here: on a Mac it reads the command line of each process to get the name.

use super::{duration, reading, Plugin, VitalsReading, VitalsValue};

/// A coding agent. To support another one, add it to `CODING_AGENTS`.
struct CodingAgent {
    /// For the user.
    name: &'static str,
    /// The file name of its program.
    program: &'static str,
    /// In the path of its program, if the file itself is named after the version.
    folder: Option<&'static str>,
}

const CODING_AGENTS: [CodingAgent; 2] = [
    CodingAgent {
        name: "Claude Code",
        program: "claude",
        folder: Some("/claude/versions/"),
    },
    CodingAgent {
        name: "Codex",
        program: "codex",
        folder: None,
    },
];

struct Process {
    id: i32,
    parent: i32,
    /// The path of the program, or only its name.
    program: String,
    /// For how many seconds it has been running.
    seconds: u64,
}

struct CodingAgents;

pub fn start() -> Result<Box<dyn Plugin>, String> {
    Ok(Box::new(CodingAgents))
}

impl Plugin for CodingAgents {
    fn read(&mut self) -> Result<Vec<VitalsReading>, String> {
        let processes = system::processes().ok_or("cannot list the processes")?;
        let text = |agent| VitalsValue::Text(describe(agent, &processes));
        Ok(CODING_AGENTS
            .iter()
            .map(|agent| reading(agent.name, text(agent)))
            .collect())
    }
}

impl CodingAgent {
    fn is_run_by(&self, process: &Process) -> bool {
        let path = &process.program;
        path.rsplit('/').next() == Some(self.program)
            || self.folder.is_some_and(|folder| path.contains(folder))
    }
}

/// "Running", never "working": an idle session looks the same.
fn describe(agent: &CodingAgent, processes: &[Process]) -> String {
    let all: Vec<&Process> = processes.iter().filter(|p| agent.is_run_by(p)).collect();
    // A session that starts its own program again is still one session.
    let is_first = |p: &&&Process| !all.iter().any(|other| other.id == p.parent);
    let sessions: Vec<u64> = all.iter().filter(is_first).map(|p| p.seconds).collect();
    match (sessions.len(), sessions.iter().max()) {
        (1, Some(longest)) => format!("1 running, for {}", duration(*longest)),
        (n, Some(longest)) => format!("{n} running, longest {}", duration(*longest)),
        _ => "not running".into(),
    }
}

#[cfg(target_os = "linux")]
mod system {
    use super::Process;

    /// The kernel counts in this unit for programs on all processors that Pilotlight is built for.
    const TICKS_PER_SECOND: u64 = 100;

    pub fn processes() -> Option<Vec<Process>> {
        let uptime = std::fs::read_to_string("/proc/uptime").ok()?;
        let uptime = uptime.split('.').next()?.parse().ok()?;
        let folders = std::fs::read_dir("/proc").ok()?.flatten();
        // A process can end at any time, so one that cannot be read is skipped.
        let stats = folders
            .filter(|f| f.file_name().as_encoded_bytes()[0].is_ascii_digit())
            .filter_map(|f| std::fs::read(f.path().join("stat")).ok());
        Some(
            stats
                .filter_map(|s| parse_stat(&String::from_utf8_lossy(&s), uptime))
                .collect(),
        )
    }

    /// Reads `/proc/<id>/stat`: "id (name) state parent …". The name can contain anything.
    pub fn parse_stat(text: &str, uptime: u64) -> Option<Process> {
        let (start, rest) = text.rsplit_once(')')?;
        let (id, name) = start.split_once(" (")?;
        let fields: Vec<&str> = rest.split_whitespace().collect();
        let started: u64 = fields.get(19)?.parse().ok()?;
        Some(Process {
            id: id.parse().ok()?,
            parent: fields.get(1)?.parse().ok()?,
            program: name.into(),
            seconds: uptime.saturating_sub(started / TICKS_PER_SECOND),
        })
    }
}

/// macOS shows only the processes of the agent's own account.
#[cfg(target_os = "macos")]
mod system {
    use super::Process;
    use std::ffi::c_void;
    use std::time::{SystemTime, UNIX_EPOCH};

    pub fn processes() -> Option<Vec<Process>> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
        let ids = ids()?;
        Some(ids.into_iter().filter_map(|id| process(id, now)).collect())
    }

    fn ids() -> Option<Vec<i32>> {
        // SAFETY: without a buffer, the call only returns the number of processes.
        let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
        // Room for processes that start in between.
        let mut ids = vec![0i32; usize::try_from(count).ok()? + 64];
        let size = size_of_val(&ids[..]) as i32;
        // SAFETY: the pointer and the size are those of `ids`.
        let count = unsafe { libc::proc_listallpids(ids.as_mut_ptr().cast::<c_void>(), size) };
        ids.truncate(usize::try_from(count).ok()?);
        Some(ids)
    }

    fn process(id: i32, now: u64) -> Option<Process> {
        let size = size_of::<libc::proc_bsdinfo>() as i32;
        // SAFETY: the pointer and the size are those of `info`. All zeros is a valid value.
        let info = unsafe {
            let mut info: libc::proc_bsdinfo = std::mem::zeroed();
            let to = (&raw mut info).cast::<c_void>();
            if libc::proc_pidinfo(id, libc::PROC_PIDTBSDINFO, 0, to, size) != size {
                return None;
            }
            info
        };
        let mut path = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        // SAFETY: the pointer and the size are those of `path`.
        let length = unsafe {
            libc::proc_pidpath(id, path.as_mut_ptr().cast::<c_void>(), path.len() as u32)
        };
        path.truncate(usize::try_from(length).ok()?);
        Some(Process {
            id,
            parent: info.pbi_ppid as i32,
            program: String::from_utf8_lossy(&path).into(),
            seconds: now.saturating_sub(info.pbi_start_tvsec),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(id: i32, parent: i32, program: &str, seconds: u64) -> Process {
        Process {
            id,
            parent,
            program: program.into(),
            seconds,
        }
    }

    #[test]
    fn counts_sessions_by_the_name_of_the_program() {
        let [claude, codex] = &CODING_AGENTS;
        let processes = [
            process(10, 1, "claude", 60),
            process(11, 10, "claude", 30),
            process(
                12,
                1,
                "/Users/me/.local/share/claude/versions/2.1.0",
                11_400,
            ),
            process(
                13,
                1,
                "/Applications/Claude.app/Contents/MacOS/Claude",
                99_999,
            ),
            process(14, 1, "claude-helper", 99_999),
            process(15, 1, "/opt/homebrew/bin/codex", 5),
        ];
        assert_eq!(
            describe(claude, &processes),
            "2 running, longest 3 h 10 min"
        );
        assert_eq!(describe(codex, &processes), "1 running, for 5 s");
        assert_eq!(describe(codex, &processes[..5]), "not running");
    }

    #[test]
    fn finds_this_test_among_the_processes() {
        let processes = system::processes().unwrap();
        let me = std::process::id() as i32;
        let me = processes.iter().find(|p| p.id == me).unwrap();
        assert!(me.program.contains("pilotlight"), "{}", me.program);
        assert!(me.seconds < 3600 && me.parent > 0);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn reads_a_process_with_a_strange_name() {
        let text = "42 (a) b (c) S 7 1 1 0 -1 4194304 1 0 0 0 0 0 0 0 20 0 1 0 50000 1 1";
        let p = system::parse_stat(text, 600).unwrap();
        assert_eq!((p.id, p.parent, p.seconds), (42, 7, 100));
        assert_eq!(p.program, "a) b (c");
        assert!(system::parse_stat("42 (a", 600).is_none());
    }
}
