//! The vitals of a Linux host without a host agent: one script reads the values, and the app makes the
//! same sections of them as an agent does. Each plugin has its own part of the script.

use super::{Entry, VitalsContent, VitalsReading, VitalsSection, PLUGINS};

/// How one plugin reads its values over SSH.
pub(super) struct Part {
    /// For `sh` on Linux. It only reads, and what it prints follows the rules for vitals.
    pub script: &'static str,
    /// Its values are differences, so it runs twice.
    pub is_rate: bool,
    /// The error is the reason why there are no values, written for the user.
    pub read: fn(&Reads) -> Result<Vec<VitalsReading>, String>,
}

/// What a part of the script printed.
pub(super) struct Reads<'a> {
    /// Empty if it is no rate.
    pub first: &'a str,
    pub last: &'a str,
    /// Between the two, and never 0.
    pub seconds: f64,
}

const MARK: &str = "#pilotlight ";

/// For `sh`: what follows it belongs to `name`, for `part_of`.
pub(crate) fn mark(name: &str) -> String {
    format!("printf '\\n{MARK}%s\\n' '{name}'\n")
}

/// What was printed after `mark(name)`. Empty = nothing.
pub(crate) fn part_of<'a>(output: &'a str, name: &str) -> &'a str {
    let start = format!("\n{MARK}{name}\n");
    let Some(at) = output.find(&start) else {
        return "";
    };
    let rest = &output[at + start.len()..];
    let end = rest.find(&format!("\n{MARK}"));
    // With the end of its last line.
    end.map_or(rest, |end| &rest[..end + 1])
}

fn parts() -> impl Iterator<Item = (&'static Entry, &'static Part)> {
    PLUGINS
        .iter()
        .filter_map(|p| Some((p, p.over_ssh.as_ref()?)))
}

/// Takes a bit more than a second.
pub(crate) fn script() -> String {
    let round = |name: &str, only_rates: bool| {
        let mut text = mark(&format!("{name} time")) + "cat /proc/uptime\n";
        for (entry, part) in parts().filter(|(_, p)| p.is_rate || !only_rates) {
            text += &mark(&format!("{name} {}", entry.title));
            text += &format!("{{\n{}\n}} 2>/dev/null\n", part.script.trim());
        }
        text
    };
    [
        round("first", true),
        "sleep 1\n".into(),
        round("last", false),
    ]
    .concat()
}

/// The sections, from the output of `script`.
pub(crate) fn read(output: &str) -> Vec<VitalsSection> {
    let time = |name: &str| uptime(part_of(output, &format!("{name} time")));
    let seconds = time("last").zip(time("first")).map(|(b, a)| b - a);
    let seconds = seconds.filter(|s| *s > 0.0).unwrap_or(1.0);
    let section = |(entry, part): (&Entry, &Part)| {
        let result = (part.read)(&Reads {
            first: part_of(output, &format!("first {}", entry.title)),
            last: part_of(output, &format!("last {}", entry.title)),
            seconds,
        });
        VitalsSection {
            title: entry.title.into(),
            content: match result {
                Ok(readings) => VitalsContent::Readings(readings),
                Err(reason) => VitalsContent::Unavailable(reason),
            },
        }
    };
    parts().map(section).collect()
}

/// In seconds, from `/proc/uptime`.
pub(super) fn uptime(text: &str) -> Option<f64> {
    text.split_whitespace().next()?.parse().ok()
}
