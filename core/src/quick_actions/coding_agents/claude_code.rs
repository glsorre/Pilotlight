//! Claude Code lists its own sessions with `claude agents --json`, and starts nothing for that.

use super::{CodingAgent, Session, WAITS_FOR_INPUT, WAITS_FOR_PERMISSION};
use serde::Deserialize;

pub struct ClaudeCode;

/// Looks for no update and sends no telemetry because of Pilotlight.
const QUIET: &str = "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1";

/// Only what is shown. Serde drops the rest.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Listed {
    cwd: String,
    kind: String,
    /// Unix time in milliseconds.
    started_at: u64,
    /// Only background sessions have one.
    id: Option<String>,
    session_id: Option<String>,
    name: Option<String>,
    pid: Option<u32>,
    /// Only while its process runs.
    status: Option<String>,
    waiting_for: Option<String>,
    /// Only for background sessions.
    state: Option<String>,
}

impl CodingAgent for ClaudeCode {
    fn name(&self) -> &'static str {
        "Claude Code"
    }

    fn program(&self) -> &'static str {
        "claude"
    }

    fn folder(&self) -> Option<&'static str> {
        Some("/claude/versions/")
    }

    fn list(&self) -> String {
        format!("{QUIET} \"$program\" agents --json 2>/dev/null\nprintf '\\nend\\t%s\\n' \"$?\"")
    }

    fn sessions(&self, output: &str) -> Result<Vec<Session>, String> {
        let text = output.trim_end().strip_suffix("end\t0");
        let listed: Option<Vec<Listed>> = text.and_then(|t| serde_json::from_str(t).ok());
        let listed = listed.ok_or("not available: this version did not list its sessions")?;
        Ok(listed.into_iter().map(session).collect())
    }

    fn stop(&self, id: &str) -> Option<String> {
        Some(format!("{QUIET} \"$program\" stop '{id}' 2>&1"))
    }
}

fn session(listed: Listed) -> Session {
    let is_background = listed.kind == "background";
    let has_ended = matches!(listed.state.as_deref(), Some("done" | "failed" | "stopped"));
    let pid = listed.pid.map(|pid| pid.to_string());
    Session {
        state: state(&listed).into(),
        is_active: listed.status.is_some(),
        can_stop: is_background && listed.id.is_some() && !has_ended,
        requests: vec![],
        kind: is_background.then_some("background"),
        name: name(&listed, is_background),
        id: listed.id.or(listed.session_id).or(pid).unwrap_or_default(),
        folder: listed.cwd,
        started: Some(listed.started_at / 1000),
    }
}

/// The name of a background session can be its whole prompt: Claude Code uses that if it has no name, and
/// does not say so. So those show their folder and their id, the same one as in `claude stop`.
fn name(listed: &Listed, is_background: bool) -> Option<String> {
    if !is_background {
        return listed.name.clone();
    }
    let folder = listed.cwd.rsplit('/').find(|part| !part.is_empty());
    let id = listed.id.as_deref();
    let parts: Vec<_> = folder.into_iter().chain(id).collect();
    Some(parts.join(" "))
}

/// Only known words, so that nothing else can appear.
fn state(listed: &Listed) -> &'static str {
    match (listed.status.as_deref(), listed.waiting_for.as_deref()) {
        (Some("busy"), _) => "busy",
        (Some("idle"), _) => "idle",
        (Some("waiting"), Some("permission prompt")) => WAITS_FOR_PERMISSION,
        (Some("waiting"), Some("input needed")) => WAITS_FOR_INPUT,
        (Some("waiting"), Some("sandbox request")) => "waiting for a sandbox request",
        (Some("waiting"), Some("worker request")) => "waiting for a worker request",
        (Some("waiting"), Some("dialog open")) => "waiting, a dialog is open",
        (Some("waiting"), Some("goal proposal")) => "waiting for an answer to a goal proposal",
        (Some("waiting"), _) => "waiting",
        _ => match listed.state.as_deref() {
            Some("working") => "working",
            Some("blocked") => "blocked",
            Some("done") => "done",
            Some("failed") => "failed",
            Some("stopped") => "stopped",
            _ => "state unknown",
        },
    }
}
