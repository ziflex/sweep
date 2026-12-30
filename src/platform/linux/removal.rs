//! The Linux native mutation boundary (LINUX.4): the only Linux code that
//! can remove a name. It has no arbitrary path or recursive primitive. The
//! shared executor (`execute::run`) drives it one consumed step at a time,
//! and every step allows at most one descriptor-relative `unlinkat`.
//!
//! **Account.** Construction refuses root, real IDs that differ from
//! effective IDs and any effective or permitted capability. The home
//! directory comes from the account database (`getpwuid_r`), never from
//! `$HOME`; its identity, including a creation time, is verified on an
//! `O_PATH` descriptor. Protect the configured path, the entry as scanned
//! and the resolved directory for the whole request.
//!
//! **Filesystem.** Every parent is opened like a provider directory
//! (`open_path`, `admit`, `open_admitted`: no symbolic link in any
//! component and no automount), then qualified before anything below it is
//! examined: `fstatfs` reports the ext4 magic, the mount table record for
//! the descriptor's mount ID is `ext4`, neither its per-mount nor its
//! superblock options include `ro`, and the directory is not case-folded
//! (the live observer's single inode-flags read).
//!
//! **Mounts.** An entry whose mount ID differs from its parent's, or that
//! reports `STATX_ATTR_MOUNT_ROOT` or an automount, is a boundary. A child
//! mount point listed in a directory is a boundary. A parent's mount ID is
//! checked against the scan and subsequent stamps. Check every name in
//! the mount table's visible views before allowing its removal.
//!
//! **Paths.** Linux has no `F_GETPATH`. A held descriptor is bound to its
//! reviewed path by resolving the path again (`O_PATH`,
//! `RESOLVE_NO_SYMLINKS`) and comparing device, inode and mount ID, when
//! the parent is first bound, immediately before the dispatch and after it.
//!
//! **Epoch creation times.** A zero creation time identifies an object
//! only as a reported epoch, as on images built with zeroed inode times.
//! Three things must hold together: the scan recorded that the provider
//! reported the zero for this exact object, which this adapter reads from
//! the scan again and never takes from preparation; the examination here
//! reports the zero in its own returned mask; and the object is on ext4,
//! where the kernel stamps each newly allocated inode with the current
//! time, so a replacement cannot report the epoch. A zero without a
//! reported creation time (`examined`) stays incomplete on every path.

use super::reader::{FdSource, Reader};
use super::{ADMIT, admit, is_autofs, live, mounts, open_admitted, open_path, stat_fd, statx};
use crate::execute::mount_paths::MountPaths;
use crate::execute::{
    Attempt, Backend, BindingCheck, CheckSource, Error, InspectionFailure, Observation, Protection,
    Request, Step, check, component, parent_id, permission_denied, reviewed_epoch_entry,
    same_entry,
};
use crate::platform::mountinfo::Mount;
use crate::platform::{ErrClass, FileId, FsError, Kind, Listing, Meta, SpecialEvidence};
use crate::scanner::CancelToken;
use crate::storage::{AllocId, Node, ScanResult};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fd::{AsFd, OwnedFd};
use rustix::fs::{AtFlags, CWD, StatxAttributes, StatxFlags};
use rustix::io::Errno;
use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, CString, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// `EXT4_SUPER_MAGIC`, shared with ext2 and ext3: the mount table tells
/// them apart.
const EXT4_MAGIC: u64 = 0xef53;

/// Fields every examined entry and directory must report. A missing link
/// count, timestamp or creation time is never read as 0.
const REQUIRED: StatxFlags = statx::REQUIRED.union(statx::COMPARISON_FIELDS);

/// Entries examined per membership batch.
const BATCH: usize = 256;

fn io(e: Errno) -> Error {
    Error::Io(e.raw_os_error())
}

/// A path open that met a symbolic link or a non-directory: the reviewed
/// spelling no longer leads to the reviewed directory.
fn open_failure(e: Errno) -> Error {
    match e {
        Errno::LOOP | Errno::NOTDIR => Error::Changed,
        e => io(e),
    }
}

/// A failed admission or `"."` open of the provider's helpers.
fn admission(e: FsError) -> Error {
    match e.class {
        ErrClass::AutomountNotTriggered => Error::Boundary,
        ErrClass::Changed => Error::Changed,
        _ if e.errno == 0 => Error::Internal,
        _ => Error::Io(e.errno),
    }
}

fn object(m: Meta) -> AllocId {
    AllocId {
        dev: m.dev,
        ino: m.ino,
        btime: m.btime,
    }
}

/// `f_type` is a signed or unsigned word depending on the architecture;
/// magic numbers are 32-bit.
#[allow(clippy::unnecessary_cast)]
fn magic(fs: &rustix::fs::StatFs) -> u64 {
    fs.f_type as u64 & 0xffff_ffff
}

/// One examination with the metadata contract applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Examined {
    meta: Meta,
    special: SpecialEvidence,
    mnt_id: u64,
    /// `STATX_ATTR_MOUNT_ROOT` or an automount trigger.
    mount_root: bool,
}

fn examined(r: &statx::Record) -> Result<Examined, Error> {
    if !StatxFlags::from_bits_retain(r.mask).contains(REQUIRED) {
        return Err(Error::Incomplete);
    }
    let (meta, mnt_id) = statx::meta_of(r).map_err(|_| Error::Incomplete)?;
    // The kernel sets these attributes only when they hold.
    let mount_root =
        StatxAttributes::from_bits_retain(r.attributes).contains(StatxAttributes::MOUNT_ROOT);
    Ok(Examined {
        meta,
        special: r.special(),
        mnt_id,
        mount_root: mount_root || r.automount_trigger(),
    })
}

/// The adapter's only examination: `name` relative to the open directory
/// `dir`, or `dir` itself for an empty name. It never follows a final
/// symbolic link or triggers an automount.
fn examine(dir: &OwnedFd, name: &CStr) -> Result<Examined, Error> {
    let at = if name.is_empty() {
        AtFlags::EMPTY_PATH
    } else {
        AtFlags::empty()
    };
    let x = rustix::fs::statx(
        dir,
        name,
        AtFlags::SYMLINK_NOFOLLOW | AtFlags::NO_AUTOMOUNT | at,
        statx::REQUEST,
    )
    .map_err(io)?;
    examined(&statx::Record::from(&x))
}

/// Opens, read-only, the directory `path` names relative to `dir`, as the
/// provider does: an `O_PATH` descriptor admitted with identity `file`
/// (never an automount), then `"."` relative to it. Returns its mount ID.
fn admitted(dir: impl AsFd, path: &Path, file: FileId) -> Result<(OwnedFd, u64), Error> {
    let at = open_path(dir, path).map_err(open_failure)?;
    let rec = statx::Record::from(&stat_fd(&at).map_err(io)?);
    let fs = rustix::fs::fstatfs(&at).map_err(io)?;
    let mnt_id = admit(&rec, is_autofs(&fs), file).map_err(admission)?;
    let fd = open_admitted(&at, file, mnt_id).map_err(admission)?;
    Ok((fd, mnt_id))
}

fn file_id(id: AllocId) -> FileId {
    FileId {
        dev: id.dev,
        ino: id.ino,
    }
}

/// What the scan recorded about a zero creation time, read from the scan
/// by this adapter for the exact object it is about to rely on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reviewed {
    /// The provider reported the zero as the epoch.
    Epoch,
    /// No such record: the zero is an unavailable creation time.
    Unreported,
}

impl Reviewed {
    fn recorded(reported: bool) -> Self {
        if reported {
            Reviewed::Epoch
        } else {
            Reviewed::Unreported
        }
    }

    /// A directory with a node: the evidence is its own flag.
    fn directory(n: Node<'_>) -> Self {
        Self::recorded(n.is_dir() && n.btime_ns() == 0 && n.epoch_birth())
    }

    /// The directory holding `n`: its node, or the scan's record for the
    /// directory above a tree root.
    fn parent(scan: &ScanResult, n: Node<'_>) -> Self {
        match n.parent() {
            Some(id) => Self::directory(scan.node(id)),
            None => Self::recorded(scan.root_parent_epoch(n.id(), 0)),
        }
    }
}

/// A weak identity may be opened or compared only with the scan's record.
fn reviewed_identity(expected: AllocId, reviewed: Reviewed) -> Result<(), Error> {
    if expected.weak() && reviewed != Reviewed::Epoch {
        return Err(Error::UnverifiedEpoch);
    }

    Ok(())
}

/// The live half: an examination that matched a weak identity must report
/// the zero itself. `examined` already refuses a record without a creation
/// time, so this cannot fail today; it keeps the rule local to each use.
fn reported_epoch(expected: AllocId, e: &Examined) -> Result<(), Error> {
    if expected.weak() && !(e.meta.epoch_birth && e.meta.btime == 0) {
        return Err(Error::UnverifiedEpoch);
    }

    Ok(())
}

/// Binds a held directory descriptor to its reviewed absolute path: the
/// path, resolved again without symbolic links, must lead to the same
/// device, inode and mount.
fn verify_path(fd: &OwnedFd, path: &Path) -> Result<(), Error> {
    let at = open_path(CWD, path).map_err(|e| match e {
        Errno::NOENT => Error::Changed,
        e => open_failure(e),
    })?;
    let now = statx::Record::from(&stat_fd(&at).map_err(io)?);
    let held = statx::Record::from(&stat_fd(fd).map_err(io)?);
    if !same_object(&now, &held) {
        return Err(Error::Changed);
    }
    Ok(())
}

fn same_object(a: &statx::Record, b: &statx::Record) -> bool {
    let complete = |r: &statx::Record| StatxFlags::from_bits_retain(r.mask).contains(ADMIT);
    complete(a)
        && complete(b)
        && (a.dev_major, a.dev_minor, a.ino, a.mnt_id)
            == (b.dev_major, b.dev_minor, b.ino, b.mnt_id)
}

/// Whether a directory with `fstatfs` magic `magic`, whose mount ID names
/// `mount` in the mount table, is on writable ext4.
fn writable_ext4(magic: u64, mount: Option<&Mount>) -> Result<(), Error> {
    let read_only = |options: &[u8]| options.split(|b| *b == b',').any(|o| o == b"ro");
    match mount {
        Some(m)
            if magic == EXT4_MAGIC
                && m.fs_type == b"ext4"
                && !m.read_only()
                && !read_only(&m.super_options) =>
        {
            Ok(())
        }
        _ => Err(Error::Boundary),
    }
}

/// Whether a reported epoch creation time can identify a directory with
/// `fstatfs` magic `magic` on `mount`: only on ext4, writable or not.
fn epoch_filesystem(magic: u64, mount: &Mount) -> Result<(), Error> {
    if magic == EXT4_MAGIC && mount.fs_type == b"ext4" {
        Ok(())
    } else {
        Err(Error::UnverifiedEpoch)
    }
}

/// An entry on another mount than its parent, or at a mount root or
/// automount point, is a boundary, whatever its kind.
fn same_mount(parent: u64, e: &Examined) -> Result<(), Error> {
    if e.mount_root || e.mnt_id != parent {
        return Err(Error::Boundary);
    }
    Ok(())
}

fn scanned_mount(observed: Option<u64>, live: u64) -> Result<(), Error> {
    match observed {
        None => Err(Error::Incomplete),
        Some(id) if id != live => Err(Error::MountChanged),
        Some(_) => Ok(()),
    }
}

/// A directory bound before must still be the directory bound then: on the
/// same mount, with the same stamp (our own removals update it).
fn parent_drift(previous: Option<Stamp>, current: Stamp) -> Result<(), Error> {
    match previous {
        Some(old) if old.mnt_id != current.mnt_id => Err(Error::MountChanged),
        Some(old) if old != current => Err(Error::Changed),
        _ => Ok(()),
    }
}

/// An ordinary account: not root, real IDs equal to effective IDs and no
/// capability in the effective or permitted set.
fn ordinary(uid: u32, euid: u32, gid: u32, egid: u32, capabilities: bool) -> bool {
    uid != 0 && uid == euid && gid == egid && !capabilities
}

fn ordinary_account() -> Result<(), Error> {
    use rustix::process::{getegid, geteuid, getgid, getuid};
    let caps = rustix::thread::capabilities(None).map_err(|_| Error::Protected)?;
    let held = !caps.effective.is_empty() || !caps.permitted.is_empty();
    if !ordinary(
        getuid().as_raw(),
        geteuid().as_raw(),
        getgid().as_raw(),
        getegid().as_raw(),
        held,
    ) {
        return Err(Error::Protected);
    }
    Ok(())
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
struct Stamp {
    mtime: i64,
    ctime: i64,
    mode: u16,
    mnt_id: u64,
}

fn stamp(e: Examined) -> Stamp {
    Stamp {
        mtime: e.meta.mtime,
        ctime: e.meta.ctime,
        mode: e.meta.mode,
        mnt_id: e.mnt_id,
    }
}

fn reviewed_stamp(n: Node<'_>, mnt_id: u64) -> Stamp {
    Stamp {
        mtime: n.mtime_ns(),
        ctime: n.ctime_ns(),
        mode: n.mode(),
        mnt_id,
    }
}

fn checked_entry(
    fd: &OwnedFd,
    name: &CStr,
    n: Node<'_>,
    mnt_id: u64,
    cancel: &CancelToken,
) -> Result<Examined, Error> {
    check(cancel)?;
    let e = examine(fd, name)?;
    same_mount(mnt_id, &e)?;

    if n.kind() != e.meta.kind
        || n.special() != e.special
        || n.object_id() != Some(object(e.meta))
        || n.mode() != e.meta.mode
    {
        return Err(Error::Changed);
    }

    // The entry lies in a directory already qualified as ext4, on its mount.
    let reviewed = if n.is_dir() {
        Reviewed::directory(n)
    } else {
        Reviewed::recorded(reviewed_epoch_entry(n))
    };

    reviewed_identity(object(e.meta), reviewed)?;
    reported_epoch(object(e.meta), &e)?;
    Ok(e)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChainCheck {
    EpochPreflight,
    Binding,
}

/// One fresh instance per request. Only the mount table watch survives a step.
pub(crate) struct Native {
    home_paths: Vec<PathBuf>,
    home_id: AllocId,
    parents: HashMap<AllocId, Stamp>,
    decrements: HashMap<AllocId, u32>,
    /// One indexed mount table per request, watched through its procfs descriptor.
    mounts: Option<(MountPaths, OwnedFd)>,
}

impl Native {
    #[cfg(not(test))]
    pub(crate) fn new() -> Result<Self, Error> {
        let uid = rustix::process::getuid().as_raw();
        Self::with_home(crate::platform::account::home(uid).ok_or(Error::Protected)?)
    }

    fn with_home(home: PathBuf) -> Result<Self, Error> {
        ordinary_account()?;
        if !home.is_absolute() {
            return Err(Error::Protected);
        }
        // A symlinked parent can change how the scanner names the final
        // link. Removing either link can make the account home unreachable.
        let entry = super::entry_path(&home).map_err(|_| Error::Protected)?;
        let resolved = std::fs::canonicalize(&entry).map_err(|_| Error::Protected)?;
        let fd = open_path(CWD, &resolved).map_err(|_| Error::Protected)?;
        let e = examine(&fd, c"").map_err(|_| Error::Protected)?;
        let home_id = object(e.meta);

        // The home is examined here and only ever protected, by device,
        // inode and path. A reported epoch creation time identifies it as
        // well as any other. An unreported one does not (`examine`).
        if e.meta.kind != Kind::Dir || reported_epoch(home_id, &e).is_err() {
            return Err(Error::Protected);
        }
        let mut home_paths = vec![home, entry, resolved];
        home_paths.dedup();
        Ok(Self {
            home_paths,
            home_id,
            parents: HashMap::new(),
            decrements: HashMap::new(),
            mounts: None,
        })
    }

    fn load_mounts(&mut self, cancel: &CancelToken) -> Result<(), Error> {
        if self.mounts.is_none() {
            let (table, fd) = mounts::watched_table().map_err(|_| Error::MountTable)?;
            self.mounts = Some((MountPaths::new(table, cancel)?, fd));
        }
        Ok(())
    }

    /// Before the first step, judge the root through the mount its parent
    /// had at scan time, as preparation judges its direct path.
    fn preflight_root(
        &mut self,
        scan: &ScanResult,
        n: Node<'_>,
        cancel: &CancelToken,
    ) -> Result<(), InspectionFailure> {
        let path = n.path();
        let parent = path.parent().ok_or(Error::Protected)?;
        let mount = scan.parent_mount(n).ok_or(Error::Incomplete)?;
        self.load_mounts(cancel)?;
        self.mount_paths()?
            .verify_root(mount, parent, &path, &self.home_paths, cancel)?;

        // An unsupported epoch anywhere vetoes the whole selection. Check
        // all such ancestors now, without caching a successful binding.
        let mut source = CheckSource::Entry;
        self.verify_chain(
            scan,
            n,
            parent,
            &mut source,
            ChainCheck::EpochPreflight,
            cancel,
        )
        .map_err(|error| InspectionFailure { source, error })
    }

    // A procfs mountinfo descriptor signals namespace changes with POLLPRI.
    // Stop on an event or a failed poll. Never reuse a table after an event.
    fn mount_paths(&self) -> Result<&MountPaths, Error> {
        let (paths, watch) = self.mounts.as_ref().ok_or(Error::MountMapping)?;
        let mut fds = [PollFd::new(watch, PollFlags::PRI)];
        match poll(&mut fds, Some(&Timespec::default())) {
            Ok(0) => Ok(paths),
            Ok(_) => Err(Error::MountChanged),
            Err(_) => Err(Error::MountMapping),
        }
    }

    /// Rejects a directory that is not on writable local ext4 or is
    /// case-folded, before any name is looked up in it.
    fn qualify(&self, fd: &OwnedFd, mnt_id: u64, dev: u64) -> Result<(), Error> {
        let fs = rustix::fs::fstatfs(fd).map_err(io)?;
        if magic(&fs) != EXT4_MAGIC || !live::confirmable(fd) {
            return Err(Error::Boundary);
        }
        let m = self
            .mount_paths()?
            .record(mnt_id)
            .ok_or(Error::MountMapping)?;
        if statx::device(m.major, m.minor) != dev {
            return Err(Error::MountMapping);
        }
        writable_ext4(magic(&fs), Some(m))
    }

    /// An ancestor identified by a reported epoch: on ext4 by `fstatfs`
    /// and by the mount table record of its own mount and device. Nothing
    /// is removed from it, so a read-only mount is acceptable.
    fn on_ext4(&self, fd: &OwnedFd, mnt_id: u64, dev: u64) -> Result<(), Error> {
        let fs = rustix::fs::fstatfs(fd).map_err(io)?;
        let m = self
            .mount_paths()?
            .record(mnt_id)
            .ok_or(Error::MountMapping)?;

        if statx::device(m.major, m.minor) != dev {
            return Err(Error::MountMapping);
        }

        epoch_filesystem(magic(&fs), m)
    }

    #[cfg(not(test))]
    fn current_account(&self) -> Result<Self, Error> {
        Self::new()
    }

    fn verify_account(&self) -> Result<(), Error> {
        let current = self.current_account()?;

        if current.home_id != self.home_id || current.home_paths != self.home_paths {
            return Err(Error::Protected);
        }

        Ok(())
    }

    fn open_parent(
        &mut self,
        path: &Path,
        expected: AllocId,
        reviewed: Reviewed,
        parent_mount: Option<u64>,
        cancel: &CancelToken,
    ) -> Result<(OwnedFd, Stamp), Error> {
        reviewed_identity(expected, reviewed)?;
        check(cancel)?;
        let (fd, mnt_id) = admitted(CWD, path, file_id(expected))?;
        scanned_mount(parent_mount, mnt_id)?;
        check(cancel)?;
        let e = examine(&fd, c"")?;
        if e.meta.kind != Kind::Dir || object(e.meta) != expected || e.mnt_id != mnt_id {
            return Err(Error::Changed);
        }

        // `qualify` below requires ext4 for every parent, epoch or not.
        reported_epoch(expected, &e)?;
        check(cancel)?;
        verify_path(&fd, path)?;
        check(cancel)?;
        self.load_mounts(cancel)?;
        self.qualify(&fd, mnt_id, expected.dev)?;
        let current = stamp(e);
        parent_drift(self.parents.get(&expected).copied(), current)?;
        Ok((fd, current))
    }

    fn bind(
        &mut self,
        scan: &ScanResult,
        n: Node<'_>,
        purpose: BindingCheck,
        source: &mut CheckSource,
        cancel: &CancelToken,
    ) -> Result<Binding, Error> {
        let path = n.path();
        let parent = path.parent().ok_or(Error::Protected)?;
        let raw = path.file_name().ok_or(Error::Protected)?.as_bytes();
        if !path.is_absolute()
            || !component(raw)
            || Protection::Linux.protected(&path)
            || self.home_paths.iter().any(|home| home.starts_with(&path))
            || n.object_id() == Some(self.home_id)
        {
            return Err(Error::Protected);
        }
        let name = CString::new(raw).map_err(|_| Error::Changed)?;
        *source = CheckSource::Enclosing(n.parent());
        let expected = parent_id(scan, n)?;
        let (fd, current) = self.open_parent(
            parent,
            expected,
            Reviewed::parent(scan, n),
            scan.parent_mount(n),
            cancel,
        )?;
        let first_binding = !self.parents.contains_key(&expected);

        if first_binding && purpose == BindingCheck::Verify {
            return Err(Error::Incomplete);
        }

        if first_binding || purpose == BindingCheck::Verify {
            self.verify_chain(scan, n, parent, source, ChainCheck::Binding, cancel)?;
        }
        *source = CheckSource::Entry;
        let m = checked_entry(&fd, &name, n, current.mnt_id, cancel)?;
        self.mount_paths()?
            .verify(current.mnt_id, &path, &self.home_paths, cancel)?;
        let mut changed = false;

        if n.is_dir() {
            // The listing may have seen another mount even when the
            // enclosing directory has stayed put. Check empty trees too.
            scanned_mount(scan.directory_mount(n.id()), m.mnt_id)?;

            let expected_dir = if purpose != BindingCheck::Enter {
                self.parents
                    .get(&object(m.meta))
                    .copied()
                    .ok_or(Error::Incomplete)?
            } else {
                reviewed_stamp(n, current.mnt_id)
            };

            check(cancel)?;
            let rel = Path::new(OsStr::from_bytes(name.to_bytes()));
            let (child, mnt_id) = admitted(&fd, rel, file_id(object(m.meta)))?;
            if mnt_id != current.mnt_id {
                return Err(Error::Boundary);
            }
            check(cancel)?;
            let opened = examine(&child, c"")?;
            if object(opened.meta) != object(m.meta) || stamp(opened) != stamp(m) {
                return Err(Error::Changed);
            }
            // Even an empty directory can fold case when its parent does
            // not. Check before both the initial and the final listing.
            check(cancel)?;
            self.qualify(&child, mnt_id, m.meta.dev)?;

            if stamp(m) != expected_dir {
                // Keep every mount, account and ancestry check even though
                // the changed folder will not receive a removal call.
                if purpose == BindingCheck::Verify
                    || object(m.meta).weak()
                    || m.meta.mode != expected_dir.mode
                    || m.mnt_id != expected_dir.mnt_id
                {
                    return Err(Error::Changed);
                }

                changed = true;
                self.verify_account()?;
                self.verify_chain(scan, n, parent, source, ChainCheck::Binding, cancel)?;
                *source = CheckSource::Entry;
            } else if purpose != BindingCheck::Verify {
                members(
                    scan,
                    n,
                    child,
                    mnt_id,
                    purpose == BindingCheck::Remove,
                    expected_dir,
                    cancel,
                )?;
            }
        } else {
            let removed = self
                .decrements
                .get(&object(m.meta))
                .copied()
                .unwrap_or_default();
            let meta = m.meta;
            if meta.size != n.logical()
                || meta.mtime != n.mtime_ns()
                || (removed == 0 && meta.ctime != n.ctime_ns())
                || meta.nlink == 0
                || n.nlink().checked_sub(removed) != Some(meta.nlink)
            {
                return Err(Error::Changed);
            }
        }
        check(cancel)?;
        *source = CheckSource::Enclosing(n.parent());
        verify_path(&fd, parent)?;
        check(cancel)?;
        if stamp(examine(&fd, c"")?) != current {
            return Err(Error::Changed);
        }
        check(cancel)?;
        *source = CheckSource::Entry;
        let last = examine(&fd, &name)?;
        same_mount(current.mnt_id, &last)?;
        if object(last.meta) != object(m.meta)
            || last.meta.kind != m.meta.kind
            || last.special != m.special
            || stamp(last) != stamp(m)
            || last.meta.nlink != m.meta.nlink
            || last.meta.size != m.meta.size
        {
            return Err(Error::Changed);
        }
        self.mount_paths()?;

        // A standalone file can be the first binding of its parent. Only
        // publish verified stamps, including for a newly entered directory.
        if first_binding {
            self.parents.insert(expected, current);
        }

        if changed {
            return Err(Error::VerifiedDirectoryChange);
        }

        if n.is_dir() && purpose == BindingCheck::Enter {
            self.parents.insert(object(m.meta), stamp(m));
        }
        Ok(Binding {
            fd,
            name,
            parent: parent.to_owned(),
            meta: last.meta,
            special: last.special,
            expected,
            mnt_id: current.mnt_id,
        })
    }

    /// Verify the scanned ancestors and the recorded parents above the
    /// scan root. Preflight checks only epoch identities. First binding and
    /// verification of a survivor always check the full chain.
    fn verify_chain(
        &self,
        scan: &ScanResult,
        n: Node<'_>,
        parent: &Path,
        source: &mut CheckSource,
        mode: ChainCheck,
        cancel: &CancelToken,
    ) -> Result<(), Error> {
        let mut tree = n;
        let mut paths = parent.ancestors();
        while let Some(id) = tree.parent() {
            *source = CheckSource::Enclosing(Some(id));
            tree = scan.node(id);
            let expected = tree.object_id().ok_or(Error::Incomplete)?;
            self.verify_ancestor(
                paths.next(),
                expected,
                Reviewed::directory(tree),
                mode,
                cancel,
            )?;
        }
        *source = CheckSource::Enclosing(None);
        let anchors = scan.root_parents(tree.id()).ok_or(Error::Incomplete)?;

        for (depth, &expected) in anchors.iter().enumerate() {
            let reviewed = Reviewed::recorded(scan.root_parent_epoch(tree.id(), depth));
            self.verify_ancestor(paths.next(), expected, reviewed, mode, cancel)?;
        }
        if paths.next().is_some() {
            return Err(Error::Incomplete);
        }
        Ok(())
    }

    /// One directory on the reviewed path, by identity. An ancestor may lie
    /// on any filesystem, so one identified by a reported epoch must also
    /// be on ext4: only there is the meaning of that zero known.
    fn verify_ancestor(
        &self,
        path: Option<&Path>,
        expected: AllocId,
        reviewed: Reviewed,
        mode: ChainCheck,
        cancel: &CancelToken,
    ) -> Result<(), Error> {
        let path = path.ok_or(Error::Incomplete)?;
        check(cancel)?;

        if mode == ChainCheck::EpochPreflight && !expected.weak() {
            return Ok(());
        }

        if expected.weak() && reviewed != Reviewed::Epoch {
            return Err(Error::Incomplete);
        }

        let at = open_path(CWD, path).map_err(open_failure)?;
        check(cancel)?;
        let e = examine(&at, c"")?;

        if e.meta.kind != Kind::Dir || object(e.meta) != expected {
            return Err(Error::Changed);
        }

        if expected.weak() {
            reported_epoch(expected, &e)?;
            check(cancel)?;
            self.on_ext4(&at, e.mnt_id, expected.dev)?;
        }

        parent_drift(self.parents.get(&expected).copied(), stamp(e))
    }

    /// Pair a returned call with what is at the name afterwards.
    fn returned(
        &mut self,
        scan: &ScanResult,
        n: Node<'_>,
        b: Binding,
        call: Result<(), i32>,
    ) -> Attempt {
        let mut attempt = Attempt {
            call,
            observed: observe(&b),
            uncertainty: None,
        };
        attempt.uncertainty = self.postcheck(scan, n, b, &mut attempt).err();
        attempt
    }

    fn postcheck(
        &mut self,
        scan: &ScanResult,
        n: Node<'_>,
        b: Binding,
        attempt: &mut Attempt,
    ) -> Result<(), Error> {
        // Once dispatched, finish reconciliation even on cancellation.
        verify_path(&b.fd, &b.parent)?;
        let now = examine(&b.fd, c"")?;

        if object(now.meta) != b.expected
            || now.mnt_id != b.mnt_id
            || self
                .parents
                .get(&b.expected)
                .is_none_or(|old| old.mode != now.meta.mode)
        {
            return Err(Error::Changed);
        }

        if attempt.call.is_ok() && attempt.observed == Observation::Absent {
            self.parents.insert(b.expected, stamp(now));

            if !n.is_dir() && n.nlink() > 1 {
                *self.decrements.entry(object(b.meta)).or_default() += 1;
            }

            return Ok(());
        }

        if attempt.call.is_ok() || attempt.observed != Observation::Remains {
            return Err(Error::Uncertain);
        }

        // Only a denial can continue. Bind the name again, which repeats the
        // parent stamp, ancestry, mount and entry checks. Finish them even
        // when cancellation raced the call.
        if permission_denied(attempt.call) {
            drop(b.fd);
            self.verify_account()?;
            let fresh = self.bind(
                scan,
                n,
                BindingCheck::Verify,
                &mut CheckSource::Entry,
                &CancelToken::new(),
            )?;

            if fresh.special != b.special || !same_entry(fresh.meta, b.meta) {
                return Err(Error::Changed);
            }

            attempt.observed = Observation::VerifiedRemains;
        }

        Ok(())
    }
}

/// Membership (every listed name is a reviewed child, each once, none a
/// mount point, and every reviewed child is listed) or, before `rmdir`,
/// emptiness. The directory's stamp must hold across the listing.
fn members(
    scan: &ScanResult,
    n: Node<'_>,
    dir: OwnedFd,
    mnt_id: u64,
    empty: bool,
    expected: Stamp,
    cancel: &CancelToken,
) -> Result<(), Error> {
    let mut reader = Reader::new(FdSource::new(dir), mnt_id);
    let mut listing = Listing::default();
    let mut seen = HashSet::new();
    loop {
        check(cancel)?;
        listing.clear();
        let more = reader
            .read_batch(&mut listing, if empty { 1 } else { BATCH })
            .map_err(|e| Error::Io(if e.errno == 0 { libc::EIO } else { e.errno }))?;
        for e in listing.entries() {
            if empty {
                return Err(Error::Unexpected);
            }
            let child = n.child(listing.name(e)).ok_or(Error::Unexpected)?;
            match e.error {
                Some(FsError {
                    errno: libc::ENOENT,
                    ..
                }) => return Err(Error::Unexpected),
                Some(err) => return Err(admission(err)),
                None if e.meta.mount_point => return Err(Error::Boundary),
                None => {}
            }
            if !seen.insert(child) || scan.node(child).is_fs_boundary() {
                return Err(Error::Changed);
            }
        }
        if !more {
            break;
        }
    }
    if !empty && seen.len() != n.child_count() {
        return Err(Error::Changed);
    }
    check(cancel)?;
    if stamp(examine(reader.source().fd(), c"")?) != expected {
        return Err(Error::Changed);
    }
    Ok(())
}

struct Binding {
    fd: OwnedFd,
    name: CString,
    parent: PathBuf,
    meta: Meta,
    special: SpecialEvidence,
    expected: AllocId,
    mnt_id: u64,
}

fn observe(b: &Binding) -> Observation {
    match examine(&b.fd, &b.name) {
        Err(Error::Io(libc::ENOENT)) => Observation::Absent,
        Err(_) => Observation::Unknown,
        Ok(e)
            if object(e.meta) != object(b.meta)
                || e.meta.kind != b.meta.kind
                || e.special != b.special
                || same_mount(b.mnt_id, &e).is_err() =>
        {
            Observation::Changed
        }
        Ok(_) => Observation::Remains,
    }
}

impl Backend for Native {
    fn begin(&mut self, request: &Request, cancel: &CancelToken) -> Result<(), Error> {
        // `confirmed` pairs requests and backends by policy. Each step
        // below applies the Linux rules that preparation applied.
        if request.protection() != Protection::Linux {
            return Err(Error::Internal);
        }
        for home in &self.home_paths {
            request.protect_home(home, self.home_id, cancel)?;
        }
        Ok(())
    }

    fn check_root(
        &mut self,
        scan: &ScanResult,
        root: Node<'_>,
        cancel: &CancelToken,
    ) -> Result<(), InspectionFailure> {
        self.preflight_root(scan, root, cancel)
    }

    fn inspect_directory(
        &mut self,
        scan: &ScanResult,
        n: Node<'_>,
        purpose: BindingCheck,
        cancel: &CancelToken,
    ) -> Result<(), InspectionFailure> {
        let mut source = CheckSource::Entry;
        self.bind(scan, n, purpose, &mut source, cancel)
            .map(drop)
            .map_err(|error| InspectionFailure { source, error })
    }

    fn apply(
        &mut self,
        step: Step<'_>,
        cancel: &CancelToken,
    ) -> Result<Attempt, InspectionFailure> {
        let (scan, n) = step.entry();
        let mut source = CheckSource::Entry;
        let b = self
            .bind(scan, n, BindingCheck::Remove, &mut source, cancel)
            .map_err(|error| InspectionFailure { source, error })?;
        let flags = if n.is_dir() {
            AtFlags::REMOVEDIR
        } else {
            AtFlags::empty()
        };
        check(cancel)?;
        #[allow(clippy::disallowed_methods)] // Sole dispatch, bound to the consumed Step.
        let call =
            rustix::fs::unlinkat(&b.fd, b.name.as_c_str(), flags).map_err(|e| e.raw_os_error());
        Ok(self.returned(scan, n, b, call))
    }
}

#[cfg(test)]
impl Native {
    /// Bind `n` as for a removal, but run `change` and report `call` in
    /// place of the dispatch. The adapter itself only reads.
    pub(crate) fn fixture_return(
        &mut self,
        scan: &ScanResult,
        n: Node<'_>,
        call: Result<(), i32>,
        change: impl FnOnce(),
    ) -> Attempt {
        let b = self
            .bind(
                scan,
                n,
                BindingCheck::Remove,
                &mut CheckSource::Entry,
                &CancelToken::new(),
            )
            .unwrap();
        change();
        self.returned(scan, n, b, call)
    }

    fn current_account(&self) -> Result<Self, Error> {
        Self::fixture(self.home_paths.first().ok_or(Error::Protected)?.clone())
    }

    /// A backend whose protected home is `home` (a fixture directory). The
    /// account checks still apply.
    pub(crate) fn fixture(home: PathBuf) -> Result<Self, Error> {
        Self::with_home(home)
    }

    /// Keep the real descriptor and watch, but withhold the mount table's
    /// corroboration of the epoch image's filesystem type.
    pub(crate) fn fixture_unverified_filesystem(&mut self, mount: u64) {
        let (mut table, watch) = mounts::watched_table().unwrap();
        let entry = table.iter_mut().find(|m| m.id == mount).unwrap();
        assert_eq!(entry.fs_type, b"ext4");
        entry.fs_type = b"other".to_vec();
        let paths = MountPaths::new(table, &CancelToken::new()).unwrap();
        self.mounts = Some((paths, watch));
    }

    /// Add a synthetic protected subtree to a real mount table. To model
    /// an unresolved subtree, withhold only its whole-volume view.
    pub(crate) fn fixture_alias(&mut self, protected: PathBuf, hide: Option<u64>) {
        let (mut table, watch) = mounts::watched_table().unwrap();
        if let Some(id) = hide {
            let source = table.iter_mut().find(|m| m.id == id).unwrap();
            assert_eq!(source.root, b"/");
            source.root = b"/unresolved".to_vec();
        }
        let mut paths = MountPaths::new(table, &CancelToken::new()).unwrap();
        paths.fixture_protection = Some(protected);
        self.mounts = Some((paths, watch));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mount(fs_type: &[u8], options: &[u8], super_options: &[u8]) -> Mount {
        Mount {
            id: 42,
            parent: 1,
            major: 8,
            minor: 1,
            root: b"/".to_vec(),
            mount_point: b"/data".to_vec(),
            options: options.to_vec(),
            fs_type: fs_type.to_vec(),
            source: b"/dev/sda1".to_vec(),
            super_options: super_options.to_vec(),
        }
    }

    #[test]
    fn only_writable_ext4_qualifies() {
        let rw = mount(b"ext4", b"rw,relatime", b"rw,errors=remount-ro");
        assert_eq!(writable_ext4(EXT4_MAGIC, Some(&rw)), Ok(()));
        // ext2 and ext3 share the magic; the mount table tells them apart.
        for fs in [
            &b"ext2"[..],
            b"ext3",
            b"tmpfs",
            b"xfs",
            b"btrfs",
            b"fuse.fuse2fs",
        ] {
            let m = mount(fs, b"rw", b"rw");
            assert_eq!(writable_ext4(EXT4_MAGIC, Some(&m)), Err(Error::Boundary));
        }
        // A tmpfs magic with an ext4 record (a mount over the path since).
        assert_eq!(writable_ext4(0x0102_1994, Some(&rw)), Err(Error::Boundary));
        let ro_mount = mount(b"ext4", b"ro,relatime", b"rw");
        let ro_super = mount(b"ext4", b"rw", b"ro,errors=continue");
        assert_eq!(
            writable_ext4(EXT4_MAGIC, Some(&ro_mount)),
            Err(Error::Boundary)
        );
        assert_eq!(
            writable_ext4(EXT4_MAGIC, Some(&ro_super)),
            Err(Error::Boundary)
        );
        // No record for the mount ID: nothing qualifies.
        assert_eq!(writable_ext4(EXT4_MAGIC, None), Err(Error::Boundary));
    }

    fn record(mnt_id: u64, attributes: u64) -> statx::Record {
        let full = |t| statx::Time { sec: t, nsec: 0 };
        statx::Record {
            mask: (statx::REQUEST).bits(),
            mode: (libc::S_IFREG | 0o644) as u16,
            nlink: 1,
            ino: 7,
            size: 3,
            blocks: 8,
            dev_major: 8,
            dev_minor: 1,
            mnt_id,
            attributes,
            atime: full(1),
            mtime: full(2),
            ctime: full(3),
            btime: full(4),
        }
    }

    #[test]
    fn mount_roots_and_other_mounts_are_boundaries() {
        let plain = examined(&record(42, 0)).unwrap();
        assert_eq!(same_mount(42, &plain), Ok(()));
        assert_eq!(same_mount(41, &plain), Err(Error::Boundary));
        for attr in [StatxAttributes::MOUNT_ROOT, StatxAttributes::AUTOMOUNT] {
            let root = examined(&record(42, attr.bits())).unwrap();
            assert!(root.mount_root);
            assert_eq!(same_mount(42, &root), Err(Error::Boundary));
        }
    }

    #[test]
    fn examinations_without_identity_evidence_are_incomplete() {
        for missing in [
            StatxFlags::BTIME,
            StatxFlags::NLINK,
            StatxFlags::MTIME,
            StatxFlags::CTIME,
            StatxFlags::MNT_ID,
            StatxFlags::INO,
        ] {
            let mut r = record(42, 0);
            r.mask &= !missing.bits();
            assert_eq!(examined(&r), Err(Error::Incomplete), "{missing:?}");
        }
        let e = examined(&record(42, 0)).unwrap();
        assert_eq!(object(e.meta).btime, 4_000_000_000);
        assert!(!object(e.meta).weak());
    }

    /// A zero creation time identifies an object only with the scan's
    /// record, a report in the examination itself and, for a directory
    /// that is not otherwise qualified, ext4.
    #[test]
    fn an_epoch_identity_needs_the_record_the_report_and_ext4() {
        let mut zero = record(42, 0);
        zero.btime = statx::Time::default();
        let reported = examined(&zero).unwrap();
        let weak = object(reported.meta);
        let later = examined(&record(42, 0)).unwrap();
        let strong = object(later.meta);
        assert!(weak.weak() && reported.meta.epoch_birth);
        assert!(!strong.weak() && !later.meta.epoch_birth);

        // The scan's record: required for a weak identity only.
        assert_eq!(Reviewed::recorded(true), Reviewed::Epoch);
        assert_eq!(Reviewed::recorded(false), Reviewed::Unreported);
        assert_eq!(reviewed_identity(weak, Reviewed::Epoch), Ok(()));
        assert_eq!(
            reviewed_identity(weak, Reviewed::Unreported),
            Err(Error::UnverifiedEpoch)
        );

        for reviewed in [Reviewed::Epoch, Reviewed::Unreported] {
            assert_eq!(reviewed_identity(strong, reviewed), Ok(()));
        }

        // The live report: the zero must come from this examination.
        assert_eq!(reported_epoch(weak, &reported), Ok(()));
        assert_eq!(reported_epoch(strong, &later), Ok(()));
        assert_eq!(reported_epoch(weak, &later), Err(Error::UnverifiedEpoch));
        let mut unreported = reported;
        unreported.meta.epoch_birth = false;
        assert_eq!(
            reported_epoch(weak, &unreported),
            Err(Error::UnverifiedEpoch)
        );

        // A record without a creation time never reaches either check.
        zero.mask &= !StatxFlags::BTIME.bits();
        assert_eq!(examined(&zero), Err(Error::Incomplete));

        // ext4 only, writable or not: nothing is removed from an ancestor.
        for options in [&b"rw"[..], b"ro"] {
            let m = mount(b"ext4", options, options);
            assert_eq!(epoch_filesystem(EXT4_MAGIC, &m), Ok(()));
        }

        for fs in [
            &b"ext2"[..],
            b"ext3",
            b"tmpfs",
            b"xfs",
            b"btrfs",
            b"overlay",
            b"nfs4",
            b"fuse.fuse2fs",
        ] {
            assert_eq!(
                epoch_filesystem(EXT4_MAGIC, &mount(fs, b"rw", b"rw")),
                Err(Error::UnverifiedEpoch),
                "{}",
                String::from_utf8_lossy(fs)
            );
        }

        assert_eq!(
            epoch_filesystem(0x0102_1994, &mount(b"ext4", b"rw", b"rw")),
            Err(Error::UnverifiedEpoch)
        );
    }

    #[test]
    fn parents_keep_their_mount_and_stamp() {
        let s = Stamp {
            mtime: 1,
            ctime: 2,
            mode: 0o755,
            mnt_id: 42,
        };
        assert_eq!(scanned_mount(None, 42), Err(Error::Incomplete));
        assert_eq!(scanned_mount(Some(41), 42), Err(Error::MountChanged));
        assert_eq!(scanned_mount(Some(42), 42), Ok(()));
        assert_eq!(parent_drift(None, s), Ok(()));
        assert_eq!(parent_drift(Some(s), s), Ok(()));
        let moved = Stamp { mnt_id: 43, ..s };
        assert_eq!(parent_drift(Some(s), moved), Err(Error::MountChanged));
        let touched = Stamp { mtime: 5, ..s };
        assert_eq!(parent_drift(Some(s), touched), Err(Error::Changed));
        let chmod = Stamp { mode: 0o700, ..s };
        assert_eq!(parent_drift(Some(s), chmod), Err(Error::Changed));
    }

    #[test]
    fn same_object_needs_device_inode_and_mount() {
        let a = record(42, 0);
        assert!(same_object(&a, &a));
        assert!(!same_object(&a, &statx::Record { ino: 8, ..a }));
        assert!(!same_object(&a, &statx::Record { dev_minor: 2, ..a }));
        assert!(!same_object(&a, &statx::Record { mnt_id: 43, ..a }));
        let blind = statx::Record {
            mask: StatxFlags::TYPE.bits(),
            ..a
        };
        assert!(!same_object(&blind, &blind));
    }

    #[test]
    fn only_ordinary_accounts_may_remove() {
        assert!(ordinary(1000, 1000, 1000, 1000, false));
        assert!(!ordinary(0, 0, 0, 0, false), "root");
        assert!(!ordinary(1000, 0, 1000, 1000, false), "setuid");
        assert!(!ordinary(1000, 1000, 1000, 0, false), "setgid");
        assert!(!ordinary(1000, 1000, 1000, 1000, true), "capabilities");
    }

    #[test]
    fn open_and_admission_errors_name_their_cause() {
        assert_eq!(open_failure(Errno::LOOP), Error::Changed);
        assert_eq!(open_failure(Errno::NOTDIR), Error::Changed);
        assert_eq!(open_failure(Errno::ACCESS), Error::Io(libc::EACCES));
        assert_eq!(
            admission(FsError::automount_not_triggered()),
            Error::Boundary
        );
        assert_eq!(admission(FsError::identity_changed()), Error::Changed);
        assert_eq!(
            admission(FsError::os(crate::platform::SysOp::Open, libc::EACCES)),
            Error::Io(libc::EACCES)
        );
    }

    /// Construction checks the account before anything else: root, a
    /// setuid or setgid process or one holding capabilities gets no backend
    /// at all, whatever the home. A relative home is never bound.
    #[test]
    fn restricted_accounts_and_relative_homes_get_no_backend() {
        if ordinary_account().is_err() {
            assert!(matches!(
                Native::fixture(PathBuf::from("/")),
                Err(Error::Protected)
            ));
        }
        assert!(matches!(
            Native::fixture(PathBuf::from("home")),
            Err(Error::Protected)
        ));
    }
}
