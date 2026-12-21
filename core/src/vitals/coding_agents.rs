//! Which coding agents run, and for how long. They are known by the name of their program. The
//! command line is never read, because it can contain a prompt.

use super::processes::{self, Process};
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

struct CodingAgents;

pub fn start() -> Result<Box<dyn Plugin>, String> {
    Ok(Box::new(CodingAgents))
}

impl Plugin for CodingAgents {
    fn read(&mut self) -> Result<Vec<VitalsReading>, String> {
        let processes = processes::all().ok_or("cannot list the processes")?;
        let text = |agent| VitalsValue::Text(describe(agent, &processes));
        Ok(CODING_AGENTS
            .iter()
            .map(|agent| reading(agent.name, text(agent)))
            .collect())
    }
}

impl CodingAgent {
    fn is_run_by(&self, process: &Process) -> bool {
        self.is(&process.program)
    }

    fn is(&self, path: &str) -> bool {
        path.rsplit('/').next() == Some(self.program)
            || self.folder.is_some_and(|folder| path.contains(folder))
    }
}

pub fn is_coding_agent(program: &str) -> bool {
    CODING_AGENTS.iter().any(|agent| agent.is(program))
}

/// "Running", never "working": an idle session looks the same.
fn describe(agent: &CodingAgent, processes: &[Process]) -> String {
    let all: Vec<&Process> = processes.iter().filter(|p| agent.is_run_by(p)).collect();
    // A session that starts its own program again is still one session, also with a shell in between,
    // as for its tools.
    let parent = |p: &&Process| processes.iter().find(|other| other.id == p.parent);
    let is_first = |p: &&&Process| {
        // With an end: the list is not from one moment, so the parents could form a circle.
        let parents = std::iter::successors(parent(p), parent).take(100);
        !parents.into_iter().any(|p| agent.is_run_by(p))
    };
    let sessions: Vec<u64> = all.iter().filter(is_first).map(|p| p.seconds).collect();
    match (sessions.len(), sessions.iter().max()) {
        (1, Some(longest)) => format!("1 running, for {}", duration(*longest)),
        (n, Some(longest)) => format!("{n} running, longest {}", duration(*longest)),
        _ => "not running".into(),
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
    fn the_tools_of_a_session_are_no_sessions() {
        // Claude Code runs some tools with its own program, through a shell.
        let processes = [
            process(10, 1, "claude", 60),
            process(20, 10, "zsh", 2),
            process(21, 20, "zsh", 2),
            process(22, 21, "claude", 1),
            process(30, 1, "zsh", 99),
            process(31, 30, "claude", 40),
        ];
        let text = describe(&CODING_AGENTS[0], &processes);
        assert_eq!(text, "2 running, longest 1 min");
    }
}
