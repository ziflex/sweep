//! Mounted filesystems (`statfs(2)`, `getfsstat(2)`), for `sweep disk`.

use crate::platform::{FsError, SysOp, Volume};
use std::path::{Path, PathBuf};

fn cstr(chars: &[libc::c_char]) -> String {
    let bytes: Vec<u8> = chars
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8)
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

fn from_statfs(s: &libc::statfs) -> Volume {
    let bs = u64::from(s.f_bsize);
    Volume {
        mount_point: PathBuf::from(cstr(&s.f_mntonname)),
        device: cstr(&s.f_mntfromname),
        fs_type: cstr(&s.f_fstypename),
        total: s.f_blocks.saturating_mul(bs),
        used: s.f_blocks.saturating_sub(s.f_bfree).saturating_mul(bs),
        available: s.f_bavail.saturating_mul(bs),
        important: None,
        read_only: s.f_flags & libc::MNT_RDONLY as u32 != 0,
        local: s.f_flags & libc::MNT_LOCAL as u32 != 0,
    }
}

/// The filesystem containing `path`.
pub fn volume_of(path: &Path) -> Result<Volume, FsError> {
    let s = rustix::fs::statfs(path).map_err(|e| FsError::os(SysOp::Lstat, e.raw_os_error()))?;
    Ok(from_statfs(&s))
}

/// All mounted filesystems (`getfsstat(MNT_NOWAIT)`).
pub fn volumes() -> Result<Vec<Volume>, FsError> {
    Ok(mount_records()?.iter().map(from_statfs).collect())
}

pub(super) fn mount_records() -> Result<Vec<libc::statfs>, FsError> {
    let size = std::mem::size_of::<libc::statfs>();
    // SAFETY: a null buffer with size 0 asks only for the number of mounts;
    // the kernel writes nothing.
    let n = unsafe { libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT) };
    if n < 0 {
        return Err(FsError::from_io(
            SysOp::Lstat,
            &std::io::Error::last_os_error(),
        ));
    }
    // Room for mounts that appear between the two calls.
    let cap = n as usize + 8;
    let mut buf: Vec<libc::statfs> = Vec::with_capacity(cap);
    let bytes = libc::c_int::try_from(cap * size).unwrap_or(libc::c_int::MAX);
    // SAFETY: `buf` has capacity for `cap` structs and `bytes` is at most
    // `cap * size_of::<statfs>()`, so the kernel writes only into allocated
    // memory. It returns how many structs it filled (≤ cap).
    let m = unsafe { libc::getfsstat(buf.as_mut_ptr(), bytes, libc::MNT_NOWAIT) };
    if m < 0 {
        return Err(FsError::from_io(
            SysOp::Lstat,
            &std::io::Error::last_os_error(),
        ));
    }
    if m as usize >= cap || m == 0 {
        return Err(FsError::os(SysOp::Lstat, libc::EAGAIN));
    }
    let filled = m as usize;
    // SAFETY: the kernel initialised the first `filled` elements (plain C
    // structs, valid for any bit pattern), and `filled <= capacity`.
    unsafe { buf.set_len(filled) };
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_volume() {
        let v = volume_of(Path::new("/")).unwrap();
        assert!(v.total > 0);
        assert!(v.used <= v.total && v.available <= v.total);
        assert!(!v.fs_type.is_empty());
        assert_eq!(v.mount_point, PathBuf::from("/"));
        let all = volumes().unwrap();
        assert!(!all.is_empty());
        assert!(all.iter().any(|v| v.mount_point == Path::new("/")));
    }
}
