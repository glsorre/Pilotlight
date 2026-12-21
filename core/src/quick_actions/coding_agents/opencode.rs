//! opencode keeps the state of its sessions in its background server, `opencode serve --service`, which
//! writes its address and password to `service.json`. `opencode api --server` asks that server and never
//! starts one, unlike its other commands. A server that the user started another way cannot be found.
//! Tested with the source of opencode 2.6.6, not yet with a real one.

use super::{CodingAgent, Request, Session};
use serde::de::IgnoredAny;
use serde::Deserialize;

pub struct Opencode;

/// Defines `call`, which asks the background server and gives it 8 s, and sets `url` and `password`.
/// Each `call` prints the reply. If it fails, it prints the error on stderr, and "no answer in time" if
/// it took too long. The password goes only to opencode itself, in its environment.
const SERVER: &str = r#"
service="${XDG_STATE_HOME:-$HOME/.local/state}/opencode/service.json"
url=$(sed -n 's/.*"url" *: *"\([^"\\]*\)".*/\1/p' "$service" 2>/dev/null | head -n 1)
password=$(sed -n 's/.*"password" *: *"\([^"\\]*\)".*/\1/p' "$service" 2>/dev/null | head -n 1)
case "$url" in http://* | https://*) ;; *) url= ;; esac
call() {
  OPENCODE_PASSWORD="$password" OPENCODE_DISABLE_AUTOUPDATE=1 OPENCODE_DISABLE_MODELS_FETCH=1 \
    "$program" --server "$url" api "$@" </dev/null &
  call=$!
  { sleep 8; kill "$call"; } >/dev/null 2>&1 &
  limit=$!
  wait "$call"
  status=$?
  kill "$limit" 2>/dev/null
  if [ "$status" -eq 143 ]; then echo "no answer in time"; fi
  return "$status"
}"#;

/// The sessions that run now, and what each waits for.
const LIST: &str = r#"
if [ -z "$url" ] || [ -z "$password" ]; then
  echo "no server"
elif ! active=$(call GET /api/session/active 2>/dev/null); then
  echo "no answer"
else
  echo active
  printf '%s\n' "$active"
  for id in $(printf '%s' "$active" | grep -oE '"ses_[A-Za-z0-9_]+"' | tr -d '"'); do
    printf 'session\t%s\n' "$id"
    call GET "/api/session/$id" 2>/dev/null
    printf 'requests\t%s\n' "$id"
    call GET "/api/session/$id/permission" 2>/dev/null
  done
fi"#;

const NO_SERVER: &str = "its background server does not run";

/// Only what is shown. Serde drops the rest, such as `title`, which the model makes from the prompt.
#[derive(Deserialize)]
struct Data<T> {
    data: T,
}

#[derive(Deserialize)]
struct Active(std::collections::BTreeMap<String, IgnoredAny>);

#[derive(Deserialize)]
struct Info {
    id: String,
    #[serde(rename = "parentID")]
    parent_id: Option<IgnoredAny>,
    time: Time,
    location: Location,
}

#[derive(Deserialize)]
struct Time {
    /// Unix time in milliseconds.
    created: f64,
}

#[derive(Deserialize)]
struct Location {
    directory: String,
}

/// A permission request. `metadata` and `message` are dropped: they can hold a diff.
#[derive(Deserialize)]
struct Asked {
    id: String,
    action: String,
    resources: Vec<String>,
    source: Option<Source>,
}

#[derive(Deserialize)]
struct Source {
    /// The step of the agent that asked.
    #[serde(rename = "messageID")]
    message_id: String,
}

impl CodingAgent for Opencode {
    fn name(&self) -> &'static str {
        "opencode"
    }

    fn program(&self) -> &'static str {
        "opencode"
    }

    /// An npm install runs this one.
    fn other_names(&self) -> &'static [&'static str] {
        &["opencode.exe"]
    }

    fn list(&self) -> String {
        format!("{SERVER}{LIST}")
    }

    fn sessions(&self, output: &str) -> Result<Vec<Session>, String> {
        match output.trim() {
            "no server" => return Err(format!("not available: {NO_SERVER}")),
            "no answer" | "no answer in time" => {
                return Err("not available: its background server did not answer".into())
            }
            _ => {}
        }
        let parts = parts(output);
        let active = parts.iter().find(|(head, _)| *head == "active");
        let active = active.and_then(|(_, body)| serde_json::from_str::<Data<Active>>(body).ok());
        let active = active.ok_or("not available: its background server did not answer")?;
        let mut sessions = Vec::new();
        for id in active.data.0.keys() {
            let body = |head: String| parts.iter().find(|(h, _)| *h == head).map(|p| p.1.as_str());
            let info = body(format!("session\t{id}"));
            let info = info.and_then(|b| serde_json::from_str::<Data<Info>>(b).ok());
            // It ended in between.
            let Some(Data { data: info }) = info else {
                continue;
            };
            let asked = body(format!("requests\t{id}"));
            let asked = asked.and_then(|b| serde_json::from_str::<Data<Vec<Asked>>>(b).ok());
            sessions.push(session(info, asked.map(|a| a.data)));
        }
        Ok(sessions)
    }

    fn stop(&self, _: &str) -> Option<String> {
        None
    }

    fn answer(&self, session: &str, request: &str, approve: bool) -> Option<String> {
        let decision = if approve { "once" } else { "reject" };
        Some(format!(
            r#"{SERVER}
if [ -z "$url" ] || [ -z "$password" ]; then echo 'opencode: {NO_SERVER}.'; return 1; fi
call POST '/api/session/{session}/permission/{request}/reply' -d '{{"decision":"{decision}"}}' 2>&1"#
        ))
    }
}

/// The output after each marker line.
fn parts(output: &str) -> Vec<(String, String)> {
    let mut parts: Vec<(String, String)> = Vec::new();
    for line in output.lines() {
        let is_head =
            line == "active" || line.starts_with("session\t") || line.starts_with("requests\t");
        match parts.last_mut() {
            _ if is_head => parts.push((line.into(), String::new())),
            Some((_, body)) => body.push_str(line),
            None => {}
        }
    }
    parts
}

/// `asked`: None = unknown.
fn session(info: Info, asked: Option<Vec<Asked>>) -> Session {
    let state = match &asked {
        None => "state unknown",
        Some(a) if a.is_empty() => "busy",
        Some(_) => super::WAITS_FOR_PERMISSION,
    };
    let asked = asked.unwrap_or_default();
    let folder = info.location.directory;
    let last = folder
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default();
    let count = info.id.chars().count();
    let short: String = info.id.chars().skip(count.saturating_sub(6)).collect();
    let requests = asked.iter().map(|a| Request {
        id: a.id.clone(),
        kind: kind(&a.action),
        what: match a.action.as_str() {
            "shell" | "edit" if !a.resources.is_empty() => Some(a.resources.clone()),
            _ => None,
        },
        denies_others: step(a).is_some()
            && asked.iter().any(|b| b.id != a.id && step(b) == step(a)),
    });
    Session {
        name: Some(format!("{last} {short}")),
        state: state.into(),
        kind: info.parent_id.is_some().then_some("subagent"),
        started: Some((info.time.created / 1000.0) as u64),
        is_active: true,
        can_stop: false,
        requests: requests.collect(),
        id: info.id,
        folder,
    }
}

/// For the user. Other kinds keep their own name, and can only be denied.
fn kind(action: &str) -> String {
    match action {
        "shell" => "run a command".into(),
        "edit" => "edit files".into(),
        "external_directory" => "use folders outside the project".into(),
        "webfetch" => "fetch a web page".into(),
        _ => format!("permission {:?}", super::plain(action)),
    }
}

/// The step of the agent that asked.
fn step(asked: &Asked) -> Option<&str> {
    asked.source.as_ref().map(|s| s.message_id.as_str())
}
