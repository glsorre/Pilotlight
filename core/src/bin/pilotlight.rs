//! Client: `pilotlight [--config <path>] wake <host>` | `status` | `agent <host>` | `vscode <host>`.
use pilotlight_core::host_agent::{agent_address, follow};
use pilotlight_core::settings::{load_settings, AppSettings, HostSettings};
use pilotlight_core::status::{
    check_host, on_home_lan, parse_lan, probe_relay, tailscale_path, CheckListener, Status,
};
use pilotlight_core::vscode;
use pilotlight_core::wake_host::{WakeListener, WakeOutcome, WakeRun};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Instant;

const USAGE: &str =
    "usage: pilotlight [--config <path>] (wake <host> | status | agent <host> | vscode <host>)";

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
        [cmd, name] if cmd == "wake" => wake(settings.clone(), host(name)),
        [cmd, name] if cmd == "agent" => agent(host(name)),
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

/// Prints each message of the host agent as it comes, until the connection ends.
fn agent(host: &HostSettings) {
    let address = agent_address(host).unwrap_or_else(|| die("the host needs an agent_port"));
    let start = Instant::now();
    let end = follow(
        &address,
        |_| (),
        |message| {
            println!("{:7.1}s  {message:?}", start.elapsed().as_secs_f32());
        },
    );
    println!("{:7.1}s  {end}", start.elapsed().as_secs_f32());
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

struct PrintProgress;
impl WakeListener for PrintProgress {
    fn on_progress(&self, text: String) {
        println!("  {text}");
    }
}

fn wake(settings: AppSettings, host: &HostSettings) {
    let start = Instant::now();
    let result = WakeRun::new().run(settings, host.id.clone(), None, Arc::new(PrintProgress));
    let code = match result.outcome {
        WakeOutcome::Up => 0,
        WakeOutcome::Failed | WakeOutcome::Cancelled => 1,
        WakeOutcome::RelayDown => 2,
        WakeOutcome::BackToSleep => 3,
        WakeOutcome::NoAnswer => 4,
    };
    println!("{}", result.message);
    println!("took {:.1}s", start.elapsed().as_secs_f32());
    std::process::exit(code)
}

fn die(msg: &str) -> ! {
    eprintln!("pilotlight: {msg}");
    std::process::exit(1)
}
