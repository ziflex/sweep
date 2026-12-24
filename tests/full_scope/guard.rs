//! Finding home and choosing roots obey the same rules. Storage that a plan
//! leaves out is not entered on the way to home either, in the preview, in
//! the list of paths and in each plan around both passes of a scan.

use super::home_walk::{Entry, Names};
use super::passes::{Points, run_plan};
use super::{Disk, Facts, Look, Mount, Reason, output, roots, table, why};
use crate::home::Unknown;
use crate::pass::Outcome;
use crate::plan::{self, Planned};
use crate::text;
use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use sweep::scanner::Engine;
use sweep::testkit::MemFs;

const HOME_MOUNT: u64 = 23;

/// A startup disk, `/home` as given, a second internal disk and a USB drive
/// that has nothing to do with home.
fn mounts(home: &str) -> Vec<Mount> {
    table(&format!(
        "\
22 1 8:1 / / rw - ext4 /dev/sda1 rw
{HOME_MOUNT} 22 {home}
24 22 8:2 / /data rw - ext4 /dev/sda2 rw
25 22 8:17 / /media/usb rw - ext4 /dev/sdb1 rw
"
    ))
}

const EXT4: &str = "8:3 / /home rw - ext4 /dev/case rw";

/// Every way to name the same home. The last one is the mount point itself.
const HOMES: [&str; 6] = [
    "/home/u",
    "/me",
    "/users/u",
    "/srv/up",
    "/data/../home/u",
    "/home",
];

fn names() -> Names {
    Names::new(&[
        ("/me", Entry::Link("home/u")),
        ("/users", Entry::Link("/home")),
        ("/srv/up", Entry::Link("../home/u")),
    ])
}

/// Facts about the mounts above that record every question. Only the disk
/// behind `/home` varies.
struct Recorded<'a> {
    points: Points<'a>,
    home: Cell<Disk>,
    asked: RefCell<Vec<u64>>,
    looked: RefCell<Vec<PathBuf>>,
}

impl Recorded<'_> {
    fn new(fs: &MemFs, home: Disk) -> Recorded<'_> {
        Recorded {
            points: Points(fs),
            home: Cell::new(home),
            asked: RefCell::default(),
            looked: RefCell::default(),
        }
    }
}

impl Facts for Recorded<'_> {
    fn disk(&self, mount: &Mount) -> Disk {
        self.asked.borrow_mut().push(mount.id);

        match mount.id {
            HOME_MOUNT => self.home.get(),
            25 => Disk::External,
            _ => Disk::Internal,
        }
    }

    fn look(&self, mount: &Mount) -> Look {
        let at = Path::new(OsStr::from_bytes(&mount.mount_point));
        self.looked.borrow_mut().push(at.to_path_buf());
        self.points.look(mount)
    }
}

fn storage() -> Arc<MemFs> {
    let fs = Arc::new(MemFs::new());
    fs.file("/etc/hosts", 1, 1 << 12);
    fs.mount("/home", 2);
    fs.file("/home/u/notes", 1, 1 << 13);
    fs.mount("/data", 3);
    fs.file("/data/film", 1, 1 << 14);
    fs.mount("/media/usb", 4);
    fs.file("/media/usb/backup", 1, 1 << 20);
    fs
}

fn below(paths: &[PathBuf], at: &str) -> Vec<PathBuf> {
    paths
        .iter()
        .filter(|p| p.starts_with(at))
        .cloned()
        .collect()
}

#[test]
fn linux_home_is_not_looked_up_where_the_plan_would_not_go() {
    let none: [PathBuf; 0] = [];

    for (home_mount, disk, reason) in [
        (
            "43:0 / /home rw - ext4 /dev/nbd0 rw",
            Disk::Network,
            Reason::Remote,
        ),
        (
            "7:0 / /home rw - ext4 /dev/loop0 rw",
            Disk::Image,
            Reason::Image,
        ),
        (EXT4, Disk::Unknown, Reason::UnknownDisk),
        // The type decides. The disk would say otherwise and is not asked.
        (
            "7:1 / /home ro - squashfs /dev/loop1 ro",
            Disk::Internal,
            Reason::Image,
        ),
        (
            "0:40 / /home rw - nfs4 server:/home rw",
            Disk::Internal,
            Reason::Remote,
        ),
        (
            "0:41 / /home rw - fuse.sshfs u@host: rw",
            Disk::Internal,
            Reason::Remote,
        ),
        (
            "0:42 / /home rw - autofs systemd-1 rw",
            Disk::Internal,
            Reason::Automount,
        ),
        (
            "0:43 / /home rw - zfs rpool/home rw",
            Disk::Internal,
            Reason::Unqualified,
        ),
    ] {
        let mounts = mounts(home_mount);

        for home in HOMES {
            let case = format!("{home} on {home_mount}, {disk:?}");
            let fs = storage();
            let facts = Recorded::new(&fs, disk);
            let names = names();
            let plan = || plan::linux(&mounts, &facts, &names, Some(OsStr::new(home)));

            let planned = plan();
            assert_eq!(
                planned.home,
                Err(Unknown::Stopped("/home".into(), reason.clone())),
                "{case}"
            );
            assert_eq!(planned.plan.home, None, "{case}");
            assert_eq!(*why(&planned.plan, "/home"), reason, "{case}");
            assert_eq!(*why(&planned.plan, "/media/usb"), Reason::External);
            assert_eq!(roots(&planned.plan), ["/", "/data"], "{case}");

            told(&planned, &reason, &case);

            // Two plans around each of the two passes.
            let engine = Engine::new(fs.clone(), 2);
            let passes = run_plan(&engine, &planned.plan, || plan().plan, true, |_| {});
            assert_eq!(passes.len(), 2, "{case}");
            assert_eq!(Outcome::of(&passes), Outcome::AsPlanned, "{case}");

            let steps = names.looked();
            assert_eq!(steps.iter().filter(|p| **p == *"/").count(), 5, "{case}");

            for (kind, paths) in [("step", steps), ("look", facts.looked.take())] {
                assert_eq!(below(&paths, "/home"), none, "{case}, {kind}");
                assert_eq!(below(&paths, "/media"), none, "{case}, {kind}");
            }

            assert!(fs.opened().iter().all(|p| !p.starts_with(b"/home")));
        }
    }
}

/// What a person and a program read about a home that was not looked up.
fn told(planned: &Planned, reason: &Reason, case: &str) {
    let warning = format!(
        "  The home filesystem is not known: not looked up below /home ({reason}). \
         It gets no exception from the rules.\n"
    );
    let preview = output::written(|out| text::preview(out, planned));
    assert!(preview.contains(&warning), "{case}: {preview}");

    let mut stderr = Vec::new();
    let stdout = output::written(|out| text::print0(out, &mut stderr, planned));
    assert_eq!(stdout, "/\0/data\0", "{case}");
    assert_eq!(String::from_utf8(stderr).unwrap(), warning, "{case}");
}

/// A home on an internal disk, and one on an external disk that is planned
/// only because home is there. The USB drive is as external, and stays out.
#[test]
fn linux_home_on_a_verified_disk_is_found_and_planned() {
    let mounts = mounts(EXT4);

    for disk in [Disk::Internal, Disk::External] {
        for home in HOMES {
            let case = format!("{home}, {disk:?}");
            let fs = storage();
            let facts = Recorded::new(&fs, disk);
            let names = names();
            let planned = plan::linux(&mounts, &facts, &names, Some(OsStr::new(home)));
            let found = if home == "/home" { "/home" } else { "/home/u" };

            assert_eq!(planned.home, Ok(found.into()), "{case}");
            assert_eq!(planned.plan.home, Some("/home".into()), "{case}");
            assert_eq!(roots(&planned.plan), ["/", "/data", "/home"], "{case}");
            assert_eq!(*why(&planned.plan, "/media/usb"), Reason::External);

            for paths in [names.looked(), facts.looked.take()] {
                assert!(below(&paths, "/media").is_empty(), "{case}");
            }

            // Home lost its claim to the external disk with its path.
            let elsewhere = plan::linux(&mounts, &facts, &names, Some(OsStr::new("/data/u")));
            assert_eq!(
                roots(&elsewhere.plan).contains(&"/home".to_owned()),
                disk == Disk::Internal,
                "{case}"
            );
        }
    }
}

/// The search and the choice share one answer about each disk. The next plan
/// asks again, so a disk that turned out to be another one is left out and
/// no longer entered.
#[test]
fn linux_each_plan_asks_about_a_disk_once() {
    let mounts = mounts(EXT4);
    let fs = storage();
    let facts = Recorded::new(&fs, Disk::Internal);
    let names = names();
    let plan = || plan::linux(&mounts, &facts, &names, Some(OsStr::new("/me")));

    let planned = plan();
    let mut asked = facts.asked.take();
    asked.sort_unstable();
    assert_eq!(asked, [22, 23, 24, 25]);
    assert!(!below(&names.looked(), "/home").is_empty(), "the control");

    let mut seen = 0;
    let engine = Engine::new(fs.clone(), 2);
    let passes = run_plan(
        &engine,
        &planned.plan,
        || plan().plan,
        true,
        |_| {
            seen += 1;

            if seen == 1 {
                facts.home.set(Disk::Network);
                names.looked();
            }
        },
    );
    assert_eq!(facts.asked.borrow().len(), 4 * 4, "four plans, four disks");
    assert!(passes[0].as_planned());
    assert_eq!(passes[1].withheld[0].path, Path::new("/home"));
    assert_eq!(passes[1].withheld.len(), 1);
    assert!(below(&names.looked(), "/home").is_empty());
}

/// A startup filesystem on a refused disk is no place to look for home in,
/// so not even `/` is opened. A container's root has no disk type at all.
/// Every process works in it, and home may still be on a disk below.
#[test]
fn linux_startup_filesystem_is_judged_too() {
    for (disk, reason) in [
        (Disk::Network, Reason::Remote),
        (Disk::Image, Reason::Image),
        (Disk::Unknown, Reason::UnknownDisk),
    ] {
        let mounts = table(&format!(
            "{HOME_MOUNT} 1 8:3 / / rw - ext4 /dev/case rw\n24 {HOME_MOUNT} 8:2 / /data rw - ext4 /dev/sda2 rw\n"
        ));
        let fs = storage();
        let facts = Recorded::new(&fs, disk);
        let names = names();
        let planned = plan::linux(&mounts, &facts, &names, Some(OsStr::new("/data/u")));

        assert_eq!(
            planned.home,
            Err(Unknown::Stopped("/".into(), reason.clone()))
        );
        assert!(names.looked().is_empty(), "{disk:?}");
        assert_eq!(facts.looked.take(), [Path::new("/data")]);
        assert_eq!(roots(&planned.plan), ["/data"]);
        assert_eq!(*why(&planned.plan, "/"), reason);
        assert!(!planned.plan.covers_root());
    }

    let mounts =
        table("22 1 0:60 / / rw - overlay overlay rw\n23 22 8:3 / /home rw - ext4 /dev/case rw\n");
    let fs = storage();
    let facts = Recorded::new(&fs, Disk::External);
    let planned = plan::linux(&mounts, &facts, &names(), Some(OsStr::new("/me")));
    assert_eq!(planned.home, Ok("/home/u".into()));
    assert_eq!(roots(&planned.plan), ["/home"]);
}
