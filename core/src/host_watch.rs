//! The Mac's view of one host over time: checks how it is reached, follows its host agent, and
//! remembers the sleep notice. Only a notice makes a host "asleep", and an answer to Tailscale does
//! not end it: a Mac also answers during a dark wake. The host agent's hello does.

use crate::host_agent::{agent_address, follow, greet, sleep_is_over, End, Message};
use crate::server_builds::EditorBuilds;
use crate::settings::HostSettings;
use crate::status::{check_host, CheckListener, Path, Status};
use crate::vitals::{without_retired, VitalsSection};
use crate::CoreError;
use std::net::{Shutdown, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

/// A host still answers for a moment after its notice. Without Tailscale the agent cannot be asked,
/// so then a later answer has to be enough.
const FALLS_ASLEEP: Duration = Duration::from_secs(15);
const NO_PORT: &str = "This host has no host agent port.";

#[uniffi::export(with_foreign)]
pub trait AgentListener: Send + Sync {
    fn on_connected(&self);
    /// Right after `on_connected`, and again after each change. Empty = the agent is too old to
    /// report them.
    fn on_builds(&self, builds: Vec<EditorBuilds>);
    /// Every few seconds. Empty = the agent is too old to report them.
    fn on_vitals(&self, sections: Vec<VitalsSection>);
}

/// Why `follow` returned.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AgentEnd {
    /// Written for the user.
    pub message: String,
    /// The host may have changed: check it again now.
    pub check_now: bool,
}

#[derive(Default, uniffi::Object)]
pub struct HostWatch {
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// When the notice came, by the Mac's clock.
    notice: Option<SystemTime>,
    /// Which call of `follow` counts. An older one may still be running out.
    run: u64,
    stream: Option<TcpStream>,
}

#[uniffi::export]
impl HostWatch {
    #[uniffi::constructor]
    pub fn new() -> Arc<HostWatch> {
        Arc::default()
    }

    /// `check_host`, but "asleep" for a host that announced its sleep, until its agent says hello or
    /// is gone.
    pub fn check(
        &self,
        tailscale: Option<String>,
        host: HostSettings,
        listener: Arc<dyn CheckListener>,
    ) -> Status {
        let start = SystemTime::now();
        // A first answer does not tell yet whether the host is awake.
        let listener = match self.lock().notice {
            Some(_) => Arc::new(Quiet),
            None => listener,
        };
        let address = agent_address(&host);
        self.with_notice(start, address, check_host(tailscale, host, listener))
    }

    /// Listens to the host agent until the connection ends, often for hours: call it off the main
    /// thread. Ends an earlier call.
    pub fn follow(&self, host: HostSettings, listener: Arc<dyn AgentListener>) -> AgentEnd {
        let Some(address) = agent_address(&host) else {
            return AgentEnd {
                message: NO_PORT.into(),
                check_now: false,
            };
        };
        self.stop();
        let run = self.lock().run;
        let on_connect = |stream: &TcpStream| {
            let mut state = self.lock();
            if state.run == run {
                state.stream = stream.try_clone().ok();
            } else {
                let _ = stream.shutdown(Shutdown::Both);
            }
        };
        let (mut has_builds, mut has_vitals) = (false, false);
        let end = follow(&address, on_connect, |message| {
            let mut state = self.lock();
            if state.run != run {
                return;
            }
            match message {
                Message::Hello { .. } => {
                    state.notice = None;
                    drop(state);
                    listener.on_connected();
                }
                Message::Sleep => state.notice = Some(SystemTime::now()),
                Message::ServerBuilds { editors } => {
                    has_builds = true;
                    drop(state);
                    listener.on_builds(editors.clone());
                }
                Message::Vitals { sections } => {
                    has_vitals = true;
                    drop(state);
                    listener.on_vitals(without_retired(sections.clone()));
                }
                // The builds come before the first heartbeat, and so do the vitals, unless reading
                // them is slow. Then the next message corrects it.
                Message::Heartbeat => {
                    drop(state);
                    if !std::mem::replace(&mut has_builds, true) {
                        listener.on_builds(Vec::new());
                    }
                    if !std::mem::replace(&mut has_vitals, true) {
                        listener.on_vitals(Vec::new());
                    }
                }
                Message::Unknown => {}
            }
        });
        let mut state = self.lock();
        if state.run == run {
            // The last handle: this closes the connection, which is the receipt for the notice.
            state.stream = None;
        }
        AgentEnd {
            message: end.to_string(),
            check_now: matches!(end, End::Sleep | End::Lost(_)),
        }
    }

    /// Ends `follow`. The notice stays.
    pub fn stop(&self) {
        let mut state = self.lock();
        state.run += 1;
        if let Some(stream) = state.stream.take() {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
}

struct Quiet;
impl CheckListener for Quiet {
    fn on_progress(&self, _: Status) {}
}

impl HostWatch {
    /// `start`: when the check began. `agent`: its address.
    fn with_notice(&self, start: SystemTime, agent: Option<String>, status: Status) -> Status {
        let Some(since) = self.lock().notice else {
            return status;
        };
        let is_over = match status.path {
            Path::Unreachable => false,
            Path::Lan | Path::TailscaleDirect | Path::TailscaleRelayed => {
                agent.is_none_or(|a| sleep_is_over(&a))
            }
            _ => {
                if start.duration_since(since).is_ok_and(|t| t > FALLS_ASLEEP) {
                    self.lock().notice = None;
                }
                return status;
            }
        };
        // Asking took a moment: there may be a hello or another notice by now.
        let mut state = self.lock();
        if is_over && state.notice == Some(since) {
            state.notice = None;
        }
        match state.notice {
            Some(since) => Status {
                path: Path::Asleep { since },
                ..status
            },
            None => status,
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }
}

/// Waits for the host agent's first message only. Ok = it runs and allows this Mac.
#[uniffi::export]
pub fn check_agent(host: HostSettings) -> Result<(), CoreError> {
    let address = agent_address(&host).ok_or_else(|| NO_PORT.to_string())?;
    Ok(greet(&address).map_err(|end| end.to_string())?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host_agent::Agent;
    use std::net::TcpListener;
    use std::sync::mpsc::{channel, Receiver, Sender};

    const LIMIT: Duration = Duration::from_secs(5);

    struct Connected(Mutex<Sender<()>>);
    impl AgentListener for Connected {
        fn on_connected(&self) {
            let _ = self.0.lock().unwrap().send(());
        }
        fn on_builds(&self, _: Vec<EditorBuilds>) {}
        fn on_vitals(&self, _: Vec<VitalsSection>) {}
    }

    fn start_agent() -> (Arc<Agent>, HostSettings) {
        let agent = Arc::new(Agent::default());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = HostSettings {
            tailnet_name: "127.0.0.1".into(),
            agent_port: Some(listener.local_addr().unwrap().port()),
            ..Default::default()
        };
        let serving = agent.clone();
        std::thread::spawn(move || serving.serve(&listener, &["127.0.0.1".parse().unwrap()]));
        (agent, host)
    }

    /// Returns once connected. The receiver gets the end.
    fn follow_in_thread(watch: &Arc<HostWatch>, host: &HostSettings) -> Receiver<AgentEnd> {
        let (connected, is_connected) = channel();
        let (tx, end) = channel();
        let (watch, host) = (watch.clone(), host.clone());
        std::thread::spawn(move || {
            tx.send(watch.follow(host, Arc::new(Connected(Mutex::new(connected)))))
        });
        is_connected.recv_timeout(LIMIT).unwrap();
        end
    }

    fn checked(watch: &HostWatch, host: &HostSettings, start: SystemTime, path: Path) -> Path {
        let status = Status {
            path,
            detail: String::new(),
        };
        watch.with_notice(start, agent_address(host), status).path
    }

    fn is_asleep(path: Path) -> bool {
        matches!(path, Path::Asleep { .. })
    }

    #[test]
    fn a_host_is_asleep_from_the_notice_until_its_agent_says_hello() {
        let (agent, host) = start_agent();
        let watch = HostWatch::new();
        let check = |path| checked(&watch, &host, SystemTime::now(), path);
        let end = follow_in_thread(&watch, &host);
        assert_eq!(check(Path::Unreachable), Path::Unreachable, "no notice");

        let start = std::time::Instant::now();
        agent.going_to_sleep();
        assert!(start.elapsed() < Duration::from_secs(1), "no receipt");
        assert!(end.recv_timeout(LIMIT).unwrap().check_now);
        assert!(is_asleep(check(Path::Unreachable)));
        // A network change or the Mac's own sleep.
        watch.stop();
        assert!(is_asleep(check(Path::Unreachable)));
        // A dark wake: Tailscale and the agent's port answer, but there is no hello.
        assert!(is_asleep(check(Path::Lan)));
        assert!(is_asleep(check(Path::Unreachable)));

        // It wakes up, and then loses its power.
        agent.awake();
        assert_eq!(check(Path::Lan), Path::Lan);
        assert_eq!(check(Path::Unreachable), Path::Unreachable);
    }

    fn with_notice_now() -> Arc<HostWatch> {
        let watch = HostWatch::new();
        watch.lock().notice = Some(SystemTime::now());
        watch
    }

    #[test]
    fn without_an_agent_tailscale_counts_again() {
        let (_agent, mut host) = start_agent();
        let nobody = TcpListener::bind("127.0.0.1:0").unwrap();
        let free = nobody.local_addr().unwrap().port();
        drop(nobody);
        for port in [Some(free), None] {
            host.agent_port = port;
            let watch = with_notice_now();
            let check = |path| checked(&watch, &host, SystemTime::now(), path);
            assert!(is_asleep(check(Path::Unreachable)));
            assert_eq!(
                check(Path::TailscaleDirect),
                Path::TailscaleDirect,
                "{port:?}"
            );
            assert_eq!(check(Path::Unreachable), Path::Unreachable, "{port:?}");
        }
    }

    #[test]
    fn without_tailscale_only_a_later_answer_ends_the_sleep() {
        let (_agent, host) = start_agent();
        let watch = with_notice_now();
        let now = SystemTime::now();
        assert_eq!(checked(&watch, &host, now, Path::Internet), Path::Internet);
        assert!(is_asleep(checked(&watch, &host, now, Path::Unreachable)));
        let later = now + FALLS_ASLEEP * 2;
        checked(&watch, &host, later, Path::Internet);
        let path = checked(&watch, &host, later, Path::Unreachable);
        assert_eq!(path, Path::Unreachable);
    }

    #[test]
    fn a_new_connection_cancels_the_notice() {
        let (agent, host) = start_agent();
        let watch = HostWatch::new();
        let end = follow_in_thread(&watch, &host);
        agent.going_to_sleep();
        end.recv_timeout(LIMIT).unwrap();
        agent.awake();
        let _end = follow_in_thread(&watch, &host);
        let path = checked(&watch, &host, SystemTime::now(), Path::Unreachable);
        assert_eq!(path, Path::Unreachable);
    }

    #[test]
    fn stop_ends_the_connection_at_once() {
        let (_agent, host) = start_agent();
        let watch = HostWatch::new();
        let first = follow_in_thread(&watch, &host);
        // A second call replaces the first one.
        let second = follow_in_thread(&watch, &host);
        first.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(second.try_recv().is_err());
        watch.stop();
        second.recv_timeout(Duration::from_secs(1)).unwrap();
    }

    #[test]
    fn the_test_button_tells_if_the_agent_answers() {
        let (_agent, host) = start_agent();
        check_agent(host.clone()).unwrap();
        let no_port = HostSettings {
            agent_port: None,
            ..host
        };
        assert!(check_agent(no_port).is_err());
    }
}
