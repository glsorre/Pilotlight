//! How long the host has been running.

use super::over_ssh::{Part, Reads};
use super::{reading, Plugin, VitalsReading, VitalsValue};
use sysinfo::System;

struct Uptime;

pub fn start() -> Result<Box<dyn Plugin>, String> {
    Ok(Box::new(Uptime))
}

impl Plugin for Uptime {
    fn read(&mut self) -> Result<Vec<VitalsReading>, String> {
        let seconds = System::uptime().map_err(|e| e.to_string())?;
        Ok(vec![since_start(seconds)])
    }
}

fn since_start(seconds: u64) -> VitalsReading {
    reading("Since the last start", VitalsValue::Seconds(seconds))
}

pub(super) const OVER_SSH: Part = Part {
    script: "cat /proc/uptime",
    is_rate: false,
    read: read_over_ssh,
};

fn read_over_ssh(reads: &Reads) -> Result<Vec<VitalsReading>, String> {
    let seconds = super::over_ssh::uptime(reads.last);
    let seconds = seconds.ok_or("the system does not tell when it started")?;
    Ok(vec![since_start(seconds as u64)])
}
