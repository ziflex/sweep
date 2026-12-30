//! `getattrlistbulk(2)` backend: one system call returns names and
//! attributes of many entries, instead of one `fstatat` per entry.
//!
//! The only `unsafe` here is the FFI call itself; parsing the returned buffer
//! and applying the attribute contract ([`attrbuf::check`]) is safe,
//! bounds-checked code in [`crate::platform::attrbuf`].
//!
//! # Recovery and fallback
//!
//! * An entry that misses a required attribute, or carries a per-entry
//!   error, is re-examined with `fstatat(dirfd, name, AT_SYMLINK_NOFOLLOW)`.
//!   If that fails too, the entry is reported with that error: it is never
//!   accepted with defaulted values.
//! * If the filesystem cannot serve `getattrlistbulk` at all ([`falls_back`])
//!   or returns a buffer that does not parse, the reader switches to
//!   `readdir` + `fstatat` **on the same descriptor**, rewound to the start
//!   (same verified directory, no path lookup, one descriptor). Names this
//!   reader already returned are skipped, so a failure after a partial bulk
//!   enumeration does not duplicate entries.
//! * Any other error (permission, I/O, ...) is a real failure: it is
//!   returned as such, with the entries read so far.

use super::{FstatatDir, fstatat_name, read_fstatat};
use crate::platform::attrbuf::{self, BulkEntry, REQ_COMMON, REQ_DIR, REQ_FILE, Verdict};
use crate::platform::{FsError, Kind, Listing, Meta, SpecialEvidence, SysOp};
use rustix::fd::{AsRawFd, OwnedFd};
use std::collections::HashMap;
use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;

// The no-follow stat and named lookup establish the directory observation.
// Missing bulk fields can be recovered there, but a conflicting successful
// record must not contribute to an epoch exception.
fn agrees_with_directory(row: &BulkEntry<'_>, stat: &Meta) -> bool {
    use attrbuf::*;
    let [bits, _, dir, file, _] = row.returned;
    let m = &row.meta;
    // A full record must itself pass the parser's proof checks. A partial
    // one must still agree on every comparable field it supplies.
    let complete = bits & COMPARISON_COMMON == COMPARISON_COMMON && dir & ATTR_DIR_MOUNTSTATUS != 0;
    (!complete || m.epoch_birth)
        && !m.mount_point
        && file == 0
        && (bits & ATTR_CMN_OBJTYPE == 0 || m.kind == stat.kind)
        && common_fields_agree(row, stat)
}

// A no-follow stat can replace an incomplete bulk observation. It cannot
// resolve a contradiction between two successful observations.
fn fallback_special(
    row: &BulkEntry<'_>,
    bulk: SpecialEvidence,
    stat: &Meta,
    special: SpecialEvidence,
) -> SpecialEvidence {
    use attrbuf::*;

    if row.errno != 0 || (bulk == SpecialEvidence::None && special == SpecialEvidence::None) {
        return special;
    }

    let [bits, _, dir, file, _] = row.returned;
    let m = &row.meta;
    let agrees = special.identified()
        && (bits & ATTR_CMN_OBJTYPE == 0 || bulk == special)
        && dir == 0
        && common_fields_agree(row, stat)
        && (file & ATTR_FILE_ALLOCSIZE == 0 || m.allocated == stat.allocated)
        && (file & ATTR_FILE_DATALENGTH == 0 || m.size == stat.size)
        && (file & ATTR_FILE_LINKCOUNT == 0 || m.nlink == stat.nlink);

    if agrees {
        special
    } else {
        SpecialEvidence::Unverified
    }
}

fn common_fields_agree(row: &BulkEntry<'_>, stat: &Meta) -> bool {
    use attrbuf::*;

    let bits = row.returned[0];
    let m = &row.meta;

    (bits & ATTR_CMN_DEVID == 0 || m.dev == stat.dev)
        && (bits & ATTR_CMN_FILEID == 0 || m.ino == stat.ino)
        && (bits & ATTR_CMN_CRTIME == 0 || m.btime == stat.btime)
        && (bits & ATTR_CMN_MODTIME == 0 || m.mtime == stat.mtime)
        && (bits & ATTR_CMN_CHGTIME == 0 || m.ctime == stat.ctime)
        && (bits & ATTR_CMN_ACCESSMASK == 0 || m.mode == stat.mode)
}

/// Kernel fills at most this many bytes per call. 64 KiB holds a few hundred
/// entries; larger buffers did not reduce syscall time measurably.
const BUF_SIZE: usize = 64 * 1024;

/// `getattrlistbulk` errors that mean "this filesystem cannot serve the
/// request" rather than "this directory could not be read".
pub(crate) fn falls_back(errno: i32) -> bool {
    matches!(
        errno,
        libc::ENOTSUP | libc::EOPNOTSUPP | libc::EINVAL | libc::ENOSYS
    )
}

/// Keep the private no-follow evidence together with the stat that supplied it.
#[derive(Debug)]
pub struct StatEntry(Meta, SpecialEvidence);

/// The system calls the bulk reader needs, separated so that the recovery
/// and fallback logic can be tested with synthetic buffers and injected
/// failures.
pub trait Source: Send + std::fmt::Debug {
    /// The reader used after a fallback.
    type Fallback: Fallback;
    /// One `getattrlistbulk` call; returns the number of entries (0 = end)
    /// or the errno.
    fn fill(&mut self, buf: &mut [u8]) -> Result<usize, i32>;
    /// `fstatat(dirfd, name, AT_SYMLINK_NOFOLLOW)` metadata and exact special type.
    fn stat(&self, name: &[u8]) -> Result<StatEntry, FsError>;
    /// Switches to `readdir` + `fstatat` from the first entry.
    fn into_fallback(self, mounts: Vec<OsString>) -> Result<Self::Fallback, FsError>;
}

/// A reader that continues after a fallback (see [`DirReader`]).
///
/// [`DirReader`]: crate::platform::DirReader
pub trait Fallback: Send + std::fmt::Debug {
    fn read_batch(&mut self, out: &mut Listing, max: usize) -> Result<bool, FsError>;
}

/// The real source: an open, identity-verified directory descriptor.
#[derive(Debug)]
pub struct FdSource {
    fd: OwnedFd,
}

impl Source for FdSource {
    type Fallback = FstatatDir;

    fn fill(&mut self, buf: &mut [u8]) -> Result<usize, i32> {
        let mut al = libc::attrlist {
            bitmapcount: attrbuf::ATTR_BIT_MAP_COUNT,
            reserved: 0,
            commonattr: REQ_COMMON,
            volattr: 0,
            dirattr: REQ_DIR,
            fileattr: REQ_FILE,
            forkattr: 0,
        };
        let fd = self.fd.as_raw_fd();
        let buf_ptr = buf.as_mut_ptr().cast::<libc::c_void>();
        let buf_len = buf.len();
        let al_ptr = (&raw mut al).cast::<libc::c_void>();
        // SAFETY: `fd` is a valid open directory descriptor owned by `self`
        // for the duration of the call; `al_ptr` points to a live, initialised
        // `attrlist` on our stack; `buf_ptr`/`buf_len` describe an initialised,
        // exclusively borrowed allocation of exactly `buf_len` bytes, which is
        // the most the kernel writes. No pointer is retained after the call.
        let n = unsafe { libc::getattrlistbulk(fd, al_ptr, buf_ptr, buf_len, 0) };
        if n < 0 {
            return Err(std::io::Error::last_os_error()
                .raw_os_error()
                .unwrap_or(libc::EIO));
        }
        Ok(n as usize)
    }

    fn stat(&self, name: &[u8]) -> Result<StatEntry, FsError> {
        fstatat_name(&self.fd, name).map(|(meta, special)| StatEntry(meta, special))
    }

    fn into_fallback(self, mounts: Vec<OsString>) -> Result<FstatatDir, FsError> {
        let mut dir = rustix::fs::Dir::new(self.fd)
            .map_err(|e| FsError::os(SysOp::Readdir, e.raw_os_error()))?;
        // getattrlistbulk advanced the descriptor's offset; start over.
        dir.rewind();
        Ok(FstatatDir { dir, mounts })
    }
}

impl Fallback for FstatatDir {
    fn read_batch(&mut self, out: &mut Listing, max: usize) -> Result<bool, FsError> {
        read_fstatat(self, out, max)
    }
}

// Observe the actual bulk mask in the small confined fixture parents,
// before the reader replaces directory details with the stat view.
#[cfg(all(test, target_arch = "aarch64"))]
pub(super) fn assert_epoch_record(fd: OwnedFd, name: &[u8], expected: Meta) {
    let mut bytes = vec![0; BUF_SIZE];
    let count = FdSource { fd }.fill(&mut bytes).unwrap();
    let mut rows = Vec::new();
    attrbuf::parse(&bytes, count, &mut rows).unwrap();
    let row = rows.iter().find(|row| row.name == name).unwrap();
    let [common, _, dir, _, _] = row.returned;
    assert_eq!(row.errno, 0);
    assert_eq!(
        common & attrbuf::COMPARISON_COMMON,
        attrbuf::COMPARISON_COMMON
    );
    assert_ne!(dir & attrbuf::ATTR_DIR_MOUNTSTATUS, 0);
    assert!(super::attributes::matches_epoch(row.meta, expected));
    println!(
        "bulk attributes common={common:#x} dir={dir:#x} birth=0 mtime={} ns",
        row.meta.mtime
    );
}

#[derive(Debug)]
enum Mode<S: Source> {
    Bulk(S),
    Fallback {
        reader: S::Fallback,
        /// Recover the original observation when stat revisits its name.
        seen: HashMap<Vec<u8>, (usize, SpecialEvidence)>,
        // Allocate the second listing only on an actual rewind.
        scratch: Box<Listing>,
    },
    /// A fallback could not be set up; the error has been returned.
    Failed,
}

/// An open directory read with `getattrlistbulk`.
#[derive(Debug)]
pub struct BulkDir<S: Source = FdSource> {
    mode: Mode<S>,
    buf: Vec<u8>,
    /// Entries parsed from the last call but not yet handed out.
    pending: Vec<(Vec<u8>, Meta, Option<FsError>, SpecialEvidence)>,
    done: bool,
    /// Names of entries that are mount points (used when the kernel does not
    /// report the mount status, and by the fallback).
    mounts: Vec<OsString>,
    /// `out.len()` before this reader's first entry.
    base: Option<usize>,
}

impl BulkDir<FdSource> {
    pub fn new(fd: OwnedFd, mounts: Vec<OsString>) -> BulkDir<FdSource> {
        BulkDir::with_source(FdSource { fd }, mounts)
    }
}

impl<S: Source> BulkDir<S> {
    pub(crate) fn with_source(src: S, mounts: Vec<OsString>) -> BulkDir<S> {
        BulkDir {
            mode: Mode::Bulk(src),
            buf: vec![0u8; BUF_SIZE],
            pending: Vec::new(),
            done: false,
            mounts,
            base: None,
        }
    }

    fn is_mount(&self, name: &[u8]) -> bool {
        self.mounts.iter().any(|m| m.as_bytes() == name)
    }

    /// Applies the attribute contract to one entry, re-examining it with
    /// `fstatat` when the buffer cannot be trusted for it.
    fn accept(
        &self,
        src: &S,
        e: &BulkEntry<'_>,
        bulk: SpecialEvidence,
    ) -> (Meta, Option<FsError>, SpecialEvidence) {
        let stat = |mount: Option<bool>| match src.stat(e.name) {
            Ok(StatEntry(mut m, special)) => {
                if m.kind == Kind::Dir {
                    m.mount_point = mount.unwrap_or_else(|| self.is_mount(e.name));
                    if m.epoch_birth
                        && (m.mount_point || (e.errno == 0 && !agrees_with_directory(e, &m)))
                    {
                        m.epoch_birth = false;
                    }
                }

                (m, None, fallback_special(e, bulk, &m, special))
            }
            Err(err) => {
                let kind = if e.returned[0] & attrbuf::ATTR_CMN_OBJTYPE != 0 {
                    e.meta.kind
                } else {
                    Kind::Unknown
                };

                // A failed stat cannot complete the public row. A special
                // identity returned by the first lookup still constrains
                // other names of the allocation, even on ENOENT.
                let special = match bulk {
                    SpecialEvidence::None => SpecialEvidence::None,
                    _ => SpecialEvidence::Unverified,
                };

                (
                    Meta {
                        kind,
                        ..Meta::default()
                    },
                    Some(err),
                    special,
                )
            }
        };
        match attrbuf::check(e) {
            Verdict::Complete(m) => (m, None, bulk),
            // Directories are re-examined with `fstatat`, because
            // getattrlistbulk describes the directory *entry*, which differs
            // from what opening it yields in two cases:
            // - mount points: the kernel reports the covered directory, not
            //   the root of the mounted filesystem;
            // - firmlinks (`/usr/local`, `/Users`, … on the sealed system
            //   volume): the kernel reports the firmlink object, `fstatat`
            //   its target on the data volume.
            // Identity verification on open compares against this metadata,
            // so it must be the `fstatat` view. Costs one call per
            // directory, not per file.
            Verdict::Dir { mount_point } => stat(mount_point),
            Verdict::NeedStat => stat(None),
        }
    }

    /// Switches to the fallback reader; the names already returned are taken
    /// from `out`.
    fn fall_back(&mut self, out: &mut Listing) -> Result<(), FsError> {
        let Mode::Bulk(src) = std::mem::replace(&mut self.mode, Mode::Failed) else {
            return Ok(());
        };
        let base = self.base.unwrap_or(out.len());
        let mut seen = HashMap::new();

        for i in base..out.len() {
            let e = &out.entries[i];
            seen.insert(out.name(e).to_vec(), (i, e.special));

            // After a rewind, an absent name or failed stat must not
            // silently confirm an earlier FIFO or socket observation.
            if e.special.identified() {
                out.entries[i].special = SpecialEvidence::Unverified;
            }
        }

        let reader = src.into_fallback(std::mem::take(&mut self.mounts))?;
        self.pending.clear();
        self.mode = Mode::Fallback {
            reader,
            seen,
            scratch: Box::default(),
        };
        Ok(())
    }

    pub fn read_batch(&mut self, out: &mut Listing, max: usize) -> Result<bool, FsError> {
        self.base.get_or_insert(out.len());
        let mut n = 0;
        while n < max {
            if let Some((name, meta, err, special)) = self.pending.pop() {
                out.push_observed(&name, meta, err, special);
                n += 1;
                continue;
            }
            if self.done {
                return Ok(false);
            }
            let src = match &mut self.mode {
                Mode::Bulk(src) => src,
                Mode::Fallback {
                    reader,
                    seen,
                    scratch,
                } => {
                    scratch.clear();
                    let more = reader.read_batch(scratch, max - n);
                    for e in scratch.entries() {
                        let name = scratch.name(e);
                        if let Some((i, special)) = seen.get_mut(name) {
                            // Preserve the first row and accounting. Only the
                            // private evidence can change on a second sighting.
                            // The scanner appends into one listing. Other
                            // callers may drain or replace it between reads.
                            // Suppress the repeat without editing a new row.
                            if !out.entries.get(*i).is_some_and(|e| out.name(e) == name) {
                                continue;
                            }

                            let prior = &mut out.entries[*i];
                            *special = special.reconcile(&prior.meta, e.special, &e.meta);
                            prior.special = *special;
                            if *special == SpecialEvidence::Unverified {
                                out.special_hint = true;
                                if e.error.is_none() && e.meta.kind != Kind::Dir {
                                    out.displaced.push((e.meta.id(), e.meta.btime));
                                }
                            }
                        } else {
                            out.push_observed(name, e.meta, e.error, e.special);
                        }
                    }

                    // Revisited names also consume the batch budget. Return
                    // to the worker for its cancellation check.
                    match more {
                        Ok(true) => return Ok(true),
                        Ok(false) => {
                            self.done = true;
                            return Ok(false);
                        }
                        Err(e) => return Err(e),
                    }
                }
                Mode::Failed => return Ok(false),
            };
            let count = match src.fill(&mut self.buf) {
                Ok(0) => {
                    self.done = true;
                    return Ok(false);
                }
                Ok(c) => c,
                Err(errno) if falls_back(errno) => {
                    self.fall_back(out)?;
                    continue;
                }
                Err(errno) => return Err(FsError::os(SysOp::Getattrlistbulk, errno)),
            };

            let mut parsed = Vec::with_capacity(count);

            if attrbuf::parse_observed(&self.buf, count, |e, special| parsed.push((e, special)))
                .is_err()
            {
                drop(parsed);
                self.fall_back(out)?;
                continue;
            }
            // Still in bulk mode: nothing between `fill` and here changes it.
            let Mode::Bulk(src) = &self.mode else {
                return Ok(false);
            };
            let mut batch = Vec::with_capacity(count);

            for (e, special) in &parsed {
                if e.name == b"." || e.name == b".." {
                    continue;
                }

                let (meta, err, special) = self.accept(src, e, *special);
                let identity = attrbuf::ATTR_CMN_DEVID | attrbuf::ATTR_CMN_FILEID;

                if special == SpecialEvidence::Unverified
                    && e.returned[0] & identity == identity
                    && e.meta.kind != Kind::Dir
                {
                    out.displaced.push((e.meta.id(), e.meta.btime));
                }

                batch.push((e.name.to_vec(), meta, err, special));
            }
            batch.reverse(); // `pending` is popped from the back
            self.pending = batch;
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::ErrClass;
    use crate::platform::attrbuf as a;
    use crate::platform::attrbuf::synth::{Spec, buffer};
    use std::collections::VecDeque;

    #[test]
    fn constants_match_the_sdk() {
        assert_eq!(a::ATTR_BIT_MAP_COUNT, libc::ATTR_BIT_MAP_COUNT);
        assert_eq!(a::ATTR_CMN_NAME, libc::ATTR_CMN_NAME);
        assert_eq!(a::ATTR_CMN_DEVID, libc::ATTR_CMN_DEVID);
        assert_eq!(a::ATTR_CMN_OBJTYPE, libc::ATTR_CMN_OBJTYPE);
        assert_eq!(a::ATTR_CMN_CRTIME, libc::ATTR_CMN_CRTIME);
        assert_eq!(a::ATTR_CMN_MODTIME, libc::ATTR_CMN_MODTIME);
        assert_eq!(a::ATTR_CMN_CHGTIME, libc::ATTR_CMN_CHGTIME);
        assert_eq!(a::ATTR_CMN_ACCTIME, libc::ATTR_CMN_ACCTIME);
        assert_eq!(a::ATTR_CMN_ACCESSMASK, libc::ATTR_CMN_ACCESSMASK);
        assert_eq!(a::ATTR_CMN_FILEID, libc::ATTR_CMN_FILEID);
        assert_eq!(a::ATTR_CMN_RETURNED_ATTRS, libc::ATTR_CMN_RETURNED_ATTRS);
        assert_eq!(a::ATTR_DIR_LINKCOUNT, libc::ATTR_DIR_LINKCOUNT);
        assert_eq!(a::ATTR_DIR_MOUNTSTATUS, libc::ATTR_DIR_MOUNTSTATUS);
        assert_eq!(a::ATTR_DIR_ALLOCSIZE, libc::ATTR_DIR_ALLOCSIZE);
        assert_eq!(a::ATTR_DIR_DATALENGTH, libc::ATTR_DIR_DATALENGTH);
        assert_eq!(a::ATTR_FILE_LINKCOUNT, libc::ATTR_FILE_LINKCOUNT);
        assert_eq!(a::ATTR_FILE_TOTALSIZE, libc::ATTR_FILE_TOTALSIZE);
        assert_eq!(a::ATTR_FILE_ALLOCSIZE, libc::ATTR_FILE_ALLOCSIZE);
        assert_eq!(a::ATTR_FILE_DATALENGTH, libc::ATTR_FILE_DATALENGTH);
        assert_eq!(a::DIR_MNTSTATUS_MNTPOINT, libc::DIR_MNTSTATUS_MNTPOINT);
    }

    /// A directory as `fstatat` sees it: name → metadata.
    fn stat_meta(ino: u64, size: u64, alloc: u64, kind: Kind) -> Meta {
        Meta {
            kind,
            dev: 7,
            ino,
            size,
            allocated: alloc,
            nlink: 1,
            ..Meta::default()
        }
    }

    type Entries = Vec<(Vec<u8>, Result<Meta, FsError>)>;

    #[derive(Debug, Default)]
    struct Fake {
        /// Results of successive `fill` calls.
        fills: VecDeque<Result<Vec<Spec>, i32>>,
        /// Raw buffer to return instead (malformed input).
        raw: VecDeque<Vec<u8>>,
        stats: Entries,
        stat_special: SpecialEvidence,
        /// Entries the fallback lists; `None` = setting it up fails.
        fallback: Option<Entries>,
        fallback_fails_after: Option<usize>,
    }

    impl Source for Fake {
        type Fallback = FakeFallback;

        fn fill(&mut self, buf: &mut [u8]) -> Result<usize, i32> {
            if let Some(raw) = self.raw.pop_front() {
                buf[..raw.len()].copy_from_slice(&raw);
                return Ok(1);
            }
            match self.fills.pop_front() {
                None => Ok(0),
                Some(Err(e)) => Err(e),
                Some(Ok(specs)) => {
                    let b = buffer(&specs);
                    buf[..b.len()].copy_from_slice(&b);
                    Ok(specs.len())
                }
            }
        }

        fn stat(&self, name: &[u8]) -> Result<StatEntry, FsError> {
            self.stats
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, r)| *r)
                .unwrap_or(Err(FsError::os(SysOp::Lstat, libc::ENOENT)))
                .map(|meta| StatEntry(meta, self.stat_special))
        }

        fn into_fallback(self, _: Vec<OsString>) -> Result<FakeFallback, FsError> {
            match self.fallback {
                None => Err(FsError::os(SysOp::Readdir, libc::EIO)),
                Some(entries) => Ok(FakeFallback {
                    entries: entries.into(),
                    stat_special: self.stat_special,
                    fails_after: self.fallback_fails_after,
                    read: 0,
                }),
            }
        }
    }

    #[derive(Debug)]
    struct FakeFallback {
        stat_special: SpecialEvidence,
        entries: VecDeque<(Vec<u8>, Result<Meta, FsError>)>,
        fails_after: Option<usize>,
        read: usize,
    }

    impl Fallback for FakeFallback {
        fn read_batch(&mut self, out: &mut Listing, max: usize) -> Result<bool, FsError> {
            for _ in 0..max {
                if self.fails_after == Some(self.read) {
                    return Err(FsError::os(SysOp::Readdir, libc::EIO));
                }
                let Some((name, m)) = self.entries.pop_front() else {
                    return Ok(false);
                };
                self.read += 1;
                match m {
                    Ok(m) => out.push_observed(&name, m, None, self.stat_special),
                    Err(e) => out.push(&name, Meta::default(), Some(e)),
                }
            }
            Ok(true)
        }
    }

    /// Reads everything the way the scanner's worker does.
    fn drain(src: Fake, max: usize) -> (Listing, Option<FsError>) {
        let mut d = BulkDir::with_source(src, Vec::new());
        let mut out = Listing::default();
        loop {
            match d.read_batch(&mut out, max) {
                Ok(true) => continue,
                Ok(false) => return (out, None),
                Err(e) => return (out, Some(e)),
            }
        }
    }

    #[test]
    fn fallback_recovers_missing_fifo_fields_but_never_conflicts() {
        let mut spec = Spec::file(b"input.c", 42, 0, 0);
        spec.objtype = a::VFIFO;
        let buf = buffer(&[spec.clone()]);
        let (row, _, _) = a::parse_first(&buf).unwrap();
        let meta = row.meta;
        let stat = || vec![(spec.name.clone(), Ok(meta))];

        let observed = |source| {
            let (out, err) = drain(source, 1);
            assert_eq!(err, None);
            assert_eq!(out.len(), 1);
            out.entries()[0]
        };

        let complete = observed(Fake {
            fills: [Ok(vec![spec.clone()])].into(),
            ..Fake::default()
        });
        assert_eq!(complete.special, SpecialEvidence::Fifo);
        assert_eq!(complete.error, None);

        let mut partial = spec.clone();
        partial.file &= !a::ATTR_FILE_ALLOCSIZE;

        let examine = |s: Spec, stat_special| {
            observed(Fake {
                fills: [Ok(vec![s])].into(),
                stats: stat(),
                stat_special,
                ..Fake::default()
            })
        };

        assert_eq!(
            examine(partial.clone(), SpecialEvidence::Fifo).special,
            SpecialEvidence::Fifo
        );
        assert_eq!(
            examine(partial.clone(), SpecialEvidence::None).special,
            SpecialEvidence::Unverified
        );
        let mut socket = partial.clone();
        socket.objtype = a::VSOCK;
        assert_eq!(
            examine(socket.clone(), SpecialEvidence::Socket).special,
            SpecialEvidence::Socket
        );
        assert_eq!(
            examine(socket, SpecialEvidence::Fifo).special,
            SpecialEvidence::Unverified
        );
        assert_eq!(
            examine(partial.clone(), SpecialEvidence::Socket).special,
            SpecialEvidence::Unverified
        );

        let edits: &[fn(&mut Spec)] = &[
            |s| s.objtype = 6, // socket
            |s| s.datalen = -1,
            |s| s.times[0].0 += 1,
            |s| s.mode ^= 1,
            |s| s.nlink += 1,
            |s| s.ino += 1,
        ];

        for edit in edits {
            let mut conflict = partial.clone();
            edit(&mut conflict);
            assert_eq!(
                examine(conflict, SpecialEvidence::Fifo).special,
                SpecialEvidence::Unverified
            );
        }

        // The fallback row now owns the public accounting. The original
        // identity must still block an otherwise uncontradicted peer.
        let replaced = Meta { ino: 11, ..meta };
        let (mut out, err) = drain(
            Fake {
                fills: [Ok(vec![partial])].into(),
                stats: vec![(spec.name.clone(), Ok(replaced))],
                stat_special: SpecialEvidence::Fifo,
                ..Fake::default()
            },
            1,
        );
        assert_eq!(err, None);
        assert_eq!(out.entries()[0].meta, replaced);
        assert_eq!(out.displaced, [(meta.id(), meta.btime)]);
        out.clear();
        assert!(out.displaced.is_empty());

        let mut missing = spec.clone();
        missing.cmn &= !a::ATTR_CMN_OBJTYPE;
        assert_eq!(
            examine(missing.clone(), SpecialEvidence::Fifo).special,
            SpecialEvidence::Fifo
        );
        let failed = observed(Fake {
            fills: [Ok(vec![missing])].into(),
            ..Fake::default()
        });
        assert!(failed.error.is_some());
        assert_eq!(failed.special, SpecialEvidence::None);

        for raw in [VecDeque::new(), VecDeque::from([vec![1, 0, 0, 0]])] {
            let fallback = observed(Fake {
                fills: [Err(libc::ENOTSUP)].into(),
                raw,
                fallback: Some(stat()),
                stat_special: SpecialEvidence::Fifo,
                ..Fake::default()
            });
            assert_eq!(fallback.special, SpecialEvidence::Fifo);
            assert_eq!(fallback.meta, meta);
        }
    }

    fn rows(l: &Listing) -> Vec<(String, u64, u64, u64, Option<ErrClass>)> {
        let mut v: Vec<_> = l
            .entries()
            .iter()
            .map(|e| {
                (
                    String::from_utf8_lossy(l.name(e)).into_owned(),
                    e.meta.ino,
                    e.meta.size,
                    e.meta.allocated,
                    e.error.map(|x| x.class),
                )
            })
            .collect();
        v.sort();
        v
    }

    fn files(names: &[&str]) -> Vec<Spec> {
        names
            .iter()
            .enumerate()
            .map(|(i, n)| Spec::file(n.as_bytes(), 100 + i as u64, 10, 4096))
            .collect()
    }

    fn listed(names: &[&str]) -> Entries {
        names
            .iter()
            .enumerate()
            .map(|(i, n)| {
                (
                    n.as_bytes().to_vec(),
                    Ok(stat_meta(100 + i as u64, 10, 4096, Kind::File)),
                )
            })
            .collect()
    }

    #[test]
    fn complete_entries_need_no_stat() {
        let src = Fake {
            fills: [Ok(files(&["a", "b"])), Ok(files(&["c"]))].into(),
            ..Fake::default()
        };
        let (l, err) = drain(src, 1);
        assert!(err.is_none());
        assert_eq!(l.len(), 3);
        assert!(l.entries().iter().all(|e| e.error.is_none()));
    }

    #[test]
    fn missing_required_attributes_are_recovered_with_fstatat() {
        let mut specs = files(&["no-ino", "no-alloc", "no-size", "zero", "dir"]);
        specs[0].cmn &= !a::ATTR_CMN_FILEID;
        specs[1].file &= !a::ATTR_FILE_ALLOCSIZE;
        specs[2].file &= !(a::ATTR_FILE_DATALENGTH | a::ATTR_FILE_TOTALSIZE);
        specs[3] = Spec::file(b"zero", 103, 0, 0); // legitimate zeros
        specs[4] = Spec::dir(b"dir", 104);
        let src = Fake {
            fills: [Ok(specs)].into(),
            stats: vec![
                (b"no-ino".to_vec(), Ok(stat_meta(500, 1, 4096, Kind::File))),
                (
                    b"no-alloc".to_vec(),
                    Ok(stat_meta(501, 2, 8192, Kind::File)),
                ),
                (b"no-size".to_vec(), Ok(stat_meta(502, 3, 4096, Kind::File))),
                (b"dir".to_vec(), Ok(stat_meta(504, 64, 0, Kind::Dir))),
            ],
            ..Fake::default()
        };
        let (l, err) = drain(src, 256);
        assert!(err.is_none());
        assert_eq!(
            rows(&l),
            vec![
                ("dir".into(), 504, 64, 0, None),
                ("no-alloc".into(), 501, 2, 8192, None),
                ("no-ino".into(), 500, 1, 4096, None),
                ("no-size".into(), 502, 3, 4096, None),
                ("zero".into(), 103, 0, 0, None),
            ]
        );
        // The directory's mount status came from the buffer (not a mount).
        let d = l.entries().iter().find(|e| l.name(e) == b"dir").unwrap();
        assert!(!d.meta.mount_point);
    }

    /// Unrecoverable entries are unreadable, never defaulted identities.
    #[test]
    fn failed_recovery_reports_the_entry_as_unreadable() {
        let mut specs = files(&["x", "y", "err"]);
        specs[0].cmn &= !a::ATTR_CMN_FILEID;
        specs[1].cmn &= !(a::ATTR_CMN_FILEID | a::ATTR_CMN_DEVID | a::ATTR_CMN_OBJTYPE);
        specs[2].errno = libc::EACCES as u32;
        let src = Fake {
            fills: [Ok(specs)].into(),
            stats: vec![
                (b"x".to_vec(), Err(FsError::os(SysOp::Lstat, libc::EIO))),
                (b"y".to_vec(), Err(FsError::os(SysOp::Lstat, libc::EIO))),
                (
                    b"err".to_vec(),
                    Err(FsError::os(SysOp::Lstat, libc::EACCES)),
                ),
            ],
            ..Fake::default()
        };
        let (l, err) = drain(src, 256);
        assert!(err.is_none());
        for e in l.entries() {
            assert!(e.error.is_some(), "{:?}", l.name(e));
            assert_eq!((e.meta.ino, e.meta.dev, e.meta.size), (0, 0, 0));
        }
        let y = l.entries().iter().find(|e| l.name(e) == b"y").unwrap();
        assert_eq!(y.meta.kind, Kind::Unknown, "kind was not reported");
        let x = l.entries().iter().find(|e| l.name(e) == b"x").unwrap();
        assert_eq!(x.meta.kind, Kind::File);
    }

    #[test]
    fn per_entry_error_recovered_when_fstatat_succeeds() {
        let mut specs = files(&["e"]);
        specs[0].errno = libc::EAGAIN as u32;
        let src = Fake {
            fills: [Ok(specs)].into(),
            stats: vec![(b"e".to_vec(), Ok(stat_meta(9, 5, 4096, Kind::File)))],
            ..Fake::default()
        };
        let (l, err) = drain(src, 256);
        assert!(err.is_none());
        assert_eq!(rows(&l), vec![("e".into(), 9, 5, 4096, None)]);
    }

    #[test]
    fn epoch_directory_proof_requires_a_consistent_reinspection() {
        let mut row = Spec::dir(b"d", 7);
        row.times[0] = (0, 0);
        let stat = Meta {
            epoch_birth: true,
            mode: 0o644,
            mtime: 20_000_000_002,
            ctime: 30_000_000_003,
            ..stat_meta(7, 128, 0, Kind::Dir)
        };
        let read = |spec: Spec, meta: Meta| {
            let src = Fake {
                fills: [Ok(vec![spec])].into(),
                stats: vec![(b"d".to_vec(), Ok(meta))],
                ..Fake::default()
            };
            let (l, err) = drain(src, 1);
            assert!(err.is_none());
            l.entries()[0].meta
        };
        assert_eq!(read(row.clone(), stat), stat);
        let unverified = Meta {
            epoch_birth: false,
            ..stat
        };
        assert_eq!(read(row.clone(), unverified), unverified);
        let mut incomplete = row.clone();
        incomplete.cmn &= !(a::ATTR_CMN_CRTIME | a::ATTR_CMN_MODTIME);
        assert_eq!(read(incomplete, stat), stat);
        let edits: &[fn(&mut Spec)] = &[
            |s| s.ino += 1,
            |s| s.dev += 1,
            |s| s.mode ^= 1,
            |s| s.times[0].1 = 1,
            |s| s.times[1].1 += 1,
            |s| s.times[2].1 += 1,
            |s| s.file = a::ATTR_FILE_LINKCOUNT,
        ];
        for edit in edits {
            let mut conflict = row.clone();
            edit(&mut conflict);
            assert_eq!(read(conflict, stat), unverified);
        }
        row.mount = a::DIR_MNTSTATUS_MNTPOINT;
        let mounted = read(row, stat);
        assert!(mounted.mount_point && !mounted.epoch_birth);
        let src = Fake {
            fills: [Err(libc::ENOTSUP)].into(),
            fallback: Some(vec![(b"d".to_vec(), Ok(stat))]),
            ..Fake::default()
        };
        let (l, err) = drain(src, 1);
        assert!(err.is_none());
        assert_eq!(l.entries()[0].meta, stat);
    }

    #[test]
    fn malformed_directory_name_never_selects_a_prefix_for_stat() {
        for missing in [a::ATTR_CMN_CRTIME, a::ATTR_CMN_OBJTYPE, 0] {
            let mut row = Spec::dir(b"d\0other", 7);
            row.times[0] = (0, 0);
            row.cmn &= !missing;
            let prefix = Meta {
                epoch_birth: true,
                mode: 0o644,
                mtime: 20_000_000_002,
                ctime: 30_000_000_003,
                ..stat_meta(7, 128, 0, Kind::Dir)
            };
            let src = Fake {
                fills: [Ok(vec![row])].into(),
                stats: vec![(b"d".to_vec(), Ok(prefix))],
                fallback: Some(listed(&["actual"])),
                ..Fake::default()
            };
            let (listing, err) = drain(src, 1);
            assert!(err.is_none());
            assert_eq!(listing.len(), 1);
            let entry = &listing.entries()[0];
            assert_eq!(listing.name(entry), b"actual");
            assert!(!entry.meta.epoch_birth);
        }
    }

    #[test]
    fn unsupported_bulk_falls_back_to_readdir() {
        for errno in [libc::ENOTSUP, libc::EOPNOTSUPP, libc::EINVAL, libc::ENOSYS] {
            let src = Fake {
                fills: [Err(errno)].into(),
                fallback: Some(listed(&["a", "b", "c"])),
                ..Fake::default()
            };
            let (l, err) = drain(src, 2);
            assert!(err.is_none(), "errno {errno}");
            assert_eq!(rows(&l).len(), 3, "errno {errno}");
        }
    }

    /// Bulk returned some entries, then failed: the fallback lists from the
    /// start and the entries already returned are not duplicated.
    #[test]
    fn failure_after_partial_enumeration_does_not_duplicate() {
        let src = Fake {
            fills: [Ok(files(&["a", "b"])), Err(libc::ENOTSUP)].into(),
            fallback: Some(listed(&["a", "b", "c", "d"])),
            ..Fake::default()
        };
        let (l, err) = drain(src, 1);
        assert!(err.is_none());
        let names: Vec<_> = rows(&l).into_iter().map(|r| r.0).collect();
        assert_eq!(names, vec!["a", "b", "c", "d"]);
    }

    #[test]
    fn repeated_names_corroborate_fifo_observations_on_rewind() {
        use SpecialEvidence::{Fifo, Socket, Unverified};

        let mut pipe = Spec::file(b"p", 42, 0, 0);
        pipe.objtype = a::VFIFO;
        let meta = a::parse_first(&buffer(&[pipe.clone()])).unwrap().0.meta;
        let mut socket = pipe.clone();
        socket.objtype = a::VSOCK;
        let mut regular = pipe.clone();
        regular.objtype = 1;

        for (first, observed, stat_special, expected) in [
            (&pipe, Some(Ok(meta)), Fifo, Fifo),
            (&pipe, Some(Ok(Meta { atime: 8, ..meta })), Fifo, Fifo),
            (&pipe, Some(Ok(meta)), SpecialEvidence::None, Unverified),
            (&socket, Some(Ok(meta)), Fifo, Unverified),
            (&socket, Some(Ok(meta)), Socket, Socket),
            (&socket, None, SpecialEvidence::None, Unverified),
            (&socket, Some(Ok(meta)), SpecialEvidence::None, Unverified),
            (&pipe, Some(Ok(meta)), Socket, Unverified),
            (&regular, Some(Ok(meta)), Socket, Unverified),
            (&regular, Some(Ok(meta)), Fifo, Unverified),
            (&pipe, Some(Ok(Meta { ino: 22, ..meta })), Fifo, Unverified),
            (&pipe, Some(Ok(Meta { nlink: 2, ..meta })), Fifo, Unverified),
            (
                &pipe,
                Some(Err(FsError::os(SysOp::Lstat, libc::ENOENT))),
                SpecialEvidence::None,
                Unverified,
            ),
            (&pipe, None, SpecialEvidence::None, Unverified),
        ] {
            let src = Fake {
                fills: [Ok(vec![first.clone()]), Err(libc::ENOTSUP)].into(),
                fallback: Some(
                    observed
                        .into_iter()
                        .map(|r| (pipe.name.clone(), r))
                        .collect(),
                ),
                stat_special,
                ..Fake::default()
            };
            let (l, err) = drain(src, 1);
            assert_eq!(err, None);
            assert_eq!(l.len(), 1);
            let e = l.entries()[0];
            assert_eq!(l.name(&e), b"p");
            let original = a::parse_first(&buffer(std::slice::from_ref(first)))
                .unwrap()
                .0
                .meta;
            assert_eq!(e.meta, original);
            assert_eq!(e.error, None);
            assert_eq!(e.special, expected);
            let discarded: Vec<_> = observed
                .and_then(Result::ok)
                .filter(|_| expected == Unverified)
                .map(|m| (m.id(), m.btime))
                .into_iter()
                .collect();
            assert_eq!(l.displaced, discarded);
        }
    }

    #[test]
    fn failed_fifo_stat_retains_only_the_returned_private_identity() {
        let mut peer = Spec::file(b"q", 42, 0, 512);
        peer.objtype = a::VFIFO;
        peer.nlink = 1;
        let mut partial = peer.clone();
        partial.name = b"p".to_vec();
        partial.file &= !a::ATTR_FILE_ALLOCSIZE;
        partial.nlink = 2;
        let mut independent = peer.clone();
        independent.ino = 43;
        independent.name = b"z".to_vec();

        for missing in [
            0,
            a::ATTR_CMN_CRTIME,
            a::ATTR_CMN_FILEID,
            a::ATTR_CMN_DEVID,
            a::ATTR_CMN_OBJTYPE,
        ] {
            let mut first = partial.clone();
            first.cmn &= !missing;
            let (out, err) = drain(
                Fake {
                    fills: [Ok(vec![first]), Ok(vec![peer.clone(), independent.clone()])].into(),
                    // Unscripted fallback stat returns ENOENT.
                    ..Fake::default()
                },
                1,
            );

            assert_eq!(err, None);
            let rows = out.entries();
            assert_eq!(rows.len(), 3);
            assert_eq!(rows[0].error.unwrap().class, ErrClass::Vanished);
            assert_eq!(rows[0].meta.ino, 0);
            assert_eq!(rows[1].special, SpecialEvidence::Fifo);
            assert_eq!(rows[2].special, SpecialEvidence::Fifo);
            let m = rows[1].meta;
            assert_eq!((m.nlink, m.allocated), (1, 512));

            if missing == 0 || missing == a::ATTR_CMN_CRTIME {
                assert_eq!(
                    out.displaced,
                    [(m.id(), if missing == 0 { m.btime } else { 0 })]
                );
            } else {
                assert!(out.displaced.is_empty());
            }
        }
    }

    #[test]
    fn rewind_accepts_cumulative_cleared_and_replaced_output_batches() {
        for mode in ["cumulative", "clear", "replace", "reuse"] {
            let src = Fake {
                fills: [Ok(files(&["a", "b"])), Err(libc::ENOTSUP)].into(),
                fallback: Some(listed(&["a", "b", "c"])),
                ..Fake::default()
            };
            let mut reader = BulkDir::with_source(src, Vec::new());
            let mut out = Listing::default();

            // First read consumes the bulk rows and the first repeated name.
            assert!(reader.read_batch(&mut out, 3).unwrap());
            let mut names: Vec<_> = out.entries().iter().map(|e| out.name(e).to_vec()).collect();
            assert_eq!(names, [b"a", b"b"]);

            match mode {
                "clear" => out.clear(),
                "replace" => out = Listing::default(),
                "reuse" => {
                    out.clear();
                    for name in [b"x", b"y"] {
                        out.push_observed(
                            name,
                            stat_meta(73, 0, 0, Kind::Other),
                            None,
                            SpecialEvidence::Fifo,
                        );
                    }
                }
                _ => {}
            }

            let start = out.len();
            assert_eq!(reader.read_batch(&mut out, 3), Ok(false), "{mode}");
            names.extend(out.entries()[start..].iter().map(|e| out.name(e).to_vec()));
            assert_eq!(names, [b"a", b"b", b"c"]);
            if mode == "reuse" {
                assert!(
                    out.entries()[..2]
                        .iter()
                        .all(|e| e.special == SpecialEvidence::Fifo)
                );
            }
        }
    }

    #[test]
    fn rewind_yields_between_batches_of_repeated_names() {
        let src = Fake {
            fills: [Ok(files(&["a", "b"])), Err(libc::ENOTSUP)].into(),
            fallback: Some(listed(&["a", "b", "c"])),
            ..Fake::default()
        };
        let mut reader = BulkDir::with_source(src, Vec::new());
        let mut listing = Listing::default();
        assert!(reader.read_batch(&mut listing, 2).unwrap());

        for read in [1, 2] {
            assert!(reader.read_batch(&mut listing, 1).unwrap());
            assert_eq!(listing.len(), 2);
            let Mode::Fallback { reader, .. } = &reader.mode else {
                panic!("expected a rewind")
            };
            assert_eq!(reader.read, read);
        }

        assert!(!reader.read_batch(&mut listing, 2).unwrap());
        assert_eq!(listing.len(), 3);
    }

    #[test]
    fn malformed_buffer_falls_back() {
        let mut bad = buffer(&files(&["a"]));
        bad[..4].copy_from_slice(&u32::MAX.to_ne_bytes());
        let src = Fake {
            fills: [Ok(files(&["first"]))].into(),
            raw: VecDeque::new(),
            fallback: Some(listed(&["first", "second"])),
            ..Fake::default()
        };
        let mut d = BulkDir::with_source(src, Vec::new());
        let mut out = Listing::default();
        assert!(d.read_batch(&mut out, 1).unwrap());
        if let Mode::Bulk(s) = &mut d.mode {
            s.raw.push_back(bad);
        }
        while d.read_batch(&mut out, 1).unwrap() {}
        let names: Vec<_> = rows(&out).into_iter().map(|r| r.0).collect();
        assert_eq!(names, vec!["first", "second"]);
    }

    /// Permission and I/O failures are real errors, not fallbacks.
    #[test]
    fn real_errors_are_reported_with_partial_entries() {
        for errno in [libc::EACCES, libc::EPERM, libc::EIO, libc::ENOENT] {
            let src = Fake {
                fills: [Ok(files(&["a"])), Err(errno)].into(),
                fallback: Some(listed(&["a", "b"])),
                ..Fake::default()
            };
            let (l, err) = drain(src, 1);
            let err = err.expect("error");
            assert_eq!((err.sys, err.errno), (SysOp::Getattrlistbulk, errno));
            assert_eq!(l.len(), 1);
        }
    }

    #[test]
    fn failed_fallback_is_an_error_with_partial_entries() {
        // Setting up the fallback fails.
        let src = Fake {
            fills: [Ok(files(&["a"])), Err(libc::ENOTSUP)].into(),
            fallback: None,
            ..Fake::default()
        };
        let (l, err) = drain(src, 1);
        assert_eq!(err.map(|e| e.sys), Some(SysOp::Readdir));
        assert_eq!(l.len(), 1);
        // The fallback fails mid-listing.
        let src = Fake {
            fills: [Ok(files(&["a"])), Err(libc::ENOTSUP)].into(),
            fallback: Some(listed(&["a", "b", "c"])),
            fallback_fails_after: Some(2),
            ..Fake::default()
        };
        let (l, err) = drain(src, 8);
        assert_eq!(err.map(|e| e.sys), Some(SysOp::Readdir));
        let names: Vec<_> = rows(&l).into_iter().map(|r| r.0).collect();
        assert_eq!(names, vec!["a", "b"]);
    }

    /// Without a reported mount status, the mount table decides.
    #[test]
    fn mount_status_falls_back_to_the_mount_table() {
        let mut d = Spec::dir(b"vol", 3);
        d.dir &= !a::ATTR_DIR_MOUNTSTATUS;
        let src = Fake {
            fills: [Ok(vec![d, Spec::dir(b"plain", 4)])].into(),
            stats: vec![
                (b"vol".to_vec(), Ok(stat_meta(3, 0, 0, Kind::Dir))),
                (b"plain".to_vec(), Ok(stat_meta(4, 0, 0, Kind::Dir))),
            ],
            ..Fake::default()
        };
        let mut r = BulkDir::with_source(src, vec![OsString::from("vol")]);
        let mut out = Listing::default();
        while r.read_batch(&mut out, 8).unwrap() {}
        for e in out.entries() {
            assert_eq!(e.meta.mount_point, out.name(e) == b"vol");
        }
    }
}
