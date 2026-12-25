//! Which address of a host the app uses for SSH: quick actions (issue #11), and reading a host without a
//! host agent (issue #88). The one in the mesh network, or the one
//! outside it. Only chooses an address: never changes the network.

use crate::settings::{is_argument, name_and_port, HostSettings};
use crate::status::Path;
use crate::CoreError;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "snake_case")]
pub enum SshRoute {
    Mesh,
    Outside,
}

/// Where `ssh` connects to.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct SshAddress {
    /// `name` or `user@name`.
    pub destination: String,
    /// None = the usual one.
    pub port: Option<u16>,
}

impl std::fmt::Display for SshAddress {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.destination)?;
        match self.port {
            Some(port) => write!(f, ", port {port}"),
            None => Ok(()),
        }
    }
}

/// The user's override. Only a host with an outside address has a choice, so without one a saved
/// override does not count.
#[uniffi::export]
pub fn ssh_route_override(host: HostSettings) -> Option<SshRoute> {
    host.outside_address.and(host.ssh_route)
}

/// The route that a quick action uses now. `path`: the connection status, None = still checking.
/// None = no route: the host does not answer, or that is not known yet.
#[uniffi::export]
pub fn active_ssh_route(host: HostSettings, path: Option<Path>) -> Option<SshRoute> {
    let automatic = || match path? {
        Path::Lan | Path::TailscaleDirect | Path::TailscaleRelayed => Some(SshRoute::Mesh),
        Path::OtherVpn | Path::Internet => Some(SshRoute::Outside),
        Path::Unreachable | Path::Asleep { .. } => None,
    };
    ssh_route_override(host).or_else(automatic)
}

/// The address behind a route, for the user.
#[uniffi::export]
pub fn ssh_address(host: HostSettings, route: SshRoute) -> Result<String, CoreError> {
    Ok(address_of(&host, route)?.to_string())
}

/// The SSH name is the address in the mesh network. Outside it, only its user name counts.
pub(crate) fn address_of(host: &HostSettings, route: SshRoute) -> Result<SshAddress, String> {
    let ssh_name = host.ssh_name.as_deref().filter(|n| is_argument(n));
    let ssh_name = ssh_name.ok_or("The SSH name is missing or wrong.")?;
    if route == SshRoute::Mesh {
        return Ok(SshAddress {
            destination: ssh_name.to_string(),
            port: None,
        });
    }
    let address = host.outside_address.as_deref().and_then(name_and_port);
    let (name, port) = address.ok_or("The outside SSH address is missing or not name:port.")?;
    // ssh wants an IPv6 address without the brackets.
    let name = name.trim_matches(['[', ']']);
    Ok(SshAddress {
        destination: match ssh_name.rsplit_once('@') {
            Some((user, _)) => format!("{user}@{name}"),
            None => name.to_string(),
        },
        port: Some(port),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;

    fn host() -> HostSettings {
        HostSettings {
            id: "1".into(),
            name: "laptop".into(),
            tailnet_name: "laptop".into(),
            ssh_name: Some("me@laptop".into()),
            outside_address: Some("home.example.com:2222".into()),
            ..Default::default()
        }
    }

    const ASLEEP: Path = Path::Asleep {
        since: SystemTime::UNIX_EPOCH,
    };

    #[test]
    fn automatic_follows_the_connection_status() {
        let cases = [
            (Some(Path::Lan), Some(SshRoute::Mesh)),
            (Some(Path::TailscaleDirect), Some(SshRoute::Mesh)),
            (Some(Path::TailscaleRelayed), Some(SshRoute::Mesh)),
            (Some(Path::OtherVpn), Some(SshRoute::Outside)),
            (Some(Path::Internet), Some(SshRoute::Outside)),
            (Some(Path::Unreachable), None),
            (Some(ASLEEP), None),
            // Still checking.
            (None, None),
        ];
        for (path, route) in cases {
            assert_eq!(active_ssh_route(host(), path), route, "{path:?}");
        }
    }

    #[test]
    fn an_override_stays_active_whatever_the_status() {
        for route in [SshRoute::Mesh, SshRoute::Outside] {
            let host = HostSettings {
                ssh_route: Some(route),
                ..host()
            };
            for path in [Some(Path::Lan), Some(Path::Unreachable), Some(ASLEEP), None] {
                let active = active_ssh_route(host.clone(), path);
                assert_eq!(active, Some(route), "{path:?}");
            }
        }
    }

    /// The app shows no picker then, so the user could not clear it.
    #[test]
    fn an_override_needs_an_outside_address() {
        let host = HostSettings {
            ssh_route: Some(SshRoute::Outside),
            outside_address: None,
            ..host()
        };
        assert_eq!(ssh_route_override(host.clone()), None);
        let route = active_ssh_route(host, Some(Path::Lan));
        assert_eq!(route, Some(SshRoute::Mesh));
    }

    #[test]
    fn the_outside_address_takes_the_user_from_the_ssh_name() {
        let at = |ssh_name: &str, outside: &str, route| {
            let host = HostSettings {
                ssh_name: Some(ssh_name.into()),
                outside_address: Some(outside.into()),
                ..host()
            };
            address_of(&host, route).map(|t| (t.destination, t.port))
        };
        let (mesh, outside) = (SshRoute::Mesh, SshRoute::Outside);
        let to = |destination: &str, port| Ok((destination.to_string(), port));
        let home = "home.example.com:2222";
        assert_eq!(at("me@laptop", home, mesh), to("me@laptop", None));
        assert_eq!(
            at("me@laptop", home, outside),
            to("me@home.example.com", Some(2222))
        );
        assert_eq!(
            at("laptop", home, outside),
            to("home.example.com", Some(2222))
        );
        assert_eq!(
            at("me@laptop", "[2001:db8::1]:22", outside),
            to("me@2001:db8::1", Some(22))
        );
        // The Test buttons pass settings that are not saved yet, so not checked either.
        for (ssh_name, address, route) in [
            ("-oProxyCommand=x", home, mesh),
            ("-oProxyCommand=x@laptop", home, outside),
            ("laptop", "-oProxyCommand=x:22", outside),
            ("laptop", "home.example.com", outside),
        ] {
            assert!(
                at(ssh_name, address, route).is_err(),
                "{ssh_name} {address}"
            );
        }
    }
}
