//! Space on the disks with the system and with the home folder. Only these two: asking a network
//! disk that is gone can hang.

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
        Ok(disks.into_iter().flat_map(readings).collect())
    }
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
}
