//! Wake-from-away spike: magic packet, relay request check, tailnet wait.
//! Throwaway code (AGENTS.md §2.2).

use std::net::{IpAddr, UdpSocket};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

pub const MAX_REQUEST: usize = 64;
const PING_LIMIT: Duration = Duration::from_secs(5);

#[derive(Debug, Default)]
pub struct Config {
    pub listen: Option<String>,
    pub allow: Vec<IpAddr>,
    pub relay: Option<String>,
    pub broadcast: Option<String>,
    pub tailscale: Option<String>,
    pub ssh_host: Option<String>,
    pub host_lan: Option<String>,
    pub vscode_app: Option<String>,
    /// name -> MAC (relay) or tailnet name (client)
    pub hosts: Vec<(String, String)>,
    /// name -> SSH name of the target (client; keep-awake after a Mac dark wake)
    pub ssh: Vec<(String, String)>,
    /// name -> LAN address (client; optional hint for the connection status)
    pub lan: Vec<(String, IpAddr)>,
    /// name -> SSH address outside Tailscale, `name:port` (client)
    pub address: Vec<(String, String)>,
    pub relay_lan: Option<IpAddr>,
}

impl Config {
    pub fn parse(text: &str) -> Result<Config, String> {
        let mut c = Config::default();
        let ip = |v: &str, n: usize| {
            v.parse::<IpAddr>()
                .map_err(|e| format!("line {}: {e}", n + 1))
        };
        for (n, raw) in text.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (k, v) = line
                .split_once('=')
                .ok_or(format!("line {}: expected key = value", n + 1))?;
            let (k, v) = (k.trim(), v.trim().to_string());
            match k.split_whitespace().collect::<Vec<_>>()[..] {
                ["listen"] => c.listen = Some(v),
                ["relay"] => c.relay = Some(v),
                ["broadcast"] => c.broadcast = Some(v),
                ["tailscale"] => c.tailscale = Some(v),
                ["ssh_host"] => c.ssh_host = Some(v),
                ["host_lan"] => c.host_lan = Some(v),
                ["vscode_app"] => c.vscode_app = Some(v),
                ["allow"] => c.allow.push(ip(&v, n)?),
                ["host", name] => c.hosts.push((name.to_string(), v)),
                ["ssh", name] => c.ssh.push((name.to_string(), v)),
                ["address", name] => c.address.push((name.to_string(), v)),
                ["lan", name] => c.lan.push((name.to_string(), ip(&v, n)?)),
                ["relay_lan"] => c.relay_lan = Some(ip(&v, n)?),
                _ => return Err(format!("line {}: unknown key {k:?}", n + 1)),
            }
        }
        Ok(c)
    }

    pub fn load(path: &str) -> Result<Config, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
        Config::parse(&text).map_err(|e| format!("{path}: {e}"))
    }

    pub fn host(&self, name: &str) -> Option<&str> {
        self.hosts
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    pub fn ssh_for(&self, name: &str) -> Option<&str> {
        self.ssh
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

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

/// Trust boundary: the request names a host; the MAC comes only from config.
pub fn handle_request(line: &str, cfg: &Config) -> Result<[u8; 6], String> {
    if line.len() > MAX_REQUEST {
        return Err("request too long".into());
    }
    match line.split_whitespace().collect::<Vec<_>>()[..] {
        ["wake", name] => parse_mac(cfg.host(name).ok_or("unknown host")?),
        _ => Err("expected: wake <host>".into()),
    }
}

pub fn send_packet(mac: &[u8; 6], broadcast: &str) -> std::io::Result<()> {
    let sock = UdpSocket::bind("0.0.0.0:0")?;
    sock.set_broadcast(true)?;
    sock.send_to(&magic_packet(mac), broadcast)?;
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
fn ping_once(tailscale: &str, name: &str) -> Result<(bool, String), String> {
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

/// Polls `tailscale ping` until a pong or timeout. Returns elapsed time and the pong text.
pub fn wait_for_tailnet(
    tailscale: &str,
    name: &str,
    timeout: Duration,
) -> Result<(Duration, String), String> {
    let start = Instant::now();
    let mut last = String::new();
    let mut reported = Instant::now();
    while start.elapsed() < timeout {
        let (ok, text) = ping_once(tailscale, name)?;
        if ok {
            return Ok((start.elapsed(), text));
        }
        last = text;
        if reported.elapsed() >= Duration::from_secs(10) {
            println!(
                "  waiting for {name} ({}s): {last}",
                start.elapsed().as_secs()
            );
            reported = Instant::now();
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    Err(format!(
        "no pong from {name} after {}s; last: {last}",
        timeout.as_secs()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> Config {
        Config::parse("# relay\nlisten = 127.0.0.1:7777\nallow = 127.0.0.1\nhost laptop = aa:bb:cc:dd:ee:0f\nssh mac = my-mac\n").unwrap()
    }

    #[test]
    fn parses_config() {
        let c = cfg();
        assert_eq!(c.listen.as_deref(), Some("127.0.0.1:7777"));
        assert_eq!(c.allow, vec!["127.0.0.1".parse::<IpAddr>().unwrap()]);
        assert_eq!(c.host("laptop"), Some("aa:bb:cc:dd:ee:0f"));
        assert_eq!(c.ssh_for("mac"), Some("my-mac"));
        assert_eq!(c.ssh_for("laptop"), None);
        assert!(Config::parse("nonsense").is_err());
        assert!(Config::parse("bogus = 1").is_err());
    }

    #[test]
    fn hung_tailscale_cli_times_out() {
        use std::os::unix::fs::PermissionsExt;
        let path = std::env::temp_dir().join(format!("fake-tailscale-{}", std::process::id()));
        std::fs::write(&path, "#!/bin/sh\nexec sleep 30\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let start = Instant::now();
        let err =
            wait_for_tailnet(path.to_str().unwrap(), "x", Duration::from_secs(1)).unwrap_err();
        std::fs::remove_file(&path).unwrap();
        assert!(err.contains("hung"), "{err}");
        assert!(start.elapsed() < Duration::from_secs(15));
    }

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

    #[test]
    fn checks_requests() {
        let c = cfg();
        assert_eq!(
            handle_request("wake laptop\n", &c),
            Ok([0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0x0f])
        );
        assert!(handle_request("wake mac\n", &c).is_err());
        assert!(handle_request("wake aa:bb:cc:dd:ee:0f\n", &c).is_err());
        assert!(handle_request("wake laptop extra\n", &c).is_err());
        assert!(handle_request(&format!("wake {}", "x".repeat(64)), &c).is_err());
    }
}
