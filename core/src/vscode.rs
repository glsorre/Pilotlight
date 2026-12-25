//! The editors on the Mac against their server builds on the hosts: what the next connection needs,
//! and whether updating now is a bad moment. Only reads: never changes an editor or its settings.

use crate::editors::{self, EditorKind, EDITORS};
use crate::quick_actions::AppChoice;
use crate::reminders::Reminders;
use crate::server_builds::{is_commit, Builds, EditorBuilds};
use crate::CoreError;
use serde::Deserialize;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// After a network change or an editor update.
const CHECK_AT_MOST_EVERY: Duration = Duration::from_secs(60 * 60);
/// After a failed check, unless the network changes first.
const TRY_AGAIN: Duration = Duration::from_secs(10 * 60);
const NOT_REACHABLE: &str = "unknown: host agent not reachable";
const NOT_READ: &str = "unknown: not read over SSH";

/// An editor on this Mac.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Editor {
    /// For the user.
    pub name: String,
    /// `EditorKind::id`, as in `EditorBuilds`.
    pub id: String,
    pub version: String,
    pub commit: String,
}

/// Where the app found an editor, by its bundle id.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EditorApp {
    pub bundle_id: String,
    /// Of the `.app`.
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Update {
    pub version: String,
    /// None = its update check does not say: Cursor's.
    pub commit: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EditorState {
    pub editor: Editor,
    /// Exists, but is not installed on this Mac. It may not be downloaded yet.
    pub update: Option<Update>,
    /// Why the last check for updates failed.
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct HostBuilds {
    pub host: String,
    /// None = its agent is not connected.
    pub builds: Option<Vec<EditorBuilds>>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct UpdateWarning {
    /// `Editor::id`
    pub editor_id: String,
    pub text: String,
    pub advice: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ServerState {
    Ready,
    WillDownload,
    Unknown,
}

/// One kind of VS Code Server on a host.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ServerLine {
    /// For the user, and unique for each host.
    pub label: String,
    pub state: ServerState,
    /// The state for the user, with the reason if it is unknown.
    pub text: String,
}

impl ServerLine {
    fn unknown(label: String, text: &str) -> ServerLine {
        ServerLine {
            label,
            state: ServerState::Unknown,
            text: text.into(),
        }
    }
}

/// A notification to show now.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Notice {
    pub title: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Look {
    pub editors: Vec<EditorState>,
    /// From reminders, which are now gone.
    pub notices: Vec<Notice>,
}

/// Knows the editors on this Mac and their updates, and asks the update endpoint only when due.
/// Keeps the reminders to update at home.
#[derive(Default, uniffi::Object)]
pub struct EditorWatch {
    /// By `Editor::id`.
    checks: Mutex<HashMap<String, Check>>,
    reminders: Reminders,
}

/// The last check for updates.
struct Check {
    at: SystemTime,
    /// The editor's commit at that time.
    commit: String,
    result: Result<Option<Update>, String>,
    /// The network changed since.
    network_changed: bool,
}

impl Check {
    fn is_due(&self, commit: &str, now: SystemTime) -> bool {
        // The clock went back.
        let Ok(age) = now.duration_since(self.at) else {
            return true;
        };
        match self.result {
            Err(_) => self.network_changed || age >= TRY_AGAIN,
            Ok(_) => {
                let changed = self.network_changed || self.commit != commit;
                age >= CHECK_EVERY || (changed && age >= CHECK_AT_MOST_EVERY)
            }
        }
    }
}

#[uniffi::export]
impl EditorWatch {
    #[uniffi::constructor]
    /// `state_file` keeps the reminders. None = they are not kept.
    pub fn new(state_file: Option<String>) -> Arc<EditorWatch> {
        Arc::new(EditorWatch {
            checks: Mutex::default(),
            reminders: Reminders::load(state_file),
        })
    }

    /// Cheap unless a check is due, so call it often, but off the main thread. `is_home`: proved,
    /// not assumed. `apps`: where the editors are on this Mac. `choice`: as in Settings. Asks only
    /// about the editors whose servers the app shows.
    pub fn look(
        &self,
        network_changed: bool,
        is_home: bool,
        apps: Vec<EditorApp>,
        choice: Option<AppChoice>,
    ) -> Look {
        let now = SystemTime::now();
        let editors = shown(installed(&apps), &choice);
        self.look_at(editors, network_changed, is_home, now, fetch_update)
    }

    /// `Editor::id` of each editor with a reminder.
    pub fn reminders(&self) -> Vec<String> {
        self.reminders.all()
    }

    /// One notification the next time the Mac is home, if there is still an update then.
    pub fn set_reminder(&self, editor_id: String, on: bool) -> Result<(), CoreError> {
        Ok(self.reminders.set(&editor_id, on)?)
    }
}

impl EditorWatch {
    fn look_at(
        &self,
        editors: Vec<Editor>,
        network_changed: bool,
        is_home: bool,
        now: SystemTime,
        fetch: impl Fn(&Editor) -> Result<Option<Update>, String>,
    ) -> Look {
        let mut notices = Vec::new();
        let mut checks = self.checks.lock().unwrap();
        for check in checks.values_mut() {
            check.network_changed |= network_changed;
        }
        let state = |editor: Editor| {
            let remind = is_home && self.reminders.has(&editor.id);
            let is_due = |c: &Check| {
                // The last answer may be hours old. A failed check waits as usual.
                c.is_due(&editor.commit, now) || (remind && c.result.is_ok())
            };
            if checks.get(&editor.id).is_none_or(is_due) {
                let check = Check {
                    at: now,
                    commit: editor.commit.clone(),
                    result: fetch(&editor),
                    network_changed: false,
                };
                checks.insert(editor.id.clone(), check);
            }
            let (update, error) = match &checks[&editor.id].result {
                Ok(update) => (update.clone(), None),
                Err(e) => (None, Some(e.clone())),
            };
            // Installed since the check.
            let update = update.filter(|u| match &u.commit {
                Some(commit) => *commit != editor.commit,
                None => u.version != editor.version,
            });
            // Without an answer, the reminder stays. It goes before the notification shows, so
            // that it cannot show twice. False = cancelled in the meantime.
            if remind && error.is_none() && self.reminders.take(&editor.id) {
                notices.extend(update.as_ref().map(|u| Notice {
                    title: format!("{} {} is available", editor.name, u.version),
                    text: "You are home, so this is a good time to update.".into(),
                }));
            }
            EditorState {
                update,
                error,
                editor,
            }
        };
        let editors = editors.into_iter().map(state).collect();
        Look { editors, notices }
    }
}

/// The editors in `apps`, in the order of `EDITORS`. An editor may be in several places: the
/// first one that can be read counts.
fn installed(apps: &[EditorApp]) -> Vec<Editor> {
    let found = |kind: &EditorKind| {
        let places = apps.iter().filter(|a| a.bundle_id == kind.bundle_id);
        places.into_iter().find_map(|app| {
            let path = Path::new(&app.path);
            let folder = match path.extension().is_some_and(|e| e == "app") {
                true => path.join("Contents/Resources/app"),
                // For the command line on Linux.
                false => path.join("resources/app"),
            };
            let read = |file| std::fs::read_to_string(folder.join(file)).ok();
            parse_editor(
                kind,
                &read("product.json")?,
                read("package.json").as_deref(),
            )
        })
    };
    EDITORS.iter().filter_map(found).collect()
}

/// The usual places of the editors, for the command line. The app finds them by bundle id.
pub fn usual_apps() -> Vec<EditorApp> {
    let mut apps = Vec::new();
    for kind in &EDITORS {
        let mut add = |path: String| {
            let bundle_id = kind.bundle_id.into();
            apps.push(EditorApp { bundle_id, path });
        };
        if cfg!(target_os = "macos") {
            kind.mac_apps
                .iter()
                .for_each(|name| add(format!("/Applications/{name}.app")));
        } else {
            add(format!("/usr/share/{}", kind.linux_folder));
        }
    }
    apps
}

/// The editors whose servers the app shows, from those installed: the one chosen in Settings, and
/// all of them if the user turned the editor off.
fn shown(installed: Vec<Editor>, choice: &Option<AppChoice>) -> Vec<Editor> {
    match editors::chosen(choice) {
        None => installed,
        Some(None) => installed.into_iter().take(1).collect(),
        Some(Some(kind)) => installed.into_iter().filter(|e| e.id == kind.id).collect(),
    }
}

/// `package`: VS Code keeps its version there. Cursor keeps its own in `product`, and VS Code's,
/// on which it is built, in `package`.
fn parse_editor(kind: &EditorKind, product: &str, package: Option<&str>) -> Option<Editor> {
    #[derive(Deserialize)]
    struct Product {
        commit: String,
        version: Option<String>,
    }
    #[derive(Deserialize)]
    struct Package {
        version: String,
    }
    let Product { commit, version } = serde_json::from_str(product).ok()?;
    let version = match version {
        Some(version) => version,
        None => serde_json::from_str::<Package>(package?).ok()?.version,
    };
    is_commit(&commit).then(|| Editor {
        name: kind.name.into(),
        id: kind.id.into(),
        version,
        commit,
    })
}

/// Asks the editor's own update endpoint. Ok(None) = up to date.
#[cfg(all(target_os = "macos", feature = "update-check"))]
fn fetch_update(editor: &Editor) -> Result<Option<Update>, String> {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    const LIMIT: Duration = Duration::from_secs(10);
    const MAX_REPLY: u64 = 64 * 1024;

    let kind = editors::by_id(&editor.id).ok_or("Pilotlight does not know this editor")?;
    // Apple's own TLS: project.yml declares that the app brings no other encryption.
    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    let agent = ureq::Agent::config_builder()
        .tls_config(tls)
        .https_only(true)
        .http_status_as_error(false)
        .timeout_global(Some(LIMIT))
        .build()
        .new_agent();
    let url = (kind.update_url)(editor);
    let mut reply = agent.get(&url).call().map_err(|e| e.to_string())?;
    let body = reply.body_mut().with_config().limit(MAX_REPLY);
    let body = body.read_to_string().map_err(|e| e.to_string())?;
    (kind.update_reply)(reply.status().as_u16(), &body)
}

/// The app exists only on the Mac, so the other programs stay free of HTTP and TLS code.
#[cfg(not(all(target_os = "macos", feature = "update-check")))]
fn fetch_update(_: &Editor) -> Result<Option<Update>, String> {
    Err("the update check works only on a Mac".into())
}

/// VS Code's own update endpoint. `id` is the `quality` of VS Code and VS Code Insiders.
pub(crate) fn vs_code_update_url(editor: &Editor) -> String {
    format!(
        "https://update.code.visualstudio.com/api/update/darwin-universal/{}/{}",
        editor.id, editor.commit
    )
}

pub(crate) fn vs_code_update_reply(status: u16, body: &str) -> Result<Option<Update>, String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Reply {
        product_version: String,
        /// The commit.
        version: String,
    }
    match status {
        204 => Ok(None),
        200 => match serde_json::from_str::<Reply>(body) {
            Ok(r) if is_commit(&r.version) => Ok(Some(Update {
                version: r.product_version,
                commit: Some(r.version),
            })),
            _ => Err("the update server sent an unexpected answer".into()),
        },
        _ => Err(format!("the update server answered with status {status}")),
    }
}

/// Cursor's own update endpoint. It is not documented, and it goes by the version, not the commit.
pub(crate) fn cursor_update_url(editor: &Editor) -> String {
    let platform = match cfg!(target_arch = "aarch64") {
        true => "darwin-arm64",
        false => "darwin-x64",
    };
    format!(
        "https://api2.cursor.sh/updates/api/update/{platform}/cursor/{}/stable",
        editor.version
    )
}

/// Its reply has no commit. Another of its endpoints has one, but not that of the server.
pub(crate) fn cursor_update_reply(status: u16, body: &str) -> Result<Option<Update>, String> {
    #[derive(Deserialize)]
    struct Reply {
        /// The version.
        name: String,
    }
    let is_version = |v: &str| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    match status {
        204 => Ok(None),
        200 => match serde_json::from_str::<Reply>(body) {
            Ok(r) if is_version(&r.name) => Ok(Some(Update {
                version: r.name,
                commit: None,
            })),
            _ => Err("the update server sent an unexpected answer".into()),
        },
        _ => Err(format!("the update server answered with status {status}")),
    }
}

fn builds_of<'a>(builds: &'a [EditorBuilds], id: &str) -> Option<&'a EditorBuilds> {
    builds.iter().find(|b| b.editor == id)
}

/// Most likely, Dev Containers are not used on this host.
fn no_containers(builds: &EditorBuilds) -> bool {
    matches!(&builds.containers, Builds::Known(commits) if commits.is_empty())
}

/// What to show for one host. `editors`: those of `Look`. `builds`: None = its agent is not
/// connected, or with `over_ssh`, they are not read yet. `choice`: as in Settings, to name the chosen
/// editor if it is not installed.
#[uniffi::export]
pub fn server_lines(
    editors: Vec<Editor>,
    builds: Option<Vec<EditorBuilds>>,
    choice: Option<AppChoice>,
    over_ssh: bool,
) -> Vec<ServerLine> {
    if editors.is_empty() {
        let name = match editors::chosen(&choice) {
            Some(Some(kind)) => kind.name,
            _ => EDITORS[0].name,
        };
        return vec![ServerLine::unknown(name.into(), "not installed")];
    }
    let Some(builds) = builds else {
        let label = match editors.as_slice() {
            [one] => format!("{} Server", one.name),
            _ => "Editor servers".into(),
        };
        let text = if over_ssh { NOT_READ } else { NOT_REACHABLE };
        return vec![ServerLine::unknown(label, text)];
    };
    let several = editors.len() > 1;
    let mut lines = Vec::new();
    for editor in &editors {
        let prefix = match several {
            true => format!("{}, ", editor.name),
            false => String::new(),
        };
        let Some(found) = builds_of(&builds, &editor.id) else {
            let label = format!("{} Server", editor.name);
            let text = "unknown: update the host agent";
            lines.push(ServerLine::unknown(label, text));
            continue;
        };
        let mut line = |kind: &str, builds: &Builds| {
            let (state, text) = match builds {
                Builds::Known(c) if c.contains(&editor.commit) => {
                    (ServerState::Ready, "server ready".into())
                }
                Builds::Known(_) => (
                    ServerState::WillDownload,
                    "server will download at the next connection".into(),
                ),
                Builds::Unknown(reason) => (ServerState::Unknown, format!("unknown: {reason}")),
            };
            let label = format!("{prefix}{kind}");
            lines.push(ServerLine { label, state, text });
        };
        line("Remote SSH", &found.ssh);
        if !no_containers(found) {
            line("Dev Containers", &found.containers);
        }
    }
    lines
}

/// For a Mac that is away from home: one warning for each editor with an update that a host is
/// not known to have the server for.
#[uniffi::export]
pub fn update_warnings(editors: Vec<EditorState>, hosts: Vec<HostBuilds>) -> Vec<UpdateWarning> {
    let warning = |state: &EditorState| {
        let (editor, update) = (&state.editor, state.update.as_ref()?);
        let (mut will, mut may) = (Vec::new(), Vec::new());
        for host in &hosts {
            let builds = host.builds.as_ref();
            match builds.and_then(|b| builds_of(b, &editor.id)) {
                None => may.push(host.host.as_str()),
                Some(found) => {
                    let mut lists = vec![&found.ssh];
                    if !no_containers(found) {
                        lists.push(&found.containers);
                    }
                    // Without the commit of the update, no host is known to have its server.
                    let lacks = |b: &&Builds| match (b, &update.commit) {
                        (Builds::Known(c), Some(commit)) => !c.contains(commit),
                        (Builds::Known(_), None) => true,
                        (Builds::Unknown(_), _) => false,
                    };
                    if lists.iter().any(lacks) {
                        will.push(host.host.as_str());
                    } else if lists.iter().any(|b| matches!(b, Builds::Unknown(_))) {
                        may.push(host.host.as_str());
                    }
                }
            }
        }
        let need = match (will.is_empty(), may.is_empty()) {
            (true, true) => return None,
            (false, true) => format!("to {} will need a server download", list(&will)),
            (true, false) => format!("to {} may need a server download", list(&may)),
            (false, false) => format!(
                "to {} will need a server download, and to {} may need one",
                list(&will),
                list(&may)
            ),
        };
        let name = &editor.name;
        Some(UpdateWarning {
            editor_id: editor.id.clone(),
            text: format!(
                "{name} {} is available. If you update now, the next connection {need}. Wait until you are home.",
                update.version
            ),
            advice: format!(
                "To stop automatic updates, set \"update.mode\" to \"manual\" in {name}."
            ),
        })
    };
    editors.iter().filter_map(warning).collect()
}

/// "a", "a and b", "a, b and c".
fn list(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => one.to_string(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    const A: &str = "2c33b5078ab9fee21a2e1fa1ab83a57d5ecbd0a1";
    const B: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn editor(kind: usize, commit: &str) -> Editor {
        let product = format!(r#"{{"commit": "{commit}", "quality": "x", "n": {{"commit": 1}}}}"#);
        parse_editor(&EDITORS[kind], &product, Some(r#"{"version": "1.144.0"}"#)).unwrap()
    }

    fn update(commit: &str) -> Update {
        Update {
            version: "1.151.1".into(),
            commit: Some(commit.into()),
        }
    }

    fn known(commits: &[&str]) -> Builds {
        Builds::Known(commits.iter().map(|c| c.to_string()).collect())
    }

    fn unknown() -> Builds {
        Builds::Unknown("no access".into())
    }

    fn builds(ssh: Builds, containers: Builds) -> Vec<EditorBuilds> {
        vec![EditorBuilds {
            editor: "stable".into(),
            ssh,
            containers,
        }]
    }

    #[test]
    fn refuses_a_product_file_without_a_commit() {
        for product in ["{}", r#"{"commit": "../x"}"#, "not json"] {
            let editor = parse_editor(&EDITORS[0], product, Some(r#"{"version": "1"}"#));
            assert_eq!(editor, None, "{product}");
        }
    }

    #[test]
    fn reads_the_update_servers_answers() {
        assert_eq!(vs_code_update_reply(204, ""), Ok(None));
        let body =
            format!(r#"{{"url":"x","name":"1.151.1","version":"{B}","productVersion":"1.151.1"}}"#);
        assert_eq!(vs_code_update_reply(200, &body), Ok(Some(update(B))));
        for (status, body) in [(200, "<html>"), (200, "{}"), (500, ""), (404, "")] {
            assert!(
                vs_code_update_reply(status, body).is_err(),
                "{status} {body}"
            );
        }
    }

    #[test]
    fn asks_the_update_server_only_when_due() {
        let watch = EditorWatch::default();
        let asked = Cell::new(0);
        let start = SystemTime::now();
        // Returns how often it asked.
        let look = |minutes: u64, commit: &str, changed: bool, answer: Result<_, String>| {
            asked.set(0);
            let now = start + Duration::from_secs(minutes * 60);
            let state = watch.look_at(vec![editor(0, commit)], changed, false, now, |_| {
                asked.set(asked.get() + 1);
                answer.clone()
            });
            (asked.get(), state.editors[0].clone())
        };
        let pending = || Ok(Some(update(B)));
        let failed = || Err("offline".to_string());

        let (count, state) = look(0, A, true, failed());
        assert_eq!((count, state.error.as_deref()), (1, Some("offline")));
        assert_eq!(
            look(1, A, false, pending()).0,
            0,
            "too soon after a failure"
        );
        let (count, state) = look(2, A, true, pending());
        assert_eq!((count, state.update), (1, Some(update(B))));
        assert_eq!(
            look(30, A, true, pending()).0,
            0,
            "network changed too soon"
        );
        assert_eq!(look(63, A, false, pending()).0, 1, "remembers the change");
        assert_eq!(look(400, A, false, pending()).0, 0);
        assert_eq!(look(424, A, false, pending()).0, 1, "six hours");
        let (count, state) = look(425, B, false, pending());
        assert_eq!((count, state.update), (0, None), "the update is installed");
    }

    #[test]
    fn reminds_once_at_home_if_there_is_still_an_update() {
        let watch = EditorWatch::default();
        let asked = Cell::new(0);
        let start = SystemTime::now();
        // Returns the notices, and how often it asked.
        let look = |minutes: u64, commit: &str, is_home: bool, answer: Result<_, String>| {
            asked.set(0);
            let now = start + Duration::from_secs(minutes * 60);
            let look = watch.look_at(vec![editor(0, commit)], false, is_home, now, |_| {
                asked.set(asked.get() + 1);
                answer.clone()
            });
            (look.notices, asked.get())
        };
        let pending = || Ok(Some(update(B)));
        let set = |on| watch.set_reminder("stable".into(), on).unwrap();

        assert_eq!(look(0, A, true, pending()), (vec![], 1), "no reminder");
        set(true);
        assert_eq!(look(1, A, false, pending()), (vec![], 0), "away");
        // Asks again, although the last check was a minute ago.
        assert_eq!(look(2, A, true, Err("offline".into())), (vec![], 1));
        assert_eq!(look(3, A, true, pending()), (vec![], 0), "waits");
        assert_eq!(watch.reminders(), ["stable"], "stays after a failure");
        let (notices, count) = look(13, A, true, pending());
        assert_eq!((notices.len(), count), (1, 1));
        assert_eq!(notices[0].title, "VS Code 1.151.1 is available");
        assert_eq!(watch.reminders(), [""; 0]);
        assert_eq!(look(14, A, true, pending()), (vec![], 0), "only once");

        // Updated while away.
        set(true);
        assert_eq!(look(15, B, true, Ok(None)), (vec![], 1));
        assert_eq!(watch.reminders(), [""; 0]);

        set(true);
        set(false);
        assert_eq!(look(16, A, true, pending()).0, []);
    }

    #[test]
    fn says_what_the_next_connection_needs() {
        let one = || vec![editor(0, A)];
        let texts = |lines: Vec<ServerLine>| -> Vec<String> {
            let text = |l: &ServerLine| format!("{}: {}", l.label, l.text);
            lines.iter().map(text).collect()
        };
        let lines = |b| texts(server_lines(one(), Some(b), None, false));
        let states = server_lines(one(), Some(builds(known(&[A]), known(&[B]))), None, false);
        let states: Vec<_> = states.iter().map(|l| l.state).collect();
        assert_eq!(states, [ServerState::Ready, ServerState::WillDownload]);
        assert_eq!(
            lines(builds(known(&[B, A]), known(&[B]))),
            [
                "Remote SSH: server ready",
                "Dev Containers: server will download at the next connection"
            ]
        );
        // No Dev Containers on this host: no line.
        assert_eq!(
            lines(builds(known(&[]), known(&[]))),
            ["Remote SSH: server will download at the next connection"]
        );
        assert_eq!(
            lines(builds(known(&[A]), unknown()))[1],
            "Dev Containers: unknown: no access"
        );
        assert_eq!(
            texts(server_lines(one(), None, None, false)),
            ["VS Code Server: unknown: host agent not reachable"]
        );
        assert_eq!(
            texts(server_lines(one(), None, None, true)),
            ["VS Code Server: unknown: not read over SSH"]
        );
        assert_eq!(
            texts(server_lines(vec![], None, None, false)),
            ["VS Code: not installed"]
        );
        let cursor = Some(AppChoice::App {
            bundle_id: EDITORS[2].bundle_id.into(),
        });
        assert_eq!(
            texts(server_lines(vec![], None, cursor.clone(), false)),
            ["Cursor: not installed"]
        );
        // An agent that does not know Insiders, with the editor off: all of them.
        assert_eq!(
            texts(server_lines(
                vec![editor(0, A), editor(1, B)],
                Some(builds(known(&[A]), known(&[]))),
                Some(AppChoice::Off),
                false,
            )),
            [
                "VS Code, Remote SSH: server ready",
                "VS Code Insiders Server: unknown: update the host agent"
            ]
        );
        // Cursor has no Dev Containers line: its agent reports none.
        let cursor_builds = EditorBuilds {
            editor: "cursor".into(),
            ssh: known(&[B]),
            containers: known(&[]),
        };
        assert_eq!(
            texts(server_lines(
                vec![editor(2, B)],
                Some(vec![cursor_builds]),
                cursor,
                false,
            )),
            ["Remote SSH: server ready"]
        );
    }

    #[test]
    fn shows_the_chosen_editor_or_the_first_installed() {
        let installed = || vec![editor(1, A), editor(2, B)];
        let ids = |choice: Option<AppChoice>| -> Vec<String> {
            shown(installed(), &choice)
                .into_iter()
                .map(|e| e.id)
                .collect()
        };
        let app = |kind: usize| {
            Some(AppChoice::App {
                bundle_id: EDITORS[kind].bundle_id.into(),
            })
        };
        assert_eq!(ids(None), ["insider"], "VS Code is not installed");
        assert_eq!(ids(app(2)), ["cursor"]);
        assert_eq!(ids(app(0)), [""; 0], "not installed: nothing else instead");
        assert_eq!(ids(Some(AppChoice::Off)), ["insider", "cursor"]);
    }

    #[test]
    fn finds_an_editor_where_the_app_says() {
        let dir = crate::test_dir::TestDir::new();
        let resources = dir.path("Somewhere/Grok Build.app/Contents/Resources/app");
        std::fs::create_dir_all(&resources).unwrap();
        let product = format!(r#"{{"commit": "{A}", "version": "3.35.11"}}"#);
        std::fs::write(format!("{resources}/product.json"), product).unwrap();
        std::fs::write(
            format!("{resources}/package.json"),
            r#"{"version": "1.150.0"}"#,
        )
        .unwrap();
        let app = |bundle_id: &str, path: &str| EditorApp {
            bundle_id: bundle_id.into(),
            path: dir.path(path),
        };
        let apps = [
            app(EDITORS[2].bundle_id, "Gone/Cursor.app"),
            app(EDITORS[2].bundle_id, "Somewhere/Grok Build.app"),
            // Another app in its place.
            app(EDITORS[0].bundle_id, "Somewhere/Grok Build.app"),
        ];
        let found = installed(&apps);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].id, "stable");
        assert_eq!(
            (found[1].id.as_str(), found[1].version.as_str()),
            ("cursor", "3.35.11")
        );
    }

    #[test]
    fn reads_cursors_update_server() {
        let at = |version: &str| {
            let mut e = editor(2, A);
            e.version = version.into();
            cursor_update_url(&e)
        };
        assert!(at("3.35.10").ends_with("/cursor/3.35.10/stable"));
        assert_eq!(cursor_update_reply(204, ""), Ok(None));
        let body =
            r#"{"url":"https://downloads.example/Cursor-darwin-arm64.zip","name":"3.35.11"}"#;
        let update = Update {
            version: "3.35.11".into(),
            commit: None,
        };
        assert_eq!(cursor_update_reply(200, body), Ok(Some(update)));
        for (status, body) in [(200, "{}"), (200, r#"{"name":"../x"}"#), (403, "")] {
            assert!(
                cursor_update_reply(status, body).is_err(),
                "{status} {body}"
            );
        }
    }

    #[test]
    fn warns_for_cursor_on_any_host_with_known_builds() {
        let state = EditorState {
            editor: editor(2, A),
            update: Some(Update {
                version: "3.36.0".into(),
                commit: None,
            }),
            error: None,
        };
        let host = |name: &str, ssh: Builds| HostBuilds {
            host: name.into(),
            builds: Some(vec![EditorBuilds {
                editor: "cursor".into(),
                ssh,
                containers: known(&[]),
            }]),
        };
        let hosts = vec![host("a", known(&[A, B])), host("b", unknown())];
        let warnings = update_warnings(vec![state], hosts);
        assert_eq!(warnings[0].editor_id, "cursor");
        assert!(
            warnings[0]
                .text
                .contains("to a will need a server download, and to b may need one."),
            "{}",
            warnings[0].text
        );
    }

    #[test]
    fn warns_unless_every_host_has_the_updates_server() {
        let warn = |hosts: &[(&str, Option<Vec<EditorBuilds>>)]| {
            let state = EditorState {
                editor: editor(0, A),
                update: Some(update(B)),
                error: None,
            };
            let hosts = hosts.iter().map(|(host, builds)| HostBuilds {
                host: host.to_string(),
                builds: builds.clone(),
            });
            let warnings = update_warnings(vec![state], hosts.collect());
            warnings.into_iter().next().map(|w| w.text)
        };
        let has = || Some(builds(known(&[A, B]), known(&[])));
        let lacks = || Some(builds(known(&[A]), known(&[])));
        assert_eq!(warn(&[]), None);
        assert_eq!(warn(&[("a", has())]), None);
        assert_eq!(
            warn(&[("a", has()), ("b", lacks())]).unwrap(),
            "VS Code 1.151.1 is available. If you update now, the next connection to b will need \
             a server download. Wait until you are home."
        );
        let text = warn(&[("a", lacks()), ("b", lacks()), ("c", lacks()), ("d", None)]).unwrap();
        assert!(
            text.contains("to a, b and c will need a server download, and to d may need one."),
            "{text}"
        );
        // Dev Containers only.
        let text = warn(&[("a", Some(builds(known(&[B]), known(&[A]))))]).unwrap();
        assert!(text.contains("to a will need"), "{text}");
        for maybe in [None, Some(vec![]), Some(builds(known(&[B]), unknown()))] {
            let text = warn(&[("a", maybe)]).unwrap();
            assert!(text.contains("to a may need a server download."), "{text}");
        }
        let up_to_date = EditorState {
            editor: editor(0, A),
            update: None,
            error: None,
        };
        let host = HostBuilds {
            host: "a".into(),
            builds: None,
        };
        assert_eq!(update_warnings(vec![up_to_date], vec![host]), []);
    }
}
