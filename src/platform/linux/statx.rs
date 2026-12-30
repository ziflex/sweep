//! The metadata contract for `statx` records.
//!
//! `statx` reports which fields it filled in `stx_mask`. A field outside the
//! returned mask is not an observation, whatever its value. An entry that
//! lacks a required field is reported as unexaminable, never completed with
//! defaults:
//!
//! * every entry needs its type, mode, inode number, mount ID, size and
//!   allocated blocks. Directories are no exception: an unreported
//!   directory size is not a size of 0, and the entry becomes `unreadable`
//!   (the totals around it are lower bounds).
//!
//! The link count is descriptive, as on Darwin (architecture.md, *Bulk
//! attribute contract*): without `STATX_NLINK` it is stored as 0, which
//! means "not reported". Reports omit counts of 0 and 1 alike, and sharing
//! figures come from allocation identity, never from the link count.
//!
//! Birth time is optional. Without it the entry keeps the weak-identity
//! sentinel 0 (the change time is never substituted), and the JSON report
//! omits `created_at`.
//!
//! [`Record`] is sweep's own copy of the fields it reads: `rustix::fs::Statx`
//! is `#[non_exhaustive]`, so synthetic records for tests could not be built
//! from it.

use crate::platform::{FileId, FsError, Kind, Meta, SpecialEvidence, SysOp};
use rustix::fs::{Statx, StatxAttributes, StatxFlags, StatxTimestamp};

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

/// Required of every entry, directories included.
pub(crate) const REQUIRED: StatxFlags = StatxFlags::TYPE
    .union(StatxFlags::MODE)
    .union(StatxFlags::INO)
    .union(StatxFlags::MNT_ID)
    .union(StatxFlags::SIZE)
    .union(StatxFlags::BLOCKS);

/// Additional comparison fields required for a FIFO, a socket, an epoch observation
/// and every live removal check.
pub(super) const COMPARISON_FIELDS: StatxFlags = StatxFlags::BTIME
    .union(StatxFlags::NLINK)
    .union(StatxFlags::MTIME)
    .union(StatxFlags::CTIME);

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
    /// `stx_attributes`: flags the kernel sets only when they hold.
    pub attributes: u64,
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
            attributes: x.stx_attributes.bits(),
            atime: Time::from(&x.stx_atime),
            mtime: Time::from(&x.stx_mtime),
            ctime: Time::from(&x.stx_ctime),
            btime: Time::from(&x.stx_btime),
        }
    }
}

impl Record {
    /// The entry is an automount or referral point (`S_AUTOMOUNT`: NFS, AFS
    /// and CIFS referrals). Opening it could mount a filesystem.
    ///
    /// The attribute is honoured whether or not `stx_attributes_mask`
    /// reports it: the kernel only ever sets the bit when it holds, and a
    /// refusal is the conservative reading. autofs does not set it; the
    /// provider recognizes autofs by its filesystem type instead.
    pub(crate) fn automount_trigger(&self) -> bool {
        StatxAttributes::from_bits_retain(self.attributes).contains(StatxAttributes::AUTOMOUNT)
    }

    /// Only a returned type can identify a pipe or socket. The comparisons
    /// must also come from this record, including genuine zero timestamps.
    pub(crate) fn special(&self) -> SpecialEvidence {
        let mask = StatxFlags::from_bits_retain(self.mask);

        if !mask.contains(StatxFlags::TYPE) {
            return SpecialEvidence::None;
        }

        let special = match u32::from(self.mode) & libc::S_IFMT {
            libc::S_IFIFO => SpecialEvidence::Fifo,
            libc::S_IFSOCK => SpecialEvidence::Socket,
            _ => return SpecialEvidence::None,
        };

        if mask.contains(REQUIRED | COMPARISON_FIELDS) {
            special
        } else {
            SpecialEvidence::Unverified
        }
    }

    /// Roots and directory entries use the same returned fields. A failed
    /// conversion yields no public metadata, but a returned FIFO or socket identity
    /// can still contradict an otherwise complete observation of a peer.
    pub(super) fn for_scan(
        &self,
        displaced: &mut Vec<(FileId, i64)>,
    ) -> Result<(Meta, u64, SpecialEvidence), FsError> {
        let special = self.special();
        let (meta, mount) = meta_of(self).inspect_err(|_| {
            let mask = StatxFlags::from_bits_retain(self.mask);

            if special != SpecialEvidence::None && mask.contains(StatxFlags::INO) {
                let id = FileId {
                    dev: device(self.dev_major, self.dev_minor),
                    ino: self.ino,
                };

                let birth = if mask.contains(StatxFlags::BTIME) {
                    ns(self.btime)
                } else {
                    0
                };

                displaced.push((id, birth));
            }
        })?;

        Ok((meta, mount, special))
    }

    /// The kernel reported a creation time of exactly the epoch, in the same
    /// record as the link count and the modification and change times.
    ///
    /// The returned mask is the evidence. A record without `STATX_BTIME`
    /// reports no creation time at all, so its zero is never this evidence
    /// (docs/execution.md, *Epoch creation times*).
    pub(crate) fn epoch_birth(&self) -> bool {
        StatxFlags::from_bits_retain(self.mask).contains(COMPARISON_FIELDS)
            && self.btime == Time::default()
    }
}

/// The device identity of `major:minor`, all 64 bits of the glibc
/// encoding (`makedev`), which is also what `st_dev` holds: identities
/// from discovery and from the opened descriptor are both `statx` records,
/// and the native tests compare them with `lstat`.
pub(crate) fn device(major: u32, minor: u32) -> u64 {
    rustix::fs::makedev(major, minor)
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
    let allocated = r
        .blocks
        .checked_mul(512)
        .ok_or(FsError::os(SysOp::Lstat, libc::EOVERFLOW))?;
    let time = |bit: StatxFlags, t: Time| if has.contains(bit) { ns(t) } else { 0 };
    let meta = Meta {
        kind,
        mode: r.mode & 0o7777,
        mode_missing: false,
        dev: device(r.dev_major, r.dev_minor),
        ino: r.ino,
        nlink: if has.contains(StatxFlags::NLINK) {
            r.nlink
        } else {
            0
        },
        size: r.size,
        allocated,
        mtime: time(StatxFlags::MTIME, r.mtime),
        atime: time(StatxFlags::ATIME, r.atime),
        ctime: time(StatxFlags::CTIME, r.ctime),
        btime: time(StatxFlags::BTIME, r.btime),
        // The mask is the evidence: a zero outside it stays unavailable.
        epoch_birth: r.epoch_birth(),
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
            attributes: 0,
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
    fn fifo_needs_the_returned_type_and_comparison_fields() {
        let mut r = record(Kind::Other, 7);
        r.mode = libc::S_IFIFO as u16;
        let (m, _) = meta_of(&r).unwrap();
        assert_eq!((m.kind, m.mode), (Kind::Other, 0));
        assert_eq!(r.special(), SpecialEvidence::Fifo);
        assert_eq!(
            without(r, StatxFlags::ATIME).special(),
            SpecialEvidence::Fifo
        );
        assert_eq!(
            without(r, StatxFlags::TYPE).special(),
            SpecialEvidence::None
        );

        for bit in (REQUIRED | COMPARISON_FIELDS) - StatxFlags::TYPE {
            assert_eq!(
                without(r, bit).special(),
                SpecialEvidence::Unverified,
                "{bit:?}"
            );
        }

        for bit in REQUIRED {
            let mut discarded = Vec::new();
            assert!(without(r, bit).for_scan(&mut discarded).is_err());

            if bit == StatxFlags::TYPE || bit == StatxFlags::INO {
                assert!(discarded.is_empty());
            } else {
                assert_eq!(discarded, [(m.id(), m.btime)]);
            }
        }

        let mut discarded = Vec::new();
        let overflow = Record {
            blocks: u64::MAX,
            ..r
        };
        assert!(overflow.for_scan(&mut discarded).is_err());
        assert_eq!(discarded, [(m.id(), m.btime)]);

        let socket = Record {
            mode: libc::S_IFSOCK as u16,
            ..r
        };
        assert_eq!(meta_of(&socket).unwrap().0, m);
        assert_eq!(socket.special(), SpecialEvidence::Socket);
        assert_eq!(
            without(socket, StatxFlags::TYPE).special(),
            SpecialEvidence::None
        );

        for bit in (REQUIRED | COMPARISON_FIELDS) - StatxFlags::TYPE {
            assert_eq!(
                without(socket, bit).special(),
                SpecialEvidence::Unverified,
                "{bit:?}"
            );
        }

        for mode in [libc::S_IFBLK, libc::S_IFCHR, 0, libc::S_IFMT] {
            let other = Record {
                mode: mode as u16,
                ..r
            };
            assert_eq!(meta_of(&other).unwrap().0, m);
            assert_eq!(other.special(), SpecialEvidence::None);
        }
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
                mode_missing: false,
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
        let mut zero = record(Kind::File, 7);
        zero.mode &= !0o7777;
        assert_eq!(meta_of(&zero).unwrap().0, Meta { mode: 0, ..m });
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
                StatxFlags::SIZE,
                StatxFlags::BLOCKS,
            ] {
                let e = meta_of(&without(record(kind, 1), bit)).unwrap_err();
                assert_eq!(
                    (e.sys, e.class, e.errno),
                    (SysOp::Lstat, ErrClass::Other, libc::ENOTSUP)
                );
                assert_eq!(e.message(), "lstat: operation not supported");
            }
        }
    }

    #[test]
    fn optional_fields_outside_the_mask_are_not_observations() {
        let mut r = record(Kind::File, 1);
        r.mask = REQUIRED.bits();
        let (m, _) = meta_of(&r).unwrap();
        assert_eq!(
            (m.nlink, m.mtime, m.atime, m.ctime, m.btime),
            (0, 0, 0, 0, 0)
        );
    }

    /// Never the change time, never an epoch claim: only a reported zero
    /// is the epoch, and the identity stays weak either way.
    #[test]
    fn missing_birth_time_is_the_weak_sentinel() {
        let (m, _) = meta_of(&without(record(Kind::File, 1), StatxFlags::BTIME)).unwrap();
        assert_eq!(m.btime, 0);
        assert_eq!(m.ctime, 4_000_000_040);
        assert!(!m.epoch_birth);

        for kind in [Kind::Dir, Kind::File, Kind::Symlink] {
            let mut r = record(kind, 1);
            r.btime = Time::default();
            let (m, _) = meta_of(&r).unwrap();
            assert_eq!(m.btime, 0);
            assert!(m.epoch_birth, "{kind:?}: the kernel reported the epoch");

            let (m, _) = meta_of(&without(r, StatxFlags::BTIME)).unwrap();
            assert!(m.btime == 0 && !m.epoch_birth, "{kind:?}");

            let (m, _) = meta_of(&without(r, StatxFlags::CTIME)).unwrap();
            assert!(
                !m.epoch_birth,
                "{kind:?}: an incomplete record is no evidence"
            );
        }
    }

    /// Only a record that reports the creation time, and the fields later
    /// checks compare with it, can turn a zero into the epoch.
    #[test]
    fn reported_epoch_needs_the_whole_mask() {
        let epoch = || {
            let mut r = record(Kind::Dir, 1);
            r.btime = Time::default();
            r
        };

        assert!(
            !record(Kind::Dir, 1).epoch_birth(),
            "a later creation time is not the epoch"
        );
        assert!(epoch().epoch_birth());

        for bit in [
            StatxFlags::BTIME,
            StatxFlags::NLINK,
            StatxFlags::MTIME,
            StatxFlags::CTIME,
        ] {
            assert!(!without(epoch(), bit).epoch_birth(), "{bit:?}");
        }

        let mut later = epoch();
        later.btime = Time { sec: 0, nsec: 1 };
        assert!(!later.epoch_birth(), "one nanosecond is not the epoch");
    }

    /// The automount attribute is not an observation of size, so it never
    /// makes an entry unexaminable; it only marks the entry.
    #[test]
    fn automount_attribute_marks_the_record() {
        let mut r = record(Kind::Dir, 1);
        assert!(!r.automount_trigger());
        r.attributes = StatxAttributes::AUTOMOUNT.bits();
        assert!(r.automount_trigger());
        assert!(meta_of(&r).is_ok());
        r.attributes = (StatxAttributes::MOUNT_ROOT | StatxAttributes::IMMUTABLE).bits();
        assert!(!r.automount_trigger(), "other attributes are not triggers");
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
        // The kernel's own 32-bit encoding of small numbers is the same value.
        assert_eq!(device(8, 1), 0x801);
        let mut r = record(Kind::File, 1);
        (r.dev_major, r.dev_minor) = (0x1_2345, 0xab_cdef);
        assert_eq!(meta_of(&r).unwrap().0.dev, wide);
    }
}
