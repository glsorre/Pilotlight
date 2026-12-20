//! Traffic of the default interface and of Tailscale's. Never added up: Tailscale's traffic also
//! passes through the default interface.

use super::{reading, Plugin, VitalsReading, VitalsValue};
use crate::mesh::tailscale::is_tailscale;
use std::ffi::OsStr;
use std::time::Instant;
use sysinfo::Networks;

struct Network {
    networks: Networks,
    read: Instant,
}

pub fn start() -> Result<Box<dyn Plugin>, String> {
    let networks = Networks::new_with_refreshed_list().map_err(|e| e.to_string())?;
    Ok(Box::new(Network {
        networks,
        read: Instant::now(),
    }))
}

impl Plugin for Network {
    fn read(&mut self) -> Result<Vec<VitalsReading>, String> {
        self.networks.refresh(true);
        let seconds = self.read.elapsed().as_secs_f64();
        self.read = Instant::now();

        let tailscale = tailscale_interface();
        // Both are the same if all traffic goes through an exit node.
        let default = default_interface().filter(|name| Some(name) != tailscale.as_ref());
        let shown = [
            default.map(|name| (name.clone(), name)),
            tailscale.map(|name| (name, "Tailscale".into())),
        ];
        let mut readings = Vec::new();
        for (interface, name) in shown.into_iter().flatten() {
            let Some(data) = self.networks.get(OsStr::new(&interface)) else {
                continue;
            };
            let speed = |n: u64| VitalsValue::BytesPerSecond((n as f64 / seconds) as u64);
            readings.extend([
                reading(format!("{name}: download"), speed(data.received())),
                reading(format!("{name}: upload"), speed(data.transmitted())),
                reading(
                    format!("{name}: received in total"),
                    VitalsValue::Bytes(data.total_received()),
                ),
                reading(
                    format!("{name}: sent in total"),
                    VitalsValue::Bytes(data.total_transmitted()),
                ),
            ]);
        }
        match readings.is_empty() {
            true => Err("no interface with a default route".into()),
            false => Ok(readings),
        }
    }
}

fn tailscale_interface() -> Option<String> {
    let all = if_addrs::get_if_addrs().ok()?;
    let found = all.into_iter().find(|i| is_tailscale(i.ip()));
    found.map(|i| i.name)
}

#[cfg(target_os = "linux")]
fn default_interface() -> Option<String> {
    parse_routes(&std::fs::read_to_string("/proc/net/route").ok()?)
}

/// The interface of the default route with the lowest metric, from `/proc/net/route`.
#[cfg(any(target_os = "linux", test))]
fn parse_routes(text: &str) -> Option<String> {
    let default = |line: &str| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let [name, destination, _, _, _, _, metric, mask, ..] = fields[..] else {
            return None;
        };
        let metric: u32 = metric.parse().ok()?;
        (destination == "00000000" && mask == "00000000").then(|| (metric, name.to_string()))
    };
    text.lines().filter_map(default).min().map(|(_, name)| name)
}

#[cfg(target_os = "macos")]
fn default_interface() -> Option<String> {
    // An address for documentation, so only the default route leads there. Nothing is sent.
    crate::status::route_to([192, 0, 2, 1].into()).map(|r| r.interface)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_default_route_that_linux_prefers() {
        let head =
            "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\tMTU\tWindow\tIRTT\n";
        let lan = "eth0\t0001A8C0\t00000000\t0001\t0\t0\t100\t00FFFFFF\t0\t0\t0\n";
        let wifi = "wlan0\t00000000\t0101A8C0\t0003\t0\t0\t600\t00000000\t0\t0\t0\n";
        let cable = "eth0\t00000000\t0101A8C0\t0003\t0\t0\t100\t00000000\t0\t0\t0\n";
        assert_eq!(
            parse_routes(&[head, wifi, cable, lan].concat()).unwrap(),
            "eth0"
        );
        assert_eq!(parse_routes(&[head, wifi, lan].concat()).unwrap(), "wlan0");
        assert_eq!(parse_routes(&[head, lan].concat()), None);
    }
}
