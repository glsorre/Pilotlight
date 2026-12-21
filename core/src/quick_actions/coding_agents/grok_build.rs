//! Grok Build lists its open sessions in `active_sessions.json`, in its own folder, and keeps nothing
//! of their state outside its process. Its command-line program is never run: it would ask xAI's
//! servers and send telemetry. Written from the source of Grok Build, not yet tested with a real one.

use super::{CodingAgent, Session};
use serde::Deserialize;

pub struct GrokBuild;

/// Grok writes the file whole, with a rename, so it needs no lock. A session that crashed stays in it
/// until the next one starts, so only those whose process runs count.
const LIST: &str = r#"
file="${GROK_HOME:-$HOME/.grok}/active_sessions.json"
if [ -r "$file" ]; then
  for pid in $(grep -oE '"pid" *: *[0-9]+' "$file" | grep -oE '[0-9]+$'); do
    if kill -0 "$pid" 2>/dev/null; then printf 'runs\t%s\n' "$pid"; fi
  done
  echo sessions
  cat "$file"
fi"#;

#[derive(Deserialize)]
struct Open {
    session_id: String,
    pid: u32,
    cwd: String,
    /// RFC 3339, in UTC.
    opened_at: String,
}

impl CodingAgent for GrokBuild {
    fn name(&self) -> &'static str {
        "Grok Build"
    }

    fn program(&self) -> &'static str {
        "grok"
    }

    /// The installer links `grok` to a file named after the system in this folder.
    fn folder(&self) -> Option<&'static str> {
        Some("/.grok/downloads/")
    }

    /// Built from its source.
    fn other_names(&self) -> &'static [&'static str] {
        &["xai-grok-pager"]
    }

    fn list(&self) -> String {
        LIST.into()
    }

    fn sessions(&self, output: &str) -> Result<Vec<Session>, String> {
        let Some((head, file)) = output.split_once("sessions\n") else {
            return Ok(vec![]);
        };
        let runs: Vec<u32> = head
            .lines()
            .filter_map(|l| l.strip_prefix("runs\t")?.parse().ok())
            .collect();
        let open: Vec<Open> = match file.trim() {
            "" => vec![],
            file => serde_json::from_str(file)
                .map_err(|_| "not available: this version keeps its sessions differently")?,
        };
        let open = open.into_iter().filter(|o| runs.contains(&o.pid));
        Ok(open.map(session).collect())
    }

    fn stop(&self, _: &str) -> Option<String> {
        None
    }
}

fn session(open: Open) -> Session {
    let last = open
        .cwd
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default();
    let count = open.session_id.chars().count();
    let short: String = open
        .session_id
        .chars()
        .skip(count.saturating_sub(6))
        .collect();
    Session {
        name: Some(format!("{last} {short}")),
        state: "open, state unknown".into(),
        kind: None,
        started: unix_time(&open.opened_at),
        is_active: true,
        can_stop: false,
        requests: vec![],
        id: open.session_id,
        folder: open.cwd,
    }
}

/// "2026-12-21T10:00:00.123Z" or "…+00:00", in seconds. Only UTC, as Grok writes it.
fn unix_time(text: &str) -> Option<u64> {
    let (date, time) = text.split_once('T')?;
    let is_utc = time.ends_with('Z') || time.ends_with("+00:00");
    let number = |s: Option<&str>| s?.parse::<u64>().ok();
    let mut d = date.split('-');
    let (year, month, day) = (number(d.next())?, number(d.next())?, number(d.next())?);
    let mut t = time.get(..8)?.split(':');
    let (hour, minute, second) = (number(t.next())?, number(t.next())?, number(t.next())?);
    if !is_utc || year < 1970 || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Days since 1970 of a date in the Gregorian calendar, with the year starting in March.
    let (y, m) = if month <= 2 {
        (year - 1, month + 9)
    } else {
        (year, month - 3)
    };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + day - 1 - 719_468;
    Some(days * 86_400 + hour * 3600 + minute * 60 + second)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_time_of_a_session() {
        assert_eq!(unix_time("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            unix_time("2026-12-21T10:00:00.123456Z"),
            Some(1_797_847_200)
        );
        assert_eq!(unix_time("2024-02-29T23:59:59+00:00"), Some(1_709_251_199));
        assert_eq!(unix_time("2026-12-21T10:00:00+01:00"), None);
        assert_eq!(unix_time("yesterday"), None);
    }

    #[test]
    fn shows_only_sessions_whose_process_runs() {
        let file = r#"[
  {"session_id": "019b4a6e-7a1c-7b5e-9f00-1a2b3c4d5e6f", "pid": 41, "cwd": "/home/me/app",
   "opened_at": "2026-12-21T10:00:00Z"},
  {"session_id": "019b4a6e-0000-7000-8000-000000000000", "pid": 42, "cwd": "/home/me/old",
   "opened_at": "2026-12-20T10:00:00Z"}
]"#;
        let output = format!("runs\t41\nsessions\n{file}\n");
        let sessions = GrokBuild.sessions(&output).unwrap();
        let found: Vec<_> = sessions.iter().map(|s| s.name.clone().unwrap()).collect();
        assert_eq!(found, ["app 4d5e6f"]);
        assert_eq!(sessions[0].started, Some(1_797_847_200));
        assert!(GrokBuild.sessions("").unwrap().is_empty());
        assert!(GrokBuild.sessions("sessions\n{\"other\":1}").is_err());
    }
}
