//! The public Core Foundation counterpart of Foundation's
//! `volumeAvailableCapacityForImportantUsageKey` (macOS 10.13+).

use super::volume_of;
use crate::platform::Volume;
use std::ffi::{c_long, c_ulong, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr;

type CFTypeRef = *const c_void;
// CFNumber.h: CFNumberType has CFIndex's signed long representation.
const SINT64: c_long = 4;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFURLVolumeAvailableCapacityForImportantUsageKey: CFTypeRef;
    fn CFURLCreateFromFileSystemRepresentation(
        allocator: CFTypeRef,
        path: *const u8,
        len: c_long,
        directory: u8,
    ) -> CFTypeRef;
    fn CFURLCopyResourcePropertyForKey(
        url: CFTypeRef,
        key: CFTypeRef,
        value: *mut c_void,
        error: *mut CFTypeRef,
    ) -> u8;
    fn CFGetTypeID(value: CFTypeRef) -> c_ulong;
    safe fn CFNumberGetTypeID() -> c_ulong;
    fn CFNumberGetValue(number: CFTypeRef, kind: c_long, out: *mut c_void) -> u8;
    fn CFRelease(value: CFTypeRef);
}

/// Query a fresh URL each time. Resource properties are cached on the URL.
fn read(mount: &Path) -> Option<u64> {
    // statfs names use the existing lossy text conversion. Never query
    // a possibly substituted path or resolve a relative name.
    if !mount.is_absolute() || mount.to_str()?.contains(['\0', '\u{fffd}']) {
        return None;
    }
    let path = mount.as_os_str().as_bytes();
    let len = c_long::try_from(path.len()).ok()?;
    // SAFETY: the default allocator is null and path is live for len bytes.
    let url =
        unsafe { CFURLCreateFromFileSystemRepresentation(ptr::null(), path.as_ptr(), len, 1) };
    if url.is_null() {
        return None;
    }
    // SAFETY: this exported string constant has process lifetime.
    let key = unsafe { kCFURLVolumeAvailableCapacityForImportantUsageKey };
    let mut value: CFTypeRef = ptr::null();
    // SAFETY: the URL and key are live, the out slot holds one CFTypeRef,
    // and the optional error output can be omitted.
    let ok = unsafe {
        CFURLCopyResourcePropertyForKey(url, key, (&raw mut value).cast(), ptr::null_mut())
    };
    // SAFETY: release the Create reference once. Copy owns its own result.
    unsafe { CFRelease(url) };
    if ok == 0 || value.is_null() {
        return None;
    }
    let mut bytes = 0_i64;
    // SAFETY: a successful, non-null Copy result is a live CF object.
    let kind = unsafe { CFGetTypeID(value) };
    let converted = kind == CFNumberGetTypeID()
        // SAFETY: the type check establishes CFNumber and SInt64 writes an i64.
        && unsafe { CFNumberGetValue(value, SINT64, (&raw mut bytes).cast()) } != 0;
    // SAFETY: release the Copy reference exactly once, even on conversion failure.
    unsafe { CFRelease(value) };
    converted
        .then_some(bytes)
        .and_then(|n| u64::try_from(n).ok())
}

/// Keep the estimate only while the mount still describes the observed volume.
pub fn important_capacity(volume: &Volume) -> Option<u64> {
    let bytes = read(&volume.mount_point)?;
    let current = volume_of(&volume.mount_point).ok()?;
    (current.mount_point == volume.mount_point
        && current.device == volume.device
        && current.fs_type == volume.fs_type
        && current.local == volume.local
        && current.read_only == volume.read_only
        && current.total == volume.total)
        .then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_directory_left_at_a_mount_path_cannot_supply_an_estimate() {
        // Exercise the public API on a disposable directory. Whatever the
        // containing filesystem returns, this path is no longer a mount.
        let dir = tempfile::tempdir().unwrap();
        let stale = Volume {
            mount_point: dir.path().to_owned(),
            device: "/dev/fixture".into(),
            fs_type: "apfs".into(),
            local: true,
            total: 1_000_000_000,
            ..Volume::default()
        };
        assert_eq!(important_capacity(&stale), None);
        for path in ["relative", "/Volumes/a\0b", "/Volumes/\u{fffd}"] {
            assert_eq!(read(Path::new(path)), None);
        }
    }

    #[test]
    fn the_containing_mount_answers_through_core_foundation() {
        // Metadata only: the mount holding a disposable directory. A
        // sandbox may answer with a numeric zero, which is still an answer;
        // the display bounds are applied later by `checked_important`.
        let dir = tempfile::tempdir().unwrap();
        let volume = volume_of(dir.path()).unwrap();
        let bytes = read(&volume.mount_point);
        // The estimate includes Free now. A wrong CFNumber type still
        // "succeeds" with a truncated value, so check the magnitude too,
        // allowing 1% of capacity for the reads happening at different times.
        let plausible =
            |n: u64| n == 0 || (n <= volume.total && n + volume.total / 100 >= volume.available);
        assert!(bytes.is_some_and(plausible), "{bytes:?} {volume:?}");
        if volume.local && !volume.read_only {
            let checked = important_capacity(&volume);
            assert!(checked.is_some_and(plausible), "{checked:?} {volume:?}");
        }
    }
}
