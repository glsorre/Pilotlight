//! VS Code update timing spike (AGENTS.md §2.3). Read-only: never touches the server binary.
//! Throwaway code.

use crate::server_builds::is_commit;
use std::net::{TcpStream, ToSocketAddrs};
use std::process::Command;
use std::time::Duration;

pub const DEFAULT_APP: &str = if cfg!(target_os = "macos") {
    "/Applications/Visual Studio Code.app/Contents/Resources/app"
} else {
    "/usr/share/code/resources/app"
};

// shortcut: Linux assumed x64, add arm64 if a Linux client on ARM shows up.
const PLATFORM: &str = if cfg!(target_os = "macos") {
    "darwin-universal"
} else {
    "linux-x64"
};

/// shortcut: string search for a flat `"key": "value"`, not a JSON parser; fine for product.json fields.
pub fn json_str(text: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    text.match_indices(&needle).find_map(|(i, _)| {
        let rest = text[i + needle.len()..].trim_start().strip_prefix(':')?;
        let rest = rest.trim_start().strip_prefix('"')?;
        Some(rest[..rest.find('"')?].to_string())
    })
}

#[derive(Debug)]
pub struct LocalBuild {
    pub version: String,
    pub commit: String,
    pub quality: String,
    pub update_url: String,
}

pub fn local_build(app: &str) -> Result<LocalBuild, String> {
    let read = |f: &str| {
        let p = format!("{app}/{f}");
        std::fs::read_to_string(&p).map_err(|e| format!("{p}: {e}"))
    };
    let (product, package) = (read("product.json")?, read("package.json")?);
    let get = |text: &str, k: &str| json_str(text, k).ok_or(format!("{k} missing in {app}"));
    Ok(LocalBuild {
        version: get(&package, "version")?,
        commit: get(&product, "commit")?,
        quality: get(&product, "quality")?,
        update_url: get(&product, "updateUrl")?,
    })
}

/// Asks VS Code's own update endpoint. Ok(None) = up to date, Ok(Some((version, commit))) = update exists.
pub fn latest_update(b: &LocalBuild) -> Result<Option<(String, String)>, String> {
    if !is_commit(&b.commit) || !b.quality.bytes().all(|c| c.is_ascii_alphanumeric()) {
        return Err("bad commit or quality in product.json".into());
    }
    let url = format!(
        "{}/api/update/{PLATFORM}/{}/{}",
        b.update_url, b.quality, b.commit
    );
    let out = Command::new("curl")
        .args(["-sS", "-m", "5", "-w", "\n%{http_code}", &url])
        .output()
        .map_err(|e| format!("cannot run curl: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let (body, code) = text.rsplit_once('\n').unwrap_or(("", &text));
    match code.trim() {
        "204" => Ok(None),
        "200" => match (json_str(body, "productVersion"), json_str(body, "version")) {
            (Some(v), Some(c)) if is_commit(&c) => Ok(Some((v, c))),
            _ => Err(format!("unexpected reply from {url}")),
        },
        _ => Err(format!(
            "update check failed ({}): {}",
            code.trim(),
            String::from_utf8_lossy(&out.stderr).trim()
        )),
    }
}

pub fn on_home_lan(addr: &str) -> bool {
    addr.to_socket_addrs()
        .ok()
        .and_then(|mut a| a.next())
        .is_some_and(|a| TcpStream::connect_timeout(&a, Duration::from_secs(1)).is_ok())
}

/// `servers` = None when the host could not be checked.
pub fn warning(
    home: bool,
    current: &str,
    update: Option<&str>,
    servers: Option<&[String]>,
) -> Option<String> {
    let on_host = |c: &str| servers.is_some_and(|s| s.iter().any(|x| x == c));
    if home {
        return None;
    }
    if servers.is_some() && !on_host(current) {
        return Some("You are away. The next remote connection downloads VS Code Server for this version over this link.".into());
    }
    match update {
        Some(c) if !on_host(c) => Some("You are away. Updating VS Code now means the next remote connection downloads a new VS Code Server (~60 MB, estimate) over this link. Wait until home, or set \"update.mode\": \"manual\".".into()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "2c33b5078ab9fee21a2e1fa1ab83a57d5ecbd0a1";
    const B: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    #[test]
    fn reads_json_fields() {
        let p = r#"{ "nameShort": "Code", "commit" : "abc", "quality": "stable",
            "updateUrl": "https://update.code.visualstudio.com", "x": {"commit": "nested"} }"#;
        assert_eq!(json_str(p, "commit").as_deref(), Some("abc"));
        assert_eq!(
            json_str(p, "updateUrl").as_deref(),
            Some("https://update.code.visualstudio.com")
        );
        assert_eq!(json_str(p, "missing"), None);
        // key text inside a value is skipped
        assert_eq!(
            json_str(r#"{"a": "version", "version": "1.2"}"#, "version").as_deref(),
            Some("1.2")
        );
    }

    #[test]
    fn warns_only_when_away_and_download_needed() {
        let only_a = vec![A.to_string()];
        let s = Some(only_a.as_slice());
        assert_eq!(warning(true, B, Some(B), Some(&[])), None);
        assert_eq!(warning(false, A, None, s), None);
        assert_eq!(warning(false, A, Some(A), s), None);
        assert!(warning(false, A, Some(B), s).unwrap().contains("Updating"));
        assert!(warning(false, B, None, s).unwrap().contains("next remote"));
        assert!(warning(false, A, Some(B), None)
            .unwrap()
            .contains("Updating"));
        assert_eq!(warning(false, A, None, None), None);
    }
}
