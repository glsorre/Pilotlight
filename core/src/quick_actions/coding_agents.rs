//! The sessions of each coding agent: their state, and what they wait for. Their prompts and output
//! are never shown or kept: if a reply contains them, they are dropped when it is read.

mod claude_code;
mod codex;

use super::{
    find_program, Plugin, QuickAction, QuickActionItem, QuickActionResult, QuickActionTone,
    ACCOUNT, NOT_FOUND,
};
use crate::settings::HostSettings;
use crate::vitals::{duration, problem};

/// A coding agent. To support another one, add it to `CODING_AGENTS`. The vitals have a list of
/// the same name, for the host agent: change both. The scripts are for `sh`, and
/// `$program` is its command-line program.
trait CodingAgent: Sync {
    /// For the user. Each is different.
    fn name(&self) -> &'static str;
    fn program(&self) -> &'static str;
    /// Prints the sessions. Starts no server of the coding agent.
    fn list(&self) -> String;
    /// Reads the output of `list`. The error is for the user, and never contains that output.
    fn sessions(&self, output: &str) -> Result<Vec<Session>, String>;
    /// Stops a session that `can_stop`, and keeps its conversation. None = not supported.
    fn stop(&self, id: &str) -> Option<String>;
}

const CODING_AGENTS: &[&dyn CodingAgent] = &[&claude_code::ClaudeCode, &codex::Codex];

struct Session {
    id: String,
    name: Option<String>,
    folder: String,
    /// For the user, such as "waiting for permission".
    state: String,
    /// For the user, such as "background".
    kind: Option<&'static str>,
    /// Unix time in seconds, by the clock of the host.
    started: Option<u64>,
    /// Its process runs.
    is_active: bool,
    can_stop: bool,
}

const WAITS_FOR_PERMISSION: &str = "waiting for permission";
const WAITS_FOR_INPUT: &str = "waiting for input";
const STOP: &str = "Stop";

pub struct CodingAgents;

impl Plugin for CodingAgents {
    /// Not the title of the vitals: they also count the sessions that have no live state, so the app
    /// must show both.
    fn title(&self) -> &'static str {
        "Coding agent sessions"
    }

    /// One block for each coding agent on the host, after the time of its clock.
    fn list(&self, _: &HostSettings) -> Result<String, String> {
        let mut script = format!("{}\nprintf 'now\\t%s\\n' \"$(date +%s)\"\n", find());
        for agent in CODING_AGENTS {
            script += &format!(
                r#"
if program=$(find_program {program}); then
  printf '\nagent\t{name}\n'
  (
    PATH="$(dirname "$program"):$PATH"
    {list}
  )
fi
"#,
                program = agent.program(),
                name = agent.name(),
                list = agent.list(),
            );
        }
        Ok(script)
    }

    fn items(&self, output: &str, host: &str) -> Result<Vec<QuickActionItem>, String> {
        let now = output.lines().find_map(|l| l.strip_prefix("now\t"));
        let now = now.and_then(|n| n.parse().ok());
        let mut items = Vec::new();
        for part in output.split("\nagent\t").skip(1) {
            let (name, text) = part.split_once('\n').unwrap_or((part, ""));
            let Some(agent) = CODING_AGENTS.iter().find(|a| a.name() == name) else {
                continue;
            };
            let line = |state: String| QuickActionItem {
                id: name.into(),
                label: name.into(),
                state,
                tone: QuickActionTone::Quiet,
                detail: String::new(),
                command: None,
                group: None,
                is_active: false,
                actions: vec![],
            };
            match agent.sessions(text) {
                Ok(sessions) if sessions.is_empty() => items.push(line("no sessions".into())),
                Ok(sessions) => items.extend(sessions.iter().map(|s| item(name, s, now, host))),
                Err(e) => items.push(line(e)),
            }
        }
        if items.is_empty() {
            let names: Vec<_> = CODING_AGENTS.iter().map(|a| a.name()).collect();
            return Err(format!("{}: {NOT_FOUND}", names.join(" and ")));
        }
        Ok(items)
    }

    fn script(&self, action: &QuickAction) -> Result<String, String> {
        let unknown = || format!("{:?} is not a quick action for sessions.", action.label);
        let (name, id) = action.item.split_once('/').ok_or_else(unknown)?;
        let agent = CODING_AGENTS.iter().find(|a| a.name() == name);
        let agent = agent.ok_or_else(unknown)?;
        if action.label != STOP || !is_id(id) {
            return Err(unknown());
        }
        let stop = agent.stop(id).ok_or_else(unknown)?;
        Ok(format!(
            r#"{find}
if ! program=$(find_program {program}); then echo '{name}: {NOT_FOUND}'; return 1; fi
PATH="$(dirname "$program"):$PATH"
{stop}"#,
            find = find(),
            program = agent.program(),
        ))
    }

    fn result(&self, _: &QuickAction, success: bool, output: &str) -> QuickActionResult {
        match success {
            true => QuickActionResult::Done,
            false => QuickActionResult::Failed(problem(output, ACCOUNT)),
        }
    }
}

fn find() -> String {
    let programs: Vec<_> = CODING_AGENTS.iter().map(|a| a.program()).collect();
    find_program(&programs)
}

/// Not for "blocked" and "done": whether they need the user is not known.
fn tone(state: &str) -> QuickActionTone {
    match state {
        "busy" | "working" => QuickActionTone::Working,
        "failed" => QuickActionTone::Failed,
        _ if state.starts_with("waiting") => QuickActionTone::Waiting,
        _ => QuickActionTone::Quiet,
    }
}

fn item(agent: &str, session: &Session, now: Option<u64>, host: &str) -> QuickActionItem {
    let id = format!("{agent}/{}", session.id);
    let folder = plain(&session.folder);
    let last = folder.trim_end_matches('/').rsplit('/').next();
    let name = session.name.as_deref().map(plain);
    let name = name.filter(|n| !n.is_empty());
    let name = name.unwrap_or_else(|| last.unwrap_or_default().into());
    let age = now.zip(session.started);
    let age = age.map(|(now, at)| format!("started {} ago", duration(now.saturating_sub(at))));
    let details = [
        Some(agent.into()),
        session.kind.map(Into::into),
        Some(folder).filter(|f| !f.is_empty()),
        age,
    ];
    let stop = || QuickAction {
        section: CodingAgents.title().into(),
        item: id.clone(),
        label: STOP.into(),
        title: name.clone(),
        question: Some(format!(
            "Stop the {agent} session {name} on {host}? Its conversation is kept."
        )),
        command: None,
    };
    let can_stop = session.can_stop && is_id(&session.id);
    QuickActionItem {
        label: name.clone(),
        state: session.state.clone(),
        tone: tone(&session.state),
        detail: details.into_iter().flatten().collect::<Vec<_>>().join(", "),
        command: None,
        group: None,
        is_active: session.is_active,
        actions: can_stop.then(stop).into_iter().collect(),
        id,
    }
}

/// The folders of all sessions. Reads the output of `list`.
pub(super) fn folders(output: &str) -> Vec<String> {
    let parts = output.split("\nagent\t").skip(1);
    let sessions = parts.filter_map(|part| {
        let (name, text) = part.split_once('\n')?;
        let agent = CODING_AGENTS.iter().find(|a| a.name() == name)?;
        agent.sessions(text).ok()
    });
    sessions.flatten().map(|s| s.folder).collect()
}

/// Goes into a script, so nothing else is accepted. Not an option either.
fn is_id(id: &str) -> bool {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || c == '-';
    (4..=64).contains(&id.len()) && !id.starts_with('-') && id.chars().all(is_plain)
}

/// Names and folders are one line.
fn plain(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_797_790_000;

    fn rows(output: &str) -> Vec<(String, String, bool)> {
        let output = format!("now\t{NOW}\n{output}");
        let items = CodingAgents.items(&output, "laptop").unwrap();
        items
            .into_iter()
            .map(|i| {
                let texts = [i.state, i.detail].into_iter().filter(|t| !t.is_empty());
                let text = texts.collect::<Vec<_>>().join(", ");
                (i.label, text, !i.actions.is_empty())
            })
            .collect()
    }

    fn row(label: &str, detail: &str, can_stop: bool) -> (String, String, bool) {
        (label.into(), detail.into(), can_stop)
    }

    #[test]
    fn shows_the_state_of_each_claude_code_session() {
        let at = (NOW - 11_400) * 1000;
        let session = |rest: &str| format!(r#"{{"cwd":"/home/me/app","startedAt":{at},{rest}}}"#);
        let sessions = [
            session(
                r#""kind":"interactive","pid":1,"sessionId":"aaaa-1","name":"Fix","status":"busy""#,
            ),
            session(r#""kind":"interactive","pid":2,"sessionId":"aaaa-2","status":"idle""#),
            session(
                r#""kind":"background","id":"7c5dcf5d","pid":3,"name":"SECRET","status":"waiting","waitingFor":"permission prompt","state":"blocked""#,
            ),
            session(r#""kind":"background","id":"7c5dcf5e","name":"SECRET","state":"blocked""#),
            session(r#""kind":"background","id":"7c5dcf5f","name":"SECRET","state":"done""#),
            session(
                r#""kind":"background","id":"x; reboot","name":"SECRET","status":"waiting","waitingFor":"SECRET","prompt":"SECRET""#,
            ),
        ];
        let output = format!("\nagent\tClaude Code\n[{}]\nend\t0\n", sessions.join(",\n"));
        let tail = "/home/me/app, started 3 h 10 min ago";
        let background = |state: &str| format!("{state}, Claude Code, background, {tail}");
        let expected = [
            row("Fix", &format!("busy, Claude Code, {tail}"), false),
            row("app", &format!("idle, Claude Code, {tail}"), false),
            row("app 7c5dcf5d", &background("waiting for permission"), true),
            row("app 7c5dcf5e", &background("blocked"), true),
            row("app 7c5dcf5f", &background("done"), false),
            row("app x; reboot", &background("waiting"), false),
        ];
        assert_eq!(rows(&output), expected);
        let items = CodingAgents.items(&output, "laptop").unwrap();
        let active: Vec<_> = items.iter().map(|i| i.is_active).collect();
        assert_eq!(active, [true, true, true, false, false, true]);
        let tones: Vec<_> = items.iter().map(|i| i.tone).collect();
        use QuickActionTone::{Quiet, Waiting, Working};
        assert_eq!(tones, [Working, Quiet, Waiting, Quiet, Quiet, Waiting]);
        let question =
            "Stop the Claude Code session app 7c5dcf5d on laptop? Its conversation is kept.";
        assert_eq!(items[2].actions[0].question.as_deref(), Some(question));
    }

    #[test]
    fn shows_codex_sessions_without_their_prompts() {
        let thread = |id: u32, thread: &str, parent: &str, status: &str| {
            let text = r#"{\"id\":9,\"result\":SECRET"#;
            format!(
                "\u{fffd}~\u{1}{{\"id\":{id},\"result\":{{\"thread\":{{\"id\":\"{thread}\",\
                 \"parentThreadId\":{parent},\"preview\":\"{text}\",\"name\":\"SECRET\",\
                 \"createdAt\":{},\"status\":{status},\"cwd\":\"/home/me/app\",\"turns\":[]}}}}}}",
                NOW - 60
            )
        };
        let output = [
            "\nagent\tCodex\nHTTP/1.1 101 Switching Protocols\r\n\r\n".into(),
            r#"{"id":1,"result":{"userAgent":"x"}}~{"method":"warning","params":{"id":5}}"#.into(),
            r#"~{"id":2,"result":{"data":["t-4","t-2","t-5","t-1","t-3"],"nextCursor":null}}"#
                .into(),
            thread(
                3,
                "t-1",
                "null",
                r#"{"type":"active","activeFlags":["waitingOnApproval"]}"#,
            ),
            thread(
                4,
                "t-2",
                "null",
                r#"{"type":"active","activeFlags":["waitingOnUserInput"]}"#,
            ),
            thread(5, "t-3", "\"t-1\"", r#"{"type":"active","activeFlags":[]}"#),
            thread(6, "t-4", "null", r#"{"type":"idle"}"#),
            "\nend\n".into(),
        ]
        .concat();
        let tail = "/home/me/app, started 1 min ago";
        let expected = [
            row(
                "app",
                &format!("waiting for permission, Codex, {tail}"),
                false,
            ),
            row("app", &format!("waiting for input, Codex, {tail}"), false),
            row("app", &format!("busy, Codex, subagent, {tail}"), false),
            row("app", &format!("idle, Codex, {tail}"), false),
            row("session", "state unknown, Codex", false),
        ];
        assert_eq!(rows(&output), expected);
    }

    #[test]
    fn says_why_there_are_no_sessions_without_the_output() {
        let detail = |output: &str| rows(output).remove(0).1;
        assert_eq!(detail("\nagent\tClaude Code\n[]\nend\t0\n"), "no sessions");
        let empty = r#"{"id":2,"result":{"data":[],"nextCursor":null}}"#;
        assert_eq!(detail(&format!("\nagent\tCodex\n{empty}\n")), "no sessions");
        for output in [
            "\nagent\tClaude Code\nSECRET\nend\t1\n",
            "\nagent\tClaude Code\n[{\"SECRET\":1}]\nend\t0\n",
            "\nagent\tCodex\nno server\n",
            "\nagent\tCodex\nSECRET\n",
        ] {
            let text = detail(output);
            assert!(text.starts_with("not available: "), "{text}");
            assert!(!text.contains("SECRET"), "{text}");
        }
        let none = CodingAgents.items("now\t1\n", "laptop").unwrap_err();
        assert_eq!(none, "Claude Code and Codex: not found on this host");
    }

    fn action(item: &str, label: &str) -> QuickAction {
        QuickAction {
            section: CodingAgents.title().into(),
            item: item.into(),
            label: label.into(),
            title: "Docs".into(),
            question: None,
            command: None,
        }
    }

    #[test]
    fn refuses_what_is_not_on_the_list() {
        let is_ok = |item, label| CodingAgents.script(&action(item, label)).is_ok();
        assert!(is_ok("Claude Code/7c5dcf5d", "Stop"));
        for (item, label) in [
            ("Claude Code/7c5dcf5d", "Remove"),
            ("Claude Code/x'; reboot; '", "Stop"),
            ("Claude Code/--all", "Stop"),
            ("Codex/7c5dcf5d", "Stop"),
            ("Other/7c5dcf5d", "Stop"),
            ("7c5dcf5d", "Stop"),
        ] {
            assert!(!is_ok(item, label), "{item} {label}");
        }
    }

    /// The scripts themselves, with fake programs.
    mod on_a_host {
        use super::*;
        use crate::test_dir::TestDir;
        use std::process::Command;

        fn run(dir: &TestDir, script: &str) -> (bool, String) {
            let script = format!("main() {{\n{script}\n}}\nmain");
            let out = Command::new("sh")
                .args(["-c", &script])
                .env("HOME", dir.path(""))
                .env("SHELL", dir.path("login-shell"))
                .env("CODEX_HOME", dir.path("codex home"))
                .output()
                .unwrap();
            assert!(out.stderr.is_empty(), "{out:?}");
            let text = String::from_utf8_lossy(&out.stdout).into();
            (out.status.success(), text)
        }

        fn host() -> TestDir {
            let dir = TestDir::new();
            let shell = r#"echo welcome; for name in claude codex; do echo "$HOME/$name"; done"#;
            dir.script("login-shell", shell);
            let claude = r#"echo "$*" >> "$HOME/calls"
case "$*" in
  "agents --json") echo '[{"cwd":"/a","kind":"background","startedAt":1,"id":"7c5dcf5d","status":"idle"}]' ;;
  "stop 7c5dcf5d") echo stopped ;;
  *) echo "No job matching" >&2; exit 1 ;;
esac"#;
            dir.script("claude", claude);
            // Answers like the real one, with the frames in front of each message.
            let codex = r#"echo "$*" >> "$HOME/calls"
input=$(tr -d '\000' | tr '\200-\377' '?')
printf 'HTTP/1.1 101 Switching Protocols\r\n\r\n\201~\001\002{"id":1,"result":{}}'
case "$input" in *thread/loaded/list*) printf '\201~\001\002{"id":2,"result":{"data":["01a2-b","01a2-c"]}}' ;; esac
for id in b c; do
  case "$input" in *'"threadId":"01a2-'$id'"'*)
    printf '\201~\001\002{"id":3,"result":{"thread":{"id":"01a2-%s","cwd":"/%s","createdAt":1,"status":{"type":"idle"},"preview":"SECRET"}}}' $id $id ;;
  esac
done"#;
            dir.script("codex", codex);
            dir
        }

        fn calls(dir: &TestDir) -> String {
            let calls = std::fs::read_to_string(dir.path("calls")).unwrap_or_default();
            let _ = std::fs::remove_file(dir.path("calls"));
            calls
        }

        #[test]
        fn codex_is_asked_only_if_its_server_runs() {
            let dir = host();
            let labels = || {
                let (_, output) = run(&dir, &CodingAgents.list(&HostSettings::default()).unwrap());
                let items = CodingAgents.items(&output, "laptop").unwrap();
                let labels: Vec<_> = items.into_iter().map(|i| i.label).collect();
                labels.join(", ")
            };
            assert_eq!(labels(), "a 7c5dcf5d, Codex");
            assert_eq!(calls(&dir), "agents --json\n");

            let folder = dir.path("codex home/app-server-control");
            std::fs::create_dir_all(&folder).unwrap();
            // The path of a socket can only be short, and Codex uses a link too.
            let short = std::env::temp_dir().join(format!("pl-{}", std::process::id()));
            let _ = std::fs::remove_file(&short);
            let _server = std::os::unix::net::UnixListener::bind(&short).unwrap();
            let link = format!("{folder}/app-server-control.sock");
            std::os::unix::fs::symlink(&short, link).unwrap();
            assert_eq!(labels(), "a 7c5dcf5d, b, c");
            let proxy = "app-server proxy\n";
            assert_eq!(calls(&dir), format!("agents --json\n{proxy}{proxy}"));

            // A proxy that hangs does not hide the sessions of Claude Code.
            dir.script("codex", "exec sleep 60");
            let start = std::time::Instant::now();
            assert_eq!(labels(), "a 7c5dcf5d, Codex");
            assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
            std::fs::remove_file(short).unwrap();
        }

        #[test]
        fn stops_one_session_once() {
            let dir = host();
            let stop = |id: &str| {
                let action = action(&format!("Claude Code/{id}"), "Stop");
                let (success, output) = run(&dir, &CodingAgents.script(&action).unwrap());
                CodingAgents.result(&action, success, &output)
            };
            assert_eq!(stop("7c5dcf5d"), QuickActionResult::Done);
            assert_eq!(calls(&dir), "stop 7c5dcf5d\n");
            let failed = QuickActionResult::Failed("No job matching".into());
            assert_eq!(stop("ffffffff"), failed);
        }
    }
}
