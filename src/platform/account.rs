//! The running account's home directory from the user database, never from
//! `HOME` or another environment override. Shared by the native removal
//! adapters, which verify the directory's identity themselves. On Linux the
//! lookup goes through NSS (the release links glibc dynamically); on macOS
//! through Open Directory. See the unsafe inventory in docs/architecture.md.
use std::ffi::CStr;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

/// `pw_dir` of `uid`, or `None` when the database has no usable record.
/// The caller treats `None` as an unverifiable account.
pub(crate) fn home(uid: u32) -> Option<PathBuf> {
    let mut record = std::mem::MaybeUninit::<libc::passwd>::uninit();
    let mut buf = vec![0u8; 65536];
    let mut result = std::ptr::null_mut();
    // SAFETY: record, result and buf are live writable storage until the lookup completes.
    let rc = unsafe {
        libc::getpwuid_r(
            uid,
            record.as_mut_ptr(),
            buf.as_mut_ptr().cast(),
            buf.len(),
            &mut result,
        )
    };
    if rc != 0 || result != record.as_mut_ptr() {
        return None;
    }
    // SAFETY: a successful lookup returned the address of the initialized record.
    let home = unsafe { (*result).pw_dir };
    if home.is_null() {
        return None;
    }
    // SAFETY: pw_dir points to the NUL-terminated account field in the live scratch buffer.
    let bytes = unsafe { CStr::from_ptr(home) }.to_bytes();
    Some(PathBuf::from(std::ffi::OsStr::from_bytes(bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Read-only lookups of the database. A host account without a record
    /// (some containers) only skips the first comparison.
    #[test]
    fn database_home_is_absolute_and_unknown_ids_have_none() {
        let uid = rustix::process::getuid().as_raw();
        match home(uid) {
            Some(path) => assert!(path.is_absolute(), "{}", path.display()),
            None => println!("skipping: uid {uid} has no user database record"),
        }
        // `(uid_t)-1` means "no change" to setreuid(2); never an account.
        assert_eq!(home(u32::MAX), None);
    }
}
