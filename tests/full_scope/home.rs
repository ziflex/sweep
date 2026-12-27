//! The walk to the home directory looks nothing up at or below a mount that
//! it must not enter.

use super::{linux as plan_linux, table};
use crate::home::{self, Step, Unknown, Walk};
use crate::names::Names as Spelled;
use crate::native;
use crate::scope::{self, Reason};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use sweep::platform::{FsError, SysOp, Volume};

#[derive(Clone)]
pub enum Entry {
    Link(&'static str),
    File,
    Fails(i32),
}

/// A namespace that records every lookup, `/` included. A path without an
/// entry is a directory.
pub struct Names {
    entries: HashMap<PathBuf, Entry>,
    looked: RefCell<Vec<PathBuf>>,
}

impl Names {
    pub fn new(entries: &[(&str, Entry)]) -> Names {
        Names {
            entries: entries
                .iter()
                .map(|(path, e)| (path.into(), e.clone()))
                .collect(),
            looked: RefCell::default(),
        }
    }

    /// Every lookup since the last call.
    pub fn looked(&self) -> Vec<PathBuf> {
        self.looked.take()
    }

    /// Resolves `home` and returns what was looked up on the way.
    fn resolve(
        &self,
        barrier: impl Fn(&Path) -> Option<Reason>,
        home: &str,
    ) -> (Result<PathBuf, Unknown>, Vec<PathBuf>) {
        self.looked();
        let found = home::resolve(self, barrier, Some(OsStr::new(home)));
        (found, self.looked())
    }
}

impl Walk for Names {
    /// The directory's own path: a step must start from its real parent.
    type Dir = PathBuf;

    fn root(&self) -> Result<PathBuf, FsError> {
        self.looked.borrow_mut().push("/".into());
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

pub fn stopped(at: &str, why: Reason) -> Result<PathBuf, Unknown> {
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
    let barrier = |p: &Path| scope::linux_barrier(&mounts, &super::INTERNAL, p);
    let names = Names::new(&[
        ("/link", Entry::Link("auto/point/u")),
        ("/absolute", Entry::Link("/auto/point/u")),
        ("/home/u/up", Entry::Link("../../srv/nfs/u")),
        ("/home/u/work", Entry::Link("/run/media/work/u")),
    ]);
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
        let (result, looked) = names.resolve(barrier, home);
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
        assert_eq!(names.resolve(barrier, home).0, Ok(found.into()), "{home}");
    }
}

#[test]
fn a_home_that_cannot_be_resolved_says_why() {
    let names = Names::new(&[
        ("/loop", Entry::Link("loop")),
        ("/ping", Entry::Link("/pong")),
        ("/pong", Entry::Link("/ping")),
        ("/file", Entry::File),
        ("/private", Entry::Fails(libc::EACCES)),
        ("/gone", Entry::Fails(libc::ENOENT)),
    ]);

    for (home, text) in [
        ("/loop/u", "too many levels of symbolic links"),
        ("/ping", "too many levels of symbolic links"),
        ("/file/u", "/file is not a directory"),
        ("/private/u", "/private: permission denied"),
        ("/gone", "/gone: no such file or directory"),
        ("", "HOME is not set"),
        ("home/u", "HOME is not an absolute path"),
    ] {
        assert_eq!(
            names.resolve(|_| None, home).0.unwrap_err().to_string(),
            text
        );
    }

    assert_eq!(home::resolve(&names, |_| None, None), Err(Unknown::Unset));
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
    let barrier = |p: &Path| scope::darwin_barrier(&volumes, |_| Spelled::Folded, p);
    let names = Names::new(&[
        ("/home", Entry::Link("/System/Volumes/Data/home")),
        ("/Users/u/far", Entry::Link("/System/Volumes/Data/home/u")),
    ]);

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
        let (result, looked) = names.resolve(barrier, home);
        assert_eq!(result, stopped(at, why), "{home}");
        assert!(looked.iter().all(|p| !p.starts_with(at)), "{looked:?}");
    }

    for home in [
        "/Users/u",
        "/Volumes/Work/u",
        "/System/Volumes/Data/Users/u",
    ] {
        assert_eq!(names.resolve(barrier, home).0, Ok(home.into()));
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

    #[cfg(target_os = "linux")]
    let table = native::linux::table().unwrap();
    #[cfg(target_os = "linux")]
    let walk = native::linux::Descriptors(&table);
    #[cfg(target_os = "macos")]
    let walk = native::macos::Paths;

    let resolve = |home: &Path| home::resolve(&walk, |_| None, Some(home.as_os_str()));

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

/// The barrier can only speak for the mounts in the table. The kernel keeps
/// the walk out of one that is not listed, such as one that appeared since.
#[cfg(target_os = "linux")]
#[test]
fn linux_walk_enters_no_mount_that_the_table_does_not_show() {
    let resolve = |table: &[super::Mount]| {
        let walk = native::linux::Descriptors(table);
        home::resolve(&walk, |_| None, Some(OsStr::new("/proc/sys")))
    };

    let mut table = native::linux::table().unwrap();
    assert_eq!(resolve(&table), Ok("/proc/sys".into()));

    table.retain(|m| !m.mount_point.starts_with(b"/proc"));
    assert_eq!(
        resolve(&table),
        Err(Unknown::Failed("/proc".into(), FsError::identity_changed()))
    );
}

/// The built prototype in its own processes, on the mount fixtures.
#[cfg(target_os = "linux")]
struct Program {
    path: std::ffi::OsString,
    /// A directory on this host's own storage.
    local: tempfile::TempDir,
    before: Table,
    /// What the list of paths holds for a home that needs no warning.
    paths: Vec<u8>,
}

/// Every mount as (ID, mount point, type).
#[cfg(target_os = "linux")]
type Table = std::collections::BTreeSet<(u64, PathBuf, String)>;

#[cfg(target_os = "linux")]
impl Program {
    /// The program and the fixtures' directory, and a first run with an
    /// ordinary home.
    fn on_fixtures() -> Option<(Program, PathBuf)> {
        let (Some(mounts), Some(path)) = (
            std::env::var_os("SWEEP_LINUX_MOUNTS"),
            std::env::var_os("SWEEP_FULL_SCAN"),
        ) else {
            eprintln!("skipping: SWEEP_LINUX_MOUNTS or SWEEP_FULL_SCAN is not set");
            return None;
        };

        let mut program = Program {
            path,
            local: tempfile::tempdir().unwrap(),
            before: Self::table(),
            paths: Vec::new(),
        };
        let home = program.local.path().join("home");
        std::fs::create_dir(&home).unwrap();

        let (paths, warnings) = program.run(&home, &["--print0"]);
        assert!(!warnings.contains("home filesystem"), "{warnings}");
        assert_eq!(paths.last(), Some(&0), "every path ends with a NUL byte");
        assert!(
            paths[..paths.len() - 1]
                .split(|&b| b == 0)
                .all(|p| p.first() == Some(&b'/'))
        );
        let (preview, _) = program.run(&home, &[]);
        assert!(!String::from_utf8_lossy(&preview).contains("not looked up"));

        program.paths = paths;
        Some((program, std::fs::canonicalize(mounts).unwrap()))
    }

    /// Reading the table looks nothing up.
    fn table() -> Table {
        use std::os::unix::ffi::OsStringExt;

        native::linux::table()
            .unwrap()
            .into_iter()
            .map(|m| {
                let at = std::ffi::OsString::from_vec(m.mount_point).into();
                (m.id, at, String::from_utf8_lossy(&m.fs_type).into_owned())
            })
            .collect()
    }

    /// Standard output and the text on standard error.
    fn run(&self, home: &Path, arguments: &[&str]) -> (Vec<u8>, String) {
        let out = std::process::Command::new(&self.path)
            .args(arguments)
            .env("HOME", home)
            .output()
            .unwrap();
        assert!(out.status.success(), "{home:?} {arguments:?}: {out:?}");
        assert_eq!(Self::table(), self.before, "{home:?} changed the mounts");
        (out.stdout, String::from_utf8(out.stderr).unwrap())
    }

    /// `home` is not looked up below `at`. Both the preview and the list of
    /// paths say so, and the list itself is that of any other home.
    fn leaves_alone(&self, home: &Path, at: &Path, why: &Reason) {
        let reason = format!("not looked up below {} ({why})", at.display());
        let (out, warnings) = self.run(home, &["--print0"]);
        assert_eq!(out, self.paths, "{home:?}");
        assert!(warnings.contains(&reason), "{home:?}: {warnings}");

        let (out, _) = self.run(home, &[]);
        assert!(
            String::from_utf8(out).unwrap().contains(&reason),
            "{home:?}"
        );
    }
}

/// A home at, below and linked into a loop-mounted disk image.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs privileged mount fixtures and the built example (scripts/linux_mounts.sh)"]
fn linux_previews_do_not_enter_a_disk_image() {
    let Some((program, image)) = Program::on_fixtures() else {
        return;
    };
    let below = image.join("src");
    let link = program.local.path().join("link");
    symlink(&below, &link).unwrap();

    for home in [image.clone(), below, link] {
        program.leaves_alone(&home, &image, &Reason::Image);
        println!("{} not entered", home.display());
    }
}

/// A home at, below and linked into an automount point that nothing has used
/// yet. Neither the preview nor `--print0` may mount it. The last step
/// resolves the same home with `canonicalize`, as the prototype once did.
/// That must mount the point, or the cases before it would prove nothing.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs systemd, privileged mount fixtures and the built example (scripts/linux_mounts.sh)"]
fn linux_previews_leave_an_automount_inactive() {
    let Some((program, mounts)) = Program::on_fixtures() else {
        return;
    };
    let mut point = mounts.into_os_string();
    point.push(".auto/home");
    let point = PathBuf::from(point);

    let types = |seen: Table| -> Vec<String> {
        seen.into_iter()
            .filter(|(_, at, _)| *at == point)
            .map(|(_, _, fs)| fs)
            .collect()
    };

    if types(program.before.clone()).is_empty() {
        eprintln!("skipping: no automount fixture (needs systemd when the fixtures are prepared)");
        return;
    }

    assert_eq!(
        types(program.before.clone()),
        ["autofs"],
        "the point is already mounted"
    );

    let below = point.join("u");
    let link = program.local.path().join("link");
    symlink(&below, &link).unwrap();

    for home in [point.clone(), below.clone(), link] {
        program.leaves_alone(&home, &point, &Reason::Automount);
        println!("{} left inactive", home.display());
    }

    let _ = std::fs::canonicalize(&below);
    let mut live = types(Program::table());
    live.sort();
    assert_eq!(live, ["autofs", "tmpfs"], "the point was not live");
    println!("canonicalize mounted the same point");
}
