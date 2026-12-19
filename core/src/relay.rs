//! The relay: `wake <host>` over TCP from an allowed peer -> magic packet on the home LAN.

use crate::status::is_tailscale;
use crate::wake::{parse_mac, send_packet};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, SocketAddrV4, TcpListener, TcpStream};
use std::time::Duration;

/// In bytes, with the line end.
const MAX_REQUEST: usize = 64;
/// The client explains this answer to the user.
pub(crate) const UNKNOWN_HOST: &str = "unknown host";
const READ_LIMIT: Duration = Duration::from_secs(2);
const DEFAULT_BROADCAST: &str = "255.255.255.255:9";

/// The relay's hand-edited file. The client has its own settings: see `settings.rs`.
#[derive(Debug)]
pub struct RelayConfig {
    pub listen: SocketAddr,
    pub allow: Vec<IpAddr>,
    pub broadcast: SocketAddrV4,
    /// name -> MAC
    pub hosts: Vec<(String, [u8; 6])>,
}

impl RelayConfig {
    /// Refuses everything that would make the relay unsafe or useless, so it shows at the start.
    pub fn parse(text: &str) -> Result<RelayConfig, String> {
        let (mut listen, mut broadcast) = (None, None);
        let (mut allow, mut hosts) = (Vec::new(), Vec::new());
        for (n, raw) in text.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut parse_line = || {
                let (key, value) = line.split_once('=').ok_or("expected key = value")?;
                let value = value.trim();
                match key.split_whitespace().collect::<Vec<_>>()[..] {
                    ["listen"] => set_once(&mut listen, parse_listen(value)?),
                    ["broadcast"] => set_once(&mut broadcast, parse_broadcast(value)?),
                    ["allow"] => {
                        allow.push(parse_allow(value)?);
                        Ok(())
                    }
                    ["host", name] => {
                        if "wake \n".len() + name.len() > MAX_REQUEST {
                            return Err(format!("the host name {name:?} is too long"));
                        }
                        if hosts.iter().any(|(n, _)| n == name) {
                            return Err(format!("there are two hosts called {name:?}"));
                        }
                        hosts.push((name.to_string(), parse_mac(value)?));
                        Ok(())
                    }
                    ["host", _, _, ..] => Err("a host name must have no spaces".to_string()),
                    _ => Err(format!("unknown key {:?}", key.trim())),
                }
            };
            parse_line().map_err(|e| format!("line {}: {e}", n + 1))?;
        }
        if allow.is_empty() {
            return Err("there is no allow line, so nobody could use the relay".into());
        }
        if hosts.is_empty() {
            return Err("there is no host line, so there is nothing to wake".into());
        }
        Ok(RelayConfig {
            listen: listen.ok_or("there is no listen line")?,
            allow,
            broadcast: match broadcast {
                Some(b) => b,
                None => parse_broadcast(DEFAULT_BROADCAST)?,
            },
            hosts,
        })
    }

    pub fn load(path: &str) -> Result<RelayConfig, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
        RelayConfig::parse(&text).map_err(|e| format!("{path}: {e}"))
    }
}

fn set_once<T>(slot: &mut Option<T>, value: T) -> Result<(), String> {
    match slot.replace(value) {
        None => Ok(()),
        Some(_) => Err("this key is already set above".into()),
    }
}

fn parse_listen(value: &str) -> Result<SocketAddr, String> {
    let address: SocketAddr = value
        .parse()
        .map_err(|_| format!("{value:?} must be an IP address and a port, like 100.64.0.1:7777"))?;
    if address.port() == 0 {
        return Err("the port must not be 0".into());
    }
    tailscale_only(address.ip())?;
    Ok(address)
}

fn parse_allow(value: &str) -> Result<IpAddr, String> {
    let ip = value
        .parse()
        .map_err(|_| format!("{value:?} is not an IP address"))?;
    tailscale_only(ip)?;
    Ok(ip)
}

fn tailscale_only(ip: IpAddr) -> Result<(), String> {
    if is_tailscale(ip) {
        return Ok(());
    }
    Err(format!("{ip} is not a Tailscale address"))
}

fn parse_broadcast(value: &str) -> Result<SocketAddrV4, String> {
    value.parse().map_err(|_| {
        format!("{value:?} must be an IPv4 address and a port, like {DEFAULT_BROADCAST}")
    })
}

/// Answers requests for as long as the program runs. `listener` is bound to `cfg.listen`.
// shortcut: one request at a time, so a stuck peer blocks the others for `READ_LIMIT`, or longer if
// it sends byte by byte. Only allowed peers can do that, so it is fine for one owner.
pub fn serve(listener: &TcpListener, cfg: &RelayConfig) {
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let Ok(peer) = stream.peer_addr().map(|a| a.ip()) else {
            continue;
        };
        if cfg.allow.contains(&peer) {
            answer(stream, peer, cfg);
        } else {
            println!("{peer} refused: not in the allow list");
        }
    }
}

fn answer(mut stream: TcpStream, peer: IpAddr, cfg: &RelayConfig) {
    let _ = stream.set_read_timeout(Some(READ_LIMIT));
    let mut line = String::new();
    // One byte more than allowed, to notice a request that is too long.
    let _ = BufReader::new((&stream).take(MAX_REQUEST as u64 + 1)).read_line(&mut line);
    let sent = requested_mac(&line, cfg)
        .and_then(|mac| send_packet(&mac, cfg.broadcast).map_err(|e| e.to_string()));
    let reply = match sent {
        Ok(()) => "ok".to_string(),
        Err(e) => format!("err {e}"),
    };
    println!("{peer} {:?} -> {reply}", line.trim());
    let _ = writeln!(stream, "{reply}");
}

/// Trust boundary: the request names a host; the MAC comes only from the config.
fn requested_mac(line: &str, cfg: &RelayConfig) -> Result<[u8; 6], String> {
    if line.len() > MAX_REQUEST {
        return Err("request too long".into());
    }
    let ["wake", name] = line.split_whitespace().collect::<Vec<_>>()[..] else {
        return Err("expected: wake <host>".into());
    };
    let host = cfg.hosts.iter().find(|(n, _)| n == name);
    host.map(|(_, mac)| *mac).ok_or(UNKNOWN_HOST.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::{ask_relay, RelayError};
    use std::net::UdpSocket;

    const GOOD: &str =
        "# relay\nlisten = 100.64.0.1:7777\nallow = 100.64.0.2\nhost laptop = aa:bb:cc:dd:ee:0f\n";

    #[test]
    fn the_example_file_is_a_valid_config() {
        RelayConfig::parse(include_str!("../../relay/relay.example.conf")).unwrap();
    }

    #[test]
    fn listens_only_on_a_tailscale_address() {
        let listen = |a: &str| RelayConfig::parse(&GOOD.replace("100.64.0.1:7777", a));
        for good in ["100.64.0.1:7777", "[fd7a:115c:a1e0::1]:7777"] {
            assert!(listen(good).is_ok(), "{good}");
        }
        for bad in [
            "0.0.0.0:7777",
            "[::]:7777",
            "127.0.0.1:7777",
            "192.168.1.2:7777",
            "100.128.0.1:7777",
            "203.0.113.1:7777",
        ] {
            let e = listen(bad).unwrap_err();
            assert!(e.contains("not a Tailscale address"), "{bad}: {e}");
        }
        // A name could point anywhere. Port 0 would be a different port at every start.
        for bad in ["relay:7777", "100.64.0.1", "100.64.0.1:0", ""] {
            assert!(listen(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn refuses_a_wrong_config_and_says_where() {
        for (from, to, expected) in [
            ("listen = 100.64.0.1:7777", "", "listen"),
            ("allow = 100.64.0.2", "", "allow"),
            ("host laptop = aa:bb:cc:dd:ee:0f", "", "host"),
            ("allow = 100.64.0.2", "allow = 192.168.1.3", "line 3"),
            ("allow = 100.64.0.2", "allow = mac", "line 3"),
            ("aa:bb:cc:dd:ee:0f", "aa:bb", "line 4"),
            ("host laptop", "host my laptop", "line 4"),
            ("# relay", "nonsense", "line 1"),
            ("# relay", "bogus = 1", "line 1"),
            ("# relay", "broadcast = 192.168.1.255", "line 1"),
            ("# relay", "listen = 100.64.0.9:7777", "line 2"),
            ("# relay", "host laptop = aa:bb:cc:dd:ee:01", "line 4"),
        ] {
            let text = GOOD.replace(from, to);
            let e = RelayConfig::parse(&text).expect_err(&text);
            assert!(e.contains(expected), "{expected}: {e}");
        }
    }

    #[test]
    fn refuses_a_host_name_that_no_request_can_carry() {
        let named = |n: usize| RelayConfig::parse(&GOOD.replace("laptop", &"x".repeat(n)));
        // 64 bytes: "wake ", the name and the line end.
        assert!(named(58).is_ok());
        assert!(named(59).unwrap_err().contains("line 4"));
    }

    /// Runs a relay that allows `allow`, sends it one request and returns the answer (None =
    /// refused without one) and the packet it sent, if any.
    fn ask(allow: &str, request: &str) -> (Option<String>, Option<Vec<u8>>) {
        let lan = UdpSocket::bind("127.0.0.1:0").unwrap();
        // A packet on loopback is there as soon as it is sent, and it is sent before the answer.
        lan.set_nonblocking(true).unwrap();
        let SocketAddr::V4(broadcast) = lan.local_addr().unwrap() else {
            unreachable!()
        };
        // Not a Tailscale address: the tests have none. `parse` is what refuses it.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let cfg = RelayConfig {
            listen: address,
            allow: vec![allow.parse().unwrap()],
            broadcast,
            ..RelayConfig::parse(GOOD).unwrap()
        };
        std::thread::spawn(move || serve(&listener, &cfg));
        let answer = match ask_relay(&address.to_string(), request) {
            Ok(answer) => Some(answer),
            Err(RelayError::Refused(_)) => None,
            Err(RelayError::Down(e)) => panic!("{e}"),
        };
        let mut packet = [0; 200];
        let packet = lan.recv(&mut packet).ok().map(|n| packet[..n].to_vec());
        (answer, packet)
    }

    const ME: &str = "127.0.0.1";

    #[test]
    fn wakes_a_configured_host_for_an_allowed_peer() {
        let (answer, packet) = ask(ME, "wake laptop");
        assert_eq!(answer.as_deref(), Some("ok"));
        let mut expected = vec![0xff; 6];
        expected.extend([0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0x0f].repeat(16));
        assert_eq!(packet, Some(expected));
    }

    #[test]
    fn refuses_a_peer_that_is_not_allowed() {
        assert_eq!(ask("100.64.0.2", "wake laptop"), (None, None));
    }

    #[test]
    fn refuses_a_wrong_request_and_sends_no_packet() {
        // Without the length limit, this one would wake the laptop. With the line end, 65 bytes.
        let too_long = format!("{:64}", "wake laptop");
        for (text, expected) in [
            ("wake mac", "err unknown host"),
            // Also the MAC address of a configured host.
            ("wake aa:bb:cc:dd:ee:0f", "err unknown host"),
            ("wake laptop aa:bb:cc:dd:ee:01", "err expected: wake <host>"),
            (&too_long, "err request too long"),
            ("test", "err expected: wake <host>"),
            ("", "err expected: wake <host>"),
        ] {
            let (answer, packet) = ask(ME, text);
            assert_eq!(answer.as_deref(), Some(expected), "{text:?}");
            assert_eq!(packet, None, "{text:?}");
        }
    }
}
