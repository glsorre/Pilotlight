//! Magic packet, one `tailscale ping`, and running commands with a time limit.

use socket2::{Domain, Socket, Type};
use std::net::ToSocketAddrs;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

const PING_LIMIT: Duration = Duration::from_secs(5);

pub fn parse_mac(s: &str) -> Result<[u8; 6], String> {
    let parts: Vec<&str> = s.split([':', '-']).collect();
    if parts.len() != 6 {
        return Err(format!("bad MAC {s:?}"));
    }
    let mut mac = [0u8; 6];
    for (b, p) in mac.iter_mut().zip(parts) {
        *b = u8::from_str_radix(p, 16).map_err(|_| format!("bad MAC {s:?}"))?;
    }
    Ok(mac)
}

pub fn magic_packet(mac: &[u8; 6]) -> Vec<u8> {
    let mut p = vec![0xFF; 6];
    for _ in 0..16 {
        p.extend_from_slice(mac);
    }
    p
}

pub fn send_packet(mac: &[u8; 6], broadcast: impl ToSocketAddrs) -> std::io::Result<()> {
    let to = broadcast.to_socket_addrs()?.next();
    let to = to.ok_or(std::io::ErrorKind::NotFound)?;
    // Not `UdpSocket`, which always binds: the sandbox check on the Mac sent without binding.
    let socket = Socket::new(Domain::for_address(to), Type::DGRAM, None)?;
    socket.set_broadcast(true)?;
    socket.send_to(&magic_packet(mac), &to.into())?;
    Ok(())
}

/// The Tailscale CLI. On the Mac the app and the CLI are one binary: the variable picks the CLI.
pub fn tailscale_cmd(tailscale: &str) -> Command {
    let mut cmd = Command::new(tailscale);
    cmd.env("TAILSCALE_BE_CLI", "1");
    cmd
}

/// Runs a command that prints little. Ok(None) = killed after `limit`.
pub fn run_limited(cmd: &mut Command, limit: Duration) -> std::io::Result<Option<Output>> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let start = Instant::now();
    while child.try_wait()?.is_none() {
        if start.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    child.wait_with_output().map(Some)
}

/// One `tailscale ping`, killed if it outlives its own --timeout (the CLI can hang).
pub(crate) fn ping_once(tailscale: &str, name: &str) -> Result<(bool, String), String> {
    // --until-direct=false: a DERP pong also counts as awake.
    let mut cmd = tailscale_cmd(tailscale);
    cmd.args(["ping", "-c", "1", "--timeout", "2s"]);
    cmd.args(["--until-direct=false", name]);
    let out =
        run_limited(&mut cmd, PING_LIMIT).map_err(|e| format!("cannot run {tailscale}: {e}"))?;
    let Some(out) = out else {
        return Ok((
            false,
            format!(
                "`{tailscale} ping` hung, killed after {}s",
                PING_LIMIT.as_secs()
            ),
        ));
    };
    let text =
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    Ok((out.status.success(), text.trim().to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_packet() {
        let mac = parse_mac("AA-BB-CC-DD-EE-0F").unwrap();
        let p = magic_packet(&mac);
        assert_eq!(p.len(), 102);
        assert_eq!(&p[..6], &[0xFF; 6]);
        assert_eq!(&p[96..], &mac);
        assert!(parse_mac("aa:bb:cc").is_err());
        assert!(parse_mac("zz:bb:cc:dd:ee:ff").is_err());
    }
}
