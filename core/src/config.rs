//! What the hand-edited files of the relay and the host agent share: `key = value` lines, and who
//! may connect. Both listen only on a Tailscale address and answer only listed ones.

use crate::mesh::tailscale::is_tailscale;
use std::net::{IpAddr, SocketAddr};

#[derive(Debug)]
pub struct Access {
    pub listen: SocketAddr,
    pub allow: Vec<IpAddr>,
}

impl Access {
    /// Reads `listen` and `allow`. `other` gets the words of every other key, and its value.
    pub(crate) fn parse(
        text: &str,
        mut other: impl FnMut(&[&str], &str) -> Result<(), String>,
    ) -> Result<Access, String> {
        let (mut listen, mut allow) = (None, Vec::new());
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
                    ["allow"] => {
                        allow.push(parse_allow(value)?);
                        Ok(())
                    }
                    ref key => other(key, value),
                }
            };
            parse_line().map_err(|e| format!("line {}: {e}", n + 1))?;
        }
        if allow.is_empty() {
            return Err("there is no allow line, so nobody could connect".into());
        }
        Ok(Access {
            listen: listen.ok_or("there is no listen line")?,
            allow,
        })
    }
}

pub(crate) fn unknown_key(key: &[&str]) -> String {
    format!("unknown key {:?}", key.join(" "))
}

pub(crate) fn read(path: &str) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))
}

pub(crate) fn set_once<T>(slot: &mut Option<T>, value: T) -> Result<(), String> {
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
