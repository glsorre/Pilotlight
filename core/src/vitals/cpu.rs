//! CPU usage in total and for each core, load and model.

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
        let first = cores.first().ok_or("the system does not list its cores")?;
        let usage = cores.iter().map(|c| rounded(c.usage())).collect();
        let mut readings = vec![
            reading(
                "Usage",
                VitalsValue::Percent(rounded(self.0.global_cpu_usage())),
            ),
            reading("Each core", VitalsValue::Percents(usage)),
        ];
        if let Ok(load) = System::load_average() {
            let text = format!("{:.2}, {:.2}, {:.2}", load.one, load.five, load.fifteen);
            readings.push(reading("Load (1, 5, 15 min)", VitalsValue::Text(text)));
        }
        readings.push(reading("Cores", VitalsValue::Count(cores.len() as u64)));
        // Some ARM computers do not tell it.
        let model = first.brand().trim();
        if !model.is_empty() {
            readings.push(reading("Model", VitalsValue::Text(model.into())));
        }
        Ok(readings)
    }
}
