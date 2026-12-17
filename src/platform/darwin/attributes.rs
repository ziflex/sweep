//! No-follow lookup of a single stored name. A stat value of zero carries
//! no availability bit. Ask for the returned attributes on that same name.
use crate::platform::{Meta, attrbuf};
use rustix::fd::{AsFd, AsRawFd};
use std::ffi::CStr;

#[derive(Debug)]
pub(super) enum LookupError {
    Io(i32),
    Missing,
    Changed,
}

pub(super) fn named(fd: impl AsFd, name: &CStr, epoch: bool) -> Result<Meta, LookupError> {
    let mut attrs = libc::attrlist {
        bitmapcount: attrbuf::ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: if epoch {
            attrbuf::EPOCH_COMMON
        } else {
            libc::ATTR_CMN_RETURNED_ATTRS | libc::ATTR_CMN_NAME
        },
        volattr: 0,
        dirattr: 0,
        fileattr: if epoch { attrbuf::EPOCH_FILE } else { 0 },
        forkattr: 0,
    };
    let mut bytes = [0u8; 2048];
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
    let (row, _) = attrbuf::parse_first(&bytes).map_err(|_| LookupError::Missing)?;
    if row.name != name.to_bytes() {
        return Err(LookupError::Changed);
    }
    Ok(row.meta)
}

pub(super) fn matches_epoch(attr: Meta, stat: Meta) -> bool {
    attr.epoch_birth
        && attr.kind == crate::platform::Kind::File
        && attr.btime == 0
        && attr.kind == stat.kind
        && attr.id() == stat.id()
        && attr.btime == stat.btime
        && attr.mtime == stat.mtime
        && attr.ctime == stat.ctime
        && attr.nlink == stat.nlink
        && attr.size == stat.size
        && attr.mode == stat.mode
}

pub(super) fn corroborate(fd: impl AsFd, name: &CStr, stat: &mut Meta) {
    // Keep the original stat for read-only accounting even when the
    // additional evidence cannot be established.
    stat.epoch_birth = named(fd, name, true).is_ok_and(|attr| matches_epoch(attr, *stat));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::Kind;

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
