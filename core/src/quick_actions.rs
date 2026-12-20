//! Quick actions: what the user can start on a host with VS Code closed, over SSH and never through
//! the host agent. The app shows them without knowing what they are about. To add an area, write a
//! plugin and add it to `PLUGINS`.

mod coding_agents;
mod containers;

use crate::settings::HostSettings;
use crate::ssh::{run_script, Script};
use crate::ssh_route::{active_ssh_route, SshRoute};
use crate::status::Path;
use std::time::Duration;

const READ_LIMIT: Duration = Duration::from_secs(30);
/// Long, because a container can have its own time to stop.
const RUN_LIMIT: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct QuickActionSection {
    /// For the user.
    pub title: String,
    pub content: QuickActionContent,
}

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum QuickActionContent {
    Items(Vec<QuickActionItem>),
    /// The reason, written for the user.
    Unavailable(String),
}

/// One thing on the host, such as a container.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct QuickActionItem {
    /// Different for each item of a section.
    pub id: String,
    /// For the user.
    pub label: String,
    /// Its state, for the user.
    pub detail: String,
    /// It runs now. The app shows the others after it, and less prominently.
    pub is_active: bool,
    pub actions: Vec<QuickAction>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct QuickAction {
    /// Title of the plugin it belongs to.
    pub section: String,
    /// `id` of its item.
    pub item: String,
    /// For the user, and unique for each item.
    pub label: String,
    /// Names the item, for the title of a result.
    pub title: String,
    /// Ask this first. None = do not ask.
    pub question: Option<String>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum QuickActionResult {
    Done,
    /// What the user asked to see.
    Text(String),
    /// The reason, written for the user.
    Failed(String),
    /// It may have run or not. Read the real state, and never run it again without the user.
    Unknown(String),
}

/// One area of quick actions. Its scripts are for `sh`. They come from the code: what a host reported
/// is checked before it goes into a script.
trait Plugin: Sync {
    /// For the user.
    fn title(&self) -> &'static str;
    /// Only reads, and starts nothing.
    fn list(&self) -> String;
    /// Reads the output of `list`. The error is the reason why there is nothing, for the user.
    /// `host`: its name, for the questions.
    fn items(&self, output: &str, host: &str) -> Result<Vec<QuickActionItem>, String>;
    /// The script of one action. Err = it is not on the list.
    fn script(&self, action: &QuickAction) -> Result<String, String>;
    /// What its output means.
    fn result(&self, action: &QuickAction, success: bool, output: &str) -> QuickActionResult;
}

/// In the order in which the app shows them.
const PLUGINS: &[&dyn Plugin] = &[&containers::Containers, &coding_agents::CodingAgents];

// For the user.
const NOT_FOUND: &str = "not found on this host";
const ACCOUNT: &str = "this SSH account";

/// `sh` that defines `find_program`, for these programs only. The user's login shell knows the PATH. It
/// can be any shell, so it gets only simple commands, and only the paths count in what it prints.
fn find_program(programs: &[&str]) -> String {
    let commands: Vec<_> = programs.iter().map(|p| format!("command -v {p}")).collect();
    let commands = commands.join("; ");
    format!(
        r#"
from_shell=$("${{SHELL:-/bin/sh}}" -l -c '{commands}' 2>/dev/null)

find_program() {{
  path=$(printf '%s\n' "$from_shell" | grep "^/.*/$1\$" | head -n 1)
  if [ -x "$path" ]; then printf '%s\n' "$path"; return 0; fi
  for folder in /usr/local/bin /usr/bin /bin /usr/local/sbin /usr/sbin /sbin /opt/homebrew/bin \
    "$HOME/.local/bin" "$HOME/bin" "$HOME/.local/share/mise/shims" \
    /Applications/OrbStack.app/Contents/MacOS/xbin \
    /Applications/Docker.app/Contents/Resources/bin; do
    if [ -x "$folder/$1" ]; then printf '%s\n' "$folder/$1"; return 0; fi
  done
  return 1
}}
"#
    )
}

/// The SSH route for quick actions now. `path` as in `active_ssh_route`. None = they are unavailable:
/// the host does not answer, or that is not known yet. An override does not change that.
#[uniffi::export]
pub fn quick_action_route(host: HostSettings, path: Option<Path>) -> Option<SshRoute> {
    match path? {
        Path::Unreachable | Path::Asleep { .. } => None,
        _ => active_ssh_route(host, path),
    }
}

/// What the user can do on the host now. Takes some seconds. Only for when the user looks.
#[uniffi::export]
pub fn read_quick_actions(
    ssh_folder: String,
    host: HostSettings,
    route: SshRoute,
) -> Vec<QuickActionSection> {
    let read = |plugin: &dyn Plugin| {
        let items = match run_script(&ssh_folder, &host, route, &plugin.list(), READ_LIMIT) {
            Script::Finished { output, .. } => plugin.items(&output, &host.name),
            Script::NotStarted(e) | Script::Lost(e) => Err(e),
        };
        QuickActionSection {
            title: plugin.title().into(),
            content: match items {
                Ok(items) => QuickActionContent::Items(items),
                Err(e) => QuickActionContent::Unavailable(e),
            },
        }
    };
    // At the same time, each over its own connection: none waits for a slow one.
    std::thread::scope(|scope| {
        let reads: Vec<_> = PLUGINS
            .iter()
            .map(|plugin| scope.spawn(|| read(*plugin)))
            .collect();
        reads.into_iter().map(|r| r.join().unwrap()).collect()
    })
}

/// Runs the action once, after the user answered its question. Read the actions again afterwards,
/// whatever the result.
#[uniffi::export]
pub fn run_quick_action(
    ssh_folder: String,
    host: HostSettings,
    route: SshRoute,
    action: QuickAction,
) -> QuickActionResult {
    let plugin = PLUGINS.iter().find(|p| p.title() == action.section);
    let script = plugin
        .ok_or_else(|| format!("{:?} is not a quick action.", action.section))
        .and_then(|plugin| Ok((plugin, plugin.script(&action)?)));
    let (plugin, script) = match script {
        Ok(found) => found,
        Err(e) => return QuickActionResult::Failed(e),
    };
    let ended = run_script(&ssh_folder, &host, route, &script, RUN_LIMIT);
    result_of(*plugin, &action, ended)
}

fn result_of(plugin: &dyn Plugin, action: &QuickAction, ended: Script) -> QuickActionResult {
    match ended {
        Script::Finished { success, output } => plugin.result(action, success, &output),
        Script::NotStarted(e) => QuickActionResult::Failed(e),
        Script::Lost(e) => QuickActionResult::Unknown(format!("Result unknown. {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_lost_connection_leaves_the_result_unknown() {
        let action = QuickAction {
            section: "Containers".into(),
            item: "Docker/0123456789ab".into(),
            label: "Stop".into(),
            title: "db".into(),
            question: None,
        };
        let result = |ended| result_of(&containers::Containers, &action, ended);
        let finished = Script::Finished {
            success: true,
            output: String::new(),
        };
        assert_eq!(result(finished), QuickActionResult::Done);
        let refused = result(Script::NotStarted("no login".into()));
        assert_eq!(refused, QuickActionResult::Failed("no login".into()));
        let lost = result(Script::Lost("Gone.".into()));
        let text = "Result unknown. Gone.";
        assert_eq!(lost, QuickActionResult::Unknown(text.into()));
    }

    #[test]
    fn a_host_that_does_not_answer_has_no_quick_actions() {
        for over in [None, Some(SshRoute::Outside)] {
            let host = HostSettings {
                outside_address: Some("home.example.com:22".into()),
                ssh_route: over,
                ..Default::default()
            };
            let route = |path| quick_action_route(host.clone(), path);
            let since = std::time::SystemTime::UNIX_EPOCH;
            for path in [None, Some(Path::Unreachable), Some(Path::Asleep { since })] {
                assert_eq!(route(path), None, "{over:?} {path:?}");
            }
            assert_eq!(route(Some(Path::Lan)), over.or(Some(SshRoute::Mesh)));
        }
    }
}
