//! Directory enumeration with `getdents64` and per-entry `statx`.
//!
//! **No lost or invented entries (LINUX.0a, finding L1).**
//!
//! * `rustix::fs::Dir` is not used: on Linux it reports `ENOENT` from
//!   `getdents64` (a directory removed after it was opened) as the end of
//!   the directory, and the scanner would commit an empty, complete listing.
//!   Here every error is returned, with the entries read before it, and the
//!   directory becomes `unreadable`.
//! * A `rustix::fs::RawDir` borrows its buffer, and dropping it with
//!   records still in the buffer loses them (83 of 513 names in the study).
//!   [`FdSource::fill`] therefore drains everything one `getdents64` call
//!   returned into [`Pending`], which the reader keeps across
//!   `read_batch` calls together with the buffer.
//!
//! The system calls sit behind [`Source`] so that the buffering and error
//! logic can be tested with synthetic fills, as the Darwin bulk reader is.

use super::statx::{self, Record};
use crate::platform::{FsError, Kind, Listing, Meta, SysOp};
use rustix::fd::OwnedFd;
use rustix::fs::{AtFlags, FileType, RawDir};
use rustix::io::Errno;
use std::ffi::CStr;

/// Bytes for one `getdents64` call: hundreds of typical entries, and far
/// more than the largest single record (a 255-byte name).
const BUF_SIZE: usize = 32 * 1024;

/// Consecutive `EINTR` results retried before the read is reported as
/// interrupted: a worker must never spin on a fill that cannot progress.
const INTR_RETRIES: usize = 16;

/// Names listed by `getdents64` and not yet returned, in kernel order,
/// stored NUL-terminated so that `statx` can use them without a copy.
#[derive(Debug, Default)]
pub(crate) struct Pending {
    names: Vec<u8>,
    /// `(offset, length without the NUL, kind from d_type)`.
    items: Vec<(usize, usize, Kind)>,
    next: usize,
}

impl Pending {
    /// Appends one listed name.
    pub(crate) fn push(&mut self, name: &CStr, kind: Kind) {
        let bytes = name.to_bytes_with_nul();
        self.items.push((self.names.len(), bytes.len() - 1, kind));
        self.names.extend_from_slice(bytes);
    }

    fn is_drained(&self) -> bool {
        self.next >= self.items.len()
    }

    fn clear(&mut self) {
        self.names.clear();
        self.items.clear();
        self.next = 0;
    }

    /// The next name, or `None` when drained.
    fn pop(&mut self) -> Option<(&CStr, Kind)> {
        let &(off, len, kind) = self.items.get(self.next)?;
        self.next += 1;
        // Each item covers the bytes `push` copied, NUL included.
        let name = CStr::from_bytes_with_nul(self.names.get(off..=off + len)?).ok()?;
        Some((name, kind))
    }
}

/// The system calls of a [`Reader`].
pub(crate) trait Source: Send + std::fmt::Debug {
    /// One `getdents64` call: appends every record it returned (`.` and `..`
    /// included) to `out`. `Ok(false)` at the end of the directory.
    fn fill(&mut self, out: &mut Pending) -> Result<bool, Errno>;

    /// `statx(dirfd, name, AT_SYMLINK_NOFOLLOW | AT_NO_AUTOMOUNT, REQUEST)`.
    fn stat(&self, name: &CStr) -> Result<Record, Errno>;
}

/// The real source: an open, identity-verified directory descriptor and the
/// buffer `getdents64` fills.
#[derive(Debug)]
pub(crate) struct FdSource {
    fd: OwnedFd,
    buf: Vec<u8>,
}

impl FdSource {
    pub(crate) fn new(fd: OwnedFd) -> FdSource {
        FdSource {
            fd,
            buf: Vec::with_capacity(BUF_SIZE),
        }
    }

    /// The open directory, for checks that bracket the listing.
    pub(crate) fn fd(&self) -> &OwnedFd {
        &self.fd
    }
}

fn kind_from_dtype(t: FileType) -> Kind {
    match t {
        FileType::RegularFile => Kind::File,
        FileType::Directory => Kind::Dir,
        FileType::Symlink => Kind::Symlink,
        FileType::Unknown => Kind::Unknown,
        _ => Kind::Other,
    }
}

impl Source for FdSource {
    fn fill(&mut self, out: &mut Pending) -> Result<bool, Errno> {
        // A fresh RawDir holds no records: its first `next` is exactly one
        // getdents64 call, which continues at the descriptor's offset.
        let mut raw = RawDir::new(&self.fd, self.buf.spare_capacity_mut());
        match raw.next() {
            None => return Ok(false),
            Some(Err(e)) => return Err(e),
            Some(Ok(e)) => out.push(e.file_name(), kind_from_dtype(e.file_type())),
        }
        // Drain that call's records before the RawDir (and its view of the
        // buffer) is dropped. These `next` calls make no system call.
        while !raw.is_buffer_empty() {
            match raw.next() {
                Some(Ok(e)) => out.push(e.file_name(), kind_from_dtype(e.file_type())),
                Some(Err(e)) => return Err(e),
                None => break,
            }
        }
        Ok(true)
    }

    fn stat(&self, name: &CStr) -> Result<Record, Errno> {
        rustix::fs::statx(
            &self.fd,
            name,
            AtFlags::SYMLINK_NOFOLLOW | AtFlags::NO_AUTOMOUNT,
            statx::REQUEST,
        )
        .map(|x| Record::from(&x))
    }
}

/// Lists at most `limit` names of an open directory (`.` and `..`
/// excluded) without examining them, through [`Source::fill`]: every
/// `getdents64` error is returned, never taken as the end. `Ok(true)` when
/// the end of the directory was reached within the limit.
pub(crate) fn list_names<S: Source>(
    src: &mut S,
    limit: usize,
    out: &mut Vec<Vec<u8>>,
) -> Result<bool, Errno> {
    let mut pending = Pending::default();
    loop {
        pending.clear();
        let mut attempts = 0;
        let more = loop {
            match src.fill(&mut pending) {
                Err(Errno::INTR) if attempts < INTR_RETRIES => attempts += 1,
                r => break r?,
            }
        };
        while let Some((name, _)) = pending.pop() {
            let bytes = name.to_bytes();
            if bytes == b"." || bytes == b".." {
                continue;
            }
            if out.len() >= limit {
                return Ok(false);
            }
            out.push(bytes.to_vec());
        }
        if !more {
            return Ok(true);
        }
    }
}

/// Reads one directory in batches (see [`crate::platform::DirReader`]).
#[derive(Debug)]
pub(crate) struct Reader<S> {
    src: S,
    /// Mount ID of the directory itself: a child with another one is a
    /// mount point, whatever its kind or device.
    pub(super) dir_mnt_id: u64,
    pending: Pending,
    end: bool,
}

impl<S: Source> Reader<S> {
    pub(crate) fn new(src: S, dir_mnt_id: u64) -> Reader<S> {
        Reader {
            src,
            dir_mnt_id,
            pending: Pending::default(),
            end: false,
        }
    }

    /// The system calls behind this reader.
    pub(crate) fn source(&self) -> &S {
        &self.src
    }

    /// One `getdents64` fill into the drained queue, retrying `EINTR` a
    /// bounded number of times (nothing was consumed by an interrupted call).
    fn refill(&mut self) -> Result<bool, Errno> {
        self.pending.clear();
        let mut attempts = 0;
        loop {
            match self.src.fill(&mut self.pending) {
                Err(Errno::INTR) if attempts < INTR_RETRIES => attempts += 1,
                r => return r,
            }
        }
    }

    /// Appends up to `max` entries (excluding `.` and `..`). `Ok(false)`
    /// only once `getdents64` has reported the end of the directory. On an
    /// error the entries read so far stay in `out`.
    pub(crate) fn read_batch(&mut self, out: &mut Listing, max: usize) -> Result<bool, FsError> {
        let mut n = 0;
        while n < max {
            if self.pending.is_drained() {
                if self.end {
                    return Ok(false);
                }
                match self.refill() {
                    Ok(true) => continue,
                    Ok(false) => {
                        self.end = true;
                        return Ok(false);
                    }
                    Err(e) => return Err(FsError::os(SysOp::Readdir, e.raw_os_error())),
                }
            }
            let Reader {
                src,
                dir_mnt_id,
                pending,
                ..
            } = self;
            let Some((name, listed)) = pending.pop() else {
                continue;
            };
            let bytes = name.to_bytes();
            if bytes == b"." || bytes == b".." {
                continue;
            }
            let observed = src
                .stat(name)
                .map_err(|e| FsError::os(SysOp::Lstat, e.raw_os_error()))
                .and_then(|r| {
                    let (meta, mount, special) = r.for_scan(&mut out.displaced)?;
                    Ok((meta, mount, r.automount_trigger(), special))
                });

            match observed {
                Ok((mut meta, mnt_id, trigger, special)) => {
                    // An automount or referral point belongs to the
                    // filesystem it would mount, even before it is mounted
                    // (same mount ID): a boundary, never entered unasked.
                    meta.mount_point = mnt_id != *dir_mnt_id || trigger;
                    out.push_observed(bytes, meta, None, special);
                }
                // Only the kind from d_type survives in a failed public row:
                // no identity, no size.
                Err(e) => out.push(
                    bytes,
                    Meta {
                        kind: listed,
                        ..Meta::default()
                    },
                    Some(e),
                ),
            }
            n += 1;
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::super::statx::tests::{MNT, record};
    use super::*;
    use crate::platform::ErrClass;
    use std::collections::{HashMap, VecDeque};
    use std::ffi::CString;
    use std::sync::atomic::{AtomicUsize, Ordering};

    type Fill = Result<Vec<(Vec<u8>, Kind)>, Errno>;

    /// Scripted `getdents64` fills and `statx` answers. A name without a
    /// scripted answer is a complete file record on the directory's mount.
    #[derive(Debug, Default)]
    struct Fake {
        fills: VecDeque<Fill>,
        stats: HashMap<Vec<u8>, Result<super::Record, Errno>>,
        fill_calls: usize,
        stat_calls: AtomicUsize,
    }

    impl Source for Fake {
        fn fill(&mut self, out: &mut Pending) -> Result<bool, Errno> {
            self.fill_calls += 1;
            match self.fills.pop_front() {
                None => Ok(false),
                Some(Err(e)) => Err(e),
                Some(Ok(rows)) => {
                    for (name, kind) in rows {
                        out.push(&CString::new(name).unwrap(), kind);
                    }
                    Ok(true)
                }
            }
        }

        fn stat(&self, name: &CStr) -> Result<super::Record, Errno> {
            self.stat_calls.fetch_add(1, Ordering::SeqCst);
            self.stats
                .get(name.to_bytes())
                .copied()
                .unwrap_or(Ok(record(Kind::File, 1)))
        }
    }

    fn files(names: impl IntoIterator<Item = String>) -> Vec<(Vec<u8>, Kind)> {
        names
            .into_iter()
            .map(|n| (n.into_bytes(), Kind::File))
            .collect()
    }

    fn names(l: &Listing) -> Vec<String> {
        l.entries()
            .iter()
            .map(|e| String::from_utf8_lossy(l.name(e)).into_owned())
            .collect()
    }

    /// Drives a reader the way the pool does; returns the listing, the
    /// final error and the number of entries each call added.
    fn drain(src: Fake, max: usize) -> (Listing, Option<FsError>, Vec<usize>) {
        let mut r = Reader::new(src, MNT);
        let mut out = Listing::default();
        let mut added = Vec::new();
        loop {
            let before = out.len();
            let res = r.read_batch(&mut out, max);
            added.push(out.len() - before);
            assert!(out.len() - before <= max);
            match res {
                Ok(true) => continue,
                Ok(false) => return (out, None, added),
                Err(e) => return (out, Some(e), added),
            }
        }
    }

    /// LINUX.0a L1: batch boundaries never fall between a fill and its use,
    /// whatever their alignment with the kernel's records.
    #[test]
    fn every_name_once_across_fills_and_batch_limits() {
        let all: Vec<String> = (0..520).map(|i| format!("n{i:03}")).collect();
        let script = || {
            let mut fills: VecDeque<Fill> = VecDeque::new();
            let mut first = vec![(b".".to_vec(), Kind::Dir), (b"..".to_vec(), Kind::Dir)];
            first.extend(files(all[..1].iter().cloned()));
            fills.push_back(Ok(first));
            let mut at = 1;
            for size in [300, 2, 100, 117] {
                fills.push_back(Ok(files(all[at..at + size].iter().cloned())));
                at += size;
            }
            assert_eq!(at, all.len());
            Fake {
                fills,
                ..Fake::default()
            }
        };
        for max in [1, 7, 256] {
            let (out, err, added) = drain(script(), max);
            assert!(err.is_none());
            assert_eq!(names(&out), all, "max {max}");
            if max == 256 {
                assert_eq!(added, vec![256, 256, 8], "partial final batch");
            }
        }
    }

    #[test]
    fn dot_entries_are_not_entries() {
        let src = Fake {
            fills: VecDeque::from([Ok(vec![
                (b".".to_vec(), Kind::Dir),
                (b"..".to_vec(), Kind::Dir),
                (b"a".to_vec(), Kind::File),
            ])]),
            ..Fake::default()
        };
        let mut r = Reader::new(src, MNT);
        let mut out = Listing::default();
        assert_eq!(r.read_batch(&mut out, 1), Ok(true));
        assert_eq!(names(&out), ["a"]);
        assert_eq!(r.src.stat_calls.load(Ordering::SeqCst), 1);
        assert_eq!(r.read_batch(&mut out, 1), Ok(false));
    }

    #[test]
    fn failure_after_a_partial_listing_keeps_what_was_read() {
        let src = Fake {
            fills: VecDeque::from([
                Ok(files(["a", "b", "c"].map(String::from))),
                Err(Errno::NOENT),
            ]),
            ..Fake::default()
        };
        let (out, err, _) = drain(src, 2);
        assert_eq!(names(&out), ["a", "b", "c"]);
        let e = err.expect("the failure is surfaced");
        assert_eq!(
            (e.sys, e.class, e.errno),
            (SysOp::Readdir, ErrClass::Vanished, libc::ENOENT)
        );
    }

    /// A directory removed after it was opened is never an empty, complete
    /// listing (rustix's `Dir` reports this `ENOENT` as end of directory).
    #[test]
    fn removed_directory_is_an_error_not_an_empty_listing() {
        let src = Fake {
            fills: VecDeque::from([Err(Errno::NOENT)]),
            ..Fake::default()
        };
        let (out, err, _) = drain(src, 256);
        assert!(out.is_empty());
        assert_eq!(
            err.map(|e| (e.sys, e.errno)),
            Some((SysOp::Readdir, libc::ENOENT))
        );
    }

    #[test]
    fn interrupted_fills_are_retried_within_a_bound() {
        let src = Fake {
            fills: VecDeque::from([
                Err(Errno::INTR),
                Err(Errno::INTR),
                Ok(files(["a".to_owned()])),
            ]),
            ..Fake::default()
        };
        let (out, err, _) = drain(src, 256);
        assert_eq!((names(&out), err), (vec!["a".to_owned()], None));

        let src = Fake {
            fills: (0..100).map(|_| Err(Errno::INTR)).collect(),
            ..Fake::default()
        };
        let (out, err, _) = drain(src, 256);
        assert!(out.is_empty());
        let e = err.expect("a persistent interruption is surfaced");
        assert_eq!((e.sys, e.errno), (SysOp::Readdir, libc::EINTR));
    }

    #[test]
    fn end_of_directory_is_sticky() {
        let src = Fake {
            fills: VecDeque::from([Ok(files(["a".to_owned()]))]),
            ..Fake::default()
        };
        let mut r = Reader::new(src, MNT);
        let mut out = Listing::default();
        assert_eq!(r.read_batch(&mut out, 256), Ok(false));
        assert_eq!(r.src.fill_calls, 2);
        r.src.fills.push_back(Ok(files(["late".to_owned()])));
        assert_eq!(r.read_batch(&mut out, 256), Ok(false));
        assert_eq!(r.src.fill_calls, 2, "no getdents64 after the end");
        assert_eq!(names(&out), ["a"]);
    }

    #[test]
    fn pipe_evidence_never_comes_from_a_listing_hint() {
        use crate::platform::SpecialEvidence;

        let src = Fake {
            fills: VecDeque::from([Ok(vec![
                (b"fifo".to_vec(), Kind::Other),
                (b"file.c".to_vec(), Kind::File),
                (b"failed".to_vec(), Kind::Other),
                (b"regular".to_vec(), Kind::File),
            ])]),
            stats: HashMap::from([
                (b"file.c".to_vec(), Ok(record(Kind::Other, 7))),
                (b"failed".to_vec(), Err(Errno::IO)),
                (
                    b"regular".to_vec(),
                    Ok(Record {
                        mode: libc::S_IFSOCK as u16,
                        ..record(Kind::Other, 8)
                    }),
                ),
            ]),
            ..Fake::default()
        };
        let (out, err, _) = drain(src, 1);
        assert!(err.is_none());
        let e = out.entries();
        assert_eq!(
            (e[0].meta.kind, e[0].special),
            (Kind::File, SpecialEvidence::None)
        );
        assert_eq!(
            (e[1].meta.kind, e[1].special),
            (Kind::Other, SpecialEvidence::Fifo)
        );
        assert_eq!(
            (e[2].meta.kind, e[2].special),
            (Kind::Other, SpecialEvidence::None)
        );
        assert!(e[2].error.is_some());
        assert_eq!(
            (e[3].meta.kind, e[3].special),
            (Kind::Other, SpecialEvidence::Socket)
        );
    }

    #[test]
    fn failed_fifo_record_retains_only_the_returned_private_identity() {
        use crate::platform::SpecialEvidence;
        use rustix::fs::StatxFlags;

        for missing in [
            StatxFlags::empty(),
            StatxFlags::BTIME,
            StatxFlags::INO,
            StatxFlags::TYPE,
        ] {
            let peer = record(Kind::Other, 42);
            let mut partial = peer;
            partial.nlink = 2;
            partial.mask &= !(StatxFlags::BLOCKS | missing).bits();

            let src = Fake {
                fills: [Ok(files(["p", "q", "z"].map(String::from)))].into(),
                stats: HashMap::from([
                    (b"p".to_vec(), Ok(partial)),
                    (b"q".to_vec(), Ok(peer)),
                    (b"z".to_vec(), Ok(record(Kind::Other, 43))),
                ]),
                ..Fake::default()
            };
            let (out, err, _) = drain(src, 1);
            assert_eq!(err, None);
            let rows = out.entries();
            assert_eq!(rows.len(), 3);
            assert_eq!(rows[0].error.unwrap().errno, libc::ENOTSUP);
            assert_eq!(rows[0].meta.ino, 0);
            assert_eq!(rows[0].meta.kind, Kind::File);
            assert_eq!(rows[1].special, SpecialEvidence::Fifo);
            assert_eq!(rows[2].special, SpecialEvidence::Fifo);
            let m = rows[1].meta;
            assert_eq!(m.nlink, 1);

            if missing.is_empty() || missing == StatxFlags::BTIME {
                assert_eq!(
                    out.displaced,
                    [(m.id(), if missing.is_empty() { m.btime } else { 0 })]
                );
            } else {
                assert!(out.displaced.is_empty());
            }
        }
    }

    /// A failed examination keeps only the listed kind.
    #[test]
    fn failed_examinations_keep_only_the_listed_kind() {
        let mut incomplete = record(Kind::File, 9);
        incomplete.mask &= !rustix::fs::StatxFlags::INO.bits();
        let src = Fake {
            fills: VecDeque::from([Ok(vec![
                (b"denied".to_vec(), Kind::Dir),
                (b"gone".to_vec(), Kind::File),
                (b"partial".to_vec(), Kind::Symlink),
                (b"unknown".to_vec(), Kind::Unknown),
            ])]),
            stats: HashMap::from([
                (b"denied".to_vec(), Err(Errno::ACCESS)),
                (b"gone".to_vec(), Err(Errno::NOENT)),
                (b"partial".to_vec(), Ok(incomplete)),
                (b"unknown".to_vec(), Err(Errno::IO)),
            ]),
            ..Fake::default()
        };
        let (out, err, _) = drain(src, 256);
        assert!(err.is_none(), "per-entry failures do not fail the listing");
        let got: Vec<_> = out
            .entries()
            .iter()
            .map(|e| {
                let err = e.error.expect("each entry failed");
                (e.meta, err.sys, err.class, err.errno)
            })
            .collect();
        let only = |kind| Meta {
            kind,
            ..Meta::default()
        };
        assert_eq!(
            got,
            vec![
                (
                    only(Kind::Dir),
                    SysOp::Lstat,
                    ErrClass::Permission,
                    libc::EACCES
                ),
                (
                    only(Kind::File),
                    SysOp::Lstat,
                    ErrClass::Vanished,
                    libc::ENOENT
                ),
                (
                    only(Kind::Symlink),
                    SysOp::Lstat,
                    ErrClass::Other,
                    libc::ENOTSUP
                ),
                (
                    only(Kind::Unknown),
                    SysOp::Lstat,
                    ErrClass::Other,
                    libc::EIO
                ),
            ]
        );
    }

    /// The names-only listing used for `/proc` surfaces every error and
    /// reports saturation instead of truncating silently.
    #[test]
    fn names_are_bounded_and_errors_surface() {
        let script = |fills: Vec<Fill>| Fake {
            fills: fills.into(),
            ..Fake::default()
        };
        let mut out = Vec::new();
        let mut src = script(vec![
            Ok(vec![(b".".to_vec(), Kind::Dir), (b"1".to_vec(), Kind::Dir)]),
            Err(Errno::INTR),
            Ok(files(["2".to_owned(), "3".to_owned()])),
        ]);
        assert_eq!(list_names(&mut src, 8, &mut out), Ok(true));
        assert_eq!(out, [b"1".to_vec(), b"2".to_vec(), b"3".to_vec()]);
        assert_eq!(src.stat_calls.load(Ordering::SeqCst), 0, "names only");
        out.clear();
        let mut src = script(vec![Ok(files(["1", "2", "3"].map(String::from)))]);
        assert_eq!(list_names(&mut src, 2, &mut out), Ok(false), "saturated");
        assert_eq!(out.len(), 2);
        out.clear();
        let mut src = script(vec![Ok(files(["1".to_owned()])), Err(Errno::NOENT)]);
        assert_eq!(list_names(&mut src, 8, &mut out), Err(Errno::NOENT));
    }

    /// An automount point on the directory's own mount (an NFS referral)
    /// is a boundary too; the attribute on a plain entry is absent.
    #[test]
    fn automount_triggers_are_mount_points() {
        let mut trigger = record(Kind::Dir, 5);
        trigger.attributes = rustix::fs::StatxAttributes::AUTOMOUNT.bits();
        let src = Fake {
            fills: VecDeque::from([Ok(vec![
                (b"plain".to_vec(), Kind::Dir),
                (b"referral".to_vec(), Kind::Dir),
            ])]),
            stats: HashMap::from([
                (b"plain".to_vec(), Ok(record(Kind::Dir, 6))),
                (b"referral".to_vec(), Ok(trigger)),
            ]),
            ..Fake::default()
        };
        let (out, err, _) = drain(src, 256);
        assert!(err.is_none());
        let flags: Vec<_> = out
            .entries()
            .iter()
            .map(|e| (out.name(e).to_vec(), e.meta.mount_point, e.error.is_none()))
            .collect();
        assert_eq!(
            flags,
            vec![
                (b"plain".to_vec(), false, true),
                (b"referral".to_vec(), true, true)
            ]
        );
    }

    /// LINUX.0a L3: a mount ID other than the directory's marks a mount
    /// point for any kind, on the same device or not.
    #[test]
    fn other_mount_ids_are_mount_points() {
        let other = |kind| {
            let mut r = record(kind, 5);
            r.mnt_id = MNT + 1;
            r
        };
        let src = Fake {
            fills: VecDeque::from([Ok(vec![
                (b"bind".to_vec(), Kind::Dir),
                (b"leaf".to_vec(), Kind::File),
                (b"plain".to_vec(), Kind::File),
                (b"sub".to_vec(), Kind::Dir),
            ])]),
            stats: HashMap::from([
                (b"bind".to_vec(), Ok(other(Kind::Dir))),
                (b"leaf".to_vec(), Ok(other(Kind::File))),
                (b"sub".to_vec(), Ok(record(Kind::Dir, 6))),
            ]),
            ..Fake::default()
        };
        let (out, _, _) = drain(src, 256);
        let flags: Vec<_> = out
            .entries()
            .iter()
            .map(|e| (e.meta.kind, e.meta.mount_point))
            .collect();
        assert_eq!(
            flags,
            vec![
                (Kind::Dir, true),
                (Kind::File, true),
                (Kind::File, false),
                (Kind::Dir, false)
            ]
        );
    }
}
