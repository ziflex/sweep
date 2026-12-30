//! The only native mutation boundary. No arbitrary path or recursive primitive.
mod temporary;

#[cfg(not(test))]
pub(crate) use temporary::darwin_temp;
#[cfg(test)]
pub(crate) use temporary::fixture_temp;

use super::{
    attributes::{self, LookupError},
    live::mount_status,
    meta_from_stat, special_from_stat,
};
use crate::execute::{
    Attempt, Backend, BindingCheck, CheckSource, Error, InspectionFailure, Observation, Protection,
    Request, Step, check, component, parent_id, permission_denied, same_entry,
};
use crate::platform::{Meta, SpecialEvidence};
use crate::scanner::CancelToken;
use crate::storage::{AllocId, DarwinTemp, Node, NodeId, ScanResult};
use rustix::fd::{AsRawFd, OwnedFd};
use rustix::fs::{self, AtFlags, Mode, OFlags};
use rustix::io::Errno;
use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, CString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn io(e: Errno) -> Error {
    Error::Io(e.raw_os_error())
}
fn last_io_error() -> Error {
    Error::Io(
        std::io::Error::last_os_error()
            .raw_os_error()
            .unwrap_or(libc::EIO),
    )
}
fn object(m: Meta) -> AllocId {
    AllocId {
        dev: m.dev,
        ino: m.ino,
        btime: m.btime,
    }
}
fn directory(path: &Path) -> Result<OwnedFd, Error> {
    fs::open(
        path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW_ANY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(io)
}
fn stat(fd: &OwnedFd) -> Result<Meta, Error> {
    fs::fstat(fd).map(|s| meta_from_stat(&s)).map_err(io)
}

fn entry(fd: &OwnedFd, name: &CStr) -> Result<(Meta, SpecialEvidence), Error> {
    fs::statat(fd, name, AtFlags::SYMLINK_NOFOLLOW)
        .map(|s| (meta_from_stat(&s), special_from_stat(&s)))
        .map_err(io)
}

#[cfg(not(test))]
fn account_home() -> Result<PathBuf, Error> {
    crate::platform::account::home(rustix::process::getuid().as_raw()).ok_or(Error::Protected)
}

fn ordinary_uid() -> Result<u32, Error> {
    let uid = rustix::process::getuid();

    if uid.is_root()
        || uid != rustix::process::geteuid()
        || rustix::process::getgid() != rustix::process::getegid()
    {
        return Err(Error::Protected);
    }

    Ok(uid.as_raw())
}

fn verify_path(fd: &OwnedFd, expected: &Path) -> Result<(), Error> {
    let mut bytes = [0u8; libc::MAXPATHLEN as usize];
    // SAFETY: F_GETPATH borrows a live descriptor and a MAXPATHLEN output buffer.
    let rc = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETPATH, bytes.as_mut_ptr()) };
    if rc != 0 {
        return Err(last_io_error());
    }
    if CStr::from_bytes_until_nul(&bytes).map(CStr::to_bytes).ok()
        != Some(expected.as_os_str().as_bytes())
    {
        return Err(Error::Changed);
    }
    Ok(())
}

fn volume(fd: &OwnedFd) -> Result<[i32; 2], Error> {
    let v = fs::fstatfs(fd).map_err(io)?;
    if v.f_flags & (libc::MNT_LOCAL | libc::MNT_RDONLY) as u32 != libc::MNT_LOCAL as u32
        || !v.f_fstypename.map(|c| c as u8).starts_with(b"apfs\0")
    {
        return Err(Error::Boundary);
    }
    // SAFETY: Darwin's fsid_t consists of two initialized 32-bit integers.
    Ok(unsafe { std::mem::transmute::<libc::fsid_t, [i32; 2]>(v.f_fsid) })
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
struct Stamp {
    mtime: i64,
    ctime: i64,
    mode: u16,
    volume: [i32; 2],
}
fn stamp(m: Meta, volume: [i32; 2]) -> Stamp {
    Stamp {
        mtime: m.mtime,
        ctime: m.ctime,
        mode: m.mode,
        volume,
    }
}

fn reviewed_stamp(n: Node<'_>, volume: [i32; 2]) -> Stamp {
    Stamp {
        mtime: n.mtime_ns(),
        ctime: n.ctime_ns(),
        mode: n.mode(),
        volume,
    }
}

// An epoch observation must never lend its updated timestamps to a
// different node. Strong parents still share stamps across direct roots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum DirectoryKey {
    Strong(AllocId),
    Epoch(NodeId),
}

fn directory_key(id: AllocId, observed: Option<NodeId>) -> Result<DirectoryKey, Error> {
    if id.weak() {
        observed.map(DirectoryKey::Epoch).ok_or(Error::Incomplete)
    } else {
        Ok(DirectoryKey::Strong(id))
    }
}

fn checked_directory(
    path: &Path,
    expected: AllocId,
    checkpoint: impl Fn() -> Result<(), Error>,
) -> Result<(OwnedFd, Stamp), Error> {
    checkpoint()?;
    let fd = directory(path)?;
    checkpoint()?;
    let before = stat(&fd)?;
    if object(before) != expected {
        return Err(Error::Changed);
    }
    checkpoint()?;
    verify_path(&fd, path)?;
    checkpoint()?;
    let current = stamp(before, volume(&fd)?);
    Ok((fd, current))
}

// On APFS a named ATTR_CMN_NAME lookup on a FIFO with hard links can
// return a different link's name. Require the actual byte spelling and
// inode in the held parent, then stat that exact name as usual.
fn pipe_link(
    fd: &OwnedFd,
    name: &CStr,
    ino: u64,
    checkpoint: impl Fn() -> Result<(), Error>,
) -> Result<(), Error> {
    let mut dir = fs::Dir::read_from(fd).map_err(io)?;

    loop {
        checkpoint()?;
        let e = dir.read().ok_or(Error::Changed)?.map_err(io)?;

        if e.file_name() == name {
            return (e.ino() == ino).then_some(()).ok_or(Error::Changed);
        }
    }
}

// Epoch entries need fresh returned attributes corroborated by no-follow stat.
fn checked_entry(
    fd: &OwnedFd,
    name: &CStr,
    n: Node<'_>,
    device: u64,
    checkpoint: impl Fn() -> Result<(), Error>,
) -> Result<Meta, Error> {
    checkpoint()?;

    let attrs = if n.special() == SpecialEvidence::Fifo && n.nlink() > 1 {
        pipe_link(fd, name, n.file_id().ino, &checkpoint)?;
        None
    } else {
        let epoch = n.epoch_birth().then_some(n.kind());
        let m = attributes::named(fd, name, epoch).map_err(|e| match e {
            LookupError::Io(errno) => Error::Io(errno),
            LookupError::Changed => Error::Changed,
            LookupError::Boundary => Error::Boundary,
            LookupError::Missing if n.epoch_birth() => Error::UnverifiedEpoch,
            LookupError::Missing => Error::Incomplete,
        })?;

        epoch.map(|_| m)
    };

    checkpoint()?;
    let (m, special) = entry(fd, name)?;

    if m.dev != device {
        return Err(Error::Boundary);
    }
    if n.kind() != m.kind
        || n.special() != special
        || n.object_id() != Some(object(m))
        || n.mode() != m.mode
        || attrs.is_some_and(|a| !attributes::matches_epoch(a, m))
    {
        return Err(Error::Changed);
    }
    Ok(m)
}

#[cfg(test)]
#[derive(Default)]
pub(crate) struct Visits {
    pub membership: usize,
    pub emptiness: usize,
    pub leaves: usize,
}

#[cfg(test)]
type FixtureReader = Arc<dyn Fn(&CancelToken) -> Option<DarwinTemp> + Send + Sync>;

/// One fresh instance per request. No cached descriptor survives a step.
pub(crate) struct Native {
    home: PathBuf,
    home_id: AllocId,
    temp: Option<Arc<DarwinTemp>>,
    parents: HashMap<DirectoryKey, Stamp>,
    decrements: HashMap<AllocId, u32>,
    #[cfg(test)]
    pub(crate) visits: Visits,
    #[cfg(test)]
    pub(crate) read_temp: Option<FixtureReader>,
}

impl Native {
    #[cfg(not(test))]
    pub(crate) fn new() -> Result<Self, Error> {
        Self::with_home(account_home()?)
    }

    #[cfg(test)]
    pub(crate) fn fixture(home: PathBuf) -> Result<Self, Error> {
        Self::with_home(home)
    }

    fn with_home(home: PathBuf) -> Result<Self, Error> {
        ordinary_uid()?;

        if !home.is_absolute() {
            return Err(Error::Protected);
        }

        let home = std::fs::canonicalize(home).map_err(|_| Error::Protected)?;
        let home_id = object(stat(&directory(&home)?)?);
        if home_id.weak() {
            return Err(Error::Protected);
        }
        Ok(Self {
            home,
            home_id,
            temp: None,
            parents: HashMap::new(),
            decrements: HashMap::new(),
            #[cfg(test)]
            visits: Visits::default(),
            #[cfg(test)]
            read_temp: None,
        })
    }

    fn verify_account(&self) -> Result<(), Error> {
        #[cfg(not(test))]
        let current = Self::new()?;
        #[cfg(test)]
        let current = Self::fixture(self.home.clone())?;

        if current.home_id != self.home_id || current.home != self.home {
            return Err(Error::Protected);
        }

        Ok(())
    }

    // A dependent batch stops on loss of this evidence, including while
    // working on a different root. A cached stamp cannot replace this read.
    fn verify_temp(&self, cancel: &CancelToken) -> Result<(), Error> {
        let Some(expected) = self.temp.as_deref() else {
            return Ok(());
        };

        check(cancel)?;
        self.verify_account()?;
        #[cfg(not(test))]
        let current = darwin_temp(cancel);
        #[cfg(test)]
        let current = self.read_temp.as_ref().and_then(|read| read(cancel));
        check(cancel)?;

        if ordinary_uid()? != expected.account.uid() || current.as_ref() != Some(expected) {
            return Err(Error::UnverifiedTemp);
        }

        Ok(())
    }

    fn open_parent(
        &self,
        scan: &ScanResult,
        path: &Path,
        expected: AllocId,
        key: DirectoryKey,
        cancel: &CancelToken,
    ) -> Result<(OwnedFd, Stamp), Error> {
        let (fd, current) = checked_directory(path, expected, || check(cancel))?;
        let previous = self.parents.get(&key).copied();
        if let DirectoryKey::Epoch(id) = key {
            // A cached stamp can explain our own earlier child removals.
            // It cannot establish that creation time is still reported.
            let n = scan.node(id);
            if current != previous.unwrap_or_else(|| reviewed_stamp(n, current.volume)) {
                return Err(Error::Changed);
            }
            verify_epoch_ancestor(scan, n, path, &fd, current, || check(cancel))?;
        } else if previous.is_some_and(|old| old != current) {
            return Err(Error::Changed);
        }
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
        Protection::Darwin.check_path(&path, self.temp.as_deref())?;

        if !component(raw) || self.home.starts_with(&path) || n.object_id() == Some(self.home_id) {
            return Err(Error::Protected);
        }

        let name = CString::new(raw).map_err(|_| Error::Changed)?;
        *source = CheckSource::Enclosing(n.parent());
        let expected = parent_id(scan, n)?;
        let parent_key = directory_key(expected, n.parent())?;
        let (fd, current) = self.open_parent(scan, parent, expected, parent_key, cancel)?;
        let vol = current.volume;
        let first_binding = !self.parents.contains_key(&parent_key);

        if first_binding && purpose == BindingCheck::Verify {
            return Err(Error::Incomplete);
        }

        self.verify_chain(
            scan,
            n,
            parent,
            first_binding || purpose == BindingCheck::Verify,
            source,
            cancel,
        )?;
        *source = CheckSource::Entry;
        let m = checked_entry(&fd, &name, n, expected.dev, || check(cancel))?;
        let mut changed = false;

        if n.is_dir() {
            check(cancel)?;
            let child = fs::openat(
                &fd,
                name.as_c_str(),
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
                Mode::empty(),
            )
            .map_err(io)?;
            check(cancel)?;
            let opened = stat(&child)?;
            if object(opened) != object(m) || stamp(opened, vol) != stamp(m, vol) {
                return Err(Error::Changed);
            }
            check(cancel)?;
            if mount_status(&child) != Some(false) {
                return Err(Error::Boundary);
            }
            check(cancel)?;
            if volume(&child)? != vol {
                return Err(Error::Boundary);
            }

            let expected_dir = if purpose != BindingCheck::Enter {
                self.parents
                    .get(&directory_key(object(m), Some(n.id()))?)
                    .copied()
                    .ok_or(Error::Incomplete)?
            } else {
                reviewed_stamp(n, vol)
            };

            if stamp(m, vol) != expected_dir {
                // Never reuse the new stamp or inspect children of a stale
                // folder. Only a stable time difference can isolate it.
                if purpose == BindingCheck::Verify
                    || object(m).weak()
                    || m.mode != expected_dir.mode
                    || vol != expected_dir.volume
                {
                    return Err(Error::Changed);
                }

                changed = true;
            } else if purpose != BindingCheck::Verify {
                let removing = purpose == BindingCheck::Remove;

                #[cfg(test)]
                if removing {
                    self.visits.emptiness += 1;
                } else {
                    self.visits.membership += 1;
                }

                members(scan, n, &child, removing, cancel)?;
            }

            check(cancel)?;
            if stamp(stat(&child)?, vol) != stamp(m, vol) {
                return Err(Error::Changed);
            }
        } else {
            #[cfg(test)]
            {
                self.visits.leaves += 1;
            }
            let removed = self.decrements.get(&object(m)).copied().unwrap_or_default();
            if m.size != n.logical()
                || m.mtime != n.mtime_ns()
                || (removed == 0 && m.ctime != n.ctime_ns())
                || m.nlink == 0
                || n.nlink().checked_sub(removed) != Some(m.nlink)
            {
                return Err(Error::Changed);
            }
        }

        if changed {
            // The child has closed. Checking an epoch ancestor can require
            // two more descriptors in addition to the held parent.
            check(cancel)?;
            self.verify_account()?;
            self.verify_chain(scan, n, parent, true, source, cancel)?;
        }

        // The listing and child descriptor have closed. The directory
        // observation may hold two more descriptors beside this parent.
        self.verify_temp(cancel)?;
        check(cancel)?;
        *source = CheckSource::Enclosing(n.parent());
        verify_path(&fd, parent)?;
        check(cancel)?;
        if stamp(stat(&fd)?, vol) != current {
            return Err(Error::Changed);
        }
        check(cancel)?;
        *source = CheckSource::Entry;
        let (last, special) = entry(&fd, &name)?;

        if object(last) != object(m)
            || special != n.special()
            || last.kind != m.kind
            || stamp(last, vol) != stamp(m, vol)
            || last.nlink != m.nlink
            || last.size != m.size
        {
            return Err(Error::Changed);
        }

        // A standalone file can be the first binding of its parent. Only
        // publish verified stamps, including for a newly entered directory.
        if first_binding {
            self.parents.insert(parent_key, current);
        }

        if changed {
            return Err(Error::VerifiedDirectoryChange);
        }

        if n.is_dir() && purpose == BindingCheck::Enter {
            self.parents
                .insert(directory_key(object(m), Some(n.id()))?, stamp(m, vol));
        }
        Ok(Binding {
            fd,
            name,
            parent: parent.to_owned(),
            meta: last,
            special,
            expected,
            parent_key,
            volume: vol,
        })
    }

    // A subtree can move under a replacement with the same spelling while
    // the immediate parent's stamp stays intact. Recheck epoch evidence
    // even on cache hits, including the first child after directory entry.
    fn verify_chain(
        &self,
        scan: &ScanResult,
        n: Node<'_>,
        parent: &Path,
        check_strong: bool,
        source: &mut CheckSource,
        cancel: &CancelToken,
    ) -> Result<(), Error> {
        let mut tree = n;
        let mut paths = parent.ancestors();
        let temp = self
            .temp
            .as_deref()
            .filter(|t| parent.starts_with(t.account.path()));
        let check_strong = check_strong || temp.is_some();

        while let Some(id) = tree.parent() {
            *source = CheckSource::Enclosing(Some(id));
            tree = scan.node(id);
            let path = paths.next().ok_or(Error::Incomplete)?;
            let expected = tree.object_id().ok_or(Error::Incomplete)?;
            if expected.weak() {
                // Ordinary bindings already hold the immediate epoch parent.
                // Temp preflight has no held parent, so check that case too.
                if temp.is_none() && Some(id) == n.parent() {
                    continue;
                }
                self.open_parent(scan, path, expected, DirectoryKey::Epoch(id), cancel)?;
            } else if check_strong {
                verify_ancestor(
                    Some(path),
                    expected,
                    self.parents.get(&DirectoryKey::Strong(expected)).copied(),
                    temp,
                    cancel,
                )?;
            }
        }

        if !check_strong {
            // Review already excludes weak identities above the tree.
            return Ok(());
        }
        *source = CheckSource::Enclosing(None);
        let anchors = scan.root_parents(tree.id()).ok_or(Error::Incomplete)?;
        for &expected in anchors {
            verify_ancestor(
                paths.next(),
                expected,
                self.parents.get(&DirectoryKey::Strong(expected)).copied(),
                temp,
                cancel,
            )?;
        }
        if paths.next().is_some() {
            return Err(Error::Incomplete);
        }
        Ok(())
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
            observed: observe(&b, n),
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
        if self.temp.is_some() {
            // Once a call has returned, complete reconciliation even if
            // cancellation arrived meanwhile. A lost binding is uncertain.
            self.verify_temp(&CancelToken::new())?;
        }

        verify_path(&b.fd, &b.parent)?;
        let now = stat(&b.fd)?;

        if object(now) != b.expected
            || volume(&b.fd)? != b.volume
            || self
                .parents
                .get(&b.parent_key)
                .is_none_or(|old| old.mode != now.mode)
        {
            return Err(Error::Changed);
        }

        if attempt.call.is_ok() && attempt.observed == Observation::Absent {
            let updated = stamp(now, b.volume);

            if let DirectoryKey::Epoch(id) = b.parent_key {
                // Once dispatched, finish reconciliation even on cancellation.
                // Publish changed timestamps only after fresh corroboration.
                verify_epoch_ancestor(scan, scan.node(id), &b.parent, &b.fd, updated, || Ok(()))?;
            }

            self.parents.insert(b.parent_key, updated);

            if !n.is_dir() && n.nlink() > 1 {
                *self.decrements.entry(object(b.meta)).or_default() += 1;
            }

            return Ok(());
        }

        if attempt.call.is_ok() || attempt.observed != Observation::Remains {
            return Err(Error::Uncertain);
        }

        // Only a denial can continue. Bind the name again, which repeats the
        // parent stamp, ancestry and entry checks. Finish them even when
        // cancellation raced the call.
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

// A materialized epoch ancestor has two bindings: the opened directory
// and the exact stored component in its own reviewed parent. Compare both
// before using it to reach a selected descendant.
fn verify_epoch_ancestor(
    scan: &ScanResult,
    n: Node<'_>,
    path: &Path,
    fd: &OwnedFd,
    current: Stamp,
    checkpoint: impl Fn() -> Result<(), Error>,
) -> Result<(), Error> {
    if !n.is_dir() || !n.epoch_birth() {
        return Err(Error::UnverifiedEpoch);
    }
    checkpoint()?;
    if mount_status(fd) != Some(false) {
        return Err(Error::Boundary);
    }
    let outer = path.parent().ok_or(Error::Incomplete)?;
    let raw = path.file_name().ok_or(Error::Incomplete)?.as_bytes();
    if !component(raw) {
        return Err(Error::Changed);
    }
    let name = CString::new(raw).map_err(|_| Error::Changed)?;
    let expected = parent_id(scan, n)?;
    let (parent, outer_stamp) = checked_directory(outer, expected, &checkpoint)?;
    if outer_stamp.volume != current.volume {
        return Err(Error::Boundary);
    }
    let named = checked_entry(&parent, &name, n, expected.dev, checkpoint)?;
    if stamp(named, current.volume) != current {
        return Err(Error::Changed);
    }
    Ok(())
}

fn verify_ancestor(
    path: Option<&Path>,
    expected: AllocId,
    previous: Option<Stamp>,
    temp: Option<&DarwinTemp>,
    cancel: &CancelToken,
) -> Result<(), Error> {
    let path = path.ok_or(Error::Incomplete)?;
    if expected.weak() {
        return Err(Error::Incomplete);
    }
    check(cancel)?;
    let fd = directory(path)?;
    check(cancel)?;
    let m = stat(&fd)?;

    if object(m) != expected {
        return Err(Error::Changed);
    }

    if let Some(t) = temp
        && path.starts_with(t.account.path())
    {
        verify_path(&fd, path)?;

        if volume(&fd)? != t.volume || mount_status(&fd) != Some(false) {
            return Err(Error::Boundary);
        }
    }

    if let Some(old) = previous
        && stamp(m, volume(&fd)?) != old
    {
        return Err(Error::Changed);
    }
    Ok(())
}

fn members(
    scan: &ScanResult,
    n: Node<'_>,
    fd: &OwnedFd,
    empty: bool,
    cancel: &CancelToken,
) -> Result<(), Error> {
    let mut seen = HashSet::new();
    check(cancel)?;
    let mut dir = fs::Dir::read_from(fd).map_err(io)?;
    loop {
        check(cancel)?;
        let Some(e) = dir.read() else { break };
        let e = e.map_err(io)?;
        let bytes = e.file_name().to_bytes();
        if matches!(bytes, b"." | b"..") {
            continue;
        }
        if empty {
            return Err(Error::Unexpected);
        }
        let child = n.child(bytes).ok_or(Error::Unexpected)?;
        if !seen.insert(child) || scan.node(child).is_fs_boundary() {
            return Err(Error::Changed);
        }
    }
    if !empty && seen.len() != n.child_count() {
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
    parent_key: DirectoryKey,
    volume: [i32; 2],
}

fn observe(b: &Binding, n: Node<'_>) -> Observation {
    let (m, special) = match entry(&b.fd, &b.name) {
        Err(Error::Io(libc::ENOENT)) => return Observation::Absent,
        Err(_) => return Observation::Unknown,
        Ok(m) => m,
    };

    if object(m) != object(b.meta) || m.kind != b.meta.kind || special != b.special {
        return Observation::Changed;
    }
    // A failed rmdir can leave an epoch directory in place. Stat alone
    // cannot establish that the same reviewed directory remains.
    if n.is_dir() && n.epoch_birth() {
        if stamp(m, b.volume) != stamp(b.meta, b.volume) {
            return Observation::Changed;
        }
        match attributes::named(&b.fd, &b.name, Some(n.kind())) {
            Ok(attrs) if attributes::matches_epoch(attrs, m) => {}
            Ok(_) | Err(LookupError::Changed | LookupError::Boundary) => {
                return Observation::Changed;
            }
            Err(_) => return Observation::Unknown,
        }
    }
    Observation::Remains
}

impl Backend for Native {
    fn begin(&mut self, request: &Request, cancel: &CancelToken) -> Result<(), Error> {
        // `confirmed` pairs requests and backends by policy. Each step
        // below applies the Darwin rules that preparation applied.
        if request.protection() != Protection::Darwin {
            return Err(Error::Internal);
        }

        request.protect_home(&self.home, self.home_id, cancel)?;
        self.temp = request.darwin_temp.clone();
        self.verify_temp(cancel)
    }

    fn check_root(
        &mut self,
        scan: &ScanResult,
        root: Node<'_>,
        cancel: &CancelToken,
    ) -> Result<(), InspectionFailure> {
        let path = root.path();

        if !Protection::Darwin.check_path(&path, self.temp.as_deref())? {
            return Ok(());
        }

        // Includes retained split marks. Check the route below T even for
        // a direct file root before issuing an earlier, ordinary operation.
        let parent = path.parent().ok_or(Error::Protected)?;
        let mut source = CheckSource::Entry;
        self.verify_chain(scan, root, parent, true, &mut source, cancel)
            .map_err(|error| InspectionFailure { source, error })?;

        if root.is_dir() {
            let expected = root.object_id().ok_or(Error::Incomplete)?;
            let (fd, current) = checked_directory(&path, expected, || check(cancel))?;

            if self
                .temp
                .as_ref()
                .is_none_or(|t| t.volume != current.volume)
                || mount_status(&fd) != Some(false)
            {
                return Err(Error::Boundary.into());
            }
        }

        Ok(())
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
}

#[cfg(test)]
pub(crate) use tests::{assert_directory_epoch, fifo, peak_rss};

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn assert_directory_epoch(path: &Path, mtime: i64) {
        use crate::platform::{Kind, attrbuf};
        let parent = directory(path.parent().unwrap()).unwrap();
        let name = CString::new(path.file_name().unwrap().as_bytes()).unwrap();
        let mut bytes = [0; 2048];
        let row = attributes::lookup(&parent, &name, Some(Kind::Dir), &mut bytes).unwrap();
        let [common, _, dir, _, _] = row.returned;
        assert_eq!(
            common & attrbuf::COMPARISON_COMMON,
            attrbuf::COMPARISON_COMMON
        );
        assert_ne!(dir & attrbuf::ATTR_DIR_MOUNTSTATUS, 0);
        assert_eq!(row.errno, 0);
        assert_eq!(row.name, name.as_bytes());
        assert_eq!(row.meta.kind, Kind::Dir);
        assert_eq!((row.meta.btime, row.meta.mtime), (0, mtime));
        assert!(!row.meta.mount_point);
        assert!(attributes::matches_epoch(
            row.meta,
            entry(&parent, &name).unwrap().0
        ));
        assert!(attributes::matches_epoch(
            row.meta,
            stat(&directory(path).unwrap()).unwrap()
        ));
        println!("named attributes common={common:#x} dir={dir:#x} birth=0 mtime={mtime} ns");
        super::super::bulk::assert_epoch_record(parent, name.as_bytes(), row.meta);
    }

    pub(crate) fn fifo(path: &Path) {
        let name = CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: the confined fixture supplies a fresh, NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    }

    pub(crate) fn peak_rss() -> i64 {
        let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
        // SAFETY: usage is a full writable rusage record, borrowed for the call.
        let rc = unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) };
        assert_eq!(rc, 0);
        // SAFETY: successful getrusage initialized the record.
        unsafe { usage.assume_init() }.ru_maxrss
    }
}
