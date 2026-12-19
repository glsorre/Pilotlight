//! Pilotlight's own SSH key. The sandboxed app cannot read `~/.ssh`, so it uses nothing from there.

use crate::settings::is_argument;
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

/// Logs in to the host with Pilotlight's own key and runs `true`. Needs `ensure_ssh_key` first.
#[uniffi::export]
pub fn check_ssh(folder: String, ssh_name: String) -> Result<(), CoreError> {
    if !is_argument(&ssh_name) {
        return Err("The SSH name is missing or wrong.".to_string().into());
    }
    run(ssh_command(Some(&folder)), &ssh_name, "true")?;
    Ok(())
}

/// Makes a Mac that a wake packet woke stay awake: `-u` acts as a user, which also turns the
/// display on. `folder` None = the user's own SSH setup, for the command line.
pub(crate) fn keep_awake(folder: Option<&str>, ssh_name: &str) -> Result<(), String> {
    run(ssh_command(folder), ssh_name, "caffeinate -u -t 1")
}

fn ssh_command(folder: Option<&str>) -> Command {
    let mut cmd = Command::new("/usr/bin/ssh");
    cmd.args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=5"]);
    let Some(folder) = folder else { return cmd };
    // No personal config, keys, agent or known hosts.
    cmd.args(["-F", "/dev/null", "-i", &key_path(folder)]);
    for option in [
        "IdentitiesOnly=yes",
        "IdentityAgent=none",
        "GlobalKnownHostsFile=/dev/null",
        // Quoted, because ssh reads a space as the start of a second file name.
        &format!("UserKnownHostsFile=\"{folder}/known_hosts\""),
        // Trust the host's key the first time, refuse a changed one.
        "StrictHostKeyChecking=accept-new",
    ] {
        cmd.args(["-o", option]);
    }
    cmd
}

/// `command` is fixed text, never input.
fn run(mut cmd: Command, ssh_name: &str, command: &str) -> Result<(), String> {
    cmd.args(["--", ssh_name, command]);
    let out = run_limited(&mut cmd, SSH_LIMIT)
        .map_err(|e| format!("cannot run ssh: {e}"))?
        .ok_or_else(|| format!("{ssh_name}: ssh did not finish in time"))?;
    if out.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&out.stderr);
    // ssh names the host itself.
    Err(format!("SSH login failed: {}", text.trim()))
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
}
