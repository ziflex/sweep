//! macOS implementation of [`Provider`].
//!
//! The provider only reads metadata through `realpath`, `lstat`, `open(O_RDONLY |
//! O_DIRECTORY | O_NOFOLLOW_ANY)`, `fstat`, `readdir` + `fstatat` or
//! `getattrlistbulk`, no-follow `getattrlistat`, `statfs`, `getfsstat`.
//!
//! **Identity-verified traversal.** A directory is opened by path with
//! `O_NOFOLLOW_ANY` (no symbolic link allowed in *any* component; roots are
//! resolved beforehand, so legitimate paths contain none) and `O_DIRECTORY`
//! (a regular file can never be opened, so file contents are never read).
//! The opened descriptor is then `fstat`ed and must have the `(dev, ino)`
//! recorded when the directory was discovered; otherwise the directory was
//! replaced in between and the read is refused with [`ErrClass::Changed`].
//! Entries are examined relative to that descriptor (`fstatat` /
//! `getattrlistbulk`), so a concurrent rename of an ancestor cannot redirect
//! the metadata reads.
//!
//! The private removal adapter is independent of the provider. Its one
//! mutation requires a consumed executor step. See docs/execution.md.

mod attributes;
mod bulk;
mod capacity;
pub mod config;
pub mod live;
mod pipe_name;
pub mod processes;
#[cfg(all(target_arch = "aarch64", target_os = "macos"))]
pub(crate) mod removal;
mod volumes;

pub use capacity::important_capacity;
pub use volumes::{volume_of, volumes};

use super::{
    DirReader, ErrClass, FileId, FsError, Kind, Listing, Meta, Provider, Resolved, RootEvidence,
    SpecialEvidence, SysOp,
};
use rustix::fs::{AtFlags, Dir, Mode, OFlags, Stat};
use std::collections::HashMap;
use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

pub use super::DarwinBackend as Backend;

/// Mount points known when the provider was created, grouped by the
/// directory that contains them.
///
/// `st_dev` alone does not reveal every boundary: the volumes of an APFS
/// volume group (for example `/System/Volumes/Data` under the sealed system
/// volume) report the *same* `st_dev` to `lstat`/`fstatat`, although they are
/// separate mounts. `getattrlistbulk` flags such entries with
/// `DIR_MNTSTATUS_MNTPOINT`; the `fstatat` backend consults this table.
#[derive(Debug, Default)]
struct MountTable {
    by_parent: HashMap<PathBuf, Vec<OsString>>,
}

impl MountTable {
    fn snapshot() -> MountTable {
        let mut by_parent: HashMap<PathBuf, Vec<OsString>> = HashMap::new();
        for v in volumes().unwrap_or_default() {
            if let (Some(parent), Some(name)) = (v.mount_point.parent(), v.mount_point.file_name())
            {
                by_parent
                    .entry(parent.to_path_buf())
                    .or_default()
                    .push(name.to_os_string());
            }
        }
        MountTable { by_parent }
    }
}

/// The macOS provider.
///
/// The mount table is captured by [`Darwin::new`]; filesystems mounted later
/// are still detected by a change of `st_dev` (and, with the bulk backend, by
/// the kernel's mount status), but not volume-group members that share it.
#[derive(Debug, Clone)]
pub struct Darwin {
    backend: Backend,
    mounts: Arc<MountTable>,
}

impl Default for Darwin {
    fn default() -> Darwin {
        Darwin::new(Backend::default())
    }
}

impl Darwin {
    pub fn new(backend: Backend) -> Darwin {
        Darwin {
            backend,
            mounts: Arc::new(MountTable::snapshot()),
        }
    }

    pub fn backend(&self) -> Backend {
        self.backend
    }
}

fn errno_of(e: rustix::io::Errno) -> i32 {
    e.raw_os_error()
}

pub(crate) fn meta_from_stat(st: &Stat) -> Meta {
    let fmt = u32::from(st.st_mode) & libc::S_IFMT as u32;
    let kind = match fmt {
        x if x == libc::S_IFREG as u32 => Kind::File,
        x if x == libc::S_IFDIR as u32 => Kind::Dir,
        x if x == libc::S_IFLNK as u32 => Kind::Symlink,
        _ => Kind::Other,
    };
    let ts = |s: i64, ns: i64| {
        if s == 0 && ns == 0 {
            0
        } else {
            s.saturating_mul(1_000_000_000).saturating_add(ns)
        }
    };
    Meta {
        kind,
        mode: (u32::from(st.st_mode) & 0o7777) as u16,
        mode_missing: false,
        dev: u64::from(st.st_dev as u32),
        ino: st.st_ino,
        nlink: u32::from(st.st_nlink),
        size: st.st_size.max(0) as u64,
        allocated: (st.st_blocks.max(0) as u64).saturating_mul(512),
        mtime: ts(st.st_mtime, st.st_mtime_nsec),
        atime: ts(st.st_atime, st.st_atime_nsec),
        ctime: ts(st.st_ctime, st.st_ctime_nsec),
        btime: ts(st.st_birthtime, st.st_birthtime_nsec),
        epoch_birth: false,
        mount_point: false,
    }
}

pub(super) fn special_from_stat(st: &Stat) -> SpecialEvidence {
    match st.st_mode & libc::S_IFMT {
        libc::S_IFIFO => SpecialEvidence::Fifo,
        libc::S_IFSOCK => SpecialEvidence::Socket,
        _ => SpecialEvidence::None,
    }
}

fn kind_from_dtype(t: rustix::fs::FileType) -> Kind {
    use rustix::fs::FileType as T;
    match t {
        T::RegularFile => Kind::File,
        T::Directory => Kind::Dir,
        T::Symlink => Kind::Symlink,
        T::Unknown => Kind::Unknown,
        _ => Kind::Other,
    }
}

/// The stored spelling of the final component of `path`, a non-directory
/// that is not a symbolic link (case- and normalisation-insensitive APFS
/// accepts other spellings).
///
/// For regular files, `realpath(3)` returns the stored name of the link
/// that was looked up, even with several hard links in one directory
/// (experiment in docs/accounting.md). It follows a final symbolic link, so the answer is
/// accepted only if it names the same object in the same directory;
/// otherwise (a concurrent replacement) the caller keeps the requested name.
fn entry_name(path: &Path) -> Option<(Vec<u8>, Meta, SpecialEvidence)> {
    let canon = std::fs::canonicalize(path).ok()?;
    if canon.parent() != path.parent() {
        return None;
    }

    let name = canon.file_name()?.as_bytes().to_vec();
    let (again, observed) = observed_lstat(&canon).ok()?;
    Some((name, again, observed))
}

// Keep the original stat for reporting if a follow-up cannot confirm it.
// A failed repeat lookup withholds evidence for removal or splitting.
fn corroborate_name(
    root: &mut Resolved,
    evidence: &mut RootEvidence,
    stored: Option<(Vec<u8>, Meta, SpecialEvidence)>,
) {
    let Some((name, again, observed)) = stored else {
        if evidence.special.identified() {
            evidence.special = SpecialEvidence::Unverified;
        }

        return;
    };
    let meta = &root.meta;
    evidence.special = evidence.special.reconcile(meta, observed, &again);

    if evidence.special == SpecialEvidence::Unverified {
        evidence.displaced.push((again.id(), again.btime));
    } else if again.id() == meta.id() && again.kind == meta.kind {
        root.name = Some(name);
    }
}

/// `lstat(path)`.
pub fn lstat(path: &Path) -> Result<Meta, FsError> {
    observed_lstat(path).map(|(meta, _)| meta)
}

fn observed_lstat(path: &Path) -> Result<(Meta, SpecialEvidence), FsError> {
    rustix::fs::lstat(path)
        .map(|s| (meta_from_stat(&s), special_from_stat(&s)))
        .map_err(|e| FsError::os(SysOp::Lstat, errno_of(e)))
}

fn observe_root(path: &Path, evidence: &mut RootEvidence) -> Result<Resolved, FsError> {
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
            let parent =
                std::fs::canonicalize(parent).map_err(|e| FsError::from_io(SysOp::Realpath, &e))?;
            parent.join(name)
        }
        _ => std::fs::canonicalize(&abs).map_err(|e| FsError::from_io(SysOp::Realpath, &e))?,
    };

    let (meta, special) = observed_lstat(&resolved)?;
    let parent = resolved
        .parent()
        .and_then(|p| lstat(p).ok())
        .map(|m| m.id());
    let name = resolved.file_name().map(|n| n.as_bytes().to_vec());
    evidence.special = special;
    let mut root = Resolved {
        path: resolved,
        meta,
        parent,
        name,
    };

    // realpath can name a sibling link of a FIFO. Apply the same check
    // to sockets, which also have no regular file data. Keep the requested
    // spelling for public lookup, which must never list a directory.
    let multiple = special.identified() && meta.nlink > 1;

    if !multiple && !matches!(meta.kind, Kind::Dir | Kind::Symlink) {
        let stored = entry_name(&root.path);
        corroborate_name(&mut root, evidence, stored);
    }

    // A direct root has no enclosing listing. Use the same no-follow
    // lookup as the directory reader, on the resolved parent only.
    let meta = &mut root.meta;

    if matches!(meta.kind, Kind::File | Kind::Dir)
        && meta.btime == 0
        && let (Some(dir), Some(raw)) = (root.path.parent(), root.name.as_ref())
        && let Ok(c) = std::ffi::CString::new(raw.as_slice())
        && let Ok(fd) = rustix::fs::open(
            dir,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW_ANY | OFlags::CLOEXEC,
            Mode::empty(),
        )
        && let Ok(st) = rustix::fs::fstat(&fd)
        && Some(meta_from_stat(&st).id()) == parent
    {
        attributes::corroborate(&fd, &c, meta);
    }

    Ok(root)
}

impl Provider for Darwin {
    type Dir = DarwinDir;

    fn resolve_root(&self, path: &Path) -> Result<Resolved, FsError> {
        observe_root(path, &mut RootEvidence::default())
    }

    fn resolve_root_for_scan(
        &self,
        path: &Path,
        stale: &dyn Fn() -> bool,
        evidence: &mut RootEvidence,
    ) -> Result<Resolved, FsError> {
        let mut root = observe_root(path, evidence)?;

        if evidence.special.identified() && root.meta.nlink > 1 {
            pipe_name::verify(&mut root, evidence, stale)?;
        }

        Ok(root)
    }

    fn lstat(&self, path: &Path) -> Result<Meta, FsError> {
        lstat(path)
    }

    fn open_dir(&self, path: &Path, expect: FileId) -> Result<DarwinDir, FsError> {
        let (fd, _) = verified_directory(path, expect)?;
        let mounts = self.mounts.by_parent.get(path).cloned().unwrap_or_default();
        match self.backend {
            Backend::Fstatat => {
                let dir = Dir::new(fd).map_err(|e| FsError::os(SysOp::Readdir, errno_of(e)))?;
                Ok(DarwinDir::Fstatat(FstatatDir { dir, mounts }))
            }
            Backend::Bulk => Ok(DarwinDir::Bulk(bulk::BulkDir::new(fd, mounts))),
        }
    }
}

fn verified_directory(path: &Path, expect: FileId) -> Result<(rustix::fd::OwnedFd, Meta), FsError> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW_ANY | OFlags::CLOEXEC;
    let fd = rustix::fs::open(path, flags, Mode::empty()).map_err(|e| {
        let errno = errno_of(e);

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
    let st = rustix::fs::fstat(&fd).map_err(|e| FsError::os(SysOp::Fstat, errno_of(e)))?;
    let current = meta_from_stat(&st);

    if current.id() != expect {
        return Err(FsError::identity_changed());
    }

    Ok((fd, current))
}

/// An open directory. Dropping it closes the descriptor.
#[derive(Debug)]
pub enum DarwinDir {
    Fstatat(FstatatDir),
    Bulk(bulk::BulkDir),
}

impl DirReader for DarwinDir {
    fn read_batch(&mut self, out: &mut Listing, max: usize) -> Result<bool, FsError> {
        match self {
            DarwinDir::Fstatat(d) => read_fstatat(d, out, max),
            DarwinDir::Bulk(b) => b.read_batch(out, max),
        }
    }
}

/// A directory read with `readdir` + `fstatat`.
#[derive(Debug)]
pub struct FstatatDir {
    dir: Dir,
    /// Names of entries that are mount points (usually empty).
    mounts: Vec<OsString>,
}

pub(crate) fn read_fstatat(
    d: &mut FstatatDir,
    out: &mut Listing,
    max: usize,
) -> Result<bool, FsError> {
    let FstatatDir { dir, mounts } = d;
    let mut n = 0;
    while n < max {
        let entry = match dir.read() {
            None => return Ok(false),
            Some(Err(e)) => return Err(FsError::os(SysOp::Readdir, errno_of(e))),
            Some(Ok(e)) => e,
        };
        let name = entry.file_name();
        let bytes = name.to_bytes();
        if bytes == b"." || bytes == b".." {
            continue;
        }
        let fd = dir
            .fd()
            .map_err(|e| FsError::os(SysOp::Readdir, errno_of(e)))?;
        match stat_entry(fd, name) {
            Ok((mut meta, special)) => {
                meta.mount_point =
                    meta.kind == Kind::Dir && mounts.iter().any(|m| m.as_bytes() == bytes);
                out.push_observed(bytes, meta, None, special);
            }
            Err(e) => {
                let kind = kind_from_dtype(entry.file_type());
                out.push(
                    bytes,
                    Meta {
                        kind,
                        ..Meta::default()
                    },
                    Some(e),
                );
            }
        }
        n += 1;
    }
    Ok(true)
}

/// Re-stat of one entry relative to an open directory (used by the bulk
/// backend for mount points).
pub(crate) fn fstatat_name(
    dirfd: impl rustix::fd::AsFd,
    name: &[u8],
) -> Result<(Meta, SpecialEvidence), FsError> {
    let c = std::ffi::CString::new(name).map_err(|_| FsError::os(SysOp::Lstat, libc::EINVAL))?;
    stat_entry(dirfd, &c)
}

fn stat_entry(
    fd: impl rustix::fd::AsFd,
    name: &std::ffi::CStr,
) -> Result<(Meta, SpecialEvidence), FsError> {
    let st = rustix::fs::statat(&fd, name, AtFlags::SYMLINK_NOFOLLOW)
        .map_err(|e| FsError::os(SysOp::Lstat, errno_of(e)))?;
    let mut meta = meta_from_stat(&st);
    if matches!(meta.kind, Kind::File | Kind::Dir) && meta.btime == 0 {
        attributes::corroborate(fd, name, &mut meta);
    }

    Ok((meta, special_from_stat(&st)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_or_contrary_followup_preserves_the_first_stat_only() {
        let meta = Meta {
            kind: Kind::Other,
            dev: 3,
            ino: 4,
            btime: 5,
            nlink: 1,
            ..Meta::default()
        };
        let replacement = Meta { ino: 7, ..meta };

        use SpecialEvidence::{Fifo, Socket};

        for (special, again, observed) in [
            (Fifo, None, Fifo),
            (Fifo, Some(replacement), Fifo),
            (Fifo, Some(meta), Fifo),
            (Socket, None, Socket),
            (Socket, Some(replacement), Socket),
            (Socket, Some(meta), Socket),
            (Socket, Some(meta), Fifo),
            (Fifo, Some(meta), Socket),
        ] {
            let mut root = Resolved {
                path: "/r/P".into(),
                name: Some(b"P".to_vec()),
                meta,
                parent: None,
            };
            let mut evidence = RootEvidence {
                special,
                ..RootEvidence::default()
            };

            corroborate_name(
                &mut root,
                &mut evidence,
                again.map(|m| (b"p".to_vec(), m, observed)),
            );
            assert_eq!(root.meta, meta);

            if again == Some(meta) && special == observed {
                assert_eq!(root.name.as_deref(), Some(b"p".as_slice()));
                assert_eq!(evidence.special, special);
                assert!(evidence.displaced.is_empty());
            } else {
                assert_eq!(root.name.as_deref(), Some(b"P".as_slice()));
                assert_eq!(evidence.special, SpecialEvidence::Unverified);
                assert_eq!(
                    evidence.displaced,
                    again.map(|m| (m.id(), m.btime)).as_slice()
                );
            }
        }
    }
}
