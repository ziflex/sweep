//! The walk against an in-memory namespace: bounds, links, absence,
//! rejections, changes between steps and cancellation, without a
//! filesystem (Miri runs these).

use super::*;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

#[derive(Clone)]
enum Body {
    Dir(BTreeMap<OsString, usize>),
    File(String),
    Link(Vec<u8>),
    Other,
}

#[derive(Clone)]
struct Node {
    meta: Meta,
    parent: usize,
    body: Body,
}

type Change = Box<dyn FnOnce(&Fake)>;

/// A namespace whose tree can change at a chosen call.
struct Fake {
    nodes: RefCell<Vec<Node>>,
    calls: Cell<usize>,
    /// `(call, change)`: applied when the call with that number starts.
    change: RefCell<Option<(usize, Change)>>,
    /// Calls after which `stop()` answers true.
    stop_after: Cell<usize>,
}

const LIMIT: usize = 96;

impl Fake {
    fn new() -> Fake {
        let root = Node {
            meta: meta(Kind::Dir, 0, 0),
            parent: 0,
            body: Body::Dir(BTreeMap::new()),
        };
        Fake {
            nodes: RefCell::new(vec![root]),
            calls: Cell::new(0),
            change: RefCell::new(None),
            stop_after: Cell::new(usize::MAX),
        }
    }

    fn call(&self) {
        let n = self.calls.get() + 1;
        self.calls.set(n);
        let due = matches!(&*self.change.borrow(), Some((at, _)) if *at == n);
        if due && let Some((_, f)) = self.change.borrow_mut().take() {
            f(self);
        }
    }

    fn stop(&self) -> bool {
        self.calls.get() >= self.stop_after.get()
    }

    /// The node at `path`, without following links (test setup only).
    fn find(&self, path: &str) -> Option<usize> {
        let nodes = self.nodes.borrow();
        let mut at = 0;
        for c in path.split('/').filter(|c| !c.is_empty()) {
            let Body::Dir(children) = &nodes[at].body else {
                return None;
            };
            at = *children.get(OsStr::new(c))?;
        }
        Some(at)
    }

    fn add(&self, path: &str, kind: Kind, body: Body) -> usize {
        let (dir, name) = path.rsplit_once('/').unwrap();
        let parent = self.find(dir).unwrap();
        let mut nodes = self.nodes.borrow_mut();
        let id = nodes.len();
        let size = match &body {
            Body::File(t) => t.len() as u64,
            _ => 0,
        };
        nodes.push(Node {
            meta: meta(kind, id as u64, size),
            parent,
            body,
        });
        let Body::Dir(children) = &mut nodes[parent].body else {
            panic!("{dir} is not a directory");
        };
        children.insert(name.into(), id);
        id
    }

    fn dir(&self, path: &str) -> &Self {
        self.add(path, Kind::Dir, Body::Dir(BTreeMap::new()));
        self
    }

    fn file(&self, path: &str, text: &str) -> &Self {
        self.add(path, Kind::File, Body::File(text.into()));
        self
    }

    fn link(&self, path: &str, to: &str) -> &Self {
        self.add(path, Kind::Symlink, Body::Link(to.as_bytes().to_vec()));
        self
    }

    fn remove(&self, path: &str) {
        let (dir, name) = path.rsplit_once('/').unwrap();
        let parent = self.find(dir).unwrap();
        if let Body::Dir(children) = &mut self.nodes.borrow_mut()[parent].body {
            children.remove(OsStr::new(name));
        }
    }

    /// Replaces the object at `path` with a new one of the same content
    /// (a new identity, as after a rename over it).
    fn replace(&self, path: &str) {
        let id = self.find(path).unwrap();
        let node = self.nodes.borrow()[id].clone();
        self.remove(path);
        let kind = node.meta.kind;
        let new = self.add(path, kind, node.body);
        self.nodes.borrow_mut()[new].meta.size = node.meta.size;
    }

    fn set(&self, path: &str, f: impl FnOnce(&mut Meta)) {
        let id = self.find(path).unwrap();
        f(&mut self.nodes.borrow_mut()[id].meta);
    }

    fn at(&self, call: usize, f: impl FnOnce(&Fake) + 'static) {
        *self.change.borrow_mut() = Some((call, Box::new(f)));
    }

    fn child(&self, dir: usize, name: &OsStr) -> Option<usize> {
        let nodes = self.nodes.borrow();
        match name.as_bytes() {
            b"." => Some(dir),
            b".." => Some(nodes[dir].parent),
            _ => match &nodes[dir].body {
                Body::Dir(children) => children.get(name).copied(),
                _ => None,
            },
        }
    }
}

fn meta(kind: Kind, id: u64, size: u64) -> Meta {
    Meta {
        kind,
        mode: 0o755,
        dev: 1,
        ino: id + 2,
        nlink: 1,
        size,
        allocated: size,
        mtime: 10,
        atime: 10,
        ctime: 10,
        btime: 1000 + id as i64,
        ..Meta::default()
    }
}

impl Namespace for Fake {
    type Dir = usize;
    const PATH_LIMIT: usize = LIMIT;

    fn open_dir(&self, path: &Path) -> Result<usize, Errno> {
        self.call();
        let mut at = 0;
        for c in path.as_os_str().as_bytes().split(|&b| b == b'/') {
            if c.is_empty() {
                continue;
            }
            at = self.child(at, OsStr::from_bytes(c)).ok_or(Errno::NOENT)?;
            match self.nodes.borrow()[at].body {
                Body::Dir(_) => {}
                Body::Link(_) => return Err(Errno::LOOP),
                _ => return Err(Errno::NOTDIR),
            }
        }
        Ok(at)
    }

    fn stat_dir(&self, dir: &usize) -> Result<Meta, Error> {
        self.call();
        Ok(self.nodes.borrow()[*dir].meta)
    }

    fn stat_at(&self, dir: &usize, name: &OsStr) -> Result<Option<Meta>, Error> {
        self.call();
        Ok(self
            .child(*dir, name)
            .map(|id| self.nodes.borrow()[id].meta))
    }

    fn read_link(&self, dir: &usize, name: &OsStr) -> Result<Vec<u8>, Errno> {
        self.call();
        let id = self.child(*dir, name).ok_or(Errno::NOENT)?;
        match &self.nodes.borrow()[id].body {
            Body::Link(to) => Ok(to.iter().copied().take(LIMIT).collect()),
            _ => Err(Errno::INVAL),
        }
    }

    fn read_file(
        &self,
        dir: usize,
        name: &OsStr,
        expected: &Meta,
        hook: &mut dyn FnMut(Stage),
        stop: &dyn Fn() -> bool,
    ) -> Result<String, Error> {
        self.call();
        let id = self.child(dir, name).ok_or(Error::Changed)?;
        let current = self.nodes.borrow()[id].meta;
        if current.kind != Kind::File || stamp(current)? != *expected {
            return Err(Error::Changed);
        }
        check(stop)?;
        hook(Stage::Verified);
        let Body::File(text) = self.nodes.borrow()[id].body.clone() else {
            return Err(Error::NotRegular);
        };
        hook(Stage::Read);
        if stamp(self.nodes.borrow()[id].meta)? != *expected {
            return Err(Error::Changed);
        }
        Ok(text)
    }
}

fn read(fake: &Fake, path: &str) -> Result<ConfigRead, Error> {
    fake.calls.set(0);
    observe(fake, Path::new(path), &|| fake.stop(), &mut |_| {})
}

fn text(r: Result<ConfigRead, Error>) -> Option<String> {
    r.unwrap().text
}

fn tree() -> Fake {
    let f = Fake::new();
    f.dir("/home")
        .dir("/home/u")
        .dir("/home/u/.config")
        .file("/home/u/.config/app.env", "KEY=/value")
        .dir("/etc")
        .dir("/data")
        .dir("/data/real")
        .file("/data/real/cfg", "linked");
    f
}

#[test]
fn present_and_absent_files() {
    let f = tree();
    assert_eq!(
        text(read(&f, "/home/u/.config/app.env")).unwrap(),
        "KEY=/value"
    );
    let absent = read(&f, "/home/u/.config/missing").unwrap();
    assert!(absent.text.is_none() && absent.links.is_empty());
    // A missing directory of the original path proves absence too.
    assert!(text(read(&f, "/home/u/none/app.env")).is_none());
    assert!(text(read(&f, "/home/u/x/../.config/app.env")).is_none());
    assert_eq!(
        text(read(&f, "/home/u/.config/./app.env")).unwrap(),
        "KEY=/value"
    );
    assert_eq!(
        text(read(&f, "/home/u/.config/../.config/app.env")).unwrap(),
        "KEY=/value"
    );
}

#[test]
fn links_are_followed_by_destination_and_recorded() {
    let f = tree();
    f.link("/home/u/rel", "../../data/real/cfg")
        .link("/home/u/abs", "/data/real/cfg")
        .link("/home/u/dirlink", "/data/real")
        .link("/home/u/chain", "rel");
    for (path, links) in [
        ("/home/u/rel", vec![("/home/u/rel", "../../data/real/cfg")]),
        ("/home/u/abs", vec![("/home/u/abs", "/data/real/cfg")]),
        (
            "/home/u/dirlink/cfg",
            vec![("/home/u/dirlink", "/data/real")],
        ),
        (
            "/home/u/chain",
            vec![
                ("/home/u/chain", "rel"),
                ("/home/u/rel", "../../data/real/cfg"),
            ],
        ),
    ] {
        let r = read(&f, path).unwrap();
        assert_eq!(r.text.as_deref(), Some("linked"), "{path}");
        let want: Vec<_> = links
            .iter()
            .map(|(a, b)| (PathBuf::from(a), OsString::from(b)))
            .collect();
        assert_eq!(r.links, want, "{path}");
    }
    // A missing file behind a link to an existing directory is absence.
    let r = read(&f, "/home/u/dirlink/none").unwrap();
    assert!(r.text.is_none());
    assert_eq!(r.links.len(), 1);
}

#[test]
fn a_missing_destination_is_not_absence() {
    let f = tree();
    f.link("/home/u/dangling", "missing")
        .link("/home/u/deep", "/data/none/cfg");
    for path in ["/home/u/dangling", "/home/u/dangling/file", "/home/u/deep"] {
        assert_eq!(read(&f, path).unwrap_err(), Error::Dangling, "{path}");
    }
}

#[test]
fn walks_are_bounded() {
    let f = tree();
    f.link("/home/u/loop", "loop");
    assert_eq!(read(&f, "/home/u/loop").unwrap_err(), Error::Binding);
    // Exactly MAX_LINKS links resolve; one more is refused.
    let mut prev = "/data/real/cfg".to_owned();
    for i in 0..=MAX_LINKS {
        let name = format!("/home/l{i}");
        f.link(&name, &prev);
        prev = name;
    }
    let last = MAX_LINKS - 1;
    assert_eq!(text(read(&f, &format!("/home/l{last}"))).unwrap(), "linked");
    assert_eq!(
        read(&f, &format!("/home/l{MAX_LINKS}")).unwrap_err(),
        Error::Binding
    );
    // Paths and destinations must stay below the limit.
    let long = format!("/{}", "a".repeat(LIMIT - 1));
    assert_eq!(read(&f, &long).unwrap_err(), Error::Binding);
    assert!(read(&f, &format!("/{}", "a".repeat(LIMIT - 2))).is_ok());
    f.link("/home/u/far", &format!("/{}", "b".repeat(LIMIT)));
    assert_eq!(read(&f, "/home/u/far").unwrap_err(), Error::Binding);
    // More than MAX_STEPS components, however short. A namespace without a
    // path limit isolates the step bound.
    let f = Fake::new();
    f.dir("/d").file("/d/f", "x");
    let short = format!("/d{}/f", "/.".repeat(20));
    assert_eq!(text(read(&f, &short)).unwrap(), "x");
    let many = format!("/d{}/f", "/.".repeat(MAX_STEPS));
    struct Unbounded<'a>(&'a Fake);
    impl Namespace for Unbounded<'_> {
        type Dir = usize;
        const PATH_LIMIT: usize = usize::MAX;
        fn open_dir(&self, p: &Path) -> Result<usize, Errno> {
            self.0.open_dir(p)
        }
        fn stat_dir(&self, d: &usize) -> Result<Meta, Error> {
            self.0.stat_dir(d)
        }
        fn stat_at(&self, d: &usize, n: &OsStr) -> Result<Option<Meta>, Error> {
            self.0.stat_at(d, n)
        }
        fn read_link(&self, d: &usize, n: &OsStr) -> Result<Vec<u8>, Errno> {
            self.0.read_link(d, n)
        }
        fn read_file(
            &self,
            d: usize,
            n: &OsStr,
            e: &Meta,
            h: &mut dyn FnMut(Stage),
            s: &dyn Fn() -> bool,
        ) -> Result<String, Error> {
            self.0.read_file(d, n, e, h, s)
        }
    }
    let r = observe(&Unbounded(&f), Path::new(&many), &|| false, &mut |_| {});
    assert_eq!(r.unwrap_err(), Error::Binding);
    // Neither relative paths nor NUL bytes are bound.
    for bad in ["home/u/.config/app.env", "", "/home/u\0/x"] {
        assert_eq!(
            bind(&f, Path::new(bad), &|| false).err(),
            Some(Error::Binding),
            "{bad:?}"
        );
    }
}

#[test]
fn only_regular_files_are_read() {
    let f = tree();
    f.add("/etc/fifo", Kind::Other, Body::Other);
    f.link("/etc/to-fifo", "fifo");
    f.file("/etc/big", "x");
    f.set("/etc/big", |m| m.size = CONFIG_LIMIT + 1);
    for (path, error) in [
        ("/home/u/.config", Error::NotRegular),
        ("/home/u/.config/", Error::NotRegular),
        ("/etc/fifo", Error::NotRegular),
        ("/etc/to-fifo", Error::NotRegular),
        ("/home/u/.config/app.env/x", Error::NotRegular),
        ("/etc/big", Error::TooLarge),
    ] {
        assert_eq!(read(&f, path).unwrap_err(), error, "{path}");
    }
}

#[test]
fn a_missing_birth_time_makes_the_observation_incomplete() {
    for (path, missing) in [
        ("/home/u/.config/app.env", "/home/u/.config/app.env"),
        ("/home/u/.config/app.env", "/home"),
        ("/home/u/.config/absent", "/home/u/.config"),
    ] {
        let f = tree();
        f.set(missing, |m| m.btime = 0);
        assert_eq!(read(&f, path).unwrap_err(), Error::Incomplete, "{missing}");
    }
    let f = tree();
    f.set("/home/u/.config/app.env", |m| m.ino = 0);
    assert_eq!(
        read(&f, "/home/u/.config/app.env").unwrap_err(),
        Error::Incomplete
    );
    // Directory activity is not a change; a file's is.
    let f = tree();
    let stamped = stamp(f.nodes.borrow()[f.find("/home").unwrap()].meta).unwrap();
    f.set("/home", |m| {
        m.mtime += 1;
        m.ctime += 1;
        m.size += 1;
        m.nlink += 1;
        m.atime += 1;
    });
    assert_eq!(
        stamp(f.nodes.borrow()[f.find("/home").unwrap()].meta).unwrap(),
        stamped
    );
}

/// A zero birth time binds only with the platform's explicit observation
/// of the epoch. The flag is part of the stamp, so losing it is a change.
#[test]
fn a_reported_epoch_birth_time_binds() {
    let epoch = |m: &mut Meta| {
        m.btime = 0;
        m.epoch_birth = true;
    };

    for (path, at) in [
        ("/home/u/.config/app.env", "/home/u/.config/app.env"),
        ("/home/u/.config/app.env", "/home"),
        ("/home/u/.config/app.env", "/"),
        ("/home/u/.config/absent", "/home/u/.config"),
    ] {
        let f = tree();
        f.set(at, epoch);
        let got = read(&f, path).unwrap();
        assert_eq!(got.text.is_some(), !path.ends_with("absent"), "{at}");
    }

    // Every component at once, as on an image built with zeroed times.
    let f = tree();

    for at in ["/", "/home", "/home/u", "/home/u/.config"] {
        f.set(at, epoch);
    }

    f.set("/home/u/.config/app.env", epoch);
    assert_eq!(
        text(read(&f, "/home/u/.config/app.env")).unwrap(),
        "KEY=/value"
    );

    // The evidence disappears at each call of the observation in turn: the
    // read is refused, never bound through a zero without its evidence.
    let leaf = "/home/u/.config/app.env";
    let total = {
        let probe = tree();
        probe.set(leaf, epoch);
        read(&probe, leaf).unwrap();
        probe.calls.get()
    };
    let mut refused = 0;

    for call in 1..=total {
        let f = tree();
        f.set(leaf, epoch);
        f.at(call, move |f| f.set(leaf, |m| m.epoch_birth = false));

        match read(&f, leaf) {
            Err(Error::Changed | Error::Incomplete) => refused += 1,
            // Only after the last examination of the file.
            Ok(got) => assert_eq!(got.text.as_deref(), Some("KEY=/value"), "{call}"),
            Err(e) => panic!("call {call}: {e:?}"),
        }
    }

    assert!(refused > 0);

    // The flag never rescues another missing field.
    let f = tree();
    f.set("/home/u/.config/app.env", |m| {
        epoch(m);
        m.ino = 0;
    });
    assert_eq!(
        read(&f, "/home/u/.config/app.env").unwrap_err(),
        Error::Incomplete
    );
}

/// Applies `change` at every call of a successful walk in turn: the
/// observation reports the state before or after the change, consistently,
/// or the change itself.
fn every_call(path: &str, setup: impl Fn() -> Fake, change: impl Fn(&Fake) + Clone + 'static) {
    let (total, before) = {
        let f = setup();
        let r = read(&f, path).unwrap();
        (f.calls.get(), r.text)
    };
    let after = {
        let f = setup();
        change(&f);
        read(&f, path).map(|r| r.text)
    };
    let mut changed = 0;
    for call in 1..=total {
        let f = setup();
        let g = change.clone();
        f.at(call, move |f| g(f));
        match read(&f, path) {
            Ok(r) => assert!(
                r.text == before || Ok(&r.text) == after.as_ref(),
                "{path} at call {call}"
            ),
            Err(e) => {
                assert!(
                    matches!(e, Error::Changed | Error::Binding | Error::Dangling),
                    "{path} at call {call}: {e:?}"
                );
                changed += 1;
            }
        }
    }
    assert!(changed > 0, "{path}: no call detected the change");
}

#[test]
fn changes_between_steps_are_detected() {
    let setup = || {
        let f = tree();
        f.link("/home/u/cfg", "/data/real/cfg");
        f
    };
    // A replaced directory, file or link never passes as the original.
    every_call("/home/u/.config/app.env", tree, |f| {
        f.replace("/home/u/.config")
    });
    every_call("/home/u/.config/app.env", tree, |f| {
        f.replace("/home/u/.config/app.env")
    });
    every_call("/home/u/cfg", setup, |f| f.replace("/home/u/cfg"));
    every_call("/home/u/cfg", setup, |f| f.replace("/data/real"));
    // A rewrite of the file in place changes its stamp.
    every_call("/home/u/.config/app.env", tree, |f| {
        f.set("/home/u/.config/app.env", |m| m.mtime += 1)
    });
    // A file that appears or disappears during the observation.
    every_call("/home/u/.config/late", tree, |f| {
        f.file("/home/u/.config/late", "new");
    });
    every_call("/home/u/.config/app.env", tree, |f| {
        f.remove("/home/u/.config/app.env")
    });
    // A link redirected between its first and second binding.
    every_call("/home/u/cfg", setup, |f| {
        f.remove("/home/u/cfg");
        f.link("/home/u/cfg", "../../data/real/cfg");
    });
}

#[test]
fn cancellation_is_observed_at_every_step() {
    let f = tree();
    f.link("/home/u/cfg", "/data/real/cfg");
    for path in ["/home/u/cfg", "/home/u/.config/absent"] {
        let total = {
            read(&f, path).unwrap();
            f.calls.get()
        };
        for after in 0..total {
            f.stop_after.set(after);
            assert_eq!(
                read(&f, path).unwrap_err(),
                Error::Cancelled,
                "{path} {after}"
            );
        }
        f.stop_after.set(usize::MAX);
    }
}

#[test]
fn stages_are_reported_in_order() {
    let f = tree();
    let mut seen = Vec::new();
    observe(
        &f,
        Path::new("/home/u/.config/app.env"),
        &|| false,
        &mut |s| seen.push(s),
    )
    .unwrap();
    assert_eq!(seen, [Stage::Examined, Stage::Verified, Stage::Read]);
}

#[test]
fn relative_paths_resolve_against_the_working_directory() {
    let f = tree();
    let cwd = || Some(PathBuf::from("/home/u"));
    let r = discover(&f, Path::new(".config/app.env"), &|| false, &cwd).unwrap();
    assert_eq!(r.text.as_deref(), Some("KEY=/value"));
    assert_eq!(
        discover(&f, Path::new(".config/app.env"), &|| false, &|| None).unwrap_err(),
        Error::Binding
    );
    assert_eq!(
        discover(&f, Path::new("x"), &|| true, &cwd).unwrap_err(),
        Error::Cancelled
    );
}

#[test]
fn errors_map_by_meaning() {
    assert_eq!(error(Errno::ACCESS), Error::Inaccessible);
    assert_eq!(error(Errno::PERM), Error::Inaccessible);
    for e in [Errno::NOENT, Errno::NOTDIR, Errno::LOOP] {
        assert_eq!(error(e), Error::Binding);
    }
    assert_eq!(error(Errno::IO), Error::Io(Errno::IO.raw_os_error()));
}
