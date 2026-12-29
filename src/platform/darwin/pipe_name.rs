//! Identify a requested hard link of a FIFO without opening the pipe.
//! APFS can report another link via realpath and named ATTR_CMN_NAME.
//! Only root grouping uses a spelling comparison. Removal always requires
//! the exact bytes of the reviewed name in its verified parent.

use super::{
    FileId, FsError, Meta, PipeEvidence, SysOp, errno_of, fstatat_name, meta_from_stat,
    verified_directory,
};
use rustix::fs::{self, Dir};
use std::ffi::{c_long, c_ulong, c_void};
use std::ptr;

pub(super) fn stored(
    directory: &std::path::Path,
    expected: FileId,
    requested: &[u8],
    meta: &Meta,
    pipe: &mut PipeEvidence,
) -> Result<Vec<u8>, FsError> {
    let (fd, before) = verified_directory(directory, expected)?;
    let read_error = |e| FsError::os(SysOp::Readdir, errno_of(e));
    let mut dir = Dir::new(fd).map_err(read_error)?;
    let mut candidate = None;
    let mut ambiguous = false;

    while let Some(item) = dir.read() {
        let entry = item.map_err(read_error)?;
        let name = entry.file_name().to_bytes();

        if entry.ino() != meta.ino {
            continue;
        }

        if name == requested {
            candidate = Some(name.to_vec());
            ambiguous = false;
            break;
        }

        match equivalent(requested, name) {
            Some(true) if candidate.is_none() => candidate = Some(name.to_vec()),
            Some(false) => {}
            // A later exact spelling still takes precedence.
            Some(true) | None => ambiguous = true,
        }
    }

    let name = candidate
        .filter(|_| !ambiguous)
        .ok_or_else(FsError::identity_changed)?;
    let fd = dir.fd().map_err(read_error)?;
    let (again, evidence) = fstatat_name(fd, &name)?;
    let after = fs::fstat(fd).map_err(|e| FsError::os(SysOp::Fstat, errno_of(e)))?;

    if !before.agrees_except_atime(&meta_from_stat(&after)) {
        return Err(FsError::identity_changed());
    }

    *pipe = pipe.reconcile(meta, evidence, &again);
    Ok(name)
}

// The original no-follow lookup already resolved the requested bytes.
// Among the same-inode entries, consider only case and canonical Unicode
// variants. Never infer a name from an inode alone or strip diacritics.
fn equivalent(a: &[u8], b: &[u8]) -> Option<bool> {
    if a.is_ascii() && b.is_ascii() {
        return Some(a.eq_ignore_ascii_case(b));
    }

    let a = Name::new(a)?;
    let b = Name::new(b)?;
    // CFString.h: kCFCompareCaseInsensitive | kCFCompareNonliteral.
    const OPTIONS: c_ulong = 1 | 16;
    // SAFETY: both non-null CFStrings remain owned for this synchronous call.
    Some(unsafe { CFStringCompare(a.0, b.0, OPTIONS) } == 0)
}

struct Name(*const c_void);

impl Name {
    fn new(bytes: &[u8]) -> Option<Self> {
        let len = c_long::try_from(bytes.len()).ok()?;
        const UTF8: u32 = 0x0800_0100;
        // SAFETY: null chooses the default allocator. The byte slice is
        // live for len bytes and this Create routine copies its input.
        let name = unsafe { CFStringCreateWithBytes(ptr::null(), bytes.as_ptr(), len, UTF8, 0) };

        if name.is_null() {
            None
        } else {
            Some(Self(name))
        }
    }
}

impl Drop for Name {
    fn drop(&mut self) {
        // SAFETY: Name uniquely owns one non-null Create reference.
        unsafe { CFRelease(self.0) };
    }
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringCreateWithBytes(
        allocator: *const c_void,
        bytes: *const u8,
        len: c_long,
        encoding: u32,
        external: u8,
    ) -> *const c_void;
    fn CFStringCompare(a: *const c_void, b: *const c_void, options: c_ulong) -> c_long;
    fn CFRelease(value: *const c_void);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spellings_preserve_accents_and_reject_invalid_bytes() {
        let stored = "caf\u{e9}".as_bytes();
        assert_eq!(equivalent(stored, "CAFE\u{301}".as_bytes()), Some(true));
        assert_eq!(equivalent(stored, b"cafe"), Some(false));
        assert_eq!(equivalent(stored, b"caf\xff"), None);
    }
}
