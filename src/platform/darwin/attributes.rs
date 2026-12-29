//! No-follow lookup of a single stored name. A stat value of zero carries
//! no availability bit. Ask for the returned attributes on that same name.
use crate::platform::{Kind, Meta, attrbuf};
use rustix::fd::{AsFd, AsRawFd};
use std::ffi::CStr;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum LookupError {
    Io(i32),
    Missing,
    Changed,
    Boundary,
}

pub(super) fn lookup<'a>(
    fd: impl AsFd,
    name: &CStr,
    epoch: Option<Kind>,
    bytes: &'a mut [u8],
) -> Result<attrbuf::BulkEntry<'a>, LookupError> {
    let mut attrs = libc::attrlist {
        bitmapcount: attrbuf::ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: if epoch.is_some() {
            attrbuf::COMPARISON_COMMON
        } else {
            libc::ATTR_CMN_RETURNED_ATTRS | libc::ATTR_CMN_NAME
        },
        volattr: 0,
        dirattr: if epoch == Some(Kind::Dir) {
            attrbuf::ATTR_DIR_MOUNTSTATUS
        } else {
            0
        },
        fileattr: if epoch == Some(Kind::File) {
            attrbuf::COMPARISON_FILE
        } else {
            0
        },
        forkattr: 0,
    };
    // SAFETY: name is terminated, the descriptor is live and both buffers are
    // writable for the requested lengths. No pointers escape this call.
    let rc = unsafe {
        libc::getattrlistat(
            fd.as_fd().as_raw_fd(),
            name.as_ptr(),
            (&raw mut attrs).cast(),
            bytes.as_mut_ptr().cast(),
            bytes.len(),
            libc::FSOPT_NOFOLLOW.into(),
        )
    };
    if rc != 0 {
        return Err(LookupError::Io(
            std::io::Error::last_os_error()
                .raw_os_error()
                .unwrap_or(libc::EIO),
        ));
    }

    let (row, _, _) = attrbuf::parse_first(bytes).map_err(|_| LookupError::Missing)?;
    Ok(row)
}

pub(super) fn named(fd: impl AsFd, name: &CStr, epoch: Option<Kind>) -> Result<Meta, LookupError> {
    let mut bytes = [0u8; 2048];
    let row = lookup(fd, name, epoch, &mut bytes)?;
    check_name(&row, name, epoch)
}

fn check_name(
    row: &attrbuf::BulkEntry<'_>,
    name: &CStr,
    epoch: Option<Kind>,
) -> Result<Meta, LookupError> {
    if row.errno != 0 {
        return Err(LookupError::Missing);
    }
    if row.name != name.to_bytes() {
        return Err(LookupError::Changed);
    }
    if let Some(kind) = epoch {
        if row.meta.mount_point {
            return Err(LookupError::Boundary);
        }
        if row.meta.btime != 0
            || (row.returned[0] & attrbuf::ATTR_CMN_OBJTYPE != 0 && row.meta.kind != kind)
        {
            return Err(LookupError::Changed);
        }
        if !row.meta.epoch_birth {
            return Err(LookupError::Missing);
        }
    }
    Ok(row.meta)
}

pub(super) fn matches_epoch(attr: Meta, stat: Meta) -> bool {
    attr.epoch_birth
        && attr.btime == 0
        && attr.kind == stat.kind
        && attr.id() == stat.id()
        && attr.btime == stat.btime
        && attr.mtime == stat.mtime
        && attr.ctime == stat.ctime
        && attr.mode == stat.mode
        && match attr.kind {
            Kind::File => attr.nlink == stat.nlink && attr.size == stat.size,
            Kind::Dir => !attr.mount_point && !stat.mount_point,
            _ => false,
        }
}

pub(super) fn corroborate(fd: impl AsFd, name: &CStr, stat: &mut Meta) {
    // Keep the original stat for read-only accounting even when the
    // additional evidence cannot be established.
    stat.epoch_birth =
        named(fd, name, Some(stat.kind)).is_ok_and(|attr| matches_epoch(attr, *stat));
}

#[cfg(test)]
mod tests {
    use super::*;
    use attrbuf::synth::{Spec, encode};

    #[test]
    fn directory_proof_distinguishes_absent_fields_from_live_disagreement() {
        let mut dir = Spec::dir(b"dir", 2);
        dir.times[0] = (0, 0);
        dir.dir = attrbuf::ATTR_DIR_MOUNTSTATUS;
        let proof = |s: &Spec| {
            let bytes = encode(s);
            let (row, _, _) = attrbuf::parse_first(&bytes).unwrap();
            check_name(&row, c"dir", Some(Kind::Dir))
        };
        let attr = proof(&dir).unwrap();
        let stat = Meta {
            epoch_birth: false,
            nlink: 5,
            size: 128,
            ..attr
        };
        assert!(matches_epoch(attr, stat));
        assert!(!matches_epoch(stat, stat));
        for changed in [
            Meta { dev: 2, ..stat },
            Meta { ino: 3, ..stat },
            Meta { btime: 1, ..stat },
            Meta {
                kind: Kind::Symlink,
                ..stat
            },
            Meta { mtime: 1, ..stat },
            Meta { ctime: 12, ..stat },
            Meta {
                mode: 0o600,
                ..stat
            },
            Meta {
                mount_point: true,
                ..stat
            },
        ] {
            assert!(!matches_epoch(attr, changed));
        }
        let mut missing = dir.clone();
        missing.cmn &= !attrbuf::ATTR_CMN_CRTIME;
        assert_eq!(proof(&missing), Err(LookupError::Missing));
        missing = dir.clone();
        missing.dir = 0;
        assert_eq!(proof(&missing), Err(LookupError::Missing));
        let mut renamed = dir.clone();
        renamed.name = b"Dir".to_vec();
        assert_eq!(proof(&renamed), Err(LookupError::Changed));
        let mut changed = dir.clone();
        changed.times[0] = (1, 0);
        assert_eq!(proof(&changed), Err(LookupError::Changed));
        dir.mount = attrbuf::DIR_MNTSTATUS_MNTPOINT;
        assert_eq!(proof(&dir), Err(LookupError::Boundary));
    }

    #[test]
    fn a_stat_zero_never_substitutes_for_returned_creation_evidence() {
        let attr = Meta {
            epoch_birth: true,
            kind: Kind::File,
            dev: 1,
            ino: 2,
            nlink: 1,
            size: 7,
            ctime: 11,
            mode: 0o644,
            ..Meta::default()
        };
        let stat = Meta {
            epoch_birth: false,
            ..attr
        };
        assert!(matches_epoch(attr, stat));
        assert!(!matches_epoch(stat, stat));
        for changed in [
            Meta { dev: 2, ..stat },
            Meta { ino: 3, ..stat },
            Meta { btime: 1, ..stat },
            Meta {
                kind: Kind::Symlink,
                ..stat
            },
            Meta { mtime: 1, ..stat },
            Meta { ctime: 12, ..stat },
            Meta { size: 8, ..stat },
            Meta { nlink: 2, ..stat },
            Meta {
                mode: 0o600,
                ..stat
            },
        ] {
            assert!(!matches_epoch(attr, changed));
        }
    }
}
