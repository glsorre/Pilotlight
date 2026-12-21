//! The editors that Pilotlight supports: VS Code and the editors built on it. To support another one,
//! add it to `EDITORS`. The user picks one in Settings: it opens dev containers, and its servers are
//! the ones that the app shows for each host.

use crate::quick_actions::AppChoice;

/// An editor that connects to a host with its own server, over Remote SSH.
pub(crate) struct EditorKind {
    /// Never changes: in the host agent's messages and in the reminders. VS Code's two are the
    /// `quality` of their product.json, as before there were other editors.
    pub id: &'static str,
    /// For the user.
    pub name: &'static str,
    pub bundle_id: &'static str,
    /// Of its links, which it handles like VS Code's `vscode://vscode-remote/`.
    pub scheme: &'static str,
    /// The usual names of the app, without `.app`, for the command line on a Mac. The app finds it
    /// by `bundle_id`.
    pub mac_apps: &'static [&'static str],
    /// In `/usr/share`, for the command line on Linux.
    pub linux_folder: &'static str,
    /// The server's folder in the home folder of the host.
    pub server_folder: &'static str,
    /// Remote SSH puts it before the commit in `cli/servers`.
    pub prefix: &'static str,
    /// Its folder in the Dev Containers volume called `vscode`. None = it keeps its server inside
    /// each container, where the host agent does not look.
    pub volume_folder: Option<&'static str>,
    /// The address of its update check, which only Mac builds make.
    #[cfg_attr(
        not(all(target_os = "macos", feature = "update-check")),
        allow(dead_code)
    )]
    pub update_url: fn(&crate::vscode::Editor) -> String,
    /// Reads the reply of its update check. Ok(None) = up to date.
    #[cfg_attr(
        not(all(target_os = "macos", feature = "update-check")),
        allow(dead_code)
    )]
    pub update_reply: fn(u16, &str) -> Result<Option<crate::vscode::Update>, String>,
}

pub(crate) const EDITORS: [EditorKind; 3] = [
    EditorKind {
        id: "stable",
        name: "VS Code",
        bundle_id: "com.microsoft.VSCode",
        scheme: "vscode",
        mac_apps: &["Visual Studio Code"],
        linux_folder: "code",
        server_folder: ".vscode-server",
        prefix: "Stable-",
        volume_folder: Some("vscode-server"),
        update_url: crate::vscode::vs_code_update_url,
        update_reply: crate::vscode::vs_code_update_reply,
    },
    EditorKind {
        id: "insider",
        name: "VS Code Insiders",
        bundle_id: "com.microsoft.VSCodeInsiders",
        scheme: "vscode-insiders",
        mac_apps: &["Visual Studio Code - Insiders"],
        linux_folder: "code-insiders",
        server_folder: ".vscode-server-insiders",
        prefix: "Insiders-",
        volume_folder: Some("vscode-server-insiders"),
        update_url: crate::vscode::vs_code_update_url,
        update_reply: crate::vscode::vs_code_update_reply,
    },
    // Its Dev Containers extension puts the server in each container, not in a shared volume.
    // Its newer releases unpack as `Grok Build.app`.
    EditorKind {
        id: "cursor",
        name: "Cursor",
        bundle_id: "com.todesktop.230313mzl4w4u92",
        scheme: "cursor",
        mac_apps: &["Cursor", "Grok Build"],
        linux_folder: "cursor",
        server_folder: ".cursor-server",
        prefix: "Stable-",
        volume_folder: None,
        update_url: crate::vscode::cursor_update_url,
        update_reply: crate::vscode::cursor_update_reply,
    },
];

#[cfg_attr(
    not(all(target_os = "macos", feature = "update-check")),
    allow(dead_code)
)]
pub(crate) fn by_id(id: &str) -> Option<&'static EditorKind> {
    EDITORS.iter().find(|e| e.id == id)
}

/// What the user chose in Settings, before looking at what is installed. Outer None = Off, or an
/// editor that Pilotlight no longer knows. Inner None = the default: the first one installed.
pub(crate) fn chosen(choice: &Option<AppChoice>) -> Option<Option<&'static EditorKind>> {
    match choice {
        None => Some(None),
        Some(AppChoice::Off) => None,
        Some(AppChoice::App { bundle_id }) => {
            EDITORS.iter().find(|e| e.bundle_id == bundle_id).map(Some)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn each_editor_is_unique() {
        let unique = |f: fn(&EditorKind) -> &str| {
            let all: HashSet<_> = EDITORS.iter().map(f).collect();
            assert_eq!(all.len(), EDITORS.len());
        };
        unique(|e| e.id);
        unique(|e| e.name);
        unique(|e| e.bundle_id);
        unique(|e| e.scheme);
        unique(|e| e.server_folder);
    }

    #[test]
    fn reads_the_choice() {
        let app = |id: &str| {
            Some(AppChoice::App {
                bundle_id: id.into(),
            })
        };
        assert!(matches!(chosen(&None), Some(None)));
        assert!(chosen(&Some(AppChoice::Off)).is_none());
        assert!(chosen(&app("com.example.gone")).is_none());
        let cursor = chosen(&app("com.todesktop.230313mzl4w4u92"));
        assert_eq!(cursor.flatten().map(|e| e.id), Some("cursor"));
    }
}
