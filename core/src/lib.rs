uniffi::setup_scaffolding!();

pub mod config;
pub(crate) mod editors;
pub mod host_agent;
pub mod host_over_ssh;
pub mod host_watch;
pub(crate) mod mesh;
pub mod quick_actions;
pub mod relay;
pub mod reminders;
pub mod server_builds;
pub mod settings;
#[cfg(target_os = "linux")]
pub mod sleep;
#[cfg(target_os = "macos")]
#[path = "sleep_mac.rs"]
pub mod sleep;
pub mod ssh;
pub mod ssh_route;
pub mod status;
pub mod vitals;
pub mod vscode;
pub mod wake;
pub mod wake_host;

/// The text is written for the user.
#[derive(Debug, uniffi::Error)]
#[uniffi(flat_error)]
pub enum CoreError {
    Failed(String),
}

impl std::fmt::Display for CoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let CoreError::Failed(text) = self;
        f.write_str(text)
    }
}

impl std::error::Error for CoreError {}

impl From<String> for CoreError {
    fn from(text: String) -> CoreError {
        CoreError::Failed(text)
    }
}

#[cfg(test)]
mod test_dir {
    use std::sync::atomic::{AtomicU32, Ordering};

    /// An empty folder with a space in its name, like "Application Support". Deleted on drop.
    pub struct TestDir(std::path::PathBuf);

    impl TestDir {
        pub fn new() -> TestDir {
            static COUNT: AtomicU32 = AtomicU32::new(0);
            let n = COUNT.fetch_add(1, Ordering::Relaxed);
            let name = format!("pilotlight test {}-{n}", std::process::id());
            let dir = std::env::temp_dir().join(name);
            std::fs::create_dir_all(&dir).unwrap();
            TestDir(dir)
        }

        pub fn path(&self, name: &str) -> String {
            self.0.join(name).to_str().unwrap().to_string()
        }

        /// A fake command-line tool.
        pub fn script(&self, name: &str, text: &str) -> String {
            use std::os::unix::fs::PermissionsExt;
            let path = self.path(name);
            std::fs::write(
                &path,
                format!("#!/bin/sh\n[ \"$1\" = ready ] && exit\n{text}\n"),
            )
            .unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            // A process that another test is starting can hold the new file open for a moment,
            // and until then running it fails with "Text file busy".
            while let Err(e) = std::process::Command::new(&path).arg("ready").status() {
                assert_eq!(e.kind(), std::io::ErrorKind::ExecutableFileBusy, "{e}");
            }
            path
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}
