//! Memory and swap.

use super::over_ssh::{Part, Reads};
use super::{reading, Plugin, VitalsReading, VitalsValue};
use sysinfo::System;

struct Memory(System);

pub fn start() -> Result<Box<dyn Plugin>, String> {
    Ok(Box::new(Memory(System::new().map_err(|e| e.to_string())?)))
}

impl Plugin for Memory {
    fn read(&mut self) -> Result<Vec<VitalsReading>, String> {
        self.0.refresh_memory();
        // Linux: all but "available", as in `free`. macOS: as in Activity Monitor.
        readings(
            self.0.used_memory(),
            self.0.total_memory(),
            self.0.used_swap(),
            self.0.total_swap(),
        )
    }
}

fn readings(
    used: u64,
    total: u64,
    swap_used: u64,
    swap_total: u64,
) -> Result<Vec<VitalsReading>, String> {
    if total == 0 {
        return Err(NO_TOTAL.into());
    }
    Ok([
        ("Used", used),
        // Not sysinfo's own value: on a Mac that one also counts memory in use.
        ("Available", total.saturating_sub(used)),
        ("Total", total),
        ("Swap used", swap_used),
        ("Swap total", swap_total),
    ]
    .map(|(label, n)| reading(label, VitalsValue::Bytes(n)))
    .into())
}

const NO_TOTAL: &str = "the system does not tell how much memory it has";

pub(super) const OVER_SSH: Part = Part {
    script: "grep -E '^(MemTotal|MemAvailable|SwapTotal|SwapFree):' /proc/meminfo",
    is_rate: false,
    read: read_over_ssh,
};

fn read_over_ssh(reads: &Reads) -> Result<Vec<VitalsReading>, String> {
    let bytes = |name: &str| {
        let line = reads.last.lines().find_map(|l| l.strip_prefix(name))?;
        let kib: u64 = line.split_whitespace().next()?.parse().ok()?;
        Some(kib * 1024)
    };
    let total = bytes("MemTotal:").ok_or(NO_TOTAL)?;
    let available = bytes("MemAvailable:");
    let available = available.ok_or("the system does not tell how much memory is available")?;
    let swap = bytes("SwapTotal:").unwrap_or(0);
    let swap_free = bytes("SwapFree:").unwrap_or(0);
    let used = total.saturating_sub(available);
    readings(used, total, swap.saturating_sub(swap_free), swap)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn used_memory_over_ssh_is_all_but_the_available() {
        let read = |last| {
            read_over_ssh(&Reads {
                first: "",
                last,
                seconds: 1.0,
            })
        };
        let text = "MemTotal:  8 kB\nMemAvailable:  6 kB\nSwapTotal:  4 kB\nSwapFree:  1 kB\n";
        let found = read(text).unwrap().into_iter().map(|r| r.value);
        let expected = [2048, 6144, 8192, 3072, 4096].map(VitalsValue::Bytes);
        assert_eq!(found.collect::<Vec<_>>(), expected);
        assert!(read("").is_err());
        assert!(read("MemTotal:  8 kB\n").is_err());
    }
}
