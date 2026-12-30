//! Parser for `getattrlistbulk(2)` and `getattrlistat(2)` result buffers.
//!
//! Pure, safe Rust with bounds checks on every read, kept separate from the
//! FFI calls so it can be unit-tested on synthetic buffers
//! on any platform, including under Miri.
//!
//! Buffer layout per entry (see `getattrlistbulk(2)`, `getattrlist(2)`):
//! `u32 length`, `attribute_set_t returned` (5 × u32), then, if returned,
//! `u32 ATTR_CMN_ERROR`, then the remaining requested attributes in group
//! order (common, volume, directory, file) and ascending bit order within a
//! group, each present only if its bit is set in `returned`. Variable-length
//! data (the name) is referenced by an `attrreference_t` whose offset is
//! relative to the reference itself. Fields are 4-byte aligned, so 8-byte
//! values are read with `from_ne_bytes`, never through typed pointers.

use super::{Kind, Meta, SpecialEvidence};

// Values from <sys/attr.h> (macOS SDK). Duplicated here so the parser builds
// on every platform; `darwin::bulk` asserts they match `libc`.
pub const ATTR_BIT_MAP_COUNT: u16 = 5;
pub const ATTR_CMN_NAME: u32 = 0x0000_0001;
pub const ATTR_CMN_DEVID: u32 = 0x0000_0002;
pub const ATTR_CMN_OBJTYPE: u32 = 0x0000_0008;
pub const ATTR_CMN_CRTIME: u32 = 0x0000_0200;
pub const ATTR_CMN_MODTIME: u32 = 0x0000_0400;
pub const ATTR_CMN_CHGTIME: u32 = 0x0000_0800;
pub const ATTR_CMN_ACCTIME: u32 = 0x0000_1000;
pub const ATTR_CMN_ACCESSMASK: u32 = 0x0002_0000;
pub const ATTR_CMN_FILEID: u32 = 0x0200_0000;
pub const ATTR_CMN_ERROR: u32 = 0x2000_0000;
pub const ATTR_CMN_RETURNED_ATTRS: u32 = 0x8000_0000;
pub const ATTR_DIR_LINKCOUNT: u32 = 0x0000_0001;
pub const ATTR_DIR_MOUNTSTATUS: u32 = 0x0000_0004;
pub const ATTR_DIR_ALLOCSIZE: u32 = 0x0000_0008;
pub const ATTR_DIR_DATALENGTH: u32 = 0x0000_0020;
pub const ATTR_FILE_LINKCOUNT: u32 = 0x0000_0001;
pub const ATTR_FILE_TOTALSIZE: u32 = 0x0000_0002;
pub const ATTR_FILE_ALLOCSIZE: u32 = 0x0000_0004;
pub const ATTR_FILE_DATALENGTH: u32 = 0x0000_0200;
pub const DIR_MNTSTATUS_MNTPOINT: u32 = 0x1;

// fsobj_type_t values (<sys/vnode.h>).
const VREG: u32 = 1;
const VDIR: u32 = 2;
const VLNK: u32 = 5;
pub(crate) const VSOCK: u32 = 6;
pub(crate) const VFIFO: u32 = 7;

/// Attributes requested by sweep, per group.
pub const REQ_COMMON: u32 = ATTR_CMN_RETURNED_ATTRS
    | ATTR_CMN_NAME
    | ATTR_CMN_ERROR
    | ATTR_CMN_DEVID
    | ATTR_CMN_OBJTYPE
    | ATTR_CMN_CRTIME
    | ATTR_CMN_MODTIME
    | ATTR_CMN_CHGTIME
    | ATTR_CMN_ACCTIME
    | ATTR_CMN_ACCESSMASK
    | ATTR_CMN_FILEID;
pub const REQ_DIR: u32 =
    ATTR_DIR_LINKCOUNT | ATTR_DIR_MOUNTSTATUS | ATTR_DIR_ALLOCSIZE | ATTR_DIR_DATALENGTH;
pub const REQ_FILE: u32 =
    ATTR_FILE_LINKCOUNT | ATTR_FILE_TOTALSIZE | ATTR_FILE_ALLOCSIZE | ATTR_FILE_DATALENGTH;

// The same comparison fields establish a complete FIFO or socket observation
// and corroborate an explicitly reported Unix epoch.
pub(crate) const COMPARISON_COMMON: u32 = ATTR_CMN_RETURNED_ATTRS
    | ATTR_CMN_NAME
    | ATTR_CMN_DEVID
    | ATTR_CMN_FILEID
    | ATTR_CMN_OBJTYPE
    | ATTR_CMN_ACCESSMASK
    | ATTR_CMN_CRTIME
    | ATTR_CMN_MODTIME
    | ATTR_CMN_CHGTIME;
pub(crate) const COMPARISON_FILE: u32 = ATTR_FILE_DATALENGTH | ATTR_FILE_LINKCOUNT;

/// What the scanner may do with one parsed entry (the attribute contract,
/// docs/architecture.md *Bulk attributes*).
///
/// | Group | Attributes | Required for |
/// |---|---|---|
/// | traversal | `NAME` (else the buffer is malformed), `OBJTYPE`; `DIR_MOUNTSTATUS` for directories (else the mount table decides) | all entries |
/// | identity | `DEVID`, `FILEID` | non-directories |
/// | accounting | `FILE_ALLOCSIZE` and `FILE_DATALENGTH` or `FILE_TOTALSIZE` | non-directories |
/// | descriptive | times, `ACCESSMASK`, link count | optional for accounting, missing values stored as 0 with a separate flag for absent permissions |
///
/// Directories are always re-examined with `fstatat` (see `darwin::bulk`),
/// so their identity and sizes are never taken from the bulk buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// A non-directory with every required attribute; zero values whose bit
    /// was returned are genuine zeros.
    Complete(Meta),
    /// A directory. `mount_point` is `None` when the kernel did not report
    /// the mount status.
    Dir { mount_point: Option<bool> },
    /// A per-entry error or a missing required attribute: the entry must be
    /// re-examined (`fstatat`) and must not be used as it is.
    NeedStat,
}

/// Applies the attribute contract to one parsed entry.
pub fn check(e: &BulkEntry<'_>) -> Verdict {
    let [cmn, _, dir, file, _] = e.returned;
    if e.errno != 0 || cmn & ATTR_CMN_OBJTYPE == 0 {
        return Verdict::NeedStat;
    }
    if e.meta.kind == Kind::Dir {
        return Verdict::Dir {
            mount_point: (dir & ATTR_DIR_MOUNTSTATUS != 0).then_some(e.meta.mount_point),
        };
    }
    let identity = ATTR_CMN_DEVID | ATTR_CMN_FILEID;
    if cmn & identity != identity
        || file & ATTR_FILE_ALLOCSIZE == 0
        || file & (ATTR_FILE_DATALENGTH | ATTR_FILE_TOTALSIZE) == 0
    {
        return Verdict::NeedStat;
    }
    Verdict::Complete(e.meta)
}

/// A malformed buffer (should never happen with a conforming kernel; the
/// caller reports it as an I/O error instead of trusting the data).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Malformed(pub &'static str);

/// One parsed entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BulkEntry<'a> {
    pub name: &'a [u8],
    pub meta: Meta,
    /// Non-zero `ATTR_CMN_ERROR` for this entry.
    pub errno: u32,
    /// Which attribute groups were returned (for qualification).
    pub returned: [u32; 5],
}

struct Cursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Malformed> {
        let end = self.pos.checked_add(n).ok_or(Malformed("overflow"))?;
        let s = self
            .buf
            .get(self.pos..end)
            .ok_or(Malformed("attribute past end of entry"))?;
        self.pos = end;
        Ok(s)
    }

    fn u32(&mut self) -> Result<u32, Malformed> {
        Ok(u32::from_ne_bytes(
            self.take(4)?.try_into().map_err(|_| Malformed("u32"))?,
        ))
    }

    fn i32(&mut self) -> Result<i32, Malformed> {
        Ok(i32::from_ne_bytes(
            self.take(4)?.try_into().map_err(|_| Malformed("i32"))?,
        ))
    }

    fn u64(&mut self) -> Result<u64, Malformed> {
        Ok(u64::from_ne_bytes(
            self.take(8)?.try_into().map_err(|_| Malformed("u64"))?,
        ))
    }

    fn i64(&mut self) -> Result<i64, Malformed> {
        Ok(i64::from_ne_bytes(
            self.take(8)?.try_into().map_err(|_| Malformed("i64"))?,
        ))
    }

    /// `struct timespec` (64-bit: `time_t` + `long`) as Unix nanoseconds.
    fn timespec(&mut self) -> Result<i64, Malformed> {
        let s = self.i64()?;
        let ns = self.i64()?;
        if !(0..1_000_000_000).contains(&ns) {
            return Err(Malformed("invalid nanoseconds"));
        }
        Ok(s.saturating_mul(1_000_000_000).saturating_add(ns))
    }
}

/// Parses `count` entries from `buf` (the bytes the kernel filled).
pub fn parse<'a>(
    buf: &'a [u8],
    count: usize,
    out: &mut Vec<BulkEntry<'a>>,
) -> Result<(), Malformed> {
    parse_observed(buf, count, |row, _| out.push(row))
}

/// Keep the returned vnode type private to the scanner. Public bulk rows
/// retain their original shape and report all special entries as Other.
pub(crate) fn parse_observed<'a>(
    buf: &'a [u8],
    count: usize,
    mut accept: impl FnMut(BulkEntry<'a>, SpecialEvidence),
) -> Result<(), Malformed> {
    let mut remaining = buf;

    for _ in 0..count {
        let (row, tail, special) = parse_first(remaining)?;
        accept(row, special);
        remaining = tail;
    }
    Ok(())
}

/// The single-name lookup also consumes this format. It needs no heap buffer
/// for a list of one entry at each step.
pub(crate) fn parse_first(
    buf: &[u8],
) -> Result<(BulkEntry<'_>, &[u8], SpecialEvidence), Malformed> {
    let len_bytes = buf
        .first_chunk::<4>()
        .ok_or(Malformed("entry header past end"))?;
    let len = u32::from_ne_bytes(*len_bytes) as usize;
    if len < 24 {
        return Err(Malformed("entry shorter than its header"));
    }
    let (entry, tail) = buf
        .split_at_checked(len)
        .ok_or(Malformed("entry past end of buffer"))?;
    let (row, special) = parse_entry(entry)?;

    Ok((row, tail, special))
}

fn parse_entry(entry: &[u8]) -> Result<(BulkEntry<'_>, SpecialEvidence), Malformed> {
    let mut c = Cursor { buf: entry, pos: 4 };
    let returned = [c.u32()?, c.u32()?, c.u32()?, c.u32()?, c.u32()?];
    let cmn = returned[0];
    // Unknown fields would make the end of the fixed area ambiguous,
    // including on a row that will need reinspection.
    if cmn & !REQ_COMMON != 0
        || returned[1] != 0
        || returned[2] & !REQ_DIR != 0
        || returned[3] & !REQ_FILE != 0
        || returned[4] != 0
    {
        return Err(Malformed("unknown attribute layout"));
    }
    let mut errno = 0;
    if cmn & ATTR_CMN_ERROR != 0 {
        errno = c.u32()?;
    }
    if cmn & ATTR_CMN_NAME == 0 {
        // An entry that cannot be named cannot be represented or re-examined.
        return Err(Malformed("entry without a name"));
    }
    let (name, name_start) = {
        let at = c.pos;
        let off = c.i32()?;
        let nlen = c.u32()? as usize;
        let s =
            usize::try_from(at as i64 + i64::from(off)).map_err(|_| Malformed("name offset"))?;
        let raw = entry
            .get(s..s.checked_add(nlen).ok_or(Malformed("name length"))?)
            .ok_or(Malformed("name past end"))?;
        // Even a partial row supplies the component for a relative stat.
        // Never let a malformed reference select a different entry by prefix.
        let name = raw
            .strip_suffix(&[0])
            .ok_or(Malformed("unterminated name"))?;
        if name.is_empty() || name.iter().any(|&b| matches!(b, 0 | b'/')) {
            return Err(Malformed("invalid name"));
        }
        (name, s)
    };
    let mut m = Meta::default();
    let mut objtype = 0;
    if cmn & ATTR_CMN_DEVID != 0 {
        m.dev = u64::from(c.i32()? as u32);
    }
    if cmn & ATTR_CMN_OBJTYPE != 0 {
        objtype = c.u32()?;
    }
    if cmn & ATTR_CMN_CRTIME != 0 {
        m.btime = c.timespec()?;
    }
    if cmn & ATTR_CMN_MODTIME != 0 {
        m.mtime = c.timespec()?;
    }
    if cmn & ATTR_CMN_CHGTIME != 0 {
        m.ctime = c.timespec()?;
    }
    if cmn & ATTR_CMN_ACCTIME != 0 {
        m.atime = c.timespec()?;
    }
    if cmn & ATTR_CMN_ACCESSMASK != 0 {
        m.mode = (c.u32()? & 0o7777) as u16;
    } else {
        m.mode_missing = true;
    }
    if cmn & ATTR_CMN_FILEID != 0 {
        m.ino = c.u64()?;
    }
    m.kind = match objtype {
        VREG => Kind::File,
        VDIR => Kind::Dir,
        VLNK => Kind::Symlink,
        0 => Kind::Unknown,
        _ => Kind::Other,
    };
    let dir = returned[2];
    if dir & ATTR_DIR_LINKCOUNT != 0 {
        m.nlink = c.u32()?;
    }
    if dir & ATTR_DIR_MOUNTSTATUS != 0 {
        m.mount_point = c.u32()? & DIR_MNTSTATUS_MNTPOINT != 0;
    }
    if dir & ATTR_DIR_ALLOCSIZE != 0 {
        m.allocated = c.i64()?.max(0) as u64;
    }
    if dir & ATTR_DIR_DATALENGTH != 0 {
        m.size = c.i64()?.max(0) as u64;
    }
    let file = returned[3];
    let mut total = None;
    let mut data_length = None;
    if file & ATTR_FILE_LINKCOUNT != 0 {
        m.nlink = c.u32()?;
    }
    if file & ATTR_FILE_TOTALSIZE != 0 {
        total = Some(c.i64()?.max(0) as u64);
    }
    if file & ATTR_FILE_ALLOCSIZE != 0 {
        m.allocated = c.i64()?.max(0) as u64;
    }
    if file & ATTR_FILE_DATALENGTH != 0 {
        // Data fork length is what `st_size` reports.
        data_length = u64::try_from(c.i64()?).ok();
        m.size = data_length.unwrap_or_default();
    } else if let Some(t) = total {
        m.size = t;
    }
    if name_start < c.pos {
        return Err(Malformed("name overlaps fixed attributes"));
    }
    // Only a complete, same-record observation can disambiguate zero.
    // Directory link counts and lengths do not have file semantics.
    m.epoch_birth = m.btime == 0
        && errno == 0
        && cmn & COMPARISON_COMMON == COMPARISON_COMMON
        && m.dev != 0
        && m.ino != 0
        && match m.kind {
            Kind::File => {
                file & COMPARISON_FILE == COMPARISON_FILE && data_length.is_some() && m.nlink != 0
            }
            Kind::Dir => {
                dir & ATTR_DIR_MOUNTSTATUS != 0
                    && !m.mount_point
                    && file == 0
                    && !matches!(name, b"." | b"..")
            }
            _ => false,
        };

    let row = BulkEntry {
        name,
        meta: m,
        errno,
        returned,
    };

    // A partial record going to stat must agree on the type it reports.
    // A record used directly needs every comparison field.
    let special = if !matches!(objtype, VFIFO | VSOCK) || errno != 0 {
        SpecialEvidence::None
    } else if dir == 0
        && (file & ATTR_FILE_DATALENGTH == 0 || data_length.is_some())
        && (check(&row) == Verdict::NeedStat
            || (cmn & COMPARISON_COMMON == COMPARISON_COMMON
                && file & COMPARISON_FILE == COMPARISON_FILE))
    {
        if objtype == VSOCK {
            SpecialEvidence::Socket
        } else {
            SpecialEvidence::Fifo
        }
    } else {
        SpecialEvidence::Unverified
    };

    Ok((row, special))
}

/// Synthetic `getattrlistbulk` buffers laid out the way the kernel does,
/// with any subset of attributes (for parser, contract and backend tests).
#[cfg(test)]
pub(crate) mod synth {
    use super::*;

    #[derive(Debug, Clone)]
    pub struct Spec {
        pub name: Vec<u8>,
        /// Returned common attributes (`RETURNED_ATTRS` and `ERROR` are
        /// handled by the encoder).
        pub cmn: u32,
        pub dir: u32,
        pub file: u32,
        /// `ATTR_CMN_ERROR`; 0 = none.
        pub errno: u32,
        pub dev: i32,
        pub objtype: u32,
        pub times: [(i64, i64); 4],
        pub mode: u32,
        pub ino: u64,
        pub nlink: u32,
        pub mount: u32,
        pub total: i64,
        pub alloc: i64,
        pub datalen: i64,
    }

    const ALL_CMN: u32 = ATTR_CMN_NAME
        | ATTR_CMN_DEVID
        | ATTR_CMN_OBJTYPE
        | ATTR_CMN_CRTIME
        | ATTR_CMN_MODTIME
        | ATTR_CMN_CHGTIME
        | ATTR_CMN_ACCTIME
        | ATTR_CMN_ACCESSMASK
        | ATTR_CMN_FILEID;

    impl Spec {
        /// A regular file with every attribute.
        pub fn file(name: &[u8], ino: u64, datalen: i64, alloc: i64) -> Spec {
            Spec {
                name: name.to_vec(),
                cmn: ALL_CMN,
                dir: 0,
                file: ATTR_FILE_LINKCOUNT
                    | ATTR_FILE_TOTALSIZE
                    | ATTR_FILE_ALLOCSIZE
                    | ATTR_FILE_DATALENGTH,
                errno: 0,
                dev: 7,
                objtype: VREG,
                times: [(10, 1), (20, 2), (30, 3), (40, 4)],
                mode: 0o100644,
                ino,
                nlink: 3,
                mount: 0,
                total: datalen + 1000,
                alloc,
                datalen,
            }
        }

        /// A directory with every attribute.
        pub fn dir(name: &[u8], ino: u64) -> Spec {
            Spec {
                dir: ATTR_DIR_LINKCOUNT
                    | ATTR_DIR_MOUNTSTATUS
                    | ATTR_DIR_ALLOCSIZE
                    | ATTR_DIR_DATALENGTH,
                file: 0,
                objtype: VDIR,
                nlink: 2,
                total: 0,
                alloc: 0,
                datalen: 96,
                ..Spec::file(name, ino, 0, 0)
            }
        }
    }

    /// Encodes one entry.
    pub fn encode(s: &Spec) -> Vec<u8> {
        let mut cmn = s.cmn | ATTR_CMN_RETURNED_ATTRS;
        if s.errno != 0 {
            cmn |= ATTR_CMN_ERROR;
        }
        let mut f: Vec<u8> = Vec::new();
        for g in [cmn, 0, s.dir, s.file, 0] {
            f.extend_from_slice(&g.to_ne_bytes());
        }
        if s.errno != 0 {
            f.extend_from_slice(&s.errno.to_ne_bytes());
        }
        let mut name_ref = None;
        if cmn & ATTR_CMN_NAME != 0 {
            name_ref = Some(f.len());
            f.extend_from_slice(&[0; 8]);
        }
        if cmn & ATTR_CMN_DEVID != 0 {
            f.extend_from_slice(&s.dev.to_ne_bytes());
        }
        if cmn & ATTR_CMN_OBJTYPE != 0 {
            f.extend_from_slice(&s.objtype.to_ne_bytes());
        }
        for (bit, t) in [
            (ATTR_CMN_CRTIME, s.times[0]),
            (ATTR_CMN_MODTIME, s.times[1]),
            (ATTR_CMN_CHGTIME, s.times[2]),
            (ATTR_CMN_ACCTIME, s.times[3]),
        ] {
            if cmn & bit != 0 {
                f.extend_from_slice(&t.0.to_ne_bytes());
                f.extend_from_slice(&t.1.to_ne_bytes());
            }
        }
        if cmn & ATTR_CMN_ACCESSMASK != 0 {
            f.extend_from_slice(&s.mode.to_ne_bytes());
        }
        if cmn & ATTR_CMN_FILEID != 0 {
            f.extend_from_slice(&s.ino.to_ne_bytes());
        }
        if s.dir & ATTR_DIR_LINKCOUNT != 0 {
            f.extend_from_slice(&s.nlink.to_ne_bytes());
        }
        if s.dir & ATTR_DIR_MOUNTSTATUS != 0 {
            f.extend_from_slice(&s.mount.to_ne_bytes());
        }
        if s.dir & ATTR_DIR_ALLOCSIZE != 0 {
            f.extend_from_slice(&s.alloc.to_ne_bytes());
        }
        if s.dir & ATTR_DIR_DATALENGTH != 0 {
            f.extend_from_slice(&s.datalen.to_ne_bytes());
        }
        if s.file & ATTR_FILE_LINKCOUNT != 0 {
            f.extend_from_slice(&s.nlink.to_ne_bytes());
        }
        if s.file & ATTR_FILE_TOTALSIZE != 0 {
            f.extend_from_slice(&s.total.to_ne_bytes());
        }
        if s.file & ATTR_FILE_ALLOCSIZE != 0 {
            f.extend_from_slice(&s.alloc.to_ne_bytes());
        }
        if s.file & ATTR_FILE_DATALENGTH != 0 {
            f.extend_from_slice(&s.datalen.to_ne_bytes());
        }
        if let Some(r) = name_ref {
            // Offsets are relative to the reference; +4 for the length
            // prefix added below cancels out.
            let off = (f.len() - r) as i32;
            f[r..r + 4].copy_from_slice(&off.to_ne_bytes());
            f[r + 4..r + 8].copy_from_slice(&((s.name.len() + 1) as u32).to_ne_bytes());
            f.extend_from_slice(&s.name);
            f.push(0);
        }
        while !(f.len() + 4).is_multiple_of(4) {
            f.push(0);
        }
        let mut out = ((f.len() + 4) as u32).to_ne_bytes().to_vec();
        out.extend_from_slice(&f);
        out
    }

    /// Encodes several entries into one buffer.
    pub fn buffer(specs: &[Spec]) -> Vec<u8> {
        specs.iter().flat_map(encode).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::synth::{Spec, buffer, encode};
    use super::*;

    /// Encodes `s` as a one-entry buffer and hands the parsed entry to `f`
    /// (the entry borrows the buffer, which lives only for this call).
    fn with_one<R>(s: &Spec, f: impl FnOnce(&BulkEntry<'_>) -> R) -> R {
        let buf = encode(s);
        let mut out = Vec::new();
        parse(&buf, 1, &mut out).unwrap();
        f(&out[0])
    }

    fn verdict(s: &Spec) -> Verdict {
        with_one(s, check)
    }

    #[test]
    fn parses_file_and_directory_entries() {
        let mut d = Spec::dir(b"mnt", 5);
        d.mount = DIR_MNTSTATUS_MNTPOINT;
        let buf = buffer(&[Spec::file(b"f\xffile", 99, 4000, 8192), d]);
        let mut out = Vec::new();
        parse(&buf, 2, &mut out).unwrap();
        let f = &out[0];
        assert_eq!(f.name, b"f\xffile");
        assert_eq!(f.meta.kind, Kind::File);
        assert_eq!((f.meta.dev, f.meta.ino, f.meta.nlink), (7, 99, 3));
        assert_eq!((f.meta.size, f.meta.allocated), (4000, 8192));
        assert_eq!(f.meta.btime, 10_000_000_001);
        assert_eq!(f.meta.atime, 40_000_000_004);
        assert_eq!(f.meta.mode, 0o644);
        let d = &out[1];
        assert_eq!(d.meta.kind, Kind::Dir);
        assert!(d.meta.mount_point);
        assert_eq!(d.meta.size, 96);
    }

    #[test]
    fn per_entry_error() {
        let mut s = Spec::file(b"x", 1, 1, 1);
        s.errno = 13;
        let (errno, name, v) = with_one(&s, |e| (e.errno, e.name.to_vec(), check(e)));
        assert_eq!(errno, 13);
        assert_eq!(name, b"x");
        assert_eq!(v, Verdict::NeedStat);
    }

    #[test]
    fn rejects_truncated_and_hostile_buffers() {
        let buf = encode(&Spec::file(b"name", 99, 4000, 8192));
        let mut out = Vec::new();
        for cut in [0, 3, 10, 30, buf.len() - 1] {
            out.clear();
            assert!(parse(&buf[..cut], 1, &mut out).is_err(), "cut at {cut}");
        }
        // Count larger than the data.
        assert!(parse(&buf, 2, &mut out).is_err());
        // Length field claiming more than the buffer.
        let mut bad = buf.clone();
        bad[..4].copy_from_slice(&u32::MAX.to_ne_bytes());
        assert!(parse(&bad, 1, &mut Vec::new()).is_err());
        // Name reference pointing outside the entry.
        let mut bad = buf.clone();
        bad[24..28].copy_from_slice(&i32::MAX.to_ne_bytes());
        assert!(parse(&bad, 1, &mut Vec::new()).is_err());
        let mut bad = buf;
        bad[24..28].copy_from_slice(&(-1000i32).to_ne_bytes());
        assert!(parse(&bad, 1, &mut Vec::new()).is_err());
        // An entry without a name cannot be represented.
        let mut s = Spec::file(b"x", 1, 1, 1);
        s.cmn &= !ATTR_CMN_NAME;
        assert_eq!(
            parse(&encode(&s), 1, &mut Vec::new()),
            Err(Malformed("entry without a name"))
        );
    }

    #[test]
    fn complete_file_is_accepted() {
        match verdict(&Spec::file(b"f", 99, 4000, 8192)) {
            Verdict::Complete(m) => assert_eq!((m.ino, m.size, m.allocated), (99, 4000, 8192)),
            v => panic!("{v:?}"),
        }
    }

    /// A legitimate zero is distinguishable from a missing attribute.
    #[test]
    fn genuine_zero_values_are_accepted() {
        let mut s = Spec::file(b"empty", 0, 0, 0);
        s.dev = 0;
        s.total = 0;
        s.times = [(0, 0); 4];
        s.mode = 0;
        match verdict(&s) {
            Verdict::Complete(m) => {
                assert_eq!((m.mode, m.mode_missing), (0, false));
                assert_eq!(
                    (m.dev, m.ino, m.size, m.allocated, m.mtime),
                    (0, 0, 0, 0, 0)
                )
            }
            v => panic!("{v:?}"),
        }
    }

    #[test]
    fn only_returned_vfifo_identifies_a_named_pipe() {
        let mut spec = Spec::file(b"file.c", 7, 0, 0);
        spec.objtype = VFIFO;
        spec.mode = 0;

        let observe = |s: &Spec| {
            let buf = encode(s);
            let (row, _, pipe) = parse_first(&buf).unwrap();
            (row.meta, pipe)
        };

        let (m, pipe) = observe(&spec);
        assert_eq!((m.kind, m.mode, m.mode_missing), (Kind::Other, 0, false));
        assert_eq!(pipe, SpecialEvidence::Fifo);

        let socket = Spec {
            objtype: VSOCK,
            ..spec.clone()
        };
        assert_eq!(observe(&socket), (m, SpecialEvidence::Socket));

        // Block and character devices, whiteouts and unknown
        // vnode types all share the same public reporting category.
        for objtype in [3, 4, 8, 99] {
            let other = Spec {
                objtype,
                ..spec.clone()
            };
            assert_eq!(observe(&other), (m, SpecialEvidence::None));
        }

        for bit in [
            ATTR_CMN_CRTIME,
            ATTR_CMN_MODTIME,
            ATTR_CMN_CHGTIME,
            ATTR_CMN_ACCESSMASK,
        ] {
            let mut missing = spec.clone();
            missing.cmn &= !bit;
            assert!(matches!(verdict(&missing), Verdict::Complete(_)));
            assert_eq!(observe(&missing).1, SpecialEvidence::Unverified);
            missing.objtype = VSOCK;
            assert_eq!(observe(&missing).1, SpecialEvidence::Unverified);
        }

        for bit in [ATTR_FILE_LINKCOUNT, ATTR_FILE_DATALENGTH] {
            let mut missing = spec.clone();
            missing.file &= !bit;
            assert_eq!(observe(&missing).1, SpecialEvidence::Unverified);
            missing.objtype = VSOCK;
            assert_eq!(observe(&missing).1, SpecialEvidence::Unverified);
        }

        assert_eq!(
            observe(&Spec {
                datalen: -1,
                ..spec.clone()
            })
            .1,
            SpecialEvidence::Unverified
        );
        spec.times[0] = (0, 0);
        assert!(!observe(&spec).0.epoch_birth);
        spec.errno = 5;
        assert_eq!(observe(&spec).1, SpecialEvidence::None);
        spec.objtype = VSOCK;
        assert_eq!(observe(&spec).1, SpecialEvidence::None);
        spec.errno = 0;
        spec.cmn &= !ATTR_CMN_OBJTYPE;
        assert_eq!(verdict(&spec), Verdict::NeedStat);
        assert_eq!(observe(&spec).1, SpecialEvidence::None);
    }

    #[test]
    fn epoch_proof_needs_a_complete_regular_file_record() {
        let mut file = Spec::file(b"normalized", 19, 0, 0);
        file.times[0] = (0, 0);
        file.times[1] = (0, 0);
        let verified = |s: &Spec| with_one(s, |e| e.meta.epoch_birth);
        assert!(verified(&file));
        for bit in [
            ATTR_CMN_CRTIME,
            ATTR_CMN_MODTIME,
            ATTR_CMN_CHGTIME,
            ATTR_CMN_ACCESSMASK,
            ATTR_CMN_DEVID,
            ATTR_CMN_FILEID,
            ATTR_CMN_OBJTYPE,
        ] {
            let mut missing = file.clone();
            missing.cmn &= !bit;
            assert!(!verified(&missing));
        }
        for bit in [ATTR_FILE_LINKCOUNT, ATTR_FILE_DATALENGTH] {
            let mut missing = file.clone();
            missing.file &= !bit;
            assert!(!verified(&missing));
        }
        let edits: &[fn(&mut Spec)] = &[
            |s| s.errno = 5,
            |s| s.objtype = VLNK,
            |s| s.times[0].1 = 1,
            |s| s.ino = 0,
            |s| s.dev = 0,
            |s| s.nlink = 0,
            |s| s.datalen = -1,
        ];
        for edit in edits {
            let mut inconsistent = file.clone();
            edit(&mut inconsistent);
            assert!(!verified(&inconsistent));
        }
        // A malformed timespec must never normalize to a genuine epoch.
        file.times[0] = (1, -1_000_000_000);
        assert!(parse(&encode(&file), 1, &mut Vec::new()).is_err());
    }

    #[test]
    fn epoch_directory_needs_identity_times_and_explicit_mount_status() {
        let mut dir = Spec::dir(b"directory", 7);
        dir.dir = ATTR_DIR_MOUNTSTATUS;
        dir.times[0] = (0, 0);
        let verified = |s: &Spec| with_one(s, |e| e.meta.epoch_birth);
        assert!(verified(&dir));
        dir.times[1] = (0, 0);
        assert!(verified(&dir));
        for bit in [
            ATTR_CMN_CRTIME,
            ATTR_CMN_MODTIME,
            ATTR_CMN_CHGTIME,
            ATTR_CMN_ACCESSMASK,
            ATTR_CMN_DEVID,
            ATTR_CMN_FILEID,
            ATTR_CMN_OBJTYPE,
        ] {
            let mut missing = dir.clone();
            missing.cmn &= !bit;
            assert!(!verified(&missing));
        }
        let edits: &[fn(&mut Spec)] = &[
            |s| s.errno = 5,
            |s| s.objtype = VLNK,
            |s| s.objtype = VREG,
            |s| s.times[0].1 = 1,
            |s| s.ino = 0,
            |s| s.dev = 0,
            |s| s.mount = DIR_MNTSTATUS_MNTPOINT,
            |s| s.dir = 0,
            |s| s.file = COMPARISON_FILE,
        ];
        for edit in edits {
            let mut bad = dir.clone();
            edit(&mut bad);
            assert!(!verified(&bad));
        }
        let mut missing = encode(&dir);
        missing[4..8].copy_from_slice(&dir.cmn.to_ne_bytes());
        assert!(!parse_first(&missing).unwrap().0.meta.epoch_birth);
        dir.times[0] = (-1, 1_000_000_000);
        assert!(parse_first(&encode(&dir)).is_err());
    }

    #[test]
    fn stored_names_are_validated_even_on_partial_records() {
        for missing in [ATTR_CMN_CRTIME, ATTR_CMN_OBJTYPE, 0] {
            let mut dir = Spec::dir(b"d", 7);
            dir.cmn &= !missing;
            dir.times[0] = (0, 0);
            assert_eq!(parse_first(&encode(&dir)).unwrap().0.name, b"d");
            let mut unknown = dir.clone();
            unknown.cmn |= 0x10;
            assert!(parse_first(&encode(&unknown)).is_err());
            let mut truncated = encode(&dir);
            // Attribute reference length excluding the terminating NUL.
            truncated[28..32].copy_from_slice(&(dir.name.len() as u32).to_ne_bytes());
            assert!(parse_first(&truncated).is_err());
            let mut overlap = encode(&dir);
            // The reference points into the device field, which starts with 7, 0.
            overlap[24..28].copy_from_slice(&8i32.to_ne_bytes());
            assert!(parse_first(&overlap).is_err());
            for name in [b"d\0other".as_slice(), b"a/b", b""] {
                dir.name = name.to_vec();
                assert!(parse_first(&encode(&dir)).is_err());
            }
        }
    }

    #[test]
    fn missing_required_attributes_need_stat() {
        let base = Spec::file(b"f", 99, 4000, 8192);
        type Edit = fn(&mut Spec);
        let cases: [(&str, Edit); 6] = [
            ("inode", |s| s.cmn &= !ATTR_CMN_FILEID),
            ("device", |s| s.cmn &= !ATTR_CMN_DEVID),
            ("kind", |s| s.cmn &= !ATTR_CMN_OBJTYPE),
            ("allocated", |s| s.file &= !ATTR_FILE_ALLOCSIZE),
            ("logical", |s| {
                s.file &= !(ATTR_FILE_DATALENGTH | ATTR_FILE_TOTALSIZE)
            }),
            ("all file attributes", |s| s.file = 0),
        ];
        for (what, f) in cases {
            let mut s = base.clone();
            f(&mut s);
            assert_eq!(verdict(&s), Verdict::NeedStat, "missing {what}");
        }
        // Total size alone is an acceptable logical size.
        let mut s = base;
        s.file &= !ATTR_FILE_DATALENGTH;
        assert!(matches!(verdict(&s), Verdict::Complete(m) if m.size == 5000));
    }

    #[test]
    fn missing_optional_attributes_are_unknown_not_fatal() {
        let mut s = Spec::file(b"f", 99, 4000, 8192);
        s.cmn &= !(ATTR_CMN_CRTIME
            | ATTR_CMN_MODTIME
            | ATTR_CMN_CHGTIME
            | ATTR_CMN_ACCTIME
            | ATTR_CMN_ACCESSMASK);
        s.file &= !ATTR_FILE_LINKCOUNT;
        match verdict(&s) {
            Verdict::Complete(m) => {
                assert_eq!((m.mode, m.mode_missing), (0, true));
                assert_eq!(
                    (m.btime, m.mtime, m.ctime, m.atime, m.nlink),
                    (0, 0, 0, 0, 0)
                );
                assert_eq!((m.ino, m.size, m.allocated), (99, 4000, 8192));
            }
            v => panic!("{v:?}"),
        }
    }

    #[test]
    fn directory_mount_status_is_optional_but_explicit() {
        let mut d = Spec::dir(b"d", 5);
        d.mount = DIR_MNTSTATUS_MNTPOINT;
        assert_eq!(
            verdict(&d),
            Verdict::Dir {
                mount_point: Some(true)
            }
        );
        d.dir &= !ATTR_DIR_MOUNTSTATUS;
        assert_eq!(verdict(&d), Verdict::Dir { mount_point: None });
        // Directories never need their identity from the buffer.
        d.cmn &= !(ATTR_CMN_FILEID | ATTR_CMN_DEVID);
        assert_eq!(verdict(&d), Verdict::Dir { mount_point: None });
    }

    /// Several entries without identity never share a default identity.
    #[test]
    fn missing_identities_are_never_defaulted() {
        let mut a = Spec::file(b"a", 1, 10, 4096);
        let mut b = Spec::file(b"b", 2, 10, 4096);
        a.cmn &= !ATTR_CMN_FILEID;
        b.cmn &= !ATTR_CMN_FILEID;
        let buf = buffer(&[a, b]);
        let mut out = Vec::new();
        parse(&buf, 2, &mut out).unwrap();
        assert!(out.iter().all(|e| check(e) == Verdict::NeedStat));
    }
}
