//! Wakes a host from home or away (issue #5). Only ever started by the user.

use crate::relay::UNKNOWN_HOST;
use crate::settings::{is_argument, AppSettings, HostSettings};
use crate::ssh::keep_awake;
use crate::status::{
    ask_relay, is_tunnel, parse_lan, quick_path, relay_name, tailscale_path, Path, RelayError,
};
use crate::wake::{parse_mac, ping_once, send_packet};
use std::io::ErrorKind;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long a cancelled wake may take to notice.
const TICK: Duration = Duration::from_millis(100);
const PING_PAUSE: Duration = Duration::from_secs(1);
const REPORT_EVERY: Duration = Duration::from_secs(10);
const KEEP_AWAKE_TRIES: u32 = 3;
/// Long enough for a second ping if the first one is lost.
const STILL_UP_LIMIT: Duration = Duration::from_secs(5);
const BATTERY: &str = "A Mac on battery may not wake.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum WakeOutcome {
    Up,
    /// The relay cannot be reached, and the direct attempt did not work either.
    RelayDown,
    NoAnswer,
    BackToSleep,
    /// Something to fix before a wake can work.
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct WakeResult {
    pub outcome: WakeOutcome,
    /// Written for the user.
    pub message: String,
}

#[uniffi::export(with_foreign)]
pub trait WakeListener: Send + Sync {
    fn on_progress(&self, text: String);
}

/// One wake of one host.
#[derive(Default, uniffi::Object)]
pub struct WakeRun {
    cancelled: AtomicBool,
}

enum Sent {
    ByMac,
    ByRelay,
    /// By the Mac, because the relay cannot be reached.
    RelayDown(String),
}

/// What the tests replace.
struct Env<'a> {
    /// Where this Mac sends its own wake packet.
    broadcasts: &'a dyn Fn() -> Result<Vec<SocketAddr>, String>,
    /// Takes the SSH name.
    keep_awake: &'a dyn Fn(&str) -> Result<(), String>,
    answer_limit: Duration,
    /// From the first answer of a Mac to the check that it stayed awake.
    stay: Duration,
}

#[uniffi::export]
impl WakeRun {
    #[uniffi::constructor]
    pub fn new() -> Arc<WakeRun> {
        Arc::default()
    }

    /// Stops the waiting. A wake packet that is already out cannot be called back.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    /// Takes minutes: call it off the main thread. `ssh_folder` is the one of `ensure_ssh_key`;
    /// None = the user's own SSH setup, for the command line.
    pub fn run(
        &self,
        settings: AppSettings,
        host_id: String,
        ssh_folder: Option<String>,
        listener: Arc<dyn WakeListener>,
    ) -> WakeResult {
        let env = Env {
            broadcasts: &broadcasts,
            keep_awake: &|name| keep_awake(ssh_folder.as_deref(), name),
            answer_limit: Duration::from_secs(180),
            stay: Duration::from_secs(15),
        };
        self.run_in(&settings, &host_id, &*listener, &env)
    }
}

impl WakeRun {
    fn run_in(
        &self,
        settings: &AppSettings,
        host_id: &str,
        listener: &dyn WakeListener,
        env: &Env,
    ) -> WakeResult {
        match self.wake(settings, host_id, listener, env) {
            Ok(message) => end(WakeOutcome::Up, message),
            Err(result) => result,
        }
    }

    /// Err = every other end than "up".
    fn wake(
        &self,
        settings: &AppSettings,
        host_id: &str,
        listener: &dyn WakeListener,
        env: &Env,
    ) -> Result<String, WakeResult> {
        let failed = |e| end(WakeOutcome::Failed, e);
        let host = settings.hosts.iter().find(|h| h.id == host_id);
        let host = host.ok_or_else(|| failed("This host is not in the settings.".into()))?;
        let name = &host.name;
        let tailscale = tailscale_path(settings.tailscale.as_deref());

        listener.on_progress("Looking for the home LAN…".into());
        let sent = self.send(&tailscale, settings, host, env)?;
        let relay_down = match &sent {
            Sent::RelayDown(e) => Some(e),
            _ => None,
        };
        let sender = match sent {
            Sent::ByRelay => "The relay sent the wake packet.",
            Sent::ByMac => "This Mac sent the wake packet.",
            Sent::RelayDown(_) => {
                "The relay cannot be reached, so this Mac sent the wake packet itself."
            }
        };
        let battery = if host.is_mac { BATTERY } else { "" };
        let waiting = |time: Duration| {
            let text = format!(
                "{sender} Waiting for an answer, {} of {} seconds. {battery}",
                time.as_secs(),
                env.answer_limit.as_secs()
            );
            listener.on_progress(text.trim_end().into());
        };
        waiting(Duration::ZERO);
        let Err(last) = self.wait(&tailscale, host, env.answer_limit, waiting)? else {
            if host.is_mac {
                return self.stay_awake(&tailscale, host, listener, env);
            }
            return Ok(format!("{name} is up."));
        };
        let limit = env.answer_limit.as_secs();
        let last = format!("Tailscale's last message: {last}. {battery}");
        let (outcome, text) = match relay_down {
            Some(e) => (
                WakeOutcome::RelayDown,
                format!("The relay cannot be reached, and the direct attempt got no answer from {name} within {limit} seconds. Relay: {e}. {last}"),
            ),
            None => (
                WakeOutcome::NoAnswer,
                format!("{sender} {name} did not answer within {limit} seconds. {last}"),
            ),
        };
        Err(end(outcome, text.trim_end().into()))
    }

    fn send(
        &self,
        tailscale: &str,
        settings: &AppSettings,
        host: &HostSettings,
        env: &Env,
    ) -> Result<Sent, WakeResult> {
        let failed = |e| end(WakeOutcome::Failed, e);
        // At home the relay is still there for a Mac that cannot send, so an error is not the end.
        if self.at_home(tailscale, settings, host)? && send_direct(host, env).is_ok() {
            return Ok(Sent::ByMac);
        }
        let Some(relay) = &settings.relay else {
            return send_direct(host, env).map(|_| Sent::ByMac).map_err(failed);
        };
        if !is_argument(&host.name) {
            return Err(failed(format!(
                "The relay cannot wake \"{}\": its name must have no spaces, here and in the relay's config.",
                host.name
            )));
        }
        let answer = ask_relay(&relay.address, &format!("wake {}", host.name));
        self.check_cancelled()?;
        match answer {
            Ok(answer) if answer == "ok" => Ok(Sent::ByRelay),
            Ok(answer) => {
                let reason = answer.trim_start_matches("err ");
                let hint = if reason == UNKNOWN_HOST {
                    " The name must be the same here and in the relay's config."
                } else {
                    ""
                };
                Err(failed(format!(
                    "The relay did not send the wake packet for {}: {reason}.{hint}",
                    host.name
                )))
            }
            Err(RelayError::Refused(e)) => Err(failed(e)),
            Err(RelayError::Down(down)) => match send_direct(host, env) {
                Ok(()) => Ok(Sent::RelayDown(down)),
                Err(e) => Err(end(
                    WakeOutcome::RelayDown,
                    format!("The relay cannot be reached, and this Mac could not try itself: {e} Relay: {down}"),
                )),
            },
        }
    }

    /// Asks Tailscale for the relay and the other hosts at once. False = away, or no proof.
    fn at_home(
        &self,
        tailscale: &str,
        settings: &AppSettings,
        host: &HostSettings,
    ) -> Result<bool, WakeResult> {
        let (tx, rx) = channel();
        let ask = |name: &str, lan: &Option<String>, is_relay: bool| {
            let (tx, tailscale, name) = (tx.clone(), tailscale.to_string(), name.to_string());
            let lan = parse_lan(lan);
            std::thread::spawn(move || tx.send((is_relay, quick_path(&tailscale, &name, lan))));
        };
        if let Some(r) = &settings.relay {
            ask(relay_name(r), &r.lan_address, true);
        }
        for h in settings.hosts.iter().filter(|h| h.id != host.id) {
            ask(&h.tailnet_name, &h.lan_address, false);
        }
        drop(tx);
        loop {
            self.check_cancelled()?;
            match rx.recv_timeout(TICK) {
                Ok((_, Some(Path::Lan))) => return Ok(true),
                // It can be asked, so there is no need to wait for the other hosts.
                Ok((true, Some(_))) | Err(RecvTimeoutError::Disconnected) => return Ok(false),
                Ok(_) | Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    /// After the first answer of a Mac: it sleeps again within seconds unless something keeps it awake.
    fn stay_awake(
        &self,
        tailscale: &str,
        host: &HostSettings,
        listener: &dyn WakeListener,
        env: &Env,
    ) -> Result<String, WakeResult> {
        let name = &host.name;
        listener.on_progress(format!("{name} answered. Keeping it awake…"));
        let kept = self.keep_awake(host, env)?;
        listener.on_progress(format!("{name} answered. Checking that it stays awake…"));
        self.pause(env.stay)?;
        let limit = STILL_UP_LIMIT.min(env.answer_limit);
        let up = self.wait(tailscale, host, limit, |_| {})?.is_ok();
        let problem = match kept {
            Ok(()) => String::new(),
            Err(e) => format!(" Pilotlight could not keep it awake: {e}"),
        };
        if up {
            return Ok(format!("{name} is up.{problem}"));
        }
        Err(end(
            WakeOutcome::BackToSleep,
            format!("{name} answered, then went back to sleep.{problem}"),
        ))
    }

    /// Ok(Err) = could not.
    fn keep_awake(&self, host: &HostSettings, env: &Env) -> Result<Result<(), String>, WakeResult> {
        let Some(ssh_name) = &host.ssh_name else {
            return Ok(Err("it has no SSH name in Settings.".into()));
        };
        let mut result = Ok(());
        for _ in 0..KEEP_AWAKE_TRIES {
            result = (env.keep_awake)(ssh_name);
            self.check_cancelled()?;
            if result.is_ok() {
                break;
            }
            self.pause(PING_PAUSE)?;
        }
        Ok(result)
    }

    /// Ok(Err) = no answer in time, with Tailscale's last message.
    fn wait(
        &self,
        tailscale: &str,
        host: &HostSettings,
        limit: Duration,
        report: impl Fn(Duration),
    ) -> Result<Result<(), String>, WakeResult> {
        let start = Instant::now();
        let mut reported = start;
        loop {
            let ping = ping_once(tailscale, &host.tailnet_name);
            self.check_cancelled()?;
            let (answered, text) = ping.map_err(|e| end(WakeOutcome::Failed, e))?;
            if answered {
                return Ok(Ok(()));
            }
            if start.elapsed() >= limit {
                let last = text.lines().last().unwrap_or("none");
                return Ok(Err(last.to_string()));
            }
            if reported.elapsed() >= REPORT_EVERY {
                reported = Instant::now();
                report(start.elapsed());
            }
            self.pause(PING_PAUSE)?;
        }
    }

    fn pause(&self, time: Duration) -> Result<(), WakeResult> {
        let start = Instant::now();
        while start.elapsed() < time {
            self.check_cancelled()?;
            std::thread::sleep(TICK.min(time));
        }
        self.check_cancelled()
    }

    fn check_cancelled(&self) -> Result<(), WakeResult> {
        if self.cancelled.load(Ordering::Relaxed) {
            return Err(end(WakeOutcome::Cancelled, "Cancelled.".into()));
        }
        Ok(())
    }
}

fn end(outcome: WakeOutcome, message: String) -> WakeResult {
    WakeResult { outcome, message }
}

/// One address for each network this Mac is on: a cable and Wi-Fi can be on different ones, and
/// 255.255.255.255 would reach only one of them.
fn broadcasts() -> Result<Vec<SocketAddr>, String> {
    let interfaces = if_addrs::get_if_addrs()
        .map_err(|e| format!("This Mac's networks cannot be listed: {e}"))?;
    let usable = interfaces
        .iter()
        .filter(|i| !i.is_loopback() && !is_tunnel(&i.name));
    let addresses = usable.filter_map(|i| match &i.addr {
        if_addrs::IfAddr::V4(a) => a.broadcast,
        if_addrs::IfAddr::V6(_) => None,
    });
    Ok(addresses.map(|a| SocketAddr::from((a, 9))).collect())
}

/// Sends the packet from this Mac. Ok if at least one network took it.
fn send_direct(host: &HostSettings, env: &Env) -> Result<(), String> {
    let mac = host.mac_address.as_deref();
    let mac = parse_mac(mac.ok_or("The host has no MAC address in Settings.")?)?;
    let mut error = "This Mac is not on a network that can carry a wake packet.".to_string();
    let mut sent = false;
    for to in (env.broadcasts)()? {
        match send_packet(&mac, to) {
            Ok(()) => sent = true,
            Err(e) => {
                error = format!("This Mac could not send the wake packet to {to}: {e}.");
                // What macOS answers when the user has not allowed it.
                if e.kind() == ErrorKind::HostUnreachable {
                    error += " Check that Pilotlight is allowed in System Settings > Privacy & Security > Local Network.";
                }
            }
        }
    }
    sent.then_some(()).ok_or(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{HostSettings, RelaySettings};
    use crate::test_dir::TestDir;
    use std::io::{BufRead, BufReader, Write};
    use std::net::{TcpListener, UdpSocket};
    use std::sync::Mutex;

    const LAN: &str = "pong from x (100.64.0.1) via 192.168.1.10:41641 in 1ms";
    const AWAY: &str = "pong from x (100.64.0.1) via 8.8.8.8:41641 in 20ms";
    const SILENT: &str = "no reply";
    const MAC: [u8; 6] = [0xaa, 0xbb, 0xcc, 0xdd, 0xee, 1];

    /// What the world around the Mac does. The host to wake is "laptop", the other one "desk".
    struct World {
        /// Output of `tailscale ping` for the relay and the other host.
        relay_ping: &'static str,
        desk_ping: &'static str,
        /// Shell commands that answer a ping to the host.
        host_ping: &'static str,
        /// The relay's answer. None = its port is closed.
        relay_answer: Option<&'static str>,
        ssh: Result<(), &'static str>,
        change: fn(&mut AppSettings),
    }

    impl Default for World {
        fn default() -> World {
            World {
                relay_ping: LAN,
                desk_ping: SILENT,
                host_ping: "echo pong",
                relay_answer: Some("ok\n"),
                ssh: Ok(()),
                change: |_| {},
            }
        }
    }

    struct Seen {
        result: WakeResult,
        /// Wake packets that this Mac sent itself.
        packets: Vec<Vec<u8>>,
        relay_requests: Vec<String>,
        /// SSH names.
        kept_awake: Vec<String>,
        progress: Vec<String>,
    }

    #[derive(Default)]
    struct Progress<'a> {
        texts: Mutex<Vec<String>>,
        cancel: Option<(&'a WakeRun, &'a str)>,
    }

    impl WakeListener for Progress<'_> {
        fn on_progress(&self, text: String) {
            if let Some((run, _)) = self.cancel.filter(|(_, at)| text.contains(at)) {
                run.cancel();
            }
            self.texts.lock().unwrap().push(text);
        }
    }

    impl World {
        fn wake(self) -> Seen {
            self.wake_and_cancel_at(None)
        }

        /// Cancels when a progress text contains `cancel_at`.
        fn wake_and_cancel_at(self, cancel_at: Option<&str>) -> Seen {
            let dir = TestDir::new();
            let relay = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = relay.local_addr().unwrap().to_string();
            let requests = Arc::new(Mutex::new(Vec::new()));
            if let Some(answer) = self.relay_answer {
                let requests = requests.clone();
                std::thread::spawn(move || {
                    let mut s = relay.accept().unwrap().0;
                    let mut line = String::new();
                    if !answer.is_empty() {
                        BufReader::new(&s).read_line(&mut line).unwrap();
                        requests.lock().unwrap().push(line);
                        s.write_all(answer.as_bytes()).unwrap();
                    }
                });
            } else {
                drop(relay);
            }
            let script = format!(
                "for name; do :; done\ncase $name in\n127.0.0.1) echo '{}';;\ndesk) echo '{}';;\nlaptop) {};;\nesac",
                self.relay_ping, self.desk_ping, self.host_ping
            );
            let host = |id: &str, name: &str| HostSettings {
                id: id.into(),
                name: name.into(),
                tailnet_name: name.into(),
                lan_address: Some("192.168.1.10".into()),
                mac_address: Some("aa:bb:cc:dd:ee:01".into()),
                ..Default::default()
            };
            let mut settings = AppSettings {
                tailscale: Some(dir.script("tailscale", &script)),
                hosts: vec![host("1", "laptop"), host("2", "desk")],
                relay: Some(RelaySettings {
                    address,
                    lan_address: Some("192.168.1.10".into()),
                }),
                ..Default::default()
            };
            (self.change)(&mut settings);

            let lan = UdpSocket::bind("127.0.0.1:0").unwrap();
            lan.set_nonblocking(true).unwrap();
            let kept_awake = Mutex::new(Vec::new());
            let run = WakeRun::default();
            let progress = Progress {
                cancel: cancel_at.map(|at| (&run, at)),
                ..Default::default()
            };
            let result = run.run_in(
                &settings,
                "1",
                &progress,
                &Env {
                    broadcasts: &|| Ok(vec![lan.local_addr().unwrap()]),
                    keep_awake: &|name| {
                        kept_awake.lock().unwrap().push(name.to_string());
                        self.ssh.map_err(String::from)
                    },
                    answer_limit: Duration::from_millis(1500),
                    stay: Duration::from_millis(50),
                },
            );
            let mut packets = Vec::new();
            let mut buffer = [0; 200];
            while let Ok(n) = lan.recv(&mut buffer) {
                packets.push(buffer[..n].to_vec());
            }
            let relay_requests = requests.lock().unwrap().clone();
            let kept_awake = kept_awake.into_inner().unwrap();
            let progress = progress.texts.into_inner().unwrap();
            Seen {
                result,
                packets,
                relay_requests,
                kept_awake,
                progress,
            }
        }
    }

    #[test]
    fn at_home_the_mac_sends_the_packet_itself() {
        let seen = World::default().wake();
        assert_eq!(seen.result.outcome, WakeOutcome::Up, "{:?}", seen.result);
        assert_eq!(seen.packets.len(), 1);
        assert_eq!(seen.packets[0].len(), 102);
        assert_eq!(seen.packets[0][96..], MAC);
        assert!(seen.relay_requests.is_empty());
    }

    fn away() -> World {
        World {
            relay_ping: AWAY,
            ..Default::default()
        }
    }

    fn assert_end(seen: &Seen, outcome: WakeOutcome, words: &[&str]) {
        assert_eq!(seen.result.outcome, outcome, "{:?}", seen.result);
        for word in words {
            assert!(seen.result.message.contains(word), "{:?}", seen.result);
        }
    }

    #[test]
    fn another_host_on_the_lan_also_proves_home() {
        let seen = World {
            relay_ping: SILENT,
            desk_ping: LAN,
            ..Default::default()
        }
        .wake();
        assert_end(&seen, WakeOutcome::Up, &["laptop"]);
        assert_eq!((seen.packets.len(), seen.relay_requests.len()), (1, 0));
    }

    #[test]
    fn away_the_relay_sends_the_packet() {
        let seen = away().wake();
        assert_end(&seen, WakeOutcome::Up, &["laptop"]);
        assert_eq!(seen.relay_requests, ["wake laptop\n"]);
        assert!(seen.packets.is_empty());
    }

    #[test]
    fn without_a_mac_address_the_relay_helps_at_home() {
        let seen = World {
            change: |s| s.hosts[0].mac_address = None,
            ..Default::default()
        }
        .wake();
        assert_end(&seen, WakeOutcome::Up, &[]);
        assert_eq!(seen.relay_requests.len(), 1);
    }

    #[test]
    fn without_a_relay_the_mac_sends_the_packet() {
        let seen = World {
            change: |s| s.relay = None,
            ..away()
        }
        .wake();
        assert_end(&seen, WakeOutcome::Up, &[]);
        assert_eq!(seen.packets.len(), 1);
    }

    #[test]
    fn with_the_relay_down_the_mac_tries_itself() {
        let down = || World {
            relay_ping: SILENT,
            relay_answer: None,
            ..Default::default()
        };
        let seen = down().wake();
        assert_end(&seen, WakeOutcome::Up, &[]);
        assert_eq!(seen.packets.len(), 1);

        let seen = World {
            host_ping: "echo no reply; exit 1",
            ..down()
        }
        .wake();
        assert_end(
            &seen,
            WakeOutcome::RelayDown,
            &["relay", "direct attempt got no answer"],
        );

        let seen = World {
            change: |s| s.hosts[0].mac_address = None,
            ..down()
        }
        .wake();
        assert_end(&seen, WakeOutcome::RelayDown, &["relay", "no MAC address"]);
    }

    #[test]
    fn a_refusal_by_the_relay_is_shown_at_once() {
        for (answer, words) in [
            ("err unknown host\n", "unknown host"),
            // Dropped without an answer, as for a peer that is not on the list.
            ("", "allow list"),
            ("HTTP/1.1 400\n", "not a Pilotlight relay"),
        ] {
            let seen = World {
                relay_answer: Some(answer),
                ..away()
            }
            .wake();
            assert_end(&seen, WakeOutcome::Failed, &[words]);
            assert!(seen.packets.is_empty());
        }
        let seen = World {
            relay_answer: Some("err Network is unreachable\n"),
            ..away()
        }
        .wake();
        assert_end(&seen, WakeOutcome::Failed, &["Network is unreachable"]);
        assert!(!seen.result.message.contains("name must be the same"));
        // The relay's protocol has no way to say such a name.
        let seen = World {
            change: |s| s.hosts[0].name = "my laptop".into(),
            ..away()
        }
        .wake();
        assert_end(&seen, WakeOutcome::Failed, &["space"]);
    }

    /// Answers until Pilotlight has used SSH or the check comes, then never again.
    const ANSWERS_ONCE: &str =
        "[ -e \"$0.once\" ] && { echo no reply; exit 1; }; touch \"$0.once\"; echo pong";

    fn mac() -> World {
        World {
            change: |s| {
                s.hosts[0].is_mac = true;
                s.hosts[0].ssh_name = Some("me@laptop".into());
            },
            ..Default::default()
        }
    }

    #[test]
    fn says_when_no_answer_came_in_time() {
        let seen = World {
            host_ping: "echo no reply; exit 1",
            ..Default::default()
        }
        .wake();
        assert_end(&seen, WakeOutcome::NoAnswer, &["laptop", "no reply"]);
        assert!(!seen.result.message.contains("battery"));
    }

    #[test]
    fn a_mac_is_kept_awake_and_checked_again() {
        let seen = mac().wake();
        assert_end(&seen, WakeOutcome::Up, &["laptop"]);
        assert_eq!(seen.kept_awake, ["me@laptop"]);
        // Linux hosts stay awake by themselves, and have no `caffeinate`.
        let seen = World {
            change: |s| s.hosts[0].ssh_name = Some("me@laptop".into()),
            ..Default::default()
        }
        .wake();
        assert!(seen.kept_awake.is_empty());
    }

    #[test]
    fn says_when_a_mac_went_back_to_sleep() {
        let seen = World {
            host_ping: ANSWERS_ONCE,
            ..mac()
        }
        .wake();
        assert_end(&seen, WakeOutcome::BackToSleep, &["back to sleep"]);
        let seen = World {
            host_ping: ANSWERS_ONCE,
            ssh: Err("Permission denied"),
            ..mac()
        }
        .wake();
        assert_end(&seen, WakeOutcome::BackToSleep, &["Permission denied"]);
        let seen = World {
            host_ping: ANSWERS_ONCE,
            change: |s| s.hosts[0].is_mac = true,
            ..Default::default()
        }
        .wake();
        assert_end(&seen, WakeOutcome::BackToSleep, &["no SSH name"]);
    }

    #[test]
    fn a_mac_that_stays_up_without_ssh_is_up_with_a_warning() {
        let seen = World {
            ssh: Err("Permission denied"),
            ..mac()
        }
        .wake();
        assert_end(&seen, WakeOutcome::Up, &["is up", "Permission denied"]);
    }

    #[test]
    fn says_that_a_mac_on_battery_may_not_wake() {
        let seen = World {
            host_ping: "echo no reply; exit 1",
            ..mac()
        }
        .wake();
        assert_end(&seen, WakeOutcome::NoAnswer, &["battery"]);
        // Also while there is still time to plug it in.
        assert!(seen.progress.iter().any(|t| t.contains("battery")));
    }

    #[test]
    fn cancel_stops_the_waiting() {
        let seen = World {
            host_ping: "echo no reply; exit 1",
            ..Default::default()
        }
        .wake_and_cancel_at(Some("Waiting"));
        assert_end(&seen, WakeOutcome::Cancelled, &[]);
        // Cancelled before the packet: nothing goes out.
        let seen = World::default().wake_and_cancel_at(Some("home LAN"));
        assert_end(&seen, WakeOutcome::Cancelled, &[]);
        assert!(seen.packets.is_empty() && seen.relay_requests.is_empty());
    }

    #[test]
    fn a_hung_tailscale_does_not_hang_the_wake() {
        let start = Instant::now();
        let seen = World {
            host_ping: "exec sleep 30",
            ..Default::default()
        }
        .wake();
        assert_end(&seen, WakeOutcome::NoAnswer, &["hung"]);
        assert!(start.elapsed() < Duration::from_secs(15));
    }
}
