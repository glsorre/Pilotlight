//! Pilotlight's own SSH key. The sandboxed app cannot read `~/.ssh`, so it uses nothing from there.

use crate::settings::HostSettings;
use crate::ssh_route::{address_of, SshAddress, SshRoute};
use crate::wake::run_limited;
use crate::CoreError;
use std::hash::{BuildHasher, Hasher};
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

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

/// One line for the user's shell, in a terminal app on the Mac: `ssh` with a terminal, with Pilotlight's
/// own key and known hosts, that runs `remote` on the host. `remote` goes to the host's login shell,
/// which can be any shell: keep it to plain words and single quotes. Needs `ensure_ssh_key` first.
pub(crate) fn terminal_line(
    folder: &str,
    host: &HostSettings,
    route: SshRoute,
    remote: &str,
) -> Result<String, String> {
    let mut cmd = ssh_command(Some(folder), &host.id, route)?;
    let to = address_of(host, route)?;
    cmd.args([
        "-t",
        "-o",
        "ServerAliveInterval=5",
        "-o",
        "ServerAliveCountMax=3",
    ]);
    if let Some(port) = to.port {
        cmd.args(["-p", &port.to_string()]);
    }
    cmd.args(["--", &to.destination, remote]);
    let mut words = vec![cmd.get_program().to_string_lossy().into_owned()];
    words.extend(cmd.get_args().map(|a| a.to_string_lossy().into_owned()));
    let quoted: Vec<_> = words.iter().map(|w| quote_word(w)).collect();
    Ok(quoted.join(" "))
}

/// One word for the user's shell: sh, zsh, bash or fish. Plain words stay as they are.
fn quote_word(word: &str) -> String {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "-_./=:@,+".contains(c);
    match !word.is_empty() && word.chars().all(is_plain) {
        true => word.into(),
        false => format!("'{}'", word.replace('\'', r"'\''")),
    }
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
    Err(login_failed(to, &String::from_utf8_lossy(&out.stderr)))
}

fn login_failed(to: &SshAddress, stderr: &str) -> String {
    let hint = match stderr.contains("host key is known for") {
        true => " Log in once over the mesh network first, so that Pilotlight knows this host.",
        false => "",
    };
    format!("SSH login to {to} failed: {}{hint}", stderr.trim())
}

/// How a script on a host ended. The texts are for the user.
#[derive(Debug, PartialEq)]
pub(crate) enum Script {
    /// It ran to its end.
    Finished { success: bool, output: String },
    /// The host never got the script, so nothing ran.
    NotStarted(String),
    /// The host got the script, but its end is unknown.
    Lost(String),
}

/// Runs a script for `sh` on the host, once. Never tries again: it may have started already.
/// `limit` counts from the login. Needs `ensure_ssh_key` first.
pub(crate) fn run_script(
    folder: &str,
    host: &HostSettings,
    route: SshRoute,
    script: &str,
    limit: Duration,
) -> Script {
    let prepare = || {
        Ok((
            ssh_command(Some(folder), &host.id, route)?,
            address_of(host, route)?,
        ))
    };
    let (mut cmd, to) = match prepare() {
        Ok(ready) => ready,
        Err(e) => return Script::NotStarted(e),
    };
    // Notices a dead connection within about 15 s.
    cmd.args(["-o", "ServerAliveInterval=5", "-o", "ServerAliveCountMax=3"]);
    // A connection of its own, so that ending it ends no other.
    cmd.args(["-S", "none"]);
    if let Some(port) = to.port {
        cmd.args(["-p", &port.to_string()]);
    }
    cmd.args(["--", &to.destination, WAIT_FOR_SCRIPT]);
    send_script(cmd, &to, script, limit)
}

const READY: &str = "\npilotlight-ready\n";
/// The user's own shell reads this, and it need not be like `sh`. The empty line ends what its
/// start-up files may have written.
const WAIT_FOR_SCRIPT: &str = "echo; echo pilotlight-ready; exec sh";

/// `cmd` starts `WAIT_FOR_SCRIPT` on the host. The script is sent only after the host said that it
/// is ready, so without that it certainly did not run.
fn send_script(mut cmd: Command, to: &SshAddress, script: &str, limit: Duration) -> Script {
    let child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(e) => return Script::NotStarted(format!("cannot run ssh: {e}")),
    };
    let (sender, received) = channel();
    forward(child.stdout.take().unwrap(), false, sender.clone());
    forward(child.stderr.take().unwrap(), true, sender);
    let mut stdin = child.stdin.take();

    // Random, so that the output of the script cannot contain it.
    let random = std::collections::hash_map::RandomState::new();
    let end = format!("pilotlight-end-{:x}", random.build_hasher().finish());
    // In a function: a script that arrives only in part must not run at all.
    let script =
        format!("main() {{\n{script}\n}}\nmain </dev/null\nprintf '\\n%s %s\\n' {end} \"$?\"\n");
    let end = format!("\n{end} ");

    let (mut output, mut errors) = (Vec::new(), Vec::new());
    let mut deadline = Instant::now() + SSH_LIMIT;
    let result = loop {
        match received.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok((true, bytes)) => errors.extend(bytes),
            Ok((false, bytes)) => output.extend(bytes),
            Err(e) => {
                let errors = String::from_utf8_lossy(&errors);
                let is_sent = stdin.is_none();
                break match (is_sent, e) {
                    (false, RecvTimeoutError::Disconnected) => {
                        Script::NotStarted(login_failed(to, &errors))
                    }
                    (false, RecvTimeoutError::Timeout) => {
                        Script::NotStarted(format!("{to}: no SSH login within the time limit"))
                    }
                    (true, RecvTimeoutError::Disconnected) => {
                        let text = format!("The connection to {to} was lost. {}", errors.trim());
                        Script::Lost(text.trim_end().into())
                    }
                    (true, RecvTimeoutError::Timeout) => {
                        Script::Lost(format!("{to} did not finish within the time limit."))
                    }
                };
            }
        }
        if let (Some(at), Some(pipe)) = (find(&output, READY), &mut stdin) {
            output.drain(..at + READY.len());
            deadline = Instant::now() + limit;
            // From here on it may run, even if not all of it could be written.
            let _ = pipe.write_all(script.as_bytes());
            stdin = None;
        }
        if let (Some(at), None) = (find(&output, &end), &stdin) {
            let status = &output[at + end.len()..];
            if status.contains(&b'\n') {
                break Script::Finished {
                    success: status.starts_with(b"0\n"),
                    output: String::from_utf8_lossy(&output[..at]).into(),
                };
            }
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    result
}

/// Reads all the time, so that a full pipe never stops `ssh`.
fn forward(mut pipe: impl Read + Send + 'static, is_error: bool, to: Sender<(bool, Vec<u8>)>) {
    std::thread::spawn(move || {
        let mut part = [0; 8192];
        while let Ok(n @ 1..) = pipe.read(&mut part) {
            if to.send((is_error, part[..n].to_vec())).is_err() {
                break;
            }
        }
    });
}

fn find(bytes: &[u8], text: &str) -> Option<usize> {
    bytes.windows(text.len()).position(|w| w == text.as_bytes())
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

    #[test]
    fn the_terminal_line_is_the_same_ssh_as_the_quick_actions() {
        let host = HostSettings {
            id: "AB-1".into(),
            ssh_name: Some("me@host".into()),
            outside_address: Some("home.example.com:2222".into()),
            ..Default::default()
        };
        let line = terminal_line("/a folder", &host, SshRoute::Mesh, "sh -c 'x'").unwrap();
        assert!(line.starts_with("/usr/bin/ssh -o BatchMode=yes "), "{line}");
        for part in [
            " -i '/a folder/id_ed25519' ",
            " -o 'UserKnownHostsFile=\"/a folder/known_hosts\"' ",
            " -o HostKeyAlias=AB-1 ",
            " -t ",
        ] {
            assert!(line.contains(part), "{part}: {line}");
        }
        assert!(line.ends_with(r" -- me@host 'sh -c '\''x'\'''"), "{line}");
        let line = terminal_line("/k", &host, SshRoute::Outside, "true").unwrap();
        assert!(
            line.ends_with(" -p 2222 -- me@home.example.com true"),
            "{line}"
        );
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

    /// A local shell in the place of `ssh`. `before` runs first, like the user's start-up files.
    fn send(before: &str, script: &str, limit: Duration) -> Script {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", &format!("{before}\n{WAIT_FOR_SCRIPT}")]);
        let to = SshAddress {
            destination: "me@laptop".into(),
            port: None,
        };
        send_script(cmd, &to, script, limit)
    }

    const LONG: Duration = Duration::from_secs(20);

    #[test]
    fn a_script_returns_its_output_and_whether_it_worked() {
        let finished = |success, output: &str| Script::Finished {
            success,
            output: output.into(),
        };
        let result = send("printf welcome", "echo 'a  b'", LONG);
        assert_eq!(result, finished(true, "a  b\n"));
        let result = send("", "printf no; return 3", LONG);
        assert_eq!(result, finished(false, "no"));
        // More than fits in a pipe. And a program that reads its input must not get the script.
        let result = send("", "cat; head -c 300000 /dev/zero | tr '\\0' x", LONG);
        assert_eq!(result, finished(true, &"x".repeat(300_000)));
    }

    #[test]
    fn without_a_login_the_script_does_not_run() {
        let dir = TestDir::new();
        let file = dir.path("ran");
        let script = format!("touch '{file}'");
        let result = send("echo 'Permission denied' >&2; exit 255", &script, LONG);
        let text = "SSH login to me@laptop failed: Permission denied";
        assert_eq!(result, Script::NotStarted(text.into()));
        assert!(!std::path::Path::new(&file).exists());
    }

    #[test]
    fn a_lost_connection_is_no_result_and_no_second_try() {
        let dir = TestDir::new();
        let file = dir.path("runs");
        let script = |then: &str| format!("echo once >> '{file}'; {then}");
        // The shell that stands for the connection ends in the middle of the script.
        let result = send("", &script("kill -9 $$"), LONG);
        assert!(matches!(result, Script::Lost(_)), "{result:?}");
        let result = send("", &script("sleep 3"), Duration::from_millis(500));
        assert!(matches!(result, Script::Lost(_)), "{result:?}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "once\nonce\n");
    }
}
