//! Client: `pilotlight [--config <path>] wake <host>` | `status` | `vscode`.
use pilotlight_core::status::{probe, probe_tailnet, Path};
use pilotlight_core::vscode;
use pilotlight_core::wake::{wait_for_tailnet, Config};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

const USAGE: &str = "usage: pilotlight [--config <path>] (wake <host> | status | vscode)";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (path, rest) = match &args[..] {
        [flag, p, rest @ ..] if flag == "--config" => (p.as_str(), rest),
        rest => ("pilotlight.conf", rest),
    };
    let cfg = Config::load(path).unwrap_or_else(|e| die(&e));
    match rest {
        [cmd, host] if cmd == "wake" => wake(&cfg, path, host),
        [cmd] if cmd == "status" => status(&cfg),
        [cmd] if cmd == "vscode" => vscode_check(&cfg),
        _ => die(USAGE),
    }
}

fn status(cfg: &Config) {
    let tailscale = cfg.tailscale.as_deref().unwrap_or("tailscale");
    let start = Instant::now();
    let (relay, hosts) = std::thread::scope(|s| {
        let relay = cfg.relay.as_deref().map(|r| {
            let name = r.rsplit_once(':').map_or(r, |(name, _)| name);
            s.spawn(move || probe_tailnet(tailscale, name, cfg.relay_lan))
        });
        let hosts: Vec<_> = cfg
            .hosts
            .iter()
            .map(|(name, target)| {
                let lan = cfg.lan.iter().find(|(n, _)| n == name).map(|(_, ip)| *ip);
                let address = cfg.address.iter().find(|(n, _)| n == name);
                let address = address.map(|(_, a)| a.as_str());
                (
                    name,
                    s.spawn(move || probe(tailscale, target, lan, address)),
                )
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
    let home = hosts.iter().any(|(_, s)| s.path == Path::Lan)
        || matches!(&relay, Some(Ok(s)) if s.path == Path::Lan);
    // "away" also covers "nothing at home answered": there is no proof either way.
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

fn vscode_check(cfg: &Config) {
    let lan = cfg
        .host_lan
        .as_deref()
        .unwrap_or_else(|| die("config needs host_lan = <host LAN ip>:22"));
    let ssh_host = cfg
        .ssh_host
        .as_deref()
        .unwrap_or_else(|| die("config needs ssh_host = <ssh name of the host>"));
    let app = cfg.vscode_app.as_deref().unwrap_or(vscode::DEFAULT_APP);

    let home = vscode::on_home_lan(lan);
    let net = if home { "home" } else { "away" };
    let reach = if home { "reachable" } else { "not reachable" };
    println!("network:   {net} ({lan} {reach})");

    let local = vscode::local_build(app).unwrap_or_else(|e| die(&e));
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

fn wake(cfg: &Config, path: &str, host: &str) {
    let relay = cfg
        .relay
        .as_deref()
        .unwrap_or_else(|| die("config needs relay = <host>:<port>"));
    let target = cfg
        .host(host)
        .unwrap_or_else(|| die(&format!("unknown host {host:?} in {path}")));
    let tailscale = cfg.tailscale.as_deref().unwrap_or("tailscale");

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
    let sent = writeln!(s, "wake {host}");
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
        "relay {relay}: packet sent for {host} ({:.1}s)",
        start.elapsed().as_secs_f32()
    );

    match wait_for_tailnet(tailscale, target, Duration::from_secs(180)) {
        Ok((_, pong)) => println!(
            "{host} awake on tailnet after {:.1}s: {pong}",
            start.elapsed().as_secs_f32()
        ),
        Err(e) => die(&format!("TIMEOUT: {e}")),
    }

    // A Mac woken by a magic packet is in dark wake and sleeps again in seconds;
    // `caffeinate -u` declares a user, which turns it into a full wake.
    if let Some(ssh) = cfg.ssh_for(host) {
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
    if wait_for_tailnet(tailscale, target, Duration::from_secs(5)).is_err() {
        eprintln!("WENT BACK TO SLEEP: {host} answered once, then stopped (dark wake).");
        eprintln!("  check: ssh {host} = <ssh name> in {path}, Remote Login on in the target's Sharing settings");
        std::process::exit(3)
    }
    println!(
        "{host} stayed awake (checked 15s after first pong, {:.1}s total)",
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
