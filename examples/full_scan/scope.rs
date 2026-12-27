//! Which mounted filesystems a full local scan covers (study SCOPE.2).
//!
//! Pure: the mount table, the volume list and the facts about a disk come
//! from the caller, so both systems' rules are tested on any host. Every
//! mount ends up either in [`Plan::roots`] or in [`Plan::skipped`] with a
//! reason. Nothing is guessed: what cannot be identified is skipped and
//! listed.
//!
//! A plan describes one moment. It names explicit roots and never asks a
//! scan to cross into another filesystem, but it cannot hold a mount in
//! place: [`crate::pass`] checks what the paths meant when they were read.

use crate::names::{self, Names, Same};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use sweep::platform::mountinfo::Mount;
use sweep::platform::{ErrClass, FileId, FsError, Volume};
use sweep::storage::{AllocId, ScanResult, State};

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

/// The Data volume. Firmlinks give its directories a second path below `/`.
const DARWIN_DATA: &str = "/System/Volumes/Data";

/// `/.vol/DEVICE/INODE` reaches a file without naming its volume.
const DARWIN_BY_NUMBER: &str = ".vol";

/// The filesystems to scan, and everything left out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// Explicit scan roots: `/` first when it qualifies, then path order.
    pub roots: Vec<Root>,
    pub skipped: Vec<Skip>,
    /// Mount point of the filesystem that holds the home directory, when
    /// the caller could resolve it.
    pub home: Option<PathBuf>,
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

    /// Whether the home filesystem is known and the plan leaves it out.
    pub fn leaves_out_home(&self) -> bool {
        self.home
            .as_ref()
            .is_some_and(|home| !self.roots.iter().any(|r| r.path == *home))
    }

    /// Filesystems whose mount point could not be examined. What they hold
    /// is unknown, which is not the same as nothing.
    pub fn unseen(&self) -> usize {
        self.skipped
            .iter()
            .filter(|s| matches!(s.reason, Reason::Unseen(_)))
            .count()
    }

    /// Roots of this plan that `later` no longer describes: the filesystem
    /// went away, another one replaced it or it could not be examined. The
    /// path may then name another directory than the one planned.
    pub fn lost_in<'a>(&'a self, later: &Plan) -> Vec<&'a Root> {
        self.roots
            .iter()
            .filter(|r| !later.roots.contains(r))
            .collect()
    }

    /// Filesystem boundaries the scan stopped at that nothing explains: not
    /// planned, not listed as left out and not measured at another path. A
    /// Btrfs subvolume or snapshot inside another subvolume is one. No mount
    /// table names it, so it would be missing from the result unnoticed.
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
                    found.push((n.path(), n.has_meta().then(|| n.file_id())));
                }

                n.fs_boundaries_below() > 0
            });
        }

        let measured = measured(result, found.iter().filter_map(|(_, id)| *id).collect());
        found.retain(|(_, id)| id.is_none_or(|id| !measured.contains(&id)));
        found.into_iter().map(|(path, _)| path).collect()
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
    /// The directory found at `path`. The scanner reports the same three
    /// numbers for what it read, so the two can be compared.
    pub id: AllocId,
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
    /// A single file mounted over a name. Only an observed file says so.
    File,
    /// The mount point could not be examined, so what it holds is unknown.
    Unseen(FsError),
    /// The rules have no evidence for this filesystem type.
    Unqualified,
    /// The disk behind it could not be identified.
    UnknownDisk,
    /// Could lead to this automount or server under another spelling
    /// (macOS, search for home only).
    MayBe(PathBuf),
    /// Names a file on any volume by number (macOS, search for home only).
    ByNumber,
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
        let shown = |at: &Path| sweep::report::safe(at.as_os_str().as_bytes());

        f.write_str(match self {
            Reason::Virtual => "holds no disk storage",
            Reason::Remote => "network or host-shared",
            Reason::Automount => "automount point, not triggered",
            Reason::External => "external or removable",
            Reason::Image => "disk image (packed, or stored as a file elsewhere)",
            Reason::OtherDisk => "another disk or a mounted disk image",
            Reason::SameStorage(at) => return write!(f, "same storage as {}", shown(at)),
            Reason::Hidden => "hidden under another mount",
            Reason::File => "a single mounted file",
            Reason::Unseen(e) => match e.class {
                ErrClass::Vanished => "disappeared while it was examined",
                ErrClass::Changed => "replaced while it was examined",
                _ => return write!(f, "could not be examined: {}", e.reason()),
            },
            Reason::Unqualified => "filesystem type not qualified",
            Reason::UnknownDisk => "its disk could not be identified",
            Reason::MayBe(at) => return write!(f, "may be another name for {}", shown(at)),
            Reason::ByNumber => "names a file on any volume by number",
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

/// What is at a mount point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Dir(AllocId),
    /// Anything else that was examined successfully.
    File,
    Failed(FsError),
}

/// Facts the mount table does not hold.
pub trait Facts {
    /// Asked only about visible mounts of a disk filesystem type, by the
    /// search for home as well as by the choice of roots. The answer must
    /// not come from inside the mount.
    fn disk(&self, mount: &Mount) -> Disk;

    /// Asked only once the disk is accepted, so no network, image or
    /// automount point is touched.
    fn look(&self, mount: &Mount) -> Look;
}

/// Plans a Linux scan from a whole mount table. `home` is the resolved home
/// directory.
pub fn linux(table: &[Mount], facts: &impl Facts, home: Option<&Path>) -> Plan {
    let root = mount_at(table, Path::new("/")).map(|m| m.id);
    let home = home.and_then(|h| mount_at(table, h));
    let pinned = |m: &Mount| Some(m.id) == root || Some(m.id) == home.map(|h| h.id);

    let mut plan = Plan {
        home: home.map(|h| path(&h.mount_point).to_path_buf()),
        ..Plan::default()
    };
    let mut eligible = Vec::new();

    for m in table {
        match admit(table, m, facts, pinned(m)) {
            Ok(id) => eligible.push((m, id)),
            Err(reason) => plan.skip(m, reason),
        }
    }

    // The root and home filesystems keep their own paths. After them, a
    // mount of a larger part of a filesystem comes before one of a smaller
    // part, so that the smaller one can be recognized inside it.
    eligible.sort_by_key(|(m, _)| {
        (
            Some(m.id) != root,
            !pinned(m),
            path(&m.root).components().count(),
            path(&m.mount_point).components().count(),
            m.mount_point.clone(),
        )
    });
    let mut kept: Vec<(&Mount, AllocId)> = Vec::new();

    for (m, id) in eligible {
        let seen = kept.iter().find_map(|(k, _)| shows(table, k, m));

        match seen {
            Some(at) if !pinned(m) => plan.skip(m, Reason::SameStorage(at)),
            _ => kept.push((m, id)),
        }
    }

    plan.roots = kept.into_iter().map(|(m, id)| planned(m, id)).collect();
    plan.finish()
}

/// Plans a macOS scan from every mounted volume. `home` is the mount point
/// of the volume that holds the home directory. `look` is asked only about
/// volumes that qualify otherwise.
///
/// Home gets no exception here. The volume list does not tell an external
/// drive from a mounted disk image, and an image must never be included.
pub fn darwin(volumes: &[Volume], look: impl Fn(&Volume) -> Look, home: Option<&Path>) -> Plan {
    let boot = volumes.iter().find(|v| v.mount_point == Path::new("/"));
    let boot_disk = boot.and_then(|v| apfs_disk(&v.device));
    let mut plan = Plan {
        home: home.map(Path::to_path_buf),
        ..Plan::default()
    };
    let mut seen: HashMap<&str, &Path> = HashMap::new();

    // `/` first: user data then keeps its firmlinked spelling (`/Users`),
    // and the Data volume adds only what no firmlink reaches.
    let mut ordered: Vec<&Volume> = volumes.iter().collect();
    ordered.sort_by_key(|v| (v.mount_point != Path::new("/"), &v.mount_point));

    for v in ordered {
        let at = v.mount_point.as_path();
        let disk = apfs_disk(&v.device);
        let same_disk = disk.is_some() && disk == boot_disk;
        let volume = apfs_volume(&v.device);
        let twin = volume.and_then(|id| seen.get(id));

        let refused = if v.fs_type == "autofs" {
            Some(Reason::Automount)
        } else if DARWIN_VIRTUAL_TYPES.contains(&v.fs_type.as_str()) {
            Some(Reason::Virtual)
        } else if !v.local {
            Some(Reason::Remote)
        } else if !same_disk && at.starts_with("/Volumes") {
            Some(Reason::OtherDisk)
        } else if !DARWIN_DISK_TYPES.contains(&v.fs_type.as_str()) {
            Some(Reason::Unqualified)
        } else if disk.is_none() {
            Some(Reason::UnknownDisk)
        } else if let Some(at) = twin {
            Some(Reason::SameStorage(at.to_path_buf()))
        } else if !same_disk {
            Some(Reason::OtherDisk)
        } else {
            None
        };

        let admitted = match refused {
            Some(reason) => Err(reason),
            None => directory(look(v)),
        };

        match admitted {
            Err(reason) => plan.skipped.push(Skip {
                path: v.mount_point.clone(),
                fs_type: v.fs_type.clone(),
                reason,
            }),
            Ok(id) => {
                if let Some(volume) = volume {
                    seen.insert(volume, at);
                }

                plan.roots.push(Root {
                    path: v.mount_point.clone(),
                    fs_type: v.fs_type.clone(),
                    device: v.device.clone(),
                    mount: 0,
                    id,
                });
            }
        }
    }

    plan.finish()
}

/// Why nothing at or below `target` may be looked up on Linux. A mount that
/// no plan can include is not entered to find home either, by the same rules
/// for its type and disk. The search may pass through two kinds of mount
/// that ordinary storage could not be planned on: memory, because drives are
/// mounted below `/run`, and an external disk, because home may be on it.
/// Only the mount that home turns out to be on is excused from the rules.
pub fn linux_barrier(table: &[Mount], facts: &impl Facts, target: &Path) -> Option<Reason> {
    let Some(m) = mount_at(table, target) else {
        return Some(Reason::Unqualified);
    };

    match by_type(m) {
        Some(Reason::Virtual) => return None,
        Some(reason) => return Some(reason),
        None => {}
    }

    match by_disk(m, facts) {
        Ok(_) => None,
        // Every process already reaches its files through the root
        // filesystem, and a container's is of no disk type.
        Err(Reason::Unqualified) if m.mount_point == b"/" => None,
        Err(reason) => Some(reason),
    }
}

/// Why nothing at or below `target` may be looked up on macOS: an automount
/// or server is there, or could be under another spelling of its path.
/// `names` tells how a directory compares names. It is asked only about
/// directories above `target`, which the search has already passed.
///
/// A home on another local disk is looked up. The plan leaves it out by its
/// own rules and says so.
pub fn darwin_barrier(
    volumes: &[Volume],
    names: impl Fn(&Path) -> Names,
    target: &Path,
) -> Option<Reason> {
    let first = target.components().nth(1);

    if first.is_some_and(|c| c.as_os_str().eq_ignore_ascii_case(DARWIN_BY_NUMBER)) {
        return Some(Reason::ByNumber);
    }

    let automount = |v: &Volume| v.fs_type == "autofs";

    // One answer whatever the order of the list: what is certain before what
    // is not, and an automount before the server mounted over it.
    let (same, v) = volumes
        .iter()
        .filter(|v| automount(v) || !v.local)
        .map(|v| {
            let same = spellings(&v.mount_point)
                .iter()
                .map(|at| names::leads_into(target, at, &names))
                .fold(Same::No, Ord::max);
            (same, v)
        })
        .max_by_key(|(same, v)| (*same, automount(v), Reverse(&v.mount_point)))?;

    match same {
        Same::No => None,
        Same::Perhaps => Some(Reason::MayBe(v.mount_point.clone())),
        Same::Yes if automount(v) => Some(Reason::Automount),
        Same::Yes => Some(Reason::Remote),
    }
}

/// The paths a mount point may have. A firmlinked directory is found below
/// `/` and below the Data volume, and the list names a mount in it by either
/// one. Which directories are firmlinked is not known here, so each path
/// stands for both.
fn spellings(point: &Path) -> Vec<PathBuf> {
    let data = Path::new(DARWIN_DATA);
    let mut all = vec![point.to_path_buf()];
    let mut below = point.components();

    if names::leads_into(point, data, |_| Names::Folded) == Same::Yes {
        below
            .by_ref()
            .take(data.components().count())
            .for_each(drop);

        // Not the Data volume itself, which is not at `/`.
        if below.clone().next().is_some() {
            all.push(Path::new("/").join(below));
        }
    } else {
        below.next();
        all.push(data.join(below));
    }

    all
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

/// The directory of a Linux mount that can be a root of its own, before
/// overlaps are considered, or why it cannot. The order matters: the type
/// decides first, then the disk, and only then is the mount point examined.
fn admit(table: &[Mount], m: &Mount, facts: &impl Facts, pinned: bool) -> Result<AllocId, Reason> {
    if let Some(reason) = by_type(m) {
        return Err(reason);
    }

    if mount_at(table, path(&m.mount_point)).map(|v| v.id) != Some(m.id) {
        return Err(Reason::Hidden);
    }

    // The machine runs from the root filesystem and the user works in the
    // home filesystem, so either may be on a verified external disk.
    // Nothing else about the disk is excused.
    if by_disk(m, facts)? == Local::External && !pinned {
        return Err(Reason::External);
    }

    directory(facts.look(m))
}

/// Why the type of a Linux mount alone rules it out.
fn by_type(m: &Mount) -> Option<Reason> {
    if m.fs_type == b"autofs" {
        Some(Reason::Automount)
    } else if one_of(m, LINUX_VIRTUAL_TYPES) {
        Some(Reason::Virtual)
    } else if one_of(m, LINUX_REMOTE_TYPES) {
        Some(Reason::Remote)
    } else {
        None
    }
}

/// A verified disk of this machine.
#[derive(PartialEq, Eq)]
enum Local {
    Internal,
    External,
}

/// What the disk behind a Linux mount decides, once its type does not. The
/// search for home and the choice of roots both ask here, so neither can
/// accept what the other refuses.
fn by_disk(m: &Mount, facts: &impl Facts) -> Result<Local, Reason> {
    if one_of(m, LINUX_IMAGE_TYPES) {
        return Err(Reason::Image);
    }

    if !one_of(m, LINUX_DISK_TYPES) || !m.source.starts_with(b"/dev/") {
        return Err(Reason::Unqualified);
    }

    match facts.disk(m) {
        Disk::Internal => Ok(Local::Internal),
        Disk::External => Ok(Local::External),
        Disk::Network => Err(Reason::Remote),
        Disk::Image => Err(Reason::Image),
        Disk::Unknown => Err(Reason::UnknownDisk),
    }
}

fn directory(look: Look) -> Result<AllocId, Reason> {
    match look {
        Look::Dir(id) => Ok(id),
        Look::File => Err(Reason::File),
        Look::Failed(e) => Err(Reason::Unseen(e)),
    }
}

fn one_of(m: &Mount, types: &[&str]) -> bool {
    types.iter().any(|t| t.as_bytes() == m.fs_type)
}

/// Which of `wanted` the scan read as directories. A placeholder, an
/// unreadable directory or a second path is no evidence of that.
fn measured(result: &ScanResult, wanted: HashSet<FileId>) -> HashSet<FileId> {
    let mut found = HashSet::new();

    if wanted.is_empty() {
        return found;
    }

    for &tree in result.trees() {
        result.walk(tree, |n| {
            if n.is_dir()
                && n.state() == State::Scanned
                && n.has_meta()
                && wanted.contains(&n.file_id())
            {
                found.insert(n.file_id());
            }

            true
        });
    }

    found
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

fn planned(m: &Mount, id: AllocId) -> Root {
    Root {
        path: path(&m.mount_point).to_path_buf(),
        fs_type: text(&m.fs_type),
        device: text(&m.source),
        mount: m.id,
        id,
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
