//! The metadata contract for `statx` records (AGENTS.md rule 12).
//!
//! `statx` reports which fields it filled in `stx_mask`. A field outside the
//! returned mask is not an observation, whatever its value. An entry that
//! lacks a required field is reported as unexaminable, never completed with
//! defaults:
//!
//! * every entry needs its type, mode, inode number and mount ID;
//! * every non-directory also needs its size and allocated blocks.
//!
//! Birth time is optional. Without it the entry keeps the weak-identity
//! sentinel 0 (the change time is never substituted), and the JSON report
//! omits `created_at`.
//!
//! [`Record`] is sweep's own copy of the fields it reads: `rustix::fs::Statx`
//! is `#[non_exhaustive]`, so synthetic records for tests could not be built
//! from it.

use crate::platform::{FsError, Kind, Meta, SysOp};
use rustix::fs::{Statx, StatxFlags, StatxTimestamp};

/// Fields requested for every entry.
pub(crate) const REQUEST: StatxFlags = StatxFlags::TYPE
    .union(StatxFlags::MODE)
    .union(StatxFlags::NLINK)
    .union(StatxFlags::INO)
    .union(StatxFlags::SIZE)
    .union(StatxFlags::BLOCKS)
    .union(StatxFlags::ATIME)
    .union(StatxFlags::MTIME)
    .union(StatxFlags::CTIME)
    .union(StatxFlags::BTIME)
    .union(StatxFlags::MNT_ID);

/// Required of every entry.
pub(crate) const REQUIRED: StatxFlags = StatxFlags::TYPE
    .union(StatxFlags::MODE)
    .union(StatxFlags::INO)
    .union(StatxFlags::MNT_ID);

/// Additionally required of every non-directory.
pub(crate) const REQUIRED_SIZES: StatxFlags = StatxFlags::SIZE.union(StatxFlags::BLOCKS);

/// A `statx` timestamp.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Time {
    pub sec: i64,
    pub nsec: u32,
}

impl From<&StatxTimestamp> for Time {
    fn from(t: &StatxTimestamp) -> Time {
        Time {
            sec: t.tv_sec,
            nsec: t.tv_nsec,
        }
    }
}

/// The fields of one `statx` record that sweep reads, with the returned
/// mask.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Record {
    pub mask: u32,
    pub mode: u16,
    pub nlink: u32,
    pub ino: u64,
    pub size: u64,
    pub blocks: u64,
    pub dev_major: u32,
    pub dev_minor: u32,
    pub mnt_id: u64,
    pub atime: Time,
    pub mtime: Time,
    pub ctime: Time,
    pub btime: Time,
}

impl From<&Statx> for Record {
    fn from(x: &Statx) -> Record {
        Record {
            mask: x.stx_mask,
            mode: x.stx_mode,
            nlink: x.stx_nlink,
            ino: x.stx_ino,
            size: x.stx_size,
            blocks: x.stx_blocks,
            dev_major: x.stx_dev_major,
            dev_minor: x.stx_dev_minor,
            mnt_id: x.stx_mnt_id,
            atime: Time::from(&x.stx_atime),
            mtime: Time::from(&x.stx_mtime),
            ctime: Time::from(&x.stx_ctime),
            btime: Time::from(&x.stx_btime),
        }
    }
}

/// The device identity of `major:minor`, all 64 bits of the glibc
/// encoding. Every device sweep compares on Linux passes through here, from
/// `statx` (major and minor) or `fstat` ([`device_of_st_dev`]), because
/// identity checks compare one with the other.
pub(crate) fn device(major: u32, minor: u32) -> u64 {
    rustix::fs::makedev(major, minor)
}

/// [`device`] of an `st_dev` value.
pub(crate) fn device_of_st_dev(dev: u64) -> u64 {
    device(rustix::fs::major(dev), rustix::fs::minor(dev))
}

/// The kind encoded in `st_mode`.
pub(crate) fn kind_of(mode: u16) -> Kind {
    match u32::from(mode) & libc::S_IFMT {
        libc::S_IFREG => Kind::File,
        libc::S_IFDIR => Kind::Dir,
        libc::S_IFLNK => Kind::Symlink,
        _ => Kind::Other,
    }
}

/// Unix nanoseconds; `(0, 0)` stays the "unavailable" sentinel 0, as on
/// Darwin.
fn ns(t: Time) -> i64 {
    if t.sec == 0 && t.nsec == 0 {
        0
    } else {
        t.sec
            .saturating_mul(1_000_000_000)
            .saturating_add(i64::from(t.nsec))
    }
}

/// Error for an entry whose record lacks a required field: "lstat:
/// operation not supported" (class `error`). Per-entry `statx` failures
/// use `lstat` too, so issues keep their existing shape.
fn incomplete() -> FsError {
    FsError::os(SysOp::Lstat, libc::ENOTSUP)
}

/// The observed metadata of `r` and its mount ID, or the reason the entry
/// cannot be examined. `mount_point` is left to the caller, which knows the
/// mount ID of the containing directory.
pub(crate) fn meta_of(r: &Record) -> Result<(Meta, u64), FsError> {
    let has = StatxFlags::from_bits_retain(r.mask);
    if !has.contains(REQUIRED) {
        return Err(incomplete());
    }
    let kind = kind_of(r.mode);
    if kind != Kind::Dir && !has.contains(REQUIRED_SIZES) {
        return Err(incomplete());
    }
    let size = if has.contains(StatxFlags::SIZE) {
        r.size
    } else {
        0
    };
    let allocated = if has.contains(StatxFlags::BLOCKS) {
        r.blocks
            .checked_mul(512)
            .ok_or(FsError::os(SysOp::Lstat, libc::EOVERFLOW))?
    } else {
        0
    };
    let time = |bit: StatxFlags, t: Time| if has.contains(bit) { ns(t) } else { 0 };
    let meta = Meta {
        kind,
        mode: r.mode & 0o7777,
        dev: device(r.dev_major, r.dev_minor),
        ino: r.ino,
        nlink: if has.contains(StatxFlags::NLINK) {
            r.nlink
        } else {
            0
        },
        size,
        allocated,
        mtime: time(StatxFlags::MTIME, r.mtime),
        atime: time(StatxFlags::ATIME, r.atime),
        ctime: time(StatxFlags::CTIME, r.ctime),
        btime: time(StatxFlags::BTIME, r.btime),
        // Nothing on Linux consumes it; a genuine epoch birth stays weak,
        // which is conservative.
        epoch_birth: false,
        mount_point: false,
    };
    Ok((meta, r.mnt_id))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::platform::ErrClass;

    pub(crate) const MNT: u64 = 21;

    fn mode_of(kind: Kind) -> u16 {
        let fmt = match kind {
            Kind::File => libc::S_IFREG,
            Kind::Dir => libc::S_IFDIR,
            Kind::Symlink => libc::S_IFLNK,
            _ => libc::S_IFIFO,
        };
        (fmt | 0o644) as u16
    }

    /// A complete record of `kind` on mount [`MNT`].
    pub(crate) fn record(kind: Kind, ino: u64) -> Record {
        Record {
            mask: REQUEST.bits(),
            mode: mode_of(kind),
            nlink: 1,
            ino,
            size: 10,
            blocks: 8,
            dev_major: 8,
            dev_minor: 1,
            mnt_id: MNT,
            atime: Time { sec: 3, nsec: 30 },
            mtime: Time { sec: 2, nsec: 20 },
            ctime: Time { sec: 4, nsec: 40 },
            btime: Time { sec: 1, nsec: 10 },
        }
    }

    fn without(mut r: Record, bit: StatxFlags) -> Record {
        r.mask &= !bit.bits();
        r
    }

    #[test]
    fn complete_records_convert_by_kind() {
        let (m, mnt) = meta_of(&record(Kind::File, 7)).unwrap();
        assert_eq!(mnt, MNT);
        assert_eq!(
            m,
            Meta {
                kind: Kind::File,
                mode: 0o644,
                dev: 0x801,
                ino: 7,
                nlink: 1,
                size: 10,
                allocated: 4096,
                mtime: 2_000_000_020,
                atime: 3_000_000_030,
                ctime: 4_000_000_040,
                btime: 1_000_000_010,
                epoch_birth: false,
                mount_point: false,
            }
        );
        for (fmt, kind) in [
            (libc::S_IFDIR, Kind::Dir),
            (libc::S_IFLNK, Kind::Symlink),
            (libc::S_IFIFO, Kind::Other),
            (libc::S_IFSOCK, Kind::Other),
            (libc::S_IFCHR, Kind::Other),
            (libc::S_IFBLK, Kind::Other),
        ] {
            let mut r = record(Kind::File, 1);
            r.mode = (fmt | 0o4755) as u16;
            let (m, _) = meta_of(&r).unwrap();
            assert_eq!(m.kind, kind);
            assert_eq!(m.mode, 0o4755, "permission bits keep setuid");
        }
    }

    #[test]
    fn every_required_field_is_required() {
        for kind in [Kind::File, Kind::Symlink, Kind::Other, Kind::Dir] {
            for bit in [
                StatxFlags::TYPE,
                StatxFlags::MODE,
                StatxFlags::INO,
                StatxFlags::MNT_ID,
            ] {
                let e = meta_of(&without(record(kind, 1), bit)).unwrap_err();
                assert_eq!(
                    (e.sys, e.class, e.errno),
                    (SysOp::Lstat, ErrClass::Other, libc::ENOTSUP)
                );
                assert_eq!(e.message(), "lstat: operation not supported");
            }
            for bit in [StatxFlags::SIZE, StatxFlags::BLOCKS] {
                let r = meta_of(&without(record(kind, 1), bit));
                if kind == Kind::Dir {
                    let (m, _) = r.unwrap();
                    assert_eq!(
                        m.size + m.allocated,
                        if bit == StatxFlags::SIZE { 4096 } else { 10 },
                        "an unreported directory size counts as 0"
                    );
                } else {
                    assert_eq!(r.unwrap_err().errno, libc::ENOTSUP, "{kind:?} {bit:?}");
                }
            }
        }
    }

    #[test]
    fn optional_fields_outside_the_mask_are_not_observations() {
        let mut r = record(Kind::File, 1);
        r.mask = (REQUIRED | REQUIRED_SIZES).bits();
        let (m, _) = meta_of(&r).unwrap();
        assert_eq!(
            (m.nlink, m.mtime, m.atime, m.ctime, m.btime),
            (0, 0, 0, 0, 0)
        );
    }

    /// Never the change time, never an epoch claim.
    #[test]
    fn missing_birth_time_is_the_weak_sentinel() {
        let (m, _) = meta_of(&without(record(Kind::File, 1), StatxFlags::BTIME)).unwrap();
        assert_eq!(m.btime, 0);
        assert_eq!(m.ctime, 4_000_000_040);
        assert!(!m.epoch_birth);
        let mut r = record(Kind::Dir, 1);
        r.btime = Time::default();
        let (m, _) = meta_of(&r).unwrap();
        assert_eq!(m.btime, 0);
        assert!(!m.epoch_birth, "a reported epoch birth stays weak on Linux");
    }

    #[test]
    fn allocation_overflow_is_rejected() {
        let mut r = record(Kind::File, 1);
        r.blocks = u64::MAX / 256;
        let e = meta_of(&r).unwrap_err();
        assert_eq!((e.sys, e.errno), (SysOp::Lstat, libc::EOVERFLOW));
        r.blocks = u64::MAX / 512;
        assert_eq!(meta_of(&r).unwrap().0.allocated, (u64::MAX / 512) * 512);
    }

    #[test]
    fn devices_keep_all_bits_and_share_one_encoding() {
        let wide = device(0x1_2345, 0xab_cdef);
        assert!(wide > u64::from(u32::MAX), "{wide:#x}");
        assert_eq!(rustix::fs::major(wide), 0x1_2345);
        assert_eq!(rustix::fs::minor(wide), 0xab_cdef);
        assert_eq!(device_of_st_dev(wide), wide);
        // The kernel's own 32-bit encoding of small numbers is the same value.
        assert_eq!(device(8, 1), 0x801);
        assert_eq!(device_of_st_dev(0x801), device(8, 1));
        assert_eq!(device(259, 0x12345), device_of_st_dev(device(259, 0x12345)));
        let mut r = record(Kind::File, 1);
        (r.dev_major, r.dev_minor) = (0x1_2345, 0xab_cdef);
        assert_eq!(meta_of(&r).unwrap().0.dev, wide);
    }
}
