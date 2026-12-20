//! Pilotlight's own SSH key. The sandboxed app cannot read `~/.ssh`, so it uses nothing from there.

use crate::settings::HostSettings;
use crate::ssh_route::{address_of, SshAddress, SshRoute};
use crate::wake::run_limited;
use crate::CoreError;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;
use std::time::Duration;

const KEYGEN_LIMIT: Duration = Duration::from_secs(10);
const SSH_LIMIT: Duration = Duration::from_secs(15);

/// Creates the key in `folder` if there is none, and returns the public key for the user to add to
/// each host. Never replaces a private key.
#[uniffi::export]
pub fn ensure_ssh_key(folder: String) -> Result<String, CoreError> {
    let fail = |e: std::io::Error| format!("{folder}: {e}");
    std::fs::create_dir_all(&folder).map_err(fail)?;
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).map_err(fail)?;
    let key = key_path(&folder);
    let public = format!("{key}.pub");
    if !std::path::Path::new(&key).exists() {
        keygen(&[
            "-q",
            "-t",
            "ed25519",
            "-N",
            "",
            "-C",
            "pilotlight",
            "-f",
            &key,
        ])?;
    } else if !std::path::Path::new(&public).exists() {
        let text = keygen(&["-y", "-f", &key])?;
        std::fs::write(&public, text).map_err(fail)?;
    }
    let text = std::fs::read_to_string(&public).map_err(fail)?;
    Ok(text.trim().to_string())
}

/// Logs in to the host over this route, with Pilotlight's own key, and runs `true`. Needs
/// `ensure_ssh_key` first.
#[uniffi::export]
pub fn check_ssh(folder: String, host: HostSettings, route: SshRoute) -> Result<(), CoreError> {
    let cmd = ssh_command(Some(&folder), &host.id, route)?;
    Ok(run(cmd, &address_of(&host, route)?, "true")?)
}

/// Makes a Mac that a wake packet woke stay awake: `-u` acts as a user, which also turns the
/// display on. Always over the mesh network. `folder` None = the user's own SSH setup, for the
/// command line.
pub(crate) fn keep_awake(folder: Option<&str>, host: &HostSettings) -> Result<(), String> {
    let cmd = ssh_command(folder, &host.id, SshRoute::Mesh)?;
    run(
        cmd,
        &address_of(host, SshRoute::Mesh)?,
        "caffeinate -u -t 1",
    )
}

fn ssh_command(folder: Option<&str>, host_id: &str, route: SshRoute) -> Result<Command, String> {
    let mut cmd = Command::new("/usr/bin/ssh");
    cmd.args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=5"]);
    let Some(folder) = folder else {
        return Ok(cmd);
    };
    // In the file of known hosts, other characters separate names or match several.
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
    if host_id.is_empty() || !host_id.chars().all(is_plain) {
        return Err(format!(
            "The host's id {host_id:?} can only have letters, digits, '-', '_' and '.'."
        ));
    }
    // Trust a new key only in the mesh network, which has proved who answers. A stranger at a wrong
    // outside address would otherwise take the place of the host. Always refuse a changed key.
    let new_keys = match route {
        SshRoute::Mesh => "accept-new",
        SshRoute::Outside => "yes",
    };
    // No personal config, keys, agent or known hosts.
    cmd.args(["-F", "/dev/null", "-i", &key_path(folder)]);
    for option in [
        "IdentitiesOnly=yes",
        "IdentityAgent=none",
        "GlobalKnownHostsFile=/dev/null",
        // Quoted, because ssh reads a space as the start of a second file name.
        &format!("UserKnownHostsFile=\"{folder}/known_hosts\""),
        &format!("StrictHostKeyChecking={new_keys}"),
        // One key for each host, whatever its address: another machine at one of them is refused.
        &format!("HostKeyAlias={host_id}"),
    ] {
        cmd.args(["-o", option]);
    }
    Ok(cmd)
}

/// `command` is fixed text, never input.
fn run(mut cmd: Command, to: &SshAddress, command: &str) -> Result<(), String> {
    if let Some(port) = to.port {
        cmd.args(["-p", &port.to_string()]);
    }
    cmd.args(["--", &to.destination, command]);
    let out = run_limited(&mut cmd, SSH_LIMIT)
        .map_err(|e| format!("cannot run ssh: {e}"))?
        .ok_or_else(|| format!("{to}: ssh did not finish in time"))?;
    if out.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&out.stderr);
    let hint = match text.contains("host key is known for") {
        true => " Log in once over the mesh network first, so that Pilotlight knows this host.",
        false => "",
    };
    Err(format!("SSH login to {to} failed: {}{hint}", text.trim()))
}

fn key_path(folder: &str) -> String {
    format!("{folder}/id_ed25519")
}

fn keygen(args: &[&str]) -> Result<String, String> {
    let out = run_limited(Command::new("/usr/bin/ssh-keygen").args(args), KEYGEN_LIMIT)
        .map_err(|e| format!("cannot run ssh-keygen: {e}"))?
        .ok_or("ssh-keygen did not finish in time")?;
    if !out.status.success() {
        let text = String::from_utf8_lossy(&out.stderr);
        return Err(format!("ssh-keygen: {}", text.trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TestDir;

    #[test]
    fn creates_one_key_and_keeps_it() {
        let dir = TestDir::new();
        let folder = dir.path("new/ssh");
        let public = ensure_ssh_key(folder.clone()).unwrap();
        assert!(public.starts_with("ssh-ed25519 "), "{public}");
        assert_eq!(public.lines().count(), 1);

        let key = format!("{folder}/id_ed25519");
        let mode = |p: &str| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&folder), mode(&key)), (0o700, 0o600));

        let private = std::fs::read(&key).unwrap();
        assert_eq!(ensure_ssh_key(folder.clone()).unwrap(), public);
        // A lost public key comes back from the private one.
        std::fs::remove_file(format!("{key}.pub")).unwrap();
        let again = ensure_ssh_key(folder).unwrap();
        assert_eq!(again.split(' ').nth(1), public.split(' ').nth(1));
        assert_eq!(std::fs::read(&key).unwrap(), private);
    }

    #[test]
    fn says_why_the_key_cannot_be_created() {
        let dir = TestDir::new();
        std::fs::write(dir.path("file"), "").unwrap();
        let e = ensure_ssh_key(dir.path("file/ssh")).unwrap_err();
        assert!(e.to_string().contains("file/ssh"), "{e}");
    }

    /// No second try at the other address: an action may have started already.
    #[test]
    fn a_failed_login_names_the_one_address_it_used() {
        let dir = TestDir::new();
        let folder = dir.path("ssh");
        ensure_ssh_key(folder.clone()).unwrap();
        // Hangs up at once, so ssh fails.
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        std::thread::spawn(move || server.incoming().for_each(drop));
        let host = HostSettings {
            id: "1".into(),
            ssh_name: Some("me@mesh.invalid".into()),
            outside_address: Some(format!("127.0.0.1:{port}")),
            ..Default::default()
        };
        let check = |route| {
            let result = check_ssh(folder.clone(), host.clone(), route);
            result.unwrap_err().to_string()
        };
        let e = check(SshRoute::Outside);
        assert!(e.contains(&format!("me@127.0.0.1, port {port}")), "{e}");
        assert!(!e.contains("mesh.invalid"), "{e}");
        let e = check(SshRoute::Mesh);
        assert!(e.contains("me@mesh.invalid"), "{e}");
        assert!(!e.contains("127.0.0.1"), "{e}");
    }

    /// Asks the real ssh how it reads the options.
    #[test]
    fn a_host_key_belongs_to_the_host_not_to_its_address() {
        for (route, new_keys) in [(SshRoute::Mesh, "accept-new"), (SshRoute::Outside, "true")] {
            let mut cmd = ssh_command(Some("/a folder"), "AB-1", route).unwrap();
            let out = cmd.args(["-G", "home.example.com"]).output().unwrap();
            let text = String::from_utf8_lossy(&out.stdout).to_lowercase();
            let strict = format!("stricthostkeychecking {new_keys}");
            for line in ["hostkeyalias ab-1", &strict] {
                assert!(text.lines().any(|l| l == line), "{line}: {text}");
            }
        }
        for id in ["", "*", "a b", "a,b"] {
            assert!(
                ssh_command(Some("/a folder"), id, SshRoute::Mesh).is_err(),
                "{id:?}"
            );
        }
    }
}
