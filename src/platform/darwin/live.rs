//! Descriptor-bound metadata observations. File contents are never opened.
use super::meta_from_stat;
use crate::platform::Meta;
use crate::qualify::{Directory, FileObserver, Mounts, Reason};
use crate::storage::AllocId;
use rustix::fd::{AsRawFd, OwnedFd};
use rustix::fs::{self, AtFlags, Mode, OFlags};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Default)]
pub struct Live;
fn error(e: rustix::io::Errno) -> Reason {
    match e {
        rustix::io::Errno::NOENT => Reason::Missing,
        rustix::io::Errno::LOOP | rustix::io::Errno::NOTDIR => Reason::KindChanged,
        _ => Reason::Unreadable(e.raw_os_error()),
    }
}
fn stat(fd: &OwnedFd) -> Result<Meta, Reason> {
    fs::fstat(fd).map(|s| meta_from_stat(&s)).map_err(error)
}
fn check(m: Meta, expected: AllocId) -> Result<(), Reason> {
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
fn walk(
    path: &Path,
    anchors: &[(PathBuf, AllocId)],
    stop: &dyn Fn() -> bool,
) -> Result<(OwnedFd, Meta, Option<bool>), Reason> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut fd = fs::open("/", flags, Mode::empty()).map_err(error)?;
    let mut prefix = PathBuf::from("/");
    let mut components = path.components();
    if components.next() != Some(Component::RootDir) {
        return Err(Reason::UnobservedContext);
    }
    let mut parent_dev = None;
    if let Some((_, expected)) = anchors.iter().find(|(p, _)| p == &prefix) {
        check(stat(&fd)?, *expected)?
    }
    for c in components {
        if stop() {
            return Err(Reason::Cancelled);
        }
        let Component::Normal(name) = c else {
            return Err(Reason::UnobservedContext);
        };
        parent_dev = Some(stat(&fd)?.dev);
        fd = fs::openat(&fd, name, flags, Mode::empty()).map_err(error)?;
        prefix.push(name);
        // Defer the last binding to directory(), so a failed identity check
        // cannot hide the independently observed mount on this descriptor.
        if prefix != path
            && let Some((_, expected)) = anchors.iter().find(|(p, _)| *p == prefix)
        {
            check(stat(&fd)?, *expected)?;
            verify_name(&fd, name)?;
        }
    }
    let meta = stat(&fd)?;
    let device_change = parent_dev.is_some_and(|dev| dev != meta.dev);
    let boundary = if device_change {
        Some(true)
    } else {
        mount_status(&fd)
    };
    Ok((fd, meta, boundary))
}
fn verify_name(fd: &OwnedFd, name: &OsStr) -> Result<(), Reason> {
    // Darwin lookups may fold case and normalize Unicode. Opening an inode
    // alone does not establish that the reviewed spelling survived a rename.
    let mut path = [0u8; libc::MAXPATHLEN as usize];
    // SAFETY: F_GETPATH writes at most MAXPATHLEN bytes to this writable buffer.
    let rc = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETPATH, path.as_mut_ptr()) };
    let actual = std::ffi::CStr::from_bytes_until_nul(&path)
        .ok()
        .and_then(|p| Path::new(OsStr::from_bytes(p.to_bytes())).file_name());
    if rc != 0 || actual != Some(name) {
        return Err(Reason::NamespaceUnconfirmed);
    }
    Ok(())
}
fn mount_status(fd: &OwnedFd) -> Option<bool> {
    let mut attrs = libc::attrlist {
        bitmapcount: 5,
        reserved: 0,
        commonattr: libc::ATTR_CMN_RETURNED_ATTRS,
        volattr: 0,
        dirattr: libc::ATTR_DIR_MOUNTSTATUS,
        fileattr: 0,
        forkattr: 0,
    };
    // length, five returned bitmaps, then the requested 32-bit attribute
    let mut words = [0u32; 7];
    // SAFETY: the descriptor remains open, attrlist and the aligned output buffer
    // are valid for the call, and the byte count is their actual buffer size.
    let result = unsafe {
        libc::fgetattrlist(
            fd.as_raw_fd(),
            (&raw mut attrs).cast(),
            words.as_mut_ptr().cast(),
            size_of_val(&words),
            0,
        )
    };
    (result == 0
        && words[0] as usize == size_of_val(&words)
        && words[3] & libc::ATTR_DIR_MOUNTSTATUS != 0)
        .then_some(words[6] & libc::DIR_MNTSTATUS_MNTPOINT != 0)
}

impl FileObserver for Live {
    fn live_locations(
        &self,
        expected: &crate::classify::Locations,
        stop: &dyn Fn() -> bool,
    ) -> Option<crate::classify::Locations> {
        use crate::{classify::Locations, targets};
        use std::sync::atomic::{AtomicBool, Ordering};
        let home = Path::new(OsStr::from_bytes(&expected.home));
        if !home.is_absolute() || stop() {
            return None;
        }
        // Resolve with the original registry. An existing or inaccessible
        // config could affect the resulting locations. Never read its contents.
        let unknown = AtomicBool::new(false);
        let config = |p: &Path| {
            let missing = (|| {
                let fd = match walk(p.parent()?, &[], &|| false) {
                    Ok((fd, _, _)) => fd,
                    Err(Reason::Missing) => return Some(true),
                    Err(_) => return None,
                };
                Some(matches!(
                    fs::statat(&fd, p.file_name()?, AtFlags::SYMLINK_NOFOLLOW),
                    Err(rustix::io::Errno::NOENT)
                ))
            })();
            if missing != Some(true) {
                unknown.store(true, Ordering::Relaxed)
            }
            None
        };
        let observed = targets::resolve(&targets::Env {
            home: home.into(),
            getenv: &targets::system_getenv,
            read_file: &config,
            probe: None,
        });
        if unknown.load(Ordering::Relaxed)
            || stop()
            || expected
                .targets
                .iter()
                .any(|t| t.2 == targets::Source::Tool)
        {
            return None;
        }
        Some(Locations::from_targets(home, &observed))
    }
    fn mounts(&self) -> Result<Mounts, i32> {
        super::volumes::mount_records()
            .map_err(|e| e.errno)
            .and_then(|records| {
                let mut mounts = Mounts::new();
                for s in records {
                    let end = s
                        .f_mntonname
                        .iter()
                        .position(|&c| c == 0)
                        .ok_or(libc::EINVAL)?;
                    let bytes: Vec<_> = s.f_mntonname[..end].iter().map(|&c| c as u8).collect();
                    // SAFETY: Darwin fsid_t is two int32_t words, both valid for every bit pattern.
                    let id = unsafe { std::mem::transmute::<libc::fsid_t, [i32; 2]>(s.f_fsid) };
                    if mounts
                        .insert(PathBuf::from(OsStr::from_bytes(&bytes)), id)
                        .is_some()
                    {
                        return Err(libc::EAGAIN);
                    }
                }
                Ok(mounts)
            })
    }
    fn directory(
        &self,
        path: &Path,
        anchors: &[(PathBuf, AllocId)],
        list: Option<usize>,
        unit: bool,
        stop: &dyn Fn() -> bool,
    ) -> Result<Directory, Reason> {
        let (fd, before, boundary) = walk(path, anchors, stop)?;
        let binding = if let Some((_, expected)) = anchors.iter().find(|(p, _)| p == path) {
            check(before, *expected).and_then(|()| match path.file_name() {
                Some(name) => verify_name(&fd, name),
                None => Ok(()),
            })
        } else {
            Ok(())
        };
        if unit && boundary == Some(true) {
            return Ok(Directory {
                meta: before,
                boundary,
                partial: binding.err().map(|r| (r, path.to_owned())),
                children: BTreeMap::new(),
            });
        }
        binding?;
        let mut children = BTreeMap::new();
        let mut subject = path.to_owned();
        let partial = (|| -> Result<(), Reason> {
            if let Some(limit) = list {
                let mut dir = fs::Dir::read_from(&fd).map_err(error)?;
                while let Some(entry) = dir.read() {
                    if stop() {
                        return Err(Reason::Cancelled);
                    }
                    let entry = entry.map_err(error)?;
                    let name = entry.file_name();
                    let bytes = name.to_bytes();
                    if matches!(bytes, b"." | b"..") {
                        continue;
                    }
                    if children.len() >= limit {
                        // The retained prefix already exceeds the reviewed count.
                        // The unexamined name itself might have existed before.
                        return Err(Reason::IncompleteWalk);
                    }
                    let m = fs::statat(&fd, name, AtFlags::SYMLINK_NOFOLLOW).map_err(|e| {
                        subject.push(OsStr::from_bytes(bytes));
                        // An entry vanished between readdir and stat. It may be a new name.
                        if e == rustix::io::Errno::NOENT {
                            Reason::DirectoryChanged
                        } else {
                            error(e)
                        }
                    })?;
                    if children
                        .insert(bytes.to_vec(), meta_from_stat(&m))
                        .is_some()
                    {
                        return Err(Reason::DirectoryChanged);
                    }
                }
                let after = stat(&fd)?;
                if before.mtime != after.mtime || before.ctime != after.ctime {
                    return Err(Reason::DirectoryChanged);
                }
            }
            Ok(())
        })()
        .err()
        .map(|reason| (reason, subject));
        Ok(Directory {
            partial,
            meta: before,
            children,
            boundary,
        })
    }
}
