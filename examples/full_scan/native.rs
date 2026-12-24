//! The running system's inputs for [`crate::scope`]: the mount table and
//! read-only facts about the disks behind it. Nothing here opens a device,
//! starts a program, mounts a filesystem or needs elevated access.

use crate::home::Unknown;
use crate::scope::{Look, Plan};
use std::path::PathBuf;
use sweep::platform::{FsError, Kind, Meta};
use sweep::storage::AllocId;

#[cfg(target_os = "linux")]
pub use linux::plan;
#[cfg(target_os = "macos")]
pub use macos::plan;

/// The plan for this host at one moment, from a single read of its mounts.
#[derive(Debug, PartialEq, Eq)]
pub struct Planned {
    pub plan: Plan,
    /// The resolved home directory, or why its filesystem is not known.
    pub home: Result<PathBuf, Unknown>,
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

#[cfg(target_os = "macos")]
mod macos {
    use super::{Planned, look};
    use crate::home::{self, Step, Walk};
    use crate::scope::{self, Look, Reason};
    use std::ffi::OsStr;
    use std::path::Path;
    use sweep::platform::{FsError, Kind, SysOp, Volume, darwin};

    pub fn plan(home: Option<&OsStr>) -> Result<Planned, String> {
        let volumes = darwin::volumes().map_err(|e| format!("mounted volumes: {}", e.reason()))?;
        let home = home::resolve(&Paths(&volumes), home);

        // `statfs` finds the volume behind a firmlink. The path was just
        // resolved, so asking about it reaches no automount or server.
        let volume = home
            .as_ref()
            .ok()
            .and_then(|h| darwin::volume_of(h).ok())
            .map(|v| v.mount_point);
        let seen = |v: &Volume| match darwin::lstat(&v.mount_point) {
            Ok(meta) => look(&meta),
            Err(e) => Look::Failed(e),
        };

        Ok(Planned {
            plan: scope::darwin(&volumes, seen, volume.as_deref()),
            home,
        })
    }

    /// Lookups by path. Every component above has passed the volume list,
    /// but nothing holds it in place until the next lookup.
    struct Paths<'a>(&'a [Volume]);

    impl Walk for Paths<'_> {
        type Dir = ();

        fn barrier(&self, path: &Path) -> Option<Reason> {
            scope::darwin_barrier(self.0, path)
        }

        fn root(&self) -> Result<(), FsError> {
            Ok(())
        }

        fn step(&self, (): &(), path: &Path) -> Result<Step<()>, FsError> {
            match darwin::lstat(path)?.kind {
                Kind::Dir => Ok(Step::Dir(())),
                Kind::Symlink => std::fs::read_link(path)
                    .map(Step::Link)
                    .map_err(|e| FsError::from_io(SysOp::Realpath, &e)),
                _ => Ok(Step::Other),
            }
        }
    }
}

#[cfg(target_os = "linux")]
pub mod linux {
    use super::{Planned, look};
    use crate::home::{self, Step, Walk};
    use crate::scope::{self, Disk, Facts, Look, Reason};
    use rustix::fd::OwnedFd;
    use rustix::fs::{AtFlags, CWD, FileType, Mode, OFlags, ResolveFlags, StatxFlags};
    use std::ffi::{OsStr, OsString};
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    use std::path::{Path, PathBuf};
    use sweep::platform::linux::Linux;
    use sweep::platform::mountinfo::{self, Mount};
    use sweep::platform::{FsError, Provider, SysOp};

    const MOUNTINFO: &str = "/proc/self/mountinfo";

    /// A concurrent mount can make successive reads disagree.
    const ATTEMPTS: usize = 3;

    /// Device-mapper and RAID devices can be stacked, but not without end.
    const MAX_STACK: usize = 8;

    pub fn plan(home: Option<&OsStr>) -> Result<Planned, String> {
        let table = table()?;
        let home = home::resolve(&Descriptors(&table), home);
        let system = System(Linux::new().map_err(|e| e.to_string())?);

        Ok(Planned {
            plan: scope::linux(&table, &system, home.as_deref().ok()),
            home,
        })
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

    /// Lookups relative to a held `O_PATH` descriptor, as in the library's
    /// configuration reads. The descriptor keeps its mount in place, so a
    /// lookup never passes through a component again.
    struct Descriptors<'a>(&'a [Mount]);

    impl Descriptors<'_> {
        /// Such an open does not trigger the automount it may end at, and a
        /// link is opened itself.
        fn open(from: impl rustix::fd::AsFd, name: &OsStr) -> Result<OwnedFd, FsError> {
            rustix::fs::openat2(
                from,
                name,
                OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
                ResolveFlags::NO_MAGICLINKS,
            )
            .map_err(|e| os(SysOp::Open, e))
        }
    }

    impl Walk for Descriptors<'_> {
        type Dir = OwnedFd;

        fn barrier(&self, path: &Path) -> Option<Reason> {
            scope::linux_barrier(self.0, path)
        }

        fn root(&self) -> Result<OwnedFd, FsError> {
            Self::open(CWD, OsStr::new("/"))
        }

        fn step(&self, from: &OwnedFd, path: &Path) -> Result<Step<OwnedFd>, FsError> {
            let fd = Self::open(from, path.file_name().unwrap_or(OsStr::new("")))?;
            let seen = rustix::fs::statx(
                &fd,
                c"",
                AtFlags::EMPTY_PATH | AtFlags::NO_AUTOMOUNT,
                StatxFlags::TYPE | StatxFlags::MNT_ID,
            )
            .map_err(|e| os(SysOp::Fstat, e))?;

            // The barrier spoke for the mount the table shows here. A
            // different one appeared since, and nothing is known about it.
            let listed = scope::mount_at(self.0, path).map(|m| m.id);

            if listed != Some(seen.stx_mnt_id) {
                return Err(FsError::identity_changed());
            }

            match FileType::from_raw_mode(u32::from(seen.stx_mode)) {
                FileType::Directory => Ok(Step::Dir(fd)),
                FileType::Symlink => {
                    let target = rustix::fs::readlinkat(&fd, c"", Vec::new())
                        .map_err(|e| os(SysOp::Realpath, e))?;
                    Ok(Step::Link(OsString::from_vec(target.into_bytes()).into()))
                }
                _ => Ok(Step::Other),
            }
        }
    }

    fn os(sys: SysOp, e: rustix::io::Errno) -> FsError {
        FsError::os(sys, e.raw_os_error())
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
