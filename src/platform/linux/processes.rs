//! Read-only process inventory through procfs for live qualification
//! (`qualify::ProcessObserver`, docs/qualification.md *Linux*). The kernel
//! may deny or race every read; each gap lowers coverage and none reads as
//! absence.
//!
//! * **Listing.** Numeric entries of `/proc`, names only, through the
//!   provider's `getdents64` reader (errors surfaced, never an early end),
//!   at most [`PROCESSES`]; saturation or a second listing that differs is
//!   incomplete coverage.
//! * **Pinning.** Each process directory is held as an `O_PATH` descriptor
//!   for the whole inspection, and every record is read relative to it. Its
//!   start time (`stat` field 22) is read before and after; a change, or
//!   `ESRCH`/`ENOENT` from the held directory, loses the process and
//!   discards its pending associations (`qualify::process::inventory_indexed`).
//! * **Objects.** `cwd`, `root` and `fd/<n>` are magic links. They are
//!   examined with `statx` *following* the link ([`stat_link`]), which
//!   resolves the open object without opening it: never `open` through a
//!   magic link (that reopens FIFOs and devices). The identity is complete,
//!   birth time included, even for a deleted file.
//! * **Descriptors.** Only a descriptor whose `(device, inode)` a selected
//!   unit reviewed is read further: its `fdinfo/<n>` must name the same
//!   inode and mount (else the number was reused: incomplete), and `flags:`
//!   masked with `O_ACCMODE` gives the access mode. At most
//!   [`DESCRIPTORS`] per process.
//! * **Mappings.** `maps` gives device and inode but no birth time, so a
//!   match is only ever a weak association, never an established writer.
//!   At most [`MAPPINGS`] lines. `map_files` (privileged) is never read.
//! * **Locks.** `/proc/locks` (device and inode, a possibly stale holder) is
//!   a positive-only source of `Use::LockAssociation`. The holder it names
//!   cannot be pinned: it is recorded as `Holder::Unpinned` (or
//!   `Holder::Unnamed` for open file description and remote locks), and no
//!   start time is read for it.
//! * **Coverage.** `EACCES`/`EPERM` is denied, `ESRCH`/`ENOENT` lost, a
//!   bound or malformed record incomplete. A procfs that hides other users'
//!   processes (`hidepid=invisible|ptraceable`), or that is not the initial
//!   PID namespace's, makes coverage partial; a procfs that does not show
//!   this process as itself makes it unavailable. Descriptor tables and
//!   working directories unshared by individual threads
//!   (`/proc/<pid>/task/*`) are not examined.
//! * **Privacy.** Never `cmdline`, `environ` or memory; no command name,
//!   link text or procfs path is kept. Only selected associations and the
//!   counters leave this module. Every file is read whole through a size
//!   cap; a larger file is rejected, never truncated.

use super::reader::{FdSource, list_names};
use super::{admit, is_autofs, open_admitted, open_path, stat_fd, statx};
use crate::platform::{FileId, procfs};
use crate::qualify::process::{
    Holder, Inodes as Wanted, Start, Use, inventory_indexed, note, prepare_inodes,
};
use crate::qualify::{Coverage, Index, ProcessObserver, ResourceUse};
use crate::storage::AllocId;
use rustix::fd::{AsFd, AsRawFd, OwnedFd};
use rustix::fs::{AtFlags, CWD, Mode, OFlags, ResolveFlags, StatxFlags};
use rustix::io::Errno;
use std::cell::RefCell;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// Processes listed at most (as on Darwin).
pub const PROCESSES: usize = 32_768;
/// Descriptors examined per process at most (as on Darwin).
pub const DESCRIPTORS: usize = 4_096;
/// Mapping lines examined per process at most (as on Darwin).
pub const MAPPINGS: usize = 8_192;
const STAT_LIMIT: usize = 4 << 10;
const FDINFO_LIMIT: usize = 64 << 10;
const MAPS_LIMIT: usize = 8 << 20;
const LOCKS_LIMIT: usize = 8 << 20;
/// The inode of the initial PID namespace (`PROC_PID_INIT_INO`,
/// include/linux/proc_ns.h).
pub const PROC_PID_INIT_INO: u64 = 0xEFFF_FFFC;
/// `O_PATH` in `fdinfo` `flags:`: a reference without read or write access.
const O_PATH: u32 = 0o10_000_000;

#[derive(Debug, Default)]
pub struct Processes;

fn errno(e: crate::platform::FsError) -> Errno {
    Errno::from_raw_os_error(if e.errno == 0 { libc::EIO } else { e.errno })
}

/// Opens a procfs directory `name` relative to `parent` for listing: the
/// provider's `O_PATH` open, admission and `"."` open.
fn open_dir(parent: impl AsFd, name: &Path) -> Result<OwnedFd, Errno> {
    let at = open_path(parent, name)?;
    let rec = statx::Record::from(&stat_fd(&at)?);
    let autofs = is_autofs(&rustix::fs::fstatfs(&at)?);
    let expect = FileId {
        dev: statx::device(rec.dev_major, rec.dev_minor),
        ino: rec.ino,
    };
    let mnt_id = admit(&rec, autofs, expect).map_err(errno)?;
    open_admitted(&at, expect, mnt_id).map_err(errno)
}

fn is_procfs(fd: impl AsFd) -> Result<bool, Errno> {
    Ok(rustix::fs::fstatfs(fd)?.f_type == rustix::fs::PROC_SUPER_MAGIC)
}

/// Reads a procfs file relative to `dir` whole: read-only, non-blocking,
/// never a controlling terminal or a link, verified as procfs on the
/// descriptor. Larger than `limit` is `EFBIG`, never truncated.
fn read_file(dir: impl AsFd, name: &Path, limit: usize) -> Result<Vec<u8>, Errno> {
    let fd = rustix::fs::openat2(
        dir,
        name,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS,
    )?;
    if !is_procfs(&fd)? {
        return Err(Errno::IO);
    }
    let mut out = Vec::new();
    let mut chunk = vec![0u8; 16 << 10];
    let mut interrupted = 0;
    loop {
        match rustix::io::read(&fd, &mut chunk[..]) {
            Ok(0) => return Ok(out),
            Ok(n) => {
                if out.len() + n > limit {
                    return Err(Errno::FBIG);
                }
                out.extend_from_slice(&chunk[..n]);
            }
            Err(Errno::INTR) if interrupted < 16 => interrupted += 1,
            Err(e) => return Err(e),
        }
    }
}

/// The one examination that follows a link: `cwd`, `root`, `fd/<n>` and
/// `ns/pid` are procfs magic links, and `statx` without
/// `AT_SYMLINK_NOFOLLOW` resolves them to the object itself without
/// opening it. Never triggers an automount.
fn stat_link(dir: impl AsFd, name: &Path) -> Result<statx::Record, Errno> {
    rustix::fs::statx(dir, name, AtFlags::NO_AUTOMOUNT, statx::REQUEST)
        .map(|x| statx::Record::from(&x))
}

/// The allocation identity and mount ID of an examined object, if a
/// selected unit reviewed its `(device, inode)`; other objects (sockets,
/// pipes, unrelated files) are neither examined further nor counted.
fn reviewed(rec: &statx::Record, wanted: &Wanted) -> Option<Result<(AllocId, u64), Errno>> {
    if !StatxFlags::from_bits_retain(rec.mask).contains(StatxFlags::INO) {
        return Some(Err(Errno::IO));
    }
    let dev = statx::device(rec.dev_major, rec.dev_minor);
    if !wanted.contains_key(&(dev, rec.ino)) {
        return None;
    }
    Some(match statx::meta_of(rec) {
        Ok((meta, mnt_id)) => Ok((
            AllocId {
                dev: meta.dev,
                ino: meta.ino,
                btime: meta.btime,
            },
            mnt_id,
        )),
        Err(_) => Err(Errno::IO),
    })
}

/// The access mode of a descriptor whose examined object is `ino` on mount
/// `mnt_id`, from its fdinfo record. `None` when the record does not parse
/// or names another object (the number was reused in between).
pub fn descriptor_use(ino: u64, mnt_id: u64, fdinfo: &[u8]) -> Option<Use> {
    let info = procfs::fdinfo(fdinfo)?;
    if info.ino != Some(ino) || info.mnt_id != Some(mnt_id) {
        return None;
    }
    Some(if info.flags & O_PATH != 0 {
        Use::Unknown
    } else {
        match info.flags & procfs::ACCMODE {
            0 => Use::ReadDescriptor,
            1 | 2 => Use::WritableDescriptor,
            _ => Use::Unknown,
        }
    })
}

fn decimal(n: impl std::fmt::Display) -> std::path::PathBuf {
    n.to_string().into()
}

/// The start identity of a pinned process.
fn start_of(dir: impl AsFd) -> Result<Start, i32> {
    let stat = read_file(dir, Path::new("stat"), STAT_LIMIT).map_err(|e| e.raw_os_error())?;
    procfs::start_time(&stat)
        .map(Start::BootTicks)
        .ok_or(libc::EIO)
}

/// The holder a `/proc/locks` entry names. Its number cannot be pinned (the
/// process may have exited and the number been reused), so no start time
/// is read for it; a non-positive number names no local process (`-1` for
/// an open file description lock, a negative one for a remote lock).
fn lock_holder(pid: i32) -> Holder {
    if pid > 0 {
        Holder::Unpinned { pid }
    } else {
        Holder::Unnamed
    }
}

fn descriptors(
    dir: &OwnedFd,
    wanted: &Wanted,
    stop: &dyn Fn() -> bool,
    c: &mut Coverage,
    emit: &mut dyn FnMut(AllocId, Use),
) {
    let fd_dir = match open_dir(dir, Path::new("fd")) {
        Ok(fd) => fd,
        Err(e) => return note(c, e.raw_os_error()),
    };
    let mut src = FdSource::new(fd_dir);
    let mut names = Vec::new();
    match list_names(&mut src, DESCRIPTORS, &mut names) {
        Ok(true) => {}
        Ok(false) => c.incomplete += 1,
        Err(e) => note(c, e.raw_os_error()),
    }
    for name in names {
        if stop() {
            return;
        }
        if !name.iter().all(u8::is_ascii_digit) {
            c.incomplete += 1;
            continue;
        }
        let name = Path::new(OsStr::from_bytes(&name));
        let (id, mnt_id) = match stat_link(src.fd(), name).map(|r| reviewed(&r, wanted)) {
            Ok(None) => continue,
            Ok(Some(Ok(o))) => o,
            Ok(Some(Err(e))) | Err(e) => {
                note(c, e.raw_os_error());
                // One refusal stands for the whole table (`resources`).
                if matches!(e, Errno::ACCESS | Errno::PERM) {
                    return;
                }
                continue;
            }
        };
        match read_file(dir, &Path::new("fdinfo").join(name), FDINFO_LIMIT) {
            Ok(info) => match descriptor_use(id.ino, mnt_id, &info) {
                Some(usage) => emit(id, usage),
                None => c.incomplete += 1,
            },
            Err(e) => note(c, e.raw_os_error()),
        }
    }
}

fn mappings(
    dir: &OwnedFd,
    stop: &dyn Fn() -> bool,
    c: &mut Coverage,
    emit: &mut dyn FnMut(AllocId, Use),
) {
    let text = match read_file(dir, Path::new("maps"), MAPS_LIMIT) {
        Ok(t) => t,
        Err(e) => return note(c, e.raw_os_error()),
    };
    let Some(body) = text
        .strip_suffix(b"\n")
        .or(text.is_empty().then_some(&[][..]))
    else {
        c.incomplete += 1;
        return;
    };
    for (n, line) in body.split(|&b| b == b'\n').enumerate() {
        if body.is_empty() || stop() {
            return;
        }
        if n >= MAPPINGS {
            c.incomplete += 1;
            return;
        }
        match procfs::maps_line(line) {
            Ok(Some(m)) => {
                let usage = match (m.write, m.shared) {
                    (false, _) => Use::ReadMapping,
                    (true, true) => Use::SharedWritableMapping,
                    (true, false) => Use::CopyOnWriteMapping,
                };
                // Without a birth time the shared matcher reports a weak
                // association, whatever the permissions.
                emit(
                    AllocId {
                        dev: statx::device(m.major, m.minor),
                        ino: m.ino,
                        btime: 0,
                    },
                    usage,
                );
            }
            Ok(None) => {}
            Err(()) => c.incomplete += 1,
        }
    }
}

/// Every record of one pinned process. Access to `cwd`, `root`, `fd` and
/// `maps` is checked per process (`ptrace_may_access`): the first refusal
/// stands for the rest, so a process is counted denied once.
fn resources(
    dir: &OwnedFd,
    wanted: &Wanted,
    stop: &dyn Fn() -> bool,
    c: &mut Coverage,
    emit: &mut dyn FnMut(AllocId, Use),
) {
    let denied = |c: &Coverage, before: usize| c.denied > before;
    let before = c.denied;
    for (name, usage) in [("cwd", Use::WorkingDirectory), ("root", Use::RootDirectory)] {
        match stat_link(dir, Path::new(name)).map(|r| reviewed(&r, wanted)) {
            Ok(None) => {}
            Ok(Some(Ok((id, _)))) => emit(id, usage),
            Ok(Some(Err(e))) | Err(e) => note(c, e.raw_os_error()),
        }
        if denied(c, before) {
            return;
        }
    }
    if stop() {
        return;
    }
    descriptors(dir, wanted, stop, c, emit);
    if stop() || denied(c, before) {
        return;
    }
    mappings(dir, stop, c, emit);
}

/// The open procfs root, its identity and mount.
struct Proc {
    fd: OwnedFd,
    id: (u64, u64),
    mnt_id: u64,
}

fn open_proc() -> Result<Proc, Errno> {
    let fd = open_dir(CWD, Path::new("/proc"))?;
    if !is_procfs(&fd)? {
        return Err(Errno::IO);
    }
    let rec = statx::Record::from(&stat_fd(&fd)?);
    Ok(Proc {
        id: (statx::device(rec.dev_major, rec.dev_minor), rec.ino),
        mnt_id: rec.mnt_id,
        fd,
    })
}

/// The numeric entries of `/proc`, sorted, and whether the bound was
/// reached.
fn pids(proc: &Proc) -> Result<(Vec<i32>, bool), Errno> {
    let mut src = FdSource::new(open_dir(&proc.fd, Path::new("."))?);
    let mut names = Vec::new();
    // Non-numeric entries are a few dozen; the bound applies to processes.
    let complete = list_names(&mut src, PROCESSES + 1024, &mut names)?;
    let mut ids: Vec<i32> = names
        .iter()
        .filter(|n| n.iter().all(u8::is_ascii_digit))
        .filter_map(|n| std::str::from_utf8(n).ok()?.parse().ok())
        .filter(|&p| p > 0)
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let full = !complete || ids.len() > PROCESSES;
    ids.truncate(PROCESSES);
    Ok((ids, full))
}

/// How much of the system the procfs instance shows this process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    Full,
    /// Processes outside a non-initial PID namespace are invisible.
    Partial,
    /// The procfs instance does not show this process as itself.
    Unavailable,
}

fn scope(proc: &Proc) -> Scope {
    let me = decimal(rustix::process::getpid().as_raw_nonzero());
    let Ok(dir) = open_path(&proc.fd, &me) else {
        return Scope::Unavailable;
    };
    // This process's own `/proc` descriptor, seen through procfs's entry
    // for its PID, must be that directory: then procfs numbers processes
    // in this process's PID namespace.
    let own = Path::new("fd").join(decimal(proc.fd.as_raw_fd()));
    match stat_link(&dir, &own) {
        Ok(r) if (statx::device(r.dev_major, r.dev_minor), r.ino) == proc.id => {}
        _ => return Scope::Unavailable,
    }
    match stat_link(&dir, Path::new("ns/pid")) {
        Ok(ns) if ns.ino == PROC_PID_INIT_INO => Scope::Full,
        _ => Scope::Partial,
    }
}

/// Whether this procfs mount hides other users' processes, or that cannot
/// be established.
fn hidden(proc: &Proc) -> bool {
    let Ok(table) = super::mounts::table() else {
        return true;
    };
    table
        .iter()
        .find(|m| m.id == proc.mnt_id)
        .is_none_or(|m| procfs::hides_processes(&m.super_options))
}

/// Positive-only lock associations from `/proc/locks`. An unreadable or
/// absent table (`subset=pid`) adds nothing and removes nothing. The
/// holder is recorded as the kernel names it ([`lock_holder`]): no process
/// is read for it.
fn locks(
    proc: &Proc,
    wanted: &Wanted,
    stop: &dyn Fn() -> bool,
    found: &mut dyn FnMut(usize, ResourceUse),
) {
    let Ok(text) = read_file(&proc.fd, Path::new("locks"), LOCKS_LIMIT) else {
        return;
    };
    let mut hits = std::collections::BTreeSet::new();
    for line in text.split(|&b| b == b'\n').filter(|l| !l.is_empty()) {
        if stop() {
            return;
        }
        let Ok(Some(lock)) = procfs::locks_line(line) else {
            continue;
        };
        let dev = statx::device(lock.major, lock.minor);
        let Some(owners) = wanted.get(&(dev, lock.ino)) else {
            continue;
        };
        let holder = lock_holder(lock.pid);
        for &owner in owners {
            hits.insert((
                owner,
                ResourceUse {
                    holder,
                    object: AllocId {
                        dev,
                        ino: lock.ino,
                        btime: 0,
                    },
                    usage: Use::LockAssociation,
                },
            ));
        }
    }
    for (owner, hit) in hits {
        found(owner, hit);
    }
}

/// Inspects the listed processes `ids` (for tests and the observer).
pub fn inventory(
    ids: &[i32],
    index: &Index,
    stop: &dyn Fn() -> bool,
    found: &mut dyn FnMut(usize, ResourceUse),
) -> Coverage {
    let Ok(proc) = open_proc() else {
        return Coverage {
            unavailable: true,
            ..Default::default()
        };
    };
    let wanted = match prepare_inodes(index, ids.len(), stop) {
        Ok(map) => map,
        Err(partial) => return partial,
    };
    inventory_in(&proc, ids, index, &wanted, stop, found)
}

fn inventory_in(
    proc: &Proc,
    ids: &[i32],
    index: &Index,
    wanted: &Wanted,
    stop: &dyn Fn() -> bool,
    found: &mut dyn FnMut(usize, ResourceUse),
) -> Coverage {
    // The pinned directory of the process being inspected, shared by its
    // two identity reads and the inspection between them.
    let pinned: RefCell<Option<(i32, OwnedFd)>> = RefCell::new(None);
    inventory_indexed(
        ids,
        index,
        wanted,
        stop,
        found,
        |pid| {
            let mut p = pinned.borrow_mut();
            if p.as_ref().map(|(held, _)| *held) != Some(pid) {
                *p = None;
                let dir = open_path(&proc.fd, &decimal(pid)).map_err(|e| e.raw_os_error())?;
                *p = Some((pid, dir));
            }
            let Some((_, dir)) = p.as_ref() else {
                return Err(libc::EIO);
            };
            start_of(dir)
        },
        |pid, c, emit| {
            let p = pinned.borrow();
            match p.as_ref() {
                Some((held, dir)) if *held == pid => resources(dir, wanted, stop, c, emit),
                _ => c.incomplete += 1,
            }
        },
    )
}

impl ProcessObserver for Processes {
    fn observe(
        &self,
        index: &Index,
        stop: &dyn Fn() -> bool,
        found: &mut dyn FnMut(usize, ResourceUse),
    ) -> Coverage {
        let unavailable = Coverage {
            unavailable: true,
            ..Default::default()
        };
        if index.is_empty() || stop() {
            return unavailable;
        }
        let Ok(proc) = open_proc() else {
            return unavailable;
        };
        let scope = scope(&proc);
        if scope == Scope::Unavailable {
            return unavailable;
        }
        let Ok((ids, full)) = pids(&proc) else {
            return unavailable;
        };
        let wanted = match prepare_inodes(index, ids.len(), stop) {
            Ok(map) => map,
            Err(partial) => return partial,
        };
        let mut c = inventory_in(&proc, &ids, index, &wanted, stop, found);
        if full || stop() || !pids(&proc).is_ok_and(|(now, full)| !full && now == ids) {
            c.incomplete += 1
        }
        if scope == Scope::Partial {
            c.incomplete += 1
        }
        if hidden(&proc) {
            c.incomplete += 1
        }
        if !stop() {
            locks(&proc, &wanted, stop, found);
        }
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_selection_builds_one_inode_index_per_inventory() {
        let key = |ino| AllocId {
            dev: 1,
            ino,
            btime: 2,
        };
        let index: Index = (0..65_536).map(|ino| (key(ino), vec![0])).collect();
        // Measure one complete construction. An empty PID list then
        // isolates the inventory's index work from all per-PID polls.
        let polls = std::cell::Cell::new(0);
        let count = || {
            polls.set(polls.get() + 1);
            false
        };
        assert_eq!(
            prepare_inodes(&index, 0, &count).unwrap().len(),
            index.len()
        );
        let one_build = polls.replace(0);
        assert!(one_build > 1);
        let coverage = inventory(&[], &index, &count, &mut |_, _| unreachable!());
        assert!(!coverage.partial());
        assert_eq!(polls.replace(0), one_build);

        // The full observer lists the PIDs before indexing. Cancellation
        // halfway through the build cannot reach a PID or the lock table.
        let partial = Processes.observe(
            &index,
            &|| {
                count();
                polls.get() >= one_build / 2
            },
            &mut |_, _| panic!("published an interrupted inventory"),
        );
        assert!(partial.listed > 0);
        assert_eq!((partial.identified, partial.incomplete), (0, 1));
        assert_eq!(polls.get(), one_build / 2);
    }

    #[test]
    fn descriptor_modes_require_the_examined_object() {
        let info = |flags: &str| format!("pos:\t0\nflags:\t{flags}\nmnt_id:\t26\nino:\t77\n");
        for (flags, usage) in [
            ("0100000", Use::ReadDescriptor),
            ("0100001", Use::WritableDescriptor),
            ("0100002", Use::WritableDescriptor),
            ("02000003", Use::Unknown),
            ("012000000", Use::Unknown),
        ] {
            assert_eq!(
                descriptor_use(77, 26, info(flags).as_bytes()),
                Some(usage),
                "{flags}"
            );
        }
        // Reused between the examination and fdinfo: another inode or mount.
        assert_eq!(descriptor_use(78, 26, info("0100002").as_bytes()), None);
        assert_eq!(descriptor_use(77, 27, info("0100002").as_bytes()), None);
        // A kernel without `ino:` cannot confirm the object.
        assert_eq!(
            descriptor_use(77, 26, b"pos:\t0\nflags:\t0100002\nmnt_id:\t26\n"),
            None
        );
        assert_eq!(descriptor_use(77, 26, b"garbage"), None);
    }

    /// A lock table names a process number it cannot pin, or none at all:
    /// never a start time.
    #[test]
    fn lock_holders_are_never_pinned() {
        assert_eq!(lock_holder(42), Holder::Unpinned { pid: 42 });
        for pid in [0, -1, -7] {
            assert_eq!(lock_holder(pid), Holder::Unnamed, "{pid}");
        }
    }

    #[test]
    fn this_process_is_seen_in_its_own_namespace() {
        let proc = open_proc().unwrap();
        assert_ne!(scope(&proc), Scope::Unavailable);
        let (ids, _) = pids(&proc).unwrap();
        let me = rustix::process::getpid().as_raw_nonzero().get();
        assert!(ids.contains(&me));
        assert!(ids.windows(2).all(|w| w[0] < w[1]));
        let dir = open_path(&proc.fd, &decimal(me)).unwrap();
        assert!(matches!(start_of(&dir), Ok(Start::BootTicks(t)) if t > 0));
    }

    #[test]
    fn oversized_files_are_rejected_not_truncated() {
        let proc = open_proc().unwrap();
        let me = decimal(rustix::process::getpid().as_raw_nonzero());
        let dir = open_path(&proc.fd, &me).unwrap();
        let stat = read_file(&dir, Path::new("stat"), STAT_LIMIT).unwrap();
        assert!(stat.ends_with(b"\n"));

        // The kernel rewrites `stat` on every read, so its length can shrink
        // between two of them. The process name stays the same.
        let comm = Path::new("comm");
        let name = read_file(&dir, comm, STAT_LIMIT).unwrap();
        assert!(name.len() > 1 && name.ends_with(b"\n"));
        assert_eq!(read_file(&dir, comm, name.len()), Ok(name.clone()));
        assert_eq!(read_file(&dir, comm, name.len() - 1), Err(Errno::FBIG));

        // A link in the name is refused, never followed.
        assert_eq!(
            read_file(&proc.fd, Path::new("self/stat"), STAT_LIMIT),
            Err(Errno::LOOP)
        );
    }
}
