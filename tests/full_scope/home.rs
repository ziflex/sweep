//! The walk to the home directory looks nothing up at or below a mount that
//! it must not enter.

use super::{linux as plan_linux, table};
use crate::home::{self, Step, Unknown, Walk};
use crate::native;
use crate::scope::{self, Reason};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use sweep::platform::{FsError, SysOp, Volume};

#[derive(Clone)]
enum Entry {
    Link(&'static str),
    File,
    Fails(i32),
}

/// A namespace that records every lookup. A path without an entry is a
/// directory.
struct Names<B> {
    barrier: B,
    entries: HashMap<PathBuf, Entry>,
    looked: RefCell<Vec<PathBuf>>,
}

impl<B: Fn(&Path) -> Option<Reason>> Names<B> {
    fn new(barrier: B, entries: &[(&str, Entry)]) -> Names<B> {
        Names {
            barrier,
            entries: entries
                .iter()
                .map(|(path, e)| (path.into(), e.clone()))
                .collect(),
            looked: RefCell::default(),
        }
    }

    /// Resolves `home` and returns what was looked up on the way.
    fn resolve(&self, home: &str) -> (Result<PathBuf, Unknown>, Vec<PathBuf>) {
        self.looked.borrow_mut().clear();
        let found = home::resolve(self, Some(OsStr::new(home)));
        (found, self.looked.borrow().clone())
    }
}

impl<B: Fn(&Path) -> Option<Reason>> Walk for Names<B> {
    /// The directory's own path: a step must start from its real parent.
    type Dir = PathBuf;

    fn barrier(&self, path: &Path) -> Option<Reason> {
        (self.barrier)(path)
    }

    fn root(&self) -> Result<PathBuf, FsError> {
        Ok("/".into())
    }

    fn step(&self, from: &PathBuf, path: &Path) -> Result<Step<PathBuf>, FsError> {
        assert_eq!(path.parent(), Some(from.as_path()));
        self.looked.borrow_mut().push(path.to_path_buf());

        match self.entries.get(path) {
            None => Ok(Step::Dir(path.to_path_buf())),
            Some(Entry::Link(target)) => Ok(Step::Link(target.into())),
            Some(Entry::File) => Ok(Step::Other),
            Some(Entry::Fails(errno)) => Err(FsError::os(SysOp::Lstat, *errno)),
        }
    }
}

fn stopped(at: &str, why: Reason) -> Result<PathBuf, Unknown> {
    Err(Unknown::Stopped(at.into(), why))
}

const MOUNTS: &str = "\
22 1 8:1 / / rw - ext4 /dev/sda1 rw
23 22 0:40 / /auto/point rw - autofs systemd-1 rw
24 22 0:41 / /srv/nfs rw - nfs4 server:/export rw
25 22 0:42 / /ready rw - autofs systemd-1 rw
26 25 8:2 / /ready rw - ext4 /dev/sda2 rw
27 22 0:43 / /odd rw - fuse.unknown thing rw
28 22 0:44 / /run rw - tmpfs tmpfs rw
29 28 8:17 / /run/media/work rw - xfs /dev/sdb1 rw
";

#[test]
fn linux_walk_stops_before_automounts_and_servers() {
    let mounts = table(MOUNTS);
    let names = Names::new(
        |p: &Path| scope::linux_barrier(&mounts, p),
        &[
            ("/link", Entry::Link("auto/point/u")),
            ("/absolute", Entry::Link("/auto/point/u")),
            ("/home/u/up", Entry::Link("../../srv/nfs/u")),
            ("/home/u/work", Entry::Link("/run/media/work/u")),
        ],
    );
    let automount = || stopped("/auto/point", Reason::Automount);

    for (home, found) in [
        ("/auto/point", automount()),
        ("/auto/point/u", automount()),
        ("/link", automount()),
        ("/link/deeper", automount()),
        ("/absolute", automount()),
        ("/home/../auto/point/u", automount()),
        ("/srv/nfs/u", stopped("/srv/nfs", Reason::Remote)),
        ("/home/u/up", stopped("/srv/nfs", Reason::Remote)),
        ("/odd/u", stopped("/odd", Reason::Unqualified)),
    ] {
        let (result, looked) = names.resolve(home);
        assert_eq!(result, found, "{home}");

        for barred in ["/auto/point", "/srv/nfs", "/odd"] {
            assert!(
                looked.iter().all(|p| !p.starts_with(barred)),
                "{home}: {looked:?}"
            );
        }
    }

    // Ordinary homes, a mount below memory and a triggered automount.
    for (home, found) in [
        ("/home/u", "/home/u"),
        ("/home/./u/", "/home/u"),
        ("/home/u/work", "/run/media/work/u"),
        ("/home/u/../v", "/home/v"),
        ("/../../home", "/home"),
        ("/ready/u", "/ready/u"),
        ("/", "/"),
    ] {
        assert_eq!(names.resolve(home).0, Ok(found.into()), "{home}");
    }
}

#[test]
fn a_home_that_cannot_be_resolved_says_why() {
    let names = Names::new(
        |_: &Path| None,
        &[
            ("/loop", Entry::Link("loop")),
            ("/ping", Entry::Link("/pong")),
            ("/pong", Entry::Link("/ping")),
            ("/file", Entry::File),
            ("/private", Entry::Fails(libc::EACCES)),
            ("/gone", Entry::Fails(libc::ENOENT)),
        ],
    );

    for (home, text) in [
        ("/loop/u", "too many levels of symbolic links"),
        ("/ping", "too many levels of symbolic links"),
        ("/file/u", "/file is not a directory"),
        ("/private/u", "/private: permission denied"),
        ("/gone", "/gone: no such file or directory"),
        ("", "HOME is not set"),
        ("home/u", "HOME is not an absolute path"),
    ] {
        assert_eq!(names.resolve(home).0.unwrap_err().to_string(), text);
    }

    assert_eq!(home::resolve(&names, None), Err(Unknown::Unset));
    assert_eq!(
        Unknown::Stopped("/net".into(), Reason::Automount).to_string(),
        "not looked up below /net (automount point, not triggered)"
    );
}

/// `/home` is a link to an automount point on a Mac, and a mount can be
/// listed under either spelling of a firmlinked directory.
#[test]
fn macos_walk_stops_before_automounts_and_servers() {
    let volumes: Vec<Volume> = [
        ("/", "apfs", true),
        ("/dev", "devfs", true),
        ("/System/Volumes/Data", "apfs", true),
        ("/System/Volumes/Data/home", "autofs", false),
        ("/System/Volumes/Data/Users/u/share", "smbfs", false),
        ("/Users/u/remote", "nfs", false),
        ("/Volumes/Work", "apfs", true),
    ]
    .into_iter()
    .map(|(at, fs, local)| Volume {
        mount_point: at.into(),
        fs_type: fs.into(),
        local,
        ..Volume::default()
    })
    .collect();
    let names = Names::new(
        |p: &Path| scope::darwin_barrier(&volumes, p),
        &[
            ("/home", Entry::Link("/System/Volumes/Data/home")),
            ("/Users/u/far", Entry::Link("/System/Volumes/Data/home/u")),
        ],
    );

    for (home, at, why) in [
        ("/home/u", "/home", Reason::Automount),
        (
            "/Users/u/far",
            "/System/Volumes/Data/home",
            Reason::Automount,
        ),
        ("/Users/u/share/x", "/Users/u/share", Reason::Remote),
        (
            "/System/Volumes/Data/Users/u/remote",
            "/System/Volumes/Data/Users/u/remote",
            Reason::Remote,
        ),
    ] {
        let (result, looked) = names.resolve(home);
        assert_eq!(result, stopped(at, why), "{home}");
        assert!(looked.iter().all(|p| !p.starts_with(at)), "{looked:?}");
    }

    for home in [
        "/Users/u",
        "/Volumes/Work/u",
        "/System/Volumes/Data/Users/u",
    ] {
        assert_eq!(names.resolve(home).0, Ok(home.into()));
    }
}

/// An unpinned home changes no rule. Its filesystem is judged like any
/// other.
#[test]
fn linux_unknown_home_gets_no_exception() {
    let external = super::Disks(&[("/dev/sdb1", super::Disk::External)]);
    let pinned = plan_linux(MOUNTS, &external, "/run/media/work/u");
    assert!(super::roots(&pinned).contains(&"/run/media/work".to_owned()));

    let plan = scope::linux(&table(MOUNTS), &external, None);
    assert_eq!(*super::why(&plan, "/run/media/work"), Reason::External);
    assert!(!plan.leaves_out_home(), "nothing is known about home");
}

/// The native walk agrees with the system's own resolution where that is
/// safe: links, `..`, a missing directory and a file.
#[test]
fn native_home_is_resolved_like_the_system_does() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    std::fs::create_dir_all(base.join("users/u")).unwrap();
    std::fs::write(base.join("file"), "x").unwrap();
    symlink("users", base.join("relative")).unwrap();
    symlink(base.join("users/u"), base.join("absolute")).unwrap();
    symlink("loop", base.join("loop")).unwrap();

    let resolve = |home: &Path| native::plan(Some(home.as_os_str())).unwrap().home;

    for home in [
        "users/u",
        "relative/u",
        "absolute",
        "users/../relative/./u",
        "absolute/../u/..",
    ] {
        let home = base.join(home);
        assert_eq!(
            resolve(&home),
            Ok(std::fs::canonicalize(&home).unwrap()),
            "{home:?}"
        );
    }

    for home in ["missing", "file", "loop"] {
        assert!(resolve(&base.join(home)).is_err(), "{home}");
    }
}

/// The built prototype in its own processes, with a home at, below and
/// linked into an automount point that nothing has used yet. Neither the
/// preview nor `--print0` may mount it, and the paths on standard output
/// stay the same as for an ordinary home. The last step resolves the same
/// home with `canonicalize`, as the prototype once did. That must mount the
/// point, or the cases before it would prove nothing.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs systemd, privileged mount fixtures and the built example (scripts/linux_mounts.sh)"]
fn linux_previews_leave_an_automount_inactive() {
    use std::collections::BTreeSet;
    use std::process::Command;

    let (Some(mounts), Some(program)) = (
        std::env::var_os("SWEEP_LINUX_MOUNTS"),
        std::env::var_os("SWEEP_FULL_SCAN"),
    ) else {
        eprintln!("skipping: SWEEP_LINUX_MOUNTS or SWEEP_FULL_SCAN is not set");
        return;
    };
    let point = std::fs::canonicalize(mounts).unwrap().join("auto/home");

    // Every mount as (ID, mount point, type). Reading the table looks
    // nothing up.
    let now = || -> BTreeSet<(u64, Vec<u8>, Vec<u8>)> {
        native::linux::table()
            .unwrap()
            .into_iter()
            .map(|m| (m.id, m.mount_point, m.fs_type))
            .collect()
    };

    let types = |seen: &BTreeSet<(u64, Vec<u8>, Vec<u8>)>| -> BTreeSet<String> {
        seen.iter()
            .filter(|(_, at, _)| at == point.as_os_str().as_encoded_bytes())
            .map(|(_, _, fs)| String::from_utf8_lossy(fs).into_owned())
            .collect()
    };

    let inactive = BTreeSet::from(["autofs".to_owned()]);
    let mounted = BTreeSet::from(["autofs".to_owned(), "tmpfs".to_owned()]);
    let before = now();

    if types(&before).is_empty() {
        eprintln!("skipping: no automount fixture (needs systemd when the fixtures are prepared)");
        return;
    }

    assert_eq!(types(&before), inactive, "the point is already mounted");

    let dir = tempfile::tempdir().unwrap();
    let local = dir.path().join("home");
    let below = point.join("u");
    std::fs::create_dir(&local).unwrap();
    symlink(&below, dir.path().join("link")).unwrap();

    let run = |home: &Path, arguments: &[&str]| {
        let out = Command::new(&program)
            .args(arguments)
            .env("HOME", home)
            .output()
            .unwrap();
        assert!(out.status.success(), "{home:?} {arguments:?}: {out:?}");
        assert_eq!(now(), before, "{home:?} {arguments:?} changed the mounts");
        (out.stdout, String::from_utf8(out.stderr).unwrap())
    };

    let (paths, warnings) = run(&local, &["--print0"]);
    assert!(!warnings.contains("home filesystem"), "{warnings}");
    assert_eq!(paths.last(), Some(&0), "every path ends with a NUL byte");
    assert!(
        paths[..paths.len() - 1]
            .split(|&b| b == 0)
            .all(|p| p.first() == Some(&b'/'))
    );
    let (preview, _) = run(&local, &[]);
    assert!(!String::from_utf8_lossy(&preview).contains("not looked up"));

    let reason = format!(
        "not looked up below {} (automount point, not triggered)",
        point.display()
    );

    for home in [point.clone(), below.clone(), dir.path().join("link")] {
        let (out, warnings) = run(&home, &["--print0"]);
        assert_eq!(out, paths, "{home:?}");
        assert!(warnings.contains(&reason), "{home:?}: {warnings}");

        let (out, _) = run(&home, &[]);
        assert!(
            String::from_utf8(out).unwrap().contains(&reason),
            "{home:?}"
        );
        println!("{} left inactive", home.display());
    }

    let _ = std::fs::canonicalize(&below);
    assert_eq!(types(&now()), mounted, "the point was not live");
    println!("canonicalize mounted the same point");
}
