//! The host agent: tells the listed Macs that its host is awake, when it goes to sleep, which
//! VS Code Server builds it has, and its vitals.
//! One JSON message per line, from the agent to the Mac only.

use crate::config::{read, set_once, unknown_key, Access};
use crate::server_builds::{EditorBuilds, Folders};
use crate::settings::HostSettings;
use crate::status::{limited, resolve};
use crate::vitals::{Vitals, VitalsSection, FIRST_READ};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv6Addr, Shutdown, TcpListener, TcpStream};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Goes up only for a change that an older reader would get wrong. New messages and new fields do
/// not count: readers skip what they do not know.
pub const PROTOCOL: u32 = 1;
const HEARTBEAT: Duration = Duration::from_secs(5);
/// Two heartbeats, and time for a slow one.
const SILENCE: Duration = Duration::from_secs(12);
/// How long the host's sleep may wait for the Macs. logind itself allows 5 s.
const RECEIPT_LIMIT: Duration = Duration::from_secs(2);
const CONNECT_LIMIT: Duration = Duration::from_secs(3);
/// An agent that is awake says hello at once.
const HELLO_LIMIT: Duration = Duration::from_secs(3);
/// How often the agent looks for new VS Code Server builds, for each connected Mac.
const READ_BUILDS: Duration = Duration::from_secs(30);
/// How often the agent looks, during a sleep, whether a waiting Mac has given up.
const LOOK_FOR_GONE: Duration = Duration::from_secs(1);
const DEFAULT_VITALS_EVERY: Duration = Duration::from_secs(5);
const MAX_CONNECTIONS: usize = 8;
const MAX_MESSAGE: u64 = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Message {
    /// Always first.
    Hello {
        protocol: u32,
    },
    Heartbeat,
    /// Comes right after the hello, and again after each change.
    ServerBuilds {
        editors: Vec<EditorBuilds>,
    },
    /// Soon after the hello, and then as often as the agent's config says.
    Vitals {
        sections: Vec<VitalsSection>,
    },
    /// The host is about to suspend or hibernate. Always last.
    Sleep,
    /// From a newer agent.
    #[serde(other)]
    Unknown,
}

/// The agent's hand-edited file.
#[derive(Debug)]
pub struct AgentConfig {
    pub access: Access,
    /// How often connected Macs get the vitals.
    pub vitals_every: Duration,
}

pub fn load_config(path: &str) -> Result<AgentConfig, String> {
    parse_config(&read(path)?).map_err(|e| format!("{path}: {e}"))
}

fn parse_config(text: &str) -> Result<AgentConfig, String> {
    let mut vitals_every = None;
    let access = Access::parse(text, |key, value| match key {
        ["vitals_every"] => set_once(&mut vitals_every, parse_seconds(value)?),
        key => Err(unknown_key(key)),
    })?;
    Ok(AgentConfig {
        access,
        vitals_every: vitals_every.unwrap_or(DEFAULT_VITALS_EVERY),
    })
}

fn parse_seconds(value: &str) -> Result<Duration, String> {
    match value.parse() {
        Ok(n @ 1..=60) => Ok(Duration::from_secs(n)),
        _ => Err(format!(
            "{value:?} must be a number of seconds from 1 to 60"
        )),
    }
}

#[derive(Default)]
pub struct Agent {
    state: Mutex<State>,
    changed: Condvar,
    /// None = does not report server builds.
    folders: Option<Folders>,
    /// None = does not report vitals.
    vitals_every: Option<Duration>,
}

#[derive(Default)]
struct State {
    /// From the sleep notice until the host is awake again.
    sleeping: bool,
    connections: usize,
    /// Connections that got the hello, so they must get the notice too.
    greeted: usize,
    /// The latest ones, and how many there were before. None while nobody needs them.
    vitals: Option<(u64, Vec<VitalsSection>)>,
}

impl State {
    fn needs_vitals(&self) -> bool {
        self.greeted > 0 && !self.sleeping
    }
}

impl Agent {
    pub fn new(folders: Folders, vitals_every: Duration) -> Agent {
        Agent {
            folders: Some(folders),
            vitals_every: Some(vitals_every),
            ..Default::default()
        }
    }

    /// Answers for as long as the program runs. `listener` is bound to the config's address.
    pub fn serve(self: &Arc<Agent>, listener: &TcpListener, allow: &[IpAddr]) {
        if let Some(every) = self.vitals_every {
            let agent = self.clone();
            std::thread::spawn(move || agent.read_vitals(every));
        }
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            let Ok(peer) = stream.peer_addr().map(|a| a.ip()) else {
                continue;
            };
            if !allow.contains(&peer) {
                log(format!("{peer} refused: not in the allow list"));
                continue;
            }
            if self.lock().connections >= MAX_CONNECTIONS {
                log(format!("{peer} refused: too many connections"));
                continue;
            }
            self.lock().connections += 1;
            let agent = self.clone();
            std::thread::spawn(move || {
                log(format!("{peer} connected"));
                let end = agent.talk(&stream);
                agent.lock().connections -= 1;
                log(format!("{peer} {end}"));
            });
        }
    }

    /// Sends the notice, and returns when every Mac has it or the time is up.
    pub fn going_to_sleep(&self) {
        let mut state = self.lock();
        state.sleeping = true;
        self.changed.notify_all();
        let wait = self
            .changed
            .wait_timeout_while(state, RECEIPT_LIMIT, |s| s.greeted > 0);
        let (state, _) = wait.unwrap();
        match state.greeted {
            0 => log("going to sleep"),
            n => log(format!(
                "going to sleep, {n} connections did not confirm the notice"
            )),
        }
    }

    pub fn awake(&self) {
        log("awake");
        self.lock().sleeping = false;
        self.changed.notify_all();
    }

    /// Reads the vitals for all connected Macs, and only while there are any. On its own thread, so
    /// that a slow read delays neither the heartbeat nor the sleep notice.
    fn read_vitals(&self, every: Duration) {
        let mut number = 0;
        loop {
            let idle = self
                .changed
                .wait_while(self.lock(), |s| !s.needs_vitals())
                .unwrap();
            drop(idle);
            // Started again after each pause: usage and speed must not cover the pause.
            let mut vitals = Vitals::start();
            let mut pause = FIRST_READ;
            loop {
                let wait = self
                    .changed
                    .wait_timeout_while(self.lock(), pause, |s| s.needs_vitals());
                let (mut state, _) = wait.unwrap();
                if !state.needs_vitals() {
                    state.vitals = None;
                    break;
                }
                drop(state);
                let sections = vitals.read();
                number += 1;
                self.lock().vitals = Some((number, sections));
                self.changed.notify_all();
                pause = every;
            }
        }
    }

    /// One connection, from the hello to its end. Returns the reason for the log.
    fn talk(&self, stream: &TcpStream) -> &'static str {
        let _ = stream.set_write_timeout(Some(RECEIPT_LIMIT));
        let _ = stream.set_nodelay(true);
        drop_dead_connection(stream);
        // Until the host is awake again, a new connection gets no answer. An early hello would
        // cancel the notice, and closing it would look like a Mac that is not allowed.
        // The agent runs on during a Mac's dark wake, so connections that gave up must not pile up.
        let mut state = self.lock();
        while state.sleeping {
            state = self.changed.wait_timeout(state, LOOK_FOR_GONE).unwrap().0;
            if state.sleeping && is_closed(stream) {
                return "gave up: this host is asleep";
            }
        }
        state.greeted += 1;
        drop(state);
        // The first Mac starts the reading of the vitals.
        self.changed.notify_all();

        let end = self.talk_to_greeted(stream);

        self.lock().greeted -= 1;
        self.changed.notify_all();
        end
    }

    fn talk_to_greeted(&self, stream: &TcpStream) -> &'static str {
        let mut messages = vec![Message::Hello { protocol: PROTOCOL }];
        let mut builds = self.folders.as_ref().map(BuildsReader::new);
        messages.extend(builds.as_mut().and_then(|b| b.news(Instant::now())));
        let mut heartbeat = Instant::now() + HEARTBEAT;
        let mut told = 0;
        loop {
            for message in messages.drain(..) {
                if send(stream, &message).is_err() {
                    return "disconnected";
                }
            }
            let left = heartbeat.saturating_duration_since(Instant::now());
            let is_new = |s: &State| s.vitals.as_ref().is_some_and(|(number, _)| *number > told);
            let wait = self
                .changed
                .wait_timeout_while(self.lock(), left, |s| !s.sleeping && !is_new(s));
            let (state, _) = wait.unwrap();
            if state.sleeping {
                break;
            }
            if let Some((number, sections)) = state.vitals.clone().filter(|(n, _)| *n > told) {
                told = number;
                messages.push(Message::Vitals { sections });
            }
            drop(state);
            let now = Instant::now();
            if now >= heartbeat {
                heartbeat = now + HEARTBEAT;
                messages.push(Message::Heartbeat);
                messages.extend(builds.as_mut().and_then(|b| b.news(now)));
            }
        }
        if send(stream, &Message::Sleep).is_ok() && closes(stream) {
            "has the sleep notice"
        } else {
            "did not confirm the sleep notice"
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }
}

/// What one Mac was told about the server builds.
struct BuildsReader<'a> {
    folders: &'a Folders,
    read: Option<Instant>,
    told: Option<Vec<EditorBuilds>>,
}

impl<'a> BuildsReader<'a> {
    fn new(folders: &'a Folders) -> BuildsReader<'a> {
        BuildsReader {
            folders,
            read: None,
            told: None,
        }
    }

    /// The message to send now, if there is one.
    fn news(&mut self, now: Instant) -> Option<Message> {
        if self.read.is_some_and(|t| now < t + READ_BUILDS) {
            return None;
        }
        self.read = Some(now);
        let editors = self.folders.read();
        if self.told.as_ref() == Some(&editors) {
            return None;
        }
        self.told = Some(editors.clone());
        Some(Message::ServerBuilds { editors })
    }
}

fn send(mut stream: &TcpStream, message: &Message) -> std::io::Result<()> {
    let line = serde_json::to_string(message)? + "\n";
    stream.write_all(line.as_bytes())
}

/// Whether the Mac has closed the connection. Does not wait.
fn is_closed(stream: &TcpStream) -> bool {
    if stream.set_nonblocking(true).is_err() {
        return true;
    }
    let closed = match stream.peek(&mut [0]) {
        Ok(n) => n == 0,
        Err(e) => !matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted),
    };
    closed || stream.set_nonblocking(false).is_err()
}

/// The receipt: the Mac closes the connection once it has read the notice. Whatever it sends
/// instead is thrown away.
fn closes(mut stream: &TcpStream) -> bool {
    let end = Instant::now() + RECEIPT_LIMIT;
    let _ = stream.shutdown(Shutdown::Write);
    loop {
        let left = end.saturating_duration_since(Instant::now());
        // A limit of zero is an error.
        if left.is_zero() || stream.set_read_timeout(Some(left)).is_err() {
            return false;
        }
        match stream.read(&mut [0; 256]) {
            Ok(0) => return true,
            Err(e) if e.kind() == ErrorKind::ConnectionReset => return true,
            Err(e) if e.kind() != ErrorKind::Interrupted => return false,
            _ => {}
        }
    }
}

/// A Mac that sleeps or changes network leaves its connection open. Without this, the agent would
/// keep it for many minutes, and wait for it before the host sleeps.
fn drop_dead_connection(stream: &TcpStream) {
    #[cfg(target_os = "linux")]
    let _ = socket2::SockRef::from(stream).set_tcp_user_timeout(Some(SILENCE));
    #[cfg(target_os = "macos")]
    let _ = set_drop_time(stream, SILENCE);
}

#[cfg(target_os = "macos")]
fn set_drop_time(stream: &TcpStream, time: Duration) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    /// From macOS's netinet/tcp.h: for how many seconds to send again without an answer.
    const TCP_RXT_CONNDROPTIME: libc::c_int = 0x80;
    let seconds = time.as_secs() as libc::c_int;
    // SAFETY: the pointer and the size are those of `seconds`.
    let result = unsafe {
        libc::setsockopt(
            stream.as_raw_fd(),
            libc::IPPROTO_TCP,
            TCP_RXT_CONNDROPTIME,
            (&raw const seconds).cast(),
            size_of_val(&seconds) as libc::socklen_t,
        )
    };
    match result {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

/// One line in the agent's log. On Linux, the journal adds the time.
pub fn log(text: impl std::fmt::Display) {
    #[cfg(target_os = "macos")]
    let text = format!("{} {text}", local_time());
    println!("{text}");
}

#[cfg(target_os = "macos")]
fn local_time() -> String {
    // SAFETY: both calls only write to the two values. All zeros is a valid `tm`.
    let t = unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut t: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut t);
        t
    };
    format!(
        "{}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.tm_year + 1900,
        t.tm_mon + 1,
        t.tm_mday,
        t.tm_hour,
        t.tm_min,
        t.tm_sec
    )
}

/// Why the Mac no longer hears the agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    /// The host announced that it goes to sleep.
    Sleep,
    /// No connection: the agent or the host is down.
    NotReachable(String),
    /// The host is up, but no agent listens there.
    Refused(String),
    /// Closed without a word.
    NotAllowed,
    NotAnAgent,
    /// The agent's version.
    OtherProtocol(u32),
    /// The connection worked, then broke or went silent.
    Lost(String),
}

impl std::fmt::Display for End {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            End::Sleep => f.write_str("The host goes to sleep."),
            End::NotReachable(e) | End::Refused(e) => write!(f, "The host agent cannot be reached: {e}"),
            End::NotAllowed => f.write_str(
                "The host agent closed the connection. This Mac's Tailscale IP is probably not in its allow list.",
            ),
            End::NotAnAgent => f.write_str("This is not a Pilotlight host agent."),
            End::OtherProtocol(v) if *v > PROTOCOL => f.write_str("Update Pilotlight: the host agent is newer."),
            End::OtherProtocol(_) => f.write_str("Update the host agent: Pilotlight is newer."),
            End::Lost(e) => write!(f, "The connection to the host agent was lost: {e}"),
        }
    }
}

/// `name:port`, or None for a host without an agent.
pub fn agent_address(host: &HostSettings) -> Option<String> {
    let (name, port) = (&host.tailnet_name, host.agent_port?);
    Some(match name.parse::<Ipv6Addr>() {
        Ok(ip) => format!("[{ip}]:{port}"),
        Err(_) => format!("{name}:{port}"),
    })
}

/// Connects to `address` (`name:port`) and reports each message until the connection ends.
/// Closing the connection confirms a sleep notice, so a handle that `on_connect` keeps must not
/// outlive this call for long.
pub fn follow(
    address: &str,
    on_connect: impl FnOnce(&TcpStream),
    on_message: impl FnMut(&Message),
) -> End {
    follow_within(address, SILENCE, on_connect, on_message)
}

/// Connects, and closes again after the hello.
pub(crate) fn greet(address: &str) -> Result<(), End> {
    greet_within(address, SILENCE)
}

/// For a host that announced its sleep. False = it accepts connections at most, as in a dark wake:
/// nothing shows that it is awake, or that its agent is gone.
pub(crate) fn sleep_is_over(address: &str) -> bool {
    match greet_within(address, HELLO_LIMIT) {
        // Another program on that port also means that the agent is gone.
        Ok(()) | Err(End::OtherProtocol(_) | End::Refused(_) | End::NotAnAgent) => true,
        Err(_) => false,
    }
}

fn greet_within(address: &str, silence: Duration) -> Result<(), End> {
    read_hello(&mut connect(address, silence)?).map(|_| ())
}

/// Connects, and closes again once it has the server builds. Empty = the agent is too old to
/// report them. The error is written for the user.
pub fn server_builds(address: &str) -> Result<Vec<EditorBuilds>, String> {
    let mut reader = connect(address, SILENCE).map_err(|end| end.to_string())?;
    read_hello(&mut reader).map_err(|end| end.to_string())?;
    loop {
        match next_message(&mut reader) {
            Ok(Some(Message::ServerBuilds { editors })) => return Ok(editors),
            // The builds come before the first heartbeat.
            Ok(Some(Message::Heartbeat)) => return Ok(Vec::new()),
            Ok(Some(Message::Sleep)) => return Err(End::Sleep.to_string()),
            Ok(Some(_)) => {}
            Ok(None) => return Err(End::Lost("the host agent closed it".into()).to_string()),
            Err(e) => return Err(End::Lost(reason(&e)).to_string()),
        }
    }
}

fn connect(address: &str, silence: Duration) -> Result<BufReader<TcpStream>, End> {
    let to = address.to_string();
    let connect = limited(move || {
        let connected = TcpStream::connect_timeout(&resolve(&to)?, CONNECT_LIMIT);
        Ok(connected.map_err(|e| match e.kind() {
            ErrorKind::ConnectionRefused => End::Refused(format!("{to}: {e}")),
            _ => End::NotReachable(format!("{to}: {e}")),
        }))
    });
    let stream = connect.map_err(End::NotReachable)??;
    let limit = stream.set_read_timeout(Some(silence));
    limit.map_err(|e| End::NotReachable(e.to_string()))?;
    Ok(BufReader::new(stream))
}

fn read_hello(reader: &mut impl BufRead) -> Result<Message, End> {
    match next_message(reader) {
        Ok(Some(hello @ Message::Hello { protocol: PROTOCOL })) => Ok(hello),
        Ok(Some(Message::Hello { protocol })) => Err(End::OtherProtocol(protocol)),
        Ok(None) => Err(End::NotAllowed),
        Err(e) if e.kind() == ErrorKind::ConnectionReset => Err(End::NotAllowed),
        Ok(Some(_)) => Err(End::NotAnAgent),
        Err(e) if e.kind() == ErrorKind::InvalidData => Err(End::NotAnAgent),
        Err(e) => Err(End::NotReachable(reason(&e))),
    }
}

fn follow_within(
    address: &str,
    silence: Duration,
    on_connect: impl FnOnce(&TcpStream),
    mut on_message: impl FnMut(&Message),
) -> End {
    let mut reader = match connect(address, silence) {
        Ok(reader) => reader,
        Err(end) => return end,
    };
    on_connect(reader.get_ref());
    match read_hello(&mut reader) {
        Ok(hello) => on_message(&hello),
        Err(end) => return end,
    }
    loop {
        match next_message(&mut reader) {
            Ok(Some(message)) => {
                on_message(&message);
                if message == Message::Sleep {
                    return End::Sleep;
                }
            }
            Ok(None) => return End::Lost("the host agent closed it".into()),
            Err(e) => return End::Lost(reason(&e)),
        }
    }
}

fn reason(e: &std::io::Error) -> String {
    match e.kind() {
        ErrorKind::WouldBlock | ErrorKind::TimedOut => "no message in time".into(),
        _ => e.to_string(),
    }
}

/// None = closed. Anything that is not a message is `InvalidData`.
fn next_message(reader: &mut impl BufRead) -> std::io::Result<Option<Message>> {
    let mut line = Vec::new();
    reader.take(MAX_MESSAGE).read_until(b'\n', &mut line)?;
    if line.is_empty() {
        return Ok(None);
    }
    if !line.ends_with(b"\n") {
        return Err(std::io::Error::new(
            ErrorKind::InvalidData,
            "a message is cut off or too long",
        ));
    }
    Ok(Some(serde_json::from_slice(&line)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server_builds::tests::{host, A};
    use crate::server_builds::Builds;
    use crate::test_dir::TestDir;
    use std::sync::mpsc::{channel, Receiver};

    const ME: &str = "127.0.0.1";

    #[test]
    fn the_example_file_is_a_valid_config() {
        parse_config(include_str!("../../host-agent/host-agent.example.conf")).unwrap();
    }

    #[test]
    fn refuses_a_wrong_config_and_says_where() {
        let good = "listen = 100.64.0.1:7778\nallow = 100.64.0.2\n";
        assert!(parse_config(good).is_ok());
        for (from, to, expected) in [
            ("100.64.0.1:7778", "0.0.0.0:7778", "not a Tailscale address"),
            ("allow = 100.64.0.2", "", "allow"),
            ("allow = 100.64.0.2", "allow = 192.168.1.3", "line 2"),
            (
                "allow = 100.64.0.2",
                "allow = 100.64.0.2\nvitals_every = 0",
                "line 3: \"0\" must be",
            ),
            (
                "allow",
                "host laptop",
                "line 2: unknown key \"host laptop\"",
            ),
        ] {
            let e = parse_config(&good.replace(from, to)).unwrap_err();
            assert!(e.contains(expected), "{expected}: {e}");
        }
    }

    #[test]
    fn the_config_can_say_how_often_the_vitals_come() {
        let every = |line: &str| {
            let text = format!("listen = 100.64.0.1:7778\nallow = 100.64.0.2\n{line}");
            parse_config(&text).map(|c| c.vitals_every.as_secs())
        };
        assert_eq!(every(""), Ok(5));
        assert_eq!(every("vitals_every = 1"), Ok(1));
        assert_eq!(every("vitals_every = 60"), Ok(60));
        for bad in ["61", "-1", "2.5", "5s", ""] {
            assert!(every(&format!("vitals_every = {bad}")).is_err(), "{bad}");
        }
    }

    fn start(allow: &str) -> (Arc<Agent>, String) {
        start_agent(Agent::default(), allow)
    }

    fn start_agent(agent: Agent, allow: &str) -> (Arc<Agent>, String) {
        let agent = Arc::new(agent);
        // Not a Tailscale address: the tests have none. `parse_config` is what refuses it.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let (serving, allow) = (agent.clone(), vec![allow.parse().unwrap()]);
        std::thread::spawn(move || serving.serve(&listener, &allow));
        (agent, address)
    }

    /// A Mac: its messages, then how the connection ended.
    fn mac(address: &str) -> (Receiver<Message>, std::thread::JoinHandle<End>) {
        let (tx, rx) = channel();
        let address = address.to_string();
        let end =
            std::thread::spawn(move || follow(&address, |_| (), |m| tx.send(m.clone()).unwrap()));
        (rx, end)
    }

    #[test]
    fn an_ipv6_address_gets_brackets() {
        let address = |name: &str| {
            agent_address(&HostSettings {
                tailnet_name: name.into(),
                agent_port: Some(7778),
                ..Default::default()
            })
        };
        assert_eq!(address("laptop").unwrap(), "laptop:7778");
        let v6 = "[fd7a:115c:a1e0::1]:7778";
        assert_eq!(address("fd7a:115c:a1e0::1").unwrap(), v6);
    }

    const HELLO: Message = Message::Hello { protocol: PROTOCOL };

    #[test]
    fn every_mac_gets_the_notice_before_the_host_sleeps() {
        let (agent, address) = start(ME);
        let macs = [mac(&address), mac(&address)];
        for (messages, _) in &macs {
            assert_eq!(messages.recv().unwrap(), HELLO);
        }
        let start = Instant::now();
        agent.going_to_sleep();
        assert!(start.elapsed() < RECEIPT_LIMIT, "no receipt");
        assert_eq!(agent.lock().greeted, 0);
        for (messages, end) in macs {
            assert_eq!(end.join().unwrap(), End::Sleep);
            assert_eq!(messages.recv().unwrap(), Message::Sleep);
        }
    }

    #[test]
    fn a_mac_that_does_not_answer_delays_sleep_only_briefly() {
        let (agent, address) = start(ME);
        let mut stuck = BufReader::new(TcpStream::connect(&address).unwrap());
        assert_eq!(next_message(&mut stuck).unwrap(), Some(HELLO));
        // Talking instead of closing does not help either.
        stuck.get_mut().write_all(b"wake\n").unwrap();
        let start = Instant::now();
        agent.going_to_sleep();
        let took = start.elapsed();
        assert!(
            took >= RECEIPT_LIMIT && took < RECEIPT_LIMIT * 2,
            "{took:?}"
        );
    }

    #[test]
    fn a_connection_during_sleep_is_answered_only_after_it() {
        let (agent, address) = start(ME);
        agent.going_to_sleep();
        let (messages, _) = mac(&address);
        assert!(messages.recv_timeout(Duration::from_millis(300)).is_err());
        agent.awake();
        assert_eq!(messages.recv_timeout(SILENCE), Ok(HELLO));
    }

    #[test]
    fn macs_that_give_up_during_sleep_do_not_use_up_the_connections() {
        let (agent, address) = start(ME);
        agent.going_to_sleep();
        let macs: Vec<_> = (0..MAX_CONNECTIONS)
            .map(|_| TcpStream::connect(&address).unwrap())
            .collect();
        let wait_for = |n: usize| {
            let end = Instant::now() + LOOK_FOR_GONE * 5;
            while agent.lock().connections != n {
                assert!(Instant::now() < end, "{}", agent.lock().connections);
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        wait_for(MAX_CONNECTIONS);
        drop(macs);
        wait_for(0);
    }

    #[test]
    fn a_mac_gets_the_server_builds_after_the_hello() {
        let dir = TestDir::new();
        let build = format!("home/.vscode-server/cli/servers/Stable-{A}");
        let agent = Agent::new(host(&dir, &[&build]), DEFAULT_VITALS_EVERY);
        let (_, address) = start_agent(agent, ME);
        let editors = server_builds(&address).unwrap();
        assert_eq!(editors[0].editor, "stable");
        assert_eq!(editors[0].ssh, Builds::Known(vec![A.into()]));
        let (messages, _) = mac(&address);
        assert_eq!(messages.recv().unwrap(), HELLO);
        assert_eq!(messages.recv().unwrap(), Message::ServerBuilds { editors });
    }

    #[test]
    fn vitals_come_only_while_a_mac_is_connected_and_the_host_is_awake() {
        let agent = Agent {
            vitals_every: Some(Duration::from_millis(50)),
            ..Default::default()
        };
        let (agent, address) = start_agent(agent, ME);
        let is_vitals =
            |m: &Message| matches!(m, Message::Vitals { sections } if !sections.is_empty());
        let wait_for_none = || {
            let end = Instant::now() + SILENCE;
            while agent.lock().vitals.is_some() {
                assert!(Instant::now() < end, "still reads the vitals");
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        let stream = TcpStream::connect(&address).unwrap();
        let mut first = BufReader::new(stream);
        assert_eq!(next_message(&mut first).unwrap(), Some(HELLO));
        for _ in 0..2 {
            assert!(is_vitals(&next_message(&mut first).unwrap().unwrap()));
        }
        drop(first);
        wait_for_none();

        let (messages, end) = mac(&address);
        assert_eq!(messages.recv().unwrap(), HELLO);
        assert!(is_vitals(&messages.recv_timeout(SILENCE).unwrap()));
        agent.going_to_sleep();
        assert_eq!(end.join().unwrap(), End::Sleep);
        wait_for_none();
        assert_eq!(messages.iter().last(), Some(Message::Sleep));
    }

    #[test]
    fn server_builds_are_sent_again_only_after_a_change() {
        let dir = TestDir::new();
        let folders = host(&dir, &[]);
        let mut reader = BuildsReader::new(&folders);
        let start = Instant::now();
        assert!(reader.news(start).is_some());
        assert_eq!(reader.news(start + READ_BUILDS), None, "no change");
        host(&dir, &[&format!("home/.vscode-server/bin/{A}")]);
        let soon = start + READ_BUILDS + Duration::from_secs(1);
        assert_eq!(reader.news(soon), None, "too early to read again");
        let Some(Message::ServerBuilds { editors }) = reader.news(start + READ_BUILDS * 2) else {
            panic!("the new build is missing");
        };
        assert_eq!(editors[0].ssh, Builds::Known(vec![A.into()]));
    }

    #[test]
    fn an_old_agent_has_no_server_builds() {
        let text = "{\"type\":\"hello\",\"protocol\":1}\n{\"type\":\"heartbeat\"}\n";
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let fake = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.write_all(text.as_bytes()).unwrap();
            stream
        });
        assert_eq!(server_builds(&address), Ok(vec![]));
        drop(fake.join());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_takes_the_limit_for_dead_connections() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let stream = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        set_drop_time(&stream, SILENCE).unwrap();
    }

    #[test]
    fn refuses_a_peer_that_is_not_allowed() {
        let (_, address) = start("100.64.0.2");
        assert_eq!(follow(&address, |_| (), |_| panic!()), End::NotAllowed);
    }

    /// Follows a fake agent that sends `text` and then closes, or stays silent.
    fn follow_fake(text: &str, then_close: bool) -> (Vec<Message>, End) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let text = text.to_string();
        let fake = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.write_all(text.as_bytes()).unwrap();
            (!then_close).then_some(stream)
        });
        let mut messages = Vec::new();
        let silence = Duration::from_millis(300);
        let end = follow_within(&address, silence, |_| (), |m| messages.push(m.clone()));
        drop(fake.join());
        (messages, end)
    }

    #[test]
    fn skips_what_a_newer_agent_adds() {
        let text = r#"{"type":"hello","protocol":1,"name":"x"}
{"type":"weather","rain":{"today":[1,2]}}
{"type":"heartbeat","n":1}
{"type":"sleep","kind":"hibernate"}
"#;
        let (messages, end) = follow_fake(text, false);
        assert_eq!(end, End::Sleep);
        assert_eq!(
            messages,
            [HELLO, Message::Unknown, Message::Heartbeat, Message::Sleep]
        );
    }

    #[test]
    fn tells_the_ends_apart() {
        let hello = r#"{"type":"hello","protocol":1}"#.to_string() + "\n";
        let lost = |e: &End| matches!(e, End::Lost(_));
        assert!(lost(&follow_fake(&hello, true).1));
        assert!(lost(&follow_fake(&hello, false).1), "silence");
        assert!(lost(
            &follow_fake(&(hello.clone() + "{\"type\":\"sl"), true).1
        ));
        let too_long = hello + &" ".repeat(MAX_MESSAGE as usize) + "\n";
        assert!(lost(&follow_fake(&too_long, false).1));
        for (text, expected) in [
            (
                "{\"type\":\"hello\",\"protocol\":2}\n",
                End::OtherProtocol(2),
            ),
            ("SSH-2.0-OpenSSH\r\n", End::NotAnAgent),
            ("{\"type\":\"sleep\"}\n", End::NotAnAgent),
        ] {
            assert_eq!(follow_fake(text, false).1, expected, "{text}");
        }
        let nobody = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = nobody.local_addr().unwrap().to_string();
        drop(nobody);
        assert!(matches!(follow(&address, |_| (), |_| ()), End::Refused(_)));
    }
}
