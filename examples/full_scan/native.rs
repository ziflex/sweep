//! The running system's inputs for [`crate::scope`]: the mount table and
//! read-only facts about the disks behind it. Nothing here opens a device,
//! starts a program or needs elevated access.

use crate::scope::{Look, Plan};
use std::path::{Path, PathBuf};
use sweep::platform::{FsError, Kind, Meta};
use sweep::storage::AllocId;

#[cfg(target_os = "linux")]
pub use linux::plan;

/// The absolute home directory with its links resolved. A home that cannot
/// be resolved pins no filesystem.
pub fn home() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    home.is_absolute()
        .then(|| std::fs::canonicalize(home).ok())
        .flatten()
}

#[cfg(target_os = "macos")]
pub fn plan(home: Option<&Path>) -> Result<Plan, String> {
    use sweep::platform::{Volume, darwin};

    let volumes = darwin::volumes().map_err(|e| format!("mounted volumes: {}", e.reason()))?;
    let home = home
        .and_then(|h| darwin::volume_of(h).ok())
        .map(|v| v.mount_point);
    let seen = |v: &Volume| match darwin::lstat(&v.mount_point) {
        Ok(meta) => look(&meta),
        Err(e) => Look::Failed(e),
    };

    Ok(crate::scope::darwin(&volumes, seen, home.as_deref()))
}

/// What the scanner's own view of a mount point says about it.
fn look(meta: &Meta) -> Look {
    match meta.kind {
        Kind::Dir => Look::Dir(AllocId {
            dev: meta.dev,
            ino: meta.ino,
            btime: meta.btime,
        }),
        // Nothing can be mounted over a link. The mount is gone.
        Kind::Symlink | Kind::Unknown => Look::Failed(FsError::identity_changed()),
        Kind::File | Kind::Other => Look::File,
    }
}

#[cfg(target_os = "linux")]
pub mod linux {
    use super::{Path, PathBuf, Plan, look};
    use crate::scope::{self, Disk, Facts, Look};
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    use sweep::platform::linux::Linux;
    use sweep::platform::mountinfo::{self, Mount};
    use sweep::platform::{FsError, Provider};

    const MOUNTINFO: &str = "/proc/self/mountinfo";

    /// A concurrent mount can make successive reads disagree.
    const ATTEMPTS: usize = 3;

    /// Device-mapper and RAID devices can be stacked, but not without end.
    const MAX_STACK: usize = 8;

    pub fn plan(home: Option<&Path>) -> Result<Plan, String> {
        let system = System(Linux::new().map_err(|e| e.to_string())?);
        Ok(scope::linux(&table()?, &system, home))
    }

    struct System(Linux);

    impl Facts for System {
        fn disk(&self, mount: &Mount) -> Disk {
            let Some((major, minor)) = device(mount) else {
                return Disk::Unknown;
            };

            disk(Path::new("/sys"), major, minor)
        }

        fn look(&self, mount: &Mount) -> Look {
            examine(&self.0, mount)
        }
    }

    /// The mount point of `mount`, without following a link or triggering an
    /// automount. Another mount there means the table is out of date.
    pub fn examine(files: &Linux, mount: &Mount) -> Look {
        let point = Path::new(OsStr::from_bytes(&mount.mount_point));

        match files.lstat_with_mount(point) {
            Ok((_, Some(id))) if id != mount.id => Look::Failed(FsError::identity_changed()),
            Ok((meta, _)) => look(&meta),
            Err(e) => Look::Failed(e),
        }
    }

    pub fn table() -> Result<Vec<Mount>, String> {
        let mut last = String::new();

        for _ in 0..ATTEMPTS {
            let bytes = std::fs::read(MOUNTINFO).map_err(|e| format!("{MOUNTINFO}: {e}"))?;

            match mountinfo::parse(&bytes) {
                Ok(table) => return Ok(table),
                Err(e) => last = format!("{MOUNTINFO}: {e}"),
            }
        }

        Err(last)
    }

    /// The kind of disk behind block device `major:minor`, from the sysfs
    /// mounted at `sys`.
    pub fn disk(sys: &Path, major: u32, minor: u32) -> Disk {
        let link = sys.join(format!("dev/block/{major}:{minor}"));

        match std::fs::canonicalize(link) {
            Ok(node) => classify(&node, 0),
            Err(_) => Disk::Unknown,
        }
    }

    /// The device numbers in sysfs. Btrfs and other filesystems that span
    /// devices report an anonymous number (major 0). The device node they
    /// were mounted from names one of their disks.
    fn device(mount: &Mount) -> Option<(u32, u32)> {
        if mount.major != 0 {
            return Some((mount.major, mount.minor));
        }

        let source = Path::new(OsStr::from_bytes(&mount.source));
        let node = std::fs::metadata(source).ok()?;

        if !node.file_type().is_block_device() {
            return None;
        }

        let rdev = node.rdev();
        Some((rustix::fs::major(rdev), rustix::fs::minor(rdev)))
    }

    /// `node` is the resolved sysfs directory of a disk or partition.
    fn classify(node: &Path, depth: usize) -> Disk {
        let part = node.join("partition").exists();
        let whole = if part { node.parent() } else { Some(node) };
        let Some((whole, name)) = whole.and_then(|w| Some((w, w.file_name()?.to_str()?))) else {
            return Disk::Unknown;
        };

        if name.starts_with("loop") {
            return Disk::Image;
        }

        if ["nbd", "rbd", "drbd"].iter().any(|p| name.starts_with(p)) {
            return Disk::Network;
        }

        let below = backing(whole);

        if !below.is_empty() {
            return combine(below.iter().map(|b| {
                if depth < MAX_STACK {
                    classify(b, depth + 1)
                } else {
                    Disk::Unknown
                }
            }));
        }

        let bus: Vec<&str> = whole.iter().filter_map(|c| c.to_str()).collect();
        let on = |prefix: &str| bus.iter().any(|c| c.starts_with(prefix));

        if on("session") {
            return Disk::Network; // iSCSI
        }

        // A virtual device without backing disks: zram, a ramdisk.
        if bus.contains(&"virtual") {
            return Disk::Unknown;
        }

        let reads = |file: &str, value: &str| {
            std::fs::read_to_string(whole.join(file)).is_ok_and(|s| s.trim() == value)
        };

        // An SD card slot does not call its card removable.
        if on("usb") || reads("removable", "1") || reads("device/type", "SD") {
            return Disk::External;
        }

        Disk::Internal
    }

    /// The disks an encrypted, logical or RAID volume is built from.
    fn backing(whole: &Path) -> Vec<PathBuf> {
        let Ok(entries) = std::fs::read_dir(whole.join("slaves")) else {
            return Vec::new();
        };

        entries
            .filter_map(|e| std::fs::canonicalize(e.ok()?.path()).ok())
            .collect()
    }

    /// A volume over several disks is internal only if all of them are.
    fn combine(disks: impl Iterator<Item = Disk>) -> Disk {
        disks
            .reduce(|a, b| match (a, b) {
                (Disk::Internal, other) | (other, Disk::Internal) => other,
                (a, b) if a == b => a,
                _ => Disk::Unknown,
            })
            .unwrap_or(Disk::Unknown)
    }
}
