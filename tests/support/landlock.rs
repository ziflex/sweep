//! Test-only Landlock confinement for the Linux removal fixtures
//! (docs/execution.md, *Linux confined fixtures*). Never product code.
//!
//! [`confine`] restricts the calling thread, and every thread or process it
//! creates afterwards, to filesystem writes below the granted directories
//! (and to the granted device files). Reads and execution stay open. It
//! handles every write right the running kernel reports: creating,
//! removing, renaming and linking names (`REFER`), writing and truncating
//! files, and device ioctls. It requires Landlock ABI 3 (Linux 6.2), the
//! first in which truncation is a right; with ABI 6 it also keeps signals
//! inside the domain. It sets `no_new_privs`, which Landlock requires of an
//! unprivileged thread.
//!
//! The library includes this file under `platform` for its confined
//! fixtures, and `tests/linux_sweep_pty.rs` for the release smoke.

#![allow(dead_code)]
// The denial proofs attempt writes on purpose; only the kernel decides.
#![allow(clippy::disallowed_methods)]

use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

const CREATE_RULESET_VERSION: u32 = 1;
const RULE_PATH_BENEATH: libc::c_int = 1;

const WRITE_FILE: u64 = 1 << 1;
const REMOVE_DIR: u64 = 1 << 4;
const REMOVE_FILE: u64 = 1 << 5;
const MAKE_CHAR: u64 = 1 << 6;
const MAKE_DIR: u64 = 1 << 7;
const MAKE_REG: u64 = 1 << 8;
const MAKE_SOCK: u64 = 1 << 9;
const MAKE_FIFO: u64 = 1 << 10;
const MAKE_BLOCK: u64 = 1 << 11;
const MAKE_SYM: u64 = 1 << 12;
/// ABI 2.
const REFER: u64 = 1 << 13;
/// ABI 3.
const TRUNCATE: u64 = 1 << 14;
/// ABI 5.
const IOCTL_DEV: u64 = 1 << 15;
/// ABI 6.
const SCOPE_SIGNAL: u64 = 1 << 1;

/// Rights that apply to a file rather than a directory.
const FILE_RIGHTS: u64 = WRITE_FILE | TRUNCATE | IOCTL_DEV;

#[repr(C)]
struct RulesetAttr {
    handled_access_fs: u64,
    handled_access_net: u64,
    scoped: u64,
}

#[repr(C, packed)]
struct PathBeneathAttr {
    allowed_access: u64,
    parent_fd: i32,
}

/// The Landlock ABI version of the running kernel, or why there is none.
pub fn abi() -> Result<u32, String> {
    // SAFETY: the version query takes no attribute and returns an integer.
    let v = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<RulesetAttr>(),
            0usize,
            CREATE_RULESET_VERSION,
        )
    };
    if v < 0 {
        return Err(format!(
            "Landlock unavailable: {}",
            std::io::Error::last_os_error()
        ));
    }
    u32::try_from(v).map_err(|_| "Landlock reported an invalid ABI".to_owned())
}

/// The write rights the kernel with Landlock ABI `abi` can enforce.
pub fn write_rights(abi: u32) -> u64 {
    let mut rights = WRITE_FILE
        | REMOVE_DIR
        | REMOVE_FILE
        | MAKE_CHAR
        | MAKE_DIR
        | MAKE_REG
        | MAKE_SOCK
        | MAKE_FIFO
        | MAKE_BLOCK
        | MAKE_SYM;
    if abi >= 2 {
        rights |= REFER;
    }
    if abi >= 3 {
        rights |= TRUNCATE;
    }
    if abi >= 5 {
        rights |= IOCTL_DEV;
    }
    rights
}

fn last_error(what: &str) -> String {
    format!("{what}: {}", std::io::Error::last_os_error())
}

fn add_rule(ruleset: &OwnedFd, path: &Path, allowed: u64) -> Result<(), String> {
    let target = std::fs::File::options()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_CLOEXEC)
        .open(path)
        .map_err(|e| format!("open {}: {e}", path.display()))?;
    let attr = PathBeneathAttr {
        allowed_access: allowed,
        parent_fd: target.as_raw_fd(),
    };
    // SAFETY: the attribute is a live, packed path_beneath record whose
    // descriptor stays open for the call; the ruleset is a live descriptor.
    let rc = unsafe {
        libc::syscall(
            libc::SYS_landlock_add_rule,
            ruleset.as_raw_fd(),
            RULE_PATH_BENEATH,
            &attr as *const PathBeneathAttr,
            0u32,
        )
    };
    if rc != 0 {
        return Err(last_error("landlock_add_rule"));
    }
    Ok(())
}

/// Restricts the calling thread (and what it creates later) to writing
/// below `directories` and to the device files `devices`. Fails, without
/// restricting anything, when the kernel's ABI is older than 3.
pub fn confine(directories: &[&Path], devices: &[&Path]) -> Result<u32, String> {
    let abi = abi()?;
    if abi < 3 {
        return Err(format!(
            "Landlock ABI {abi} lacks the truncation right (needs 3)"
        ));
    }
    let handled = write_rights(abi);
    let attr = RulesetAttr {
        handled_access_fs: handled,
        handled_access_net: 0,
        scoped: if abi >= 6 { SCOPE_SIGNAL } else { 0 },
    };
    // Older kernels accept the larger record only when its unknown tail is
    // zero; the scope field is set only where it is known.
    let size = if abi >= 6 {
        std::mem::size_of::<RulesetAttr>()
    } else if abi >= 4 {
        16
    } else {
        8
    };
    // SAFETY: the attribute is a live record of at least `size` bytes.
    let fd = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            &attr as *const RulesetAttr,
            size,
            0u32,
        )
    };
    if fd < 0 {
        return Err(last_error("landlock_create_ruleset"));
    }
    let raw = libc::c_int::try_from(fd).map_err(|_| "invalid ruleset descriptor".to_owned())?;
    // SAFETY: the kernel returned a new descriptor that nothing else owns.
    let ruleset = unsafe { OwnedFd::from_raw_fd(raw) };
    for dir in directories {
        add_rule(&ruleset, dir, handled)?;
    }
    for dev in devices {
        add_rule(&ruleset, dev, handled & FILE_RIGHTS)?;
    }
    // SAFETY: PR_SET_NO_NEW_PRIVS takes integer arguments only.
    if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0 {
        return Err(last_error("prctl(PR_SET_NO_NEW_PRIVS)"));
    }
    // SAFETY: the ruleset is a live descriptor; no flags.
    if unsafe { libc::syscall(libc::SYS_landlock_restrict_self, ruleset.as_raw_fd(), 0u32) } != 0 {
        return Err(last_error("landlock_restrict_self"));
    }
    Ok(abi)
}

/// Proves, from inside a confined thread, that writes outside the grant are
/// denied before any effectful test runs: creating a file and a directory
/// in `outside_dir`, opening `sentinel` for writing and removing it. Then
/// proves a create inside `inside` succeeds.
pub fn prove(outside_dir: &Path, sentinel: &Path, inside: &Path) -> Result<(), String> {
    use std::io::ErrorKind::PermissionDenied;
    let denied = |what: &str, r: std::io::Result<()>| match r {
        Err(e) if e.kind() == PermissionDenied => Ok(()),
        other => Err(format!("{what} outside the grant: {other:?}")),
    };
    denied(
        "file creation",
        std::fs::File::options()
            .write(true)
            .create_new(true)
            .open(outside_dir.join("escaped"))
            .map(drop),
    )?;
    let dir = std::fs::create_dir(outside_dir.join("escaped-dir"));
    denied("directory creation", dir)?;
    denied(
        "write open",
        std::fs::File::options()
            .write(true)
            .open(sentinel)
            .map(drop),
    )?;
    let removed = std::fs::remove_file(sentinel);
    denied("removal", removed)?;
    let probe = inside.join(".landlock-probe");
    std::fs::File::options()
        .write(true)
        .create_new(true)
        .open(&probe)
        .map_err(|e| format!("create inside the grant: {e}"))?;
    std::fs::remove_file(&probe).map_err(|e| format!("remove inside the grant: {e}"))?;
    Ok(())
}
