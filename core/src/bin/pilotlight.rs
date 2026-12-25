//! Client: `pilotlight [--config <path>] wake <host>` | `status` | `agent <host>` | `vscode <host>`.
use pilotlight_core::host_agent::{agent_address, follow, server_builds, Message};
use pilotlight_core::settings::{load_settings, AppSettings, HostSettings};
use pilotlight_core::status::{check_host, on_home_lan, probe_relay, CheckListener, Status};
use pilotlight_core::vitals::{vitals_text, VitalsContent, VitalsSection};
use pilotlight_core::vscode::{server_lines, update_warnings, usual_apps, EditorWatch, HostBuilds};
use pilotlight_core::wake_host::{WakeListener, WakeOutcome, WakeRun};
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
        [cmd, name] if cmd == "vscode" => vscode(&settings, host(name)),
        _ => die(USAGE),
    }
}

struct NoProgress;
impl CheckListener for NoProgress {
    fn on_progress(&self, _: Status) {}
}

type Checks<'a> = (Option<Result<Status, String>>, Vec<(&'a String, Status)>);

/// Checks the relay and all hosts at the same time.
fn check_all(settings: &AppSettings) -> Checks<'_> {
    let tailscale = settings.tailscale.as_deref();
    std::thread::scope(|s| {
        let relay = settings
            .relay
            .as_ref()
            .map(|r| s.spawn(|| probe_relay(tailscale, r)));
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
    })
}

fn is_home((relay, hosts): &Checks) -> bool {
    let relay_path = relay.iter().flatten().map(|s| s.path);
    on_home_lan(
        hosts
            .iter()
            .map(|(_, s)| s.path)
            .chain(relay_path)
            .collect(),
    )
}

fn status(settings: &AppSettings) {
    let start = Instant::now();
    let checks = check_all(settings);
    let home = is_home(&checks);
    let (relay, hosts) = checks;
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
            let time = start.elapsed().as_secs_f32();
            match message {
                Message::Vitals { sections } => {
                    println!("{time:7.1}s  Vitals");
                    print_vitals(sections);
                }
                message => println!("{time:7.1}s  {message:?}"),
            }
        },
    );
    println!("{:7.1}s  {end}", start.elapsed().as_secs_f32());
}

fn print_vitals(sections: &[VitalsSection]) {
    for section in sections {
        println!("          {}", section.title);
        match &section.content {
            VitalsContent::Unavailable(reason) => println!("            not available: {reason}"),
            VitalsContent::Readings(readings) => {
                for r in readings {
                    if let Some(text) = vitals_text(r.value.clone()) {
                        println!("            {}: {text}", r.label);
                    }
                }
            }
        }
    }
}

fn vscode(settings: &AppSettings, host: &HostSettings) {
    let address = agent_address(host).unwrap_or_else(|| die("the host needs an agent_port"));
    let home = is_home(&check_all(settings));
    println!("home LAN: {}", if home { "yes" } else { "not confirmed" });

    let editors = EditorWatch::new(None)
        .look(true, home, usual_apps(), settings.editor.clone())
        .editors;
    for state in &editors {
        let e = &state.editor;
        println!("{} {} ({})", e.name, e.version, e.commit);
        match (&state.update, &state.error) {
            (Some(u), _) => println!(
                "  update: {} available ({})",
                u.version,
                u.commit.as_deref().unwrap_or("commit not given")
            ),
            (None, Some(e)) => println!("  update: unknown: {e}"),
            (None, None) => println!("  update: none, up to date"),
        }
    }
    let builds = server_builds(&address)
        .inspect_err(|e| println!("host agent: {e}"))
        .ok();
    let installed = editors.iter().map(|s| s.editor.clone()).collect();
    for line in server_lines(installed, builds.clone(), settings.editor.clone(), false) {
        println!("{}: {}", line.label, line.text);
    }
    // The app looks at all hosts.
    let hosts = vec![HostBuilds {
        host: host.name.clone(),
        builds,
    }];
    let warnings = match home {
        true => vec![],
        false => update_warnings(editors, hosts),
    };
    for w in warnings {
        println!("WARNING: {}\n{}", w.text, w.advice);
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
