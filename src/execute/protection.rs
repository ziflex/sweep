//! Native path protections. A session chooses one policy together with the
//! backend that enforces it (`super::Native`). Preparation and every live
//! binding consult that same value. The tables are portable data, so both
//! are tested on any host. See docs/execution.md, *Hard protections*.
mod temporary;

pub(super) use temporary::Review;

use super::Error;
use crate::platform::user_temp::folders;
use crate::storage::DarwinTemp;
use std::path::Path;

/// The path rules of one native removal backend. Never inferred from the
/// host: only the session's [`super::Native`] binding selects it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Protection {
    /// macOS with its `/private` aliases.
    // Each variant is constructed only where its backend exists; both are
    // values on every host so that tests can compare the tables.
    #[cfg_attr(
        not(any(test, all(target_os = "macos", target_arch = "aarch64"))),
        allow(dead_code)
    )]
    Darwin,
    /// Linux, following the Filesystem Hierarchy Standard and the merged
    /// `/usr` layout.
    #[cfg_attr(not(any(test, target_os = "linux")), allow(dead_code))]
    Linux,
}

impl Protection {
    /// The sole exception to the static tables. Both review and the native
    /// adapter must supply independently checked evidence for this path.
    /// The return value records whether the request depends on that evidence.
    pub(crate) fn check_path(self, path: &Path, temp: Option<&DarwinTemp>) -> Result<bool, Error> {
        if !path.is_absolute() || path.file_name().is_none() {
            return Err(Error::Protected);
        }

        if self == Self::Darwin && path.starts_with(folders(path)) {
            return temp
                .filter(|t| temporary::contains(t, path))
                .map(|_| true)
                .ok_or(Error::UnverifiedTemp);
        }

        if self.protected(path) {
            return Err(Error::Protected);
        }

        Ok(false)
    }

    /// Whether removing `p` itself is refused. A subtree rule also covers
    /// every descendant; a container rule covers only the entry. Paths are
    /// compared by component, byte for byte, without case folding.
    pub(crate) fn protected(self, p: &Path) -> bool {
        match self {
            Protection::Darwin => darwin(p),
            Protection::Linux => linux(p),
        }
    }
}

// `/etc`, `/var` and `/tmp` are symbolic links to `/private/...` on macOS.
// Scanned content always appears below the resolved spelling, so the links
// themselves are containers and the targets are subtrees.
fn darwin(p: &Path) -> bool {
    [
        "/",
        "/Users",
        "/Volumes",
        "/Library",
        "/Applications",
        "/opt",
        "/private",
        "/private/tmp",
        "/usr/local",
        "/etc",
        "/var",
        "/tmp",
    ]
    .iter()
    .any(|x| p == Path::new(x))
        || [
            "/System",
            "/bin",
            "/sbin",
            "/dev",
            "/private/etc",
            "/private/var",
            // Unresolved spelling. Only the verified /private path can
            // use the account exception.
            "/var/folders",
        ]
        .iter()
        .any(|x| p.starts_with(x))
        || (p.starts_with("/usr") && !p.starts_with("/usr/local"))
}

/// Subtrees whose entries and descendants are never removed. Both the
/// merged-`/usr` link spellings (`/bin`, `/lib*`, `/sbin`) and their
/// targets below `/usr` are covered, as are `/var/run` and `/var/lock`
/// below `/var`. Package stores (`/nix`, `/gnu`, `/snap`) belong to their
/// managers.
const LINUX_SUBTREES: &[&str] = &[
    "/bin",
    "/boot",
    "/dev",
    "/efi",
    "/etc",
    "/gnu",
    "/lib",
    "/lib32",
    "/lib64",
    "/libx32",
    "/lost+found",
    "/nix",
    "/proc",
    "/root",
    "/run",
    "/sbin",
    "/snap",
    "/sys",
];

/// Containers that are protected themselves while ordinary entries inside
/// them remain eligible, subject to the other rules and to permissions.
const LINUX_CONTAINERS: &[&str] = &[
    "/",
    "/home",
    "/media",
    "/mnt",
    "/opt",
    "/srv",
    "/tmp",
    "/usr/local",
    "/var/tmp",
];

// `/usr` and `/var` are subtrees with one eligible branch each, matching
// the macOS `/usr/local` exception. `/var/tmp` is the persistent temporary
// directory, a default Linux target, and behaves like `/tmp`.
fn linux(p: &Path) -> bool {
    LINUX_CONTAINERS.iter().any(|x| p == Path::new(x))
        || LINUX_SUBTREES.iter().any(|x| p.starts_with(x))
        || (p.starts_with("/usr") && !p.starts_with("/usr/local"))
        || (p.starts_with("/var") && !p.starts_with("/var/tmp"))
}
