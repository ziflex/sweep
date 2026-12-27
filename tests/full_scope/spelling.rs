//! A Mac finds one directory under many spellings. The search for home stops
//! before an automount or a server under any of them, and nothing else the
//! plan asks reaches one either. All lookups here are recorded stand-ins,
//! except in the native case at the end, which looks up no volume.

use super::home_walk::{Entry, Names as Tree, stopped};
use super::{Look, Reason, object, output, roots, why};
use crate::home::{Step, Walk};
use crate::names::{Names, Same, leads_into};
use crate::plan::{self, Lookups, Planned};
use crate::text;
use std::cell::RefCell;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use sweep::platform::{FsError, Volume};

/// Every question a macOS plan asks, in order.
struct Mac {
    tree: Tree,
    /// Directories on volumes that compare names by another rule.
    rules: &'static [(&'static str, Names)],
    volume: &'static str,
    asked: RefCell<Vec<(&'static str, PathBuf)>>,
}

impl Mac {
    fn new(links: &[(&str, Entry)]) -> Mac {
        Mac {
            tree: Tree::new(links),
            rules: &[],
            volume: "/System/Volumes/Data",
            asked: RefCell::default(),
        }
    }

    fn note(&self, question: &'static str, path: &Path) {
        self.asked.borrow_mut().push((question, path.into()));
    }

    fn plan(&self, volumes: &[Volume], home: &str) -> Planned {
        self.asked.take();
        plan::darwin(volumes, self, Some(OsStr::new(home)))
    }
}

impl Walk for Mac {
    type Dir = PathBuf;

    fn root(&self) -> Result<PathBuf, FsError> {
        self.tree.root()
    }

    fn step(&self, from: &PathBuf, path: &Path) -> Result<Step<PathBuf>, FsError> {
        self.note("step", path);
        self.tree.step(from, path)
    }
}

impl Lookups for Mac {
    fn names(&self, dir: &Path) -> Names {
        self.note("names", dir);
        self.rules
            .iter()
            .find(|(at, _)| dir.starts_with(at))
            .map_or(Names::Folded, |(_, rule)| *rule)
    }

    fn volume_of(&self, home: &Path) -> Option<PathBuf> {
        self.note("volume", home);
        Some(self.volume.into())
    }

    fn look(&self, volume: &Volume) -> Look {
        assert!(volume.local && volume.fs_type == "apfs", "{volume:?}");
        self.note("look", &volume.mount_point);
        Look::Dir(object(volume.mount_point.as_os_str().len() as u64))
    }
}

/// A Mac with the automounts and servers in `more`.
fn volumes(more: &[(&str, &str)]) -> Vec<Volume> {
    let own = [
        ("/dev/disk3s1s1", "/", "apfs", true),
        ("devfs", "/dev", "devfs", true),
        ("/dev/disk3s5", "/System/Volumes/Data", "apfs", true),
        ("/dev/disk6s1", "/Volumes/Work", "apfs", true),
    ];
    let more = more.iter().map(|(at, fs)| ("server", *at, *fs, false));

    own.into_iter()
        .chain(more)
        .map(|(device, at, fs, local)| Volume {
            mount_point: at.into(),
            device: device.into(),
            fs_type: fs.into(),
            local,
            ..Volume::default()
        })
        .collect()
}

/// Mount points listed below `/` and below the Data volume, each with both.
const PROTECTED: &[(&str, &str)] = &[
    ("/System/Volumes/Data/home", "autofs"),
    ("/Network/Auto", "autofs"),
    ("/Volumes/REMOTE", "smbfs"),
    ("/System/Volumes/Data/Users/u/Share", "nfs"),
];

const LINKS: &[(&str, Entry)] = &[
    ("/Users/u/near", Entry::Link("../../volumes/Remote/u")),
    ("/Users/u/far", Entry::Link("/SYSTEM/volumes/DATA/Home/u")),
    ("/Users/u/deep", Entry::Link("SHARE/u")),
];

/// The search stopped at `at`, and no question names it or anything below.
fn stops(mac: &Mac, volumes: &[Volume], home: &str, at: &str, reason: &Reason) {
    let planned = mac.plan(volumes, home);
    assert_eq!(planned.home, stopped(at, reason.clone()), "{home}");
    assert_eq!(planned.plan.home, None, "{home}");
    assert_eq!(roots(&planned.plan), ["/", "/System/Volumes/Data"]);

    for (question, path) in mac.asked.take() {
        assert!(!path.starts_with(at), "{home}: {question} {path:?}");
        assert_ne!(question, "volume", "{home}: home is not known");
    }

    let warning = format!("not looked up below {at} ({reason})");
    let preview = output::written(|out| text::preview(out, &planned));
    assert!(preview.contains(&warning), "{preview}");

    let mut stderr = Vec::new();
    let stdout = output::written(|out| text::print0(out, &mut stderr, &planned));
    assert_eq!(stdout, "/\0/System/Volumes/Data\0", "{home}");
    assert!(String::from_utf8(stderr).unwrap().contains(&warning));
}

#[test]
fn macos_walk_stops_at_every_spelling_of_a_protected_mount() {
    let mut volumes = volumes(PROTECTED);
    let mac = Mac::new(LINKS);

    for (home, at, reason) in [
        // As listed.
        ("/Volumes/REMOTE/u", "/Volumes/REMOTE", Reason::Remote),
        ("/Volumes/REMOTE", "/Volumes/REMOTE", Reason::Remote),
        ("/Network/Auto/u", "/Network/Auto", Reason::Automount),
        (
            "/System/Volumes/Data/home/u",
            "/System/Volumes/Data/home",
            Reason::Automount,
        ),
        // The other side of the firmlink.
        ("/home/u", "/home", Reason::Automount),
        ("/Users/u/Share/x", "/Users/u/Share", Reason::Remote),
        (
            "/System/Volumes/Data/Volumes/REMOTE/u",
            "/System/Volumes/Data/Volumes/REMOTE",
            Reason::Remote,
        ),
        (
            "/System/Volumes/Data/Network/Auto",
            "/System/Volumes/Data/Network/Auto",
            Reason::Automount,
        ),
        // Another case, on either side.
        ("/volumes/remote/u", "/volumes/remote", Reason::Remote),
        ("/Volumes/Remote/u", "/Volumes/Remote", Reason::Remote),
        ("/HOME/u", "/HOME", Reason::Automount),
        ("/USERS/U/SHARE/x", "/USERS/U/SHARE", Reason::Remote),
        (
            "/system/volumes/data/home/u",
            "/system/volumes/data/home",
            Reason::Automount,
        ),
        (
            "/system/Volumes/data/volumes/Remote",
            "/system/Volumes/data/volumes/Remote",
            Reason::Remote,
        ),
        // Reached through a link, or around one.
        ("/Users/u/near", "/volumes/Remote", Reason::Remote),
        (
            "/Users/u/far/x",
            "/SYSTEM/volumes/DATA/Home",
            Reason::Automount,
        ),
        ("/Users/u/deep", "/Users/u/SHARE", Reason::Remote),
        ("/Users/../Home/u", "/Home", Reason::Automount),
    ] {
        stops(&mac, &volumes, home, at, &reason);
        volumes.reverse();
        stops(&mac, &volumes, home, at, &reason);
    }
}

/// Neither a rule that cannot be read nor a name outside ASCII shows that
/// two spellings differ. A path by number does not name its volume at all.
#[test]
fn macos_walk_stops_where_two_names_may_be_one() {
    let volumes = volumes(&[
        ("/Volumes/B\u{fc}ro", "smbfs"),
        ("/Volumes/KLM", "smbfs"),
        ("/Volumes/Odd/Share", "nfs"),
    ]);
    let mut mac = Mac::new(&[]);
    mac.rules = &[("/Volumes/Odd", Names::Unknown), ("/Volumes", Names::Exact)];
    let may_be = |at: &str| Reason::MayBe(at.into());

    for (home, at, reason) in [
        ("/Volumes/B\u{fc}ro/u", "/Volumes/B\u{fc}ro", Reason::Remote),
        // The same name with a separate accent, and in capitals.
        (
            "/Volumes/Bu\u{308}ro/u",
            "/Volumes/Bu\u{308}ro",
            may_be("/Volumes/B\u{fc}ro"),
        ),
        (
            "/Volumes/B\u{dc}RO/u",
            "/Volumes/B\u{dc}RO",
            may_be("/Volumes/B\u{fc}ro"),
        ),
        ("/Volumes/Odd/Share/u", "/Volumes/Odd/Share", Reason::Remote),
        (
            "/Volumes/Odd/share/u",
            "/Volumes/Odd/share",
            may_be("/Volumes/Odd/Share"),
        ),
        ("/.vol/16777220/2/u", "/.vol", Reason::ByNumber),
    ] {
        stops(&mac, &volumes, home, at, &reason);
    }

    // A Kelvin sign is a K to a volume that ignores case. It could be either
    // server's name, and the answer does not depend on their order.
    stops(
        &mac,
        &volumes,
        "/Volumes/\u{212a}LM/u",
        "/Volumes/\u{212a}LM",
        &may_be("/Volumes/B\u{fc}ro"),
    );
    assert!(!Reason::ByNumber.can_be_named() && !may_be("/x").can_be_named());
}

/// Local homes next to protected mounts: ordinary, in another case, with a
/// name that only begins like a mount point, and on a volume that tells
/// cases apart.
#[test]
fn macos_walk_reaches_a_local_home_next_to_a_protected_mount() {
    let mut protected = PROTECTED.to_vec();
    protected.push(("/Volumes/Work/Share", "smbfs"));
    let volumes = volumes(&protected);
    let mut mac = Mac::new(&[("/me", Entry::Link("users/u"))]);
    mac.rules = &[("/Volumes/Work", Names::Exact)];

    for (home, found) in [
        ("/Users/u", "/Users/u"),
        ("/users/U", "/users/U"),
        ("/me", "/users/u"),
        (
            "/System/Volumes/Data/Users/u",
            "/System/Volumes/Data/Users/u",
        ),
        ("/Users/u/Shared", "/Users/u/Shared"),
        ("/Users/u/Shar", "/Users/u/Shar"),
        ("/homes/u", "/homes/u"),
        ("/Volumes/REMOTE2/u", "/Volumes/REMOTE2/u"),
        ("/Users/jos\u{e9}", "/Users/jos\u{e9}"),
    ] {
        let planned = mac.plan(&volumes, home);
        assert_eq!(planned.home, Ok(found.into()), "{home}");
        assert_eq!(planned.plan.home, Some("/System/Volumes/Data".into()));
        assert!(!planned.plan.leaves_out_home(), "{home}");

        let asked = mac.asked.take();
        let volumes: Vec<_> = asked.iter().filter(|(q, _)| *q == "volume").collect();
        assert_eq!(volumes, [&("volume", PathBuf::from(found))], "{home}");
    }

    // `share` and `Share` are two directories here, and one is a server.
    let distinct = "/Volumes/Work/share/u";
    assert_eq!(mac.plan(&volumes, distinct).home, Ok(distinct.into()));
    let server = mac.plan(&volumes, "/Volumes/Work/Share/u").home;
    assert_eq!(server, stopped("/Volumes/Work/Share", Reason::Remote));

    // On another disk a home is found, left out and announced, as before.
    mac.volume = "/Volumes/Work";
    let planned = mac.plan(&volumes, "/Volumes/Work/u");
    assert_eq!(planned.home, Ok("/Volumes/Work/u".into()));
    assert_eq!(*why(&planned.plan, "/Volumes/Work"), Reason::OtherDisk);
    assert!(planned.plan.leaves_out_home());
}

/// The rule of a directory is asked only when it decides, and only about
/// directories above the path in question.
#[test]
fn names_are_compared_by_the_directory_that_holds_them() {
    let asked = RefCell::new(Vec::new());

    let leads = |target: &str, point: &str| {
        asked.take();
        leads_into(Path::new(target), Path::new(point), |dir| {
            asked.borrow_mut().push(dir.to_path_buf());

            match dir.to_str() {
                Some("/exact") => Names::Exact,
                Some("/odd") => Names::Unknown,
                _ => Names::Folded,
            }
        })
    };

    for (target, point, same, dirs) in [
        ("/a/b/c", "/a/b", Same::Yes, &[][..]),
        ("/A/b", "/a/b", Same::Yes, &["/"]),
        ("/a/B/c", "/a/b", Same::Yes, &["/a"]),
        ("/exact/B", "/exact/b", Same::No, &["/exact"]),
        ("/odd/B", "/odd/b", Same::Perhaps, &["/odd"]),
        ("/a", "/a/b", Same::No, &[]),
        ("/a/bc", "/a/b", Same::No, &[]),
        ("/\u{e9}/b", "/e/b", Same::Perhaps, &[]),
        ("/\u{e9}/b", "/e/c", Same::No, &[]),
        ("/\u{e9}", "/\u{fc}", Same::Perhaps, &[]),
        // A ligature and a Kelvin sign, which some rules fold into ASCII.
        ("/OFFICE", "/o\u{fb03}ce", Same::Perhaps, &[]),
        ("/\u{212a}lm", "/klm", Same::Perhaps, &[]),
        // Letters that no rule turns into others.
        ("/work", "/b\u{fc}ro", Same::No, &[]),
        ("/b\u{fc}ro", "/orb", Same::No, &[]),
        ("/a", "/", Same::Yes, &[]),
    ] {
        assert_eq!(leads(target, point), same, "{target} {point}");
        assert_eq!(
            *asked.borrow(),
            dirs.iter().map(PathBuf::from).collect::<Vec<_>>()
        );
    }
}

/// This Mac's own volumes and rules. The rule is compared with an
/// experiment, and the walk to every listed automount and server is only
/// simulated, so this is no evidence about a live one.
#[cfg(target_os = "macos")]
#[test]
fn macos_native_names_and_volumes_stop_the_walk() {
    use crate::home::Unknown;
    use crate::native::macos::Paths;

    let dir = tempfile::tempdir().unwrap();
    let base = std::fs::canonicalize(dir.path()).unwrap();
    std::fs::write(base.join("Name"), "").unwrap();
    let folded = base.join("name").exists();
    let rule = if folded { Names::Folded } else { Names::Exact };
    assert_eq!(Paths.names(&base), rule);
    assert_eq!(Paths.names(&base.join("missing")), Names::Unknown);

    let volumes = sweep::platform::darwin::volumes().unwrap();
    let simulated = Mac::new(&[]);
    println!("names below {}: {rule:?}", base.display());

    // Below the first component the rule of `/` stands in for that of a
    // directory that is not looked at.
    let rule = Paths.names(Path::new("/"));
    let barrier = |at: &Path| super::scope::darwin_barrier(&volumes, |_| rule, at);

    for v in volumes.iter().filter(|v| v.fs_type == "autofs" || !v.local) {
        let listed = v.mount_point.to_str().unwrap();
        let mut spelled = vec![listed.to_owned()];
        spelled.extend(
            listed
                .strip_prefix("/System/Volumes/Data")
                .map(str::to_owned),
        );

        if rule == Names::Folded {
            let capitals: Vec<_> = spelled.iter().map(|p| p.to_uppercase()).collect();
            spelled.extend(capitals);
        }

        for home in spelled {
            let below = Path::new(&home).join("u");
            let found = crate::home::resolve(&simulated, barrier, Some(below.as_os_str()));

            match found {
                Err(Unknown::Stopped(at, _)) => assert!(Path::new(&home).starts_with(at)),
                other => panic!("{home}: {other:?}"),
            }

            println!("{home} not entered");
        }
    }
}
