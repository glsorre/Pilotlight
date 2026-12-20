//! The Mac's view of one host over time: checks how it is reached, follows its host agent, and
//! remembers the sleep notice. Only a notice turns "unreachable" into "asleep".

use crate::host_agent::{agent_address, follow, greet, End, Message};
use crate::server_builds::EditorBuilds;
use crate::settings::HostSettings;
use crate::status::{check_host, CheckListener, Path, Status};
use crate::CoreError;
use std::net::{Shutdown, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

/// A host still answers for a moment after its notice. Only a later answer proves that it woke up,
/// or never slept.
const FALLS_ASLEEP: Duration = Duration::from_secs(15);
const NO_PORT: &str = "This host has no host agent port.";

#[uniffi::export(with_foreign)]
pub trait AgentListener: Send + Sync {
    fn on_connected(&self);
    /// Right after `on_connected`, and again after each change. Empty = the agent is too old to
    /// report them.
    fn on_builds(&self, builds: Vec<EditorBuilds>);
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

    /// `check_host`, but "asleep" for a host that announced its sleep.
    pub fn check(
        &self,
        tailscale: Option<String>,
        host: HostSettings,
        listener: Arc<dyn CheckListener>,
    ) -> Status {
        let start = SystemTime::now();
        self.with_notice(start, check_host(tailscale, host, listener))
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
        let mut has_builds = false;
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
                // The builds come before the first heartbeat.
                Message::Heartbeat if !has_builds => {
                    has_builds = true;
                    drop(state);
                    listener.on_builds(Vec::new());
                }
                Message::Heartbeat | Message::Unknown => {}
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

impl HostWatch {
    /// `start`: when the check began.
    fn with_notice(&self, start: SystemTime, status: Status) -> Status {
        let mut state = self.lock();
        let Some(since) = state.notice else {
            return status;
        };
        if status.path == Path::Unreachable {
            return Status {
                path: Path::Asleep { since },
                ..status
            };
        }
        if start.duration_since(since).is_ok_and(|t| t > FALLS_ASLEEP) {
            state.notice = None;
        }
        status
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

    fn checked(watch: &HostWatch, start: SystemTime, path: Path) -> Path {
        let detail = String::new();
        watch.with_notice(start, Status { path, detail }).path
    }

    fn is_asleep(path: Path) -> bool {
        matches!(path, Path::Asleep { .. })
    }

    #[test]
    fn asleep_needs_a_notice_and_no_answer() {
        let (agent, host) = start_agent();
        let watch = HostWatch::new();
        let now = SystemTime::now;
        let end = follow_in_thread(&watch, &host);
        assert_eq!(
            checked(&watch, now(), Path::Unreachable),
            Path::Unreachable,
            "no notice"
        );

        let start = std::time::Instant::now();
        agent.going_to_sleep();
        assert!(start.elapsed() < Duration::from_secs(1), "no receipt");
        assert!(end.recv_timeout(LIMIT).unwrap().check_now);
        // Still falling asleep: this answer does not cancel the notice.
        assert_eq!(checked(&watch, now(), Path::Lan), Path::Lan);
        assert!(is_asleep(checked(&watch, now(), Path::Unreachable)));
        // A network change or the Mac's own sleep.
        watch.stop();
        assert!(is_asleep(checked(&watch, now(), Path::Unreachable)));

        // It sleeps, wakes up, and then loses its power.
        let later = now() + FALLS_ASLEEP * 2;
        assert_eq!(checked(&watch, later, Path::Lan), Path::Lan);
        assert_eq!(checked(&watch, later, Path::Unreachable), Path::Unreachable);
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
        let path = checked(&watch, SystemTime::now(), Path::Unreachable);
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
