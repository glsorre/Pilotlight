//! Codex has live states only for the sessions of its shared server. `codex app-server proxy` connects
//! to that server and never starts it. It passes on bytes, and the server speaks WebSocket: so the
//! script writes the frames itself. Tested with Codex 0.179.0, which calls all this experimental.

use super::{CodingAgent, Session, WAITS_FOR_INPUT, WAITS_FOR_PERMISSION};
use serde::de::IgnoredAny;
use serde::Deserialize;

pub struct Codex;

/// The server loses frames that arrive together with the handshake, and the proxy ends with its input.
/// So there is a pause after each, and a second try with longer ones. Trying again is safe: it only
/// reads. A frame from a client needs a mask, and a mask of zeros leaves the text as it is.
const LIST: &str = r#"
socket="${CODEX_HOME:-$HOME/.codex}/app-server-control/app-server-control.sock"
byte() { printf "\\$(printf %03o "$1")"; }
frame() {
  byte 129
  if [ ${#1} -lt 126 ]; then byte $((128 + ${#1}))
  else byte 254; byte $((${#1} / 256)); byte $((${#1} % 256)); fi
  printf '\000\000\000\000%s' "$1"
}
# A proxy that hangs must not hide the other coding agents.
proxy() {
  { "$program" app-server proxy <&3 3<&- 2>/dev/null & } 3<&0
  proxy=$!
  { sleep 6; kill "$proxy"; } >/dev/null 2>&1 &
  limit=$!
  wait "$proxy"
  kill "$limit"
} 2>/dev/null
talk() {
  for pause in 0.3 2; do
    reply=$({
      printf '%s\r\n' 'GET / HTTP/1.1' 'Host: localhost' 'Upgrade: websocket' 'Connection: Upgrade' \
        'Sec-WebSocket-Key: cGlsb3RsaWdodC1jb2RleA==' 'Sec-WebSocket-Version: 13' ''
      sleep $pause
      frame '{"id":1,"method":"initialize","params":{"clientInfo":{"name":"pilotlight","title":null,"version":"0.1.0"},"capabilities":null}}'
      frame '{"method":"initialized"}'
      for message; do frame "$message"; done
      sleep $pause
    } 2>/dev/null | proxy | LC_ALL=C tr -d '\000')
    # One more than the messages: the answer to "initialize".
    answers=$(printf '%s' "$reply" | LC_ALL=C grep -aoE '[{]"id":[0-9]+,"result"' | wc -l)
    [ "$answers" -gt $# ] && break
  done
  printf '%s\n' "$reply"
}
if [ -S "$socket" ]; then
  talk '{"id":2,"method":"thread/loaded/list","params":{}}'
  ids=$(printf '%s' "$reply" | LC_ALL=C grep -aoE '[{]"id":2,"result":[{]"data":\[[^]]*' \
    | grep -oE '"[0-9a-f]+-[0-9a-f-]+"')
  set --
  for id in $ids; do
    set -- "$@" "{\"id\":$(($# + 3)),\"method\":\"thread/read\",\"params\":{\"threadId\":$id}}"
  done
  if [ $# -gt 0 ]; then talk "$@"; fi
else
  echo no server
fi"#;

/// One answer of the server. Only what is shown: Serde drops the rest, such as `preview`, which is the
/// first prompt. `name` is left out too, because it can come from the prompt.
#[derive(Deserialize)]
struct Answer {
    result: Option<Reply>,
}

#[derive(Deserialize)]
struct Reply {
    /// The ids of all sessions.
    data: Option<Vec<String>>,
    thread: Option<Thread>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Thread {
    id: String,
    cwd: String,
    /// Unix time in seconds.
    created_at: u64,
    parent_thread_id: Option<IgnoredAny>,
    status: Status,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    r#type: String,
    #[serde(default)]
    active_flags: Vec<String>,
}

impl CodingAgent for Codex {
    fn name(&self) -> &'static str {
        "Codex"
    }

    fn program(&self) -> &'static str {
        "codex"
    }

    fn list(&self) -> String {
        LIST.into()
    }

    fn sessions(&self, output: &str) -> Result<Vec<Session>, String> {
        if output.trim() == "no server" {
            return Err("not available: its shared server does not run".into());
        }
        let (mut ids, mut threads) = (None, Vec::new());
        for reply in replies(output) {
            ids = ids.or(reply.data);
            threads.extend(reply.thread);
        }
        let mut ids: Vec<String> = ids.ok_or("not available: its shared server did not answer")?;
        // They come in any order. An id starts with the time, so the rows keep their places.
        ids.sort();
        let session = |id: String| match threads.iter().find(|t| t.id == id) {
            Some(thread) => session(thread),
            None => Session {
                id,
                name: Some("session".into()),
                folder: String::new(),
                state: "state unknown".into(),
                kind: None,
                started: None,
                is_active: true,
                can_stop: false,
                requests: vec![],
            },
        };
        Ok(ids.into_iter().map(session).collect())
    }

    /// Not known yet whether the conversation would be kept.
    fn stop(&self, _: &str) -> Option<String> {
        None
    }
}

/// Between the answers are bytes of the frames, and messages that nobody asked for. Inside a text, the
/// quotes have a backslash, so a prompt cannot look like an answer.
fn replies(output: &str) -> Vec<Reply> {
    let (mut replies, mut rest) = (Vec::new(), output);
    while let Some(at) = rest.find("{\"id\":") {
        rest = &rest[at..];
        let mut answers = serde_json::Deserializer::from_str(rest).into_iter::<Answer>();
        let reply = answers.next().and_then(Result::ok).and_then(|a| a.result);
        // After an answer that cannot be read, look from its next character on.
        rest = &rest[answers.byte_offset().max(1)..];
        replies.extend(reply);
    }
    replies
}

fn session(thread: &Thread) -> Session {
    let waits_for = |flag: &str| thread.status.active_flags.iter().any(|f| f == flag);
    let state = match thread.status.r#type.as_str() {
        "active" if waits_for("waitingOnApproval") => WAITS_FOR_PERMISSION,
        "active" if waits_for("waitingOnUserInput") => WAITS_FOR_INPUT,
        "active" => "busy",
        "idle" => "idle",
        "systemError" => "failed",
        _ => "state unknown",
    };
    Session {
        id: thread.id.clone(),
        name: None,
        folder: thread.cwd.clone(),
        state: state.into(),
        kind: thread.parent_thread_id.is_some().then_some("subagent"),
        started: Some(thread.created_at),
        is_active: true,
        can_stop: false,
        requests: vec![],
    }
}
