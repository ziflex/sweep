//! Linux implementation of [`Provider`] (LINUX.1a).
//!
//! The provider only reads metadata, through `realpath`, `openat2(O_RDONLY |
//! O_DIRECTORY | O_CLOEXEC, RESOLVE_NO_SYMLINKS)`, `fstat`, `getdents64` and
//! `statx(AT_SYMLINK_NOFOLLOW | AT_NO_AUTOMOUNT)`. It has no `unsafe`: the
//! locked `rustix` release wraps every call it needs.
//!
//! **Mandatory capabilities.** [`Linux::new`] probes `openat2` with
//! `RESOLVE_NO_SYMLINKS` and `statx` with `STATX_MNT_ID` once (the API floor is
//! Linux 5.8) and fails if either is missing or refused, for example by a
//! seccomp profile. There is no fallback to a final-component-only check
//! (LINUX.0a, finding L2), and a refused call never surfaces later as
//! per-directory `operation_not_permitted` issues.
//!
//! **Identity-verified traversal.** A directory is opened by its absolute
//! path with `RESOLVE_NO_SYMLINKS` (no symbolic link in *any* component; roots
//! are resolved beforehand, so legitimate paths contain none) and
//! `O_DIRECTORY` (file contents can never be read). `RESOLVE_NO_XDEV` is never
//! used: an explicit root may lie across a mount (finding L3). The descriptor
//! is `fstat`ed and must carry the `(dev, ino)` recorded at discovery.
//! Entries are examined relative to it, so a concurrent rename of an ancestor
//! cannot redirect the metadata reads.
//!
//! **Mount boundaries.** `st_dev` does not reveal every mount (a bind mount
//! keeps the device), so a child whose `statx` mount ID differs from the open
//! directory's is flagged [`Meta::mount_point`], whatever its kind. The
//! scanner also keeps its own device comparison.
//!
//! **Configuration reads.** [`config`] supplies the metadata calls of the
//! portable configuration walk (`targets::walk`): the one place that opens a
//! regular file, under the configuration read contract (docs/targets.md).
//!
//! **Volumes.** [`mounts`] reads the mount table and measures filesystems
//! for `sweep disk` (`statx(STATX_MNT_ID)`, `statvfs`); see its contract.

#![forbid(unsafe_code)]

pub mod config;
pub mod mounts;
mod reader;
mod statx;

use super::{DirReader, ErrClass, FileId, FsError, Listing, Meta, Provider, Resolved, SysOp};
use reader::{FdSource, Reader};
use rustix::fs::{AtFlags, CWD, Mode, OFlags, ResolveFlags, StatxFlags};
use rustix::io::Errno;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path};

/// What [`Linux::new`] needs from the kernel, for error messages.
const REQUIREMENT: &str = "sweep needs Linux 5.8 or later, with openat2 \
    (RESOLVE_NO_SYMLINKS) and statx (STATX_MNT_ID) available to this process; \
    it never falls back to weaker checks";

/// A mandatory kernel interface is missing or refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unavailable {
    /// The probe call failed (`ENOSYS` on an old kernel, `EPERM` or
    /// `ENOSYS` from a seccomp profile, `EINVAL` for an unknown flag, ...).
    Failed { call: &'static str, errno: i32 },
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
            Unavailable::NoMountId => {
                write!(f, "statx did not report STATX_MNT_ID; {REQUIREMENT}")
            }
        }
    }
}

impl std::error::Error for Unavailable {}

const OPENAT2: &str = "openat2(RESOLVE_NO_SYMLINKS)";
const STATX: &str = "statx(STATX_MNT_ID)";

/// Decides the capability probe from the results of its two calls (the
/// `statx` result is the returned mask).
fn require(openat2: Result<(), Errno>, statx: Result<u32, Errno>) -> Result<(), Unavailable> {
    openat2.map_err(|e| Unavailable::Failed {
        call: OPENAT2,
        errno: e.raw_os_error(),
    })?;
    let mask = statx.map_err(|e| Unavailable::Failed {
        call: STATX,
        errno: e.raw_os_error(),
    })?;
    if !StatxFlags::from_bits_retain(mask).contains(StatxFlags::MNT_ID) {
        return Err(Unavailable::NoMountId);
    }
    Ok(())
}

fn probe() -> Result<(), Unavailable> {
    let opened = rustix::fs::openat2(
        CWD,
        "/",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS,
    )
    .map(drop);
    let examined = rustix::fs::statx(
        CWD,
        "/",
        AtFlags::SYMLINK_NOFOLLOW | AtFlags::NO_AUTOMOUNT,
        StatxFlags::TYPE | StatxFlags::INO | StatxFlags::MNT_ID,
    )
    .map(|x| x.stx_mask);
    require(opened, examined)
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
fn stat_path(path: &Path) -> Result<Meta, FsError> {
    let x = rustix::fs::statx(
        CWD,
        path,
        AtFlags::SYMLINK_NOFOLLOW | AtFlags::NO_AUTOMOUNT,
        statx::REQUEST,
    )
    .map_err(|e| FsError::os(SysOp::Lstat, e.raw_os_error()))?;
    statx::meta_of(&statx::Record::from(&x)).map(|(meta, _)| meta)
}

/// `st_dev` is `u64` on 64-bit targets and narrower on some others.
#[allow(clippy::useless_conversion)]
fn st_dev(st: &rustix::fs::Stat) -> u64 {
    u64::from(st.st_dev)
}

/// `st_ino`, as [`st_dev`].
#[allow(clippy::useless_conversion)]
fn st_ino(st: &rustix::fs::Stat) -> u64 {
    u64::from(st.st_ino)
}

impl Provider for Linux {
    type Dir = LinuxDir;

    fn resolve_root(&self, path: &Path) -> Result<Resolved, FsError> {
        let abs = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .map_err(|e| FsError::from_io(SysOp::Realpath, &e))?
                .join(path)
        };
        // Resolve symbolic links in every component except the last; "." and
        // ".." as the last component are resolved as part of the path.
        let resolved = match abs.components().next_back() {
            Some(Component::Normal(name)) => {
                let parent = abs.parent().unwrap_or(Path::new("/"));
                let parent = std::fs::canonicalize(parent)
                    .map_err(|e| FsError::from_io(SysOp::Realpath, &e))?;
                parent.join(name)
            }
            _ => std::fs::canonicalize(&abs).map_err(|e| FsError::from_io(SysOp::Realpath, &e))?,
        };
        let meta = stat_path(&resolved)?;
        let parent = resolved
            .parent()
            .and_then(|p| stat_path(p).ok())
            .map(|m| m.id());
        // Linux looks names up byte for byte: the requested final component
        // is the stored one. Case-folded directories are not qualified.
        let name = resolved.file_name().map(|n| n.as_bytes().to_vec());
        Ok(Resolved {
            path: resolved,
            meta,
            parent,
            name,
        })
    }

    fn lstat(&self, path: &Path) -> Result<Meta, FsError> {
        stat_path(path)
    }

    fn open_dir(&self, path: &Path, expect: FileId) -> Result<LinuxDir, FsError> {
        let fd = rustix::fs::openat2(
            CWD,
            path,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS,
        )
        .map_err(|e| {
            let errno = e.raw_os_error();
            let class = match errno {
                // A symbolic link appeared in the path, or the entry is no
                // longer a directory: it changed since it was discovered.
                libc::ELOOP | libc::ENOTDIR => ErrClass::Changed,
                n => ErrClass::from_errno(n),
            };
            FsError {
                sys: SysOp::Open,
                class,
                errno,
            }
        })?;
        let st = rustix::fs::fstat(&fd).map_err(|e| FsError::os(SysOp::Fstat, e.raw_os_error()))?;
        // `expect` comes from `statx`; both devices use one encoding.
        let got = FileId {
            dev: statx::device_of_st_dev(st_dev(&st)),
            ino: st_ino(&st),
        };
        if got != expect {
            return Err(FsError::identity_changed());
        }
        let own = rustix::fs::statx(
            &fd,
            c"",
            AtFlags::EMPTY_PATH | AtFlags::NO_AUTOMOUNT,
            StatxFlags::MNT_ID,
        )
        .map_err(|e| FsError::os(SysOp::Fstat, e.raw_os_error()))?;
        if !StatxFlags::from_bits_retain(own.stx_mask).contains(StatxFlags::MNT_ID) {
            return Err(FsError::os(SysOp::Fstat, libc::ENOTSUP));
        }
        Ok(LinuxDir(Reader::new(FdSource::new(fd), own.stx_mnt_id)))
    }
}

/// An open, identity-verified directory. Dropping it closes the descriptor.
#[derive(Debug)]
pub struct LinuxDir(Reader<FdSource>);

impl DirReader for LinuxDir {
    fn read_batch(&mut self, out: &mut Listing, max: usize) -> Result<bool, FsError> {
        self.0.read_batch(out, max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: u32 = StatxFlags::TYPE
        .union(StatxFlags::INO)
        .union(StatxFlags::MNT_ID)
        .bits();

    #[test]
    fn capabilities_are_required() {
        assert_eq!(require(Ok(()), Ok(FULL)), Ok(()));
        for errno in [Errno::NOSYS, Errno::PERM, Errno::INVAL, Errno::ACCESS] {
            assert_eq!(
                require(Err(errno), Ok(FULL)),
                Err(Unavailable::Failed {
                    call: OPENAT2,
                    errno: errno.raw_os_error()
                })
            );
            assert_eq!(
                require(Ok(()), Err(errno)),
                Err(Unavailable::Failed {
                    call: STATX,
                    errno: errno.raw_os_error()
                })
            );
        }
        let old = FULL & !StatxFlags::MNT_ID.bits();
        assert_eq!(require(Ok(()), Ok(old)), Err(Unavailable::NoMountId));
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
    }
}
