//! Temperature of the CPU and the GPU: the hottest sensor of each.

use super::{reading, rounded, Plugin, VitalsReading, VitalsValue};
use sysinfo::Components;

struct Temperature(Components);

pub fn start() -> Result<Box<dyn Plugin>, String> {
    let components = Components::new().map_err(|e| e.to_string())?;
    Ok(Box::new(Temperature(components)))
}

impl Plugin for Temperature {
    fn read(&mut self) -> Result<Vec<VitalsReading>, String> {
        self.0.refresh(true);
        let sensors = self.0.iter();
        let readings = hottest(sensors.filter_map(|c| Some((c.label(), c.temperature()?))));
        match readings.is_empty() {
            true => Err("no CPU or GPU sensor found".into()),
            false => Ok(readings),
        }
    }
}

/// What a sensor measures. None = something else, such as a disk or the Wi-Fi.
fn part(label: &str) -> Option<&'static str> {
    // Linux: the name of the kernel driver comes first.
    let driver = label.split(' ').next().unwrap_or_default();
    match driver {
        "coretemp" | "k10temp" | "zenpower" | "cpu_thermal" => return Some("CPU"),
        "amdgpu" | "radeon" | "nouveau" | "i915" | "xe" => return Some("GPU"),
        _ => {}
    }
    // Macs with Apple silicon. Newer ones do not tell which part of the chip it is.
    if label.starts_with("pACC") || label.starts_with("eACC") {
        Some("CPU")
    } else if label.starts_with("GPU MTR") {
        Some("GPU")
    } else if label.contains("tdie") {
        Some("Chip")
    } else {
        None
    }
}

fn hottest<'a>(sensors: impl Iterator<Item = (&'a str, f32)>) -> Vec<VitalsReading> {
    let mut parts = [("CPU", 0.0), ("GPU", 0.0), ("Chip", 0.0)];
    for (label, celsius) in sensors {
        let Some(part) = part(label) else { continue };
        for (name, highest) in &mut parts {
            // Also skips NaN, and the 0 or less of a sensor that does not work.
            if *name == part && celsius > *highest {
                *highest = celsius;
            }
        }
    }
    let found = parts.into_iter().filter(|(_, celsius)| *celsius > 0.0);
    found
        .map(|(name, celsius)| reading(name, VitalsValue::Celsius(rounded(celsius))))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_the_hottest_sensor_of_the_cpu_and_the_gpu_only() {
        let linux = [
            ("nvme Composite Some Disk", 70.0),
            ("k10temp Tctl", 43.0),
            ("coretemp Core 1", 51.5),
            ("coretemp Core 2", f32::NAN),
            ("amdgpu edge", 41.0),
            ("iwlwifi_1 temp1", 90.0),
        ];
        let celsius = |name, t| reading(name, VitalsValue::Celsius(t));
        let expected = [celsius("CPU", 51.5), celsius("GPU", 41.0)];
        assert_eq!(hottest(linux.into_iter()), expected);
        let mac = [
            ("PMU tdie1", 40.0),
            ("PMU tdie2", 44.0),
            ("NAND CH0 temp", 60.0),
            ("PMU tcal", 51.8),
        ];
        assert_eq!(hottest(mac.into_iter()), [celsius("Chip", 44.0)]);
        assert_eq!(hottest([("GPU MTR Temp Sensor1", 0.0)].into_iter()), []);
    }
}
