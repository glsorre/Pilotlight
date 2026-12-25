//! Quick actions: what the user can start on a host with VS Code closed, over SSH and never through
//! the host agent. The app shows them without knowing what they are about. To add an area, write a
//! plugin and add it to `PLUGINS`.

mod coding_agents;
mod containers;
mod dev_servers;
mod notebooks;
mod open;
pub(crate) mod project_folders;
mod projects;
mod tasks;

use crate::settings::HostSettings;
use crate::ssh::{run_script, Script};
use crate::ssh_route::{active_ssh_route, SshRoute};
use crate::status::Path;
use crate::CoreError;
pub use open::{AppChoice, Opening};
pub use projects::{ItemFolders, Project};
use serde::{Deserialize, Serialize};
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
    /// What a pin remembers of it, if not `id`: the same when the item is made again, such as a
    /// recreated container. Different for each item of a section. The actions still use `id`.
    pub pin_key: Option<String>,
    /// For the user.
    pub label: String,
    /// For the user, such as "waiting for permission".
    pub state: String,
    pub tone: QuickActionTone,
    /// What else helps to recognize it, for the user. Can be empty.
    pub detail: String,
    /// What it runs, exactly. The app shows it like code.
    pub command: Option<String>,
    /// For the user: items with the same one belong together. The app can fold them.
    pub group: Option<String>,
    /// For the user: where it runs, if that is not the host itself, such as "dev container web".
    /// Items of one group have the same one.
    pub place: Option<String>,
    /// `id` of the item of the same section that it runs inside, such as the container around a container.
    /// The app shows it right below that one.
    pub inside_of: Option<String>,
    /// From which `read_quick_actions` finds `project`.
    pub folders: ItemFolders,
    /// None = it belongs to none, or that is not known.
    pub project: Option<Project>,
    /// It runs now. The app shows the others after it, and less prominently.
    pub is_active: bool,
    pub actions: Vec<QuickAction>,
}

/// How the app marks the state of an item.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Enum)]
pub enum QuickActionTone {
    /// It waits for something, most likely for the user.
    Waiting,
    /// It works now.
    Working,
    Failed,
    /// Nothing to look at.
    Quiet,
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
    /// What it runs, exactly, if a project defines that. Show it with the question.
    pub command: Option<String>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum QuickActionResult {
    Done,
    /// It runs on by itself. `read_task_ends` tells when it ends.
    Started,
    /// What the user asked to see.
    Text(String),
    /// The reason, written for the user.
    Failed(String),
    /// It may have run or not. Read the real state, and never run it again without the user.
    Unknown(String),
}

/// An item that the user pinned to the menu-bar panel, with all its actions. Kept in the host's
/// settings.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, uniffi::Record)]
pub struct PinnedItem {
    /// Title of the plugin it belongs to.
    pub section: String,
    /// What the plugin remembers of its item, from `pin_of`. Mostly its `id`.
    pub item: String,
    /// `label` of its item when it was pinned: the panel shows it while the item is not there.
    pub label: String,
}

/// One row of the menu-bar panel, and of the overview in the main window.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PanelItem {
    /// What would pin it, or unpin it.
    pub pin: PinnedItem,
    pub is_pinned: bool,
    /// It waits for the user, or the user waits for it. These come first.
    pub matters_now: bool,
    pub content: PanelContent,
}

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
// UniFFI has no Box, and there are only a few rows.
#[allow(clippy::large_enum_variant)]
pub enum PanelContent {
    Item(QuickActionItem),
    /// A pinned item that is not there now. The reason, written for the user.
    Missing(String),
}

/// One area of quick actions. Its scripts are for `sh`. They come from the code: what a host reported
/// is checked before it goes into a script.
trait Plugin: Sync {
    /// For the user.
    fn title(&self) -> &'static str;
    /// Only reads, and starts nothing. Err = there is nothing to ask the host, with the reason.
    fn list(&self, host: &HostSettings) -> Result<String, String>;
    /// A second script, run right after `list` if its output found something to look into, such as
    /// dev containers. Its output follows that of `list`, and `items` reads both. Only reads.
    fn list_inside(&self, _: &str) -> Option<String> {
        None
    }
    /// True = `items` can read the output of `list` alone, and says what is missing. So the list stays if
    /// the second script fails.
    fn shows_without_inside(&self) -> bool {
        false
    }
    /// Reads the output of `list`. The error is the reason why there is nothing, for the user.
    /// `host`: its name, for the questions.
    fn items(&self, output: &str, host: &str) -> Result<Vec<QuickActionItem>, String>;
    /// The script of one action. Err = it is not on the list.
    fn script(&self, action: &QuickAction) -> Result<String, String>;
    /// True = the script depends on what the host reports. Then the list is read again right before, and
    /// `script_from_list` makes the script.
    fn needs_list(&self, _: &QuickAction) -> bool {
        false
    }
    /// Like `script`. Err also if the action is no longer on this list exactly as the user saw it.
    fn script_from_list(&self, _: &QuickAction, _: &str, _: &str) -> Result<String, String> {
        Err("This is not a quick action.".into())
    }
    /// What its output means.
    fn result(&self, action: &QuickAction, success: bool, output: &str) -> QuickActionResult;
    /// It opens something on the Mac, with `open`, and runs no script.
    fn opens(&self, _: &QuickAction) -> bool {
        false
    }
    /// What `action` opens, from the output of `list` right before. `ssh`: Pilotlight's own SSH folder,
    /// the host and the route. Err also if the action is no longer on the list.
    fn open(
        &self,
        _: &QuickAction,
        _: &str,
        _: (&str, &HostSettings, SshRoute),
    ) -> Result<Opening, String> {
        Err("This is not a quick action.".into())
    }
    /// The menu-bar panel shows it without a pin: it waits for the user, or it runs and the user waits
    /// for it, such as a build.
    fn matters_now(&self, _: &QuickActionItem) -> bool {
        false
    }
}

/// In the order in which the app shows them.
const PLUGINS: &[&dyn Plugin] = &[
    &containers::Containers,
    &coding_agents::CodingAgents,
    &tasks::Tasks,
    &dev_servers::DevServers,
    &notebooks::Notebooks,
];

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
    "$HOME/.local/bin" "$HOME/bin" "$HOME/.local/share/mise/shims" "$HOME/.opencode/bin" \
    "$HOME/.grok/bin" \
    /Applications/OrbStack.app/Contents/MacOS/xbin \
    /Applications/Docker.app/Contents/Resources/bin; do
    if [ -x "$folder/$1" ]; then printf '%s\n' "$folder/$1"; return 0; fi
  done
  return 1
}}
"#
    )
}

/// One word for `sh`, whatever it contains.
pub(crate) fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// Without colours and other codes for a terminal.
fn plain_text(text: &str) -> String {
    let mut plain = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            // "ESC [ 3 1 m": ends with the first letter or sign from '@' on.
            '\x1b' => {
                if chars.next() == Some('[') {
                    chars.by_ref().find(|c| ('@'..='~').contains(c));
                }
            }
            '\n' | '\t' => plain.push(c),
            c if c.is_control() => {}
            c => plain.push(c),
        }
    }
    plain.trim_end().into()
}

/// The SSH route for quick actions now, and for reading a host without a host agent. `path` as in `active_ssh_route`. None = they are unavailable:
/// the host does not answer, or that is not known yet. An override does not change that.
#[uniffi::export]
pub fn quick_action_route(host: HostSettings, path: Option<Path>) -> Option<SshRoute> {
    match path? {
        Path::Unreachable | Path::Asleep { .. } => None,
        _ => active_ssh_route(host, path),
    }
}

/// What pins `item` of the section with this title.
#[uniffi::export]
pub fn pin_of(section: String, item: QuickActionItem) -> PinnedItem {
    PinnedItem {
        item: item.pin_key.unwrap_or(item.id),
        label: item.label,
        section,
    }
}

impl PinnedItem {
    fn is_same(&self, other: &PinnedItem) -> bool {
        self.section == other.section && self.item == other.item
    }
}

/// What the menu-bar panel shows of `sections`: first what matters now, then the pins in their
/// order. The overview in the main window shows the same, its other tabs show everything.
#[uniffi::export]
pub fn panel_quick_actions(
    sections: Vec<QuickActionSection>,
    pinned: Vec<PinnedItem>,
) -> Vec<PanelItem> {
    // Each item with its pin.
    let mut all = Vec::new();
    for section in &sections {
        if let QuickActionContent::Items(items) = &section.content {
            let pins = items
                .iter()
                .map(|i| (pin_of(section.title.clone(), i.clone()), i));
            all.extend(pins);
        }
    }
    let matters_now = |(pin, item): &(PinnedItem, &QuickActionItem)| {
        let plugin = PLUGINS.iter().find(|p| p.title() == pin.section);
        plugin.is_some_and(|p| p.matters_now(item))
    };
    let mut rows: Vec<_> = all
        .iter()
        .filter(|found| matters_now(found))
        .map(|(pin, item)| PanelItem {
            is_pinned: pinned.iter().any(|p| p.is_same(pin)),
            pin: pin.clone(),
            matters_now: true,
            content: PanelContent::Item((*item).clone()),
        })
        .collect();
    for pin in pinned {
        if rows.iter().any(|r| r.pin.is_same(&pin)) {
            continue;
        }
        // Several can share a pin, such as an old and a new dev container of one folder: the one that
        // runs, else the first.
        let mut same = all.iter().filter(|(p, _)| p.is_same(&pin));
        let found = same
            .clone()
            .find(|(_, i)| i.is_active)
            .or_else(|| same.next());
        let section = sections.iter().find(|s| s.title == pin.section);
        let content = match (found, section.map(|s| &s.content)) {
            (Some((_, item)), _) => PanelContent::Item((*item).clone()),
            (None, Some(QuickActionContent::Unavailable(why))) => {
                PanelContent::Missing(format!("Not available: {why}"))
            }
            (None, _) => PanelContent::Missing("Not on the host now".into()),
        };
        rows.push(PanelItem {
            pin,
            is_pinned: true,
            matters_now: false,
            content,
        });
    }
    rows
}

/// At most this many under "Last used" in the overview.
const RECENT_LIMIT: usize = 3;

/// The items whose actions the user used last, newest first in `recent`, for the overview in the main
/// window. Without those that `shown` has already, such as the pins and what matters now, and without
/// those that are gone: an item gone is not worth a row here.
#[uniffi::export]
pub fn recent_quick_actions(
    sections: Vec<QuickActionSection>,
    recent: Vec<PinnedItem>,
    shown: Vec<PinnedItem>,
) -> Vec<PanelItem> {
    let mut rows: Vec<PanelItem> = Vec::new();
    for pin in recent {
        if rows.len() == RECENT_LIMIT {
            break;
        }
        if shown
            .iter()
            .chain(rows.iter().map(|r| &r.pin))
            .any(|p| p.is_same(&pin))
        {
            continue;
        }
        let Some(QuickActionContent::Items(items)) = sections
            .iter()
            .find(|s| s.title == pin.section)
            .map(|s| &s.content)
        else {
            continue;
        };
        let same = || {
            items
                .iter()
                .filter(|i| pin_of(pin.section.clone(), (*i).clone()).is_same(&pin))
        };
        let Some(item) = same().find(|i| i.is_active).or_else(|| same().next()) else {
            continue;
        };
        rows.push(PanelItem {
            pin: pin_of(pin.section.clone(), item.clone()),
            is_pinned: false,
            matters_now: false,
            content: PanelContent::Item(item.clone()),
        });
    }
    rows
}

fn read_list(
    plugin: &dyn Plugin,
    ssh_folder: &str,
    host: &HostSettings,
    route: SshRoute,
) -> Result<String, String> {
    let read = |script: &str| match run_script(ssh_folder, host, route, script, READ_LIMIT) {
        Script::Finished { output, .. } => Ok(output),
        Script::NotStarted(e) | Script::Lost(e) => Err(e),
    };
    let output = read(&plugin.list(host)?)?;
    match plugin.list_inside(&output) {
        None => Ok(output),
        Some(script) => match read(&script) {
            Ok(inside) => Ok(format!("{output}\n{inside}")),
            Err(_) if plugin.shows_without_inside() => Ok(output),
            Err(e) => Err(e),
        },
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
        let items = read_list(plugin, &ssh_folder, &host, route)
            .and_then(|output| plugin.items(&output, &host.name));
        QuickActionSection {
            title: plugin.title().into(),
            content: match items {
                Ok(items) => QuickActionContent::Items(items),
                Err(e) => QuickActionContent::Unavailable(e),
            },
        }
    };
    // At the same time, each over its own connection: none waits for a slow one.
    let mut sections: Vec<_> = std::thread::scope(|scope| {
        let reads: Vec<_> = PLUGINS
            .iter()
            .map(|plugin| scope.spawn(|| read(*plugin)))
            .collect();
        reads.into_iter().map(|r| r.join().unwrap()).collect()
    });
    // Once for all sections, because the folders are known only now: some come from JSON, or from a
    // dev container.
    if let Some(script) = projects::script(&sections, &host.project_folders) {
        let ended = run_script(&ssh_folder, &host, route, &script, READ_LIMIT);
        if let Script::Finished { output, .. } = ended {
            projects::find(&mut sections, &output);
        }
    }
    sections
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
        .and_then(|plugin| {
            let script = match plugin.needs_list(&action) {
                false => plugin.script(&action)?,
                true => {
                    let list = read_list(*plugin, &ssh_folder, &host, route)?;
                    plugin.script_from_list(&action, &list, &host.name)?
                }
            };
            Ok((plugin, script))
        });
    let (plugin, script) = match script {
        Ok(found) => found,
        Err(e) => return QuickActionResult::Failed(e),
    };
    let ended = run_script(&ssh_folder, &host, route, &script, RUN_LIMIT);
    result_of(*plugin, &action, ended)
}

/// True = `open_quick_action`, not `run_quick_action`: it opens something on the Mac.
#[uniffi::export]
pub fn opens_on_mac(action: QuickAction) -> bool {
    let plugin = PLUGINS.iter().find(|p| p.title() == action.section);
    plugin.is_some_and(|p| p.opens(&action))
}

/// What the app opens for `action`, such as a terminal in a container. Reads the list again first, so
/// it opens only what still runs. Changes nothing on the host.
#[uniffi::export]
pub fn open_quick_action(
    ssh_folder: String,
    host: HostSettings,
    route: SshRoute,
    action: QuickAction,
) -> Result<Opening, CoreError> {
    let plugin = PLUGINS
        .iter()
        .find(|p| p.title() == action.section && p.opens(&action));
    let plugin = plugin.ok_or_else(|| format!("{:?} does not open anything.", action.label))?;
    let list = read_list(*plugin, &ssh_folder, &host, route)?;
    Ok(plugin.open(&action, &list, (&ssh_folder, &host, route))?)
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
            command: None,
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

    fn item(id: &str, tone: QuickActionTone, is_active: bool) -> QuickActionItem {
        QuickActionItem {
            id: id.into(),
            pin_key: None,
            label: format!("{id} label"),
            state: String::new(),
            tone,
            detail: String::new(),
            command: None,
            group: None,
            place: None,
            inside_of: None,
            folders: ItemFolders::NONE,
            project: None,
            is_active,
            actions: vec![],
        }
    }

    fn section(title: &str, items: Vec<QuickActionItem>) -> QuickActionSection {
        QuickActionSection {
            title: title.into(),
            content: QuickActionContent::Items(items),
        }
    }

    /// Section, item and whether it is pinned, for each row of the panel.
    fn panel(
        sections: &[QuickActionSection],
        pinned: &[PinnedItem],
    ) -> Vec<(String, String, bool)> {
        let rows = panel_quick_actions(sections.to_vec(), pinned.to_vec());
        let row = |p: PanelItem| (p.pin.section, p.pin.item, p.is_pinned);
        rows.into_iter().map(row).collect()
    }

    fn row(section: &str, item: &str, is_pinned: bool) -> (String, String, bool) {
        (section.into(), item.into(), is_pinned)
    }

    #[test]
    fn the_panel_shows_waiting_agents_and_running_tasks() {
        use QuickActionTone::{Quiet, Waiting, Working};
        let sections = [
            section("Containers", vec![item("web", Working, true)]),
            section(
                "Coding agent sessions",
                vec![item("busy", Working, true), item("asks", Waiting, true)],
            ),
            section(
                "Tasks",
                vec![item("build", Working, true), item("test", Quiet, false)],
            ),
            section("Notebooks", vec![item("lab", Working, true)]),
        ];
        let expected = [
            row("Coding agent sessions", "asks", false),
            row("Tasks", "build", false),
        ];
        assert_eq!(panel(&sections, &[]), expected);
    }

    #[test]
    fn the_panel_finds_a_pin_by_its_key_not_by_the_id() {
        let made = |id: &str| QuickActionItem {
            pin_key: Some("Docker/db".into()),
            ..item(id, QuickActionTone::Quiet, false)
        };
        let pin = pin_of("Containers".into(), made("Docker/1"));
        assert_eq!(pin.item, "Docker/db");
        let sections = [section("Containers", vec![made("Docker/2")])];
        let rows = panel_quick_actions(sections.to_vec(), vec![pin]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].content, PanelContent::Item(made("Docker/2")));
        // Of two items with the same key, such as an old and a new dev container of one folder, the
        // running one.
        let running = QuickActionItem {
            is_active: true,
            ..made("Docker/4")
        };
        let sections = [section(
            "Containers",
            vec![made("Docker/2"), running.clone()],
        )];
        let rows = panel_quick_actions(
            sections.to_vec(),
            vec![pin_of("Containers".into(), running.clone())],
        );
        assert_eq!(rows[0].content, PanelContent::Item(running));
        // Without a key, the id is what the pin remembers.
        let plain = item("Docker/3", QuickActionTone::Quiet, false);
        assert_eq!(pin_of("Containers".into(), plain).item, "Docker/3");
    }

    #[test]
    fn the_panel_shows_each_pin_once_even_if_its_item_is_gone() {
        use QuickActionTone::{Quiet, Working};
        let pin = |section: &str, item: &str| PinnedItem {
            section: section.into(),
            item: item.into(),
            label: format!("{item} label"),
        };
        let sections = [
            section(
                "Containers",
                vec![item("db", Quiet, false), item("web", Working, true)],
            ),
            section("Tasks", vec![item("build", Working, true)]),
            QuickActionSection {
                title: "Notebooks".into(),
                content: QuickActionContent::Unavailable("no Jupyter".into()),
            },
        ];
        let pins = [
            pin("Notebooks", "lab"),
            pin("Containers", "db"),
            pin("Tasks", "build"),
            pin("Tasks", "gone"),
        ];
        let rows = panel_quick_actions(sections.to_vec(), pins.to_vec());
        let expected = [
            row("Tasks", "build", true),
            row("Notebooks", "lab", true),
            row("Containers", "db", true),
            row("Tasks", "gone", true),
        ];
        assert_eq!(panel(&sections, &pins), expected);
        let now: Vec<_> = rows.iter().map(|r| r.matters_now).collect();
        assert_eq!(now, [true, false, false, false]);
        let missing: Vec<_> = rows
            .iter()
            .filter_map(|r| match &r.content {
                PanelContent::Missing(why) => Some(why.as_str()),
                PanelContent::Item(_) => None,
            })
            .collect();
        assert_eq!(
            missing,
            ["Not available: no Jupyter", "Not on the host now"]
        );
    }

    #[test]
    fn last_used_skips_what_shows_already_and_what_is_gone() {
        use QuickActionTone::Quiet;
        let pin = |section: &str, item: &str| PinnedItem {
            section: section.into(),
            item: item.into(),
            label: String::new(),
        };
        let sections = [
            section(
                "Containers",
                vec![item("db", Quiet, false), item("web", Quiet, false)],
            ),
            section(
                "Tasks",
                vec![item("build", Quiet, false), item("test", Quiet, false)],
            ),
        ];
        let recent = [
            pin("Tasks", "build"),
            pin("Containers", "gone"),
            pin("Containers", "web"),
            pin("Tasks", "build"),
            pin("Containers", "db"),
            pin("Tasks", "test"),
            pin("Containers", "db"),
        ];
        let rows = recent_quick_actions(
            sections.to_vec(),
            recent.to_vec(),
            vec![pin("Containers", "web")],
        );
        let shown: Vec<_> = rows
            .iter()
            .map(|r| (r.pin.section.as_str(), r.pin.item.as_str()))
            .collect();
        assert_eq!(
            shown,
            [("Tasks", "build"), ("Containers", "db"), ("Tasks", "test")]
        );
        assert!(rows.iter().all(|r| !r.is_pinned && !r.matters_now));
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
