//! How long the host has been running.

use super::{reading, Plugin, VitalsReading, VitalsValue};
use sysinfo::System;

struct Uptime;

pub fn start() -> Result<Box<dyn Plugin>, String> {
    Ok(Box::new(Uptime))
}

impl Plugin for Uptime {
    fn read(&mut self) -> Result<Vec<VitalsReading>, String> {
        let seconds = System::uptime().map_err(|e| e.to_string())?;
        Ok(vec![reading(
            "Since the last start",
            VitalsValue::Seconds(seconds),
        )])
    }
}
