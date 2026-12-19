//! Hears from systemd-logind when this host suspends or hibernates (issue #7).

use futures_util::StreamExt;
use zbus::{proxy, Connection, OwnedFd};

#[proxy(
    interface = "org.freedesktop.login1.Manager",
    default_service = "org.freedesktop.login1",
    default_path = "/org/freedesktop/login1"
)]
trait Logind {
    /// The lock lasts until the file is closed.
    fn inhibit(&self, what: &str, who: &str, why: &str, mode: &str) -> zbus::Result<OwnedFd>;

    /// `start`: true right before the sleep, false right after it.
    #[zbus(signal)]
    fn prepare_for_sleep(&self, start: bool) -> zbus::Result<()>;
}

/// Calls `going_to_sleep` before each sleep, which waits until it returns or logind's own limit
/// (5 s by default) is over, and `awake` after it. Returns only if logind cannot be heard.
pub fn watch(going_to_sleep: impl Fn(), awake: impl Fn()) -> String {
    zbus::block_on(async {
        let result = match Connection::system().await {
            Ok(bus) => watch_on(&bus, going_to_sleep, awake).await,
            Err(e) => Err(e),
        };
        match result {
            Ok(()) => "the connection to logind ended".to_string(),
            Err(e) => format!("cannot hear from logind: {e}"),
        }
    })
}

// shortcut: if logind itself restarts, the lock is gone until the next sleep is over, so that one
// notice may come too late. The host then shows as "unreachable".
async fn watch_on(
    bus: &Connection,
    going_to_sleep: impl Fn(),
    awake: impl Fn(),
) -> zbus::Result<()> {
    let logind = LogindProxy::new(bus).await?;
    // "delay" cannot prevent the sleep, only hold it back for a moment.
    let why = "Tells your Mac that this host goes to sleep";
    let lock = || logind.inhibit("sleep", "Pilotlight", why, "delay");
    let mut signals = logind.receive_prepare_for_sleep().await?;
    let mut held = Some(lock().await?);
    while let Some(signal) = signals.next().await {
        if signal.args()?.start {
            going_to_sleep();
            held = None;
        } else {
            awake();
            held = Some(lock().await?);
        }
    }
    drop(held);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::os::unix::net::UnixStream;
    use std::sync::{Arc, Mutex};
    use zbus::{connection::Builder, interface, object_server::SignalEmitter, Guid};

    type Log = Arc<Mutex<Vec<String>>>;

    /// Keeps the other end of each lock it gives out.
    struct FakeLogind(Log, Arc<Mutex<Vec<UnixStream>>>);

    #[interface(name = "org.freedesktop.login1.Manager")]
    impl FakeLogind {
        fn inhibit(&self, what: &str, _who: &str, _why: &str, mode: &str) -> OwnedFd {
            let (ours, theirs) = UnixStream::pair().unwrap();
            self.0.lock().unwrap().push(format!("{mode} {what}"));
            self.1.lock().unwrap().push(ours);
            std::os::fd::OwnedFd::from(theirs).into()
        }

        #[zbus(signal)]
        async fn prepare_for_sleep(to: &SignalEmitter<'_>, start: bool) -> zbus::Result<()>;
    }

    #[test]
    fn holds_the_lock_until_the_notice_is_out() {
        let (log, locks) = (Log::default(), Arc::new(Mutex::new(Vec::new())));
        let (ours, theirs) = UnixStream::pair().unwrap();
        let fake = FakeLogind(log.clone(), locks.clone());
        let path = "/org/freedesktop/login1";
        let say = |text: &str| log.lock().unwrap().push(text.to_string());
        // Closed = released.
        let released = |n: usize| {
            let mut lock = &locks.lock().unwrap()[n];
            lock.set_nonblocking(true).unwrap();
            matches!(lock.read(&mut [0]), Ok(0))
        };
        zbus::block_on(async {
            let server = Builder::unix_stream(ours)
                .server(Guid::generate())
                .p2p()
                .serve_at(path, fake)
                .build();
            let client = Builder::unix_stream(theirs).p2p().build();
            let (server, client) = futures_util::join!(server, client);
            let (server, client) = (server.unwrap(), client.unwrap());

            let going_to_sleep = || say(&format!("notice, released: {}", released(0)));
            let watching = watch_on(&client, going_to_sleep, || say("awake"));
            let logind = async {
                let wait_for = |n: usize| {
                    let log = &log;
                    futures_util::future::poll_fn(move |cx| {
                        if log.lock().unwrap().len() >= n {
                            return std::task::Poll::Ready(());
                        }
                        cx.waker().wake_by_ref();
                        std::task::Poll::Pending
                    })
                };
                let to = SignalEmitter::new(&server, path).unwrap();
                wait_for(1).await;
                FakeLogind::prepare_for_sleep(&to, true).await.unwrap();
                wait_for(2).await;
                FakeLogind::prepare_for_sleep(&to, false).await.unwrap();
                wait_for(4).await;
            };
            futures_util::pin_mut!(watching, logind);
            futures_util::future::select(watching, logind).await;
        });
        assert_eq!(
            *log.lock().unwrap(),
            [
                "delay sleep",
                "notice, released: false",
                "awake",
                "delay sleep"
            ]
        );
        assert!(released(0));
    }
}
