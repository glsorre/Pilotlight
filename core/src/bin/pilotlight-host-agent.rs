//! Host agent on each host: see `host_agent.rs`.

#[cfg(target_os = "linux")]
fn main() {
    use pilotlight_core::host_agent::{load_config, Agent};
    use pilotlight_core::server_builds::Folders;
    use pilotlight_core::sleep;
    use std::net::TcpListener;
    use std::sync::Arc;

    /// The service file does not restart the agent after this exit code: only a person can fix it.
    const WRONG_SETUP: i32 = 2;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = match &args[..] {
        [flag, path] if flag == "--config" => path,
        _ => die("usage: pilotlight-host-agent --config <path>", WRONG_SETUP),
    };
    let access = load_config(path).unwrap_or_else(|e| die(&e, WRONG_SETUP));
    let folders = Folders::of_this_account()
        .unwrap_or_else(|| die("this account has no home folder", WRONG_SETUP));
    // Fails until Tailscale has its address, so the service file tries again.
    let listener = TcpListener::bind(access.listen)
        .unwrap_or_else(|e| die(&format!("cannot listen on {}: {e}", access.listen), 1));
    println!("listening on {}", access.listen);
    let agent = Arc::new(Agent::new(folders));
    let serving = agent.clone();
    std::thread::spawn(move || serving.serve(&listener, &access.allow));
    let e = sleep::watch(|| agent.going_to_sleep(), || agent.awake());
    die(&e, 1)
}

/// macOS hosts: issue #8.
#[cfg(not(target_os = "linux"))]
fn main() {
    die("the host agent runs only on Linux for now", 2)
}

fn die(msg: &str, code: i32) -> ! {
    eprintln!("pilotlight-host-agent: {msg}");
    std::process::exit(code)
}
