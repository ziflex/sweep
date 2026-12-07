//! Parser for `getattrlistbulk(2)` result buffers.
//!
//! Pure, safe Rust with bounds checks on every read, kept separate from the
//! FFI call (in `darwin::bulk`) so it can be unit-tested on synthetic buffers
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

use super::{Kind, Meta};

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
        if s == 0 && ns == 0 {
            return Ok(0);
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
    let mut start = 0usize;
    for _ in 0..count {
        let len_bytes = buf
            .get(start..start + 4)
            .ok_or(Malformed("entry header past end"))?;
        let len = u32::from_ne_bytes(len_bytes.try_into().map_err(|_| Malformed("len"))?) as usize;
        if len < 24 {
            return Err(Malformed("entry shorter than its header"));
        }
        let entry = buf
            .get(start..start + len)
            .ok_or(Malformed("entry past end of buffer"))?;
        out.push(parse_entry(entry)?);
        start += len;
    }
    Ok(())
}

fn parse_entry(entry: &[u8]) -> Result<BulkEntry<'_>, Malformed> {
    let mut c = Cursor { buf: entry, pos: 4 };
    let returned = [c.u32()?, c.u32()?, c.u32()?, c.u32()?, c.u32()?];
    let cmn = returned[0];
    let mut errno = 0;
    if cmn & ATTR_CMN_ERROR != 0 {
        errno = c.u32()?;
    }
    let mut name: &[u8] = &[];
    if cmn & ATTR_CMN_NAME != 0 {
        let at = c.pos;
        let off = c.i32()?;
        let nlen = c.u32()? as usize;
        let s =
            usize::try_from(at as i64 + i64::from(off)).map_err(|_| Malformed("name offset"))?;
        let raw = entry
            .get(s..s.checked_add(nlen).ok_or(Malformed("name length"))?)
            .ok_or(Malformed("name past end"))?;
        // The length includes the terminating NUL.
        name = match raw.iter().position(|&b| b == 0) {
            Some(i) => &raw[..i],
            None => raw,
        };
    }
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
        m.size = c.i64()?.max(0) as u64;
    } else if let Some(t) = total {
        m.size = t;
    }
    Ok(BulkEntry {
        name,
        meta: m,
        errno,
        returned,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds one entry the way the kernel lays it out.
    fn entry(name: &[u8], objtype: u32, file: bool, errno: Option<u32>) -> Vec<u8> {
        let mut fixed: Vec<u8> = Vec::new();
        let mut cmn = ATTR_CMN_RETURNED_ATTRS | ATTR_CMN_NAME | ATTR_CMN_DEVID | ATTR_CMN_OBJTYPE;
        cmn |= ATTR_CMN_CRTIME | ATTR_CMN_MODTIME | ATTR_CMN_CHGTIME | ATTR_CMN_ACCTIME;
        cmn |= ATTR_CMN_ACCESSMASK | ATTR_CMN_FILEID;
        if errno.is_some() {
            cmn |= ATTR_CMN_ERROR;
        }
        let (dir, fil) = if file {
            (
                0,
                ATTR_FILE_LINKCOUNT
                    | ATTR_FILE_TOTALSIZE
                    | ATTR_FILE_ALLOCSIZE
                    | ATTR_FILE_DATALENGTH,
            )
        } else {
            (
                ATTR_DIR_LINKCOUNT
                    | ATTR_DIR_MOUNTSTATUS
                    | ATTR_DIR_ALLOCSIZE
                    | ATTR_DIR_DATALENGTH,
                0,
            )
        };
        for g in [cmn, 0, dir, fil, 0] {
            fixed.extend_from_slice(&g.to_ne_bytes());
        }
        if let Some(e) = errno {
            fixed.extend_from_slice(&e.to_ne_bytes());
        }
        let name_ref_at = fixed.len() + 4; // +4 for the length prefix
        fixed.extend_from_slice(&[0; 8]); // placeholder attrreference_t
        fixed.extend_from_slice(&7i32.to_ne_bytes()); // dev
        fixed.extend_from_slice(&objtype.to_ne_bytes());
        for t in [(10i64, 1i64), (20, 2), (30, 3), (40, 4)] {
            fixed.extend_from_slice(&t.0.to_ne_bytes());
            fixed.extend_from_slice(&t.1.to_ne_bytes());
        }
        fixed.extend_from_slice(&0o100644u32.to_ne_bytes());
        fixed.extend_from_slice(&99u64.to_ne_bytes());
        if file {
            fixed.extend_from_slice(&3u32.to_ne_bytes());
            fixed.extend_from_slice(&5000i64.to_ne_bytes()); // total
            fixed.extend_from_slice(&8192i64.to_ne_bytes()); // alloc
            fixed.extend_from_slice(&4000i64.to_ne_bytes()); // data length
        } else {
            fixed.extend_from_slice(&2u32.to_ne_bytes());
            fixed.extend_from_slice(&DIR_MNTSTATUS_MNTPOINT.to_ne_bytes());
            fixed.extend_from_slice(&0i64.to_ne_bytes());
            fixed.extend_from_slice(&96i64.to_ne_bytes());
        }
        let name_data_at = fixed.len() + 4;
        let off = (name_data_at - name_ref_at) as i32;
        let r = name_ref_at - 4;
        fixed[r..r + 4].copy_from_slice(&off.to_ne_bytes());
        fixed[r + 4..r + 8].copy_from_slice(&((name.len() + 1) as u32).to_ne_bytes());
        fixed.extend_from_slice(name);
        fixed.push(0);
        while !fixed.len().is_multiple_of(4) {
            fixed.push(0);
        }
        let mut out = ((fixed.len() + 4) as u32).to_ne_bytes().to_vec();
        out.extend_from_slice(&fixed);
        out
    }

    #[test]
    fn parses_file_and_directory_entries() {
        let mut buf = entry(b"f\xffile", VREG, true, None);
        buf.extend(entry(b"mnt", VDIR, false, None));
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
        let buf = entry(b"x", VREG, true, Some(13));
        let mut out = Vec::new();
        parse(&buf, 1, &mut out).unwrap();
        assert_eq!(out[0].errno, 13);
        assert_eq!(out[0].name, b"x");
    }

    #[test]
    fn rejects_truncated_and_hostile_buffers() {
        let buf = entry(b"name", VREG, true, None);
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
    }
}
