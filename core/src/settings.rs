//! The client's settings: several hosts and one relay on one home LAN, saved to one JSON file.

use crate::quick_actions::{project_folders, AppChoice, PinnedItem};
use crate::ssh_route::SshRoute;
use crate::wake::parse_mac;
use crate::CoreError;
use serde::{Deserialize, Serialize};
use std::net::IpAddr;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
#[serde(default)]
pub struct AppSettings {
    /// Path of the Tailscale CLI. None = look in the usual places.
    pub tailscale: Option<String>,
    pub hosts: Vec<HostSettings>,
    /// `id` of the host shown in the menu bar. None = the first host.
    pub primary_host: Option<String>,
    pub relay: Option<RelaySettings>,
    /// For the Terminal quick action, for all hosts. None = the Mac's default terminal app.
    #[uniffi(default = None)]
    pub terminal_app: Option<AppChoice>,
    /// For opening a dev container, for all hosts. None = the first of the editors Pilotlight knows.
    #[uniffi(default = None)]
    pub editor: Option<AppChoice>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
pub struct HostSettings {
    /// Never changes, so a host can be renamed.
    pub id: String,
    /// Must match the name in the relay's config.
    pub name: String,
    /// Tailnet name or Tailscale IP.
    pub tailnet_name: String,
    /// Only needed if the home LAN has several network segments.
    pub lan_address: Option<String>,
    pub mac_address: Option<String>,
    /// `name` or `user@name`.
    pub ssh_name: Option<String>,
    /// SSH address outside Tailscale, as `name:port`: shows another VPN or the internet.
    pub outside_address: Option<String>,
    /// Port of the host agent at `tailnet_name`. None = this host has no agent.
    #[uniffi(default = None)]
    pub agent_port: Option<u16>,
    /// A Mac sleeps again right after a wake packet, unless Pilotlight keeps it awake over SSH.
    #[serde(default)]
    pub is_mac: bool,
    /// The user's override for quick actions. None = automatic.
    #[serde(default)]
    #[uniffi(default = None)]
    pub ssh_route: Option<SshRoute>,
    /// Folders whose tasks quick actions may run. A star in one is any name on one level. No example
    /// here: Swift gets this text in a comment, where a slash before a star opens another comment.
    #[serde(default)]
    #[uniffi(default = [])]
    pub project_folders: Vec<String>,
    /// Quick action items that the menu-bar panel always shows, in this order.
    #[serde(default)]
    #[uniffi(default = [])]
    pub pinned: Vec<PinnedItem>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
pub struct RelaySettings {
    /// Tailnet name or Tailscale IP, as `name:port`.
    pub address: String,
    pub lan_address: Option<String>,
}

/// No file yet = empty settings. A file that cannot be read is an error, so the caller does not
/// overwrite it.
#[uniffi::export]
pub fn load_settings(path: String) -> Result<AppSettings, CoreError> {
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(AppSettings::default()),
        Err(e) => return Err(format!("{path}: {e}").into()),
    };
    let settings = serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
    check(&settings).map_err(|e| format!("{path}: {e}"))?;
    Ok(settings)
}

/// Checks the settings, then replaces the file in one step.
#[uniffi::export]
pub fn save_settings(path: String, settings: AppSettings) -> Result<(), CoreError> {
    check(&settings)?;
    let text = serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?;
    Ok(replace_file(&path, &(text + "\n"))?)
}

/// In one step, so that a crash cannot leave half a file.
pub(crate) fn replace_file(path: &str, text: &str) -> Result<(), String> {
    let new = format!("{path}.new");
    let write = || {
        if let Some(folder) = std::path::Path::new(path).parent() {
            std::fs::create_dir_all(folder)?;
        }
        std::fs::write(&new, text)?;
        std::fs::rename(&new, path)
    };
    write().map_err(|e| format!("{path}: {e}"))
}

fn check(s: &AppSettings) -> Result<(), String> {
    for (i, h) in s.hosts.iter().enumerate() {
        let name = &h.name;
        if name.trim().is_empty() || name.contains(char::is_control) {
            return Err("Every host needs a name.".into());
        }
        if s.hosts[..i].iter().any(|o| o.name == *name) {
            return Err(format!("There are two hosts called {name}."));
        }
        if h.id.is_empty() || s.hosts[..i].iter().any(|o| o.id == h.id) {
            return Err(format!("{name}: the id is missing or used twice."));
        }
        if !is_argument(&h.tailnet_name) {
            return Err(format!("{name}: the Tailscale name is missing or wrong."));
        }
        if !is_ip(&h.lan_address) {
            return Err(format!("{name}: the LAN address must be an IP address."));
        }
        if let Some(Err(e)) = h.mac_address.as_deref().map(parse_mac) {
            return Err(format!("{name}: the MAC address is wrong: {e}"));
        }
        if h.ssh_name.as_deref().is_some_and(|n| !is_argument(n)) {
            return Err(format!("{name}: the SSH name is wrong."));
        }
        if h.agent_port == Some(0) {
            return Err(format!("{name}: the host agent port must not be 0."));
        }
        for folder in &h.project_folders {
            project_folders::check(folder).map_err(|e| format!("{name}: {e}"))?;
        }
        if h.outside_address.as_deref().is_some_and(|a| !has_port(a)) {
            return Err(format!(
                "{name}: the SSH address outside Tailscale must be name:port."
            ));
        }
    }
    if let Some(r) = &s.relay {
        if !has_port(&r.address) {
            return Err("The relay address must be name:port.".into());
        }
        if !is_ip(&r.lan_address) {
            return Err("The relay's LAN address must be an IP address.".into());
        }
    }
    Ok(())
}

/// Safe to pass to a command: a leading dash would make it an option.
pub(crate) fn is_argument(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && !s.contains(|c: char| c.is_whitespace() || c.is_control())
}

fn is_ip(s: &Option<String>) -> bool {
    s.as_deref().is_none_or(|a| a.parse::<IpAddr>().is_ok())
}

fn has_port(s: &str) -> bool {
    name_and_port(s).is_some()
}

/// Splits `name:port`. None = it is not that.
pub(crate) fn name_and_port(s: &str) -> Option<(&str, u16)> {
    let (name, port) = s.rsplit_once(':')?;
    let port = port.parse().ok().filter(|p| *p > 0)?;
    is_argument(name).then_some((name, port))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TestDir;

    fn two_hosts() -> AppSettings {
        AppSettings {
            hosts: vec![
                HostSettings {
                    id: "1".into(),
                    name: "laptop".into(),
                    tailnet_name: "laptop".into(),
                    lan_address: Some("192.168.1.10".into()),
                    mac_address: Some("aa:bb:cc:dd:ee:01".into()),
                    ssh_name: Some("me@laptop".into()),
                    outside_address: Some("home.example.com:22".into()),
                    agent_port: Some(7778),
                    is_mac: true,
                    ssh_route: Some(SshRoute::Outside),
                    project_folders: vec!["~/code/*".into(), "/srv/my app".into()],
                    pinned: vec![PinnedItem {
                        section: "Tasks".into(),
                        item: "0123".into(),
                        label: "npm: build".into(),
                    }],
                },
                HostSettings {
                    id: "2".into(),
                    name: "Studio \"Mac\"".into(),
                    tailnet_name: "100.64.0.3".into(),
                    ..Default::default()
                },
            ],
            primary_host: Some("2".into()),
            relay: Some(RelaySettings {
                address: "100.64.0.1:7777".into(),
                lan_address: Some("192.168.1.2".into()),
            }),
            ..Default::default()
        }
    }

    #[test]
    fn saved_settings_load_again() {
        let dir = TestDir::new();
        // The app's folder does not exist on the first run.
        let path = dir.path("new folder/settings.json");
        assert_eq!(load_settings(path.clone()).unwrap(), AppSettings::default());
        save_settings(path.clone(), two_hosts()).unwrap();
        assert_eq!(load_settings(path.clone()).unwrap(), two_hosts());
        let one = AppSettings {
            hosts: two_hosts().hosts[..1].to_vec(),
            ..Default::default()
        };
        save_settings(path.clone(), one.clone()).unwrap();
        assert_eq!(load_settings(path).unwrap(), one);
    }

    #[test]
    fn reads_a_short_handwritten_file() {
        let dir = TestDir::new();
        let path = dir.path("s.json");
        std::fs::write(
            &path,
            r#"{"hosts": [{"id": "1", "name": "laptop", "tailnet_name": "laptop"}]}"#,
        )
        .unwrap();
        let s = load_settings(path).unwrap();
        assert_eq!(s.hosts[0].name, "laptop");
        assert_eq!(s.hosts[0].ssh_route, None);
        assert_eq!(s.relay, None);
    }

    #[test]
    fn a_broken_file_is_an_error() {
        let dir = TestDir::new();
        let path = dir.path("s.json");
        for text in [
            "{ not json",
            // Valid JSON, but the name would be read as an option of `tailscale`.
            r#"{"hosts": [{"id": "1", "name": "a", "tailnet_name": "--help"}]}"#,
        ] {
            std::fs::write(&path, text).unwrap();
            let e = load_settings(path.clone()).unwrap_err().to_string();
            assert!(e.contains("s.json"), "{e}");
        }
    }

    #[test]
    fn refuses_wrong_settings_and_keeps_the_old_file() {
        let dir = TestDir::new();
        let path = dir.path("s.json");
        save_settings(path.clone(), two_hosts()).unwrap();
        type Change = fn(&mut AppSettings);
        let cases: [(&str, Change); 12] = [
            ("agent port", |s| s.hosts[0].agent_port = Some(0)),
            ("name", |s| s.hosts[0].name = " ".into()),
            ("two hosts", |s| s.hosts[1].name = "laptop".into()),
            ("Tailscale name", |s| s.hosts[0].tailnet_name = "".into()),
            ("Tailscale name", |s| s.hosts[0].tailnet_name = "-x".into()),
            ("LAN address", |s| {
                s.hosts[0].lan_address = Some("192.168.1".into())
            }),
            ("MAC address", |s| {
                s.hosts[0].mac_address = Some("aa:bb".into())
            }),
            ("SSH name", |s| {
                s.hosts[0].ssh_name = Some("-oProxyCommand=x".into())
            }),
            ("SSH address", |s| {
                s.hosts[0].outside_address = Some("home.example.com".into())
            }),
            ("project folder", |s| {
                s.hosts[0].project_folders = vec!["~/code/**".into()]
            }),
            ("relay", |s| {
                s.relay.as_mut().unwrap().address = "100.64.0.1".into()
            }),
            ("relay", |s| {
                s.relay.as_mut().unwrap().lan_address = Some("x".into())
            }),
        ];
        for (expected, change) in cases {
            let mut s = two_hosts();
            change(&mut s);
            let e = save_settings(path.clone(), s).unwrap_err().to_string();
            assert!(e.contains(expected), "{expected}: {e}");
        }
        assert_eq!(load_settings(path).unwrap(), two_hosts());
    }
}
