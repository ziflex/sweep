//! The boundary between sweep's portable code and the operating system.
//!
//! This module holds only types, traits and a portable error classifier. The
//! macOS implementation lives in `darwin`, the Linux implementation in
//! `linux`; an in-memory implementation with fault injection lives in
//! [`crate::testkit`]. The [`Provider`] trait is
//! deliberately read-only: it has no method that can create, modify or delete
//! anything, and [`Provider::open_dir`] can only open directories, so reading
//! the contents of a regular file is impossible through it.

#[cfg(any(all(target_os = "macos", target_arch = "aarch64"), target_os = "linux"))]
pub(crate) mod account;
pub mod attrbuf;
// Test-only Landlock confinement of the Linux removal fixtures; its own
// `unsafe` is documented there (docs/architecture.md, *Unsafe inventory*).
#[cfg(target_os = "macos")]
pub mod darwin;
#[cfg(all(test, target_os = "linux"))]
#[path = "../../tests/support/landlock.rs"]
pub(crate) mod landlock;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(unix)]
pub mod localtime;
pub mod mountinfo;
pub mod procfs;
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(crate) mod signals;
pub(crate) mod user_temp;

use std::fmt;
use std::path::{Path, PathBuf};

/// The type of a filesystem entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
#[repr(u8)]
pub enum Kind {
    /// Type could not be determined (metadata unreadable and no `d_type`).
    #[default]
    Unknown = 0,
    /// Regular file.
    File = 1,
    /// Directory.
    Dir = 2,
    /// Symbolic link (never followed).
    Symlink = 3,
    /// Socket, FIFO, device, whiteout, ...
    Other = 4,
}

impl Kind {
    /// JSON / text name.
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::File => "file",
            Kind::Dir => "dir",
            Kind::Symlink => "symlink",
            Kind::Other => "other",
            Kind::Unknown => "unknown",
        }
    }

    pub(crate) fn from_u8(v: u8) -> Kind {
        match v {
            1 => Kind::File,
            2 => Kind::Dir,
            3 => Kind::Symlink,
            4 => Kind::Other,
            _ => Kind::Unknown,
        }
    }
}

/// Identity of a file independent of its path: `(st_dev, st_ino)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct FileId {
    /// Filesystem (device) identity.
    pub dev: u64,
    /// File identity within `dev`.
    pub ino: u64,
}

/// Metadata of one entry, as reported by the filesystem without following a
/// final symbolic link. Timestamps are Unix nanoseconds. Zero alone cannot
/// distinguish an unavailable creation time from the Unix epoch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Meta {
    pub kind: Kind,
    /// Permission bits (`st_mode & 0o7777`).
    pub mode: u16,
    /// The provider omitted the permission bits. A reported `0000` is valid.
    pub mode_missing: bool,
    pub dev: u64,
    pub ino: u64,
    /// Link count. Meaningful for non-directories only: for directories the
    /// `fstatat` backend reports `st_nlink` (on APFS, 2 + number of entries)
    /// and the bulk backend `ATTR_DIR_LINKCOUNT` (true hard links, 1). No
    /// accounting decision uses it; unique attribution is identity-based.
    pub nlink: u32,
    /// Apparent size (`st_size`).
    pub size: u64,
    /// Filesystem-reported allocation (`st_blocks * 512`).
    pub allocated: u64,
    pub mtime: i64,
    pub atime: i64,
    pub ctime: i64,
    pub btime: i64,
    /// The provider explicitly observed a file or directory's epoch creation
    /// time together with identity, mode, modification and change times
    /// and the applicable file attributes or directory mount status.
    /// Never infer this from a zero-valued stat field. On macOS the
    /// evidence is the returned attribute set of `getattrlist`; on Linux
    /// it is `STATX_BTIME` in the mask `statx` returned.
    pub epoch_birth: bool,
    /// The entry is a mount point of another filesystem. Set by providers
    /// that can tell: the Darwin backends for directories, the Linux
    /// provider for any kind (a bind-mounted file is a mount point too).
    /// The scanner also compares devices.
    pub mount_point: bool,
}

impl Meta {
    /// A metadata observation can itself update access time.
    pub(crate) fn agrees_except_atime(&self, other: &Meta) -> bool {
        Meta {
            atime: other.atime,
            ..*self
        } == *other
    }

    /// `(dev, ino)` of the entry.
    pub fn id(&self) -> FileId {
        FileId {
            dev: self.dev,
            ino: self.ino,
        }
    }
}

/// Coarse classification of filesystem errors. The string forms are part of
/// the JSON contract (`issues[].class`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum ErrClass {
    /// Anything else (EIO, ENAMETOOLONG, ...).
    Other = 0,
    /// EACCES: classic permission denied.
    Permission = 1,
    /// EPERM can reflect sandbox, privacy or other restrictions.
    /// The errno alone does not establish the cause.
    Privacy = 2,
    /// ENOENT / ENOTDIR on a path that existed when discovered.
    Vanished = 3,
    /// The entry changed between discovery and use: a directory was replaced
    /// (different identity), or a symbolic link appeared in its path.
    Changed = 4,
    /// A requested root is a symbolic link; it was recorded, not followed.
    SymlinkNotFollowed = 5,
    /// The directory is an automount point that is not mounted, or lies on
    /// an automount filesystem (autofs). Opening it could mount a
    /// filesystem, possibly over the network, so it was not entered.
    AutomountNotTriggered = 6,
}

impl ErrClass {
    /// JSON name.
    pub fn as_str(self) -> &'static str {
        match self {
            ErrClass::Other => "error",
            ErrClass::Permission => "permission_denied",
            ErrClass::Privacy => "operation_not_permitted",
            ErrClass::Vanished => "vanished",
            ErrClass::Changed => "changed",
            ErrClass::SymlinkNotFollowed => "symlink_not_followed",
            ErrClass::AutomountNotTriggered => "automount_not_triggered",
        }
    }

    /// Classifies an `errno` value.
    pub fn from_errno(errno: i32) -> ErrClass {
        match errno {
            libc::EACCES => ErrClass::Permission,
            libc::EPERM => ErrClass::Privacy,
            libc::ENOENT | libc::ENOTDIR => ErrClass::Vanished,
            _ => ErrClass::Other,
        }
    }
}

/// The system operation that failed. Rendered as the prefix of issue messages
/// (`"open: operation not permitted"`), matching the Go prototype's text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum SysOp {
    Lstat = 0,
    Open = 1,
    Readdir = 2,
    Fstat = 3,
    Realpath = 4,
    Getattrlistbulk = 5,
    /// Not a system call: identity verification after `open`.
    Verify = 6,
    Internal = 7,
    /// Not a system call: directory identity deduplication by the scanner.
    Identity = 8,
}

impl SysOp {
    pub fn as_str(self) -> &'static str {
        match self {
            SysOp::Lstat => "lstat",
            SysOp::Open => "open",
            SysOp::Readdir => "readdir",
            SysOp::Fstat => "fstat",
            SysOp::Realpath => "realpath",
            SysOp::Getattrlistbulk => "getattrlistbulk",
            SysOp::Verify => "verify",
            SysOp::Internal => "internal",
            SysOp::Identity => "identity",
        }
    }
}

/// A failed filesystem operation. Compact (8 bytes) so that it can be stored
/// per entry without allocation; the human-readable text is derived on demand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FsError {
    pub sys: SysOp,
    pub class: ErrClass,
    /// OS error number, or 0 when the failure is not an OS error (identity
    /// mismatch, an unreliable mount table, internal error).
    pub errno: i32,
}

impl FsError {
    /// An OS error from `sys`, classified by errno.
    pub fn os(sys: SysOp, errno: i32) -> FsError {
        FsError {
            sys,
            class: ErrClass::from_errno(errno),
            errno,
        }
    }

    /// The directory opened is not the one discovered.
    pub fn identity_changed() -> FsError {
        FsError {
            sys: SysOp::Verify,
            class: ErrClass::Changed,
            errno: 0,
        }
    }

    /// The mount table could not be read reliably: it is not the kernel's,
    /// or it does not parse (`platform::mountinfo`). Only `sweep disk`'s
    /// readings fail this way; never an errno, which a filesystem can return
    /// for other reasons (ext4 and XFS report checksum errors as `EBADMSG`).
    pub fn mount_table() -> FsError {
        FsError {
            sys: SysOp::Verify,
            class: ErrClass::Other,
            errno: 0,
        }
    }

    /// The directory was not opened because opening it could trigger an
    /// automount.
    pub fn automount_not_triggered() -> FsError {
        FsError {
            sys: SysOp::Open,
            class: ErrClass::AutomountNotTriggered,
            errno: 0,
        }
    }

    /// From a `std::io::Error` (falls back to class `error`).
    pub fn from_io(sys: SysOp, e: &std::io::Error) -> FsError {
        match e.raw_os_error() {
            Some(n) => FsError::os(sys, n),
            None => FsError {
                sys,
                class: ErrClass::Other,
                errno: 0,
            },
        }
    }

    /// `"<op>: <reason>"`, e.g. `"open: operation not permitted"`.
    pub fn message(&self) -> String {
        format!("{}: {}", self.sys.as_str(), self.reason())
    }

    /// The reason without the operation prefix.
    pub fn reason(&self) -> String {
        if self.errno != 0 {
            return strerror(self.errno);
        }
        match (self.sys, self.class) {
            (SysOp::Identity, _) => {
                "directory already scanned at another path (renamed or aliased during the scan)"
                    .to_string()
            }
            (_, ErrClass::Changed) => "directory changed between discovery and reading".to_string(),
            (_, ErrClass::SymlinkNotFollowed) => {
                "symbolic link not followed (scan its target explicitly)".to_string()
            }
            (SysOp::Verify, ErrClass::Other) => {
                "the mount table could not be read reliably".to_string()
            }
            (_, ErrClass::AutomountNotTriggered) => {
                "automount point not entered (sweep never triggers a mount; mount it, then scan its path)"
                    .to_string()
            }
            _ => "internal error".to_string(),
        }
    }
}

impl fmt::Display for FsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for FsError {}

/// Wording of the errors sweep reports, fixed by sweep rather than taken from
/// the host's `strerror`: the Go prototype's darwin texts, which are part of
/// the documented output (`issues[].message`). Keyed by the `libc` constant,
/// so each platform maps its own numbers to the same words.
const ERRNO_TEXT: &[(i32, &str)] = &[
    (libc::EPERM, "operation not permitted"),
    (libc::ENOENT, "no such file or directory"),
    (libc::EINTR, "interrupted system call"),
    (libc::EIO, "input/output error"),
    (libc::ENXIO, "device not configured"),
    (libc::EBADF, "bad file descriptor"),
    (libc::EDEADLK, "resource deadlock avoided"),
    (libc::ENOMEM, "cannot allocate memory"),
    (libc::EACCES, "permission denied"),
    (libc::EBUSY, "resource busy"),
    (libc::ENOTDIR, "not a directory"),
    (libc::EISDIR, "is a directory"),
    (libc::EINVAL, "invalid argument"),
    (libc::EAGAIN, "resource temporarily unavailable"),
    (libc::ENOTSUP, "operation not supported"),
    (libc::ETIMEDOUT, "operation timed out"),
    (libc::ELOOP, "too many levels of symbolic links"),
    (libc::ENAMETOOLONG, "file name too long"),
    (libc::ESTALE, "stale NFS file handle"),
    (libc::EOVERFLOW, "value too large to be stored in data type"),
];

/// Lower-case error text without Rust's `" (os error N)"` suffix, the same
/// wording Go uses (`"no such file or directory"`). Errors sweep reports
/// come from a fixed table; anything else falls back to the host's text.
pub fn strerror(errno: i32) -> String {
    if let Some((_, t)) = ERRNO_TEXT.iter().find(|(n, _)| *n == errno) {
        return (*t).to_owned();
    }
    let s = std::io::Error::from_raw_os_error(errno).to_string();
    // Cut at the *first* marker: some environments (Miri) already include it
    // in the base message.
    let s = match s.find(" (os error ") {
        Some(i) => &s[..i],
        None => &s[..],
    };
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    if let Some(c) = chars.next() {
        out.extend(c.to_lowercase());
    }
    out.push_str(chars.as_str());
    out
}

/// A requested root after resolution.
#[derive(Debug, Clone)]
pub struct Resolved {
    /// Absolute path whose *parent* has symbolic links resolved. The final
    /// component is kept as named and never followed.
    pub path: PathBuf,
    /// `lstat` of `path`.
    pub meta: Meta,
    /// Identity of the directory that contains the entry (`None` for `/`,
    /// or when the parent could not be examined).
    pub parent: Option<FileId>,
    /// The final component as stored in the parent directory (canonical
    /// case and Unicode normalisation) when the provider can establish it
    /// for a non-directory; otherwise the final component as requested.
    /// Together with [`Resolved::parent`] it identifies the namespace entry
    /// of a non-directory: distinct hard links differ here, alias spellings
    /// of one entry do not.
    pub name: Option<Vec<u8>>,
}

/// Private refinement of Kind::Other from no-follow metadata. Only a
/// verified FIFO can be removed. A verified socket must stay in place.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(crate) enum SpecialEvidence {
    #[default]
    None,
    Fifo,
    Socket,
    /// Missing comparison fields or incompatible observations.
    Unverified,
}

impl SpecialEvidence {
    pub(crate) fn identified(self) -> bool {
        matches!(self, Self::Fifo | Self::Socket)
    }

    /// Reconcile two complete no-follow observations of the same name.
    /// Access time does not participate in manual removal. Missing or
    /// contrary evidence can withhold eligibility, never grant it.
    pub(crate) fn reconcile(self, meta: &Meta, other: Self, observed: &Meta) -> Self {
        if self == Self::None && other == Self::None {
            return Self::None;
        }

        if self == other && meta.agrees_except_atime(observed) {
            self
        } else {
            Self::Unverified
        }
    }
}

/// Scanner-only companion to the public root metadata. Providers without
/// precise type evidence keep the conservative default.
#[doc(hidden)]
#[derive(Debug, Default)]
pub struct RootEvidence {
    pub(crate) parent_mount: Option<u64>,
    pub(crate) special: SpecialEvidence,
    /// Contrary identities survive even when the root lookup ultimately
    /// fails. They can only withhold eligibility from surviving peers.
    pub(crate) displaced: Vec<(FileId, i64)>,
}

/// One directory entry. `name` indexes [`Listing::names`].
#[derive(Debug, Clone, Copy)]
pub struct RawEntry {
    name_off: u32,
    name_len: u32,
    pub(crate) special: SpecialEvidence,
    /// Metadata; when `error` is set only `meta.kind` (from `d_type`) is valid.
    pub meta: Meta,
    pub error: Option<FsError>,
}

/// Entries of one directory with all names in a single buffer (one allocation
/// per directory instead of one per entry).
#[derive(Debug, Default, Clone)]
pub struct Listing {
    names: Vec<u8>,
    entries: Vec<RawEntry>,
    special_hint: bool,
    /// As for roots, a discarded observation can still contradict a peer.
    pub(crate) displaced: Vec<(FileId, i64)>,
}

impl Listing {
    /// Appends an entry.
    pub fn push(&mut self, name: &[u8], meta: Meta, error: Option<FsError>) {
        self.push_observed(name, meta, error, SpecialEvidence::None);
    }

    pub(crate) fn push_observed(
        &mut self,
        name: &[u8],
        meta: Meta,
        error: Option<FsError>,
        special: SpecialEvidence,
    ) {
        // Names are bounded by NAME_MAX (255 bytes on APFS, 1023 UTF-8 bytes
        // at most anywhere); a listing would need 4 GiB of names to overflow.
        let name_off = u32::try_from(self.names.len()).unwrap_or(u32::MAX);
        let name_len = u32::try_from(name.len()).unwrap_or(u32::MAX);
        self.names.extend_from_slice(name);
        self.special_hint |= special != SpecialEvidence::None;
        self.entries.push(RawEntry {
            name_off,
            name_len,
            special,
            meta,
            error,
        });
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Removes every entry, keeping the allocations.
    pub fn clear(&mut self) {
        self.names.clear();
        self.entries.clear();
        self.displaced.clear();
        self.special_hint = false;
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entries(&self) -> &[RawEntry] {
        &self.entries
    }

    /// Name bytes of `e` (which must come from this listing).
    pub fn name(&self, e: &RawEntry) -> &[u8] {
        let start = e.name_off as usize;
        &self.names[start..start + e.name_len as usize]
    }

    /// Sorts entries by name, bytewise.
    pub fn sort_by_name(&mut self) {
        let names = &self.names;

        let name = |e: &RawEntry| {
            let start = e.name_off as usize;
            &names[start..start + e.name_len as usize]
        };

        self.entries.sort_unstable_by(|a, b| name(a).cmp(name(b)));

        if self.special_hint {
            // Directory mutation can repeat a name in different batches.
            // Preserve the public rows, but withhold ambiguous evidence.
            for group in self.entries.chunk_by_mut(|a, b| name(a) == name(b)) {
                if group.len() > 1 && group.iter().any(|e| e.special != SpecialEvidence::None) {
                    for e in group {
                        e.special = SpecialEvidence::Unverified;
                    }
                }
            }
        }
    }

    /// Compare with a requested root after sorting, before applying excludes.
    pub(crate) fn reconcile_root(
        &mut self,
        name: &[u8],
        root: &Meta,
        special: SpecialEvidence,
        complete: bool,
    ) -> SpecialEvidence {
        let first = self.entries.partition_point(|e| self.name(e) < name);
        let count = self.entries[first..]
            .iter()
            .take_while(|e| self.name(e) == name)
            .count();
        let rows = &mut self.entries[first..first + count];

        match rows {
            // Absence from a complete listing contradicts the earlier
            // lookup. An unread part of a directory proves no such thing.
            [] if complete && special.identified() => SpecialEvidence::Unverified,
            [] => special,
            [entry] => {
                entry.special = special.reconcile(root, entry.special, &entry.meta);
                entry.special
            }
            // Multiple generic rows can also contradict a requested type.
            _ if special != SpecialEvidence::None
                || rows.iter().any(|r| r.special != SpecialEvidence::None) =>
            {
                for row in rows {
                    row.special = SpecialEvidence::Unverified;
                }

                SpecialEvidence::Unverified
            }
            _ => SpecialEvidence::None,
        }
    }

    /// Bytes held (for memory accounting).
    pub fn heap_bytes(&self) -> usize {
        self.names.capacity()
            + self.entries.capacity() * std::mem::size_of::<RawEntry>()
            + self.displaced.capacity() * std::mem::size_of::<(FileId, i64)>()
    }
}

/// Read-only access to a filesystem for the scanner.
///
/// Implementations must be usable from many threads at once, must not keep
/// any descriptor open beyond the lifetime of a [`Provider::Dir`] value, and
/// must never modify the filesystem.
pub trait Provider: Send + Sync + 'static {
    /// An open directory. Dropping it releases the underlying descriptor.
    type Dir: DirReader;

    /// Whether the scanner polls briefly for the next listing before it
    /// blocks. Worth it where blocking and waking a thread costs more than
    /// reading a small directory. Set it from measurements only (see
    /// docs/performance.md, *Listing hand-over*).
    const POLL_LISTINGS: bool = false;

    /// Resolves a requested root: makes it absolute, resolves symbolic links
    /// in every component **except the last**, and `lstat`s the result.
    fn resolve_root(&self, path: &Path) -> Result<Resolved, FsError>;

    /// Also retain the enclosing mount when resolution observed it.
    fn resolve_root_with_mount(&self, path: &Path) -> Result<(Resolved, Option<u64>), FsError> {
        self.resolve_root(path).map(|root| (root, None))
    }

    /// Preserve evidence from the same no-follow lookup. Default providers
    /// cannot identify a named pipe or socket from Kind::Other. A provider
    /// that reads a directory for a scan-only check must poll `stale`.
    #[doc(hidden)]
    fn resolve_root_for_scan(
        &self,
        path: &Path,
        _stale: &dyn Fn() -> bool,
        evidence: &mut RootEvidence,
    ) -> Result<Resolved, FsError> {
        let (root, parent_mount) = self.resolve_root_with_mount(path)?;
        evidence.parent_mount = parent_mount;
        Ok(root)
    }

    /// `lstat` without following a final symbolic link.
    fn lstat(&self, path: &Path) -> Result<Meta, FsError>;

    /// Like `lstat`, retaining the mount of a requested root's parent
    /// when the same observation supplies it.
    fn lstat_with_mount(&self, path: &Path) -> Result<(Meta, Option<u64>), FsError> {
        self.lstat(path).map(|meta| (meta, None))
    }

    /// Opens the directory at `path` (which must contain no symbolic link in
    /// any component) and verifies that it is the directory identified by
    /// `expect`. Returns [`ErrClass::Changed`] when it is not.
    fn open_dir(&self, path: &Path, expect: FileId) -> Result<Self::Dir, FsError>;
}

/// A shared provider is a provider (lets callers keep a handle, e.g. tests
/// that mutate an in-memory filesystem while an engine scans it).
impl<P: Provider> Provider for std::sync::Arc<P> {
    type Dir = P::Dir;

    const POLL_LISTINGS: bool = P::POLL_LISTINGS;

    fn resolve_root(&self, path: &Path) -> Result<Resolved, FsError> {
        (**self).resolve_root(path)
    }

    fn resolve_root_with_mount(&self, path: &Path) -> Result<(Resolved, Option<u64>), FsError> {
        (**self).resolve_root_with_mount(path)
    }

    fn resolve_root_for_scan(
        &self,
        path: &Path,
        stale: &dyn Fn() -> bool,
        evidence: &mut RootEvidence,
    ) -> Result<Resolved, FsError> {
        (**self).resolve_root_for_scan(path, stale, evidence)
    }

    fn lstat(&self, path: &Path) -> Result<Meta, FsError> {
        (**self).lstat(path)
    }

    fn lstat_with_mount(&self, path: &Path) -> Result<(Meta, Option<u64>), FsError> {
        (**self).lstat_with_mount(path)
    }

    fn open_dir(&self, path: &Path, expect: FileId) -> Result<Self::Dir, FsError> {
        (**self).open_dir(path, expect)
    }
}

/// Reads entries of an open directory.
pub trait DirReader: Send {
    /// Mount of this opened directory, when verified by the provider.
    fn mount_id(&self) -> Option<u64> {
        None
    }

    /// Appends up to `max` entries (excluding `.` and `..`) to `out`, with
    /// their metadata. Returns `Ok(true)` if more entries may follow. On a
    /// mid-listing failure the entries read so far stay in `out`.
    fn read_batch(&mut self, out: &mut Listing, max: usize) -> Result<bool, FsError>;
}

/// Parse the macOS backend before any native provider is constructed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DarwinBackend {
    /// `readdir` + `fstatat(dirfd, name, AT_SYMLINK_NOFOLLOW)` per entry.
    Fstatat,
    /// `getattrlistbulk(2)`: names and attributes of many entries per call
    /// (directories are re-examined with `fstatat`). The default: equivalent
    /// results, 1.5–2× faster on real trees (docs/performance.md).
    #[default]
    Bulk,
}

impl std::str::FromStr for DarwinBackend {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "fstatat" => Ok(DarwinBackend::Fstatat),
            "bulk" => Ok(DarwinBackend::Bulk),
            _ => Err(format!(
                "unknown metadata backend {s:?} (use fstatat or bulk)"
            )),
        }
    }
}

/// The operating system whose conventions a run follows: registry tables,
/// configuration readers, report notes and available routes. `main` chooses
/// it once; portable code receives it as a value and never asks the OS, so
/// every platform's tables and wording are testable on any host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Platform {
    Darwin,
    Linux,
}

impl Platform {
    /// User-facing name.
    pub const fn name(self) -> &'static str {
        match self {
            Platform::Darwin => "macOS",
            Platform::Linux => "Linux",
        }
    }

    /// The hidden `--metadata-backend` choice exists (Darwin's bulk and
    /// `fstatat` readers).
    pub const fn metadata_backends(self) -> bool {
        matches!(self, Platform::Darwin)
    }

    /// `--cross-devices` is accepted. Linux pseudo-filesystems (procfs,
    /// sysfs, ...) report sizes that need their own rule first.
    pub const fn cross_devices(self) -> bool {
        matches!(self, Platform::Darwin)
    }

    /// Live inspection of Review candidates (file and process observers).
    pub const fn live_inspection(self) -> bool {
        matches!(self, Platform::Darwin | Platform::Linux)
    }
}

/// Optional public macOS estimate for a volume, separate from its block counts.
pub type ImportantCapacity = std::sync::Arc<dyn Fn(&Volume) -> Option<u64> + Send + Sync>;

/// Mounted filesystem, for `sweep disk` and the explorer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Volume {
    pub mount_point: PathBuf,
    pub device: String,
    pub fs_type: String,
    pub total: u64,
    pub used: u64,
    pub available: u64,
    /// Total capacity estimated for important writes, including current free space.
    pub important: Option<u64>,
    pub read_only: bool,
    pub local: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify() {
        assert_eq!(ErrClass::from_errno(libc::EACCES), ErrClass::Permission);
        assert_eq!(ErrClass::from_errno(libc::EPERM), ErrClass::Privacy);
        assert_eq!(ErrClass::from_errno(libc::ENOENT), ErrClass::Vanished);
        assert_eq!(ErrClass::from_errno(libc::ENOTDIR), ErrClass::Vanished);
        assert_eq!(ErrClass::from_errno(libc::EIO), ErrClass::Other);
    }

    #[test]
    fn messages_match_go_wording() {
        assert_eq!(
            FsError::os(SysOp::Open, libc::EPERM).message(),
            "open: operation not permitted"
        );
        assert_eq!(
            FsError::os(SysOp::Lstat, libc::ENOENT).message(),
            "lstat: no such file or directory"
        );
        assert_eq!(
            FsError::os(SysOp::Open, libc::EACCES).message(),
            "open: permission denied"
        );
        assert!(
            FsError::identity_changed()
                .message()
                .starts_with("verify: directory changed")
        );
        let automount = FsError::automount_not_triggered();
        assert_eq!(automount.class.as_str(), "automount_not_triggered");
        assert!(
            automount
                .message()
                .starts_with("open: automount point not entered"),
            "{}",
            automount.message()
        );
        assert_eq!(
            FsError::os(SysOp::Getattrlistbulk, libc::ENOTSUP).message(),
            "getattrlistbulk: operation not supported"
        );
        // Not an errno: `EBADMSG` would read as a filesystem checksum error.
        assert_eq!(
            FsError::mount_table().reason(),
            "the mount table could not be read reliably"
        );
        assert_eq!(FsError::mount_table().errno, 0);
    }

    /// The table, not the host, defines the wording of reported errors, and
    /// the fallback for other errnos never leaks Rust's `(os error N)`.
    #[test]
    fn errno_text_is_stable_and_clean() {
        for (n, t) in ERRNO_TEXT {
            assert_eq!(strerror(*n), *t);
        }
        let other = strerror(libc::E2BIG);
        assert!(!other.is_empty());
        assert!(!other.contains("(os error"), "{other}");
        assert!(other.starts_with(|c: char| !c.is_uppercase()), "{other}");
    }

    #[test]
    fn repeated_pipe_observations_must_agree() {
        use SpecialEvidence::{Fifo, Socket, Unverified};

        let pipe = Meta {
            kind: Kind::Other,
            dev: 2,
            ino: 3,
            nlink: 1,
            btime: 4,
            ..Meta::default()
        };

        assert_eq!(
            Fifo.reconcile(&pipe, Fifo, &Meta { atime: 9, ..pipe }),
            Fifo
        );
        assert_eq!(Socket.reconcile(&pipe, Socket, &pipe), Socket);
        assert_eq!(Socket.reconcile(&pipe, Fifo, &pipe), Unverified);
        assert_eq!(Fifo.reconcile(&pipe, Socket, &pipe), Unverified);

        for other in [
            Meta { nlink: 2, ..pipe },
            Meta { mode: 1, ..pipe },
            Meta { mtime: 2, ..pipe },
            Meta { ctime: 3, ..pipe },
            Meta { size: 4, ..pipe },
            Meta { ino: 5, ..pipe },
        ] {
            assert_eq!(Fifo.reconcile(&pipe, Fifo, &other), Unverified);
            assert_eq!(Socket.reconcile(&pipe, Socket, &other), Unverified);
        }

        let mut listing = Listing::default();
        listing.push_observed(b"p", pipe, None, Fifo);
        listing.push_observed(b"q", pipe, None, Fifo);
        listing.push(b"p", pipe, None);
        listing.sort_by_name();
        assert_eq!(listing.len(), 3);
        assert_eq!(listing.entries()[0].special, Unverified);
        assert_eq!(listing.entries()[1].special, Unverified);
        assert_eq!(listing.entries()[2].special, Fifo);

        listing.clear();
        assert_eq!(listing.reconcile_root(b"p", &pipe, Fifo, false), Fifo);
        assert_eq!(listing.reconcile_root(b"p", &pipe, Fifo, true), Unverified);
        assert_eq!(
            listing.reconcile_root(b"p", &pipe, Socket, true),
            Unverified
        );

        for _ in 0..2 {
            listing.push(b"p", pipe, None);
        }

        listing.sort_by_name();
        assert_eq!(listing.reconcile_root(b"p", &pipe, Fifo, true), Unverified);
        assert!(listing.entries().iter().all(|r| r.special == Unverified));
    }

    #[test]
    fn listing_sorts_bytewise() {
        let mut l = Listing::default();
        for n in [&b"b"[..], b"a", b"\xff", b"B", b".h"] {
            l.push(n, Meta::default(), None);
        }
        l.sort_by_name();
        let names: Vec<&[u8]> = l.entries().iter().map(|e| l.name(e)).collect();
        assert_eq!(names, vec![&b".h"[..], b"B", b"a", b"b", b"\xff"]);
    }
}
