//! Usage of the GPUs, and their own memory. A Mac's GPU has none of its own.

use super::{reading, rounded, Plugin, VitalsReading, VitalsValue};
use sysinfo::Gpus;

struct Graphics(Gpus);

pub fn start() -> Result<Box<dyn Plugin>, String> {
    Ok(Box::new(Graphics(Gpus::new().map_err(|e| e.to_string())?)))
}

impl Plugin for Graphics {
    fn read(&mut self) -> Result<Vec<VitalsReading>, String> {
        self.0.refresh(true);
        let mut readings = Vec::new();
        for (i, gpu) in self.0.iter().enumerate() {
            let usage = gpu.usage().map(|p| VitalsValue::Percent(rounded(p)));
            let values = [
                ("Usage", usage),
                ("Memory used", gpu.used_memory().map(VitalsValue::Bytes)),
                ("Memory total", gpu.total_memory().map(VitalsValue::Bytes)),
            ];
            if values.iter().all(|(_, value)| value.is_none()) {
                continue;
            }
            let model = gpu.model().or(gpu.vendor());
            let model = model.map(|name| VitalsValue::Text(name.into()));
            let number = match self.0.len() {
                1 => String::new(),
                _ => format!("GPU {}: ", i + 1),
            };
            for (label, value) in values.into_iter().chain([("Model", model)]) {
                readings.extend(value.map(|v| reading(format!("{number}{label}"), v)));
            }
        }
        match readings.is_empty() {
            true => Err("no GPU here reports its usage".into()),
            false => Ok(readings),
        }
    }
}
