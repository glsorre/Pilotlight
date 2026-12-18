//! How the Mac reaches a host right now (issue #3). Only observes: never changes the network.

use crate::wake::{run_limited, tailscale_cmd};
use std::io::Read;
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::process::Command;
use std::time::Duration;

const FIRST_PINGS: u32 = 3;
/// More pings when the first ones were all relayed: after a quiet period Tailscale answers
/// over DERP until it has found the direct path again.
const MORE_PINGS: u32 = 10;
const ROUTE_LIMIT: Duration = Duration::from_secs(2);
const CONNECT_LIMIT: Duration = Duration::from_secs(3);
const ADDRESS_LIMIT: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Path {
    Lan,
    TailscaleDirect,
    TailscaleRelayed,
    OtherVpn,
    Internet,
    /// Not "asleep": that needs a sleep notice from the host agent.
    Unreachable,
}

impl std::fmt::Display for Path {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            Path::Lan => "LAN",
            Path::TailscaleDirect => "Tailscale direct",
            Path::TailscaleRelayed => "Tailscale relayed",
            Path::OtherVpn => "other VPN",
            Path::Internet => "internet",
            Path::Unreachable => "unreachable",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub path: Path,
    /// The evidence behind `path`.
    pub detail: String,
}

#[derive(Debug, PartialEq, Eq)]
enum Via {
    Direct(IpAddr),
    Relayed,
}

/// Route of the last pong in `tailscale ping` output: later pongs have the settled route.
fn parse_ping(out: &str) -> Option<(Via, &str)> {
    let line = out.lines().rev().find(|l| l.starts_with("pong from "))?;
    let (via, _) = line.rsplit_once(" via ")?.1.split_once(" in ")?;
    if via.starts_with("DERP(") || via.starts_with("peer-relay(") {
        return Some((Via::Relayed, line));
    }
    let ip = via.rsplit_once(':')?.0.trim_matches(['[', ']']);
    let ip = ip.split('%').next()?.parse().ok()?;
    Some((Via::Direct(ip), line))
}

#[derive(Debug, PartialEq, Eq)]
struct Route {
    interface: String,
    /// No gateway in between: the address is on the Mac's own network segment.
    on_link: bool,
}

/// Reads `route -n get` (macOS) or `ip -o route get` (Linux) output.
fn parse_route(out: &str) -> Option<Route> {
    let words: Vec<&str> = out.split_whitespace().collect();
    let after = |keys: [&str; 2]| {
        let i = words.iter().position(|w| keys.contains(w))?;
        words.get(i + 1).copied()
    };
    Some(Route {
        interface: after(["interface:", "dev"])?.to_string(),
        on_link: after(["gateway:", "via"]).is_none(),
    })
}

fn route_to(ip: IpAddr) -> Option<Route> {
    let ip_text = ip.to_string();
    let mut cmd;
    if cfg!(target_os = "macos") {
        cmd = Command::new("/sbin/route");
        let family = if ip.is_ipv6() { "-inet6" } else { "-inet" };
        cmd.args(["-n", "get", family, &ip_text]);
    } else {
        cmd = Command::new("ip");
        cmd.args(["-o", "route", "get", &ip_text]);
    }
    let out = run_limited(&mut cmd, ROUTE_LIMIT).ok()??;
    parse_route(&String::from_utf8_lossy(&out.stdout))
}

fn is_tailscale(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.octets()[0] == 100 && (64..128).contains(&v.octets()[1]),
        IpAddr::V6(v) => v.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
    }
}

fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            !(v.is_private()
                || v.is_loopback()
                || v.is_link_local()
                || v.is_unspecified()
                || is_tailscale(ip))
        }
        IpAddr::V6(v) => v.segments()[0] & 0xe000 == 0x2000,
    }
}

fn is_tunnel(interface: &str) -> bool {
    ["utun", "tun", "tap", "wg", "ppp", "ipsec"]
        .iter()
        .any(|p| interface.starts_with(p))
}

fn classify_pong(via: &Via, lan: Option<IpAddr>, route: Option<&Route>) -> Path {
    match via {
        Via::Relayed => Path::TailscaleRelayed,
        // Tailscale has proved who answered, so a match here is the host itself, not a
        // stranger with the same address. The route check also covers IPv6 and DHCP changes.
        Via::Direct(ip)
            if lan == Some(*ip) || route.is_some_and(|r| r.on_link && !is_tunnel(&r.interface)) =>
        {
            Path::Lan
        }
        Via::Direct(_) => Path::TailscaleDirect,
    }
}

/// For an SSH address that answers while Tailscale does not reach the host.
fn classify_address(ip: IpAddr, route: Option<&Route>, tailscale_if: Option<&str>) -> Path {
    let vpn = route
        .is_some_and(|r| is_tunnel(&r.interface) && Some(r.interface.as_str()) != tailscale_if);
    if is_tailscale(ip) {
        Path::Unreachable
    } else if vpn {
        Path::OtherVpn
    } else if is_public(ip) {
        Path::Internet
    } else {
        // A private address on the local network: could be someone else's machine.
        Path::Unreachable
    }
}

/// Stops at the first direct pong, or after `count` pings.
fn ping(tailscale: &str, name: &str, count: u32) -> Result<String, String> {
    let mut cmd = tailscale_cmd(tailscale);
    cmd.args(["ping", "-c", &count.to_string(), "--timeout", "2s", name]);
    // Each ping takes at most 2 s, plus 1 s before the next.
    let limit = Duration::from_secs(3 * u64::from(count) + 3);
    let out = run_limited(&mut cmd, limit)
        .map_err(|e| format!("cannot run {tailscale}: {e}"))?
        .ok_or("`tailscale ping` hung")?;
    // The exit code is 1 for a relayed-only answer, so only the text counts.
    Ok(format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    ))
}

/// "Relayed" counts only after a longer look for a direct path.
fn ping_until_settled(
    mut ping: impl FnMut(u32) -> Result<String, String>,
) -> Result<String, String> {
    let first = ping(FIRST_PINGS)?;
    if !matches!(parse_ping(&first), Some((Via::Relayed, _))) {
        return Ok(first);
    }
    match ping(MORE_PINGS) {
        Ok(more) if parse_ping(&more).is_some() => Ok(more),
        _ => Ok(first),
    }
}

/// Asks Tailscale only. Err = no pong, with the reason.
pub fn probe_tailnet(tailscale: &str, name: &str, lan: Option<IpAddr>) -> Result<Status, String> {
    let text = ping_until_settled(|count| ping(tailscale, name, count))?;
    let Some((via, line)) = parse_ping(&text) else {
        let last = text.lines().rev().find(|l| !l.trim().is_empty());
        return Err(format!("Tailscale: {}", last.unwrap_or("no output").trim()));
    };
    let route = match via {
        Via::Direct(ip) => route_to(ip),
        Via::Relayed => None,
    };
    Ok(Status {
        path: classify_pong(&via, lan, route.as_ref()),
        detail: line.to_string(),
    })
}

fn ssh_answers(addr: &SocketAddr) -> bool {
    let Ok(mut s) = TcpStream::connect_timeout(addr, CONNECT_LIMIT) else {
        return false;
    };
    let mut banner = [0u8; 4];
    s.set_read_timeout(Some(CONNECT_LIMIT)).is_ok()
        && s.read_exact(&mut banner).is_ok()
        && &banner == b"SSH-"
}

fn probe_address(address: &str) -> Result<Status, String> {
    let addr = address
        .to_socket_addrs()
        .map_err(|e| format!("{address}: {e}"))?
        .next()
        .ok_or(format!("{address}: no address"))?;
    if !ssh_answers(&addr) {
        return Err(format!("{address}: no SSH answer"));
    }
    let route = route_to(addr.ip());
    // Tailscale's own interface is the one that leads to its service address.
    let tailscale_if = route_to(IpAddr::from([100, 100, 100, 100]))
        .map(|r| r.interface)
        .filter(|i| is_tunnel(i) || i.starts_with("tailscale"));
    let interface = route.as_ref().map_or("unknown", |r| r.interface.as_str());
    match classify_address(addr.ip(), route.as_ref(), tailscale_if.as_deref()) {
        Path::Unreachable => Err(format!(
            "{address} answers on {interface}, but nothing proves it is the host"
        )),
        path => Ok(Status {
            path,
            detail: format!("{address} answers on {interface}"),
        }),
    }
}

/// `address` = the host's SSH address outside Tailscale, as `name:port`.
pub fn probe(tailscale: &str, name: &str, lan: Option<IpAddr>, address: Option<&str>) -> Status {
    let no_pong = match probe_tailnet(tailscale, name, lan) {
        Ok(s) => return s,
        Err(e) => e,
    };
    let unreachable = |detail| Status {
        path: Path::Unreachable,
        detail,
    };
    let Some(address) = address.map(String::from) else {
        return unreachable(no_pong);
    };
    // In a thread, because a DNS lookup has no time limit of its own.
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(probe_address(&address)));
    match rx.recv_timeout(ADDRESS_LIMIT) {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => unreachable(format!("{no_pong}; {e}")),
        Err(_) => unreachable(format!("{no_pong}; SSH address check timed out")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    fn route(interface: &str, on_link: bool) -> Route {
        Route {
            interface: interface.into(),
            on_link,
        }
    }

    #[test]
    fn reads_the_last_pong() {
        let via = |s| parse_ping(s).map(|(v, _)| v);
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

    #[test]
    fn looks_longer_before_saying_relayed() {
        const DERP: &str = "pong from host (100.64.0.1) via DERP(fra) in 94ms";
        const DIRECT: &str = "pong from host (100.64.0.1) via 192.168.1.10:41641 in 1ms";
        let settle = |first: &str, more: Result<&str, &str>| {
            let mut calls = 0;
            let text = ping_until_settled(|count| {
                calls += 1;
                if count == FIRST_PINGS {
                    Ok(first.to_string())
                } else {
                    more.map(String::from).map_err(String::from)
                }
            });
            (text.unwrap(), calls)
        };
        assert_eq!(settle(DERP, Ok(DIRECT)), (DIRECT.into(), 2));
        assert_eq!(settle(DERP, Ok(DERP)), (DERP.into(), 2));
        assert_eq!(settle(DERP, Ok("no reply")), (DERP.into(), 2));
        assert_eq!(settle(DERP, Err("hung")), (DERP.into(), 2));
        // Direct or no answer: no second look.
        assert_eq!(settle(DIRECT, Err("unused")), (DIRECT.into(), 1));
        assert_eq!(settle("no reply", Err("unused")), ("no reply".into(), 1));
    }

    #[test]
    fn reads_routes() {
        let mac_lan = "   route to: 192.168.1.10\ndestination: 192.168.1.10\n  interface: en0\n      flags: <UP,HOST,DONE>\n";
        let mac_far = "   route to: 192.0.2.1\ndestination: default\n    gateway: 192.168.1.1\n  interface: en0\n";
        assert_eq!(parse_route(mac_lan), Some(route("en0", true)));
        assert_eq!(parse_route(mac_far), Some(route("en0", false)));
        let linux_lan = "192.168.1.10 dev eth0 src 192.168.1.2 uid 1000 \\    cache";
        let linux_far = "192.0.2.1 via 192.168.1.1 dev eth0 src 192.168.1.2 uid 1000";
        assert_eq!(parse_route(linux_lan), Some(route("eth0", true)));
        assert_eq!(parse_route(linux_far), Some(route("eth0", false)));
        assert_eq!(parse_route("route: not in table"), None);
    }

    /// Runs the real routing tool of this system.
    #[test]
    fn asks_the_system_for_a_route() {
        let r = route_to(ip("127.0.0.1")).unwrap();
        assert!(r.interface.starts_with("lo"), "{r:?}");
        assert!(r.on_link, "{r:?}");
    }

    #[test]
    fn classifies_pongs() {
        let near = Via::Direct(ip("192.168.1.10"));
        let v6 = Via::Direct(ip("2001:db8::1"));
        let (link, far) = (route("en0", true), route("en0", false));
        assert_eq!(classify_pong(&near, None, Some(&link)), Path::Lan);
        assert_eq!(classify_pong(&v6, None, Some(&link)), Path::Lan);
        assert_eq!(classify_pong(&v6, None, Some(&far)), Path::TailscaleDirect);
        // Reached through another VPN's tunnel: not the LAN.
        let tunnel = route("utun4", true);
        assert_eq!(
            classify_pong(&near, None, Some(&tunnel)),
            Path::TailscaleDirect
        );
        // Home LAN with several segments: the configured address decides.
        let lan = Some(ip("192.168.1.10"));
        assert_eq!(classify_pong(&near, lan, Some(&far)), Path::Lan);
        assert_eq!(
            classify_pong(&Via::Relayed, lan, None),
            Path::TailscaleRelayed
        );
    }

    #[test]
    fn classifies_addresses() {
        let c = |a, i| classify_address(ip(a), Some(&route(i, false)), Some("utun3"));
        assert_eq!(c("10.0.0.5", "utun4"), Path::OtherVpn);
        assert_eq!(c("8.8.8.8", "en0"), Path::Internet);
        // Tailscale exit node: still the internet, not another VPN.
        assert_eq!(c("8.8.8.8", "utun3"), Path::Internet);
        // Another network with the same address range.
        assert_eq!(c("192.168.1.10", "en0"), Path::Unreachable);
        assert_eq!(c("100.64.0.1", "utun3"), Path::Unreachable);
    }
}
