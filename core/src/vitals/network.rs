//! Traffic of the default interface and of Tailscale's. Never added up: Tailscale's traffic also
//! passes through the default interface.

use super::over_ssh::{Part, Reads};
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
            let speed = |n: u64| (n as f64 / seconds) as u64;
            readings.extend(traffic(
                &name,
                [speed(data.received()), speed(data.transmitted())],
                [data.total_received(), data.total_transmitted()],
            ));
        }
        match readings.is_empty() {
            true => Err(NO_ROUTE.into()),
            false => Ok(readings),
        }
    }
}

const NO_ROUTE: &str = "no interface with a default route";

/// Each: download, then upload.
fn traffic(name: &str, speed: [u64; 2], total: [u64; 2]) -> [VitalsReading; 4] {
    [
        reading(
            format!("{name}: download"),
            VitalsValue::BytesPerSecond(speed[0]),
        ),
        reading(
            format!("{name}: upload"),
            VitalsValue::BytesPerSecond(speed[1]),
        ),
        reading(
            format!("{name}: received in total"),
            VitalsValue::Bytes(total[0]),
        ),
        reading(
            format!("{name}: sent in total"),
            VitalsValue::Bytes(total[1]),
        ),
    ]
}

/// Tailscale's interface is the one with an address in Tailscale's own IPv6 range. Without IPv6, the
/// one with its usual name. No address leaves the host, the gateway's neither.
pub(super) const OVER_SSH: Part = Part {
    script: r#"
while read -r name to gateway others; do
  if [ "$to" = 00000000 ]; then echo "$name $to - $others"; fi
done < /proc/net/route
tailscale=$(grep '^fd7a115ca1e0' /proc/net/if_inet6 | sed 's/.* //' | head -n 1)
if [ -z "$tailscale" ] && [ -e /sys/class/net/tailscale0 ]; then tailscale=tailscale0; fi
if [ -n "$tailscale" ]; then echo "tailscale $tailscale"; fi
grep ':' /proc/net/dev
"#,
    is_rate: true,
    read: read_over_ssh,
};

fn read_over_ssh(reads: &Reads) -> Result<Vec<VitalsReading>, String> {
    let mut lines = reads.last.lines();
    let tailscale = lines.find_map(|l| l.strip_prefix("tailscale "));
    let default = parse_routes(reads.last).filter(|name| Some(name.as_str()) != tailscale);
    let shown = [
        default.as_deref().map(|name| (name, name)),
        tailscale.map(|name| (name, "Tailscale")),
    ];
    let mut readings = Vec::new();
    for (interface, name) in shown.into_iter().flatten() {
        let Some(now) = counters(reads.last, interface) else {
            continue;
        };
        // An interface that is new has no speed yet.
        let before = counters(reads.first, interface).unwrap_or(now);
        let speed = |i: usize| (now[i].saturating_sub(before[i]) as f64 / reads.seconds) as u64;
        readings.extend(traffic(name, [speed(0), speed(1)], now));
    }
    match readings.is_empty() {
        true => Err(NO_ROUTE.into()),
        false => Ok(readings),
    }
}

/// The bytes that an interface received and sent, from `/proc/net/dev`.
fn counters(text: &str, interface: &str) -> Option<[u64; 2]> {
    let of = |line: &str| {
        let (name, numbers) = line.rsplit_once(':')?;
        (name.trim() == interface).then(|| numbers.to_string())
    };
    let numbers = text.lines().find_map(of)?;
    let numbers: Vec<&str> = numbers.split_whitespace().collect();
    Some([
        numbers.first()?.parse().ok()?,
        numbers.get(8)?.parse().ok()?,
    ])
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

    #[test]
    fn speed_over_ssh_uses_the_time_between_two_reads() {
        let route = "eth0\t00000000\t0101A8C0\t0003\t0\t0\t100\t00000000\t0\t0\t0\n";
        let tailscale = "tailscale ts1\n";
        let first = "  eth0: 1000 1 0 0 0 0 0 0 500 1 0 0 0 0 0 0\n";
        let last = [
            route,
            tailscale,
            "    lo: 9 9 0 0 0 0 0 0 9 9 0 0 0 0 0 0\n",
            "  eth0:5000 1 0 0 0 0 0 0 700 1 0 0 0 0 0 0\n",
            "   ts1: 70 1 0 0 0 0 0 0 80 1 0 0 0 0 0 0\n",
        ]
        .concat();
        let reads = Reads {
            first,
            last: &last,
            seconds: 2.0,
        };
        let expected = [
            traffic("eth0", [2000, 100], [5000, 700]),
            // It was not there at the first read.
            traffic("Tailscale", [0, 0], [70, 80]),
        ];
        assert_eq!(read_over_ssh(&reads).unwrap(), expected.concat());
        assert!(read_over_ssh(&Reads { last: "", ..reads }).is_err());
    }
}
