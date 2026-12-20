//! Memory and swap.

use super::{reading, Plugin, VitalsReading, VitalsValue};
use sysinfo::System;

struct Memory(System);

pub fn start() -> Result<Box<dyn Plugin>, String> {
    Ok(Box::new(Memory(System::new().map_err(|e| e.to_string())?)))
}

impl Plugin for Memory {
    fn read(&mut self) -> Result<Vec<VitalsReading>, String> {
        self.0.refresh_memory();
        let total = self.0.total_memory();
        if total == 0 {
            return Err("the system does not tell how much memory it has".into());
        }
        // Linux: all but "available", as in `free`. macOS: as in Activity Monitor.
        let used = self.0.used_memory();
        Ok([
            ("Used", used),
            // Not sysinfo's own value: on a Mac that one also counts memory in use.
            ("Available", total.saturating_sub(used)),
            ("Total", total),
            ("Swap used", self.0.used_swap()),
            ("Swap total", self.0.total_swap()),
        ]
        .map(|(label, n)| reading(label, VitalsValue::Bytes(n)))
        .into())
    }
}
