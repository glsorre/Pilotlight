//! Relay on the home LAN: `wake <host>` over TCP -> magic packet on the LAN.
use pilotlight_core::wake::{handle_request, send_packet, RelayConfig, MAX_REQUEST};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::time::Duration;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = match &args[1..] {
        [flag, p] if flag == "--config" => p.as_str(),
        _ => "relay.conf",
    };
    let cfg = RelayConfig::load(path).unwrap_or_else(|e| die(&e));
    let listen = cfg.listen.as_deref().unwrap_or_else(|| {
        die(&format!(
            "{path} has no listen line. Run: pilotlight-relay --config relay.conf"
        ))
    });
    let broadcast = cfg.broadcast.as_deref().unwrap_or("255.255.255.255:9");
    let listener = TcpListener::bind(listen).unwrap_or_else(|e| die(&format!("{listen}: {e}")));
    println!("listening on {listen}, broadcast {broadcast}");

    // shortcut: one request at a time (2 s read timeout caps a stuck client), fine for one owner.
    for stream in listener.incoming() {
        let Ok(mut s) = stream else { continue };
        let Ok(peer) = s.peer_addr().map(|a| a.ip()) else {
            continue;
        };
        if !cfg.allow.contains(&peer) {
            println!("{peer} dropped: not in allow list");
            continue;
        }
        let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
        let mut line = String::new();
        let _ = BufReader::new((&s).take(MAX_REQUEST as u64 + 1)).read_line(&mut line);
        let reply = match handle_request(&line, &cfg)
            .and_then(|mac| send_packet(&mac, broadcast).map_err(|e| e.to_string()))
        {
            Ok(()) => "ok".to_string(),
            Err(e) => format!("err {e}"),
        };
        println!("{peer} {:?} -> {reply}", line.trim());
        let _ = writeln!(s, "{reply}");
    }
}

fn die(msg: &str) -> ! {
    eprintln!("pilotlight-relay: {msg}");
    std::process::exit(1)
}
