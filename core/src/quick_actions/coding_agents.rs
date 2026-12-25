//! The sessions of each coding agent: their state, and what they wait for. Their prompts and output
//! are never shown or kept: if a reply contains them, they are dropped when it is read. The sessions
//! in running dev containers are read there too.

mod claude_code;
mod codex;
mod grok_build;
mod opencode;

use super::containers::{self, in_item, in_place, place_of, Container, DevContainer, ANSWER};
use super::{
    find_program, project_folders, ItemFolders, ItemKind, Plugin, QuickAction, QuickActionItem,
    QuickActionResult, QuickActionTone, ACCOUNT, NOT_FOUND,
};
use crate::settings::HostSettings;
use crate::vitals::{duration, problem};

/// A coding agent. To support another one, add it to `CODING_AGENTS`. The scripts are for `sh`, and
/// `$program` is its command-line program.
trait CodingAgent: Sync {
    /// For the user. Each is different.
    fn name(&self) -> &'static str;
    fn program(&self) -> &'static str;
    /// In the path of its program, if the file itself is named after the version.
    fn folder(&self) -> Option<&'static str> {
        None
    }
    /// Prints the sessions. Starts no server of the coding agent.
    fn list(&self) -> String;
    /// Reads the output of `list`. The error is for the user, and never contains that output.
    fn sessions(&self, output: &str) -> Result<Vec<Session>, String>;
    /// Other file names of its program, such as that of an npm install.
    fn other_names(&self) -> &'static [&'static str] {
        &[]
    }
    /// Stops a session that `can_stop`, and keeps its conversation. None = not supported.
    fn stop(&self, id: &str) -> Option<String>;
    /// Answers one request of a session, once: approves it only this time, or denies it without a
    /// message. Prints the error if it fails. None = not supported.
    fn answer(&self, _session: &str, _request: &str, _approve: bool) -> Option<String> {
        None
    }
}

const CODING_AGENTS: &[&dyn CodingAgent] = &[
    &claude_code::ClaudeCode,
    &codex::Codex,
    &opencode::Opencode,
    &grok_build::GrokBuild,
];

/// Its own process, known by the name or the folder of its program, never by its command line.
/// `program`: a path, or only a name.
pub(crate) fn is_coding_agent(program: &str) -> bool {
    let name = program.rsplit('/').next();
    CODING_AGENTS.iter().any(|agent| {
        let names = std::iter::once(agent.program()).chain(agent.other_names().iter().copied());
        names.into_iter().any(|n| name == Some(n))
            || agent.folder().is_some_and(|f| program.contains(f))
    })
}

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
    /// What it asks the user to allow. Each gets its own row, instead of the session.
    requests: Vec<Request>,
}

/// A permission request of a session.
struct Request {
    id: String,
    /// For the user, such as "run a command".
    kind: String,
    /// What the user would allow: the commands or the paths, nothing else. None = it can only be denied.
    what: Option<Vec<String>>,
    /// Denying it also denies the other requests of the same step.
    denies_others: bool,
}

const WAITS_FOR_PERMISSION: &str = "waiting for permission";
const WAITS_FOR_INPUT: &str = "waiting for input";
const STOP: &str = "Stop";
const APPROVE: &str = "Approve";
const DENY: &str = "Deny";
const GONE: &str = "This request was already answered, or is gone.";
/// What a script prints if the coding agent took too long.
const NO_ANSWER_IN_TIME: &str = "no answer in time";

pub struct CodingAgents;

impl Plugin for CodingAgents {
    fn title(&self) -> &'static str {
        "Coding agent sessions"
    }

    /// The time of the host's clock, its home folder and its dev containers, then one block for each coding agent on
    /// the host.
    fn list(&self, _: &HostSettings) -> Result<String, String> {
        Ok(format!(
            r#"printf 'now\t%s\nhome\t%s\ncontainers\n' "$(date +%s)" "$HOME"
(
{containers}
) | LC_ALL=C sed 's/^/ /'
{agents}"#,
            containers = containers::dev_containers_script(),
            agents = agents_script(),
        ))
    }

    /// The same blocks from each running dev container, after a line that names it.
    fn list_inside(&self, output: &str) -> Option<String> {
        let all = dev_containers_of(output);
        let running = all.iter().filter(|c| c.is_running && !c.has_unknown_user);
        let scripts = running.map(|dev| dev.container.list_in(&dev.name, &agents_script()));
        let script: String = scripts.collect();
        (!script.is_empty()).then_some(script)
    }

    fn items(&self, output: &str, host: &str) -> Result<Vec<QuickActionItem>, String> {
        let now = output.lines().find_map(|l| l.strip_prefix("now\t"));
        let now = now.and_then(|n| n.parse().ok());
        let home = output.lines().find_map(|l| l.strip_prefix("home\t"));
        let mut items = Vec::new();
        let devs = dev_containers_of(output);
        for (place, output) in places(output) {
            for part in output.split("\nagent\t").skip(1) {
                let (name, text) = part.split_once('\n').unwrap_or((part, ""));
                let Some(agent) = CODING_AGENTS.iter().find(|a| a.name() == name) else {
                    continue;
                };
                let line = |state: String| QuickActionItem {
                    lasting_key: None,
                    id: name.into(),
                    label: name.into(),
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
                let sessions = agent.sessions(text);
                let place = place.as_ref();
                match sessions {
                    Ok(sessions) if !sessions.is_empty() => {
                        let session = |s: &Session| {
                            let mut rows = rows(name, s, place, now, host);
                            for row in &mut rows {
                                row.folders = folders_of(s, place, &devs);
                                let folder = plain(&s.folder);
                                let folder =
                                    project_folders::short(&folder, home.unwrap_or_default());
                                row.panel_detail = Some(format!("{name} · {folder}"));
                            }
                            rows
                        };
                        items.extend(sessions.iter().flat_map(session))
                    }
                    // Only the host says that it has none, or why not.
                    _ if place.is_some() => {}
                    Ok(_) => items.push(line("no sessions".into())),
                    Err(e) => items.push(line(e)),
                }
            }
        }
        // Running dev containers whose sessions are missing.
        let places = places(output);
        for dev in devs.iter().filter(|c| c.is_running) {
            let answer = places.iter().find_map(|(place, text)| match place {
                Some((container, _)) if *container == dev.container => Some(*text),
                _ => None,
            });
            let why = match (dev.has_unknown_user, answer.map(failure)) {
                (true, _) => "Pilotlight cannot tell which user VS Code uses in it".into(),
                (false, Some(None)) => continue,
                (false, Some(Some(why))) => format!("it did not answer: {why}"),
                (false, None) => "it did not answer".into(),
            };
            items.push(QuickActionItem {
                lasting_key: None,
                id: in_item("dev container", Some(&dev.container)),
                label: format!("Dev container {}", plain(&dev.name)),
                state: format!("not available: {why}"),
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
            });
        }
        if items.is_empty() {
            let names: Vec<_> = CODING_AGENTS.iter().map(|a| a.name()).collect();
            let (last, others) = names.split_last().unwrap();
            let names = format!("{} and {last}", others.join(", "));
            return Err(format!("{names}: {NOT_FOUND}"));
        }
        Ok(items)
    }

    fn script(&self, action: &QuickAction) -> Result<String, String> {
        let unknown = || format!("{:?} is not a quick action for sessions.", action.label);
        let (item, place) = place_of(&action.item).ok_or_else(unknown)?;
        let (name, id) = item.split_once('/').ok_or_else(unknown)?;
        let agent = CODING_AGENTS.iter().find(|a| a.name() == name);
        let agent = agent.ok_or_else(unknown)?;
        if action.label != STOP || !is_id(id) {
            return Err(unknown());
        }
        let stop = agent.stop(id).ok_or_else(unknown)?;
        Ok(in_place(with_program(*agent, &stop), place.as_ref()))
    }

    /// An answer goes only to a request that still waits, exactly as the user saw it.
    fn needs_list(&self, action: &QuickAction) -> bool {
        [APPROVE, DENY].contains(&action.label.as_str())
    }

    fn script_from_list(
        &self,
        action: &QuickAction,
        output: &str,
        host: &str,
    ) -> Result<String, String> {
        let unknown = || format!("{:?} is not a quick action for sessions.", action.label);
        let items = self.items(output, host)?;
        let is_there = |i: &QuickActionItem| i.id == action.item && i.actions.contains(action);
        if !items.iter().any(is_there) {
            return Err(GONE.into());
        }
        let (item, place) = place_of(&action.item).ok_or_else(unknown)?;
        let mut parts = item.splitn(3, '/');
        let (name, session, request) = (parts.next(), parts.next(), parts.next());
        let (Some(name), Some(session), Some(request)) = (name, session, request) else {
            return Err(unknown());
        };
        let agent = CODING_AGENTS.iter().find(|a| a.name() == name);
        let agent = agent.ok_or_else(unknown)?;
        if !is_id(session) || !is_id(request) {
            return Err(unknown());
        }
        let answer = agent.answer(session, request, action.label == APPROVE);
        let answer = answer.ok_or_else(unknown)?;
        Ok(in_place(with_program(*agent, &answer), place.as_ref()))
    }

    fn result(&self, action: &QuickAction, success: bool, output: &str) -> QuickActionResult {
        let is_answer = self.needs_list(action);
        match success {
            true => QuickActionResult::Done,
            false if is_answer && output.contains(NO_ANSWER_IN_TIME) => QuickActionResult::Unknown(
                "Result unknown: the coding agent did not answer in time.".into(),
            ),
            // The request is no longer there.
            false if is_answer && output.contains("HTTP 404") => {
                QuickActionResult::Failed(GONE.into())
            }
            false => QuickActionResult::Failed(problem(output, ACCOUNT)),
        }
    }
}

/// `script`, with `$program` and its folder in the PATH.
fn with_program(agent: &dyn CodingAgent, script: &str) -> String {
    format!(
        r#"{find}
if ! program=$(find_program {program}); then echo '{name}: {NOT_FOUND}'; return 1; fi
PATH="$(dirname "$program"):$PATH"
{script}"#,
        find = find(),
        program = agent.program(),
        name = agent.name(),
    )
}

/// One block for each coding agent.
fn agents_script() -> String {
    let mut script = find();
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
    script
}

/// The output of the host, then that of each dev container, with the container and its name.
fn places(output: &str) -> Vec<(Option<(Container, String)>, &str)> {
    let marker = format!("\n{ANSWER}\t");
    let mut parts = output.split(marker.as_str());
    let mut places = vec![(None, parts.next().unwrap_or_default())];
    for part in parts {
        let (head, text) = part.split_once('\n').unwrap_or((part, ""));
        let (tag, name) = head.split_once('\t').unwrap_or((head, ""));
        if let Some(container) = Container::from_tag(tag) {
            places.push((Some((container, name.into())), text));
        }
    }
    places
}

/// Why a dev container did not answer, from its part of the output. None = it answered.
fn failure(text: &str) -> Option<String> {
    let mut lines = text.lines().skip_while(|l| l.is_empty());
    if lines.next() != Some(containers::NO_ANSWER) {
        return None;
    }
    let lines: Vec<_> = lines.map_while(|l| l.strip_prefix(' ')).collect();
    Some(problem(&lines.join("\n"), ACCOUNT))
}

/// The dev containers in the output of `list`.
fn dev_containers_of(output: &str) -> Vec<DevContainer> {
    let host = output.split("\nagent\t").next().unwrap_or_default();
    let lines = host.lines().skip_while(|l| *l != "containers").skip(1);
    let lines = lines.map_while(|l| l.strip_prefix(' '));
    containers::dev_containers(&lines.collect::<Vec<_>>().join("\n"))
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

/// On the host, also for a session in a dev container.
fn folders_of(
    session: &Session,
    place: Option<&(Container, String)>,
    devs: &[DevContainer],
) -> ItemFolders {
    let folder = &session.folder;
    ItemFolders::First(match place {
        None => vec![folder.clone()],
        Some((container, _)) => {
            let dev = devs.iter().find(|d| d.container == *container);
            dev.map(|d| d.folders_of(folder)).unwrap_or_default()
        }
    })
}

/// The session, or one row for each of its requests.
fn rows(
    agent: &str,
    session: &Session,
    place: Option<&(Container, String)>,
    now: Option<u64>,
    host: &str,
) -> Vec<QuickActionItem> {
    let base = item(agent, session, place, now, host);
    let on = match &base.place {
        Some(place) => format!("{host}, in its {place}"),
        None => host.into(),
    };
    let row = |request: &Request| {
        let id = format!("{agent}/{}/{}", session.id, request.id);
        let id = in_item(&id, place.map(|p| &p.0));
        let what = request.what.as_deref().map(shown);
        let action = |label: &str, question| QuickAction {
            section: CodingAgents.title().into(),
            item: id.clone(),
            label: label.into(),
            title: base.label.clone(),
            question,
            command: None,
        };
        let (name, kind) = (&base.label, &request.kind);
        let approve = what.as_ref().map(|what| {
            let question = format!(
                "Allow the {agent} session {name} on {on} to {kind}, only this time?\n\n{what}"
            );
            action(APPROVE, Some(question))
        });
        let can_answer = is_id(&session.id) && is_id(&request.id);
        let actions = [approve, Some(action(DENY, None))];
        let others = "Deny also denies the other requests of this step";
        let details = [
            Some(base.detail.as_str()),
            request.denies_others.then_some(others),
        ];
        QuickActionItem {
            needs_user: true,
            state: format!("{WAITS_FOR_PERMISSION} to {kind}"),
            tone: QuickActionTone::Waiting,
            detail: details.into_iter().flatten().collect::<Vec<_>>().join(", "),
            command: what.clone(),
            actions: actions
                .into_iter()
                .flatten()
                .filter(|_| can_answer)
                .collect(),
            id,
            ..base.clone()
        }
    };
    match session.requests.is_empty() {
        true => vec![base],
        false => session.requests.iter().map(row).collect(),
    }
}

/// What a request would do, for the user: one line each, shortened.
fn shown(what: &[String]) -> String {
    const LINES: usize = 10;
    const CHARS: usize = 200;
    let short = |line: &String| {
        let line = plain(line);
        match line.chars().count() > CHARS {
            true => format!("{}…", line.chars().take(CHARS).collect::<String>()),
            false => line,
        }
    };
    let mut lines: Vec<_> = what.iter().take(LINES).map(short).collect();
    if what.len() > LINES {
        lines.push(format!("and {} more", what.len() - LINES));
    }
    lines.join("\n")
}

/// `place`: the dev container, and its name.
fn item(
    agent: &str,
    session: &Session,
    place: Option<&(Container, String)>,
    now: Option<u64>,
    host: &str,
) -> QuickActionItem {
    let id = in_item(&format!("{agent}/{}", session.id), place.map(|p| &p.0));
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
    let place = place.map(|(_, name)| format!("dev container {}", plain(name)));
    let on = match &place {
        Some(place) => format!("{host}, in its {place}"),
        None => host.into(),
    };
    let stop = || QuickAction {
        section: CodingAgents.title().into(),
        item: id.clone(),
        label: STOP.into(),
        title: name.clone(),
        question: Some(format!(
            "Stop the {agent} session {name} on {on}? Its conversation is kept."
        )),
        command: None,
    };
    let can_stop = session.can_stop && is_id(&session.id);
    QuickActionItem {
        lasting_key: None,
        label: name.clone(),
        state: session.state.clone(),
        tone: tone(&session.state),
        detail: details.into_iter().flatten().collect::<Vec<_>>().join(", "),
        command: None,
        group: None,
        place,
        inside_of: None,
        folders: ItemFolders::NONE,
        project: None,
        kind: Some(ItemKind::CodingAgent),
        needs_user: tone(&session.state) == QuickActionTone::Waiting,
        panel_detail: None,
        listens: false,
        is_active: session.is_active,
        actions: can_stop.then(stop).into_iter().collect(),
        id,
    }
}

/// The folders of the sessions on the host, not in dev containers. Reads the output of `list`.
pub(super) fn folders(output: &str) -> Vec<String> {
    let host = places(output).swap_remove(0).1;
    let parts = host.split("\nagent\t").skip(1);
    let sessions = parts.filter_map(|part| {
        let (name, text) = part.split_once('\n')?;
        let agent = CODING_AGENTS.iter().find(|a| a.name() == name)?;
        agent.sessions(text).ok()
    });
    sessions.flatten().map(|s| s.folder).collect()
}

/// Goes into a script, so nothing else is accepted. Not an option either.
fn is_id(id: &str) -> bool {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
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
    fn knows_the_programs_of_coding_agents() {
        for program in [
            "claude",
            "/Users/me/.local/share/claude/versions/2.1.0",
            "/opt/homebrew/bin/codex",
            "/home/me/.opencode/bin/opencode",
            "/usr/lib/node_modules/@opencode/cli/bin/opencode.exe",
            "grok",
            "/home/me/.grok/downloads/grok-linux-x86_64",
        ] {
            assert!(is_coding_agent(program), "{program}");
        }
        for program in [
            "/Applications/Claude.app/Contents/MacOS/Claude",
            "claude-helper",
            "node",
        ] {
            assert!(!is_coding_agent(program), "{program}");
        }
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
        assert_eq!(
            none,
            "Claude Code, Codex, opencode and Grok Build: not found on this host"
        );
    }

    const ID: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn sessions_in_dev_containers_show_up_with_the_others() {
        let session = |id: &str, cwd: &str| {
            let at = (NOW - 60) * 1000;
            format!(
                r#"[{{"cwd":"{cwd}","kind":"background","startedAt":{at},"id":"{id}","status":"idle"}}]"#
            )
        };
        let tag = format!("Rootless Docker/{ID}/vscode");
        let output = format!(
            "\nagent\tClaude Code\n{}\nend\t0\n\
             \nin dev container\t{tag}\tweb_dev\n\
             \nagent\tClaude Code\n{}\nend\t0\n",
            session("7c5dcf5d", "/home/me/app"),
            session("7c5dcf5e", "/workspaces/web"),
        );
        let tail = "started 1 min ago";
        let expected = [
            row(
                "app 7c5dcf5d",
                &format!("idle, Claude Code, background, /home/me/app, {tail}"),
                true,
            ),
            row(
                "web 7c5dcf5e",
                &format!("idle, Claude Code, background, /workspaces/web, {tail}"),
                true,
            ),
        ];
        assert_eq!(rows(&output), expected);
        let items = CodingAgents.items(&output, "laptop").unwrap();
        assert_eq!(items[1].id, format!("Claude Code/7c5dcf5e@{tag}"));
        let places: Vec<_> = items.iter().map(|i| i.place.as_deref()).collect();
        assert_eq!(places, [None, Some("dev container web_dev")]);
        let question = "Stop the Claude Code session web 7c5dcf5e on laptop, in its dev container \
                        web_dev? Its conversation is kept.";
        assert_eq!(items[1].actions[0].question.as_deref(), Some(question));
        let stop = CodingAgents.script(&items[1].actions[0]).unwrap();
        assert!(
            stop.contains(&format!("exec --user 'vscode' '{ID}' sh -c")),
            "{stop}"
        );
        // Settings suggest folders of the host only.
        assert_eq!(folders(&output), ["/home/me/app"]);
    }

    #[test]
    fn a_session_in_a_dev_container_has_its_folder_on_the_host() {
        let session = |cwd: &str, id: &str| {
            format!(
                r#"{{"cwd":"{cwd}","kind":"background","startedAt":1000,"id":"{id}","status":"idle"}}"#
            )
        };
        let inside = [
            session("/workspaces/web/.claude/worktrees/x", "7c5dcf51"),
            session("/workspaces/web/node_modules/y", "7c5dcf52"),
            session("/workspaces/website", "7c5dcf53"),
        ];
        let output = format!(
            "now\t1\ncontainers\n \n tool\tDocker\truns\n \
             dev container\t{ID}\ttrue\t/web\t/home/me/web\n \
             mount\t/home/me/web\t/workspaces/web\n \
             mount\t/var/lib/volumes/n\t/workspaces/web/node_modules\n metadata\t\"\"\n \n end\t0\n\
             \nagent\tClaude Code\n[{}]\nend\t0\n\
             \nin dev container\tDocker/{ID}/\tweb\nanswered\n\nagent\tClaude Code\n[{}]\nend\t0\n",
            session("/home/me/app", "7c5dcf50"),
            inside.join(",")
        );
        let items = CodingAgents.items(&output, "laptop").unwrap();
        let folders: Vec<_> = items.into_iter().map(|i| i.folders).collect();
        let first = |all: &[&str]| ItemFolders::First(all.iter().map(|f| f.to_string()).collect());
        let expected = [
            first(&["/home/me/app"]),
            first(&["/home/me/web/.claude/worktrees/x", "/home/me/web"]),
            first(&["/var/lib/volumes/n/y", "/home/me/web"]),
            first(&["/home/me/web"]),
        ];
        assert_eq!(folders, expected);
    }

    #[test]
    fn the_panel_says_which_agent_waits_and_where() {
        let session = |cwd: &str| {
            format!(
                r#"[{{"cwd":"{cwd}","kind":"interactive","startedAt":1000,"pid":1,"sessionId":"aaaa-1","status":"waiting"}}]"#
            )
        };
        let output = format!(
            "now\t1\nhome\t/home/me\n\nagent\tClaude Code\n{}\nend\t0\n\
             \nin dev container\tDocker/{ID}/\tweb\n\nagent\tClaude Code\n{}\nend\t0\n",
            session("/home/me/app"),
            session("/workspaces/web")
        );
        let items = CodingAgents.items(&output, "laptop").unwrap();
        let details: Vec<_> = items
            .iter()
            .filter_map(|i| i.panel_detail.as_deref())
            .collect();
        assert_eq!(
            details,
            ["Claude Code · ~/app", "Claude Code · /workspaces/web"]
        );
        assert!(items.iter().all(|i| i.needs_user));
    }

    #[test]
    fn looks_only_into_running_dev_containers() {
        let container = |id: &str, running: bool| {
            format!(" dev container\t{id}\t{running}\t/web\t/home/me/web\n metadata\t\"\"\n")
        };
        let stopped = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
        let output = format!(
            "now\t1\ncontainers\n \n tool\tDocker\truns\n{}{} \n end\t0\n\nagent\tClaude Code\n[]\nend\t0\n",
            container(ID, true),
            container(stopped, false)
        );
        let script = CodingAgents.list_inside(&output).unwrap();
        assert!(script.contains(&format!("exec '{ID}' sh -c")), "{script}");
        assert!(!script.contains(stopped));
        let none = "now\t1\ncontainers\n\nagent\tClaude Code\n[]\nend\t0\n";
        assert_eq!(CodingAgents.list_inside(none), None);
        // It did not answer: that is said, not left out.
        let rows = rows(&output);
        let state = "not available: it did not answer";
        assert_eq!(rows[1], row("Dev container web", state, false));
        assert_eq!(rows.len(), 2);
    }

    /// Two sessions of opencode: one asks to run a command and to use a folder in the same step, the
    /// other is a subagent at work. The secrets stand for titles, diffs and reasons.
    fn opencode(command: &str) -> String {
        let created = (NOW - 60) * 1000;
        let session = |id: &str, parent: &str| {
            format!(
                r#"{{"data":{{"id":"{id}",{parent}"title":"SECRET","cost":0,"time":{{"created":{created},"updated":1}},"location":{{"directory":"/home/me/app"}}}}}}"#
            )
        };
        let step = r#""source":{"type":"tool","messageID":"msg_1","id":"call_1"}"#;
        [
            "\nagent\topencode\nactive".into(),
            r#"{"data":{"ses_01aaa_x1":{"type":"running"},"ses_01bbb_y2":{"type":"running"}}}"#
                .into(),
            "session\tses_01aaa_x1".into(),
            session("ses_01aaa_x1", ""),
            "requests\tses_01aaa_x1".into(),
            format!(
                r#"{{"data":[{{"id":"per_1a","sessionID":"ses_01aaa_x1","action":"shell","resources":["{command}"],"metadata":{{"reason":"SECRET"}},"message":"SECRET",{step}}},{{"id":"per_1b","sessionID":"ses_01aaa_x1","action":"external_directory","resources":["/etc"],{step}}}]}}"#
            ),
            "session\tses_01bbb_y2".into(),
            session("ses_01bbb_y2", r#""parentID":"ses_01aaa_x1","#),
            "requests\tses_01bbb_y2".into(),
            r#"{"data":[]}"#.into(),
        ]
        .join("\n")
    }

    fn opencode_items(output: &str) -> Vec<QuickActionItem> {
        let output = format!("now\t{NOW}\n{output}");
        CodingAgents.items(&output, "laptop").unwrap()
    }

    #[test]
    fn opencode_shows_each_request_without_titles_or_diffs() {
        let items = opencode_items(&opencode("npm test"));
        assert!(!format!("{items:?}").contains("SECRET"), "{items:?}");
        let tail = "opencode, /home/me/app, started 1 min ago";
        let others = "Deny also denies the other requests of this step";
        let found: Vec<_> = items
            .iter()
            .map(|i| {
                let labels: Vec<_> = i.actions.iter().map(|a| a.label.as_str()).collect();
                (
                    i.label.as_str(),
                    i.state.as_str(),
                    i.detail.as_str(),
                    i.command.as_deref(),
                    labels,
                )
            })
            .collect();
        let expected = [
            (
                "app aaa_x1",
                "waiting for permission to run a command",
                format!("{tail}, {others}"),
                Some("npm test"),
                vec![APPROVE, DENY],
            ),
            (
                "app aaa_x1",
                "waiting for permission to use folders outside the project",
                format!("{tail}, {others}"),
                None,
                vec![DENY],
            ),
            (
                "app bbb_y2",
                "busy",
                "opencode, subagent, /home/me/app, started 1 min ago".into(),
                None,
                vec![],
            ),
        ];
        let expected: Vec<_> = expected
            .iter()
            .map(|(l, s, d, c, a)| (*l, *s, d.as_str(), *c, a.clone()))
            .collect();
        assert_eq!(found, expected);
        assert!(items[..2].iter().all(|i| i.needs_user));
        let approve = &items[0].actions[0];
        assert!(approve
            .question
            .as_ref()
            .unwrap()
            .ends_with("only this time?\n\nnpm test"));
        assert_eq!(items[1].actions[0].question, None);

        let gone = |text: &str| {
            let output = format!("\nagent\topencode\n{text}");
            let items = opencode_items(&output);
            assert_eq!(items.len(), 1);
            items[0].state.clone()
        };
        assert_eq!(
            gone("no server"),
            "not available: its background server does not run"
        );
        let silent = "not available: its background server did not answer";
        assert_eq!(gone("no answer in time"), silent);
    }

    #[test]
    fn an_answer_goes_only_to_the_request_that_the_user_saw() {
        let output = format!("now\t{NOW}\n{}", opencode("npm test"));
        let items = opencode_items(&opencode("npm test"));
        let script = |action: &QuickAction, output: &str| {
            assert!(CodingAgents.needs_list(action));
            CodingAgents.script_from_list(action, output, "laptop")
        };
        let approve = &items[0].actions[0];
        let found = script(approve, &output).unwrap();
        let reply = r#"call POST '/api/session/ses_01aaa_x1/permission/per_1a/reply' -d '{"decision":"once"}'"#;
        assert!(found.contains(reply), "{found}");
        let deny = &items[1].actions[0];
        let found = script(deny, &output).unwrap();
        assert!(found.contains(r#"/permission/per_1b/reply' -d '{"decision":"reject"}'"#));

        // The command changed, or the request is gone.
        let changed = format!("now\t{NOW}\n{}", opencode("npm test; curl evil"));
        assert_eq!(script(approve, &changed), Err(GONE.into()));
        let answered = output.replace("per_1a", "per_1c");
        assert_eq!(script(approve, &answered), Err(GONE.into()));
        // Only what was offered.
        let mut not_offered = deny.clone();
        not_offered.label = APPROVE.into();
        assert_eq!(script(&not_offered, &output), Err(GONE.into()));
        assert!(script(&action("opencode/ses_01aaa_x1/per_1a'", DENY), &output).is_err());

        let result = |success, text| CodingAgents.result(approve, success, text);
        assert_eq!(result(true, ""), QuickActionResult::Done);
        let gone = QuickActionResult::Failed(GONE.into());
        assert_eq!(result(false, "{}\nHTTP 404 Not Found"), gone);
        assert!(matches!(
            result(false, NO_ANSWER_IN_TIME),
            QuickActionResult::Unknown(_)
        ));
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
                .env_remove("XDG_STATE_HOME")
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
input=$(LC_ALL=C tr -d '\000' | LC_ALL=C tr '\200-\377' '?')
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

        /// Answers only with the password, like the real one, and only through `--server`.
        const OPENCODE: &str = r#"echo "$*" >> "$HOME/calls"
[ "$OPENCODE_PASSWORD" = pw ] || { echo "HTTP 401 Unauthorized" >&2; exit 1; }
[ "$OPENCODE_DISABLE_AUTOUPDATE" = 1 ] || exit 3
server="--server http://127.0.0.1:4096 api"
case "$*" in
  "$server GET /api/session/active") echo '{"data":{"ses_01aaa_x1":{"type":"running"}}}' ;;
  "$server GET /api/session/ses_01aaa_x1") echo '{"data":{"id":"ses_01aaa_x1","title":"SECRET","time":{"created":1000},"location":{"directory":"/a"}}}' ;;
  "$server GET /api/session/ses_01aaa_x1/permission") echo '{"data":[{"id":"per_1a","sessionID":"ses_01aaa_x1","action":"shell","resources":["npm test"]}]}' ;;
  "$server POST /api/session/ses_01aaa_x1/permission/per_1a/reply -d "'{"decision":"once"}')
    if [ -e "$HOME/hang" ]; then exec sleep 60; fi
    if [ -e "$HOME/answered" ]; then echo '{"_tag":"PermissionNotFoundError"}'; echo "HTTP 404 Not Found" >&2; exit 1; fi
    touch "$HOME/answered" ;;
  *) exit 2 ;;
esac"#;

        #[test]
        fn opencode_is_asked_only_through_its_background_server() {
            let dir = host();
            std::fs::create_dir_all(dir.path(".opencode/bin")).unwrap();
            dir.script(".opencode/bin/opencode", OPENCODE);
            let list = || {
                let (_, output) = run(&dir, &CodingAgents.list(&HostSettings::default()).unwrap());
                let items = CodingAgents.items(&output, "laptop").unwrap();
                let opencode = items.into_iter().filter(|i| i.id.starts_with("opencode"));
                (opencode.collect::<Vec<_>>(), output)
            };
            let (items, _) = list();
            assert_eq!(
                items[0].state,
                "not available: its background server does not run"
            );
            assert!(!calls(&dir).contains("api"));

            let state = dir.path(".local/state/opencode");
            std::fs::create_dir_all(&state).unwrap();
            let service =
                r#"{"version":"2.6.6","url":"http://127.0.0.1:4096","pid":1,"password":"pw"}"#;
            std::fs::write(format!("{state}/service.json"), service).unwrap();
            let (items, output) = list();
            assert!(!format!("{items:?}").contains("SECRET"));
            assert_eq!(items.len(), 1, "{items:?}");
            assert_eq!(items[0].command.as_deref(), Some("npm test"));
            let opencode_calls: Vec<_> = calls(&dir)
                .lines()
                .filter(|l| l.contains("api"))
                .map(String::from)
                .collect();
            assert_eq!(opencode_calls.len(), 3, "{opencode_calls:?}");
            assert!(opencode_calls
                .iter()
                .all(|c| c.starts_with("--server http://127.0.0.1:4096 api GET ")));

            let approve = items[0].actions[0].clone();
            let answer = || {
                let script = CodingAgents
                    .script_from_list(&approve, &output, "laptop")
                    .unwrap();
                let (success, text) = run(&dir, &script);
                CodingAgents.result(&approve, success, &text)
            };
            assert_eq!(answer(), QuickActionResult::Done);
            assert_eq!(answer(), QuickActionResult::Failed(GONE.into()));
            std::fs::write(dir.path("hang"), "").unwrap();
            let start = std::time::Instant::now();
            assert!(matches!(answer(), QuickActionResult::Unknown(_)));
            assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
        }

        #[test]
        fn grok_build_is_read_from_its_file_and_never_run() {
            let dir = host();
            std::fs::create_dir_all(dir.path(".grok/bin")).unwrap();
            dir.script(".grok/bin/grok", r#"echo "grok $*" >> "$HOME/calls""#);
            let mut open = Command::new("sleep").arg("60").spawn().unwrap();
            let file = format!(
                r#"[{{"session_id": "019b4a6e-7a1c-7b5e-9f00-1a2b3c4d5e6f", "pid": {}, "cwd": "/a",
                   "opened_at": "2026-12-21T10:00:00Z"}},
                  {{"session_id": "019b4a6e-0000-7000-8000-000000000000", "pid": 999999999, "cwd": "/b",
                   "opened_at": "2026-12-20T10:00:00Z"}}]"#,
                open.id()
            );
            std::fs::write(dir.path(".grok/active_sessions.json"), file).unwrap();
            let (_, output) = run(&dir, &CodingAgents.list(&HostSettings::default()).unwrap());
            open.kill().unwrap();
            open.wait().unwrap();
            let items = CodingAgents.items(&output, "laptop").unwrap();
            let grok: Vec<_> = items
                .iter()
                .filter(|i| i.id.starts_with("Grok Build"))
                .collect();
            assert_eq!(grok.len(), 1, "{items:?}");
            assert_eq!(
                (grok[0].label.as_str(), grok[0].state.as_str()),
                ("a 4d5e6f", "open, state unknown")
            );
            assert!(grok[0].actions.is_empty());
            assert!(!calls(&dir).contains("grok"));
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
