//! The graphs of the vitals: the last minutes of what a host agent sent. Only in the memory of the
//! Mac app: the agent sends current values, and nothing is written to a file.

use super::{bytes, summary::summarize, VitalsContent, VitalsSection, VitalsValue};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The app says "Last 10 minutes".
const WINDOW: Duration = Duration::from_secs(600);
/// An agent can report every second. More points would only cost time to draw.
const STEP: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct VitalsGraph {
    /// Title of its section.
    pub section: String,
    /// Label of its line in the summary of the section.
    pub line: String,
    /// The graph goes from 0 to this value.
    pub top: f64,
    /// `top` for the user.
    pub top_text: String,
    pub series: Vec<GraphSeries>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct GraphSeries {
    /// For the user, and unique in its graph.
    pub label: String,
    /// The oldest first.
    pub points: Vec<GraphPoint>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct GraphPoint {
    /// Relative to the newest point, so from -600 to 0.
    pub seconds: f64,
    pub value: f64,
}

/// Make a new one after a gap of more than some seconds: a line across a time without values would be
/// wrong.
#[derive(Default, uniffi::Object)]
pub struct VitalsHistory(Mutex<VecDeque<(Instant, Vec<Sample>)>>);

#[derive(Debug, Clone, Copy, PartialEq)]
enum Unit {
    Percent,
    Celsius,
    BytesPerSecond,
}

/// The values of one graph at one time.
#[derive(Debug, Clone, PartialEq)]
struct Sample {
    section: String,
    line: String,
    unit: Unit,
    values: Vec<(&'static str, f64)>,
}

#[uniffi::export]
impl VitalsHistory {
    #[uniffi::constructor]
    pub fn new() -> Arc<VitalsHistory> {
        Arc::default()
    }

    /// Remembers these vitals, and returns the graphs up to now.
    pub fn add(&self, sections: Vec<VitalsSection>) -> Vec<VitalsGraph> {
        self.add_at(Instant::now(), sections)
    }
}

impl VitalsHistory {
    fn add_at(&self, now: Instant, sections: Vec<VitalsSection>) -> Vec<VitalsGraph> {
        let mut all = self.0.lock().unwrap();
        let is_due = |(last, _): &(Instant, _)| now.duration_since(*last) >= STEP;
        if all.back().is_none_or(is_due) {
            all.push_back((now, sections.into_iter().flat_map(samples).collect()));
        }
        while all
            .front()
            .is_some_and(|(at, _)| now.duration_since(*at) > WINDOW)
        {
            all.pop_front();
        }
        graphs(&all)
    }
}

/// One graph for each line that the newest vitals have.
fn graphs(all: &VecDeque<(Instant, Vec<Sample>)>) -> Vec<VitalsGraph> {
    let Some((newest, current)) = all.back() else {
        return vec![];
    };
    let graph = |shown: &Sample| {
        let mut series: Vec<_> = shown
            .values
            .iter()
            .map(|(label, _)| GraphSeries {
                label: label.to_string(),
                points: vec![],
            })
            .collect();
        for (at, samples) in all {
            let same = |s: &&Sample| s.section == shown.section && s.line == shown.line;
            let Some(sample) = samples.iter().find(same) else {
                continue;
            };
            let seconds = -newest.duration_since(*at).as_secs_f64();
            for (series, (_, value)) in series.iter_mut().zip(&sample.values) {
                let value = *value;
                series.points.push(GraphPoint { seconds, value });
            }
        }
        let points = series.iter().flat_map(|s| &s.points);
        let highest = points.map(|p| p.value).fold(0.0, f64::max);
        let (top, top_text) = top(shown.unit, highest);
        VitalsGraph {
            section: shown.section.clone(),
            line: shown.line.clone(),
            top,
            top_text,
            series,
        }
    };
    current.iter().map(graph).collect()
}

fn top(unit: Unit, highest: f64) -> (f64, String) {
    match unit {
        Unit::Percent => (100.0, "100 %".into()),
        Unit::Celsius => {
            let top = highest.max(100.0).ceil();
            (top, format!("{top:.0} °C"))
        }
        // Steps of two, so that the scale does not change all the time.
        Unit::BytesPerSecond => {
            let top = (highest.max(1024.0) as u64).next_power_of_two();
            (top as f64, bytes(top) + "/s")
        }
    }
}

/// What has a graph. Not the disks and the swap: they change too slowly to see it in minutes.
fn samples(section: VitalsSection) -> Vec<Sample> {
    let title = section.title.clone();
    let sample = |line: &str, unit, values| Sample {
        section: title.clone(),
        line: line.into(),
        unit,
        values,
    };
    let mut samples = Vec::new();
    if let VitalsContent::Readings(readings) = &section.content {
        for reading in readings {
            match reading.value {
                VitalsValue::Celsius(t) => {
                    samples.push(sample(
                        &reading.label,
                        Unit::Celsius,
                        vec![("Temperature", t)],
                    ));
                }
                VitalsValue::BytesPerSecond(down) => {
                    let Some(name) = reading.label.strip_suffix("download") else {
                        continue;
                    };
                    let other = format!("{name}upload");
                    let up = readings.iter().find(|r| r.label == other);
                    if let Some(&VitalsValue::BytesPerSecond(up)) = up.map(|r| &r.value) {
                        let values = vec![("Down", down as f64), ("Up", up as f64)];
                        let line = name.trim_end_matches([' ', ':']);
                        samples.push(sample(line, Unit::BytesPerSecond, values));
                    }
                }
                _ => {}
            }
        }
    }
    if section.title != "Disk" {
        for line in summarize(section).lines {
            if let Some(share) = line.share.filter(|_| line.label != "Swap") {
                let values = vec![("Usage", share * 100.0)];
                samples.push(sample(&line.label, Unit::Percent, values));
            }
        }
    }
    samples
}

#[cfg(test)]
mod tests {
    use super::super::summary::summarize_vitals;
    use super::super::{reading, Vitals, VitalsReading, FIRST_READ};
    use super::*;

    fn section(title: &str, readings: Vec<VitalsReading>) -> VitalsSection {
        VitalsSection {
            title: title.into(),
            content: VitalsContent::Readings(readings),
        }
    }

    fn cpu(percent: f64) -> Vec<VitalsSection> {
        let usage = reading("Usage", VitalsValue::Percent(percent));
        vec![section("CPU", vec![usage])]
    }

    fn points(graph: &VitalsGraph) -> Vec<(f64, f64)> {
        let points = graph.series[0].points.iter();
        points.map(|p| (p.seconds, p.value)).collect()
    }

    #[test]
    fn keeps_the_last_ten_minutes() {
        let (history, start) = (VitalsHistory::default(), Instant::now());
        let add = |seconds, percent| {
            let graphs = history.add_at(start + Duration::from_secs(seconds), cpu(percent));
            points(&graphs[0])
        };
        assert_eq!(add(0, 10.0), [(0.0, 10.0)]);
        // Too soon after the last one.
        assert_eq!(add(1, 99.0), [(0.0, 10.0)]);
        assert_eq!(add(5, 20.0), [(-5.0, 10.0), (0.0, 20.0)]);
        assert_eq!(add(600, 30.0).len(), 3);
        assert_eq!(add(605, 40.0)[0], (-600.0, 20.0));
    }

    #[test]
    fn a_section_that_is_gone_has_no_graph() {
        let (history, start) = (VitalsHistory::default(), Instant::now());
        assert_eq!(history.add_at(start, cpu(10.0)).len(), 1);
        assert!(history.add_at(start + STEP, vec![]).is_empty());
    }

    #[test]
    fn joins_download_and_upload_on_one_scale() {
        let network = section(
            "Network",
            vec![
                reading("eth0: download", VitalsValue::BytesPerSecond(1 << 20)),
                reading("eth0: upload", VitalsValue::BytesPerSecond(3 << 20)),
            ],
        );
        let graphs = VitalsHistory::default().add(vec![network]);
        assert_eq!(graphs.len(), 1);
        assert_eq!(graphs[0].line, "eth0");
        assert_eq!(graphs[0].top_text, "4.0 MiB/s");
        let labels: Vec<_> = graphs[0].series.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(labels, ["Down", "Up"]);
    }

    #[test]
    fn the_scale_never_cuts_a_value_off() {
        assert_eq!(top(Unit::Percent, 50.0).0, 100.0);
        assert_eq!(top(Unit::Celsius, 104.2), (105.0, "105 °C".into()));
        assert_eq!(top(Unit::BytesPerSecond, 0.0), (1024.0, "1.0 KiB/s".into()));
        assert_eq!(top(Unit::BytesPerSecond, 1025.0).0, 2048.0);
    }

    /// The app finds a graph by its section and line.
    #[test]
    fn every_graph_belongs_to_a_line_of_the_summary() {
        let mut vitals = Vitals::start();
        std::thread::sleep(FIRST_READ);
        let mut sections = vitals.read();
        // Not every computer has a sensor.
        let hot = vec![reading("CPU", VitalsValue::Celsius(50.0))];
        sections.push(section("Any", hot));
        let graphs = VitalsHistory::default().add(sections.clone());
        let summaries = summarize_vitals(sections);
        for graph in &graphs {
            let section = summaries.iter().find(|s| s.title == graph.section);
            let mut lines = section.unwrap().lines.iter();
            assert!(lines.any(|l| l.label == graph.line), "{graph:?}");
        }
        let count = |title| graphs.iter().filter(|g| g.section == title).count();
        assert_eq!((count("CPU"), count("Memory"), count("Any")), (1, 1, 1));
        assert_eq!(count("Disk"), 0);
    }
}
