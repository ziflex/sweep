//! The running system's inputs for [`crate::scope`]: the mount table and
//! read-only facts about the disks behind it. Nothing here opens a device,
//! starts a program, mounts a filesystem or needs elevated access.

use crate::scope::Look;
use sweep::platform::{FsError, Kind, Meta};
use sweep::storage::AllocId;

#[cfg(target_os = "linux")]
pub use linux::plan;
#[cfg(target_os = "macos")]
pub use macos::plan;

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
pub mod macos {
    use super::look;
    use crate::home::{Step, Walk};
    use crate::names::Names;
    use crate::plan::{self, Lookups, Planned};
    use crate::scope::Look;
    use std::ffi::{CString, OsStr};
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use sweep::platform::{FsError, Kind, SysOp, Volume, darwin};

    pub fn plan(home: Option<&OsStr>) -> Result<Planned, String> {
        let volumes = darwin::volumes().map_err(|e| format!("mounted volumes: {}", e.reason()))?;
        Ok(plan::darwin(&volumes, &Paths, home))
    }

    /// Lookups by path. Every component above has passed the volume list,
    /// but nothing holds it in place until the next lookup.
    pub struct Paths;

    impl Lookups for Paths {
        fn names(&self, dir: &Path) -> Names {
            let Ok(dir) = CString::new(dir.as_os_str().as_bytes()) else {
                return Names::Unknown;
            };

            // SAFETY: `dir` is a NUL-terminated string that outlives the
            // call. `pathconf` only reads it and returns a number.
            match unsafe { libc::pathconf(dir.as_ptr(), libc::_PC_CASE_SENSITIVE) } {
                0 => Names::Folded,
                1 => Names::Exact,
                _ => Names::Unknown,
            }
        }

        /// `statfs` finds the volume behind a firmlink.
        fn volume_of(&self, home: &Path) -> Option<PathBuf> {
            darwin::volume_of(home).ok().map(|v| v.mount_point)
        }

        fn look(&self, volume: &Volume) -> Look {
            match darwin::lstat(&volume.mount_point) {
                Ok(meta) => look(&meta),
                Err(e) => Look::Failed(e),
            }
        }
    }

    impl Walk for Paths {
        type Dir = ();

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
    use super::look;
    use crate::home::{Step, Walk};
    use crate::plan::{self, Planned};
    use crate::scope::{self, Disk, Facts, Look};
    use rustix::fd::OwnedFd;
    use rustix::fs::{AtFlags, CWD, FileType, Mode, OFlags, ResolveFlags, StatxFlags};
    use std::ffi::{OsStr, OsString};
    use std::io;
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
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
        let system = System(Linux::new().map_err(|e| e.to_string())?);

        Ok(plan::linux(&table, &system, &Descriptors(&table), home))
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
    pub struct Descriptors<'a>(pub &'a [Mount]);

    impl Descriptors<'_> {
        /// Such an open does not trigger the automount it may end at, and a
        /// link is opened itself.
        fn open(
            from: impl rustix::fd::AsFd,
            name: &OsStr,
            limits: ResolveFlags,
        ) -> Result<OwnedFd, FsError> {
            rustix::fs::openat2(
                from,
                name,
                OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
                limits | ResolveFlags::NO_MAGICLINKS,
            )
            .map_err(|e| match e {
                rustix::io::Errno::XDEV => FsError::identity_changed(),
                e => os(SysOp::Open, e),
            })
        }
    }

    impl Walk for Descriptors<'_> {
        type Dir = OwnedFd;

        fn root(&self) -> Result<OwnedFd, FsError> {
            Self::open(CWD, OsStr::new("/"), ResolveFlags::empty())
        }

        fn step(&self, from: &OwnedFd, path: &Path) -> Result<Step<OwnedFd>, FsError> {
            // The kernel refuses to enter a mount the table does not show
            // here, so one that appeared since is not even opened.
            let point = path.as_os_str().as_bytes();
            let known = self.0.iter().any(|m| m.mount_point == point);

            let limits = if known {
                ResolveFlags::empty()
            } else {
                ResolveFlags::NO_XDEV
            };

            let fd = Self::open(from, path.file_name().unwrap_or(OsStr::new("")), limits)?;
            let seen = rustix::fs::statx(
                &fd,
                c"",
                AtFlags::EMPTY_PATH | AtFlags::NO_AUTOMOUNT,
                StatxFlags::TYPE | StatxFlags::MNT_ID,
            )
            .map_err(|e| os(SysOp::Fstat, e))?;

            // The barrier spoke for the mount the table shows here. Nothing
            // is known about a different one.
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
    /// mounted at `sys`. Evidence that cannot be read in full is no evidence:
    /// the disks that did answer never stand for the ones that did not.
    pub fn disk(sys: &Path, major: u32, minor: u32) -> Disk {
        std::fs::canonicalize(sys.join(format!("dev/block/{major}:{minor}")))
            .and_then(|node| classify(&node, 0))
            .unwrap_or(Disk::Unknown)
    }

    /// The device numbers in sysfs. Btrfs and other filesystems that span
    /// devices report an anonymous number (major 0). The device node they
    /// were mounted from names one of their disks.
    pub fn device(mount: &Mount) -> Option<(u32, u32)> {
        if mount.major != 0 {
            return Some((mount.major, mount.minor));
        }

        let name = Path::new(OsStr::from_bytes(&mount.source))
            .strip_prefix("/dev")
            .ok()?;
        let dev = Descriptors::open(CWD, OsStr::new("/dev"), ResolveFlags::empty()).ok()?;

        // The search cannot leave the filesystem at `/dev`, so neither a
        // link nor `..` leads it into the mount in question.
        let node = rustix::fs::openat2(
            &dev,
            name,
            OFlags::PATH | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::BENEATH | ResolveFlags::NO_XDEV | ResolveFlags::NO_MAGICLINKS,
        )
        .ok()?;
        let seen = rustix::fs::fstat(&node).ok()?;

        (FileType::from_raw_mode(seen.st_mode) == FileType::BlockDevice).then(|| {
            (
                rustix::fs::major(seen.st_rdev),
                rustix::fs::minor(seen.st_rdev),
            )
        })
    }

    /// `node` is the resolved sysfs directory of a disk or partition. Fails
    /// if any part of the answer cannot be read, at any depth of a stack.
    fn classify(node: &Path, depth: usize) -> io::Result<Disk> {
        let part = node.join("partition").try_exists()?;
        let whole = if part { node.parent() } else { Some(node) };
        let Some((whole, name)) = whole.and_then(|w| Some((w, w.file_name()?.to_str()?))) else {
            return Ok(Disk::Unknown);
        };

        if name.starts_with("loop") {
            return Ok(Disk::Image);
        }

        if ["nbd", "rbd", "drbd"].iter().any(|p| name.starts_with(p)) {
            return Ok(Disk::Network);
        }

        let below = backing(whole)?;

        if !below.is_empty() {
            if depth == MAX_STACK {
                return Ok(Disk::Unknown);
            }

            let disks: Vec<Disk> = below
                .iter()
                .map(|b| classify(b, depth + 1))
                .collect::<io::Result<_>>()?;
            return Ok(combine(disks));
        }

        let bus: Vec<&str> = whole.iter().filter_map(|c| c.to_str()).collect();
        let on = |prefix: &str| bus.iter().any(|c| c.starts_with(prefix));

        if on("session") {
            return Ok(Disk::Network); // iSCSI
        }

        // A virtual device without backing disks: zram, a ramdisk.
        if bus.contains(&"virtual") {
            return Ok(Disk::Unknown);
        }

        if on("usb") || std::fs::read_to_string(whole.join("removable"))?.trim() == "1" {
            return Ok(Disk::External);
        }

        // An SD card slot does not call its card removable. Most other disks
        // state no such type at all.
        match std::fs::read_to_string(whole.join("device/type")) {
            Ok(kind) if kind.trim() == "SD" => Ok(Disk::External),
            Ok(_) => Ok(Disk::Internal),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Disk::Internal),
            Err(e) => Err(e),
        }
    }

    /// The disks an encrypted, logical or RAID volume is built from. The
    /// kernel keeps this directory for every disk and leaves it empty for one
    /// that is built from no other. A missing directory or a member that
    /// leads nowhere is therefore a failure, not an empty answer.
    fn backing(whole: &Path) -> io::Result<Vec<PathBuf>> {
        std::fs::read_dir(whole.join("slaves"))?
            .map(|entry| std::fs::canonicalize(entry?.path()))
            .collect()
    }

    /// A volume over several disks is internal only if all of them are.
    fn combine(disks: Vec<Disk>) -> Disk {
        disks
            .into_iter()
            .reduce(|a, b| match (a, b) {
                (Disk::Internal, other) | (other, Disk::Internal) => other,
                (a, b) if a == b => a,
                _ => Disk::Unknown,
            })
            .unwrap_or(Disk::Unknown)
    }
}
