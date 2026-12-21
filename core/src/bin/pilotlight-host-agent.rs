//! Host agent on each host: see `host_agent.rs`.

use pilotlight_core::config::{Start, VERSION};
use pilotlight_core::host_agent::{load_config, log, Agent};
use pilotlight_core::server_builds::Folders;
use pilotlight_core::sleep;
use std::net::TcpListener;
use std::sync::Arc;

/// The agent stays stopped after this exit code: only a person can fix it. systemd gets its own
/// code for that, but launchd can leave a program stopped only after a "successful" end.
const WRONG_SETUP: i32 = if cfg!(target_os = "macos") { 0 } else { 2 };

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = match Start::parse(&args) {
        Some(Start::Run(path)) => path,
        Some(Start::Check(path)) => {
            // Not `WRONG_SETUP`: on a Mac that is a success.
            load_config(path).unwrap_or_else(|e| die(&e, 2));
            return;
        }
        Some(Start::Version) => return println!("pilotlight-host-agent {VERSION}"),
        None => die(
            "usage: pilotlight-host-agent --config <path> | --check <path> | --version",
            WRONG_SETUP,
        ),
    };
    let config = load_config(path).unwrap_or_else(|e| die(&e, WRONG_SETUP));
    let folders = Folders::of_this_account()
        .unwrap_or_else(|| die("this account has no home folder", WRONG_SETUP));
    // Fails until Tailscale has its address, so the service file tries again.
    let listen = config.access.listen;
    let listener = TcpListener::bind(listen)
        .unwrap_or_else(|e| die(&format!("cannot listen on {listen}: {e}"), 1));
    log(format!("listening on {listen}"));
    let agent = Arc::new(Agent::new(folders, config.vitals_every));
    let serving = agent.clone();
    std::thread::spawn(move || serving.serve(&listener, &config.access.allow));
    let e = sleep::watch(|| agent.going_to_sleep(), || agent.awake());
    die(&e, 1)
}

fn die(msg: &str, code: i32) -> ! {
    eprintln!("pilotlight-host-agent: {msg}");
    std::process::exit(code)
}
