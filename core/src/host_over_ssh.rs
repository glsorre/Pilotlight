//! What the app shows of a host without a host agent: its vitals and server builds, read over SSH with
//! one fixed script. Nothing is installed on the host, nothing changes there, and nothing stays running.
//! Linux hosts only.

use crate::server_builds::{EditorBuilds, Folders};
use crate::settings::HostSettings;
use crate::ssh::{run_script, Script};
use crate::ssh_route::SshRoute;
use crate::vitals::{over_ssh, VitalsSection};
use crate::CoreError;
use std::time::Duration;

const LIMIT: Duration = Duration::from_secs(20);
const BUILDS: &str = "builds";

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct HostReport {
    pub vitals: Vec<VitalsSection>,
    pub builds: Vec<EditorBuilds>,
}

/// Whether the app reads this host over SSH. Never for one with a host agent port, also if the agent does
/// not answer: the user must see that.
#[uniffi::export]
pub fn reads_over_ssh(host: HostSettings) -> bool {
    host.agent_port.is_none() && !host.is_mac && host.ssh_name.is_some()
}

/// Takes some seconds. Only for when the user looks. Needs `ensure_ssh_key` first.
#[uniffi::export]
pub fn read_host_over_ssh(
    ssh_folder: String,
    host: HostSettings,
    route: SshRoute,
) -> Result<HostReport, CoreError> {
    if !reads_over_ssh(host.clone()) {
        return Err(CoreError::Failed("This host is not read over SSH.".into()));
    }
    let folders = Folders::over_ssh();
    match run_script(&ssh_folder, &host, route, &script(&folders), LIMIT) {
        Script::Finished {
            success: true,
            output,
        } => Ok(report(folders, &output)),
        Script::Finished { .. } => Err(CoreError::Failed(NOT_LINUX.into())),
        Script::NotStarted(e) | Script::Lost(e) => Err(e.into()),
    }
}

const NOT_LINUX: &str =
    "This host does not run Linux. Without a host agent, Pilotlight reads only Linux hosts.";

fn script(folders: &Folders) -> String {
    [
        "[ \"$(uname -s)\" = Linux ] || return 1\nexport LC_ALL=C\n",
        &over_ssh::script(),
        &over_ssh::mark(BUILDS),
        &folders.script(),
        "return 0",
    ]
    .concat()
}

fn report(folders: Folders, output: &str) -> HostReport {
    let builds = folders.with_listing(over_ssh::part_of(output, BUILDS));
    HostReport {
        vitals: over_ssh::read(output),
        builds: builds.read(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_only_linux_hosts_with_ssh_and_without_an_agent() {
        let host = HostSettings {
            ssh_name: Some("me@laptop".into()),
            ..Default::default()
        };
        assert!(reads_over_ssh(host.clone()));
        let has_agent = HostSettings {
            agent_port: Some(7778),
            ..host.clone()
        };
        let is_mac = HostSettings {
            is_mac: true,
            ..host.clone()
        };
        let no_ssh = HostSettings {
            ssh_name: None,
            ..host
        };
        for other in [has_agent, is_mac, no_ssh] {
            assert!(!reads_over_ssh(other.clone()), "{other:?}");
        }
    }

    /// Both ways to read the vitals must agree: the app shows them the same way.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_script_reads_the_same_as_a_host_agent_here() {
        use crate::vitals::{Vitals, VitalsContent, VitalsReading, VitalsValue, FIRST_READ};
        let folders = Folders::over_ssh();
        let text = format!("main() {{\n{}\n}}\nmain", script(&folders));
        let out = std::process::Command::new("sh")
            .args(["-c", &text])
            .output();
        let out = out.unwrap();
        assert!(out.status.success(), "{out:?}");
        assert!(out.stderr.is_empty(), "{out:?}");
        let here = report(folders, &String::from_utf8(out.stdout).unwrap());

        let mut agent = Vitals::start();
        std::thread::sleep(FIRST_READ);
        let agent = agent.read();
        let titles: Vec<_> = here.vitals.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["CPU", "Memory", "Disk", "Network", "Uptime"]);
        let readings = |sections: &[VitalsSection], title: &str| -> Vec<VitalsReading> {
            let section = sections.iter().find(|s| s.title == title).unwrap();
            match &section.content {
                VitalsContent::Readings(readings) => readings.clone(),
                VitalsContent::Unavailable(_) => vec![],
            }
        };
        for title in titles {
            let (ours, theirs) = (readings(&here.vitals, title), readings(&agent, title));
            let labels = |r: &[VitalsReading]| -> Vec<String> {
                r.iter().map(|r| r.label.clone()).collect()
            };
            assert_eq!(labels(&ours), labels(&theirs), "{title}");
            for (a, b) in ours.iter().zip(&theirs) {
                match (&a.value, &b.value) {
                    // These do not change between two reads.
                    (VitalsValue::Count(_), _) => assert_eq!(a, b),
                    (VitalsValue::Bytes(_), _)
                        if a.label.to_lowercase().ends_with("total")
                            && !a.label.contains(" in ") =>
                    {
                        assert_eq!(a, b)
                    }
                    (VitalsValue::Text(_), _) if a.label == "Model" => assert_eq!(a, b),
                    (VitalsValue::Seconds(a), VitalsValue::Seconds(b)) => {
                        assert!(b.abs_diff(*a) < 30, "{a} {b}")
                    }
                    (a, b) => {
                        assert_eq!(std::mem::discriminant(a), std::mem::discriminant(b))
                    }
                }
            }
        }
        // Only the name of the account differs, if it cannot read Docker's volumes.
        let agent = format!("{:?}", Folders::of_this_account().unwrap().read());
        let agent = agent.replace("the agent's account", "this SSH account");
        assert_eq!(format!("{:?}", here.builds), agent);
    }
}
