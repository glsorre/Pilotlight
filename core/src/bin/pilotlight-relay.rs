//! Relay on the home LAN: see `relay.rs`.
use pilotlight_core::config::{Start, VERSION};
use pilotlight_core::relay::{serve, RelayConfig};
use std::net::TcpListener;

/// The service file does not restart the relay after this exit code: only a person can fix it.
const WRONG_SETUP: i32 = 2;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let load = |path| RelayConfig::load(path).unwrap_or_else(|e| die(&e, WRONG_SETUP));
    let cfg = match Start::parse(&args) {
        Some(Start::Run(path)) => load(path),
        Some(Start::Check(path)) => {
            load(path);
            return;
        }
        Some(Start::Version) => return println!("pilotlight-relay {VERSION}"),
        None => die(
            "usage: pilotlight-relay --config <path> | --check <path> | --version",
            WRONG_SETUP,
        ),
    };
    // Fails until Tailscale has its address, so the service file tries again.
    let listener = TcpListener::bind(cfg.access.listen)
        .unwrap_or_else(|e| die(&format!("cannot listen on {}: {e}", cfg.access.listen), 1));
    println!(
        "listening on {}, broadcast {}",
        cfg.access.listen, cfg.broadcast
    );
    serve(&listener, &cfg);
}

fn die(msg: &str, code: i32) -> ! {
    eprintln!("pilotlight-relay: {msg}");
    std::process::exit(code)
}
