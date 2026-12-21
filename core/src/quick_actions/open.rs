//! What opens on the Mac, not on the host: a terminal in a container, or a dev container in an IDE.
//! The app carries out an `Opening`; it knows nothing of the apps it opens. To support another terminal
//! app, add it to `TERMINALS`; another IDE, to `IDES`.
//!
//! A sandboxed app cannot make a terminal app run a command: its files are quarantined, and it may not
//! send Apple events. So the user saves `terminal_script` once in the app's Application Scripts folder,
//! and the app runs it with the bundle id of the default terminal app and the command.

use crate::ssh_route::SshAddress;

/// What the app opens on the Mac.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum Opening {
    /// `command` is one line for the user's shell, for the default terminal app, through
    /// `terminal_script`.
    Terminal { command: String },
    /// For `NSWorkspace`.
    Link { url: String },
}

/// A terminal app that can run a command in a new window.
struct TerminalApp {
    bundle_id: &'static str,
    /// For the user.
    name: &'static str,
    /// AppleScript with an `on run argv` handler: `item 1 of argv` is the command.
    script: &'static str,
}

const TERMINALS: &[TerminalApp] = &[
    TerminalApp {
        bundle_id: "com.apple.Terminal",
        name: "Terminal",
        script: r#"on run argv
  tell application "Terminal"
    activate
    do script (item 1 of argv)
  end tell
end run"#,
    },
    TerminalApp {
        bundle_id: "com.googlecode.iterm2",
        name: "iTerm2",
        // The window's shell reads the line, like a typed one.
        script: r#"on run argv
  tell application "iTerm"
    activate
    set w to (create window with default profile)
    tell current session of w to write text (item 1 of argv)
  end tell
end run"#,
    },
];

/// The name of the terminal app, if Pilotlight can open it. None = not supported.
#[uniffi::export]
pub fn terminal_app_name(bundle_id: String) -> Option<String> {
    let app = TERMINALS.iter().find(|t| t.bundle_id == bundle_id)?;
    Some(app.name.into())
}

/// The names of the terminal apps that Pilotlight can open, for the user.
#[uniffi::export]
pub fn terminal_app_names() -> Vec<String> {
    TERMINALS.iter().map(|t| t.name.to_string()).collect()
}

/// What the user saves as `TERMINAL_SCRIPT` in the app's Application Scripts folder. It runs outside
/// the sandbox, with two arguments: the bundle id of a terminal app, and the command. If this text
/// changes, the app asks the user to save it again.
#[uniffi::export]
pub fn terminal_script() -> String {
    let mut script = String::from(
        r#"#!/bin/sh
# Pilotlight runs this to open a terminal in a container. It asks a terminal app to run one command in
# a new window, and does nothing else. Arguments: the bundle id of the terminal app, and the command.
[ $# -eq 2 ] || { echo "arguments: <bundle id> <command>" >&2; exit 64; }
# The terminal app types what it runs, and macOS takes at most 1024 characters on a typed line until
# the shell has started. So the command goes into a file, which removes itself when it runs.
file=$(mktemp "${TMPDIR:-/tmp}/pilotlight.XXXXXX") || exit 1
printf 'rm -f -- "$0"\n%s\n' "$2" > "$file"
line="/bin/sh '$file'"
case $1 in
"#,
    );
    for app in TERMINALS {
        script += &format!(
            "  {})\n    exec /usr/bin/osascript - \"$line\" <<'EOF'\n{}\nEOF\n    ;;\n",
            app.bundle_id, app.script
        );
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

/// A running dev container, as an IDE opens it.
pub(super) struct DevContainerTarget<'a> {
    /// The folder on the host that it was made for.
    pub host_folder: &'a str,
    /// Its `devcontainer.json` on the host, if the container says.
    pub config_file: Option<&'a str>,
    /// Where `host_folder` is in the container.
    pub folder: &'a str,
    /// How the IDE reaches the host, with the user's own SSH setup.
    pub ssh: &'a SshAddress,
}

/// An IDE that opens a dev container on a host over SSH.
pub(super) trait Ide: Sync {
    /// For the user.
    fn name(&self) -> &'static str;
    fn dev_container_link(&self, target: &DevContainerTarget) -> String;
}

pub(super) const IDES: &[&dyn Ide] = &[&VsCode];

/// The label of the action that opens a dev container in `ide`.
pub(super) fn open_label(ide: &dyn Ide) -> String {
    format!("Open in {}", ide.name())
}

struct VsCode;

impl Ide for VsCode {
    fn name(&self) -> &'static str {
        "VS Code"
    }

    /// As VS Code saves it itself, in `storage.json`. The host goes in as JSON too, not as an alias
    /// of the user's `~/.ssh/config`, so it follows the SSH route. Without `settings`: VS Code uses the
    /// user's own, as when the user opens the container.
    fn dev_container_link(&self, target: &DevContainerTarget) -> String {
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
            "vscode://vscode-remote/dev-container+{}@ssh-remote+{}{}",
            hex(&container.to_string()),
            hex(&host.to_string()),
            path_in_link(target.folder)
        )
    }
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
            assert_eq!(
                terminal_app_name(app.bundle_id.into()),
                Some(app.name.into())
            );
        }
        assert_eq!(terminal_app_name("com.example.other".into()), None);
        assert!(script.ends_with("esac\n"));
    }

    /// Runs the script with a fake `osascript`: what the terminal would type, then that file.
    #[test]
    fn the_terminal_types_a_short_line_however_long_the_command() {
        let dir = crate::test_dir::TestDir::new();
        let script = terminal_script().replace("/usr/bin/osascript -", "echo");
        let command = format!("echo {}", "x".repeat(5000));
        let out = std::process::Command::new("sh")
            .args(["-c", &script, "sh", "com.apple.Terminal", &command])
            .env("TMPDIR", dir.path(""))
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let typed = String::from_utf8(out.stdout).unwrap();
        let typed = typed.trim_end();
        assert!(
            typed.starts_with("/bin/sh '") && typed.len() < 200,
            "{typed}"
        );
        let out = std::process::Command::new("sh")
            .args(["-c", typed])
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8(out.stdout).unwrap().trim_end(),
            &command[5..]
        );
        let file = typed.trim_start_matches("/bin/sh '").trim_end_matches('\'');
        assert!(!std::path::Path::new(file).exists(), "{file}");
    }

    fn unhex(text: &str) -> String {
        let bytes: Vec<u8> = (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
            .collect();
        String::from_utf8(bytes).unwrap()
    }

    #[test]
    fn vs_code_gets_the_dev_container_and_the_host_as_json() {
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
        let link = VsCode.dev_container_link(&target);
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
        let link = VsCode.dev_container_link(&target);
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
}
