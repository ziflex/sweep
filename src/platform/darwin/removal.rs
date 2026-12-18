//! The only native mutation boundary. No arbitrary path or recursive primitive.
use super::{
    attributes::{self, LookupError},
    live::mount_status,
    meta_from_stat,
};
use crate::execute::{
    Attempt, Backend, CheckSource, Error, InspectionFailure, Observation, Request, Step, check,
    component, parent_id, protected,
};
use crate::platform::Meta;
use crate::scanner::CancelToken;
use crate::storage::{AllocId, Node, ScanResult};
use rustix::fd::{AsRawFd, OwnedFd};
use rustix::fs::{self, AtFlags, Mode, OFlags};
use rustix::io::Errno;
use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, CString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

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
fn entry(fd: &OwnedFd, name: &CStr) -> Result<Meta, Error> {
    fs::statat(fd, name, AtFlags::SYMLINK_NOFOLLOW)
        .map(|s| meta_from_stat(&s))
        .map_err(io)
}

#[cfg(not(test))]
fn account_home() -> Result<PathBuf, Error> {
    let mut record = std::mem::MaybeUninit::<libc::passwd>::uninit();
    let mut buf = vec![0u8; 65536];
    let mut result = std::ptr::null_mut();
    // SAFETY: record, result and buf are live writable storage until the lookup completes.
    let rc = unsafe {
        libc::getpwuid_r(
            rustix::process::getuid().as_raw(),
            record.as_mut_ptr(),
            buf.as_mut_ptr().cast(),
            buf.len(),
            &mut result,
        )
    };
    if rc != 0 || result != record.as_mut_ptr() {
        return Err(Error::Protected);
    }
    // SAFETY: a successful lookup returned the address of the initialized record.
    let home = unsafe { (*result).pw_dir };
    if home.is_null() {
        return Err(Error::Protected);
    }
    // SAFETY: pw_dir points to the NUL-terminated account field in the live scratch buffer.
    let bytes = unsafe { CStr::from_ptr(home) }.to_bytes();
    Ok(PathBuf::from(std::ffi::OsStr::from_bytes(bytes)))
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

/// One fresh instance per request. No cached descriptor survives a step.
pub(crate) struct Native {
    home: PathBuf,
    home_id: AllocId,
    parents: HashMap<AllocId, Stamp>,
    decrements: HashMap<AllocId, u32>,
    #[cfg(test)]
    pub(crate) visits: Visits,
}

#[cfg(test)]
#[derive(Default)]
pub(crate) struct Visits {
    pub membership: usize,
    pub emptiness: usize,
    pub leaves: usize,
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
        let uid = rustix::process::getuid();
        if uid.is_root()
            || uid != rustix::process::geteuid()
            || rustix::process::getgid() != rustix::process::getegid()
            || !home.is_absolute()
        {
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
            parents: HashMap::new(),
            decrements: HashMap::new(),
            #[cfg(test)]
            visits: Visits::default(),
        })
    }

    fn bind(
        &mut self,
        scan: &ScanResult,
        n: Node<'_>,
        removing: bool,
        source: &mut CheckSource,
        cancel: &CancelToken,
    ) -> Result<Binding, Error> {
        let path = n.path();
        let parent = path.parent().ok_or(Error::Protected)?;
        let raw = path.file_name().ok_or(Error::Protected)?.as_bytes();
        if !path.is_absolute()
            || !component(raw)
            || protected(&path)
            || self.home.starts_with(&path)
            || n.object_id() == Some(self.home_id)
        {
            return Err(Error::Protected);
        }
        let name = CString::new(raw).map_err(|_| Error::Changed)?;
        *source = CheckSource::Enclosing(n.parent());
        let expected = parent_id(scan, n)?;
        check(cancel)?;
        let fd = directory(parent)?;
        check(cancel)?;
        let before = stat(&fd)?;
        if object(before) != expected {
            return Err(Error::Changed);
        }
        check(cancel)?;
        verify_path(&fd, parent)?;
        check(cancel)?;
        let vol = volume(&fd)?;
        let current = stamp(before, vol);
        if self
            .parents
            .get(&expected)
            .is_some_and(|old| *old != current)
        {
            return Err(Error::Changed);
        }
        if !self.parents.contains_key(&expected) {
            verify_chain(scan, n, parent, source, cancel)?;
        }
        check(cancel)?;
        *source = CheckSource::Entry;
        // Look up the stored spelling without enumerating siblings. For an
        // epoch file this same lookup must independently attest the times.
        let attrs = attributes::named(&fd, &name, n.epoch_birth()).map_err(|e| match e {
            LookupError::Io(errno) => Error::Io(errno),
            LookupError::Changed => Error::Changed,
            LookupError::Missing if n.epoch_birth() => Error::UnverifiedEpoch,
            LookupError::Missing => Error::Incomplete,
        })?;
        check(cancel)?;
        let m = entry(&fd, &name)?;
        if m.dev != before.dev {
            return Err(Error::Boundary);
        }
        if n.kind() != m.kind || n.object_id() != Some(object(m)) || n.mode() != m.mode {
            return Err(Error::Changed);
        }
        if n.epoch_birth() && !attributes::matches_epoch(attrs, m) {
            return Err(Error::UnverifiedEpoch);
        }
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
            let expected_dir = if removing {
                self.parents
                    .get(&object(m))
                    .copied()
                    .ok_or(Error::Incomplete)?
            } else {
                Stamp {
                    mtime: n.mtime_ns(),
                    ctime: n.ctime_ns(),
                    mode: n.mode(),
                    volume: vol,
                }
            };
            if stamp(m, vol) != expected_dir {
                return Err(Error::Changed);
            }
            #[cfg(test)]
            if removing {
                self.visits.emptiness += 1;
            } else {
                self.visits.membership += 1;
            }
            members(scan, n, &child, removing, cancel)?;
            check(cancel)?;
            if stamp(stat(&child)?, vol) != expected_dir {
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
        check(cancel)?;
        *source = CheckSource::Enclosing(n.parent());
        verify_path(&fd, parent)?;
        check(cancel)?;
        if stamp(stat(&fd)?, vol) != current {
            return Err(Error::Changed);
        }
        check(cancel)?;
        *source = CheckSource::Entry;
        let last = entry(&fd, &name)?;
        if object(last) != object(m)
            || last.kind != m.kind
            || stamp(last, vol) != stamp(m, vol)
            || last.nlink != m.nlink
            || last.size != m.size
        {
            return Err(Error::Changed);
        }
        // A standalone file can be the first binding of its parent. Only
        // publish verified stamps, including for a newly entered directory.
        self.parents.entry(expected).or_insert(current);
        if n.is_dir() && !removing {
            self.parents.insert(object(m), stamp(m, vol));
        }
        Ok(Binding {
            fd,
            name,
            parent: parent.to_owned(),
            meta: m,
            expected,
            volume: vol,
        })
    }
}

// Check the full recorded ancestry on first binding. Reopening a parent
// with NOFOLLOW_ANY and checking its descriptor path limits per-child work.
fn verify_chain(
    scan: &ScanResult,
    n: Node<'_>,
    parent: &Path,
    source: &mut CheckSource,
    cancel: &CancelToken,
) -> Result<(), Error> {
    let mut tree = n;
    let mut paths = parent.ancestors();
    while let Some(id) = tree.parent() {
        *source = CheckSource::Enclosing(Some(id));
        tree = scan.node(id);
        verify_ancestor(
            paths.next(),
            tree.object_id().ok_or(Error::Incomplete)?,
            cancel,
        )?;
    }
    *source = CheckSource::Enclosing(None);
    let anchors = scan.root_parents(tree.id()).ok_or(Error::Incomplete)?;
    for &expected in anchors {
        verify_ancestor(paths.next(), expected, cancel)?;
    }
    if paths.next().is_some() {
        return Err(Error::Incomplete);
    }
    Ok(())
}
fn verify_ancestor(
    path: Option<&Path>,
    expected: AllocId,
    cancel: &CancelToken,
) -> Result<(), Error> {
    let path = path.ok_or(Error::Incomplete)?;
    if expected.weak() {
        return Err(Error::Incomplete);
    }
    check(cancel)?;
    let fd = directory(path)?;
    check(cancel)?;
    if object(stat(&fd)?) != expected {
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
    expected: AllocId,
    volume: [i32; 2],
}

impl Backend for Native {
    fn begin(&mut self, request: &Request, cancel: &CancelToken) -> Result<(), Error> {
        request.protect_home(&self.home, self.home_id, cancel)
    }

    fn enter_directory(
        &mut self,
        scan: &ScanResult,
        n: Node<'_>,
        cancel: &CancelToken,
    ) -> Result<(), InspectionFailure> {
        let mut source = CheckSource::Entry;
        self.bind(scan, n, false, &mut source, cancel)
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
            .bind(scan, n, true, &mut source, cancel)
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
        let observed = match entry(&b.fd, &b.name) {
            Err(Error::Io(libc::ENOENT)) => Observation::Absent,
            Ok(m) if object(m) == object(b.meta) && m.kind == b.meta.kind => Observation::Remains,
            Ok(_) => Observation::Changed,
            _ => Observation::Unknown,
        };
        let uncertainty = (|| {
            verify_path(&b.fd, &b.parent)?;
            let now = stat(&b.fd)?;
            if object(now) != b.expected
                || volume(&b.fd)? != b.volume
                || self
                    .parents
                    .get(&b.expected)
                    .is_none_or(|old| old.mode != now.mode)
            {
                return Err(Error::Changed);
            }
            if call.is_ok() && observed == Observation::Absent {
                self.parents.insert(b.expected, stamp(now, b.volume));
                if !n.is_dir() && n.nlink() > 1 {
                    *self.decrements.entry(object(b.meta)).or_default() += 1;
                }
            } else if call.is_ok() || observed != Observation::Remains {
                return Err(Error::Uncertain);
            }
            Ok(())
        })()
        .err();
        Ok(Attempt {
            call,
            observed,
            uncertainty,
        })
    }
}

#[cfg(test)]
pub(crate) use tests::{fifo, peak_rss};

#[cfg(test)]
mod tests {
    use super::*;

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
