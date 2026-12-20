//! How the Mac reaches a host right now (issue #3). Only observes: never changes the network.

use crate::settings::{is_argument, HostSettings, RelaySettings};
use crate::wake::{run_limited, tailscale_cmd};
use crate::CoreError;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// One ping first, so that "relayed" shows at once. Two more if nothing answered.
const FIRST_PINGS: [u32; 2] = [1, 2];
/// More pings after a relayed answer: after a quiet period Tailscale answers over DERP until it
/// has found the direct path again.
const MORE_PINGS: u32 = 12;
const QUICK_PINGS: u32 = 3;
/// Mac App Store and standalone app, then the installer's link and Homebrew.
const TAILSCALE_PLACES: [&str; 3] = [
    "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
    "/usr/local/bin/tailscale",
    "/opt/homebrew/bin/tailscale",
];
const ROUTE_LIMIT: Duration = Duration::from_secs(2);
const CONNECT_LIMIT: Duration = Duration::from_secs(3);
const MAX_ANSWER: u64 = 256;
const ADDRESS_LIMIT: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Path {
    Lan,
    TailscaleDirect,
    TailscaleRelayed,
    OtherVpn,
    Internet,
    /// Does not answer. `check_host` cannot tell why.
    Unreachable,
    /// Announced its sleep at `since`, and its agent has not said hello again. Only from `HostWatch`.
    Asleep {
        since: SystemTime,
    },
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
            Path::Asleep { .. } => "asleep",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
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
pub(crate) struct Route {
    pub interface: String,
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

pub(crate) fn route_to(ip: IpAddr) -> Option<Route> {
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

pub(crate) fn is_tailscale(ip: IpAddr) -> bool {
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

pub(crate) fn is_tunnel(interface: &str) -> bool {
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

/// Asks Tailscale only. Err = no pong, with the reason. "Relayed" is final only after a longer
/// look for a direct path; until then it goes to `on_progress`.
pub fn probe_tailnet(
    tailscale: &str,
    name: &str,
    lan: Option<IpAddr>,
    on_progress: impl Fn(Status),
) -> Result<Status, String> {
    if !is_argument(name) {
        return Err("The Tailscale name is missing or wrong.".into());
    }
    let mut text = String::new();
    for count in FIRST_PINGS {
        text = ping(tailscale, name, count)?;
        if parse_ping(&text).is_some() {
            break;
        }
    }
    let Some(first) = tailnet_status(&text, lan) else {
        let last = text.lines().rev().find(|l| !l.trim().is_empty());
        return Err(format!("Tailscale: {}", last.unwrap_or("no output").trim()));
    };
    if first.path != Path::TailscaleRelayed {
        return Ok(first);
    }
    on_progress(first.clone());
    let more = ping(tailscale, name, MORE_PINGS).unwrap_or_default();
    Ok(tailnet_status(&more, lan).unwrap_or(first))
}

/// A short look, for a decision that can wait a few seconds. None = no pong.
pub(crate) fn quick_path(tailscale: &str, name: &str, lan: Option<IpAddr>) -> Option<Path> {
    let text = ping(tailscale, name, QUICK_PINGS).ok()?;
    Some(tailnet_status(&text, lan)?.path)
}

fn tailnet_status(ping_output: &str, lan: Option<IpAddr>) -> Option<Status> {
    let (via, line) = parse_ping(ping_output)?;
    let route = match via {
        Via::Direct(ip) => route_to(ip),
        Via::Relayed => None,
    };
    Some(Status {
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
    let addr = resolve(address)?;
    if is_tailscale(addr.ip()) {
        return Err(format!(
            "{address} is a Tailscale address. Enter one outside Tailscale, or leave the field empty."
        ));
    }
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

/// Hears about a state that may still change.
#[uniffi::export(with_foreign)]
pub trait CheckListener: Send + Sync {
    fn on_progress(&self, status: Status);
}

/// Takes up to a minute in the worst case: call it off the main thread.
#[uniffi::export]
pub fn check_host(
    tailscale: Option<String>,
    host: HostSettings,
    listener: Arc<dyn CheckListener>,
) -> Status {
    let unreachable = |detail| Status {
        path: Path::Unreachable,
        detail,
    };
    let no_pong = match probe_tailnet(
        &tailscale_path(tailscale.as_deref()),
        &host.tailnet_name,
        parse_lan(&host.lan_address),
        |s| listener.on_progress(s),
    ) {
        Ok(s) => return s,
        Err(e) => e,
    };
    match host.outside_address.map(check_outside_address) {
        None => unreachable(no_pong),
        Some(Ok(s)) => s,
        Some(Err(e)) => unreachable(format!("{no_pong}; {e}")),
    }
}

/// Runs in a thread, because a DNS lookup has no time limit of its own.
pub(crate) fn limited<T: Send + 'static>(
    check: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(check()));
    let result = rx.recv_timeout(ADDRESS_LIMIT);
    result.map_err(|_| "The check timed out".to_string())?
}

pub(crate) fn resolve(address: &str) -> Result<SocketAddr, String> {
    address
        .to_socket_addrs()
        .map_err(|e| format!("{address}: {e}"))?
        .next()
        .ok_or(format!("{address}: no address"))
}

/// The Mac is on the home LAN if it reaches a host or the relay over the LAN. False also covers
/// "nothing at home answered": there is no proof either way.
#[uniffi::export]
pub fn on_home_lan(paths: Vec<Path>) -> bool {
    paths.contains(&Path::Lan)
}

/// Reaches the relay over the LAN, so the Mac is home. A short look: ask again later.
#[uniffi::export]
pub fn relay_on_lan(tailscale: Option<String>, relay: RelaySettings) -> bool {
    let lan = parse_lan(&relay.lan_address);
    let path = quick_path(
        &tailscale_path(tailscale.as_deref()),
        relay_name(&relay),
        lan,
    );
    path == Some(Path::Lan)
}

/// Only the host's SSH address outside Tailscale, as `name:port`.
#[uniffi::export]
pub fn check_outside_address(address: String) -> Result<Status, CoreError> {
    Ok(limited(move || probe_address(&address))?)
}

/// Reaches the relay over Tailscale, then asks it something that wakes nothing: the answer proves
/// that the relay runs and allows this Mac.
#[uniffi::export]
pub fn check_relay(tailscale: Option<String>, relay: RelaySettings) -> Result<Status, CoreError> {
    let status = probe_relay(&tailscale_path(tailscale.as_deref()), &relay)?;
    let address = relay.address;
    // The relay refuses every request other than `wake <host>`.
    match ask_relay(&address, "test") {
        Ok(_) => Ok(status),
        Err(RelayError::Refused(e)) => Err(e.into()),
        Err(RelayError::Down(e)) => {
            Err(format!("The device answers, but the relay program does not: {e}").into())
        }
    }
}

/// Asks Tailscale only, not the relay itself.
pub fn probe_relay(tailscale: &str, relay: &RelaySettings) -> Result<Status, String> {
    let lan = parse_lan(&relay.lan_address);
    probe_tailnet(tailscale, relay_name(relay), lan, |_| {})
}

/// The relay's address without the port.
pub(crate) fn relay_name(relay: &RelaySettings) -> &str {
    let address = &relay.address;
    address.rsplit_once(':').map_or(address, |(name, _)| name)
}

#[derive(Debug)]
pub(crate) enum RelayError {
    /// No connection, or no answer in time.
    Down(String),
    /// Something answered, but not as a relay that allows this Mac.
    Refused(String),
}

/// Sends one line and returns the relay's answer: `ok` or `err <reason>`.
pub(crate) fn ask_relay(address: &str, request: &str) -> Result<String, RelayError> {
    let (to, line) = (address.to_string(), format!("{request}\n"));
    // Ok(Err) = refused.
    let answer = limited(move || {
        let down = |e: std::io::Error| format!("{to}: {e}");
        let mut s = TcpStream::connect_timeout(&resolve(&to)?, CONNECT_LIMIT).map_err(down)?;
        s.set_read_timeout(Some(CONNECT_LIMIT)).map_err(down)?;
        let mut answer = String::new();
        let read = s
            .write_all(line.as_bytes())
            .and_then(|_| BufReader::new(s.take(MAX_ANSWER)).read_line(&mut answer));
        match read {
            Ok(n) if n > 0 => Ok(Ok(answer.trim().to_string())),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                Err(format!("{to} did not answer in time"))
            }
            Err(e) if e.kind() == ErrorKind::InvalidData => Ok(Ok(String::new())),
            _ => Ok(Err("The relay closed the connection. This Mac's Tailscale IP is probably not in its allow list.".to_string())),
        }
    });
    let answer = answer
        .map_err(RelayError::Down)?
        .map_err(RelayError::Refused)?;
    if answer == "ok" || answer.starts_with("err ") {
        return Ok(answer);
    }
    Err(RelayError::Refused(format!(
        "{address} is not a Pilotlight relay."
    )))
}

pub fn parse_lan(address: &Option<String>) -> Option<IpAddr> {
    address.as_deref()?.parse().ok()
}

/// A Mac app does not get the shell's PATH, so look in the usual places.
pub fn tailscale_path(configured: Option<&str>) -> String {
    let found = || {
        TAILSCALE_PLACES
            .into_iter()
            .find(|p| std::path::Path::new(p).exists())
    };
    configured.or_else(found).unwrap_or("tailscale").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TestDir;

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

    /// Runs `check_host` against a fake `tailscale`. `$3` is the number of pings asked for.
    /// The script can see the progress reports as lines in `$REPORTS`.
    fn check_with(script: &str) -> (Vec<Path>, Status) {
        struct Reports(std::sync::Mutex<Vec<Path>>, String);
        impl CheckListener for Reports {
            fn on_progress(&self, status: Status) {
                self.0.lock().unwrap().push(status.path);
                std::fs::write(&self.1, "reported").unwrap();
            }
        }
        let dir = TestDir::new();
        let file = dir.path("reports");
        let script = format!("REPORTS='{file}'\nDERP='{DERP}'\nDIRECT='{DIRECT}'\n{script}");
        let host = HostSettings {
            tailnet_name: "host".into(),
            lan_address: Some("192.168.1.10".into()),
            ..Default::default()
        };
        let reports = Arc::new(Reports(Default::default(), file));
        let tailscale = dir.script("tailscale", &script);
        let status = check_host(Some(tailscale), host, reports.clone());
        let seen = reports.0.lock().unwrap().clone();
        (seen, status)
    }

    const DERP: &str = "pong from host (100.64.0.1) via DERP(fra) in 94ms";
    const DIRECT: &str = "pong from host (100.64.0.1) via 192.168.1.10:41641 in 1ms";

    #[test]
    fn reports_relayed_at_once_then_corrects_it() {
        // The direct path turns up only after "relayed" was reported.
        let (seen, status) =
            check_with(r#"if [ -e "$REPORTS" ]; then echo "$DIRECT"; else echo "$DERP"; fi"#);
        assert_eq!(seen, [Path::TailscaleRelayed], "{status:?}");
        assert_eq!(status.path, Path::Lan);
    }

    #[test]
    fn stays_relayed_without_a_direct_path() {
        let (seen, status) = check_with(r#"echo "$DERP"; exit 1"#);
        assert_eq!(seen, [Path::TailscaleRelayed], "{status:?}");
        assert_eq!(status.path, Path::TailscaleRelayed);
        // The longer look gets no answer at all: the first one still counts.
        let (_, status) = check_with(r#"[ -e "$REPORTS" ] || echo "$DERP""#);
        assert_eq!(status.path, Path::TailscaleRelayed);
    }

    #[test]
    fn a_direct_answer_needs_no_progress_report() {
        let (seen, status) = check_with(r#"echo "$DIRECT""#);
        assert_eq!((seen.len(), status.path), (0, Path::Lan));
        // One lost ping does not make a host unreachable.
        let (seen, status) = check_with(r#"[ "$3" = 1 ] && echo timeout || echo "$DIRECT""#);
        assert_eq!((seen.len(), status.path), (0, Path::Lan));
    }

    #[test]
    fn says_why_a_host_is_unreachable() {
        let (seen, status) = check_with("echo no reply");
        assert_eq!((seen.len(), status.path), (0, Path::Unreachable));
        assert!(status.detail.contains("no reply"), "{}", status.detail);
    }

    #[test]
    fn explains_a_tailscale_address_in_the_wrong_field() {
        let e = check_outside_address("100.64.0.1:22".into()).unwrap_err();
        assert!(e.to_string().contains("is a Tailscale address"), "{e}");
    }

    /// "Test" buttons check settings that are not saved yet, so not validated either.
    #[test]
    fn never_passes_a_name_as_an_option() {
        let dir = TestDir::new();
        let tailscale = dir.script("tailscale", &format!("echo '{DIRECT}'"));
        let relay = RelaySettings {
            address: "--help:7777".into(),
            lan_address: None,
        };
        let e = check_relay(Some(tailscale), relay).unwrap_err();
        assert!(e.to_string().contains("name"), "{e}");
    }

    #[test]
    fn relay_check_tells_a_relay_from_a_refusal() {
        use std::io::{BufRead, BufReader};
        let dir = TestDir::new();
        let tailscale = dir.script("tailscale", &format!("echo '{DIRECT}'"));
        let check = |answer: &'static str| {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let relay = RelaySettings {
                address: listener.local_addr().unwrap().to_string(),
                lan_address: Some("192.168.1.10".into()),
            };
            let server = std::thread::spawn(move || {
                let mut s = listener.accept().unwrap().0;
                let mut line = String::new();
                if !answer.is_empty() {
                    BufReader::new(&s).read_line(&mut line).unwrap();
                    s.write_all(answer.as_bytes()).unwrap();
                }
                line
            });
            let result = check_relay(Some(tailscale.clone()), relay);
            (result.map_err(|e| e.to_string()), server.join().unwrap())
        };
        let (result, request) = check("err expected: wake <host>\n");
        assert_eq!(result.unwrap().path, Path::Lan);
        assert!(!request.contains("wake"), "{request}");
        // Dropped without an answer, as for a peer that is not on the list.
        assert!(check("").0.unwrap_err().contains("allow list"));
        assert!(check("HTTP/1.1 400\n")
            .0
            .unwrap_err()
            .contains("not a Pilotlight relay"));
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
