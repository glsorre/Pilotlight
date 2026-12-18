//! Client: `pilotlight [--config <path>] wake <host>` | `status` | `vscode <host>`.
use pilotlight_core::settings::{load_settings, AppSettings, HostSettings};
use pilotlight_core::status::{
    check_host, on_home_lan, parse_lan, probe_relay, tailscale_path, CheckListener, Status,
};
use pilotlight_core::vscode;
use pilotlight_core::wake::wait_for_tailnet;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::{Duration, Instant};

const USAGE: &str = "usage: pilotlight [--config <path>] (wake <host> | status | vscode <host>)";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (path, rest) = match &args[..] {
        [flag, p, rest @ ..] if flag == "--config" => (p.as_str(), rest),
        rest => ("pilotlight.json", rest),
    };
    // For the app, no file yet is fine. Here it is a wrong path.
    if !std::path::Path::new(path).exists() {
        die(&format!("{path}: not found"));
    }
    let settings = load_settings(path.into()).unwrap_or_else(|e| die(&e.to_string()));
    let host = |name: &String| {
        let found = settings.hosts.iter().find(|h| h.name == *name);
        found.unwrap_or_else(|| die(&format!("unknown host {name:?} in {path}")))
    };
    match rest {
        [cmd, name] if cmd == "wake" => wake(&settings, host(name)),
        [cmd] if cmd == "status" => status(&settings),
        [cmd, name] if cmd == "vscode" => vscode_check(host(name)),
        _ => die(USAGE),
    }
}

struct NoProgress;
impl CheckListener for NoProgress {
    fn on_progress(&self, _: Status) {}
}

fn status(settings: &AppSettings) {
    let tailscale = tailscale_path(settings.tailscale.as_deref());
    let start = Instant::now();
    let (relay, hosts) = std::thread::scope(|s| {
        let relay = settings
            .relay
            .as_ref()
            .map(|r| s.spawn(|| probe_relay(&tailscale, r)));
        let hosts: Vec<_> = settings
            .hosts
            .iter()
            .map(|h| {
                let check =
                    || check_host(settings.tailscale.clone(), h.clone(), Arc::new(NoProgress));
                (&h.name, s.spawn(check))
            })
            .collect();
        (
            relay.map(|h| h.join().unwrap()),
            hosts
                .into_iter()
                .map(|(name, h)| (name, h.join().unwrap()))
                .collect::<Vec<_>>(),
        )
    });
    let relay_path = relay.iter().flatten().map(|s| s.path);
    let home = on_home_lan(
        hosts
            .iter()
            .map(|(_, s)| s.path)
            .chain(relay_path)
            .collect(),
    );
    println!("home LAN: {}", if home { "yes" } else { "not confirmed" });
    match relay {
        Some(Ok(s)) => println!("relay: {} [{}]", s.path, s.detail),
        Some(Err(e)) => println!("relay: unreachable [{e}]"),
        None => println!("relay: not configured"),
    }
    for (name, s) in hosts {
        println!("host {name}: {} [{}]", s.path, s.detail);
    }
    println!("took {:.1}s", start.elapsed().as_secs_f32());
}

fn vscode_check(host: &HostSettings) {
    let lan = parse_lan(&host.lan_address)
        .map(|ip| SocketAddr::new(ip, 22).to_string())
        .unwrap_or_else(|| die("the host needs a lan_address"));
    let ssh_host = host
        .ssh_name
        .as_deref()
        .unwrap_or_else(|| die("the host needs an ssh_name"));

    let home = vscode::on_home_lan(&lan);
    let net = if home { "home" } else { "away" };
    let reach = if home { "reachable" } else { "not reachable" };
    println!("network:   {net} ({lan} {reach})");

    let local = vscode::local_build(vscode::DEFAULT_APP).unwrap_or_else(|e| die(&e));
    println!("local:     VS Code {} ({})", local.version, local.commit);

    let update = match vscode::latest_update(&local) {
        Ok(None) => {
            println!("update:    none, up to date");
            None
        }
        Ok(Some((v, c))) => {
            println!("update:    {v} available ({c})");
            Some(c)
        }
        Err(e) => {
            println!("update:    unknown: {e}");
            None
        }
    };

    let report = |label: &str, s: &[String]| {
        let has = |c: &str| s.iter().any(|x| x == c);
        let now = if has(&local.commit) {
            "ready"
        } else {
            "will download"
        };
        let next = match &update {
            Some(c) if has(c) => "; update build already installed",
            Some(_) => "; update build not installed",
            None => "",
        };
        println!(
            "{label} {now} for {} on {ssh_host} ({} builds){next}",
            local.version,
            s.len()
        );
    };

    let servers = match vscode::host_servers(ssh_host) {
        Ok(s) => {
            report("server:   ", &s);
            Some(s)
        }
        Err(e) => {
            println!("server:    unknown: {e}");
            None
        }
    };
    // Outer None = skip (no Dev Containers volume); inner None = could not check.
    let containers = match vscode::container_servers(ssh_host) {
        Ok(Some(s)) => {
            report("container:", &s);
            Some(Some(s))
        }
        Ok(None) => {
            println!("container: no vscode volume on {ssh_host} (Dev Containers not used)");
            None
        }
        Err(e) => {
            println!("container: unknown: {e}");
            Some(None)
        }
    };

    let mut warned = false;
    let checks = [("ssh", Some(servers)), ("container", containers)];
    for (label, list) in checks {
        let Some(list) = list else { continue };
        if let Some(w) = vscode::warning(home, &local.commit, update.as_deref(), list.as_deref()) {
            println!("WARNING ({label}): {w}");
            warned = true;
        }
    }
    if !warned {
        println!("ok:        no warning");
    }
}

fn wake(settings: &AppSettings, host: &HostSettings) {
    let relay = settings
        .relay
        .as_ref()
        .map(|r| r.address.as_str())
        .unwrap_or_else(|| die("the settings need a relay"));
    let tailscale = tailscale_path(settings.tailscale.as_deref());
    let name = &host.name;

    let start = Instant::now();
    let mut s = connect(relay).unwrap_or_else(|e| {
        eprintln!("RELAY DOWN: cannot reach relay at {relay}: {e}");
        eprintln!(
            "  check: is the Pi on, is Tailscale up on it and here, is pilotlight-relay running?"
        );
        std::process::exit(2)
    });
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    let mut reply = String::new();
    let sent = writeln!(s, "wake {name}");
    if sent.is_err() || BufReader::new(&s).read_line(&mut reply).is_err() || reply.is_empty() {
        die(&format!(
            "RELAY NO ANSWER: relay at {relay} accepted the connection but sent no reply.\n  Most likely this client's tailnet IP is not in the relay's allow list.\n  check on the Pi: journalctl -u pilotlight-relay -n 20"
        ));
    }
    let reply = reply.trim();
    if reply != "ok" {
        die(&format!("relay refused: {reply}"));
    }
    println!(
        "relay {relay}: packet sent for {name} ({:.1}s)",
        start.elapsed().as_secs_f32()
    );

    match wait_for_tailnet(&tailscale, &host.tailnet_name, Duration::from_secs(180)) {
        Ok((_, pong)) => println!(
            "{name} awake on tailnet after {:.1}s: {pong}",
            start.elapsed().as_secs_f32()
        ),
        Err(e) => die(&format!("TIMEOUT: {e}")),
    }

    // A Mac woken by a magic packet is in dark wake and sleeps again in seconds;
    // `caffeinate -u` declares a user, which turns it into a full wake.
    if let Some(ssh) = host.ssh_name.as_deref() {
        let mut res = Err(String::new());
        for _ in 0..3 {
            res = match vscode::ssh_run(ssh, "caffeinate -u -t 1") {
                Ok((Some(0), _, _)) => Ok(()),
                Ok((code, _, err)) => Err(format!("exit {code:?}: {err}")),
                Err(e) => Err(e),
            };
            if res.is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_secs(2));
        }
        match res {
            Ok(()) => println!("keep-awake: sent (ssh {ssh})"),
            Err(e) => println!("keep-awake: failed: {e}"),
        }
    }

    std::thread::sleep(Duration::from_secs(15));
    if wait_for_tailnet(&tailscale, &host.tailnet_name, Duration::from_secs(5)).is_err() {
        eprintln!("WENT BACK TO SLEEP: {name} answered once, then stopped (dark wake).");
        eprintln!("  check: ssh_name of {name} in the settings, Remote Login on in the host's Sharing settings");
        std::process::exit(3)
    }
    println!(
        "{name} stayed awake (checked 15s after first pong, {:.1}s total)",
        start.elapsed().as_secs_f32()
    );
}

fn connect(relay: &str) -> std::io::Result<TcpStream> {
    let addr = relay
        .to_socket_addrs()?
        .next()
        .ok_or(std::io::ErrorKind::NotFound)?;
    TcpStream::connect_timeout(&addr, Duration::from_secs(3))
}

fn die(msg: &str) -> ! {
    eprintln!("pilotlight: {msg}");
    std::process::exit(1)
}
