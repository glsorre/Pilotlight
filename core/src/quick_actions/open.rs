//! What opens on the Mac, not on the host: a terminal in a container, or a dev container in an editor.
//! The app carries out an `Opening`; it knows nothing of the apps it opens. To support another terminal
//! app, add it to `TERMINALS`; another editor, to `EDITORS`. The user picks one of each in Settings,
//! for all hosts, or turns them off.
//!
//! A sandboxed app cannot make a terminal app run a command: its files are quarantined, and it may not
//! send Apple events. So the user saves `terminal_script` once in the app's Application Scripts folder,
//! and the app runs it with the terminal app and the command.

use super::{QuickActionContent, QuickActionSection};
use crate::ssh_route::SshAddress;
use serde::{Deserialize, Serialize};

/// What the app opens on the Mac.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum Opening {
    /// `command` is one line for `sh`, for the terminal app, through `terminal_script`.
    Terminal { command: String },
    /// For `NSWorkspace`.
    Link { url: String },
}

/// A choice in Settings. None in the settings = the default: the Mac's default terminal app, and the
/// first of `EDITORS` that is installed, which the app works out.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "snake_case")]
pub enum AppChoice {
    App {
        bundle_id: String,
    },
    /// No such button.
    Off,
}

/// An app that Pilotlight can open, for Settings.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct KnownApp {
    pub bundle_id: String,
    /// For the user.
    pub name: String,
}

/// For the user: the action that opens a terminal in a running container.
pub(super) const TERMINAL: &str = "Terminal";

/// A terminal app that can run a command in a new window.
struct TerminalApp {
    bundle_id: &'static str,
    /// For the user.
    name: &'static str,
    /// `sh` in `terminal_script`. `$app` is the folder of the app, `$file` a script for `sh` that the new
    /// window runs, `$line` the line that runs it. It ends the script, or leaves it to end.
    run: &'static str,
}

const TERMINALS: &[TerminalApp] = &[
    TerminalApp {
        bundle_id: "com.apple.Terminal",
        name: "Terminal",
        run: r#"exec /usr/bin/osascript - "$line" <<'EOF'
on run argv
  tell application "Terminal"
    activate
    do script (item 1 of argv)
  end tell
end run
EOF"#,
    },
    TerminalApp {
        bundle_id: "com.googlecode.iterm2",
        name: "iTerm2",
        // The window's shell reads the line, like a typed one.
        run: r#"exec /usr/bin/osascript - "$line" <<'EOF'
on run argv
  tell application "iTerm"
    activate
    set w to (create window with default profile)
    tell current session of w to write text (item 1 of argv)
  end tell
end run
EOF"#,
    },
    TerminalApp {
        bundle_id: "com.mitchellh.ghostty",
        name: "Ghostty",
        // AppleScript came with Ghostty 1.3. The window stays after the command, so its last words can
        // be read.
        run: r#"/usr/bin/osascript - "$line" <<'EOF' || { echo "Ghostty 1.3 or later is needed." >&2; exit 1; }
on run argv
  tell application "Ghostty"
    activate
    set cfg to new surface configuration
    set command of cfg to (item 1 of argv)
    set wait after command of cfg to true
    new window with configuration cfg
  end tell
end run
EOF"#,
    },
    TerminalApp {
        bundle_id: "com.github.wez.wezterm",
        name: "WezTerm",
        run: r#"nohup "$app/Contents/MacOS/wezterm" start -- /bin/sh "$file" >/dev/null 2>&1 &"#,
    },
    TerminalApp {
        bundle_id: "net.kovidgoyal.kitty",
        name: "kitty",
        run: r#"nohup "$app/Contents/MacOS/kitty" --single-instance /bin/sh "$file" >/dev/null 2>&1 &"#,
    },
    TerminalApp {
        bundle_id: "org.alacritty",
        name: "Alacritty",
        // A window of the one that runs, else a new one.
        run: r#""$app/Contents/MacOS/alacritty" msg create-window -e /bin/sh "$file" 2>/dev/null ||
      nohup "$app/Contents/MacOS/alacritty" -e /bin/sh "$file" >/dev/null 2>&1 &"#,
    },
];

/// The terminal apps that Pilotlight can open, in the order of Settings.
#[uniffi::export]
pub fn terminal_apps() -> Vec<KnownApp> {
    let known = |t: &TerminalApp| KnownApp {
        bundle_id: t.bundle_id.into(),
        name: t.name.into(),
    };
    TERMINALS.iter().map(known).collect()
}

/// What the user saves as `TERMINAL_SCRIPT` in the app's Application Scripts folder. It runs outside
/// the sandbox, with three arguments: the bundle id of a terminal app, its folder, and the command. If
/// this text changes, the app asks the user to save it again.
#[uniffi::export]
pub fn terminal_script() -> String {
    let mut script = String::from(
        r#"#!/bin/sh
# Pilotlight runs this to open a terminal in a container. It asks a terminal app to run one command in
# a new window, and does nothing else. Arguments: the bundle id of the terminal app, its folder, and
# the command.
[ $# -eq 3 ] || { echo "arguments: <bundle id> <app> <command>" >&2; exit 64; }
app=$2
# Some terminal apps type what they run, and macOS takes at most 1024 characters on a typed line until
# the shell has started. So the command goes into a file, which removes itself when it runs.
file=$(mktemp "${TMPDIR:-/tmp}/pilotlight.XXXXXX") || exit 1
printf 'rm -f -- "$0"\n%s\n' "$3" > "$file"
line="/bin/sh '$file'"
case $1 in
"#,
    );
    for app in TERMINALS {
        script += &format!("  {})\n    {}\n    ;;\n", app.bundle_id, app.run);
    }
    script += "  *) echo \"not a terminal app that Pilotlight knows: $1\" >&2; exit 64 ;;\nesac\n";
    script
}

/// The file name of `terminal_script`.
#[uniffi::export]
pub fn terminal_script_name() -> String {
    TERMINAL_SCRIPT.into()
}

const TERMINAL_SCRIPT: &str = "open-in-terminal.sh";

/// A running dev container, as an editor opens it.
pub(super) struct DevContainerTarget<'a> {
    /// The folder on the host that it was made for.
    pub host_folder: &'a str,
    /// Its `devcontainer.json` on the host, if the container says.
    pub config_file: Option<&'a str>,
    /// Where `host_folder` is in the container.
    pub folder: &'a str,
    /// How the editor reaches the host, with the user's own SSH setup.
    pub ssh: &'a SshAddress,
}

/// Each editor opens a dev container on a host over SSH, through a link, like VS Code. One that
/// cannot would need a way to show the action as unavailable.
pub(super) use crate::editors::{EditorKind as Editor, EDITORS};

/// The editors that Pilotlight can open, in the order of Settings. The default is the first one that
/// is installed, which the app works out: here, None means the first one.
#[uniffi::export]
pub fn editors() -> Vec<KnownApp> {
    let known = |e: &Editor| KnownApp {
        bundle_id: e.bundle_id.into(),
        name: e.name.into(),
    };
    EDITORS.iter().map(known).collect()
}

impl Editor {
    /// The label of the action that opens a dev container in it.
    pub(super) fn open_label(&self) -> String {
        format!("Open in {}", self.name)
    }

    /// As VS Code saves it itself, in `storage.json`. The host goes in as JSON too, not as an alias
    /// of the user's `~/.ssh/config`, so it follows the SSH route. Without `settings`: the editor uses
    /// the user's own, as when the user opens the container.
    pub(super) fn dev_container_link(&self, target: &DevContainerTarget) -> String {
        let mut container = serde_json::json!({
            "hostPath": target.host_folder,
            "localDocker": false,
        });
        if let Some(file) = target.config_file {
            container["configFile"] = serde_json::json!({
                "$mid": 1,
                "path": file,
                "scheme": "vscode-fileHost",
            });
        }
        let (user, name) = match target.ssh.destination.rsplit_once('@') {
            Some((user, name)) => (Some(user), name),
            None => (None, target.ssh.destination.as_str()),
        };
        let mut host = serde_json::json!({ "hostName": name });
        if let Some(user) = user {
            host["user"] = user.into();
        }
        if let Some(port) = target.ssh.port {
            host["port"] = port.into();
        }
        format!(
            "{}://vscode-remote/dev-container+{}@ssh-remote+{}{}",
            self.scheme,
            hex(&container.to_string()),
            hex(&host.to_string()),
            path_in_link(target.folder)
        )
    }
}

/// The editor of the user's choice. None = off, or no longer one that Pilotlight knows. The app
/// passes the default as the first installed one.
fn chosen_editor(choice: &Option<AppChoice>) -> Option<&'static Editor> {
    crate::editors::chosen(choice).map(|kind| kind.unwrap_or(&EDITORS[0]))
}

/// Whether anything of a dev container opens on the Mac with these choices.
pub(super) fn opens_any(terminal: &Option<AppChoice>, editor: &Option<AppChoice>) -> bool {
    *terminal != Some(AppChoice::Off) || chosen_editor(editor).is_some()
}

/// `sections` without the actions that the user turned off, and with only the chosen editor.
#[uniffi::export]
pub fn shown_quick_actions(
    sections: Vec<QuickActionSection>,
    terminal: Option<AppChoice>,
    editor: Option<AppChoice>,
) -> Vec<QuickActionSection> {
    let kept = chosen_editor(&editor).map(|e| e.open_label());
    let is_shown = |label: &str| {
        if label == TERMINAL {
            return terminal != Some(AppChoice::Off);
        }
        let is_editor = EDITORS.iter().any(|e| e.open_label() == label);
        !is_editor || kept.as_deref() == Some(label)
    };
    let mut sections = sections;
    for section in &mut sections {
        if let QuickActionContent::Items(items) = &mut section.content {
            for item in items {
                item.actions.retain(|a| is_shown(&a.label));
            }
        }
    }
    sections
}

fn hex(text: &str) -> String {
    text.bytes().map(|b| format!("{b:02x}")).collect()
}

/// An absolute path, for the path of a link.
fn path_in_link(path: &str) -> String {
    let mut out = String::new();
    for b in path.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                out.push(b as char)
            }
            _ => out += &format!("%{b:02X}"),
        }
    }
    out
}

/// Standard base64, with padding.
pub(super) fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            match i <= chunk.len() {
                true => out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char),
                false => out.push('='),
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quick_actions::{ItemFolders, QuickAction, QuickActionItem, QuickActionTone};

    #[test]
    fn base64_is_the_standard_one() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foob"), "Zm9vYg==");
        assert_eq!(base64(&[0xff, 0xfe]), "//4=");
    }

    #[test]
    fn the_script_knows_each_terminal_app() {
        let script = terminal_script();
        for app in TERMINALS {
            assert!(script.contains(&format!("  {})\n", app.bundle_id)));
        }
        assert!(script.ends_with("esac\n"));
        let out = std::process::Command::new("sh")
            .args(["-n", "-c", &script])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    }

    /// Runs the script with fake apps: each writes how it was asked, then runs the file.
    #[test]
    fn each_terminal_app_runs_the_command_from_a_file() {
        let dir = crate::test_dir::TestDir::new();
        // `osascript` gets the line; the others get `/bin/sh <file>`.
        let script = terminal_script().replace(
            "/usr/bin/osascript -",
            &format!("'{}' -", dir.path("osascript")),
        );
        std::fs::create_dir_all(dir.path("Fake.app/Contents/MacOS")).unwrap();
        dir.script("osascript", r#"cat > /dev/null; sh -c "$2""#);
        for program in ["wezterm", "kitty", "alacritty"] {
            // The last two arguments are `/bin/sh <file>`.
            let body = r#"[ "$1" = msg ] && exit 1; eval "f=\${$#}"; sh "$f""#;
            dir.script(&format!("Fake.app/Contents/MacOS/{program}"), body);
        }
        let command = format!("echo {}", "x".repeat(5000));
        for app in TERMINALS {
            let out = std::process::Command::new("sh")
                .args(["-c", &script, "sh", app.bundle_id, &dir.path("Fake.app")])
                .arg(&command)
                .env("TMPDIR", dir.path(""))
                .output()
                .unwrap();
            assert!(out.status.success(), "{}: {out:?}", app.name);
            // The ones in the background.
            std::thread::sleep(std::time::Duration::from_millis(300));
            let ran = std::fs::read_dir(dir.path(""))
                .unwrap()
                .filter(|e| {
                    e.as_ref()
                        .unwrap()
                        .file_name()
                        .to_string_lossy()
                        .starts_with("pilotlight.")
                })
                .count();
            assert_eq!(ran, 0, "{}: the file is left", app.name);
            let said = String::from_utf8_lossy(&out.stdout);
            if app.run.contains("osascript") {
                assert_eq!(said.trim_end(), &command[5..], "{}", app.name);
            }
        }
    }

    fn unhex(text: &str) -> String {
        let bytes: Vec<u8> = (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
            .collect();
        String::from_utf8(bytes).unwrap()
    }

    #[test]
    fn an_editor_gets_the_dev_container_and_the_host_as_json() {
        let ssh = SshAddress {
            destination: "me@host.example.ts.net".into(),
            port: None,
        };
        let target = DevContainerTarget {
            host_folder: "/home/me/web",
            config_file: Some("/home/me/web/.devcontainer/devcontainer.json"),
            folder: "/workspaces/my web",
            ssh: &ssh,
        };
        let link = EDITORS[0].dev_container_link(&target);
        let rest = link
            .strip_prefix("vscode://vscode-remote/dev-container+")
            .unwrap();
        let (container, rest) = rest.split_once("@ssh-remote+").unwrap();
        let (host, folder) = rest.split_once('/').unwrap();
        let container: serde_json::Value = serde_json::from_str(&unhex(container)).unwrap();
        assert_eq!(container["hostPath"], "/home/me/web");
        assert_eq!(container["localDocker"], false);
        assert_eq!(container["configFile"]["scheme"], "vscode-fileHost");
        let host: serde_json::Value = serde_json::from_str(&unhex(host)).unwrap();
        assert_eq!(
            host,
            serde_json::json!({"hostName": "host.example.ts.net", "user": "me"})
        );
        assert_eq!(folder, "workspaces/my%20web");
        let cursor = EDITORS[2].dev_container_link(&target);
        assert_eq!(cursor.strip_prefix("cursor"), link.strip_prefix("vscode"));
        let insiders = EDITORS[1].dev_container_link(&target);
        assert!(insiders.starts_with("vscode-insiders://vscode-remote/"));
        // Outside: with the port, and without a config file.
        let ssh = SshAddress {
            destination: "home.example.com".into(),
            port: Some(2222),
        };
        let target = DevContainerTarget {
            config_file: None,
            ssh: &ssh,
            ..target
        };
        let link = EDITORS[0].dev_container_link(&target);
        let host = link.split("@ssh-remote+").nth(1).unwrap().split('/').next();
        let host: serde_json::Value = serde_json::from_str(&unhex(host.unwrap())).unwrap();
        assert_eq!(
            host,
            serde_json::json!({"hostName": "home.example.com", "port": 2222})
        );
        let container = link
            .split("dev-container+")
            .nth(1)
            .unwrap()
            .split('@')
            .next();
        assert!(!unhex(container.unwrap()).contains("configFile"));
    }

    #[test]
    fn shows_only_the_chosen_apps() {
        let action = |label: &str| QuickAction {
            section: "Containers".into(),
            item: "Docker/1".into(),
            label: label.into(),
            title: "web".into(),
            question: None,
            command: None,
        };
        let item = QuickActionItem {
            id: "Docker/1".into(),
            lasting_key: None,
            label: "web".into(),
            state: String::new(),
            tone: QuickActionTone::Working,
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
            is_active: true,
            actions: ["Stop", "Terminal", "Open in VS Code", "Open in Cursor"]
                .map(action)
                .to_vec(),
        };
        let sections = vec![QuickActionSection {
            title: "Containers".into(),
            content: QuickActionContent::Items(vec![item]),
        }];
        let shown = |terminal, editor| {
            let sections = shown_quick_actions(sections.clone(), terminal, editor);
            let QuickActionContent::Items(items) = &sections[0].content else {
                panic!()
            };
            let labels: Vec<_> = items[0].actions.iter().map(|a| a.label.clone()).collect();
            labels.join(", ")
        };
        let cursor = AppChoice::App {
            bundle_id: "com.todesktop.230313mzl4w4u92".into(),
        };
        assert_eq!(shown(None, None), "Stop, Terminal, Open in VS Code");
        assert_eq!(shown(None, Some(cursor)), "Stop, Terminal, Open in Cursor");
        let off = Some(AppChoice::Off);
        assert_eq!(shown(off.clone(), off), "Stop");
        let gone = AppChoice::App {
            bundle_id: "com.example.gone".into(),
        };
        assert_eq!(shown(None, Some(gone)), "Stop, Terminal");
    }
}
