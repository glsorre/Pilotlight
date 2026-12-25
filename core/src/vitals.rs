//! Host vitals: what the host agent reads about its host, as sections that the app shows without
//! knowing where they come from. To add a source, write a plugin and add it to `PLUGINS`.

mod containers;
mod cpu;
mod disk;
mod gpu;
pub mod history;
mod memory;
mod network;
pub(crate) mod over_ssh;
mod processes;
pub mod summary;
#[cfg(feature = "temperature")]
mod temperature;
mod uptime;

pub(crate) use containers::problem;
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Usage and speed are differences between two reads, so the first read comes this long after the
/// start of the plugins.
pub(crate) const FIRST_READ: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, uniffi::Record)]
pub struct VitalsSection {
    /// For the user.
    pub title: String,
    pub content: VitalsContent,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "snake_case")]
pub enum VitalsContent {
    Readings(Vec<VitalsReading>),
    /// The reason, written for the user.
    Unavailable(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, uniffi::Record)]
pub struct VitalsReading {
    /// For the user.
    pub label: String,
    pub value: VitalsValue,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "snake_case")]
pub enum VitalsValue {
    Text(String),
    Count(u64),
    Percent(f64),
    /// One for each part of the same thing, such as the cores of a CPU.
    Percents(Vec<f64>),
    Bytes(u64),
    BytesPerSecond(u64),
    Celsius(f64),
    Seconds(u64),
    /// From a newer agent. Without it, one new kind of value would end the connection.
    #[serde(untagged)]
    Unknown {},
}

/// None = this version does not know the value, so do not show it.
#[uniffi::export]
pub fn vitals_text(value: VitalsValue) -> Option<String> {
    Some(match value {
        VitalsValue::Text(text) => text,
        VitalsValue::Count(n) => n.to_string(),
        VitalsValue::Percent(p) => format!("{p:.0} %"),
        VitalsValue::Percents(all) => {
            let all: Vec<_> = all.iter().map(|p| format!("{p:.0}")).collect();
            format!("{} %", all.join(" "))
        }
        VitalsValue::Bytes(n) => bytes(n),
        VitalsValue::BytesPerSecond(n) => bytes(n) + "/s",
        VitalsValue::Celsius(t) => format!("{t:.0} °C"),
        VitalsValue::Seconds(n) => duration(n),
        VitalsValue::Unknown {} => return None,
    })
}

fn bytes(n: u64) -> String {
    let (mut size, mut unit) = (n as f64, "B");
    for larger in ["KiB", "MiB", "GiB", "TiB"] {
        // 1023.95 would become "1024.0".
        if size < 1023.95 {
            break;
        }
        (size, unit) = (size / 1024.0, larger);
    }
    match unit {
        "B" => format!("{n} B"),
        _ => format!("{size:.1} {unit}"),
    }
}

/// Sections that the app no longer shows. Hosts update themselves, so older host agents still send
/// them for a while.
const RETIRED: &[&str] = &["Coding agents"];

pub(crate) fn without_retired(sections: Vec<VitalsSection>) -> Vec<VitalsSection> {
    let is_shown = |s: &VitalsSection| !RETIRED.contains(&s.title.as_str());
    sections.into_iter().filter(is_shown).collect()
}

pub(crate) fn duration(seconds: u64) -> String {
    let (minutes, hours, days) = (seconds / 60, seconds / 3600, seconds / 86400);
    match (days, hours, minutes) {
        (0, 0, 0) => format!("{seconds} s"),
        (0, 0, _) => format!("{minutes} min"),
        (0, _, _) => format!("{hours} h {} min", minutes % 60),
        _ => format!("{days} d {} h", hours % 24),
    }
}

/// One source of vitals. It only reads: it never changes the host, and never reads the command line
/// of a process, because that can contain a prompt or a password.
trait Plugin {
    /// The error is the reason why there are no values, written for the user.
    fn read(&mut self) -> Result<Vec<VitalsReading>, String>;
}

type Started = Result<Box<dyn Plugin>, String>;

struct Entry {
    /// For the user.
    title: &'static str,
    start: fn() -> Started,
    /// The same values without a host agent. None = only the agent reads them.
    over_ssh: Option<over_ssh::Part>,
}

/// In the order in which the app shows them.
const PLUGINS: &[Entry] = &[
    Entry {
        title: "CPU",
        start: cpu::start,
        over_ssh: Some(cpu::OVER_SSH),
    },
    Entry {
        title: "Memory",
        start: memory::start,
        over_ssh: Some(memory::OVER_SSH),
    },
    Entry {
        title: "GPU",
        start: gpu::start,
        over_ssh: None,
    },
    #[cfg(feature = "temperature")]
    Entry {
        title: "Temperature",
        start: temperature::start,
        over_ssh: None,
    },
    Entry {
        title: "Disk",
        start: disk::start,
        over_ssh: Some(disk::OVER_SSH),
    },
    Entry {
        title: "Network",
        start: network::start,
        over_ssh: Some(network::OVER_SSH),
    },
    Entry {
        title: "Containers",
        start: containers::start,
        over_ssh: None,
    },
    Entry {
        title: "Uptime",
        start: uptime::start,
        over_ssh: Some(uptime::OVER_SSH),
    },
];

/// All plugins, started.
pub(crate) struct Vitals(Vec<(&'static str, Started)>);

impl Vitals {
    pub fn start() -> Vitals {
        Vitals(PLUGINS.iter().map(|p| (p.title, (p.start)())).collect())
    }

    pub fn read(&mut self) -> Vec<VitalsSection> {
        let read = |(title, plugin): &mut (&'static str, Started)| {
            let readings = match plugin {
                Ok(plugin) => plugin.read(),
                Err(e) => Err(e.clone()),
            };
            VitalsSection {
                title: title.to_string(),
                content: match readings {
                    Ok(readings) => VitalsContent::Readings(readings),
                    Err(e) => VitalsContent::Unavailable(e),
                },
            }
        };
        self.0.iter_mut().map(read).collect()
    }
}

fn reading(label: impl Into<String>, value: VitalsValue) -> VitalsReading {
    VitalsReading {
        label: label.into(),
        value,
    }
}

/// For percent and Celsius. One decimal is enough, and keeps the messages short.
fn rounded(p: f32) -> f64 {
    (f64::from(p) * 10.0).round() / 10.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_plugin_reads_this_computer() {
        let mut vitals = Vitals::start();
        std::thread::sleep(FIRST_READ);
        let sections = vitals.read();
        let titles: Vec<_> = sections.iter().map(|s| s.title.as_str()).collect();
        let expected: Vec<_> = PLUGINS.iter().map(|p| p.title).collect();
        assert_eq!(titles, expected);
        // A computer without a network is possible, one without a CPU or memory is not.
        for section in &sections[..2] {
            let VitalsContent::Readings(readings) = &section.content else {
                panic!("{section:?}");
            };
            assert!(!readings.is_empty(), "{section:?}");
        }
        let text = serde_json::to_string(&sections).unwrap();
        let back: Vec<VitalsSection> = serde_json::from_str(&text).unwrap();
        assert_eq!(back, sections);
    }

    #[test]
    fn a_section_of_an_older_agent_is_not_shown() {
        let text = r#"[{"title":"CPU","content":{"unavailable":"no"}},
            {"title":"Coding agents","content":{"unavailable":"no"}}]"#;
        let sections: Vec<VitalsSection> = serde_json::from_str(text).unwrap();
        let shown = without_retired(sections);
        let titles: Vec<_> = shown.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["CPU"]);
        assert!(PLUGINS.iter().all(|p| !RETIRED.contains(&p.title)));
    }

    #[test]
    fn a_new_kind_of_value_is_skipped() {
        let text = r#"[{"label":"a","value":{"kelvin":314.5}},{"label":"b","value":{"count":8}}]"#;
        let readings: Vec<VitalsReading> = serde_json::from_str(text).unwrap();
        assert_eq!(readings[0].value, VitalsValue::Unknown {});
        assert_eq!(readings[1].value, VitalsValue::Count(8));
        assert_eq!(vitals_text(VitalsValue::Unknown {}), None);
    }

    #[test]
    fn writes_sizes_and_times_for_people() {
        for (n, text) in [
            (0, "0 B"),
            (1023, "1023 B"),
            (1024, "1.0 KiB"),
            (1024 * 1024 - 1, "1.0 MiB"),
            (34_359_738_368, "32.0 GiB"),
            (5 << 50, "5120.0 TiB"),
        ] {
            assert_eq!(bytes(n), text);
        }
        for (n, text) in [
            (59, "59 s"),
            (3599, "59 min"),
            (11_400, "3 h 10 min"),
            (86_400, "1 d 0 h"),
        ] {
            assert_eq!(duration(n), text);
        }
        let text = vitals_text(VitalsValue::BytesPerSecond(1536));
        assert_eq!(text.unwrap(), "1.5 KiB/s");
    }
}
