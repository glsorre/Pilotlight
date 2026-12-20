//! Tailscale, through its command-line tool.

use super::{Mesh, Reached, Via};
use crate::status::{is_shared, is_tunnel, route_to};
use crate::wake::run_limited;
use std::net::IpAddr;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

/// One ping first, so that "relayed" shows at once. Two more if nothing answered.
const FIRST_PINGS: [u32; 2] = [1, 2];
/// More pings after a relayed answer: after a quiet period Tailscale answers over DERP until it
/// has found the direct path again.
const MORE_PINGS: u32 = 12;
const QUICK_PINGS: u32 = 3;
const ANSWER_LIMIT: Duration = Duration::from_secs(5);
/// Mac App Store and standalone app, then the installer's link and Homebrew.
const PLACES: [&str; 3] = [
    "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
    "/usr/local/bin/tailscale",
    "/opt/homebrew/bin/tailscale",
];

struct Tailscale {
    program: String,
}

/// A Mac app does not get the shell's PATH, so look in the usual places.
pub(super) fn start(configured: Option<&str>) -> Arc<dyn Mesh> {
    let found = || {
        PLACES
            .into_iter()
            .find(|p| std::path::Path::new(p).exists())
    };
    let program = configured.or_else(found).unwrap_or("tailscale").to_string();
    Arc::new(Tailscale { program })
}

/// Also what the relay and the host agent check, without this interface.
pub(crate) fn is_tailscale(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => is_shared(v),
        IpAddr::V6(v) => v.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
    }
}

impl Tailscale {
    /// On the Mac the app and the CLI are one binary: the variable picks the CLI.
    fn command(&self) -> Command {
        let mut cmd = Command::new(&self.program);
        cmd.env("TAILSCALE_BE_CLI", "1");
        cmd
    }

    /// Stops at the first direct pong, or after `count` pings.
    fn ping(&self, device: &str, count: u32) -> Result<String, String> {
        let mut cmd = self.command();
        cmd.args(["ping", "-c", &count.to_string(), "--timeout", "2s", device]);
        // Each ping takes at most 2 s, plus 1 s before the next.
        let limit = Duration::from_secs(3 * u64::from(count) + 3);
        let out = run_limited(&mut cmd, limit)
            .map_err(|e| format!("cannot run {}: {e}", self.program))?
            .ok_or("`tailscale ping` hung")?;
        // The exit code is 1 for a relayed-only answer, so only the text counts.
        Ok(format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ))
    }
}

impl Mesh for Tailscale {
    fn name(&self) -> &'static str {
        "Tailscale"
    }

    fn probe(&self, device: &str, on_progress: &dyn Fn(Reached)) -> Result<Reached, String> {
        let mut text = String::new();
        for count in FIRST_PINGS {
            text = self.ping(device, count)?;
            if parse_ping(&text).is_some() {
                break;
            }
        }
        let Some(first) = parse_ping(&text) else {
            let last = text.lines().rev().find(|l| !l.trim().is_empty());
            return Err(format!("Tailscale: {}", last.unwrap_or("no output").trim()));
        };
        if first.via != Via::Relayed {
            return Ok(first);
        }
        on_progress(first.clone());
        let more = self.ping(device, MORE_PINGS).unwrap_or_default();
        Ok(parse_ping(&more).unwrap_or(first))
    }

    fn quick_look(&self, device: &str) -> Option<Reached> {
        parse_ping(&self.ping(device, QUICK_PINGS).ok()?)
    }

    /// One ping, killed if it outlives its own --timeout (the CLI can hang).
    fn answers(&self, device: &str) -> Result<Result<(), String>, String> {
        // --until-direct=false: a DERP pong also counts as awake.
        let mut cmd = self.command();
        cmd.args(["ping", "-c", "1", "--timeout", "2s"]);
        cmd.args(["--until-direct=false", device]);
        let out = run_limited(&mut cmd, ANSWER_LIMIT)
            .map_err(|e| format!("cannot run {}: {e}", self.program))?;
        let Some(out) = out else {
            return Ok(Err(format!(
                "`{} ping` hung, killed after {}s",
                self.program,
                ANSWER_LIMIT.as_secs()
            )));
        };
        if out.status.success() {
            return Ok(Ok(()));
        }
        let text = String::from_utf8_lossy(&out.stdout).to_string()
            + &String::from_utf8_lossy(&out.stderr);
        Ok(Err(text.trim().to_string()))
    }

    fn owns(&self, ip: IpAddr) -> bool {
        is_tailscale(ip)
    }

    /// The one that leads to Tailscale's service address.
    fn interface(&self) -> Option<String> {
        route_to(IpAddr::from([100, 100, 100, 100]))
            .map(|r| r.interface)
            .filter(|i| is_tunnel(i) || i.starts_with("tailscale"))
    }
}

/// The last pong in `tailscale ping` output: later pongs have the settled route.
fn parse_ping(out: &str) -> Option<Reached> {
    let line = out.lines().rev().find(|l| l.starts_with("pong from "))?;
    let (via, _) = line.rsplit_once(" via ")?.1.split_once(" in ")?;
    let via = if via.starts_with("DERP(") || via.starts_with("peer-relay(") {
        Via::Relayed
    } else {
        let ip = via.rsplit_once(':')?.0.trim_matches(['[', ']']);
        Via::Direct(ip.split('%').next()?.parse().ok()?)
    };
    Some(Reached {
        via,
        detail: line.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn reads_the_last_pong() {
        let via = |s| parse_ping(s).map(|r| r.via);
        // Formats seen with Tailscale 1.106.6; names and addresses replaced.
        let settled = "pong from host (100.64.0.1) via DERP(fra) in 61ms\n\
            ping \"100.64.0.1\" timed out\n\
            pong from host (100.64.0.1) via 192.168.1.10:41641 in 6ms\n";
        assert_eq!(via(settled), Some(Via::Direct(ip("192.168.1.10"))));
        assert_eq!(
            via("pong from host (100.64.0.1) via [2001:db8::1]:41641 in 68ms"),
            Some(Via::Direct(ip("2001:db8::1")))
        );
        let derp = "pong from host (100.64.0.1) via DERP(fra) in 50ms\ndirect connection not established\n";
        assert_eq!(via(derp), Some(Via::Relayed));
        // Format from the Tailscale source, not seen live.
        assert_eq!(
            via("pong from host (100.64.0.1) via peer-relay(192.0.2.1:7777:vni:1) in 9ms"),
            Some(Via::Relayed)
        );
        assert_eq!(via("ping \"100.64.0.1\" timed out\nno reply\n"), None);
    }
}
