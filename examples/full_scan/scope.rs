//! Which mounted filesystems a full local scan covers (study SCOPE.2).
//!
//! Pure: the mount table, the volume list and the facts about a disk come
//! from the caller, so both systems' rules are tested on any host. Every
//! mount ends up either in [`Plan::roots`] or in [`Plan::skipped`] with a
//! reason. Nothing is guessed: what cannot be identified is skipped and
//! listed.
//!
//! The scanner keeps its own boundaries. A plan only names explicit roots,
//! and never asks a scan to cross into another filesystem.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use sweep::platform::Volume;
use sweep::platform::mountinfo::Mount;
use sweep::storage::ScanResult;

/// Linux filesystem types that keep files on a block device and can be
/// written. Anything else needs its own evidence first.
const LINUX_DISK_TYPES: &[&str] = &[
    "ext2", "ext3", "ext4", "xfs", "btrfs", "bcachefs", "f2fs", "jfs", "reiserfs", "nilfs2",
    "vfat", "msdos", "exfat", "ntfs", "ntfs3", "hfs", "hfsplus",
];

/// Packed images. They are read-only, and usually stored as a file that the
/// scan of the enclosing filesystem already counts.
const LINUX_IMAGE_TYPES: &[&str] = &["squashfs", "erofs", "iso9660", "udf", "cramfs"];

/// Files served by another machine or by the host of a virtual machine.
const LINUX_REMOTE_TYPES: &[&str] = &[
    "nfs",
    "nfs4",
    "cifs",
    "smb3",
    "9p",
    "virtiofs",
    "vboxsf",
    "ceph",
    "afs",
    "lustre",
    "fuse.sshfs",
    "fuse.glusterfs",
    "fuse.rclone",
    "fuse.vmhgfs-fuse",
];

/// Kernel interfaces and memory. They hold no disk storage.
const LINUX_VIRTUAL_TYPES: &[&str] = &[
    "binfmt_misc",
    "bpf",
    "cgroup",
    "cgroup2",
    "configfs",
    "debugfs",
    "devpts",
    "devtmpfs",
    "efivarfs",
    "fusectl",
    "hugetlbfs",
    "mqueue",
    "nsfs",
    "proc",
    "pstore",
    "ramfs",
    "rootfs",
    "rpc_pipefs",
    "securityfs",
    "selinuxfs",
    "sysfs",
    "tmpfs",
    "tracefs",
];

/// Volumes the rules can read on macOS.
const DARWIN_DISK_TYPES: &[&str] = &["apfs", "hfs"];

const DARWIN_VIRTUAL_TYPES: &[&str] = &["devfs", "nullfs", "bindfs"];

/// The filesystems to scan, and everything left out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// Explicit scan roots: `/` first when it qualifies, then path order.
    pub roots: Vec<Root>,
    pub skipped: Vec<Skip>,
}

impl Plan {
    pub fn paths(&self) -> Vec<PathBuf> {
        self.roots.iter().map(|r| r.path.clone()).collect()
    }

    /// Whether the plan covers the root filesystem. Without it, a result
    /// says little about the machine, however complete the rest is.
    pub fn covers_root(&self) -> bool {
        self.roots.iter().any(|r| r.path == Path::new("/"))
    }

    /// Roots of this plan that `later`, taken after the scan, no longer
    /// describes: the filesystem went away or another one replaced it.
    /// The path then names a different directory than the one planned.
    pub fn lost_in<'a>(&'a self, later: &Plan) -> Vec<&'a Root> {
        self.roots
            .iter()
            .filter(|r| !later.roots.contains(r))
            .collect()
    }

    /// Filesystem boundaries the scan stopped at that are neither planned
    /// nor listed as left out, such as a Btrfs subvolume or snapshot inside
    /// another subvolume. No mount table names them, so without this they
    /// would be missing from the result unnoticed.
    pub fn unexplained(&self, result: &ScanResult) -> Vec<PathBuf> {
        let known: HashSet<&Path> = self
            .roots
            .iter()
            .map(|r| r.path.as_path())
            .chain(self.skipped.iter().map(|s| s.path.as_path()))
            .collect();
        let mut found = Vec::new();

        for &tree in result.trees() {
            result.walk(tree, |n| {
                if n.is_fs_boundary() && !known.contains(n.path().as_path()) {
                    found.push(n.path());
                }

                n.fs_boundaries_below() > 0
            });
        }

        found
    }

    fn skip(&mut self, m: &Mount, reason: Reason) {
        self.skipped.push(Skip {
            path: path(&m.mount_point).to_path_buf(),
            fs_type: text(&m.fs_type),
            reason,
        });
    }

    /// One order for every permutation of the same mounts.
    fn finish(mut self) -> Plan {
        self.roots
            .sort_by(|a, b| (&a.path, a.mount).cmp(&(&b.path, b.mount)));
        self.skipped
            .sort_by(|a, b| (&a.path, &a.fs_type).cmp(&(&b.path, &b.fs_type)));
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Root {
    pub path: PathBuf,
    pub fs_type: String,
    pub device: String,
    /// The Linux mount ID, which tells a remount from the mount planned.
    /// Zero on macOS.
    pub mount: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skip {
    pub path: PathBuf,
    pub fs_type: String,
    pub reason: Reason,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    /// Holds no disk storage: kernel interfaces and memory.
    Virtual,
    Remote,
    /// Never looked at, so that nothing gets mounted.
    Automount,
    External,
    /// Backed by a file or packed image.
    Image,
    /// On another disk than the startup volume (macOS).
    OtherDisk,
    /// The same storage appears under this path of a planned root.
    SameStorage(PathBuf),
    /// Another mount covers the mount point, so no path reaches it.
    Hidden,
    /// A single file mounted over a name.
    File,
    /// The rules have no evidence for this filesystem type.
    Unqualified,
    /// The disk behind it could not be identified.
    UnknownDisk,
}

impl Reason {
    /// Whether naming the path in an ordinary scan can measure it.
    pub fn can_be_named(&self) -> bool {
        matches!(
            self,
            Reason::External | Reason::OtherDisk | Reason::Unqualified | Reason::UnknownDisk
        )
    }
}

impl std::fmt::Display for Reason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Reason::Virtual => "holds no disk storage",
            Reason::Remote => "network or host-shared",
            Reason::Automount => "automount point, not triggered",
            Reason::External => "external or removable",
            Reason::Image => "disk image (packed, or stored as a file elsewhere)",
            Reason::OtherDisk => "another disk or a mounted disk image",
            Reason::SameStorage(at) => {
                return write!(
                    f,
                    "same storage as {}",
                    sweep::report::safe(at.as_os_str().as_bytes())
                );
            }
            Reason::Hidden => "hidden under another mount",
            Reason::File => "a single mounted file",
            Reason::Unqualified => "filesystem type not qualified",
            Reason::UnknownDisk => "its disk could not be identified",
        })
    }
}

/// What holds the data of a Linux mount.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Disk {
    Internal,
    External,
    /// A block device on another machine (iSCSI, NBD, RBD).
    Network,
    /// A loop device.
    Image,
    Unknown,
}

/// Facts the mount table does not hold. Asked only about visible mounts of
/// a disk filesystem type, so no network or automount point is touched.
pub trait Facts {
    fn disk(&self, mount: &Mount) -> Disk;
    fn is_dir(&self, mount: &Mount) -> bool;
}

/// Plans a Linux scan from a whole mount table. `home` is the resolved home
/// directory.
pub fn linux(table: &[Mount], facts: &impl Facts, home: Option<&Path>) -> Plan {
    let root = mount_at(table, Path::new("/")).map(|m| m.id);
    let home = home.and_then(|h| mount_at(table, h)).map(|m| m.id);
    let pinned = |m: &Mount| Some(m.id) == root || Some(m.id) == home;

    let mut plan = Plan::default();
    let mut eligible = Vec::new();

    for m in table {
        match refuse(table, m, facts, pinned(m)) {
            None => eligible.push(m),
            Some(reason) => plan.skip(m, reason),
        }
    }

    // The root and home filesystems keep their own paths. After them, a
    // mount of a larger part of a filesystem comes before one of a smaller
    // part, so that the smaller one can be recognized inside it.
    eligible.sort_by_key(|m| {
        (
            Some(m.id) != root,
            !pinned(m),
            path(&m.root).components().count(),
            path(&m.mount_point).components().count(),
            m.mount_point.clone(),
        )
    });
    let mut kept: Vec<&Mount> = Vec::new();

    for m in eligible {
        let seen = kept.iter().find_map(|k| shows(table, k, m));

        match seen {
            Some(at) if !pinned(m) => plan.skip(m, Reason::SameStorage(at)),
            _ => kept.push(m),
        }
    }

    plan.roots = kept.into_iter().map(planned).collect();
    plan.finish()
}

/// Plans a macOS scan from every mounted volume. `home` is the mount point
/// of the volume that holds the home directory.
pub fn darwin(volumes: &[Volume], home: Option<&Path>) -> Plan {
    let boot = volumes.iter().find(|v| v.mount_point == Path::new("/"));
    let boot_disk = boot.and_then(|v| apfs_disk(&v.device));
    let mut plan = Plan::default();
    let mut seen: HashMap<&str, &Path> = HashMap::new();

    // `/` first: user data then keeps its firmlinked spelling (`/Users`),
    // and the Data volume adds only what no firmlink reaches.
    let mut ordered: Vec<&Volume> = volumes.iter().collect();
    ordered.sort_by_key(|v| (v.mount_point != Path::new("/"), &v.mount_point));

    for v in ordered {
        let at = v.mount_point.as_path();
        let pinned = at == Path::new("/") || Some(at) == home;
        let disk = apfs_disk(&v.device);
        let same_disk = disk.is_some() && disk == boot_disk;
        let volume = apfs_volume(&v.device);
        let twin = volume.and_then(|id| seen.get(id));

        let reason = if v.fs_type == "autofs" {
            Some(Reason::Automount)
        } else if DARWIN_VIRTUAL_TYPES.contains(&v.fs_type.as_str()) {
            Some(Reason::Virtual)
        } else if !v.local {
            Some(Reason::Remote)
        } else if !pinned && !same_disk && at.starts_with("/Volumes") {
            Some(Reason::External)
        } else if !DARWIN_DISK_TYPES.contains(&v.fs_type.as_str()) {
            Some(Reason::Unqualified)
        } else if disk.is_none() {
            Some(Reason::UnknownDisk)
        } else if let Some(at) = twin {
            Some(Reason::SameStorage(at.to_path_buf()))
        } else if !pinned && !same_disk {
            Some(Reason::OtherDisk)
        } else {
            None
        };

        if let Some(reason) = reason {
            plan.skipped.push(Skip {
                path: v.mount_point.clone(),
                fs_type: v.fs_type.clone(),
                reason,
            });
            continue;
        }

        if let Some(id) = volume {
            seen.insert(id, at);
        }

        plan.roots.push(Root {
            path: v.mount_point.clone(),
            fs_type: v.fs_type.clone(),
            device: v.device.clone(),
            mount: 0,
        });
    }

    plan.finish()
}

/// The mount a path resolves to, from the table alone. Walks down from the
/// namespace root the way the kernel does: at each mount, the child mounted
/// nearest to it on the way to `target` is entered next. Mounts stacked on
/// one mount point are each other's children, so the last one wins.
pub fn mount_at<'a>(table: &'a [Mount], target: &Path) -> Option<&'a Mount> {
    let known = |id: u64| table.iter().any(|m| m.id == id);
    let mut at = table
        .iter()
        .find(|m| m.mount_point == b"/" && (m.parent == m.id || !known(m.parent)))?;

    // A mount is entered at most once in a well-formed table. The bound
    // keeps a malformed one from looping.
    for _ in 0..table.len() {
        let next = table
            .iter()
            .filter(|m| m.parent == at.id && m.id != at.id)
            .filter(|m| target.starts_with(path(&m.mount_point)))
            .min_by_key(|m| path(&m.mount_point).components().count());

        match next {
            Some(m) => at = m,
            None => return Some(at),
        }
    }

    None
}

/// Why a Linux mount cannot be a root of its own, before overlaps are
/// considered. The order matters: the type decides before any fact about
/// the mount is requested.
fn refuse(table: &[Mount], m: &Mount, facts: &impl Facts, pinned: bool) -> Option<Reason> {
    let is = |types: &[&str]| types.iter().any(|t| t.as_bytes() == m.fs_type);

    if m.fs_type == b"autofs" {
        return Some(Reason::Automount);
    }

    if is(LINUX_VIRTUAL_TYPES) {
        return Some(Reason::Virtual);
    }

    if is(LINUX_REMOTE_TYPES) {
        return Some(Reason::Remote);
    }

    if mount_at(table, path(&m.mount_point)).map(|v| v.id) != Some(m.id) {
        return Some(Reason::Hidden);
    }

    if is(LINUX_IMAGE_TYPES) {
        return Some(Reason::Image);
    }

    if !is(LINUX_DISK_TYPES) || !m.source.starts_with(b"/dev/") {
        return Some(Reason::Unqualified);
    }

    if !facts.is_dir(m) {
        return Some(Reason::File);
    }

    // The machine runs from the root filesystem and the user works in the
    // home filesystem, so the kind of disk does not decide for them.
    if pinned {
        return None;
    }

    match facts.disk(m) {
        Disk::Internal => None,
        Disk::External => Some(Reason::External),
        Disk::Network => Some(Reason::Remote),
        Disk::Image => Some(Reason::Image),
        Disk::Unknown => Some(Reason::UnknownDisk),
    }
}

/// Where `whole` shows all of `part`, if it does. Both must be mounts of one
/// filesystem, and the directory `part` starts from must be visible through
/// `whole` rather than hidden under a third mount.
fn shows(table: &[Mount], whole: &Mount, part: &Mount) -> Option<PathBuf> {
    if (whole.major, whole.minor) != (part.major, part.minor) {
        return None;
    }

    // A scan stops at every Btrfs subvolume, so a path inside another
    // subvolume's mount does not show that it is reached from there.
    if whole.root != part.root && whole.fs_type == b"btrfs" {
        return None;
    }

    let below = path(&part.root).strip_prefix(path(&whole.root)).ok()?;

    let at = if below.as_os_str().is_empty() {
        path(&whole.mount_point).to_path_buf()
    } else {
        path(&whole.mount_point).join(below)
    };

    (mount_at(table, &at)?.id == whole.id).then_some(at)
}

fn planned(m: &Mount) -> Root {
    Root {
        path: path(&m.mount_point).to_path_buf(),
        fs_type: text(&m.fs_type),
        device: text(&m.source),
        mount: m.id,
    }
}

/// `disk3` of `/dev/disk3s1s1`: the disk an APFS container is presented as.
fn apfs_disk(device: &str) -> Option<&str> {
    let name = device.strip_prefix("/dev/")?;
    let number = name.strip_prefix("disk")?;
    let digits = number.bytes().take_while(u8::is_ascii_digit).count();
    (digits > 0).then(|| &name[.."disk".len() + digits])
}

/// `disk3s1` of `/dev/disk3s1s1`: the volume, without the snapshot that is
/// mounted. The system volume and its sealed snapshot hold the same files.
fn apfs_volume(device: &str) -> Option<&str> {
    let disk = apfs_disk(device)?;
    let name = device.strip_prefix("/dev/")?;
    let slice = name[disk.len()..].strip_prefix('s')?;
    let digits = slice.bytes().take_while(u8::is_ascii_digit).count();
    (digits > 0).then(|| &name[..disk.len() + 1 + digits])
}

fn path(bytes: &[u8]) -> &Path {
    Path::new(OsStr::from_bytes(bytes))
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}
