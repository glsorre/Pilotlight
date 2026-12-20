//! How the app shows the vitals at a glance: what belongs together on one line, the rest as details.
//! On the Mac and not in the host agent, so that it also works with an older agent.

use super::{bytes, vitals_text, VitalsContent, VitalsReading, VitalsSection, VitalsValue};

/// From this share on, a disk or the memory is almost full.
const ALMOST_FULL: f64 = 0.9;

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct VitalsSummary {
    /// For the user, and unique.
    pub title: String,
    /// The most important values. Empty = see `unavailable`.
    pub lines: Vec<VitalsLine>,
    /// What else the section has, for when the user wants it.
    pub details: Vec<VitalsReading>,
    /// The reason why there are no values, written for the user.
    pub unavailable: Option<String>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct VitalsLine {
    /// For the user, and unique in its section. Empty = the title of the section says it already.
    pub label: String,
    pub text: String,
    /// From 0 to 1, for a meter. None = there is no maximum.
    pub share: Option<f64>,
    pub is_almost_full: bool,
}

/// One summary for each section, in the same order.
#[uniffi::export]
pub fn summarize_vitals(sections: Vec<VitalsSection>) -> Vec<VitalsSummary> {
    sections.into_iter().map(summarize).collect()
}

pub(super) fn summarize(section: VitalsSection) -> VitalsSummary {
    let (readings, unavailable) = match section.content {
        VitalsContent::Readings(readings) => (readings, None),
        VitalsContent::Unavailable(reason) => (vec![], Some(reason)),
    };
    let (mut lines, mut details) = (Vec::new(), Vec::new());
    // The second half of a pair is already on the line of the first one.
    let mut joined = Vec::new();
    for reading in &readings {
        if joined.contains(&reading.label) {
            continue;
        }
        match line(reading, &readings) {
            Some((line, other)) => {
                lines.push(line);
                joined.extend(other);
            }
            None if vitals_text(reading.value.clone()).is_some() => details.push(reading.clone()),
            None => {}
        }
    }
    // Nothing stands out, so all of it is equally important.
    if lines.is_empty() {
        let plain = |r: VitalsReading| {
            Some(VitalsLine {
                text: vitals_text(r.value)?,
                label: r.label,
                share: None,
                is_almost_full: false,
            })
        };
        lines = std::mem::take(&mut details)
            .into_iter()
            .filter_map(plain)
            .collect();
    }
    VitalsSummary {
        title: section.title,
        lines,
        details,
        unavailable,
    }
}

/// The line that starts with this reading, and the label of the other reading on it.
fn line(reading: &VitalsReading, all: &[VitalsReading]) -> Option<(VitalsLine, Option<String>)> {
    let other = |end: &str, other_end: &str| {
        let start = reading.label.strip_suffix(end)?;
        let label = format!("{start}{other_end}");
        let found = all.iter().find(|r| r.label == label)?;
        let start = start.trim_end_matches([' ', ':']);
        Some((start.to_string(), &found.value, label))
    };
    match reading.value {
        VitalsValue::Percent(p) => {
            let label = reading.label.strip_suffix("Usage");
            let label = label.unwrap_or(&reading.label);
            let line = VitalsLine {
                label: label.trim_end_matches([' ', ':']).into(),
                text: vitals_text(reading.value.clone())?,
                share: Some(share(p, 100.0)),
                is_almost_full: false,
            };
            Some((line, None))
        }
        VitalsValue::Bytes(used) => {
            let found = other("used", "total").or_else(|| other("Used", "Total"));
            let (label, &VitalsValue::Bytes(total), joined) = found? else {
                return None;
            };
            let share = share(used as f64, total as f64);
            let line = VitalsLine {
                // Full swap is normal: what is in it can stay there for days.
                is_almost_full: share >= ALMOST_FULL && label != "Swap",
                label,
                text: used_of(used, total),
                share: Some(share),
            };
            Some((line, Some(joined)))
        }
        VitalsValue::BytesPerSecond(down) => {
            let (label, &VitalsValue::BytesPerSecond(up), joined) = other("download", "upload")?
            else {
                return None;
            };
            let line = VitalsLine {
                label,
                text: format!("{}/s down, {}/s up", bytes(down), bytes(up)),
                share: None,
                is_almost_full: false,
            };
            Some((line, Some(joined)))
        }
        _ => None,
    }
}

/// Never NaN: a host without swap has a total of 0.
fn share(part: f64, all: f64) -> f64 {
    match all > 0.0 {
        true => (part / all).clamp(0.0, 1.0),
        false => 0.0,
    }
}

/// "18.2 of 64.0 GiB": the unit only once, if it is the same.
fn used_of(used: u64, total: u64) -> String {
    if total == 0 {
        return "none".into();
    }
    let (used, total) = (bytes(used), bytes(total));
    let unit = |text: &str| text.rsplit_once(' ').map(|(_, unit)| unit.to_string());
    match used.rsplit_once(' ') {
        Some((number, u)) if Some(u) == unit(&total).as_deref() => format!("{number} of {total}"),
        _ => format!("{used} of {total}"),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{reading, Vitals, FIRST_READ};
    use super::*;

    const GIB: u64 = 1 << 30;

    fn summary(readings: Vec<VitalsReading>) -> VitalsSummary {
        summarize(VitalsSection {
            title: "Any".into(),
            content: VitalsContent::Readings(readings),
        })
    }

    fn rows(summary: &VitalsSummary) -> Vec<(&str, &str, Option<f64>)> {
        summary
            .lines
            .iter()
            .map(|l| (l.label.as_str(), l.text.as_str(), l.share))
            .collect()
    }

    fn details(summary: &VitalsSummary) -> Vec<&str> {
        summary.details.iter().map(|r| r.label.as_str()).collect()
    }

    #[test]
    fn joins_what_belongs_together() {
        let memory = summary(vec![
            reading("Used", VitalsValue::Bytes(16 * GIB)),
            reading("Available", VitalsValue::Bytes(48 * GIB)),
            reading("Total", VitalsValue::Bytes(64 * GIB)),
            reading("Swap used", VitalsValue::Bytes(512 << 20)),
            reading("Swap total", VitalsValue::Bytes(2 * GIB)),
        ]);
        let expected = [
            ("", "16.0 of 64.0 GiB", Some(0.25)),
            ("Swap", "512.0 MiB of 2.0 GiB", Some(0.25)),
        ];
        assert_eq!(rows(&memory), expected);
        assert_eq!(details(&memory), ["Available"]);

        let network = summary(vec![
            reading("eth0: download", VitalsValue::BytesPerSecond(1536)),
            reading("eth0: upload", VitalsValue::BytesPerSecond(10)),
            reading("eth0: received in total", VitalsValue::Bytes(GIB)),
        ]);
        assert_eq!(
            rows(&network),
            [("eth0", "1.5 KiB/s down, 10 B/s up", None)]
        );
        assert_eq!(details(&network), ["eth0: received in total"]);

        let gpu = summary(vec![
            reading("GPU 1: Usage", VitalsValue::Percent(50.0)),
            reading("GPU 1: Memory used", VitalsValue::Bytes(GIB)),
            reading("GPU 1: Memory total", VitalsValue::Bytes(4 * GIB)),
            reading("GPU 1: Model", VitalsValue::Text("x".into())),
        ]);
        let expected = [
            ("GPU 1", "50 %", Some(0.5)),
            ("GPU 1: Memory", "1.0 of 4.0 GiB", Some(0.25)),
        ];
        assert_eq!(rows(&gpu), expected);
    }

    #[test]
    fn shows_everything_if_nothing_stands_out() {
        let temperature = summary(vec![
            reading("CPU", VitalsValue::Celsius(54.0)),
            reading("New", VitalsValue::Unknown {}),
            // Half of a pair.
            reading("Memory used", VitalsValue::Bytes(GIB)),
        ]);
        let expected = [("CPU", "54 °C", None), ("Memory used", "1.0 GiB", None)];
        assert_eq!(rows(&temperature), expected);
        assert!(temperature.details.is_empty());
    }

    #[test]
    fn warns_of_a_full_disk_but_not_of_full_or_missing_swap() {
        let is_full = |name: &str, used, total| {
            let summary = summary(vec![
                reading(format!("{name} used"), VitalsValue::Bytes(used)),
                reading(format!("{name} total"), VitalsValue::Bytes(total)),
            ]);
            (summary.lines[0].is_almost_full, summary.lines[0].share)
        };
        assert_eq!(is_full("System:", 95, 100), (true, Some(0.95)));
        assert_eq!(is_full("System:", 80, 100), (false, Some(0.8)));
        assert_eq!(is_full("Swap", 100, 100), (false, Some(1.0)));
        assert_eq!(is_full("Swap", 0, 0), (false, Some(0.0)));
    }

    /// The plugins and the summary must agree on the labels.
    #[test]
    fn summarizes_the_vitals_of_this_computer() {
        let mut vitals = Vitals::start();
        std::thread::sleep(FIRST_READ);
        let summaries = summarize_vitals(vitals.read());
        let find = |title| summaries.iter().find(|s| s.title == title).unwrap();
        let cpu = find("CPU");
        assert_eq!((cpu.lines.len(), cpu.lines[0].label.as_str()), (1, ""));
        assert!(details(cpu).contains(&"Each core"), "{cpu:?}");
        let labels = |title| {
            let lines = find(title).lines.iter();
            lines.map(|l| l.label.as_str()).collect::<Vec<_>>()
        };
        assert_eq!(labels("Memory"), ["", "Swap"]);
        let disk = find("Disk");
        assert!(disk.lines.iter().all(|l| l.share.is_some()), "{disk:?}");
        assert!(disk.details.is_empty(), "{disk:?}");
    }
}
