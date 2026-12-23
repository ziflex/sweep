//! The scope rules of the full local scan study (SCOPE.2, issue #59), from
//! synthetic mount tables of both systems, and what a scan of the planned
//! roots then counts. The native case reads this host's mount table and
//! scans nothing. Rules and evidence: docs/research/full-scan/README.md.
#![cfg(any(target_os = "macos", target_os = "linux"))]
// Tests must create fixtures; the read-only guard applies to library code.
#![allow(clippy::disallowed_methods)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use sweep::platform::Volume;
use sweep::platform::mountinfo::{self, Mount};
use sweep::scanner::{CancelToken, Engine, ScanOptions};
use sweep::storage::{RootStatus, ScanResult, State};
use sweep::testkit::MemFs;

use scope::{Disk, Facts, Plan, Reason};

// The prototype's own sources.
#[path = "../examples/full_scan/native.rs"]
mod native;
// No single target uses all of it.
#[allow(dead_code)]
#[path = "../examples/full_scan/scope.rs"]
mod scope;

/// Disks by device path. Anything not listed is internal. A mount whose
/// source is `/dev/forbidden` must be decided without asking about it.
struct Disks(&'static [(&'static str, Disk)]);

impl Facts for Disks {
    fn disk(&self, mount: &Mount) -> Disk {
        assert_known(mount);
        self.0
            .iter()
            .find(|(source, _)| source.as_bytes() == mount.source)
            .map_or(Disk::Internal, |(_, disk)| *disk)
    }

    fn is_dir(&self, mount: &Mount) -> bool {
        assert_known(mount);
        !mount.mount_point.ends_with(b".conf")
    }
}

fn assert_known(mount: &Mount) {
    let fs = String::from_utf8_lossy(&mount.fs_type);
    assert!(
        ["ext4", "xfs", "btrfs", "vfat", "exfat"].contains(&&*fs),
        "asked about a {fs} mount"
    );
}

const INTERNAL: Disks = Disks(&[]);

fn table(text: &str) -> Vec<Mount> {
    mountinfo::parse(text.as_bytes()).unwrap()
}

/// Plans `text`, and checks that every mount is accounted for exactly once
/// and that the order of the table does not matter.
fn linux(text: &str, disks: &Disks, home: &str) -> Plan {
    let mut mounts = table(text);
    let plan = scope::linux(&mounts, disks, Some(Path::new(home)));
    assert_eq!(plan.roots.len() + plan.skipped.len(), mounts.len());

    mounts.reverse();
    assert_eq!(scope::linux(&mounts, disks, Some(Path::new(home))), plan);
    plan
}

fn darwin(volumes: &[(&str, &str, &str, bool)], home: &str) -> Plan {
    let mut volumes: Vec<Volume> = volumes
        .iter()
        .map(|(device, at, fs, local)| Volume {
            mount_point: at.into(),
            device: (*device).into(),
            fs_type: (*fs).into(),
            local: *local,
            ..Volume::default()
        })
        .collect();
    let plan = scope::darwin(&volumes, Some(Path::new(home)));
    assert_eq!(plan.roots.len() + plan.skipped.len(), volumes.len());

    volumes.reverse();
    assert_eq!(scope::darwin(&volumes, Some(Path::new(home))), plan);
    plan
}

fn roots(plan: &Plan) -> Vec<String> {
    plan.paths()
        .iter()
        .map(|p| p.to_str().unwrap().to_owned())
        .collect()
}

fn why<'a>(plan: &'a Plan, path: &str) -> &'a Reason {
    let mut found = plan.skipped.iter().filter(|s| s.path == Path::new(path));
    let skip = found
        .next()
        .unwrap_or_else(|| panic!("{path} is not skipped"));
    assert!(found.next().is_none(), "{path} is skipped twice");
    &skip.reason
}

fn scan(fs: MemFs, plan: &Plan, workers: usize) -> ScanResult {
    Engine::new(fs, workers)
        .scan(&ScanOptions::new(plan.paths()), &CancelToken::new(), None)
        .unwrap()
}

/// State and unique bytes at `path`, searching every tree.
fn at(r: &ScanResult, path: &str) -> (State, u64) {
    let mut found = None;

    for &t in r.trees() {
        r.walk(t, |n| {
            if n.path() == Path::new(path) {
                found = Some((n.state(), n.stats().unique));
            }

            found.is_none()
        });
    }

    found.unwrap_or_else(|| panic!("{path} is not in the result"))
}

fn statuses(r: &ScanResult) -> Vec<RootStatus> {
    r.roots().iter().map(|root| root.status).collect()
}

// ------------------------------------------------------------------ Linux

/// A laptop: a separate home and boot partition, a second internal disk
/// mounted below `/mnt`, a USB drive, a file server and a snap.
const LAPTOP: &str = "\
22 1 259:2 / / rw shared:1 - ext4 /dev/nvme0n1p2 rw
23 22 0:21 / /proc rw - proc proc rw
24 22 0:22 / /sys rw - sysfs sysfs rw
25 22 0:5 / /dev rw - devtmpfs udev rw
26 25 0:23 / /dev/shm rw - tmpfs tmpfs rw
27 22 0:24 / /run rw - tmpfs tmpfs rw
28 22 259:1 / /boot/efi rw - vfat /dev/nvme0n1p1 rw
29 22 253:0 / /home rw - xfs /dev/mapper/vg-home rw
30 22 8:1 / /mnt/data rw - ext4 /dev/sda1 rw
31 27 8:17 / /run/media/u/BACKUP rw - exfat /dev/sdb1 rw
32 22 0:40 / /mnt/server rw - nfs4 server:/export rw
33 22 0:41 / /net rw - autofs systemd-1 rw
34 22 7:0 / /snap/core/1 ro - squashfs /dev/loop0 ro
35 22 0:42 / /mnt/ssh rw - fuse.sshfs u@host: rw
36 22 7:1 / /mnt/image rw - ext4 /dev/loop1 rw
37 22 8:33 / /mnt/lun rw - ext4 /dev/sdc1 rw
38 22 251:0 / /mnt/odd rw - ext4 /dev/zram0 rw
39 22 0:43 / /mnt/ntfs rw - fuseblk /dev/sdd1 rw
";

const LAPTOP_DISKS: Disks = Disks(&[
    ("/dev/sdb1", Disk::External),
    ("/dev/loop1", Disk::Image),
    ("/dev/sdc1", Disk::Network),
    ("/dev/zram0", Disk::Unknown),
]);

#[test]
fn linux_covers_internal_disks_and_a_separate_home() {
    let plan = linux(LAPTOP, &LAPTOP_DISKS, "/home/u");
    assert_eq!(roots(&plan), ["/", "/boot/efi", "/home", "/mnt/data"]);
    assert!(plan.covers_root());

    for (path, reason) in [
        ("/proc", Reason::Virtual),
        ("/run", Reason::Virtual),
        ("/run/media/u/BACKUP", Reason::External),
        ("/mnt/server", Reason::Remote),
        ("/mnt/ssh", Reason::Remote),
        ("/mnt/lun", Reason::Remote),
        ("/net", Reason::Automount),
        ("/snap/core/1", Reason::Image),
        ("/mnt/image", Reason::Image),
        ("/mnt/odd", Reason::UnknownDisk),
        ("/mnt/ntfs", Reason::Unqualified),
    ] {
        assert_eq!(*why(&plan, path), reason, "{path}");
    }

    // Only a skip that an ordinary scan can measure suggests its path.
    assert!(why(&plan, "/run/media/u/BACKUP").can_be_named());
    assert!(!why(&plan, "/net").can_be_named());
    assert!(!why(&plan, "/mnt/server").can_be_named());
}

/// The home filesystem counts wherever it is stored, unless another machine
/// serves it. So does the root filesystem.
#[test]
fn linux_home_and_root_outrank_the_kind_of_disk() {
    let text = "\
22 1 8:1 / / rw - ext4 /dev/sda1 rw
23 22 8:17 / /media/u/work rw - ext4 /dev/sdb1 rw
24 22 0:40 / /mnt/nfs rw - nfs4 server:/home rw
";
    let disks = Disks(&[("/dev/sda1", Disk::Unknown), ("/dev/sdb1", Disk::External)]);
    assert_eq!(
        roots(&linux(text, &disks, "/media/u/work/home/u")),
        ["/", "/media/u/work"]
    );

    let plan = linux(text, &disks, "/mnt/nfs/u");
    assert_eq!(roots(&plan), ["/"]);
    assert_eq!(*why(&plan, "/mnt/nfs"), Reason::Remote);
    assert_eq!(*why(&plan, "/media/u/work"), Reason::External);
}

/// A second mount of storage a root already shows is left out. A bind mount
/// of a directory that another mount hides is the only way to reach it, so
/// it stays.
#[test]
fn linux_repeated_mounts_are_left_out_unless_they_reveal_storage() {
    let plan = linux(
        "\
22 1 8:1 / / rw - ext4 /dev/sda1 rw
23 22 8:2 / /home rw - ext4 /dev/sda2 rw
24 22 8:1 /srv/www /var/www rw - ext4 /dev/sda1 rw
25 22 8:1 / /mnt/again rw - ext4 /dev/sda1 rw
26 22 8:1 /home /mnt/old-home rw - ext4 /dev/sda1 rw
27 22 8:2 /u/src /work rw - ext4 /dev/sda2 rw
28 22 8:1 /etc/app.conf /opt/app.conf rw - ext4 /dev/sda1 rw
",
        &INTERNAL,
        "/home/u",
    );
    assert_eq!(roots(&plan), ["/", "/home", "/mnt/old-home"]);

    for (path, at) in [
        ("/var/www", "/srv/www"),
        ("/mnt/again", "/"),
        ("/work", "/home/u/src"),
    ] {
        assert_eq!(*why(&plan, path), Reason::SameStorage(at.into()), "{path}");
    }

    assert_eq!(*why(&plan, "/opt/app.conf"), Reason::File);
}

/// Mounted Btrfs subvolumes are separate roots even when the top level is
/// mounted too, because a scan of the top level stops at each of them.
#[test]
fn linux_btrfs_subvolumes_stay_separate() {
    let plan = linux(
        "\
22 1 0:30 /@ / rw - btrfs /dev/nvme0n1p2 rw
23 22 0:30 /@home /home rw - btrfs /dev/nvme0n1p2 rw
24 22 0:30 / /mnt/pool rw - btrfs /dev/nvme0n1p2 rw
25 22 0:30 /@home /mnt/home-again rw - btrfs /dev/nvme0n1p2 rw
",
        &INTERNAL,
        "/home/u",
    );
    assert_eq!(roots(&plan), ["/", "/home", "/mnt/pool"]);
    assert_eq!(
        *why(&plan, "/mnt/home-again"),
        Reason::SameStorage("/home".into())
    );
}

/// The visible mount of a stack counts, and mounts below a hidden one are
/// unreachable.
#[test]
fn linux_hidden_mounts_are_reported() {
    let text = "\
22 1 8:1 / / rw - ext4 /dev/sda1 rw
23 22 8:2 / /data rw - ext4 /dev/sda2 rw
24 23 8:3 / /data/inner rw - ext4 /dev/sda3 rw
25 23 8:4 / /data rw - ext4 /dev/sda4 rw
";
    let mounts = table(text);
    let visible = |p: &str| scope::mount_at(&mounts, Path::new(p)).unwrap().id;
    assert_eq!(visible("/etc"), 22);
    assert_eq!(visible("/data"), 25);
    assert_eq!(visible("/data/inner"), 25);
    assert_eq!(visible("/database"), 22, "whole components only");

    let plan = linux(text, &INTERNAL, "/root");
    let planned: Vec<u64> = plan.roots.iter().map(|r| r.mount).collect();
    assert_eq!(planned, [22, 25]);
    assert_eq!(plan.skipped.len(), 2);
    assert!(plan.skipped.iter().all(|s| s.reason == Reason::Hidden));
}

/// In a container the root is an overlay, and the host's disk shows up only
/// through bind mounts. The plan must not pass for a full scan.
#[test]
fn linux_container_does_not_claim_the_root() {
    let plan = linux(
        "\
100 50 0:60 / / rw - overlay overlay rw,lowerdir=/l
101 100 0:61 / /proc rw - proc proc rw
102 100 8:1 /var/lib/docker/containers/x/resolv.conf /etc/resolv.conf rw - ext4 /dev/sda1 rw
103 100 8:1 /home/u/project /workspace rw - ext4 /dev/sda1 rw
",
        &INTERNAL,
        "/root",
    );
    assert_eq!(roots(&plan), ["/workspace"]);
    assert!(!plan.covers_root());
    assert_eq!(*why(&plan, "/"), Reason::Unqualified);
    assert_eq!(*why(&plan, "/etc/resolv.conf"), Reason::File);
}

#[test]
fn linux_zfs_is_shown_as_not_qualified() {
    let plan = linux(
        "\
22 1 0:30 / / rw - zfs rpool/ROOT/ubuntu rw
23 22 0:31 / /home rw - zfs rpool/USERDATA/home rw
",
        &INTERNAL,
        "/home/u",
    );
    assert!(plan.roots.is_empty() && !plan.covers_root());
    assert_eq!(*why(&plan, "/home"), Reason::Unqualified);
    assert!(why(&plan, "/home").can_be_named());
}

/// A table without a usable root plans nothing, and a mount that names
/// itself as its parent ends the walk.
#[test]
fn linux_odd_tables_end_without_a_guess() {
    let rootless = table("30 29 8:1 / /data rw - ext4 /dev/sda1 rw\n");
    assert!(scope::mount_at(&rootless, Path::new("/data")).is_none());
    let plan = scope::linux(&rootless, &INTERNAL, None);
    assert!(plan.roots.is_empty());
    assert_eq!(*why(&plan, "/data"), Reason::Hidden);

    let own_parent = table("22 22 8:1 / / rw - ext4 /dev/sda1 rw\n");
    assert_eq!(roots(&scope::linux(&own_parent, &INTERNAL, None)), ["/"]);
}

#[test]
fn a_replaced_or_missing_mount_is_noticed() {
    let before = linux(LAPTOP, &LAPTOP_DISKS, "/home/u");
    assert!(before.lost_in(&before).is_empty());

    let lost = |text: &str| -> Vec<PathBuf> {
        let later = linux(text, &LAPTOP_DISKS, "/home/u");
        before
            .lost_in(&later)
            .iter()
            .map(|r| r.path.clone())
            .collect()
    };

    let gone = LAPTOP.replace("30 22 8:1 / /mnt/data rw - ext4 /dev/sda1 rw\n", "");
    assert_eq!(lost(&gone), [Path::new("/mnt/data")]);
    // The same disk mounted again is another mount.
    assert_eq!(
        lost(&LAPTOP.replace("30 22 8:1", "99 22 8:1")),
        [Path::new("/mnt/data")]
    );
}

// ------------------------------------------------------------------ macOS

/// The volumes of an Apple silicon Mac with an external drive, a file
/// server, a simulator runtime, a disk image and a Nix volume.
const MAC: &[(&str, &str, &str, bool)] = &[
    ("/dev/disk3s1s1", "/", "apfs", true),
    ("devfs", "/dev", "devfs", true),
    ("/dev/disk3s6", "/System/Volumes/VM", "apfs", true),
    ("/dev/disk3s2", "/System/Volumes/Preboot", "apfs", true),
    ("/dev/disk3s4", "/System/Volumes/Update", "apfs", true),
    ("/dev/disk3s1", "/System/Volumes/Update/mnt1", "apfs", true),
    ("/dev/disk1s2", "/System/Volumes/xarts", "apfs", true),
    ("/dev/disk3s5", "/System/Volumes/Data", "apfs", true),
    (
        "map auto_home",
        "/System/Volumes/Data/home",
        "autofs",
        false,
    ),
    ("/dev/disk3s7", "/nix", "apfs", true),
    ("/dev/disk3s8", "/Volumes/Work", "apfs", true),
    ("/dev/disk6s1", "/Volumes/Backup", "apfs", true),
    ("/dev/disk7s1", "/Volumes/CARD", "exfat", true),
    ("//u@server/share", "/Volumes/share", "smbfs", false),
    (
        "/dev/disk5s1",
        "/Library/Developer/CoreSimulator/Volumes/iOS_23A",
        "apfs",
        true,
    ),
    (
        "com.apple.TimeMachine.2026-12-20.local@/dev/disk3s5",
        "/Volumes/snapshot",
        "apfs",
        true,
    ),
];

#[test]
fn macos_covers_the_startup_disk() {
    let plan = darwin(MAC, "/System/Volumes/Data");
    assert_eq!(
        roots(&plan),
        [
            "/",
            "/System/Volumes/Data",
            "/System/Volumes/Preboot",
            "/System/Volumes/Update",
            "/System/Volumes/VM",
            "/Volumes/Work",
            "/nix",
        ]
    );

    for (path, reason) in [
        ("/dev", Reason::Virtual),
        // The volume that the sealed snapshot at `/` was taken from.
        (
            "/System/Volumes/Update/mnt1",
            Reason::SameStorage("/".into()),
        ),
        ("/System/Volumes/xarts", Reason::OtherDisk),
        ("/System/Volumes/Data/home", Reason::Automount),
        ("/Volumes/Backup", Reason::External),
        ("/Volumes/CARD", Reason::External),
        ("/Volumes/share", Reason::Remote),
        ("/Volumes/snapshot", Reason::External),
        (
            "/Library/Developer/CoreSimulator/Volumes/iOS_23A",
            Reason::OtherDisk,
        ),
    ] {
        assert_eq!(*why(&plan, path), reason, "{path}");
    }
}

#[test]
fn macos_home_on_another_volume_is_covered_unless_remote() {
    let plan = darwin(MAC, "/Volumes/Backup");
    assert!(roots(&plan).contains(&"/Volumes/Backup".to_owned()));

    let plan = darwin(MAC, "/Volumes/share");
    assert_eq!(*why(&plan, "/Volumes/share"), Reason::Remote);
}

/// Without a readable startup disk nothing but the pinned volumes can be
/// tied to it.
#[test]
fn macos_unknown_startup_disk_covers_nothing_else() {
    let plan = darwin(
        &[
            ("root_device", "/", "apfs", true),
            ("/dev/disk3s5", "/System/Volumes/Data", "apfs", true),
        ],
        "/elsewhere",
    );
    assert!(plan.roots.is_empty() && !plan.covers_root());
    assert_eq!(*why(&plan, "/"), Reason::UnknownDisk);
    assert_eq!(*why(&plan, "/System/Volumes/Data"), Reason::OtherDisk);
}

// ------------------------------------------- What the planned roots count

/// `/Users` is a firmlink into the Data volume: one directory with two
/// paths, on a volume that reports the system volume's device. Its files
/// count once, under `/Users`, and the Data root adds only the rest.
#[test]
fn macos_plan_counts_firmlinked_data_once() {
    let plan = darwin(
        &[
            ("/dev/disk3s1s1", "/", "apfs", true),
            ("/dev/disk3s5", "/System/Volumes/Data", "apfs", true),
            ("/dev/disk3s6", "/System/Volumes/VM", "apfs", true),
            ("/dev/disk6s1", "/Volumes/Backup", "apfs", true),
        ],
        "/System/Volumes/Data",
    );

    for workers in [1, 2, 8] {
        let fs = MemFs::new();
        fs.file("/System/Library/kernel", 1, 1 << 12);
        fs.mount_same_device("/System/Volumes/Data");
        fs.file("/System/Volumes/Data/Users/u/movie", 1, 1 << 20);
        fs.file("/System/Volumes/Data/.Spotlight-V100/index", 1, 1 << 16);
        fs.link("/System/Volumes/Data/Users", "/Users");
        fs.mount("/System/Volumes/VM", 7);
        fs.file("/System/Volumes/VM/swapfile0", 1, 1 << 24);
        fs.mount("/Volumes/Backup", 9);
        fs.file("/Volumes/Backup/old", 1, 1 << 30);
        let r = scan(fs, &plan, workers);

        assert_eq!(statuses(&r), [RootStatus::Scanned; 3], "{workers} workers");
        assert_eq!(
            r.totals().unique,
            (1 << 12) + (1 << 20) + (1 << 16) + (1 << 24)
        );
        assert_eq!(at(&r, "/Users"), (State::Scanned, 1 << 20));
        assert_eq!(
            at(&r, "/System/Volumes/Data/Users"),
            (State::AlreadyVisited, 0)
        );
        assert_eq!(at(&r, "/Volumes/Backup").0, State::OtherFs);
        assert!(r.complete() && plan.unexplained(&r).is_empty());
    }
}

/// Nested filesystems, a bind mount and a hidden directory: each byte of
/// the planned filesystems once, and none of the rest.
#[test]
fn linux_plan_counts_each_filesystem_once() {
    let plan = linux(
        "\
22 1 8:1 / / rw - ext4 /dev/sda1 rw
23 22 8:2 / /home rw - ext4 /dev/sda2 rw
24 23 8:3 / /home/u/big rw - ext4 /dev/sda3 rw
25 22 8:1 /srv/www /var/www rw - ext4 /dev/sda1 rw
26 22 8:17 / /media/usb rw - ext4 /dev/sdb1 rw
",
        &Disks(&[("/dev/sdb1", Disk::External)]),
        "/home/u",
    );
    assert_eq!(roots(&plan), ["/", "/home", "/home/u/big"]);

    let build = || {
        let fs = MemFs::new();
        fs.file("/srv/www/site", 1, 1 << 12);
        fs.mount_same_device("/var/www");
        fs.mount("/home", 2);
        fs.file("/home/u/notes", 1, 1 << 14);
        fs.mount("/home/u/big", 3);
        fs.file("/home/u/big/disk.img", 1, 1 << 22);
        fs.mount("/media/usb", 4);
        fs.file("/media/usb/backup", 1, 1 << 30);
        fs
    };

    for workers in [1, 2, 8] {
        let r = scan(build(), &plan, workers);
        assert_eq!(statuses(&r), [RootStatus::Scanned; 3], "{workers} workers");
        assert_eq!(r.totals().unique, (1 << 12) + (1 << 14) + (1 << 22));
        assert!(r.complete() && plan.unexplained(&r).is_empty());

        // One disk fails, another is gone: neither hides the others, and
        // neither passes for an empty filesystem.
        let fs = build();
        fs.fail_open("/home", libc::EIO);
        fs.remove("/home/u/big");
        let r = scan(fs, &plan, workers);
        assert_eq!(
            statuses(&r),
            [
                RootStatus::Scanned,
                RootStatus::Scanned,
                RootStatus::Missing
            ]
        );
        assert_eq!(at(&r, "/home").0, State::Unreadable);
        assert_eq!(r.totals().unique, 1 << 12);
        assert!(!r.complete());
    }
}

/// A Btrfs subvolume or snapshot without a mount of its own stops the scan
/// but is in no mount table. The scanner calls the result complete, because
/// it did all it was asked to. The plan must point the gap out.
#[test]
fn linux_unmounted_subvolumes_are_disclosed() {
    let plan = linux(
        "\
22 1 0:30 /@ / rw - btrfs /dev/sda1 rw
23 22 0:30 /@home /home rw - btrfs /dev/sda1 rw
",
        &INTERNAL,
        "/home/u",
    );
    let fs = MemFs::new();
    fs.file("/etc/hosts", 1, 1 << 12);
    fs.mount("/home", 2);
    fs.file("/home/u/notes", 1, 1 << 14);
    fs.mount("/home/u/nested", 3);
    fs.file("/home/u/nested/big", 1, 1 << 30);
    fs.mount("/.snapshots/1", 4);
    let r = scan(fs, &plan, 2);

    assert_eq!(r.totals().unique, (1 << 12) + (1 << 14));
    assert!(r.complete());
    assert_eq!(
        plan.unexplained(&r),
        [Path::new("/.snapshots/1"), Path::new("/home/u/nested")]
    );
}

// ----------------------------------------------------------------- Native

/// This host's own plan. Every root is an existing directory that no other
/// root repeats, and planning mounts nothing. Distinct identities matter on
/// macOS, where `/` and the Data volume report one device: the scanner would
/// drop the second of two equal roots as a duplicate.
#[test]
fn native_plan_is_local_and_distinct() {
    use std::os::unix::fs::MetadataExt;

    let home = native::home();
    let plan = native::plan(home.as_deref()).unwrap();
    let mut seen = BTreeSet::new();
    println!("{plan:#?}");

    for root in &plan.roots {
        let m = std::fs::symlink_metadata(&root.path).unwrap();
        println!("{} {}:{}", root.path.display(), m.dev(), m.ino());
        assert!(m.is_dir(), "{root:?}");
        assert!(root.device.starts_with("/dev/"), "{root:?}");
        assert!(seen.insert((m.dev(), m.ino())), "{root:?} repeats a root");
    }

    assert_eq!(native::plan(home.as_deref()).unwrap(), plan);

    // Every supported Mac starts from a volume group: the sealed system at
    // `/` and the Data volume behind its firmlinks.
    #[cfg(target_os = "macos")]
    {
        let paths = roots(&plan);
        assert_eq!(paths[0], "/");
        assert!(paths.contains(&"/System/Volumes/Data".to_owned()));
    }

    // The table alone must name the mount the kernel reports for a path.
    #[cfg(target_os = "linux")]
    for root in &plan.roots {
        let kernel = sweep::platform::linux::mounts::volume_of(&root.path).unwrap();
        assert_eq!(kernel.mount_point, root.path);
        assert_eq!(kernel.device, root.device);
        assert_eq!(kernel.fs_type, root.fs_type);
        assert!(kernel.local);
    }
}

/// Disks are told apart by where sysfs places them. The tree below stands
/// in for `/sys`.
#[cfg(target_os = "linux")]
#[test]
fn linux_disks_are_classified_from_sysfs() {
    use native::linux::disk;
    use std::fs;
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let sys = fs::canonicalize(dir.path()).unwrap();
    fs::create_dir_all(sys.join("dev/block")).unwrap();

    let add = |number: &str, node: &str, files: &[(&str, &str)]| {
        let node = sys.join("devices").join(node);
        fs::create_dir_all(&node).unwrap();

        for (name, value) in files {
            let file = node.join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, format!("{value}\n")).unwrap();
        }

        symlink(&node, sys.join("dev/block").join(number)).unwrap();
    };

    let stack = |volume: &str, below: &[&str]| {
        let slaves = sys.join("devices").join(volume).join("slaves");
        fs::create_dir_all(&slaves).unwrap();

        for b in below {
            let node = sys.join("devices").join(b);
            symlink(&node, slaves.join(node.file_name().unwrap())).unwrap();
        }
    };

    let nvme = "pci0000:00/0000:00:1d.0/nvme/nvme0/nvme0n1";
    let usb = "pci0000:00/0000:00:14.0/usb2/2-1/host1/target1:0:0/block/sdb";
    add("259:0", nvme, &[("removable", "0")]);
    add("259:2", &format!("{nvme}/nvme0n1p2"), &[("partition", "2")]);
    add("8:16", usb, &[("removable", "0")]);
    add("8:17", &format!("{usb}/sdb1"), &[("partition", "1")]);
    add("8:32", "pci0/ata3/block/sdc", &[("removable", "1")]);
    add(
        "179:0",
        "platform/mmc_host/mmc0/block/mmcblk0",
        &[("removable", "0"), ("device/type", "SD")],
    );
    add(
        "179:8",
        "platform/mmc_host/mmc1/block/mmcblk1",
        &[("removable", "0"), ("device/type", "MMC")],
    );
    add("8:48", "platform/host3/session1/target3:0:0/block/sdd", &[]);
    add("43:0", "virtual/block/nbd0", &[]);
    add("7:0", "virtual/block/loop0", &[]);
    add("251:0", "virtual/block/zram0", &[]);

    for (number, node, below) in [
        ("253:0", "virtual/block/dm-0", &[nvme][..]),
        ("253:1", "virtual/block/dm-1", &["virtual/block/dm-0"]),
        ("253:2", "virtual/block/dm-2", &[nvme, usb]),
        ("253:3", "virtual/block/dm-3", &["virtual/block/loop0"]),
        ("9:0", "virtual/block/md0", &[usb, "virtual/block/loop0"]),
    ] {
        add(number, node, &[]);
        stack(node, below);
    }

    for ((major, minor), kind) in [
        ((259, 0), Disk::Internal),
        ((259, 2), Disk::Internal),
        ((8, 16), Disk::External),
        ((8, 17), Disk::External),
        ((8, 32), Disk::External),
        ((179, 0), Disk::External),
        ((179, 8), Disk::Internal),
        ((8, 48), Disk::Network),
        ((43, 0), Disk::Network),
        ((7, 0), Disk::Image),
        ((251, 0), Disk::Unknown),
        ((253, 0), Disk::Internal),
        ((253, 1), Disk::Internal),
        ((253, 2), Disk::External),
        ((253, 3), Disk::Image),
        ((9, 0), Disk::Unknown),
        ((1, 1), Disk::Unknown),
    ] {
        assert_eq!(disk(&sys, major, minor), kind, "{major}:{minor}");
    }
}
