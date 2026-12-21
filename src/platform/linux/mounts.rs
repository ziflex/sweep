//! Mounted filesystems for `sweep disk`: the mount table
//! (`/proc/self/mountinfo`), the mount ID a path reports
//! (`statx(STATX_MNT_ID)`) and the filesystem's figures (`statvfs(3)`).
//!
//! * The table is opened with `openat2(O_RDONLY | O_NONBLOCK | O_NOCTTY |
//!   O_NOFOLLOW | O_CLOEXEC, RESOLVE_NO_MAGICLINKS)`. `/proc/self` is the
//!   kernel's own symbolic link to the process directory, so
//!   `RESOLVE_NO_SYMLINKS` cannot be used; instead the descriptor must be a
//!   regular file on procfs (`fstatfs` reports `PROC_SUPER_MAGIC`). It is
//!   read whole, at most 8 MiB (a larger table is rejected, never
//!   truncated), and parsed strictly (`platform::mountinfo`). A table that
//!   fails to parse is read again (a concurrent mount change can make
//!   successive reads disagree), at most three times. A descriptor that is
//!   not procfs's, or a table that never parses, is
//!   [`FsError::mount_table`], never an errno a filesystem could return.
//! * A path's filesystem is the mount whose ID `statx` reports for it
//!   (`AT_SYMLINK_NOFOLLOW | AT_NO_AUTOMOUNT` on the canonical path), so a
//!   stacked mount resolves to the visible one and a bind mount to its own
//!   record. `statvfs` measures it, and the mount ID is checked again
//!   afterwards: a change is an error, never a figure of another mount.
//! * The listing keeps only mounts of an allowlisted local filesystem type
//!   with a `/dev/` source that are visible at their mount point; nothing
//!   else is measured, so a network or automount point is never touched. A
//!   bind mount of a subtree is left out when the filesystem's root is
//!   mounted visibly too.
//!
//! Figures are in fragment units (`f_frsize`); Free now is `f_bavail`, the
//! space an unprivileged user may use, so blocks reserved for the superuser
//! are not in it.

use crate::platform::mountinfo::{self, Mount};
use crate::platform::{FsError, SysOp, Volume};
use rustix::fd::OwnedFd;
use rustix::fs::{
    AtFlags, CWD, FileType, Mode, OFlags, ResolveFlags, StatVfsMountFlags, StatxFlags,
};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

const MOUNTINFO: &str = "/proc/self/mountinfo";
/// Larger tables are rejected (`EFBIG`), never truncated.
const LIMIT: usize = 8 << 20;
const CHUNK: usize = 64 << 10;
const ATTEMPTS: usize = 3;

/// Filesystem types whose data lives on a local device or in memory.
/// Unknown types (network, FUSE, overlay, pseudo filesystems) are not local.
pub const LOCAL_TYPES: &[&str] = &[
    "ext2", "ext3", "ext4", "xfs", "btrfs", "bcachefs", "f2fs", "jfs", "reiserfs", "nilfs2",
    "vfat", "msdos", "exfat", "ntfs", "ntfs3", "hfs", "hfsplus", "udf", "iso9660", "squashfs",
    "erofs", "zfs", "tmpfs", "ramfs",
];

pub fn is_local(fs_type: &[u8]) -> bool {
    LOCAL_TYPES.iter().any(|t| t.as_bytes() == fs_type)
}

fn os(sys: SysOp, e: rustix::io::Errno) -> FsError {
    FsError::os(sys, e.raw_os_error())
}

/// The raw table, read whole from a verified procfs descriptor.
fn read_table() -> Result<(Vec<u8>, OwnedFd), FsError> {
    let fd = rustix::fs::openat2(
        CWD,
        MOUNTINFO,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::NO_MAGICLINKS,
    )
    .map_err(|e| os(SysOp::Open, e))?;
    let fs = rustix::fs::fstatfs(&fd).map_err(|e| os(SysOp::Fstat, e))?;
    let st = rustix::fs::fstat(&fd).map_err(|e| os(SysOp::Fstat, e))?;
    if fs.f_type != rustix::fs::PROC_SUPER_MAGIC
        || FileType::from_raw_mode(st.st_mode) != FileType::RegularFile
    {
        return Err(FsError::mount_table());
    }
    let mut out = Vec::new();
    let mut chunk = vec![0u8; CHUNK];
    loop {
        match rustix::io::read(&fd, &mut chunk[..]) {
            Ok(0) => return Ok((out, fd)),
            Ok(n) => {
                if out.len() + n > LIMIT {
                    return Err(FsError::os(SysOp::Readdir, libc::EFBIG));
                }
                out.extend_from_slice(&chunk[..n]);
            }
            Err(rustix::io::Errno::INTR) => {}
            Err(e) => return Err(os(SysOp::Readdir, e)),
        }
    }
}

/// The parsed table; a table that does not parse is read again.
pub(crate) fn table() -> Result<Vec<Mount>, FsError> {
    watched_table().map(|(table, _)| table)
}

/// Keep the descriptor for the exact observation so a removal request can
/// detect namespace events while reusing the parsed table.
pub(super) fn watched_table() -> Result<(Vec<Mount>, OwnedFd), FsError> {
    for _ in 0..ATTEMPTS {
        let (bytes, fd) = read_table()?;
        if let Ok(table) = mountinfo::parse(&bytes) {
            return Ok((table, fd));
        }
    }
    Err(FsError::mount_table())
}

/// The ID of the mount `path` names (never following its final link or
/// triggering an automount).
fn mount_id(path: &Path) -> Result<u64, FsError> {
    let x = rustix::fs::statx(
        CWD,
        path,
        AtFlags::SYMLINK_NOFOLLOW | AtFlags::NO_AUTOMOUNT,
        StatxFlags::MNT_ID,
    )
    .map_err(|e| os(SysOp::Lstat, e))?;
    if !StatxFlags::from_bits_retain(x.stx_mask).contains(StatxFlags::MNT_ID) {
        return Err(FsError::os(SysOp::Lstat, libc::ENOTSUP));
    }
    Ok(x.stx_mnt_id)
}

/// The figures of `m`, measured at `at`, which must report `m` before and
/// after the measurement.
fn measure(m: &Mount, at: &Path) -> Result<Volume, FsError> {
    let v = rustix::fs::statvfs(at).map_err(|e| os(SysOp::Lstat, e))?;
    if mount_id(at)? != m.id {
        return Err(FsError::os(SysOp::Verify, libc::EAGAIN));
    }
    let unit = if v.f_frsize > 0 {
        v.f_frsize
    } else {
        v.f_bsize
    };
    Ok(Volume {
        mount_point: PathBuf::from(OsString::from_vec(m.mount_point.clone())),
        device: String::from_utf8_lossy(&m.source).into_owned(),
        fs_type: String::from_utf8_lossy(&m.fs_type).into_owned(),
        total: v.f_blocks.saturating_mul(unit),
        used: v.f_blocks.saturating_sub(v.f_bfree).saturating_mul(unit),
        available: v.f_bavail.saturating_mul(unit),
        important: None,
        read_only: v.f_flag.contains(StatVfsMountFlags::RDONLY),
        local: is_local(&m.fs_type),
    })
}

/// The filesystem containing `path` (followed like `df` does).
pub fn volume_of(path: &Path) -> Result<Volume, FsError> {
    let path = std::fs::canonicalize(path).map_err(|e| FsError::from_io(SysOp::Realpath, &e))?;
    let id = mount_id(&path)?;
    let table = table()?;
    let m = table
        .iter()
        .find(|m| m.id == id)
        .ok_or_else(|| FsError::os(SysOp::Verify, libc::EAGAIN))?;
    measure(m, &path)
}

/// Local block-device filesystems visible at their mount points. A mount
/// of a subtree (a bind mount, `root` other than `/`) is omitted when a
/// mount of the same source's root is visible: it shows part of a
/// filesystem already listed.
pub fn volumes() -> Result<Vec<Volume>, FsError> {
    let table = table()?;
    let visible: Vec<&Mount> = table
        .iter()
        .filter(|m| is_local(&m.fs_type) && m.source.starts_with(b"/dev/"))
        // A mount hidden by a later one on the same path reports another ID.
        .filter(|m| mount_id(Path::new(OsStr::from_bytes(&m.mount_point))).ok() == Some(m.id))
        .collect();
    let whole: Vec<&[u8]> = visible
        .iter()
        .filter(|m| m.root == b"/")
        .map(|m| m.source.as_slice())
        .collect();
    let mut out = Vec::new();
    for m in visible {
        if m.root != b"/" && whole.contains(&m.source.as_slice()) {
            continue;
        }
        if let Ok(v) = measure(m, Path::new(OsStr::from_bytes(&m.mount_point))) {
            out.push(v);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_describes_this_process() {
        let t = table().unwrap();
        let root = mount_id(Path::new("/")).unwrap();
        assert!(t.iter().any(|m| m.id == root && m.mount_point == b"/"));
        assert!(t.iter().any(|m| m.fs_type == b"proc"));
    }

    #[test]
    fn a_directory_reports_the_figures_of_its_filesystem() {
        let d = tempfile::tempdir().unwrap();
        let v = volume_of(d.path()).unwrap();
        let direct = rustix::fs::statvfs(d.path()).unwrap();
        let unit = if direct.f_frsize > 0 {
            direct.f_frsize
        } else {
            direct.f_bsize
        };
        assert_eq!(v.total, direct.f_blocks * unit);
        assert!(v.used <= v.total && v.available <= v.total);
        assert!(d.path().starts_with(&v.mount_point), "{v:?}");
        let id = mount_id(&std::fs::canonicalize(d.path()).unwrap()).unwrap();
        let t = table().unwrap();
        let m = t.iter().find(|m| m.id == id).unwrap();
        assert_eq!(v.fs_type.as_bytes(), m.fs_type);
        assert_eq!(v.device.as_bytes(), m.source);
        assert_eq!(v.local, is_local(&m.fs_type));
        assert!(v.important.is_none());

        let root = volume_of(Path::new("/")).unwrap();
        assert_eq!(root.mount_point, Path::new("/"));
        let missing = volume_of(&d.path().join("missing")).unwrap_err();
        assert_eq!(missing.errno, libc::ENOENT);
    }

    #[test]
    fn the_listing_measures_only_local_visible_mounts() {
        for v in volumes().unwrap() {
            assert!(v.local && v.device.starts_with("/dev/"), "{v:?}");
            let id = mount_id(&v.mount_point).unwrap();
            let t = table().unwrap();
            assert!(t.iter().any(|m| m.id == id), "{v:?}");
        }
        assert!(!is_local(b"nfs4") && !is_local(b"fuse.sshfs") && !is_local(b"overlay"));
        assert!(is_local(b"ext4") && is_local(b"btrfs"));
    }
}
