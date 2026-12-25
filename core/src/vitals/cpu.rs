//! CPU usage in total and for each core, load and model.

use super::over_ssh::{Part, Reads};
use super::{reading, rounded, Plugin, VitalsReading, VitalsValue};
use sysinfo::System;

struct Cpu(System);

pub fn start() -> Result<Box<dyn Plugin>, String> {
    let mut system = System::new().map_err(|e| e.to_string())?;
    system.refresh_cpu_usage();
    Ok(Box::new(Cpu(system)))
}

impl Plugin for Cpu {
    fn read(&mut self) -> Result<Vec<VitalsReading>, String> {
        self.0.refresh_cpu_usage();
        let cores = self.0.cpus();
        let first = cores.first().ok_or(NO_CORES)?;
        let load = System::load_average().ok();
        Ok(readings(
            self.0.global_cpu_usage(),
            cores.iter().map(|c| c.usage()).collect(),
            load.map(|l| [l.one, l.five, l.fifteen]),
            first.brand(),
        ))
    }
}

const NO_CORES: &str = "the system does not list its cores";

fn readings(
    usage: f32,
    cores: Vec<f32>,
    load: Option<[f64; 3]>,
    model: &str,
) -> Vec<VitalsReading> {
    let count = cores.len() as u64;
    let each = cores.into_iter().map(rounded).collect();
    let mut readings = vec![
        reading("Usage", VitalsValue::Percent(rounded(usage))),
        reading("Each core", VitalsValue::Percents(each)),
    ];
    if let Some([one, five, fifteen]) = load {
        let text = format!("{one:.2}, {five:.2}, {fifteen:.2}");
        readings.push(reading("Load (1, 5, 15 min)", VitalsValue::Text(text)));
    }
    readings.push(reading("Cores", VitalsValue::Count(count)));
    // Some ARM computers do not tell it.
    let model = model.trim();
    if !model.is_empty() {
        readings.push(reading("Model", VitalsValue::Text(model.into())));
    }
    readings
}

/// Not all of `/proc/loadavg`: the rest is about processes.
pub(super) const OVER_SSH: Part = Part {
    script: r#"
grep '^cpu' /proc/stat
echo "load $(cut -d ' ' -f 1-3 /proc/loadavg)"
grep -m 1 '^model name' /proc/cpuinfo
"#,
    is_rate: true,
    read: read_over_ssh,
};

fn read_over_ssh(reads: &Reads) -> Result<Vec<VitalsReading>, String> {
    let before = reads.first;
    let usage = |name: &str| {
        let (old, new) = (times(before, name)?, times(reads.last, name)?);
        let busy = new.0.saturating_sub(old.0) as f32;
        let all = new.1.saturating_sub(old.1) as f32;
        Some(if all > 0.0 { busy / all * 100.0 } else { 0.0 })
    };
    let names = reads.last.lines().filter_map(|l| l.split(' ').next());
    // A core that was switched on just now has no usage yet.
    let cores: Vec<f32> = names
        .filter(|n| {
            n.strip_prefix("cpu")
                .is_some_and(|n| n.parse::<u32>().is_ok())
        })
        .map(|n| usage(n).unwrap_or(0.0))
        .collect();
    let total = usage("cpu").filter(|_| !cores.is_empty()).ok_or(NO_CORES)?;
    let line = |start: &str| reads.last.lines().find_map(|l| l.strip_prefix(start));
    let load = line("load ").and_then(|l| {
        let all: Vec<f64> = l.split(' ').filter_map(|n| n.parse().ok()).collect();
        all.try_into().ok()
    });
    let model = line("model name").and_then(|l| Some(l.split_once(':')?.1));
    Ok(readings(total, cores, load, model.unwrap_or_default()))
}

/// The busy time and all time of one line of `/proc/stat`.
fn times(text: &str, name: &str) -> Option<(u64, u64)> {
    let line = text.lines().find(|l| l.split(' ').next() == Some(name))?;
    let fields: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        // The time of virtual machines after these is already in the first two.
        .take(8)
        .map_while(|n| n.parse().ok())
        .collect();
    // user, nice, system, idle, iowait, irq, softirq, steal
    let all: u64 = fields.iter().sum();
    let idle = fields.get(3)? + fields.get(4)?;
    Some((all - idle, all))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_over_ssh_is_the_difference_between_two_reads() {
        let first = "cpu  100 0 100 800 0 0 0 0 0 0\ncpu0 100 0 100 800 0 0 0 0 0 0\n";
        // Of 200 more, 50 are busy. Core 1 is new, and 40 of the user time ran a virtual machine.
        let last = "cpu  140 0 110 940 10 0 0 0 40 0\ncpu0 140 0 110 940 10 0 0 0 40 0\n\
            cpu1 1 1 1 1 1 1 1 1 0 0\nload 0.50 1.25 2.00\nmodel name\t: Fast CPU @ 3 GHz\n";
        let reads = Reads {
            first,
            last,
            seconds: 1.0,
        };
        let expected = [
            ("Usage", VitalsValue::Percent(25.0)),
            ("Each core", VitalsValue::Percents(vec![25.0, 0.0])),
            (
                "Load (1, 5, 15 min)",
                VitalsValue::Text("0.50, 1.25, 2.00".into()),
            ),
            ("Cores", VitalsValue::Count(2)),
            ("Model", VitalsValue::Text("Fast CPU @ 3 GHz".into())),
        ];
        let expected = expected.map(|(label, value)| reading(label, value));
        assert_eq!(read_over_ssh(&reads).unwrap(), expected);
        assert!(read_over_ssh(&Reads { last: "", ..reads }).is_err());
    }
}
