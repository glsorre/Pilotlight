//! Space on the disks with the system and with the home folder. Only these two: asking a network
//! disk that is gone can hang.

use super::over_ssh::{Part, Reads};
use super::{reading, Plugin, VitalsReading, VitalsValue};
use std::ffi::CString;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

struct Disk {
    system: PathBuf,
    home: Option<PathBuf>,
}

pub fn start() -> Result<Box<dyn Plugin>, String> {
    // On Linux systems that are updated as one image, `/` is a small disk that is always full, and
    // the real one is here.
    let real = Path::new("/sysroot");
    let system = if real.exists() { real } else { Path::new("/") };
    Ok(Box::new(Disk {
        system: system.into(),
        home: std::env::home_dir(),
    }))
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Space {
    used: u64,
    total: u64,
}

impl Plugin for Disk {
    fn read(&mut self) -> Result<Vec<VitalsReading>, String> {
        let system = space(&self.system).map_err(|e| e.to_string())?;
        let home = self.home.as_ref().and_then(|home| space(home).ok());
        Ok(readings(system, home))
    }
}

fn readings(system: Space, home: Option<Space>) -> Vec<VitalsReading> {
    let disks = match home {
        Some(home) if home != system => vec![("System", system), ("Home", home)],
        Some(_) => vec![("System and home", system)],
        None => vec![("System", system)],
    };
    let readings = |(name, space): (&str, Space)| {
        [
            reading(format!("{name}: used"), VitalsValue::Bytes(space.used)),
            reading(format!("{name}: total"), VitalsValue::Bytes(space.total)),
        ]
    };
    disks.into_iter().flat_map(readings).collect()
}

/// `stat` and not `df`: it prints no names, and rounds nothing.
pub(super) const OVER_SSH: Part = Part {
    script: r#"
system=/
if [ -e /sysroot ]; then system=/sysroot; fi
echo "system $(stat -f -c '%S %b %f' "$system")"
echo "home $(stat -f -c '%S %b %f' "$HOME")"
"#,
    is_rate: false,
    read: read_over_ssh,
};

fn read_over_ssh(reads: &Reads) -> Result<Vec<VitalsReading>, String> {
    let space = |name: &str| {
        let line = reads.last.lines().find_map(|l| l.strip_prefix(name))?;
        let numbers: Vec<u64> = line.split(' ').map_while(|n| n.parse().ok()).collect();
        let [block, blocks, free] = numbers[..] else {
            return None;
        };
        Some(Space {
            used: blocks.saturating_sub(free) * block,
            total: blocks * block,
        })
    };
    let system = space("system ").ok_or("the system does not tell the space on its disk")?;
    Ok(readings(system, space("home ")))
}

/// As in `df`. On a Mac, "used" is all of the disk, not only the system's own part.
// The types of the fields differ between the systems.
#[allow(clippy::unnecessary_cast)]
fn space(path: &Path) -> io::Result<Space> {
    let path = CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: `path` ends with a zero, and the call only writes to `s`. All zeros is a valid value.
    let s = unsafe {
        let mut s: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(path.as_ptr(), &mut s) != 0 {
            return Err(io::Error::last_os_error());
        }
        s
    };
    let (block, blocks, free) = (s.f_frsize as u64, s.f_blocks as u64, s.f_bfree as u64);
    Ok(Space {
        used: blocks.saturating_sub(free) * block,
        total: blocks * block,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_space_on_a_disk() {
        let root = space(Path::new("/")).unwrap();
        assert!(root.total > 0 && root.used <= root.total, "{root:?}");
        assert!(space(Path::new("/does/not/exist")).is_err());
    }

    #[test]
    fn reads_one_or_two_disks_over_ssh() {
        let read = |last| {
            let reads = Reads {
                first: "",
                last,
                seconds: 1.0,
            };
            read_over_ssh(&reads).map(|all| {
                let text = |r: VitalsReading| (r.label, r.value);
                all.into_iter().map(text).collect::<Vec<_>>()
            })
        };
        let row = |label: &str, n| (label.to_string(), VitalsValue::Bytes(n));
        assert_eq!(
            read("system 512 10 4\nhome 1024 8 8\n").unwrap(),
            [
                row("System: used", 3072),
                row("System: total", 5120),
                row("Home: used", 0),
                row("Home: total", 8192),
            ]
        );
        let one = read("system 512 10 4\nhome 512 10 4\n").unwrap();
        assert_eq!(one[0], row("System and home: used", 3072));
        // `stat` failed.
        assert!(read("system \nhome \n").is_err());
    }
}
