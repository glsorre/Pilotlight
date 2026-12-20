//! The running processes, without their command lines, because those can contain prompts and
//! passwords. That is why sysinfo is not used here: on a Mac it reads the command line of each process
//! to get the name.

pub use system::all;

pub struct Process {
    pub id: i32,
    pub parent: i32,
    /// The path of the program, or only its name.
    pub program: String,
    /// For how many seconds it has been running.
    pub seconds: u64,
}

#[cfg(target_os = "linux")]
mod system {
    use super::Process;

    /// The kernel counts in this unit for programs on all processors that Pilotlight is built for.
    const TICKS_PER_SECOND: u64 = 100;

    pub fn all() -> Option<Vec<Process>> {
        let uptime = std::fs::read_to_string("/proc/uptime").ok()?;
        let uptime = uptime.split('.').next()?.parse().ok()?;
        let folders = std::fs::read_dir("/proc").ok()?.flatten();
        // A process can end at any time, so one that cannot be read is skipped.
        let stats = folders
            .filter(|f| f.file_name().as_encoded_bytes()[0].is_ascii_digit())
            .filter_map(|f| std::fs::read(f.path().join("stat")).ok());
        Some(
            stats
                .filter_map(|s| parse_stat(&String::from_utf8_lossy(&s), uptime))
                .collect(),
        )
    }

    /// Reads `/proc/<id>/stat`: "id (name) state parent …". The name can contain anything.
    pub fn parse_stat(text: &str, uptime: u64) -> Option<Process> {
        let (start, rest) = text.rsplit_once(')')?;
        let (id, name) = start.split_once(" (")?;
        let fields: Vec<&str> = rest.split_whitespace().collect();
        // It has ended, but its parent has not asked for its result yet. In a container, that can stay
        // so until the container stops.
        if matches!(fields.first(), Some(&("Z" | "X"))) {
            return None;
        }
        let started: u64 = fields.get(19)?.parse().ok()?;
        Some(Process {
            id: id.parse().ok()?,
            parent: fields.get(1)?.parse().ok()?,
            program: name.into(),
            seconds: uptime.saturating_sub(started / TICKS_PER_SECOND),
        })
    }
}

/// macOS shows only the processes of the agent's own account.
#[cfg(target_os = "macos")]
mod system {
    use super::Process;
    use std::ffi::c_void;
    use std::time::{SystemTime, UNIX_EPOCH};

    pub fn all() -> Option<Vec<Process>> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
        let ids = ids()?;
        Some(ids.into_iter().filter_map(|id| process(id, now)).collect())
    }

    fn ids() -> Option<Vec<i32>> {
        // SAFETY: without a buffer, the call only returns the number of processes.
        let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
        // Room for processes that start in between.
        let mut ids = vec![0i32; usize::try_from(count).ok()? + 64];
        let size = size_of_val(&ids[..]) as i32;
        // SAFETY: the pointer and the size are those of `ids`.
        let count = unsafe { libc::proc_listallpids(ids.as_mut_ptr().cast::<c_void>(), size) };
        ids.truncate(usize::try_from(count).ok()?);
        Some(ids)
    }

    fn process(id: i32, now: u64) -> Option<Process> {
        let size = size_of::<libc::proc_bsdinfo>() as i32;
        // SAFETY: the pointer and the size are those of `info`. All zeros is a valid value.
        let info = unsafe {
            let mut info: libc::proc_bsdinfo = std::mem::zeroed();
            let to = (&raw mut info).cast::<c_void>();
            if libc::proc_pidinfo(id, libc::PROC_PIDTBSDINFO, 0, to, size) != size {
                return None;
            }
            info
        };
        let mut path = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        // SAFETY: the pointer and the size are those of `path`.
        let length = unsafe {
            libc::proc_pidpath(id, path.as_mut_ptr().cast::<c_void>(), path.len() as u32)
        };
        path.truncate(usize::try_from(length).ok()?);
        Some(Process {
            id,
            parent: info.pbi_ppid as i32,
            program: String::from_utf8_lossy(&path).into(),
            seconds: now.saturating_sub(info.pbi_start_tvsec),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_this_test_among_the_processes() {
        let processes = all().unwrap();
        let me = std::process::id() as i32;
        let me = processes.iter().find(|p| p.id == me).unwrap();
        assert!(me.program.contains("pilotlight"), "{}", me.program);
        assert!(me.seconds < 3600 && me.parent > 0);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn reads_a_process_with_a_strange_name() {
        let text = "42 (a) b (c) S 7 1 1 0 -1 4194304 1 0 0 0 0 0 0 0 20 0 1 0 50000 1 1";
        let p = system::parse_stat(text, 600).unwrap();
        assert_eq!((p.id, p.parent, p.seconds), (42, 7, 100));
        assert_eq!(p.program, "a) b (c");
        assert!(system::parse_stat("42 (a", 600).is_none());
        // Ended, but still in the list.
        let ended = text.replace(") S ", ") Z ");
        assert!(system::parse_stat(&ended, 600).is_none());
    }
}
