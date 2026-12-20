//! VS Code on the Mac against the server builds on the hosts: what the next connection needs, and
//! whether updating now is a bad moment. Only reads: never changes VS Code or its settings.

use crate::reminders::Reminders;
use crate::server_builds::{is_commit, Builds, EditorBuilds, EditorKind, EDITORS};
use crate::CoreError;
use serde::Deserialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// After a network change or a VS Code update.
const CHECK_AT_MOST_EVERY: Duration = Duration::from_secs(60 * 60);
/// After a failed check, unless the network changes first.
const TRY_AGAIN: Duration = Duration::from_secs(10 * 60);
const NOT_REACHABLE: &str = "unknown: host agent not reachable";

/// A VS Code on this Mac.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Editor {
    /// For the user.
    pub name: String,
    /// `stable` or `insider`, as in `EditorBuilds`.
    pub quality: String,
    pub version: String,
    pub commit: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Update {
    pub version: String,
    pub commit: String,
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
    /// `Editor::quality`
    pub quality: String,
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
    /// By `Editor::quality`.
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
    /// not assumed.
    pub fn look(&self, network_changed: bool, is_home: bool) -> Look {
        let now = SystemTime::now();
        self.look_at(editors(), network_changed, is_home, now, fetch_update)
    }

    /// `Editor::quality` of each editor with a reminder.
    pub fn reminders(&self) -> Vec<String> {
        self.reminders.all()
    }

    /// One notification the next time the Mac is home, if there is still an update then.
    pub fn set_reminder(&self, quality: String, on: bool) -> Result<(), CoreError> {
        Ok(self.reminders.set(&quality, on)?)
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
            let remind = is_home && self.reminders.has(&editor.quality);
            let is_due = |c: &Check| {
                // The last answer may be hours old. A failed check waits as usual.
                c.is_due(&editor.commit, now) || (remind && c.result.is_ok())
            };
            if checks.get(&editor.quality).is_none_or(is_due) {
                let check = Check {
                    at: now,
                    commit: editor.commit.clone(),
                    result: fetch(&editor),
                    network_changed: false,
                };
                checks.insert(editor.quality.clone(), check);
            }
            let (update, error) = match &checks[&editor.quality].result {
                Ok(update) => (update.clone(), None),
                Err(e) => (None, Some(e.clone())),
            };
            // Installed since the check.
            let update = update.filter(|u| u.commit != editor.commit);
            // Without an answer, the reminder stays. It goes before the notification shows, so
            // that it cannot show twice. False = cancelled in the meantime.
            if remind && error.is_none() && self.reminders.take(&editor.quality) {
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

/// Each supported editor in its usual place.
fn editors() -> Vec<Editor> {
    let found = |kind: &EditorKind| {
        let folder = PathBuf::from(if cfg!(target_os = "macos") {
            format!("/Applications/{}.app/Contents/Resources/app", kind.mac_app)
        } else {
            // For the command line on Linux.
            format!("/usr/share/{}/resources/app", kind.linux_folder)
        });
        let read = |file| std::fs::read_to_string(folder.join(file)).ok();
        parse_editor(kind, &read("product.json")?, &read("package.json")?)
    };
    EDITORS.iter().filter_map(found).collect()
}

fn parse_editor(kind: &EditorKind, product: &str, package: &str) -> Option<Editor> {
    #[derive(Deserialize)]
    struct Product {
        commit: String,
    }
    #[derive(Deserialize)]
    struct Package {
        version: String,
    }
    let Product { commit } = serde_json::from_str(product).ok()?;
    let Package { version } = serde_json::from_str(package).ok()?;
    is_commit(&commit).then(|| Editor {
        name: kind.name.into(),
        quality: kind.quality.into(),
        version,
        commit,
    })
}

/// Asks VS Code's own update endpoint. Ok(None) = up to date.
#[cfg(all(target_os = "macos", feature = "update-check"))]
fn fetch_update(editor: &Editor) -> Result<Option<Update>, String> {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    const LIMIT: Duration = Duration::from_secs(10);
    const MAX_REPLY: u64 = 64 * 1024;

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
    let url = format!(
        "https://update.code.visualstudio.com/api/update/darwin-universal/{}/{}",
        editor.quality, editor.commit
    );
    let mut reply = agent.get(&url).call().map_err(|e| e.to_string())?;
    let body = reply.body_mut().with_config().limit(MAX_REPLY);
    let body = body.read_to_string().map_err(|e| e.to_string())?;
    parse_reply(reply.status().as_u16(), &body)
}

/// The app exists only on the Mac, so the other programs stay free of HTTP and TLS code.
#[cfg(not(all(target_os = "macos", feature = "update-check")))]
fn fetch_update(_: &Editor) -> Result<Option<Update>, String> {
    Err("the update check works only on a Mac".into())
}

#[cfg_attr(
    not(all(target_os = "macos", feature = "update-check")),
    allow(dead_code)
)]
fn parse_reply(status: u16, body: &str) -> Result<Option<Update>, String> {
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
                commit: r.version,
            })),
            _ => Err("the update server sent an unexpected answer".into()),
        },
        _ => Err(format!("the update server answered with status {status}")),
    }
}

fn builds_of<'a>(builds: &'a [EditorBuilds], quality: &str) -> Option<&'a EditorBuilds> {
    builds.iter().find(|b| b.editor == quality)
}

/// Most likely, Dev Containers are not used on this host.
fn no_containers(builds: &EditorBuilds) -> bool {
    matches!(&builds.containers, Builds::Known(commits) if commits.is_empty())
}

/// What to show for one host. `builds`: None = its agent is not connected.
#[uniffi::export]
pub fn server_lines(editors: Vec<Editor>, builds: Option<Vec<EditorBuilds>>) -> Vec<ServerLine> {
    if editors.is_empty() {
        return vec![ServerLine::unknown(
            "VS Code".into(),
            "not found in Applications",
        )];
    }
    let Some(builds) = builds else {
        return vec![ServerLine::unknown("VS Code Server".into(), NOT_REACHABLE)];
    };
    let several = editors.len() > 1;
    let mut lines = Vec::new();
    for editor in &editors {
        let prefix = match several {
            true => format!("{}, ", editor.name),
            false => String::new(),
        };
        let Some(found) = builds_of(&builds, &editor.quality) else {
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
            match builds.and_then(|b| builds_of(b, &editor.quality)) {
                None => may.push(host.host.as_str()),
                Some(found) => {
                    let mut lists = vec![&found.ssh];
                    if !no_containers(found) {
                        lists.push(&found.containers);
                    }
                    let lacks =
                        |b: &&Builds| matches!(b, Builds::Known(c) if !c.contains(&update.commit));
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
            quality: editor.quality.clone(),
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
        parse_editor(&EDITORS[kind], &product, r#"{"version": "1.144.0"}"#).unwrap()
    }

    fn update(commit: &str) -> Update {
        Update {
            version: "1.151.1".into(),
            commit: commit.into(),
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
            let editor = parse_editor(&EDITORS[0], product, r#"{"version": "1"}"#);
            assert_eq!(editor, None, "{product}");
        }
    }

    #[test]
    fn reads_the_update_servers_answers() {
        assert_eq!(parse_reply(204, ""), Ok(None));
        let body =
            format!(r#"{{"url":"x","name":"1.151.1","version":"{B}","productVersion":"1.151.1"}}"#);
        assert_eq!(parse_reply(200, &body), Ok(Some(update(B))));
        for (status, body) in [(200, "<html>"), (200, "{}"), (500, ""), (404, "")] {
            assert!(parse_reply(status, body).is_err(), "{status} {body}");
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
        let lines = |b| texts(server_lines(one(), Some(b)));
        let states = server_lines(one(), Some(builds(known(&[A]), known(&[B]))));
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
            texts(server_lines(one(), None)),
            ["VS Code Server: unknown: host agent not reachable"]
        );
        assert_eq!(
            texts(server_lines(vec![], None)),
            ["VS Code: not found in Applications"]
        );
        // An agent that does not know Insiders.
        assert_eq!(
            texts(server_lines(
                vec![editor(0, A), editor(1, B)],
                Some(builds(known(&[A]), known(&[])))
            )),
            [
                "VS Code, Remote SSH: server ready",
                "VS Code Insiders Server: unknown: update the host agent"
            ]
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
