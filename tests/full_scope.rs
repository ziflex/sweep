//! The scope rules of the full local scan study (SCOPE.2, issue #59), from
//! synthetic mount tables of both systems, and what a scan of the planned
//! roots then counts. The native cases read this host's mount table and
//! scan nothing. Rules and evidence: docs/research/full-scan/README.md.
#![cfg(any(target_os = "macos", target_os = "linux"))]
// Tests must create fixtures; the read-only guard applies to library code.
#![allow(clippy::disallowed_methods)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use sweep::platform::mountinfo::{self, Mount};
use sweep::platform::{FsError, SysOp, Volume};
use sweep::scanner::{CancelToken, Engine, ScanOptions};
use sweep::storage::{AllocId, RootStatus, ScanResult, State};
use sweep::testkit::MemFs;

use scope::{Disk, Facts, Look, Plan, Reason};

// The prototype's own sources.
#[path = "../examples/full_scan/evidence.rs"]
mod evidence;
#[path = "../examples/full_scan/home.rs"]
mod home;
#[path = "../examples/full_scan/names.rs"]
mod names;
#[path = "../examples/full_scan/native.rs"]
mod native;
#[path = "../examples/full_scan/pass.rs"]
mod pass;
#[path = "../examples/full_scan/plan.rs"]
mod plan;
// No single target uses all of it.
#[allow(dead_code)]
#[path = "../examples/full_scan/scope.rs"]
mod scope;
#[path = "../examples/full_scan/text.rs"]
mod text;

// Tests of the walk to the home directory, what it shares with the choice of
// roots, the text, the checked passes and roots that share a directory.
#[path = "full_scope/alias.rs"]
mod alias;
#[path = "full_scope/guard.rs"]
mod guard;
#[path = "full_scope/home.rs"]
mod home_walk;
#[path = "full_scope/output.rs"]
mod output;
#[path = "full_scope/passes.rs"]
mod passes;
#[path = "full_scope/spelling.rs"]
mod spelling;

/// Disks by device path. Anything not listed is internal. A mount point is
/// examined only when its disk may hold a root.
struct Disks(&'static [(&'static str, Disk)]);

impl Facts for Disks {
    fn disk(&self, mount: &Mount) -> Disk {
        assert_known(mount);
        self.0
            .iter()
            .find(|(source, _)| source.as_bytes() == mount.source)
            .map_or(Disk::Internal, |(_, disk)| *disk)
    }

    fn look(&self, mount: &Mount) -> Look {
        let disk = self.disk(mount);
        assert!(
            matches!(disk, Disk::Internal | Disk::External),
            "looked at a mount on a disk that is {disk:?}"
        );

        if mount.mount_point.ends_with(b".conf") {
            Look::File
        } else {
            Look::Dir(object(mount.id))
        }
    }
}

fn object(ino: u64) -> AllocId {
    AllocId {
        dev: 1,
        ino,
        btime: 1,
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

    let look = |v: &Volume| {
        assert!(v.local && v.fs_type == "apfs", "looked at {v:?}");
        Look::Dir(object(v.mount_point.as_os_str().len() as u64))
    };

    let plan = scope::darwin(&volumes, look, Some(Path::new(home)));
    assert_eq!(plan.roots.len() + plan.skipped.len(), volumes.len());

    volumes.reverse();
    assert_eq!(scope::darwin(&volumes, look, Some(Path::new(home))), plan);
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

/// One ext4 mount as ordinary storage, as the home filesystem and as the
/// startup filesystem. Home and startup excuse an external disk and nothing
/// else. An unidentified disk is left out in every role, with its reason.
/// `linux` repeats each case with the table reversed, and `Disks` fails on a
/// lookup inside a mount that the disk already rules out.
#[test]
fn linux_disk_decides_before_the_home_and_startup_exception() {
    const STARTUP: &str = "\
22 1 8:1 / / rw - ext4 /dev/case rw
23 22 8:2 / /home rw - ext4 /dev/sda2 rw
";
    const ELSEWHERE: &str = "\
22 1 8:2 / / rw - ext4 /dev/sda2 rw
23 22 8:1 / /data rw - ext4 /dev/case rw
";
    let cases: [(Disks, Option<Reason>, Option<Reason>); 5] = [
        (Disks(&[("/dev/case", Disk::Internal)]), None, None),
        (
            Disks(&[("/dev/case", Disk::External)]),
            Some(Reason::External),
            None,
        ),
        // NBD, or a disk behind iSCSI.
        (
            Disks(&[("/dev/case", Disk::Network)]),
            Some(Reason::Remote),
            Some(Reason::Remote),
        ),
        // A loop device.
        (
            Disks(&[("/dev/case", Disk::Image)]),
            Some(Reason::Image),
            Some(Reason::Image),
        ),
        (
            Disks(&[("/dev/case", Disk::Unknown)]),
            Some(Reason::UnknownDisk),
            Some(Reason::UnknownDisk),
        ),
    ];

    for (disks, ordinary, pinned) in cases {
        for (role, text, home, at, reason) in [
            ("storage", ELSEWHERE, "/root", "/data", &ordinary),
            ("home", ELSEWHERE, "/data/u", "/data", &pinned),
            ("startup", STARTUP, "/home/u", "/", &pinned),
        ] {
            let plan = linux(text, &disks, home);
            let skipped: Vec<(&Path, &Reason)> = plan
                .skipped
                .iter()
                .map(|s| (s.path.as_path(), &s.reason))
                .collect();
            let expected: Vec<(&Path, &Reason)> =
                reason.iter().map(|r| (Path::new(at), r)).collect();
            let case = format!("{:?} as {role}", disks.0);
            assert_eq!(skipped, expected, "{case}");

            let included = reason.is_none();
            assert_eq!(roots(&plan).contains(&at.to_owned()), included, "{case}");
            assert_eq!(plan.roots.len(), 1 + usize::from(included), "{case}");

            // An omitted startup or home filesystem is announced.
            assert_eq!(plan.covers_root(), role != "startup" || included, "{case}");
            assert_eq!(
                plan.leaves_out_home(),
                role == "home" && !included,
                "{case}"
            );
        }
    }
}

/// The type of a network mount decides alone, whatever lives there.
/// `Disks` fails if it is asked anything about one.
#[test]
fn linux_home_on_a_server_is_left_out_and_announced() {
    let text = "\
22 1 8:1 / / rw - ext4 /dev/sda1 rw
24 22 0:40 / /mnt/nfs rw - nfs4 server:/home rw
";
    let plan = linux(text, &INTERNAL, "/mnt/nfs/u");
    assert_eq!(roots(&plan), ["/"]);
    assert_eq!(*why(&plan, "/mnt/nfs"), Reason::Remote);
    assert!(plan.covers_root() && plan.leaves_out_home());
}

/// A mount point that could not be examined is not a mounted file. Its
/// reason says what failed, the plan is uncertain, and the readable
/// directory next to it is still planned.
#[test]
fn a_failed_observation_is_neither_a_file_nor_a_directory() {
    struct Failing(FsError);

    impl Facts for Failing {
        fn disk(&self, _: &Mount) -> Disk {
            Disk::Internal
        }

        fn look(&self, mount: &Mount) -> Look {
            match mount.mount_point.as_slice() {
                b"/file" => Look::File,
                b"/failed" => Look::Failed(self.0),
                _ => Look::Dir(object(mount.id)),
            }
        }
    }

    let mounts = table(
        "\
22 1 8:1 / / rw - ext4 /dev/sda1 rw
23 22 8:1 /etc/app.conf /file rw - ext4 /dev/sda1 rw
24 22 8:2 / /failed rw - ext4 /dev/sda2 rw
25 22 8:3 / /readable rw - ext4 /dev/sda3 rw
",
    );
    let volume = |at: &str, slice: &str| Volume {
        mount_point: at.into(),
        device: format!("/dev/disk3s{slice}"),
        fs_type: "apfs".into(),
        local: true,
        ..Volume::default()
    };
    let volumes = [
        volume("/", "1s1"),
        volume("/failed", "2"),
        volume("/readable", "3"),
    ];

    for (error, text) in [
        (
            FsError::os(SysOp::Lstat, libc::EACCES),
            "could not be examined: permission denied",
        ),
        (
            FsError::os(SysOp::Lstat, libc::EPERM),
            "could not be examined: operation not permitted",
        ),
        (
            FsError::os(SysOp::Lstat, libc::ENOENT),
            "disappeared while it was examined",
        ),
        (
            FsError::identity_changed(),
            "replaced while it was examined",
        ),
        (
            FsError::os(SysOp::Lstat, libc::EIO),
            "could not be examined: input/output error",
        ),
    ] {
        let linux = scope::linux(&mounts, &Failing(error), None);
        assert_eq!(*why(&linux, "/file"), Reason::File);

        let look = |v: &Volume| match v.mount_point.to_str() {
            Some("/failed") => Look::Failed(error),
            _ => Look::Dir(object(1)),
        };
        let darwin = scope::darwin(&volumes, look, None);

        for plan in [linux, darwin] {
            assert_eq!(roots(&plan), ["/", "/readable"], "{text}");
            assert_eq!(*why(&plan, "/failed"), Reason::Unseen(error));
            assert_eq!(why(&plan, "/failed").to_string(), text);
            assert_eq!(plan.unseen(), 1);
        }
    }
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
        ("/Volumes/Backup", Reason::OtherDisk),
        ("/Volumes/CARD", Reason::OtherDisk),
        ("/Volumes/share", Reason::Remote),
        ("/Volumes/snapshot", Reason::OtherDisk),
        (
            "/Library/Developer/CoreSimulator/Volumes/iOS_23A",
            Reason::OtherDisk,
        ),
    ] {
        assert_eq!(*why(&plan, path), reason, "{path}");
    }
}

/// The volume list does not tell an external drive from a mounted disk
/// image, and an image must never be included. A home on either is left out
/// and announced.
#[test]
fn macos_home_on_another_disk_is_left_out_and_announced() {
    assert!(!darwin(MAC, "/System/Volumes/Data").leaves_out_home());
    assert!(!darwin(MAC, "/Volumes/Work").leaves_out_home());

    for (home, reason) in [
        ("/Volumes/Backup", Reason::OtherDisk),
        (
            "/Library/Developer/CoreSimulator/Volumes/iOS_23A",
            Reason::OtherDisk,
        ),
        ("/Volumes/share", Reason::Remote),
    ] {
        let plan = darwin(MAC, home);
        assert_eq!(*why(&plan, home), reason, "{home}");
        assert!(plan.leaves_out_home() && plan.covers_root(), "{home}");
    }
}

/// Without a readable startup disk no volume can be tied to it.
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

    let home = std::env::var_os("HOME");
    let planned = native::plan(home.as_deref()).unwrap();
    let plan = &planned.plan;
    let mut seen = BTreeSet::new();
    println!("{planned:#?}");

    for root in &plan.roots {
        let m = std::fs::symlink_metadata(&root.path).unwrap();
        println!("{} {}:{}", root.path.display(), m.dev(), m.ino());
        assert!(m.is_dir(), "{root:?}");
        assert!(root.device.starts_with("/dev/"), "{root:?}");
        assert!(seen.insert((m.dev(), m.ino())), "{root:?} repeats a root");
    }

    assert_eq!(native::plan(home.as_deref()).unwrap(), planned);

    // Every supported Mac starts from a volume group: the sealed system at
    // `/` and the Data volume behind its firmlinks.
    #[cfg(target_os = "macos")]
    {
        let paths = roots(plan);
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

/// The native observation of a mount point keeps its failures apart. The
/// mounted file is `DIR/tree/leaf` of the mount fixtures (`tests/linux.rs`).
#[cfg(target_os = "linux")]
#[test]
fn linux_mount_points_are_examined_without_a_guess() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;
    use sweep::platform::linux::Linux;
    use sweep::platform::{ErrClass, Provider};

    let files = Linux::new().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    let id = files.lstat_with_mount(base).unwrap().1.unwrap();

    let examine = |point: &Path, id: u64| {
        let mut mount = table("22 1 8:1 / / rw - ext4 /dev/sda1 rw\n").remove(0);
        mount.mount_point = point.as_os_str().as_bytes().to_vec();
        mount.id = id;
        native::linux::examine(&files, &mount)
    };

    let failure = |look: Look| match look {
        Look::Failed(e) => e.class,
        other => panic!("{other:?}"),
    };

    let meta = files.lstat(base).unwrap();
    assert_eq!(
        examine(base, id),
        Look::Dir(AllocId {
            dev: meta.dev,
            ino: meta.ino,
            btime: meta.btime
        })
    );
    assert_eq!(failure(examine(base, id + 1)), ErrClass::Changed);
    assert_eq!(
        failure(examine(&base.join("missing"), id)),
        ErrClass::Vanished
    );

    std::os::unix::fs::symlink("/", base.join("link")).unwrap();
    assert_eq!(failure(examine(&base.join("link"), id)), ErrClass::Changed);

    if rustix::process::geteuid().is_root() {
        eprintln!("skipping: running as root, which bypasses permission checks");
        return;
    }

    let closed = base.join("closed");
    std::fs::create_dir_all(closed.join("point")).unwrap();
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o000)).unwrap();
    let denied = examine(&closed.join("point"), id);
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(failure(denied), ErrClass::Permission);
}

/// A synthetic `/sys`. The kernel gives every whole disk a `removable` file
/// and a `slaves` directory, which is empty unless other disks are below it.
#[cfg(target_os = "linux")]
struct Sysfs {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

#[cfg(target_os = "linux")]
impl Sysfs {
    fn new() -> Sysfs {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::create_dir_all(root.join("dev/block")).unwrap();
        Sysfs { _dir: dir, root }
    }

    fn node(&self, node: &str) -> PathBuf {
        self.root.join("devices").join(node)
    }

    fn write(&self, file: &str, value: &str) {
        let file = self.node(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, format!("{value}\n")).unwrap();
    }

    fn number(&self, number: &str, node: &str) {
        let link = self.root.join("dev/block").join(number);
        std::os::unix::fs::symlink(self.node(node), link).unwrap();
    }

    /// A whole disk, built from the disks `below` it.
    fn disk(&self, number: &str, node: &str, below: &[&str]) {
        self.write(&format!("{node}/removable"), "0");
        std::fs::create_dir(self.node(node).join("slaves")).unwrap();

        for b in below {
            self.member(node, b);
        }

        self.number(number, node);
    }

    fn member(&self, node: &str, below: &str) {
        let name = Path::new(below).file_name().unwrap();
        let link = self.node(node).join("slaves").join(name);
        std::os::unix::fs::symlink(self.node(below), link).unwrap();
    }

    fn partition(&self, number: &str, node: &str) {
        self.write(&format!("{node}/partition"), "1");
        self.number(number, node);
    }

    fn classify(&self, major: u32, minor: u32) -> Disk {
        native::linux::disk(&self.root, major, minor)
    }
}

#[cfg(target_os = "linux")]
const NVME: &str = "pci0000:00/0000:00:1d.0/nvme/nvme0/nvme0n1";

/// Disks are told apart by where sysfs places them.
#[cfg(target_os = "linux")]
#[test]
fn linux_disks_are_classified_from_sysfs() {
    let usb = "pci0000:00/0000:00:14.0/usb2/2-1/host1/target1:0:0/block/sdb";
    let sys = Sysfs::new();
    sys.disk("259:0", NVME, &[]);
    sys.partition("259:2", &format!("{NVME}/nvme0n1p2"));
    sys.disk("8:16", usb, &[]);
    sys.partition("8:17", &format!("{usb}/sdb1"));
    sys.disk("8:32", "pci0/ata3/block/sdc", &[]);
    sys.write("pci0/ata3/block/sdc/removable", "1");
    sys.disk("179:0", "platform/mmc_host/mmc0/block/mmcblk0", &[]);
    sys.write("platform/mmc_host/mmc0/block/mmcblk0/device/type", "SD");
    sys.disk("179:8", "platform/mmc_host/mmc1/block/mmcblk1", &[]);
    sys.write("platform/mmc_host/mmc1/block/mmcblk1/device/type", "MMC");
    sys.disk("8:48", "platform/host3/session1/target3:0:0/block/sdd", &[]);
    sys.disk("43:0", "virtual/block/nbd0", &[]);
    sys.disk("7:0", "virtual/block/loop0", &[]);
    sys.disk("251:0", "virtual/block/zram0", &[]);
    sys.disk("253:0", "virtual/block/dm-0", &[NVME]);
    sys.disk("253:1", "virtual/block/dm-1", &["virtual/block/dm-0"]);
    sys.disk("253:2", "virtual/block/dm-2", &[NVME, usb]);
    sys.disk("253:3", "virtual/block/dm-3", &["virtual/block/loop0"]);
    sys.disk("9:0", "virtual/block/md0", &[usb, "virtual/block/loop0"]);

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
        assert_eq!(sys.classify(major, minor), kind, "{major}:{minor}");
    }
}

/// `dm-0` over an NVMe disk and a network disk, and `dm-1` on top of it.
/// Every way to lose sight of a disk leaves both unidentified, whatever the
/// remaining disks say.
#[cfg(target_os = "linux")]
#[test]
fn linux_incomplete_disk_evidence_is_unknown() {
    use std::fs;

    const NBD: &str = "virtual/block/nbd0";
    const VOLUME: &str = "virtual/block/dm-0";

    type Break = fn(&Sysfs);

    let build = |below: &[&str]| {
        let sys = Sysfs::new();
        sys.disk("259:0", NVME, &[]);
        sys.disk("43:0", NBD, &[]);
        sys.disk("253:0", VOLUME, below);
        sys.disk("253:1", "virtual/block/dm-1", &[VOLUME]);
        sys
    };

    for (below, kind) in [
        (&[NVME, NBD][..], Disk::Network),
        (&[NBD, NVME], Disk::Network),
        (&[NVME], Disk::Internal),
    ] {
        let sys = build(below);
        assert_eq!(sys.classify(253, 0), kind, "{below:?}");
        assert_eq!(sys.classify(253, 1), kind, "{below:?}, nested");
    }

    let breaks: [(&str, &[&str], Break); 7] = [
        ("the second member leads nowhere", &[NVME, NBD], |sys| {
            fs::remove_dir_all(sys.node(NBD)).unwrap();
        }),
        ("the first member leads nowhere", &[NBD, NVME], |sys| {
            fs::remove_dir_all(sys.node(NBD)).unwrap();
        }),
        ("a member is a link to itself", &[NVME], |sys| {
            let link = sys.node(VOLUME).join("slaves/odd");
            std::os::unix::fs::symlink("odd", link).unwrap();
        }),
        ("no list of members", &[NVME], |sys| {
            fs::remove_dir_all(sys.node(VOLUME).join("slaves")).unwrap();
        }),
        ("the list cannot be read", &[NVME], |sys| {
            let list = sys.node(VOLUME).join("slaves");
            fs::remove_dir_all(&list).unwrap();
            fs::write(list, "").unwrap();
        }),
        ("no list below a member", &[NVME], |sys| {
            fs::remove_dir(sys.node(NVME).join("slaves")).unwrap();
        }),
        ("a member does not say if it is removable", &[NVME], |sys| {
            fs::remove_file(sys.node(NVME).join("removable")).unwrap();
        }),
    ];

    for (case, below, fail) in breaks {
        let sys = build(below);
        fail(&sys);
        assert_eq!(sys.classify(253, 0), Disk::Unknown, "{case}");
        assert_eq!(sys.classify(253, 1), Disk::Unknown, "{case}, nested");
        unidentified_in_every_role(&sys, case);
    }
}

/// Plans `253:0` as ordinary storage, as the home filesystem and as the
/// startup filesystem. Its mount point is never examined.
#[cfg(target_os = "linux")]
fn unidentified_in_every_role(sys: &Sysfs, case: &str) {
    struct Native<'a>(&'a Sysfs);

    impl Facts for Native<'_> {
        fn disk(&self, mount: &Mount) -> Disk {
            self.0.classify(mount.major, mount.minor)
        }

        fn look(&self, mount: &Mount) -> Look {
            assert_ne!(mount.major, 253, "looked at an unidentified disk");
            Look::Dir(object(mount.id))
        }
    }

    sys.disk("259:9", "pci0/nvme/nvme9/nvme9n1", &[]);

    for (role, startup, other, home) in [
        ("ordinary", "259:9", "253:0", "/root"),
        ("home", "259:9", "253:0", "/data/u"),
        ("startup", "253:0", "259:9", "/data/u"),
    ] {
        let mounts = table(&format!(
            "22 1 {startup} / / rw - ext4 /dev/a rw\n23 22 {other} / /data rw - ext4 /dev/b rw\n"
        ));
        let plan = scope::linux(&mounts, &Native(sys), Some(Path::new(home)));

        let (kept, left_out) = match role {
            "startup" => ("/data", "/"),
            _ => ("/", "/data"),
        };

        assert_eq!(roots(&plan), [kept], "{case}, {role}");
        assert_eq!(*why(&plan, left_out), Reason::UnknownDisk, "{case}, {role}");
        assert_eq!(plan.covers_root(), role != "startup", "{case}, {role}");
        assert_eq!(plan.leaves_out_home(), role == "home", "{case}, {role}");
    }
}

/// A Btrfs mount names its disk only by a device node. The search for that
/// node stays inside `/dev`, wherever its name leads.
#[cfg(target_os = "linux")]
#[test]
fn linux_device_nodes_are_found_only_below_dev() {
    use std::os::unix::ffi::OsStrExt;

    let dir = tempfile::tempdir().unwrap();

    let source = |path: &Path| {
        let mut mount = table("22 1 0:30 / / rw - btrfs /dev/x rw\n").remove(0);
        mount.source = path.as_os_str().as_bytes().to_vec();
        native::linux::device(&mount)
    };

    assert_eq!(source(&Path::new("/dev/..").join(dir.path())), None);
    assert_eq!(source(dir.path()), None);
    assert_eq!(source(Path::new("/dev/null")), None, "not a disk");

    let numbers = |name: &std::ffi::OsStr| {
        let text = std::fs::read_to_string(Path::new("/sys/block").join(name).join("dev")).ok()?;
        let (major, minor) = text.trim().split_once(':')?;
        Some((major.parse().ok()?, minor.parse().ok()?))
    };

    for entry in std::fs::read_dir("/sys/block").into_iter().flatten() {
        let name = entry.unwrap().file_name();
        let node = Path::new("/dev").join(&name);

        // A container can see a disk in sysfs without having its node.
        if node.exists() {
            assert_eq!(source(&node), numbers(&name), "{name:?}");
        }
    }
}
