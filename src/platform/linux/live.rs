//! Descriptor-bound metadata observations for live qualification on Linux
//! (`qualify::FileObserver`, docs/qualification.md *Linux*).
//!
//! * **Walk.** From `/`, each component is opened relative to its parent
//!   with the provider's `open_path` (`openat2(O_PATH | O_CLOEXEC,
//!   RESOLVE_NO_SYMLINKS)`: one component, never a link), admitted (a
//!   directory, not on autofs, no `STATX_ATTR_AUTOMOUNT`: opening it could
//!   mount a filesystem, so the walk stops with `MountCoverage`), then
//!   `"."` is opened `O_RDONLY | O_DIRECTORY`. The parent is closed before
//!   `"."` is opened: the walk holds the current directory and at most one
//!   next descriptor.
//! * **Identity.** `statx(fd, "", AT_EMPTY_PATH)` with the provider's
//!   request and metadata contract (`statx::meta_of`): the full device
//!   encoding, and a missing birth time stays the weak sentinel 0, which
//!   the anchors report as `WeakIdentity`.
//! * **Name confirmation.** Linux has no descriptor spelling query. A
//!   lookup is byte-exact unless the directory folds case, so a reviewed
//!   name is confirmed only where [`name_confirmed`] says the parent cannot
//!   fold case: a filesystem type in [`CASE_SENSITIVE`], or one in
//!   [`MAY_FOLD`] whose directory has `FS_CASEFOLD_FL` clear. Anything else
//!   is `NamespaceUnconfirmed`. `/proc/self/fd` link text is never used as
//!   identity evidence.
//! * **Boundaries.** A directory whose `STATX_MNT_ID` differs from its
//!   parent's, that has `STATX_ATTR_MOUNT_ROOT`, or that changes device is a
//!   boundary. Without a parent and without a reported mount-root attribute
//!   the status is unknown (`MountCoverage`), never "not a boundary".
//! * **Enumeration.** The provider's reader (`reader::Reader`): every
//!   `getdents64` error is surfaced (a removed directory is never an empty
//!   match) and entries are examined with `statx(AT_SYMLINK_NOFOLLOW |
//!   AT_NO_AUTOMOUNT)`; a child with another mount ID is a mount point.
//! * **Mounts.** `/proc/self/mountinfo` through the provider's bounded,
//!   strict reader; the key of a location is the ordered stack of mount
//!   IDs listed there. `statfs` `f_fsid` is filesystem-defined and unused.
//! * **Registry.** Replayed with the bound configuration reader, no probes.

use super::reader::{FdSource, Reader, Source};
use super::{open_admitted, open_path, statx};
use crate::platform::{ErrClass, FileId, FsError, Kind, Listing, Meta, Platform};
use crate::qualify::{Directory, FileObserver, MountKey, Mounts, Reason, RootBinding};
use crate::storage::AllocId;
use rustix::fd::OwnedFd;
use rustix::fs::{AtFlags, StatxAttributes, StatxFlags};
use rustix::io::Errno;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Default)]
pub struct Live;

/// Filesystem types (`statfs` `f_type`, include/uapi/linux/magic.h) whose
/// lookups never fold case: btrfs has no case-folding support.
/// XFS is absent on purpose: `mkfs.xfs -n version=ci` folds ASCII case for
/// a whole filesystem, which no flag on a directory reveals.
pub const CASE_SENSITIVE: &[(&str, u64)] = &[("btrfs", 0x9123_683e)];

/// Filesystem types that can fold case per directory and report it as
/// `FS_CASEFOLD_FL` through `FS_IOC_GETFLAGS`: ext2/3/4 (one magic), f2fs
/// and tmpfs (Linux 6.13 and later).
pub const MAY_FOLD: &[(&str, u64)] = &[
    ("ext4", 0xef53),
    ("f2fs", 0xf2f5_2010),
    ("tmpfs", 0x0102_1994),
];

/// `FS_CASEFOLD_FL` (include/uapi/linux/fs.h). `rustix::fs::IFlags` names
/// no such constant; the raw bit is kept with `from_bits_retain`.
pub const FS_CASEFOLD_FL: u32 = 0x4000_0000;

/// Whether a name looked up in a directory of filesystem type `fs_type`
/// is the stored spelling. `flags` are the directory's inode flags, `None`
/// when `FS_IOC_GETFLAGS` failed.
pub fn name_confirmed(fs_type: u64, flags: Option<u32>) -> bool {
    if CASE_SENSITIVE.iter().any(|&(_, t)| t == fs_type) {
        return true;
    }
    MAY_FOLD.iter().any(|&(_, t)| t == fs_type) && flags.is_some_and(|f| f & FS_CASEFOLD_FL == 0)
}

/// `f_type` is a signed or unsigned word depending on the architecture;
/// magic numbers are 32-bit.
#[allow(clippy::unnecessary_cast)]
fn fs_type(fd: &OwnedFd) -> Option<u64> {
    let fs = rustix::fs::fstatfs(fd).ok()?;
    Some(fs.f_type as u64 & 0xffff_ffff)
}

/// Decided on an open (non-`O_PATH`) directory before any name is looked
/// up in it.
pub(super) fn confirmable(dir: &OwnedFd) -> bool {
    let Some(t) = fs_type(dir) else {
        return false;
    };
    let flags = rustix::fs::ioctl_getflags(dir).ok().map(|f| f.bits());
    name_confirmed(t, flags)
}

fn error(e: Errno) -> Reason {
    match e {
        Errno::NOENT => Reason::Missing,
        Errno::LOOP | Errno::NOTDIR => Reason::KindChanged,
        _ => Reason::Unreadable(e.raw_os_error()),
    }
}

/// A reported errno; 0 (not an OS error) reads as `EIO`.
fn errno_reason(errno: i32) -> Reason {
    error(Errno::from_raw_os_error(if errno == 0 {
        libc::EIO
    } else {
        errno
    }))
}

/// A failed open or admission of the provider's helpers.
fn open_reason(e: FsError) -> Reason {
    match e.class {
        ErrClass::AutomountNotTriggered => Reason::MountCoverage,
        ErrClass::Changed if e.errno == 0 => Reason::Replaced,
        ErrClass::Changed => Reason::KindChanged,
        _ if e.errno == 0 => Reason::InspectionFailed,
        _ => errno_reason(e.errno),
    }
}

/// One `statx` of an open descriptor (`AT_EMPTY_PATH`).
struct Observed {
    meta: Meta,
    mnt_id: u64,
    /// `STATX_ATTR_MOUNT_ROOT`, when the kernel reports the attribute.
    mount_root: Option<bool>,
    automount: bool,
}

fn observe(fd: &OwnedFd) -> Result<Observed, Reason> {
    let x = rustix::fs::statx(
        fd,
        c"",
        AtFlags::EMPTY_PATH | AtFlags::NO_AUTOMOUNT,
        statx::REQUEST,
    )
    .map_err(error)?;
    let record = statx::Record::from(&x);
    let (meta, mnt_id) = statx::meta_of(&record).map_err(|e| errno_reason(e.errno))?;
    let mount_root = x
        .stx_attributes_mask
        .contains(StatxAttributes::MOUNT_ROOT)
        .then(|| x.stx_attributes.contains(StatxAttributes::MOUNT_ROOT));
    Ok(Observed {
        meta,
        mnt_id,
        mount_root,
        automount: record.automount_trigger(),
    })
}

/// Admits an `O_PATH` descriptor as a directory that opening cannot
/// mount (the provider's rule) and opens it read-only.
fn admit_and_open(at: OwnedFd) -> Result<OwnedFd, Reason> {
    let x = rustix::fs::statx(
        &at,
        c"",
        AtFlags::EMPTY_PATH | AtFlags::NO_AUTOMOUNT,
        StatxFlags::TYPE | StatxFlags::INO | StatxFlags::MNT_ID,
    )
    .map_err(error)?;
    let record = statx::Record::from(&x);
    let autofs = rustix::fs::fstatfs(&at)
        .map(|fs| super::is_autofs(&fs))
        .map_err(error)?;
    let expect = FileId {
        dev: statx::device(record.dev_major, record.dev_minor),
        ino: record.ino,
    };
    let mnt_id = super::admit(&record, autofs, expect).map_err(open_reason)?;
    open_admitted(&at, expect, mnt_id).map_err(open_reason)
}

/// Opens the directory `name` relative to `parent`, never following a
/// link or triggering an automount. `parent` is closed before the
/// directory itself is opened.
fn open_child(parent: OwnedFd, name: &OsStr) -> Result<OwnedFd, Reason> {
    let at = open_path(&parent, Path::new(name)).map_err(error)?;
    drop(parent);
    admit_and_open(at)
}

fn check(m: &Meta, expected: AllocId) -> Result<(), Reason> {
    if m.dev != expected.dev || m.ino != expected.ino {
        return Err(Reason::Replaced);
    }
    if m.btime == 0 || expected.weak() {
        return Err(Reason::WeakIdentity);
    }
    if m.btime != expected.btime {
        return Err(Reason::Replaced);
    }
    Ok(())
}

fn alloc(m: &Meta) -> AllocId {
    AllocId {
        dev: m.dev,
        ino: m.ino,
        btime: m.btime,
    }
}

/// Mount status of a directory observed after `parent` (if any).
fn boundary(parent: Option<&Observed>, child: &Observed) -> Option<bool> {
    if child.mount_root == Some(true) {
        return Some(true);
    }
    match parent {
        Some(p) => Some(p.mnt_id != child.mnt_id || p.meta.dev != child.meta.dev),
        None => child.mount_root,
    }
}

struct Walked {
    fd: OwnedFd,
    observed: Observed,
    boundary: Option<bool>,
    /// The last component's spelling is confirmed (true for `/`).
    confirmed: bool,
}

fn walk(
    path: &Path,
    anchors: &[(PathBuf, AllocId)],
    mut parents: Option<&mut Vec<AllocId>>,
    stop: &dyn Fn() -> bool,
) -> Result<Walked, Reason> {
    let mut components = path.components();
    if components.next() != Some(Component::RootDir) {
        return Err(Reason::UnobservedContext);
    }
    let mut fd = admit_and_open(open_path(rustix::fs::CWD, Path::new("/")).map_err(error)?)?;
    let mut current = observe(&fd)?;
    let mut prefix = PathBuf::from("/");
    if let Some((_, expected)) = anchors.iter().find(|(p, _)| p == &prefix) {
        check(&current.meta, *expected)?;
    }
    let mut parent: Option<Observed> = None;
    let mut confirmed = true;
    for c in components {
        if stop() {
            return Err(Reason::Cancelled);
        }
        let Component::Normal(name) = c else {
            return Err(Reason::UnobservedContext);
        };
        if current.meta.kind != Kind::Dir {
            return Err(Reason::KindChanged);
        }
        if let Some(ids) = parents.as_mut() {
            ids.push(alloc(&current.meta));
        }
        confirmed = confirmable(&fd);
        fd = open_child(fd, name)?;
        prefix.push(name);
        let next = observe(&fd)?;
        if next.automount {
            return Err(Reason::MountCoverage);
        }
        if parents.is_some() && !confirmed {
            return Err(Reason::NamespaceUnconfirmed);
        }
        // Defer the last binding to directory(), so a failed identity check
        // cannot hide the independently observed mount on this descriptor.
        if prefix != path
            && let Some((_, expected)) = anchors.iter().find(|(p, _)| *p == prefix)
        {
            check(&next.meta, *expected)?;
            if !confirmed {
                return Err(Reason::NamespaceUnconfirmed);
            }
        }
        parent = Some(std::mem::replace(&mut current, next));
    }
    let boundary = boundary(parent.as_ref(), &current);
    Ok(Walked {
        fd,
        observed: current,
        boundary,
        confirmed,
    })
}

/// Reads at most `limit` entries; a further entry is `IncompleteWalk`.
fn enumerate<S: Source>(
    reader: &mut Reader<S>,
    path: &Path,
    limit: usize,
    children: &mut BTreeMap<Vec<u8>, Meta>,
    stop: &dyn Fn() -> bool,
) -> Result<(), (Reason, PathBuf)> {
    const BATCH: usize = 256;
    let mut listing = Listing::default();
    loop {
        if stop() {
            return Err((Reason::Cancelled, path.to_owned()));
        }
        listing.clear();
        let room = limit.saturating_add(1).saturating_sub(children.len());
        let more = reader.read_batch(&mut listing, room.clamp(1, BATCH));
        for e in listing.entries() {
            let name = listing.name(e);
            if children.len() >= limit {
                // The retained prefix already reaches the reviewed count.
                // The unexamined name itself might have existed before.
                return Err((Reason::IncompleteWalk, path.to_owned()));
            }
            if let Some(err) = e.error {
                let child = path.join(OsStr::from_bytes(name));
                // An entry vanished between getdents64 and statx. It may
                // be a new name.
                return Err(if err.errno == libc::ENOENT {
                    (Reason::DirectoryChanged, child)
                } else {
                    (errno_reason(err.errno), child)
                });
            }
            if children.insert(name.to_vec(), e.meta).is_some() {
                return Err((Reason::DirectoryChanged, path.to_owned()));
            }
        }
        match more {
            Ok(true) => {}
            Ok(false) => return Ok(()),
            // A directory removed while it is read is surfaced, never an
            // empty or complete match.
            Err(e) => return Err((errno_reason(e.errno), path.to_owned())),
        }
    }
}

impl FileObserver for Live {
    fn root_binding(&self, path: &Path, stop: &dyn Fn() -> bool) -> Result<RootBinding, Reason> {
        let mut parents = Vec::new();
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            return Err(Reason::RootUnresolved);
        };
        let w = walk(parent, &[], Some(&mut parents), stop)?;
        parents.push(alloc(&w.observed.meta));
        if stop() {
            return Err(Reason::Cancelled);
        }
        let x = rustix::fs::statx(
            &w.fd,
            name,
            AtFlags::SYMLINK_NOFOLLOW | AtFlags::NO_AUTOMOUNT,
            statx::REQUEST,
        )
        .map_err(error)?;
        let record = statx::Record::from(&x);
        let (mut entry, mnt_id) = statx::meta_of(&record).map_err(|e| errno_reason(e.errno))?;
        // A bind-mounted file is a mount point too.
        entry.mount_point = mnt_id != w.observed.mnt_id || record.automount_trigger();
        if entry.kind == Kind::Dir {
            if record.automount_trigger() {
                return Err(Reason::MountCoverage);
            }
            let confirmed = confirmable(&w.fd);
            let parent_observed = w.observed;
            let child = open_child(w.fd, name).map_err(|r| {
                if r == Reason::Missing {
                    Reason::DirectoryChanged
                } else {
                    r
                }
            })?;
            if !confirmed {
                return Err(Reason::NamespaceUnconfirmed);
            }
            let observed = observe(&child)?;
            check(&observed.meta, alloc(&entry))?;
            entry.mount_point = boundary(Some(&parent_observed), &observed)
                .ok_or(Reason::MountCoverage)?
                || entry.mount_point;
        }
        Ok(RootBinding { parents, entry })
    }
    fn live_registry(&self, stop: &dyn Fn() -> bool) -> Option<crate::classify::RegistryContext> {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        if stop() {
            return None;
        }
        let resolved = crate::targets::resolve_observed(
            Platform::Linux,
            home,
            &|k| std::env::var_os(k),
            &super::config::observe,
            None,
            stop,
        );
        Some((&resolved).into())
    }
    fn mounts(&self) -> Result<Mounts, i32> {
        let table =
            super::mounts::table().map_err(|e| if e.errno == 0 { libc::EIO } else { e.errno })?;
        Ok(stacks(table.into_iter().map(|m| (m.mount_point, m.id))))
    }
    fn directory(
        &self,
        path: &Path,
        anchors: &[(PathBuf, AllocId)],
        list: Option<usize>,
        unit: bool,
        stop: &dyn Fn() -> bool,
    ) -> Result<Directory, Reason> {
        let w = walk(path, anchors, None, stop)?;
        let before = w.observed.meta;
        let binding = if let Some((_, expected)) = anchors.iter().find(|(p, _)| p == path) {
            check(&before, *expected).and(if w.confirmed {
                Ok(())
            } else {
                Err(Reason::NamespaceUnconfirmed)
            })
        } else {
            Ok(())
        };
        if unit && w.boundary == Some(true) {
            return Ok(Directory {
                meta: before,
                boundary: w.boundary,
                partial: binding.err().map(|r| (r, path.to_owned())),
                children: BTreeMap::new(),
            });
        }
        binding?;
        let mut children = BTreeMap::new();
        let partial = match list {
            None => None,
            Some(limit) => {
                let mut reader = Reader::new(FdSource::new(w.fd), w.observed.mnt_id);
                enumerate(&mut reader, path, limit, &mut children, stop)
                    .and_then(|()| {
                        let after = observe(reader.source().fd())
                            .map_err(|r| (r, path.to_owned()))?
                            .meta;
                        if before.mtime != after.mtime || before.ctime != after.ctime {
                            return Err((Reason::DirectoryChanged, path.to_owned()));
                        }
                        Ok(())
                    })
                    .err()
            }
        };
        Ok(Directory {
            partial,
            meta: before,
            children,
            boundary: w.boundary,
        })
    }
}

/// Mount keys from `(mount point, mount ID)` records in table order: a
/// stacked mount adds its ID to the location's key.
pub fn stacks(records: impl IntoIterator<Item = (Vec<u8>, u64)>) -> Mounts {
    let mut grouped: BTreeMap<PathBuf, Vec<u64>> = BTreeMap::new();
    for (point, id) in records {
        grouped
            .entry(PathBuf::from(std::ffi::OsString::from_vec(point)))
            .or_default()
            .push(id);
    }
    grouped
        .into_iter()
        .map(|(p, ids)| (p, MountKey::stack(ids)))
        .collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::disallowed_methods)] // Disposable tempfile fixtures only.
    use super::super::reader::Pending;
    use super::*;
    use std::collections::VecDeque;
    use std::ffi::{CStr, CString};
    use std::fs;
    use std::os::unix::fs::symlink;

    fn id(path: &Path) -> AllocId {
        let x = rustix::fs::statx(
            rustix::fs::CWD,
            path,
            AtFlags::SYMLINK_NOFOLLOW | AtFlags::NO_AUTOMOUNT,
            statx::REQUEST,
        )
        .unwrap();
        alloc(&statx::meta_of(&statx::Record::from(&x)).unwrap().0)
    }

    /// Anchors for `path` and every ancestor, as a scan would record them.
    fn anchors(path: &Path) -> Vec<(PathBuf, AllocId)> {
        path.ancestors().map(|p| (p.to_owned(), id(p))).collect()
    }

    /// A temporary directory in which this observer confirms every name and
    /// reads a birth time along the whole path (ext4, the qualified
    /// configuration), or `None` with a message. Elsewhere (no birth times,
    /// or XFS, ZFS and overlayfs, whose names are never confirmed) these
    /// tests cannot expect matches; `SWEEP_LIVE_FIXTURES=required` (CI)
    /// turns the skip into a failure.
    fn fixture() -> Option<tempfile::TempDir> {
        let d = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(d.path()).unwrap();
        let unobservable = match Live.root_binding(&root, &|| false) {
            Ok(b) if b.parents.iter().any(AllocId::weak) => Reason::WeakIdentity,
            Ok(_) => return Some(d),
            Err(r @ (Reason::NamespaceUnconfirmed | Reason::WeakIdentity)) => r,
            Err(r) => panic!("{}: {r:?}", root.display()),
        };
        assert!(
            std::env::var_os("SWEEP_LIVE_FIXTURES").is_none_or(|v| v != "required"),
            "the temporary directory cannot be observed live: {unobservable:?}"
        );
        eprintln!("skipping: the temporary directory cannot be observed live ({unobservable:?})");
        None
    }

    fn tree() -> Option<(tempfile::TempDir, PathBuf)> {
        let d = fixture()?;
        let root = fs::canonicalize(d.path()).unwrap();
        fs::create_dir_all(root.join("a/b")).unwrap();
        fs::write(root.join("a/b/file"), b"x").unwrap();
        fs::create_dir(root.join("a/b/sub")).unwrap();
        Some((d, root))
    }

    #[test]
    fn anchored_directories_match_and_list() {
        let Some((_d, root)) = tree() else { return };
        let path = root.join("a/b");
        let anchors = anchors(&path);
        let dir = Live
            .directory(&path, &anchors, Some(2), true, &|| false)
            .unwrap();
        assert!(dir.partial.is_none(), "{:?}", dir.partial);
        assert_eq!(dir.boundary, Some(false));
        assert_eq!(alloc(&dir.meta), id(&path));
        let names: Vec<_> = dir.children.keys().cloned().collect();
        assert_eq!(names, [b"file".to_vec(), b"sub".to_vec()]);
        assert_eq!(
            alloc(&dir.children[&b"file".to_vec()]),
            id(&path.join("file"))
        );
        assert!(!dir.children[&b"sub".to_vec()].mount_point);
        // Without a listing only the binding is examined.
        let bound = Live
            .directory(&path, &anchors, None, true, &|| false)
            .unwrap();
        assert!(bound.children.is_empty() && bound.partial.is_none());
    }

    #[test]
    fn a_replaced_directory_is_replaced() {
        let Some((_d, root)) = tree() else { return };
        let path = root.join("a/b");
        let anchors = anchors(&path);
        fs::rename(&path, root.join("a/old")).unwrap();
        fs::create_dir(&path).unwrap();
        let e = Live.directory(&path, &anchors, Some(4), true, &|| false);
        // The final anchor is checked after the walk, before listing.
        assert!(matches!(e, Err(Reason::Replaced)), "{e:?}");
        // An ancestor replaced on the path fails the walk itself.
        let deeper = path.join("x");
        fs::create_dir(&deeper).unwrap();
        let mut stale = anchors.clone();
        stale.insert(0, (deeper.clone(), id(&deeper)));
        assert!(matches!(
            Live.directory(&deeper, &stale, None, true, &|| false),
            Err(Reason::Replaced)
        ));
    }

    #[test]
    fn a_link_inserted_in_the_path_is_a_kind_change() {
        let Some((_d, root)) = tree() else { return };
        let path = root.join("a/b");
        let anchors = anchors(&path);
        fs::rename(root.join("a"), root.join("moved")).unwrap();
        symlink(root.join("moved"), root.join("a")).unwrap();
        assert_eq!(
            Live.directory(&path, &anchors, Some(4), true, &|| false)
                .err(),
            Some(Reason::KindChanged)
        );
        assert_eq!(
            Live.root_binding(&path, &|| false).err(),
            Some(Reason::KindChanged)
        );
    }

    #[test]
    fn growth_beyond_the_reviewed_count_is_incomplete() {
        let Some((_d, root)) = tree() else { return };
        let path = root.join("a/b");
        let dir = Live
            .directory(&path, &anchors(&path), Some(1), true, &|| false)
            .unwrap();
        assert_eq!(dir.partial.map(|p| p.0), Some(Reason::IncompleteWalk));
        assert_eq!(dir.children.len(), 1, "the retained prefix is kept");
    }

    #[test]
    fn missing_entries_and_cancellation() {
        let Some((_d, root)) = tree() else { return };
        let gone = root.join("a/none");
        assert_eq!(
            Live.directory(&gone, &[], Some(1), true, &|| false).err(),
            Some(Reason::Missing)
        );
        assert_eq!(
            Live.directory(&root.join("a/b"), &[], Some(4), true, &|| true)
                .err(),
            Some(Reason::Cancelled)
        );
        assert_eq!(
            Live.directory(Path::new("relative"), &[], None, true, &|| false)
                .err(),
            Some(Reason::UnobservedContext)
        );
    }

    /// The root binding records the full ancestry and the entry, for a
    /// directory and for a file.
    #[test]
    fn root_bindings_record_ancestry() {
        let Some((_d, root)) = tree() else { return };
        for path in [root.join("a/b"), root.join("a/b/file")] {
            let b = Live.root_binding(&path, &|| false).unwrap();
            let expected: Vec<_> = path
                .ancestors()
                .skip(1)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .map(id)
                .collect();
            assert_eq!(b.parents, expected);
            assert_eq!(alloc(&b.entry), id(&path));
            assert!(!b.entry.mount_point);
        }
        assert_eq!(
            Live.root_binding(&root.join("a/none"), &|| false).err(),
            Some(Reason::Missing)
        );
    }

    #[test]
    fn missing_birth_time_is_weak_identity() {
        let m = Meta {
            dev: 1,
            ino: 2,
            btime: 0,
            ..Meta::default()
        };
        let strong = AllocId {
            dev: 1,
            ino: 2,
            btime: 3,
        };
        assert_eq!(check(&m, strong), Err(Reason::WeakIdentity));
        assert_eq!(check(&Meta { btime: 3, ..m }, strong), Ok(()));
        assert_eq!(
            check(&Meta { btime: 3, ..m }, AllocId { btime: 0, ..strong }),
            Err(Reason::WeakIdentity)
        );
        assert_eq!(
            check(&Meta { btime: 4, ..m }, strong),
            Err(Reason::Replaced)
        );
        assert_eq!(check(&Meta { ino: 9, ..m }, strong), Err(Reason::Replaced));
        // The provider's conversion never substitutes another time.
        let mut r = statx::tests::record(Kind::Dir, 2);
        r.mask &= !StatxFlags::BTIME.bits();
        let meta = statx::meta_of(&r).unwrap().0;
        assert_eq!(check(&meta, strong), Err(Reason::Replaced));
        assert_eq!(
            check(
                &meta,
                AllocId {
                    dev: meta.dev,
                    ..strong
                }
            ),
            Err(Reason::WeakIdentity)
        );
    }

    #[test]
    fn name_confirmation_table() {
        let ext4 = 0xef53;
        assert!(name_confirmed(ext4, Some(0)));
        assert!(!name_confirmed(ext4, Some(FS_CASEFOLD_FL)));
        assert!(
            !name_confirmed(ext4, None),
            "unreadable flags never confirm"
        );
        assert!(name_confirmed(0x9123_683e, None), "btrfs never folds");
        assert!(!name_confirmed(0x5846_5342, Some(0)), "XFS may fold ASCII");
        assert!(!name_confirmed(0x6969, Some(0)), "NFS is unqualified");
        assert!(name_confirmed(0x0102_1994, Some(0)));
        assert!(!name_confirmed(0x0102_1994, Some(FS_CASEFOLD_FL | 0x10)));
        // The raw bit is the kernel's, not a rustix name for another flag.
        assert_eq!(
            rustix::fs::IFlags::from_bits_retain(FS_CASEFOLD_FL).bits(),
            1 << 30
        );
    }

    #[test]
    fn boundaries_need_a_signal() {
        let o = |mnt_id, dev, mount_root| Observed {
            meta: Meta {
                dev,
                ..Meta::default()
            },
            mnt_id,
            mount_root,
            automount: false,
        };
        assert_eq!(boundary(Some(&o(1, 1, None)), &o(1, 1, None)), Some(false));
        assert_eq!(boundary(Some(&o(1, 1, None)), &o(2, 1, None)), Some(true));
        assert_eq!(boundary(Some(&o(1, 1, None)), &o(1, 2, None)), Some(true));
        assert_eq!(
            boundary(Some(&o(1, 1, None)), &o(1, 1, Some(true))),
            Some(true)
        );
        assert_eq!(boundary(None, &o(1, 1, None)), None);
        assert_eq!(boundary(None, &o(1, 1, Some(false))), Some(false));
    }

    #[test]
    fn mount_keys_are_stacks_of_ids() {
        let m = stacks([
            (b"/".to_vec(), 22),
            (b"/dev/shm".to_vec(), 26),
            (b"/dev/shm".to_vec(), 40),
        ]);
        assert_eq!(m.len(), 2);
        assert_eq!(m[Path::new("/dev/shm")], MountKey::stack(vec![26, 40]));
        let live = Live.mounts().unwrap();
        assert!(live.contains_key(Path::new("/")));
        assert!(live.contains_key(Path::new("/proc")));
    }

    type Fill = Result<Vec<&'static str>, Errno>;

    /// Scripted `getdents64` fills; `vanished` names fail their `statx`.
    #[derive(Debug, Default)]
    struct Fake {
        fills: VecDeque<Fill>,
        vanished: Vec<&'static str>,
    }

    impl Source for Fake {
        fn fill(&mut self, out: &mut Pending) -> Result<bool, Errno> {
            match self.fills.pop_front() {
                None => Ok(false),
                Some(Err(e)) => Err(e),
                Some(Ok(names)) => {
                    for n in names {
                        out.push(&CString::new(n).unwrap(), Kind::File);
                    }
                    Ok(true)
                }
            }
        }

        fn stat(&self, name: &CStr) -> Result<statx::Record, Errno> {
            if self
                .vanished
                .iter()
                .any(|v| v.as_bytes() == name.to_bytes())
            {
                return Err(Errno::NOENT);
            }
            Ok(statx::tests::record(
                Kind::File,
                name.to_bytes().len() as u64,
            ))
        }
    }

    type Listed = (BTreeMap<Vec<u8>, Meta>, Result<(), (Reason, PathBuf)>);

    fn list(fake: Fake, limit: usize) -> Listed {
        let mut reader = Reader::new(fake, statx::tests::MNT);
        let mut children = BTreeMap::new();
        let r = enumerate(&mut reader, Path::new("/d"), limit, &mut children, &|| {
            false
        });
        (children, r)
    }

    #[test]
    fn a_child_vanishing_before_its_examination_changes_the_directory() {
        let (children, r) = list(
            Fake {
                fills: VecDeque::from([Ok(vec!["a", "bb", "ccc"])]),
                vanished: vec!["bb"],
            },
            8,
        );
        assert_eq!(r, Err((Reason::DirectoryChanged, PathBuf::from("/d/bb"))));
        assert_eq!(children.len(), 1);
    }

    /// A directory removed while it is read is surfaced and never a match
    /// (rustix's `Dir` would report this `ENOENT` as the end).
    #[test]
    fn a_directory_removed_during_enumeration_is_never_a_match() {
        for fills in [
            VecDeque::from([Err(Errno::NOENT)]),
            VecDeque::from([Ok(vec!["a"]), Err(Errno::NOENT)]),
        ] {
            let (_, r) = list(
                Fake {
                    fills,
                    vanished: vec![],
                },
                8,
            );
            assert_eq!(r, Err((Reason::Missing, PathBuf::from("/d"))));
        }
        let (children, r) = list(
            Fake {
                fills: VecDeque::from([Ok(vec!["a"]), Ok(vec!["b"])]),
                vanished: vec![],
            },
            2,
        );
        assert_eq!((children.len(), r), (2, Ok(())));
    }
}
