//! Linux implementation of [`Provider`] (LINUX.1a).
//!
//! The provider only reads metadata, through `realpath`, `openat2(O_PATH |
//! O_CLOEXEC, RESOLVE_NO_SYMLINKS)`, `openat2(O_RDONLY | O_DIRECTORY |
//! O_CLOEXEC, RESOLVE_NO_SYMLINKS)` relative to that descriptor, `fstatfs`,
//! `getdents64` and `statx(AT_SYMLINK_NOFOLLOW | AT_NO_AUTOMOUNT)`. It has no
//! `unsafe`: the locked `rustix` release wraps every call it needs.
//!
//! **Mandatory capabilities.** [`Linux::new`] probes `openat2` with
//! `RESOLVE_NO_SYMLINKS` and `statx` with `STATX_MNT_ID` once (the API floor is
//! Linux 5.8), on an `O_PATH` descriptor of `/`, which needs no read
//! permission. It fails if either call is missing or refused, for example by
//! a seccomp profile. Any other failure also stops construction, without
//! blaming the kernel version. There is no fallback to a final-component-only
//! check (LINUX.0a, finding L2), and a refused call never surfaces later as
//! per-directory `operation_not_permitted` issues.
//!
//! **Identity-verified traversal.** A directory is first opened by its
//! absolute path with `O_PATH` and `RESOLVE_NO_SYMLINKS` (no symbolic link in
//! *any* component; roots are resolved beforehand, so legitimate paths
//! contain none). `RESOLVE_NO_XDEV` is never used: an explicit root may lie
//! across a mount (finding L3). That descriptor is examined and must be a
//! directory with the `(dev, ino)` recorded at discovery. Only then is `"."`
//! opened relative to it with `O_RDONLY | O_DIRECTORY` (file contents can never
//! be read): the same object, even if something was mounted over the path in
//! between. A directory without search permission cannot be looked up as
//! `"."`; it is reopened through its `/proc/self/fd` link and verified again
//! (LINUX.0a B4: its names are still listed). Entries are examined relative to the open directory, so a
//! concurrent rename of an ancestor cannot redirect the metadata reads.
//!
//! **Automount checks.** `statx(AT_NO_AUTOMOUNT)` alone is insufficient.
//! Opening a directory (`O_DIRECTORY` or any open intent) mounts an
//! untriggered automount point, possibly over the network. An `O_PATH` open
//! without `O_DIRECTORY` does not (`open(2)`). The provider refuses to go
//! further when that descriptor is on an autofs filesystem (`fstatfs`) or is
//! an automount or referral point (`STATX_ATTR_AUTOMOUNT`, which autofs does
//! not set): the directory is `unreadable` with class
//! `automount_not_triggered`, whether it is a root or was found during the
//! scan, regardless of the engine boundary setting. A listed entry with
//! `STATX_ATTR_AUTOMOUNT` is flagged as a mount point. Ancestors are walked by
//! path: an automounted ancestor that expires during a scan is mounted again
//! by the kernel when a later directory below it is opened.
//!
//! **Mount boundaries.** `st_dev` does not reveal every mount (a bind mount
//! keeps the device), so a child whose `statx` mount ID differs from the open
//! directory's is flagged [`Meta::mount_point`], whatever its kind. The
//! scanner also keeps its own device comparison.
//!
//! **Configuration reads.** [`config`] supplies the metadata calls of the
//! portable configuration walk (`targets::walk`): the one place that opens a
//! regular file, under the configuration read contract (docs/targets.md).
//! Its directory prefixes follow the same automount rule: `O_PATH` only,
//! and a prefix on autofs or at an automount point is never bound through.
//!
//! **Volumes.** [`mounts`] reads the mount table and measures filesystems
//! for `sweep disk` (`statx(STATX_MNT_ID)`, `statvfs`); see its contract.

#![forbid(unsafe_code)]

pub mod config;
pub mod live;
pub mod mounts;
pub mod processes;
mod reader;
pub(crate) mod removal;
mod statx;

use super::{
    DirReader, ErrClass, FileId, FsError, Kind, Listing, Meta, Provider, Resolved, RootEvidence,
    SysOp,
};
use reader::{FdSource, Reader};
use rustix::fd::OwnedFd;
use rustix::fs::{AtFlags, CWD, Mode, OFlags, ResolveFlags, StatFs, StatxFlags};
use rustix::io::Errno;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

/// What [`Linux::new`] needs from the kernel, for error messages.
const REQUIREMENT: &str = "sweep needs Linux 5.8 or later, with openat2 \
    (RESOLVE_NO_SYMLINKS) and statx (STATX_MNT_ID) available to this process; \
    it never falls back to weaker checks";

/// A mandatory kernel interface is missing or refused, or could not be
/// checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unavailable {
    /// The call is missing or refused: `ENOSYS` on an old kernel, `EPERM` or
    /// `ENOSYS` from a seccomp profile, `EINVAL` or `E2BIG` for an unknown
    /// flag or argument size.
    Failed { call: &'static str, errno: i32 },
    /// The call failed for another reason, so support could not be
    /// confirmed. The provider still refuses to work: it never falls back.
    ProbeFailed { call: &'static str, errno: i32 },
    /// `statx` answered without a mount ID.
    NoMountId,
}

impl std::fmt::Display for Unavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Unavailable::Failed { call, errno } => write!(
                f,
                "{call} is unavailable: {}; {REQUIREMENT}",
                super::strerror(*errno)
            ),
            Unavailable::ProbeFailed { call, errno } => write!(
                f,
                "could not check whether {call} is available: {}; sweep checks \
                 kernel support on an O_PATH descriptor of / before scanning and \
                 never falls back to weaker checks",
                super::strerror(*errno)
            ),
            Unavailable::NoMountId => {
                write!(f, "statx did not report STATX_MNT_ID; {REQUIREMENT}")
            }
        }
    }
}

impl std::error::Error for Unavailable {}

const OPENAT2: &str = "openat2(RESOLVE_NO_SYMLINKS)";
const STATX: &str = "statx(STATX_MNT_ID)";

/// Classifies a failed probe call. Only errors that mean "missing or
/// refused" blame the kernel or its policy; anything else (`EACCES` from a
/// security module, `EIO`, ...) is reported as a failed check.
fn refused(call: &'static str, e: Errno) -> Unavailable {
    let errno = e.raw_os_error();
    match e {
        Errno::NOSYS | Errno::PERM | Errno::INVAL | Errno::TOOBIG => {
            Unavailable::Failed { call, errno }
        }
        _ => Unavailable::ProbeFailed { call, errno },
    }
}

/// Decides the capability probe from the mask its `statx` returned.
fn require_mount_id(mask: u32) -> Result<(), Unavailable> {
    if !StatxFlags::from_bits_retain(mask).contains(StatxFlags::MNT_ID) {
        return Err(Unavailable::NoMountId);
    }
    Ok(())
}

/// The first step of every directory open, of the probe and of every
/// configuration prefix ([`config`]): an `O_PATH` descriptor. Without `O_DIRECTORY` or an open intent it never triggers an
/// automount, and it needs no read permission on the directory itself.
fn open_path(dirfd: impl rustix::fd::AsFd, path: &Path) -> Result<OwnedFd, Errno> {
    rustix::fs::openat2(
        dirfd,
        path,
        OFlags::PATH | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS,
    )
}

/// Fields examined on an `O_PATH` descriptor before it is opened.
const ADMIT: StatxFlags = StatxFlags::TYPE
    .union(StatxFlags::INO)
    .union(StatxFlags::MNT_ID);

/// `statx` of an `O_PATH` descriptor itself.
fn stat_fd(fd: &OwnedFd) -> Result<rustix::fs::Statx, Errno> {
    rustix::fs::statx(fd, c"", AtFlags::EMPTY_PATH | AtFlags::NO_AUTOMOUNT, ADMIT)
}

fn probe() -> Result<(), Unavailable> {
    let fd = open_path(CWD, Path::new("/")).map_err(|e| refused(OPENAT2, e))?;
    let mask = stat_fd(&fd).map_err(|e| refused(STATX, e))?.stx_mask;
    require_mount_id(mask)
}

/// The Linux provider. Construct it with [`Linux::new`].
#[derive(Debug, Clone)]
pub struct Linux {
    _probed: (),
}

impl Linux {
    /// Probes the mandatory kernel interfaces (see the module
    /// documentation) and returns the provider, or why it cannot work.
    pub fn new() -> Result<Linux, Unavailable> {
        probe()?;
        Ok(Linux { _probed: () })
    }
}

/// `statx` of `path` without following a final symbolic link or triggering
/// an automount, under the metadata contract.
fn stat_record(path: &Path) -> Result<statx::Record, FsError> {
    let x = rustix::fs::statx(
        CWD,
        path,
        AtFlags::SYMLINK_NOFOLLOW | AtFlags::NO_AUTOMOUNT,
        statx::REQUEST,
    )
    .map_err(|e| FsError::os(SysOp::Lstat, e.raw_os_error()))?;
    Ok(statx::Record::from(&x))
}

fn stat_path(path: &Path) -> Result<(Meta, u64), FsError> {
    statx::meta_of(&stat_record(path)?)
}

/// `f_type` is a signed or unsigned word depending on the architecture.
#[allow(clippy::useless_conversion)]
fn is_autofs(fs: &StatFs) -> bool {
    i128::from(fs.f_type) == i128::from(libc::AUTOFS_SUPER_MAGIC)
}

/// Decides whether an `O_PATH` descriptor may be opened as the directory
/// discovered with identity `expect`, from its `statx` record and whether
/// it lies on autofs. Returns its mount ID.
///
/// An automount comes first: an automounted directory that expired after
/// discovery has another identity, and the automount is what matters.
fn admit(rec: &statx::Record, autofs: bool, expect: FileId) -> Result<u64, FsError> {
    if !StatxFlags::from_bits_retain(rec.mask).contains(ADMIT) {
        return Err(FsError::os(SysOp::Fstat, libc::ENOTSUP));
    }
    if autofs || rec.automount_trigger() {
        return Err(FsError::automount_not_triggered());
    }
    if statx::kind_of(rec.mode) != Kind::Dir {
        // Replaced by a non-directory since it was discovered.
        return Err(FsError {
            sys: SysOp::Open,
            class: ErrClass::Changed,
            errno: libc::ENOTDIR,
        });
    }
    let got = FileId {
        dev: statx::device(rec.dev_major, rec.dev_minor),
        ino: rec.ino,
    };
    if got != expect {
        return Err(FsError::identity_changed());
    }
    Ok(rec.mnt_id)
}

/// Opens the directory an `O_PATH` descriptor refers to without searching
/// it: through `/proc/self/fd/N`, a link that jumps to the object itself
/// (only read permission applies, nothing is looked up inside it and no
/// automount is triggered). The descriptor opened is verified again, so a
/// missing or unusual `/proc` can only turn into an error, never into
/// another directory. Without procfs the directory is reported as `open:
/// permission denied`, as the `"."` open was.
fn reopen_unsearchable(at: &OwnedFd, expect: FileId, mnt_id: u64) -> Result<OwnedFd, FsError> {
    use rustix::fd::AsRawFd;
    let denied = FsError::os(SysOp::Open, libc::EACCES);
    let link = format!("/proc/self/fd/{}", at.as_raw_fd());
    // The link and `/proc/self` are symbolic links by design: this is the
    // one open without `RESOLVE_NO_SYMLINKS`, and its result is verified.
    let fd = rustix::fs::openat2(
        CWD,
        link.as_str(),
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::empty(),
    )
    .map_err(|e| match e {
        Errno::NOENT | Errno::NOTDIR | Errno::LOOP => denied,
        e => open_error(e),
    })?;
    let rec = stat_fd(&fd).map_err(|e| FsError::os(SysOp::Fstat, e.raw_os_error()))?;
    if admit(&statx::Record::from(&rec), false, expect)? != mnt_id {
        return Err(FsError::identity_changed());
    }
    Ok(fd)
}

/// The error of a failed `openat2` in [`Linux::open_dir`].
fn open_error(e: Errno) -> FsError {
    let errno = e.raw_os_error();
    let class = match errno {
        // A symbolic link appeared in the path, or the entry is no longer a
        // directory: it changed since it was discovered.
        libc::ELOOP | libc::ENOTDIR => ErrClass::Changed,
        n => ErrClass::from_errno(n),
    };
    FsError {
        sys: SysOp::Open,
        class,
        errno,
    }
}

/// The spelling used by the scanner for an absolute entry path. Resolve
/// links in the parent, preserving a final link as an entry in its own right.
fn entry_path(abs: &Path) -> std::io::Result<PathBuf> {
    match abs.components().next_back() {
        Some(Component::Normal(name)) => {
            let parent = abs.parent().unwrap_or(Path::new("/"));
            Ok(std::fs::canonicalize(parent)?.join(name))
        }
        _ => std::fs::canonicalize(abs),
    }
}

impl Provider for Linux {
    type Dir = LinuxDir;

    const POLL_LISTINGS: bool = true;

    fn resolve_root(&self, path: &Path) -> Result<Resolved, FsError> {
        self.resolve_root_with_mount(path).map(|(root, _)| root)
    }

    fn resolve_root_with_mount(&self, path: &Path) -> Result<(Resolved, Option<u64>), FsError> {
        let mut evidence = RootEvidence::default();
        let root = self.resolve_root_for_scan(path, &|| false, &mut evidence)?;
        Ok((root, evidence.parent_mount))
    }

    fn resolve_root_for_scan(
        &self,
        path: &Path,
        _stale: &dyn Fn() -> bool,
        evidence: &mut RootEvidence,
    ) -> Result<Resolved, FsError> {
        let abs = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .map_err(|e| FsError::from_io(SysOp::Realpath, &e))?
                .join(path)
        };
        let resolved = entry_path(&abs).map_err(|e| FsError::from_io(SysOp::Realpath, &e))?;
        let (meta, _, special) = stat_record(&resolved)?.for_scan(&mut evidence.displaced)?;
        let parent = resolved.parent().and_then(|p| stat_path(p).ok());
        // Linux looks names up byte for byte: the requested final component
        // is the stored one. Case-folded directories are not qualified.
        let name = resolved.file_name().map(|n| n.as_bytes().to_vec());

        evidence.parent_mount = parent.map(|(_, mount)| mount);
        evidence.special = special;

        Ok(Resolved {
            path: resolved,
            meta,
            parent: parent.map(|(m, _)| m.id()),
            name,
        })
    }

    fn lstat(&self, path: &Path) -> Result<Meta, FsError> {
        stat_path(path).map(|(meta, _)| meta)
    }

    fn lstat_with_mount(&self, path: &Path) -> Result<(Meta, Option<u64>), FsError> {
        stat_path(path).map(|(meta, mount)| (meta, Some(mount)))
    }

    fn open_dir(&self, path: &Path, expect: FileId) -> Result<LinuxDir, FsError> {
        let at = open_path(CWD, path).map_err(open_error)?;
        let rec = stat_fd(&at).map_err(|e| FsError::os(SysOp::Fstat, e.raw_os_error()))?;
        let fs =
            rustix::fs::fstatfs(&at).map_err(|e| FsError::os(SysOp::Fstat, e.raw_os_error()))?;
        let mnt_id = admit(&statx::Record::from(&rec), is_autofs(&fs), expect)?;
        let fd = open_admitted(&at, expect, mnt_id)?;
        // A worker holds the `O_PATH` reference only while it opens: at most
        // one directory and one reference per worker.
        drop(at);
        Ok(LinuxDir(Reader::new(FdSource::new(fd), mnt_id)))
    }
}

/// Opens, read-only, the directory an admitted `O_PATH` descriptor refers
/// to (identity `expect` on mount `mnt_id`). Shared by the provider and
/// the live observer (`live`).
///
/// `"."` opens the object `at` refers to, on the same mount: it is never
/// looked up again, does not cross a mount placed over the path since, and
/// cannot trigger an automount, so the identity and mount ID verified
/// before hold for the descriptor returned.
fn open_admitted(at: &OwnedFd, expect: FileId, mnt_id: u64) -> Result<OwnedFd, FsError> {
    match rustix::fs::openat2(
        at,
        ".",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS,
    ) {
        Ok(fd) => Ok(fd),
        // `"."` is a lookup and needs search permission; a directory
        // that is readable but not searchable can still be listed
        // (LINUX.0a B4), through its descriptor link.
        Err(Errno::ACCESS) => reopen_unsearchable(at, expect, mnt_id),
        Err(e) => Err(open_error(e)),
    }
}

/// An open, identity-verified directory. Dropping it closes the descriptor.
#[derive(Debug)]
pub struct LinuxDir(Reader<FdSource>);

impl DirReader for LinuxDir {
    fn mount_id(&self) -> Option<u64> {
        Some(self.0.dir_mnt_id)
    }

    fn read_batch(&mut self, out: &mut Listing, max: usize) -> Result<bool, FsError> {
        self.0.read_batch(out, max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_are_required() {
        for errno in [Errno::NOSYS, Errno::PERM, Errno::INVAL, Errno::TOOBIG] {
            for call in [OPENAT2, STATX] {
                assert_eq!(
                    refused(call, errno),
                    Unavailable::Failed {
                        call,
                        errno: errno.raw_os_error()
                    }
                );
            }
        }
        // A security module, a chroot or an I/O error says nothing about the
        // kernel: the check failed, but construction still fails closed.
        for errno in [Errno::ACCESS, Errno::IO, Errno::NOENT] {
            assert_eq!(
                refused(OPENAT2, errno),
                Unavailable::ProbeFailed {
                    call: OPENAT2,
                    errno: errno.raw_os_error()
                }
            );
        }
        assert_eq!(require_mount_id(ADMIT.bits()), Ok(()));
        let old = ADMIT.bits() & !StatxFlags::MNT_ID.bits();
        assert_eq!(require_mount_id(old), Err(Unavailable::NoMountId));
    }

    fn dir(ino: u64) -> statx::Record {
        let mut r = statx::Record {
            mask: ADMIT.bits(),
            mode: (libc::S_IFDIR | 0o755) as u16,
            ino,
            dev_major: 8,
            dev_minor: 1,
            mnt_id: 21,
            ..statx::Record::default()
        };
        r.nlink = 2;
        r
    }

    const EXPECT: FileId = FileId { dev: 0x801, ino: 7 };

    /// An automount is refused before anything else; then the kind and the
    /// identity recorded at discovery must hold.
    #[test]
    fn admit_refuses_automounts_and_other_objects() {
        assert_eq!(admit(&dir(7), false, EXPECT), Ok(21));

        let automount = FsError::automount_not_triggered();
        assert_eq!(admit(&dir(7), true, EXPECT), Err(automount), "autofs");
        let mut referral = dir(7);
        referral.attributes = rustix::fs::StatxAttributes::AUTOMOUNT.bits();
        assert_eq!(admit(&referral, false, EXPECT), Err(automount));
        assert_eq!(
            admit(&dir(99), true, EXPECT),
            Err(automount),
            "an expired automount is reported as such, not as a new identity"
        );

        let mut file = dir(7);
        file.mode = (libc::S_IFREG | 0o644) as u16;
        let e = admit(&file, false, EXPECT).unwrap_err();
        assert_eq!(
            (e.sys, e.class, e.errno),
            (SysOp::Open, ErrClass::Changed, libc::ENOTDIR)
        );

        assert_eq!(
            admit(&dir(8), false, EXPECT),
            Err(FsError::identity_changed())
        );
        let mut other_dev = dir(7);
        other_dev.dev_minor = 2;
        assert_eq!(
            admit(&other_dev, false, EXPECT),
            Err(FsError::identity_changed())
        );

        for bit in [StatxFlags::TYPE, StatxFlags::INO, StatxFlags::MNT_ID] {
            let mut r = dir(7);
            r.mask &= !bit.bits();
            let e = admit(&r, false, EXPECT).unwrap_err();
            assert_eq!((e.sys, e.errno), (SysOp::Fstat, libc::ENOTSUP), "{bit:?}");
        }
    }

    #[test]
    fn capability_errors_explain_the_requirement() {
        let seccomp = Unavailable::Failed {
            call: OPENAT2,
            errno: libc::EPERM,
        }
        .to_string();
        assert!(
            seccomp.starts_with(
                "openat2(RESOLVE_NO_SYMLINKS) is unavailable: operation not permitted; "
            ),
            "{seccomp}"
        );
        for text in [seccomp, Unavailable::NoMountId.to_string()] {
            assert!(text.contains("Linux 5.8 or later"), "{text}");
            assert!(text.contains("never falls back"), "{text}");
        }
        let denied = Unavailable::ProbeFailed {
            call: OPENAT2,
            errno: libc::EACCES,
        }
        .to_string();
        assert!(
            denied.starts_with(
                "could not check whether openat2(RESOLVE_NO_SYMLINKS) is available: permission denied; "
            ),
            "{denied}"
        );
        assert!(!denied.contains("Linux 5.8"), "{denied}");
        assert!(denied.contains("never falls back"), "{denied}");
    }
}
