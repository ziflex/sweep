//! Native tests of the Linux provider (LINUX.1a). Every fixture lives in a
//! fresh temporary directory and is scanned by a real `Engine<Linux>`. No
//! test reads the developer's data: outside the fixtures only the metadata
//! of `/`, `/proc`, `/proc/self` and `/dev/null` is examined. The ignored
//! `mounts_*` tests use privileged fixtures that
//! `scripts/linux_mounts.sh` prepares beforehand (`SWEEP_LINUX_MOUNTS`),
//! including an untriggered systemd automount when systemd is running; the
//! automount test compares `/proc/self/mountinfo` before and after. The
//! capacity cases also read this process's mount table and the figures of
//! the mounts it lists.
#![cfg(target_os = "linux")]
// Tests must create fixtures; the read-only guard applies to library code.
#![allow(clippy::disallowed_methods)]

use crossbeam_channel::{Receiver, Sender, bounded};
use std::collections::{BTreeSet, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use sweep::platform::linux::{Linux, config, mounts};
use sweep::platform::mountinfo::{self, Mount};
use sweep::platform::{DirReader, ErrClass, FileId, FsError, Kind, Listing, Meta, Provider};
use sweep::platform::{Resolved, SysOp};
use sweep::report;
use sweep::scanner::{CancelToken, Engine, ScanOptions};
use sweep::storage::{IssueOp, NodeId, RootStatus, ScanResult, State};
use sweep::targets::ConfigError;

#[path = "support/driver.rs"]
mod driver;
// The selection rules of the full scan study, which no library code uses.
#[allow(dead_code)]
#[path = "../examples/full_scan/home.rs"]
mod home;
#[allow(dead_code)]
#[path = "../examples/full_scan/names.rs"]
mod names;
#[allow(dead_code, unused_imports)]
#[path = "../examples/full_scan/native.rs"]
mod native;
#[allow(dead_code)]
#[path = "../examples/full_scan/plan.rs"]
mod plan;
#[allow(dead_code)]
#[path = "../examples/full_scan/scope.rs"]
mod scope;

fn linux() -> Linux {
    Linux::new().expect("this host offers openat2 and statx mount IDs")
}

fn tmp() -> (tempfile::TempDir, PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let p = fs::canonicalize(d.path()).unwrap();
    (d, p)
}

fn opts(roots: &[&Path]) -> ScanOptions {
    ScanOptions::new(roots.iter().map(|r| r.to_path_buf()).collect())
}

fn scan_with<P: Provider>(p: P, roots: &[&Path], workers: usize) -> ScanResult {
    Engine::new(p, workers)
        .scan(&opts(roots), &CancelToken::new(), None)
        .unwrap()
}

fn scan(roots: &[&Path], workers: usize) -> ScanResult {
    scan_with(linux(), roots, workers)
}

fn try_find(r: &ScanResult, path: &Path) -> Option<NodeId> {
    let mut found = None;
    for &t in r.trees() {
        r.walk(t, |n| {
            if found.is_none() && n.path() == path {
                found = Some(n.id());
            }
            true
        });
    }
    found
}

fn find(r: &ScanResult, path: &Path) -> NodeId {
    try_find(r, path).unwrap_or_else(|| panic!("{} not found", path.display()))
}

fn is_root() -> bool {
    let root = rustix::process::geteuid().is_root();
    if root {
        eprintln!("skipping: running as root, which bypasses permission checks");
    }
    root
}

/// A regular file of `len` bytes (and its missing parent directories).
fn write(path: impl AsRef<Path>, len: usize) {
    let path = path.as_ref();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, vec![7u8; len]).unwrap();
}

fn mkfifo(path: &Path) {
    rustix::fs::mknodat(
        rustix::fs::CWD,
        path,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::from_raw_mode(0o644),
        0,
    )
    .unwrap();
}

/// A scan result as normalized JSON v1: everything except timing, the
/// worker count and access times (listing a directory may update its own).
fn normalized(r: &ScanResult) -> serde_json::Value {
    let o = report::Options {
        depth: 64,
        ..report::Options::default()
    };
    let rep = report::build_scan(r, o, &report::Meta::new("test", std::time::UNIX_EPOCH));
    let mut buf = Vec::new();
    report::write_json(&mut buf, &rep).unwrap();
    let mut v: serde_json::Value = serde_json::from_slice(&buf).unwrap();
    strip(
        &mut v,
        &["started_at", "duration_ms", "workers", "accessed_at"],
    );
    v
}

fn strip(v: &mut serde_json::Value, keys: &[&str]) {
    match v {
        serde_json::Value::Object(m) => {
            for k in keys {
                m.remove(*k);
            }
            for x in m.values_mut() {
                strip(x, keys);
            }
        }
        serde_json::Value::Array(a) => a.iter_mut().for_each(|x| strip(x, keys)),
        _ => {}
    }
}

fn has_key(v: &serde_json::Value, key: &str) -> bool {
    match v {
        serde_json::Value::Object(m) => m.contains_key(key) || m.values().any(|x| has_key(x, key)),
        serde_json::Value::Array(a) => a.iter().any(|x| has_key(x, key)),
        _ => false,
    }
}

// ------------------------------------------------------------ delegation

type Hook = Arc<dyn Fn(&Path) + Send + Sync>;
type BatchHook = Arc<dyn Fn(&Path, &Listing) + Send + Sync>;

/// A delegating provider whose hooks run synchronously on the worker at
/// fixed points: before and after `open_dir`, after each batch of a
/// directory and when its reader is dropped. A hook changes the fixture
/// or waits on a gate, so every race below is deterministic.
struct Hooked<P> {
    inner: P,
    before_open: Hook,
    after_open: Hook,
    between: BatchHook,
    closed: Hook,
    batch: Option<usize>,
}

impl<P> std::fmt::Debug for Hooked<P> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Hooked")
    }
}

impl<P: Provider> Hooked<P> {
    fn new(inner: P) -> Hooked<P> {
        Hooked {
            inner,
            before_open: Arc::new(|_| {}),
            after_open: Arc::new(|_| {}),
            between: Arc::new(|_, _| {}),
            closed: Arc::new(|_| {}),
            batch: None,
        }
    }
}

struct HookedDir<D> {
    inner: D,
    path: PathBuf,
    between: BatchHook,
    closed: Hook,
    batch: Option<usize>,
}

impl<D: DirReader> DirReader for HookedDir<D> {
    fn read_batch(&mut self, out: &mut Listing, max: usize) -> Result<bool, FsError> {
        let r = self.inner.read_batch(out, self.batch.unwrap_or(max));
        if r == Ok(true) {
            (self.between)(&self.path, out);
        }
        r
    }
}

impl<D> Drop for HookedDir<D> {
    fn drop(&mut self) {
        (self.closed)(&self.path);
    }
}

impl<P: Provider> Provider for Hooked<P> {
    type Dir = HookedDir<P::Dir>;

    const POLL_LISTINGS: bool = P::POLL_LISTINGS;

    fn resolve_root(&self, p: &Path) -> Result<Resolved, FsError> {
        self.inner.resolve_root(p)
    }

    fn lstat(&self, p: &Path) -> Result<Meta, FsError> {
        self.inner.lstat(p)
    }

    fn open_dir(&self, p: &Path, e: FileId) -> Result<Self::Dir, FsError> {
        (self.before_open)(p);
        let inner = self.inner.open_dir(p, e)?;
        (self.after_open)(p);
        Ok(HookedDir {
            inner,
            path: p.to_path_buf(),
            between: self.between.clone(),
            closed: self.closed.clone(),
            batch: self.batch,
        })
    }
}

// ------------------------------------------------------- capabilities

#[test]
fn provider_is_available_on_this_host() {
    linux();
}

/// `statx` (major/minor) encodes devices as `lstat` (`st_dev`) does, and
/// `open_dir` accepts the identity discovery recorded.
#[test]
fn device_encodings_agree() {
    let (_d, root) = tmp();
    write(root.join("f"), 10);
    let p = linux();
    for path in [
        root.clone(),
        root.join("f"),
        PathBuf::from("/"),
        PathBuf::from("/proc"),
        PathBuf::from("/dev/null"),
    ] {
        let m = p.lstat(&path).unwrap();
        let std = fs::symlink_metadata(&path).unwrap();
        assert_eq!((m.dev, m.ino), (std.dev(), std.ino()), "{}", path.display());
    }
    let id = p.lstat(&root).unwrap().id();
    p.open_dir(&root, id).unwrap();
}

// ----------------------------------------------------------------- names

#[test]
fn names_are_bytes() {
    let (_d, root) = tmp();
    let raw = OsStr::from_bytes(b"raw-\xff-name");
    let long = "n".repeat(255);
    for name in [
        OsStr::new("Case"),
        OsStr::new("case"),
        raw,
        OsStr::new(&long),
    ] {
        write(root.join(name), 100);
    }
    let r = scan(&[&root], 2);
    assert!(r.complete());
    assert_eq!(r.totals().files, 4);
    for name in [
        OsStr::new("Case"),
        OsStr::new("case"),
        raw,
        OsStr::new(&long),
    ] {
        let n = r.node(find(&r, &root.join(name)));
        assert_eq!(
            (n.kind(), n.state(), n.logical()),
            (Kind::File, State::Scanned, 100)
        );
        assert_eq!(n.name_bytes(), name.as_bytes());
    }
}

/// Directories are opened by absolute path: up to 4095 bytes they are read;
/// beyond, `ENAMETOOLONG` makes them unreadable, never silently skipped.
#[test]
fn paths_near_the_limit_and_beyond() {
    const NEAR: usize = 4090;
    let (_d, root) = tmp();
    let mut deep = root.clone();
    while deep.as_os_str().len() + 1 + 200 + 2 <= NEAR {
        deep.push("d".repeat(200));
    }
    let last = NEAR - deep.as_os_str().len() - 1;
    deep.push("e".repeat(last));
    assert_eq!(deep.as_os_str().len(), NEAR);
    fs::create_dir_all(&deep).unwrap();
    write(deep.join("f"), 10);
    // Too long for an absolute path: create it relative to its parent.
    let flags = rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::DIRECTORY;
    let parent = rustix::fs::open(&deep, flags, rustix::fs::Mode::empty()).unwrap();
    rustix::fs::mkdirat(
        &parent,
        "beyond-the-limit",
        rustix::fs::Mode::from_raw_mode(0o755),
    )
    .unwrap();
    let beyond = deep.join("beyond-the-limit");
    assert!(beyond.as_os_str().len() > 4095);

    let r = scan(&[&root], 2);
    let d = r.node(find(&r, &deep));
    assert_eq!(d.state(), State::Scanned);
    assert_eq!(r.node(find(&r, &deep.join("f"))).state(), State::Scanned);
    let b = r.node(find(&r, &beyond));
    assert_eq!(b.state(), State::Unreadable);
    let issue = b.issues()[0];
    assert_eq!(
        (issue.op, issue.err.errno),
        (IssueOp::Readdir, libc::ENAMETOOLONG)
    );
    assert_eq!(r.totals().files, 1);
    assert!(!r.complete());
}

// ----------------------------------------------------------------- roots

#[test]
fn duplicate_and_nested_roots_add_nothing() {
    let (_d, root) = tmp();
    write(root.join("a/f"), 1000);
    let single = scan(&[&root], 2);
    let nested = root.join("a");
    let file = root.join("a/f");
    let r = scan(&[&root, &root, &nested, &file], 2);
    let status: Vec<_> = r.roots().iter().map(|x| x.status).collect();
    assert_eq!(
        status,
        [
            RootStatus::Scanned,
            RootStatus::Duplicate,
            RootStatus::Covered,
            RootStatus::Covered
        ]
    );
    assert_eq!(r.node(r.roots()[3].node.unwrap()).path(), file);
    assert_eq!(r.totals(), single.totals());
}

/// Run the real driver through its last volume event, even if there are
/// no eligible roots. Discovery must never consult the host's settings.
fn explorer_volumes(roots: &[&Path], lookup: sweep::tui::driver::VolumeOf) -> Vec<PathBuf> {
    use sweep::tui::driver::DriverEvent;
    let driver = driver::spawn(Arc::new(Engine::new(linux(), 1)), lookup);
    assert!(driver.start(driver::start(1, roots)));
    assert!(matches!(
        driver::next(&driver),
        DriverEvent::Discovered { .. }
    ));
    assert!(matches!(
        driver::next(&driver),
        DriverEvent::Finished { .. }
    ));
    let DriverEvent::Volumes { volumes, .. } = driver::next(&driver) else {
        panic!("missing volume event");
    };
    volumes.into_iter().map(|v| v.mount_point).collect()
}

#[test]
fn explorer_omits_the_volume_of_a_final_symlink_target() {
    let (_tmp, root) = tmp();
    let normal = root.join("normal");
    fs::create_dir(&normal).unwrap();
    let link = root.join("link");
    symlink("/dev/null", &link).unwrap();
    let here = mounts::volume_of(&normal).unwrap().mount_point;
    let destination = mounts::volume_of(Path::new("/dev/null"))
        .unwrap()
        .mount_point;
    assert_ne!(here, destination);
    // Explicit disk paths still follow the link.
    let out = Command::new(env!("CARGO_BIN_EXE_sweep"))
        .args(["disk", "--json"])
        .arg(&link)
        .env_clear()
        .env("HOME", &root)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        doc["volumes"][0]["mount_point"],
        destination.to_str().unwrap()
    );

    let (record, calls) = crossbeam_channel::unbounded();
    let volumes = explorer_volumes(
        &[&link, &normal],
        Arc::new(move |p| {
            record.send(p.to_path_buf()).unwrap();
            mounts::volume_of(p)
        }),
    );
    assert_eq!(volumes, [here]);
    assert_eq!(calls.try_iter().collect::<Vec<_>>(), [normal]);
}

#[test]
fn final_symlink_root_is_recorded_not_followed() {
    let (_d, root) = tmp();
    write(root.join("dir/f"), 1000);
    symlink(root.join("dir"), root.join("link")).unwrap();
    let link = root.join("link");
    let r = scan(&[&link], 2);
    let n = r.node(r.roots()[0].node.unwrap());
    assert_eq!(n.kind(), Kind::Symlink);
    assert_eq!(n.issues()[0].class(), ErrClass::SymlinkNotFollowed);
    assert_eq!(r.totals().files, 0);
}

#[test]
fn missing_root() {
    let (_d, root) = tmp();
    let gone = root.join("nope");
    let r = scan(&[&gone], 2);
    assert_eq!(r.roots()[0].status, RootStatus::Missing);
    assert!(r.trees().is_empty());
}

// --------------------------------------------------------------- objects

/// Per-path bytes count every link; unique bytes count the allocation
/// once; a nested file root binds to its own link, not another one.
#[test]
fn hard_links_are_one_allocation() {
    let (_d, root) = tmp();
    write(root.join("a"), 10_000);
    fs::hard_link(root.join("a"), root.join("b")).unwrap();
    fs::create_dir(root.join("sub")).unwrap();
    fs::hard_link(root.join("a"), root.join("sub/c")).unwrap();
    let r = scan(&[&root], 4);
    let alloc = fs::metadata(root.join("a")).unwrap().blocks() * 512;
    let s = r.node(find(&r, &root)).stats();
    let dirs: u64 = [&root, &root.join("sub")]
        .iter()
        .map(|p| fs::metadata(p).unwrap().blocks() * 512)
        .sum();
    assert_eq!(s.files, 3);
    assert_eq!(s.allocated, 3 * alloc + dirs);
    assert_eq!(s.unique, alloc + dirs);
    for n in ["a", "b", "sub/c"] {
        assert_eq!(r.node(find(&r, &root.join(n))).nlink(), 3);
    }

    let c = root.join("sub/c");
    let r = scan(&[&root, &c], 4);
    assert_eq!(r.roots()[1].status, RootStatus::Covered);
    assert_eq!(r.node(r.roots()[1].node.unwrap()).path(), c);
    // A file root's namespace entry is (parent identity, requested name):
    // Linux has no other stored spelling.
    let b = root.join("b");
    let resolved = linux().resolve_root(&b).unwrap();
    assert_eq!(resolved.name.as_deref(), Some(&b"b"[..]));
    assert_eq!(resolved.parent, Some(linux().lstat(&root).unwrap().id()));
    let r = scan(&[&b], 1);
    assert_eq!(r.node(r.roots()[0].node.unwrap()).path(), b);
}

#[test]
fn sparse_files_fifos_and_sockets() {
    let (_d, root) = tmp();
    let f = fs::File::create(root.join("sparse")).unwrap();
    f.set_len(16 << 20).unwrap();
    drop(f);
    // A FIFO without a writer would block a reader: it is never opened.
    mkfifo(&root.join("fifo"));
    let _socket = std::os::unix::net::UnixListener::bind(root.join("socket")).unwrap();
    let r = scan(&[&root], 2);
    let sparse = r.node(find(&r, &root.join("sparse")));
    assert_eq!(sparse.logical(), 16 << 20);
    assert!(sparse.allocated() < 1 << 20, "{}", sparse.allocated());
    for n in ["fifo", "socket"] {
        let n = r.node(find(&r, &root.join(n)));
        assert_eq!((n.kind(), n.state()), (Kind::Other, State::Scanned));
    }
    assert_eq!((r.totals().files, r.totals().others), (1, 2));
    assert!(r.complete());
}

#[test]
fn symlinks_are_never_followed() {
    let (_d, root) = tmp();
    write(root.join("a/f"), 100);
    symlink(root.join("a"), root.join("to-a")).unwrap();
    symlink(&root, root.join("a/up")).unwrap(); // a cycle if it were followed
    symlink("/proc", root.join("outside")).unwrap();
    let r = scan(&[&root], 2);
    // Below the root: the directory `a`, its file and three links.
    assert_eq!(
        (r.totals().files, r.totals().symlinks, r.totals().dirs),
        (1, 3, 1)
    );
    assert!(r.complete());
}

// ----------------------------------------------------------------- races

/// LINUX.0a L2: an ancestor renamed and replaced by a symbolic link to the
/// same directory keeps every identity, so only an all-component link check
/// (`RESOLVE_NO_SYMLINKS`) can refuse the path.
#[test]
fn ancestor_replaced_by_a_link_to_itself_is_changed() {
    let (_d, root) = tmp();
    write(root.join("a/b/c/f"), 100);
    let target = root.join("a/b/c");
    let original = fs::metadata(&target).unwrap().ino();
    let mut p = Hooked::new(linux());
    let (t, a) = (target.clone(), root.join("a"));
    p.before_open = Arc::new(move |path| {
        if path == t {
            fs::rename(&a, a.with_extension("moved")).unwrap();
            symlink("a.moved", &a).unwrap();
            // Through the link, the same object answers: an identity check
            // alone would accept it.
            assert_eq!(fs::metadata(&t).unwrap().ino(), original);
        }
    });
    let r = scan_with(p, &[&root], 2);
    let c = r.node(find(&r, &target));
    assert_eq!(c.state(), State::Unreadable);
    let e = c.issues()[0].err;
    assert_eq!(
        (e.sys, e.class, e.errno),
        (SysOp::Open, ErrClass::Changed, libc::ELOOP)
    );
    assert_eq!(r.totals().files, 0);
}

#[test]
fn replaced_directory_fails_identity() {
    let (_d, root) = tmp();
    write(root.join("a/f"), 100);
    let target = root.join("a");
    let mut p = Hooked::new(linux());
    let t = target.clone();
    p.before_open = Arc::new(move |path| {
        if path == t {
            fs::rename(&t, t.with_extension("old")).unwrap();
            fs::create_dir(&t).unwrap();
        }
    });
    let r = scan_with(p, &[&root], 2);
    let a = r.node(find(&r, &target));
    assert_eq!(a.state(), State::Unreadable);
    let e = a.issues()[0].err;
    assert_eq!((e.sys, e.class), (SysOp::Verify, ErrClass::Changed));
}

/// Names listed by one `getdents64` call stay queued across batches; one
/// removed before its `statx` is a warning, and the directory complete.
#[test]
fn names_vanishing_after_listing_are_warnings() {
    let (_d, root) = tmp();
    let dir = root.join("d");
    for i in 0..10 {
        write(dir.join(format!("f{i}")), 10);
    }
    let mut p = Hooked::new(linux());
    p.batch = Some(1);
    let (t, once) = (dir.clone(), AtomicBool::new(true));
    p.between = Arc::new(move |path, listed| {
        if path == t && once.swap(false, Ordering::SeqCst) {
            let kept = listed.name(&listed.entries()[0]).to_vec();
            for i in 0..10 {
                let name = format!("f{i}");
                if name.as_bytes() != kept {
                    fs::remove_file(t.join(name)).unwrap();
                }
            }
        }
    });
    let r = scan_with(p, &[&root], 2);
    let d = r.node(find(&r, &dir));
    assert_eq!(d.state(), State::Scanned);
    assert_eq!(d.child_count(), 1);
    assert_eq!(d.issues().len(), 9);
    for i in d.issues() {
        assert_eq!(
            (i.op, i.err.class, i.warning),
            (IssueOp::Lstat, ErrClass::Vanished, true)
        );
    }
    assert!(r.complete(), "vanished names are warnings");
    assert_eq!(r.totals().files, 1);
}

/// LINUX.0a L1: `getdents64` on a directory removed after it was opened
/// fails with ENOENT; it is never committed as a complete, empty listing.
#[test]
fn directory_removed_after_open_is_unreadable() {
    let (_d, root) = tmp();
    let gone = root.join("gone");
    fs::create_dir(&gone).unwrap();
    write(root.join("keep"), 10);
    let mut p = Hooked::new(linux());
    let t = gone.clone();
    p.after_open = Arc::new(move |path| {
        if path == t {
            fs::remove_dir(&t).unwrap();
        }
    });
    let r = scan_with(p, &[&root], 2);
    let g = r.node(find(&r, &gone));
    assert_eq!(g.state(), State::Unreadable);
    let i = g.issues()[0];
    assert_eq!(
        (i.op, i.err.sys, i.err.class, i.err.errno),
        (
            IssueOp::Readdir,
            SysOp::Readdir,
            ErrClass::Vanished,
            libc::ENOENT
        )
    );
    assert!(!r.complete());
}

// ---------------------------------------------------------------- access

#[test]
fn mode_zero_directory_is_permission_denied() {
    if is_root() {
        return;
    }
    let (_d, root) = tmp();
    write(root.join("locked/f"), 10);
    write(root.join("ok"), 10);
    fs::set_permissions(root.join("locked"), fs::Permissions::from_mode(0o000)).unwrap();
    let r = scan(&[&root], 2);
    fs::set_permissions(root.join("locked"), fs::Permissions::from_mode(0o755)).unwrap();
    let n = r.node(find(&r, &root.join("locked")));
    assert_eq!(n.state(), State::Unreadable);
    assert_eq!(n.issues()[0].class(), ErrClass::Permission);
    assert!(!r.complete());
    assert_eq!(r.totals().files, 1);
}

/// A readable but unsearchable directory lists its names, and none of them
/// can be examined: unreadable entries with the listed kind, no size, and
/// totals that are lower bounds (LINUX.0a B4).
#[test]
fn unsearchable_directory_lists_unreadable_entries() {
    if is_root() {
        return;
    }
    let (_d, root) = tmp();
    let dir = root.join("listed");
    write(dir.join("f"), 4000);
    write(dir.join("g"), 0);
    fs::create_dir(dir.join("s")).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o400)).unwrap();
    let r = scan(&[&root], 2);
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    let d = r.node(find(&r, &dir));
    assert_eq!(d.state(), State::Scanned, "the listing itself succeeded");
    for (name, kind) in [("f", Kind::File), ("g", Kind::File), ("s", Kind::Dir)] {
        let n = r.node(find(&r, &dir.join(name)));
        assert_eq!((n.state(), n.kind()), (State::Unreadable, kind), "{name}");
        assert!(!n.has_meta(), "{name}");
        assert_eq!(n.allocated(), 0, "{name}");
        assert_eq!(n.issues()[0].class(), ErrClass::Permission, "{name}");
    }
    assert!(!r.complete());
    let json = normalized(&r);
    assert_eq!(json["totals"]["lower_bound"], true);
    assert_eq!(json["totals"]["unreadable"], 3);
}

// -------------------------------------------------------------- metadata

/// procfs reports no birth time: the weak sentinel 0, and no `created_at`.
#[test]
fn proc_has_no_birth_time() {
    let p = linux();
    let r = p.resolve_root(Path::new("/proc/self")).unwrap();
    assert_eq!(r.meta.kind, Kind::Symlink);
    assert_eq!(r.meta.btime, 0);
    assert!(!r.meta.epoch_birth);
    assert_eq!(p.lstat(Path::new("/proc")).unwrap().btime, 0);
    let res = scan(&[Path::new("/proc/self")], 1);
    assert!(!has_key(&normalized(&res), "created_at"));

    // Where the filesystem reports one, it is kept.
    let (_d, root) = tmp();
    write(root.join("f"), 10);
    if p.lstat(&root.join("f")).unwrap().btime != 0 {
        assert!(has_key(&normalized(&scan(&[&root], 1)), "created_at"));
    }
}

// ------------------------------------------------------ bounded operation

#[test]
fn batches_keep_every_name_once() {
    let (_d, root) = tmp();
    let want: BTreeSet<Vec<u8>> = (0..513)
        .map(|i| format!("entry-{i:04}-{}", "x".repeat(i % 40)).into_bytes())
        .collect();
    for n in &want {
        write(root.join(OsStr::from_bytes(n)), 1);
    }
    let p = linux();
    let id = p.lstat(&root).unwrap().id();
    for max in [1, 256] {
        let mut dir = p.open_dir(&root, id).unwrap();
        let mut out = Listing::default();
        let mut added = Vec::new();
        loop {
            let before = out.len();
            let more = dir.read_batch(&mut out, max).unwrap();
            added.push(out.len() - before);
            if !more {
                break;
            }
        }
        let got: Vec<Vec<u8>> = out.entries().iter().map(|e| out.name(e).to_vec()).collect();
        let distinct: BTreeSet<Vec<u8>> = got.iter().cloned().collect();
        assert_eq!(got.len(), 513, "no duplicates, max {max}");
        assert_eq!(distinct, want, "no loss, max {max}");
        assert!(out.entries().iter().all(|e| e.error.is_none()));
        if max == 256 {
            assert_eq!(added, [256, 256, 1], "partial final batch");
        }
    }
    assert_eq!(scan(&[&root], 4).totals().files, 513);
}

fn rich_fixture(root: &Path) {
    write(root.join("a/b/c/one"), 10_000);
    write(root.join("a/b/two"), 300_000);
    write(root.join("a/.hidden"), 5);
    write(root.join("ünï cödé/日本語.txt"), 1234);
    fs::create_dir(root.join("empty")).unwrap();
    fs::hard_link(root.join("a/b/two"), root.join("ünï cödé/link")).unwrap();
    symlink(root.join("a"), root.join("to-a")).unwrap();
    for i in 0..300 {
        write(root.join(format!("many/f{i}")), i);
    }
    mkfifo(&root.join("a/fifo"));
}

#[test]
fn deterministic_across_workers() {
    let (_d, root) = tmp();
    rich_fixture(&root);
    let a = normalized(&scan(&[&root], 1));
    for workers in [4, 8] {
        assert_eq!(normalized(&scan(&[&root], workers)), a, "workers {workers}");
    }
}

/// Cancellation while a read is blocked returns a finalized partial result;
/// the late read cannot change it, and the engine keeps scanning.
#[test]
fn gated_cancellation_and_repeated_scans() {
    let (_d, root) = tmp();
    rich_fixture(&root);
    let clean = normalized(&scan(&[&root], 1));

    let (entered_tx, entered_rx): (Sender<()>, Receiver<()>) = bounded(1);
    let (release_tx, release_rx): (Sender<()>, Receiver<()>) = bounded(0);
    let mut p = Hooked::new(linux());
    let (gate, armed) = (root.join("a/b"), AtomicBool::new(true));
    p.before_open = Arc::new(move |path| {
        if path == gate && armed.swap(false, Ordering::SeqCst) {
            entered_tx.send(()).unwrap();
            let _ = release_rx.recv();
        }
    });
    // One worker: a later scan can only start once the late read is over.
    let engine = Engine::new(p, 1);
    let token = CancelToken::new();
    let partial = std::thread::scope(|s| {
        let job = s.spawn(|| engine.scan(&opts(&[&root]), &token, None).unwrap());
        entered_rx.recv().unwrap();
        token.cancel();
        job.join().unwrap()
    });
    assert!(partial.info().interrupted);
    assert!(!partial.complete());
    assert_eq!(
        r_state(&partial, &root.join("a/b")),
        Some(State::NotScanned)
    );
    let before = normalized(&partial);
    drop(release_tx);

    for _ in 0..2 {
        let again = engine
            .scan(&opts(&[&root]), &CancelToken::new(), None)
            .unwrap();
        assert!(again.complete());
        assert_eq!(normalized(&again), clean);
    }
    assert_eq!(
        normalized(&partial),
        before,
        "the finalized result is unchanged"
    );
    assert_eq!(engine.busy_threads(), 0);
}

fn r_state(r: &ScanResult, p: &Path) -> Option<State> {
    try_find(r, p).map(|n| r.node(n).state())
}

fn fd_count() -> usize {
    fs::read_dir("/proc/self/fd")
        .map(|d| d.count())
        .unwrap_or(0)
}

/// At most one open directory per worker, whatever the tree, plus the
/// `O_PATH` reference a worker holds only while it opens one: never more
/// than two descriptors per worker, and none left once `open_dir` returns.
#[test]
fn descriptors_bounded_by_workers() {
    // Other tests in this binary hold descriptors concurrently: take the
    // census in a child running only this test.
    const CHILD: &str = "SWEEP_LINUX_FD_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let status = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "descriptors_bounded_by_workers", "--nocapture"])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    let (_d, root) = tmp();
    for d in 0..40 {
        for f in 0..10 {
            write(root.join(format!("d{d}/e/f{f}")), 1);
        }
    }
    let workers = 4;
    let base = fd_count();
    {
        let p = linux();
        let dir = p.open_dir(&root, p.lstat(&root).unwrap().id()).unwrap();
        assert_eq!(
            fd_count(),
            base + 1,
            "the O_PATH reference outlived open_dir"
        );
        drop(dir);
        assert_eq!(fd_count(), base);
    }
    let peak = Arc::new(AtomicUsize::new(0));
    let census = Arc::new(Mutex::new(()));
    let mut p = Hooked::new(linux());
    let (pk, c) = (peak.clone(), census.clone());
    // Sample with the descriptor just opened; one census at a time, as
    // each listing of /proc/self/fd holds a descriptor of its own.
    p.after_open = Arc::new(move |_| {
        let _only = c.lock().unwrap();
        pk.fetch_max(fd_count(), Ordering::SeqCst);
    });
    let r = scan_with(p, &[&root], workers);
    assert_eq!(r.totals().files, 400);
    let extra = peak.load(Ordering::SeqCst).saturating_sub(base);
    assert!(extra <= 2 * workers, "peak extra descriptors {extra}");
    assert_eq!(fd_count(), base, "every descriptor was closed");
}

// ------------------------------------------------------------- read-only

#[derive(Debug, PartialEq)]
struct Snap {
    kind: String,
    len: u64,
    mode: u32,
    ino: u64,
    mtime: (i64, i64),
    ctime: (i64, i64),
}

fn snapshot(root: &Path) -> Vec<(PathBuf, Snap)> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(p) = stack.pop() {
        let m = fs::symlink_metadata(&p).unwrap();
        out.push((
            p.clone(),
            Snap {
                kind: format!("{:?}", m.file_type()),
                len: m.len(),
                mode: m.mode(),
                ino: m.ino(),
                mtime: (m.mtime(), m.mtime_nsec()),
                ctime: (m.ctime(), m.ctime_nsec()),
            },
        ));
        if m.is_dir() {
            for e in fs::read_dir(&p).unwrap() {
                stack.push(e.unwrap().path());
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Nothing observable changes (only access times may: listing a directory
/// is what updates it).
#[test]
fn scanning_is_read_only() {
    let (_d, root) = tmp();
    rich_fixture(&root);
    let before = snapshot(&root);
    for workers in [1, 4] {
        scan(&[&root], workers);
    }
    assert_eq!(snapshot(&root), before);
}

// ------------------------------------------------- privileged mount suite

/// The fixtures `scripts/linux_mounts.sh setup DIR` prepares, or `None`
/// (with an explicit message) when they were not prepared.
fn mounts() -> Option<PathBuf> {
    match std::env::var_os("SWEEP_LINUX_MOUNTS") {
        Some(p) => Some(PathBuf::from(p)),
        None => {
            eprintln!(
                "skipping: SWEEP_LINUX_MOUNTS is not set (prepare the fixtures with \
                 `sudo scripts/linux_mounts.sh setup DIR OWNER`)"
            );
            None
        }
    }
}

/// LINUX.0a L3. In an ext4 loop image: a tmpfs (another device), a bind
/// mount of a directory and of a file (same device, other mount IDs).
#[test]
#[ignore = "needs privileged mount fixtures (scripts/linux_mounts.sh)"]
fn mounts_boundaries_are_skipped() {
    let Some(m) = mounts() else { return };
    let tree = m.join("tree");
    let p = linux();
    assert_ne!(
        p.lstat(&tree.join("tmp")).unwrap().dev,
        p.lstat(&tree).unwrap().dev
    );
    assert_eq!(
        p.lstat(&tree.join("bind")).unwrap().dev,
        p.lstat(&tree).unwrap().dev
    );
    assert_eq!(
        p.lstat(&tree.join("leaf")).unwrap().dev,
        p.lstat(&tree).unwrap().dev
    );
    for workers in [1, 4] {
        let r = scan(&[&tree], workers);
        for (name, kind) in [
            ("tmp", Kind::Dir),
            ("bind", Kind::Dir),
            ("leaf", Kind::File),
        ] {
            let n = r.node(find(&r, &tree.join(name)));
            assert_eq!((n.state(), n.kind()), (State::OtherFs, kind), "{name}");
            assert!(n.mount_point(), "{name}");
            assert_eq!(n.child_count(), 0, "{name}");
        }
        let t = r.node(find(&r, &tree));
        assert_eq!(t.fs_boundaries_below(), 3);
        let s = t.stats();
        assert_eq!((s.files, s.skipped), (1, 3));
        assert!(r.complete());
    }
}

#[test]
#[ignore = "needs privileged mount fixtures (scripts/linux_mounts.sh)"]
fn mounts_explicit_roots_are_scanned() {
    let Some(m) = mounts() else { return };
    for (root, file) in [("tree/tmp", "t"), ("tree/bind", "g")] {
        let root = m.join(root);
        let r = scan(&[&root], 2);
        assert_eq!(r.roots()[0].status, RootStatus::Scanned);
        assert_eq!(r.node(find(&r, &root.join(file))).state(), State::Scanned);
        assert_eq!(r.totals().files, 1);
        assert!(r.complete());
    }
}

#[test]
#[ignore = "needs privileged mount fixtures (scripts/linux_mounts.sh)"]
fn mounts_cross_devices_measures_mounted_entries() {
    let Some(m) = mounts() else { return };
    let tree = m.join("tree");
    let mut o = opts(&[&tree]);
    o.cross_devices = true;
    let r = Engine::new(linux(), 2)
        .scan(&o, &CancelToken::new(), None)
        .unwrap();
    for name in ["tmp/t", "bind/g", "leaf", "plain/f"] {
        assert_eq!(
            r.node(find(&r, &tree.join(name))).state(),
            State::Scanned,
            "{name}"
        );
    }
    assert_eq!(r.totals().files, 4);
    assert_eq!(r.totals().skipped, 0);
    // `leaf` is `src/g` mounted over a name, and `bind/g` is the same file
    // through the directory bind mount: one allocation under two names
    // counts per name in `allocated` and once in `unique`.
    let g = r.node(find(&r, &tree.join("bind/g")));
    let leaf = r.node(find(&r, &tree.join("leaf")));
    assert!(g.alloc_id().is_some());
    assert_eq!(g.alloc_id(), leaf.alloc_id());
    assert!(g.allocated() > 0);
    let s = r.node(find(&r, &tree)).stats();
    assert_eq!(s.allocated - s.unique, g.allocated());
}

/// LINUX.2e. The loop image is a listed local ext4 filesystem; its bind
/// mounts report the same figures under their own mount points and are not
/// listed beside the image's root mount; blocks reserved for the superuser
/// (5% by `mkfs.ext4` default) are in neither Free now nor Used; nothing
/// that is not a block device is listed.
#[test]
#[ignore = "needs privileged mount fixtures (scripts/linux_mounts.sh)"]
fn mounts_capacity_of_the_loop_image() {
    let Some(m) = mounts() else { return };
    let m = fs::canonicalize(m).unwrap();
    let base = mounts::volume_of(&m.join("tree/plain")).unwrap();
    assert_eq!(base.mount_point, m, "{base:?}");
    assert_eq!(base.fs_type, "ext4");
    assert!(base.local && !base.read_only, "{base:?}");
    assert!(base.device.starts_with("/dev/loop"), "{base:?}");
    assert!(base.used + base.available < base.total, "{base:?}");
    let figures = |v: &sweep::platform::Volume| (v.device.clone(), v.total, v.used, v.available);
    let bind = mounts::volume_of(&m.join("tree/bind/g")).unwrap();
    assert_eq!(bind.mount_point, m.join("tree/bind"));
    assert_eq!(figures(&bind), figures(&base));

    let listed: Vec<_> = mounts::volumes()
        .unwrap()
        .into_iter()
        .filter(|v| v.mount_point.starts_with(&m))
        .collect();
    // The small-inode image (`DIR/small`), the epoch image (`DIR/epoch`)
    // and the optional casefold image (`DIR/fold`) are filesystems of
    // their own, listed beside the first; the bind mounts of the first
    // (including the read-only one) are not.
    let fold = m.join("fold");
    let small = m.join("small");
    let epoch = m.join("epoch");
    let mut expected = BTreeSet::from([m.clone(), small.clone(), epoch.clone()]);

    if fold.exists() {
        expected.insert(fold.clone());
    }
    let points: BTreeSet<PathBuf> = listed.iter().map(|v| v.mount_point.clone()).collect();
    assert_eq!(points, expected, "{listed:?}");
    for v in &listed {
        assert!(v.local && v.fs_type == "ext4", "{v:?}");
        if v.mount_point == fold || v.mount_point == small || v.mount_point == epoch {
            assert!(v.device.starts_with("/dev/loop"), "{v:?}");
            assert_ne!(v.device, base.device, "{v:?}");
        } else {
            assert_eq!(figures(v), figures(&base), "{v:?}");
        }
    }
}

/// LINUX.2e. A path under two mounts stacked on one mount point belongs to
/// the visible (later) one; a tmpfs is local but has no device. A mount
/// created with an empty source (an empty field in the mount table) is
/// measured like any other and leaves every other reading intact.
#[test]
#[ignore = "needs privileged mount fixtures (scripts/linux_mounts.sh)"]
fn mounts_stacked_mount_resolves_to_the_visible_one() {
    let Some(m) = mounts() else { return };
    let m = fs::canonicalize(m).unwrap();
    let v = mounts::volume_of(&m.join("stack")).unwrap();
    assert_eq!(v.mount_point, m.join("stack"));
    assert_eq!(
        (v.device.as_str(), v.fs_type.as_str()),
        ("sweep-upper", "tmpfs")
    );
    assert_eq!(v.total, 2 << 20, "{v:?}");
    assert!(v.local, "{v:?}");
    let t = mounts::volume_of(&m.join("tree/tmp/t")).unwrap();
    assert_eq!(t.mount_point, m.join("tree/tmp"));
    assert_eq!((t.device.as_str(), t.total), ("sweep-fixture", 1 << 20));
    let anon = mounts::volume_of(&m.join("anon")).unwrap();
    assert_eq!(anon.mount_point, m.join("anon"));
    assert_eq!(
        (anon.device.as_str(), anon.fs_type.as_str(), anon.total),
        ("", "tmpfs", 1 << 20),
        "{anon:?}"
    );
    assert!(
        mounts::volumes()
            .unwrap()
            .iter()
            .all(|v| v.mount_point != m.join("anon"))
    );
}

/// SCOPE.2. The planned roots of a full scan name each filesystem of the
/// fixtures once, and together measure what an independent walk of the same
/// filesystems finds. Neither planning nor scanning mounts anything.
#[test]
#[ignore = "needs privileged mount fixtures (scripts/linux_mounts.sh)"]
fn mounts_full_scope_counts_each_filesystem_once() {
    use scope::Reason::{Automount, File, Hidden, SameStorage, Virtual};

    /// Loop images stand in for internal disks. The prototype examines the
    /// fixtures' mount points itself, and nothing outside them.
    struct Images(PathBuf);

    impl scope::Facts for Images {
        fn disk(&self, _: &Mount) -> scope::Disk {
            scope::Disk::Internal
        }

        fn look(&self, mount: &Mount) -> scope::Look {
            if Path::new(OsStr::from_bytes(&mount.mount_point)).starts_with(&self.0) {
                native::linux::examine(&linux(), mount)
            } else {
                scope::Look::File
            }
        }
    }

    let Some(m) = mounts() else { return };
    let before = mounts_now();
    let table = mountinfo::parse(&fs::read("/proc/self/mountinfo").unwrap()).unwrap();
    let points: HashSet<PathBuf> = table
        .iter()
        .map(|t| PathBuf::from(OsStr::from_bytes(&t.mount_point)))
        .collect();
    let mut plan = scope::linux(&table, &Images(m.clone()), None);
    plan.roots.retain(|r| r.path.starts_with(&m));
    plan.skipped.retain(|s| s.path.starts_with(&m));

    // Two fixtures depend on the host: see scripts/linux_mounts.sh.
    let mut expected = vec![m.clone(), m.join("epoch"), m.join("fold"), m.join("small")];
    expected.retain(|p| points.contains(p));
    assert_eq!(plan.paths(), expected);

    let source = || SameStorage(m.join("src"));
    let mut skipped = vec![
        ("anon", Virtual),
        ("auto/point", Automount),
        ("ro", source()),
        ("stack", Hidden),
        ("stack", Virtual),
        ("tree/bind", source()),
        ("tree/leaf", File),
        ("tree/tmp", Virtual),
    ];
    skipped.retain(|(p, _)| points.contains(&m.join(p)));
    let reasons: Vec<_> = plan
        .skipped
        .into_iter()
        .map(|s| (s.path, s.reason))
        .collect();
    let skipped: Vec<_> = skipped.into_iter().map(|(p, r)| (m.join(p), r)).collect();
    assert_eq!(reasons, skipped);

    let roots: Vec<&Path> = expected.iter().map(PathBuf::as_path).collect();
    let bytes = distinct_bytes(&roots, &points);

    for workers in [1, 4] {
        let r = scan(&roots, workers);
        assert!(r.roots().iter().all(|r| r.status == RootStatus::Scanned));
        assert_eq!(r.totals().unique, bytes, "{workers} workers");
    }

    assert_eq!(mounts_now(), before, "a mount appeared or went away");
}

/// Allocated bytes of the distinct files and directories below `roots`, by
/// a plain walk that enters no mount point other than the roots.
fn distinct_bytes(roots: &[&Path], points: &HashSet<PathBuf>) -> u64 {
    let mut seen = HashSet::new();
    let mut bytes = 0;
    let mut stack: Vec<PathBuf> = roots.iter().map(|r| r.to_path_buf()).collect();

    while let Some(p) = stack.pop() {
        let m = fs::symlink_metadata(&p).unwrap();

        if seen.insert((m.dev(), m.ino())) {
            bytes += m.blocks() * 512;
        }

        // `lost+found` belongs to root: its own size counts, unread.
        let Ok(entries) = fs::read_dir(&p) else {
            continue;
        };
        stack.extend(
            entries
                .map(|e| e.unwrap().path())
                .filter(|p| !points.contains(p)),
        );
    }

    bytes
}

// ------------------------------------------------------------- automounts

/// Every mount `/proc/self/mountinfo` lists, as (mount ID, mount point):
/// a filesystem mounted over an autofs point has the same mount point but
/// a new ID.
fn mounts_now() -> BTreeSet<(Vec<u8>, Vec<u8>)> {
    fs::read("/proc/self/mountinfo")
        .unwrap()
        .split(|&b| b == b'\n')
        .filter_map(|line| {
            let f: Vec<&[u8]> = line.split(|&b| b == b' ').collect();
            Some((f.first()?.to_vec(), f.get(4)?.to_vec()))
        })
        .collect()
}

/// An untriggered automount point is never mounted by a scan: not as a
/// boundary, not with `--cross-devices`, not as a requested root, nor by
/// configuration discovery below it.
/// `DIR/auto/point` is the systemd automount of `scripts/linux_mounts.sh`;
/// without systemd the fixture does not exist and the case is skipped
/// (which fails the CI step, where systemd runs).
#[test]
#[ignore = "needs privileged mount fixtures (scripts/linux_mounts.sh)"]
fn automount_points_are_never_triggered() {
    let Some(m) = mounts() else { return };
    let point = m.join("auto/point");
    let p = linux();
    // Not `Path::exists`: std's `statx` omits AT_NO_AUTOMOUNT and would
    // mount the point itself.
    if p.lstat(&point).is_err() {
        eprintln!("skipping: no automount fixture (needs systemd when the fixtures are prepared)");
        return;
    }
    let parent = point.parent().unwrap().to_path_buf();
    let before = mounts_now();

    let r = scan(&[&parent], 2);
    let n = r.node(find(&r, &point));
    assert_eq!(n.state(), State::OtherFs);
    assert!(n.mount_point());

    let mut o = opts(&[&parent]);
    o.cross_devices = true;
    let r = Engine::new(linux(), 2)
        .scan(&o, &CancelToken::new(), None)
        .unwrap();
    let n = r.node(find(&r, &point));
    assert_eq!(n.state(), State::Unreadable);
    assert_eq!(n.issues()[0].class(), ErrClass::AutomountNotTriggered);
    assert!(!r.complete());

    let r = scan(&[&point], 2);
    let n = r.node(find(&r, &point));
    assert_eq!(n.state(), State::Unreadable);
    assert_eq!(n.issues()[0].class(), ErrClass::AutomountNotTriggered);

    // Even a regression must not trigger the fixture. Record any attempt
    // to measure this root before it can reach a path-following syscall.
    let (record, calls) = crossbeam_channel::unbounded();
    let volumes = explorer_volumes(
        &[&point],
        Arc::new(move |p| {
            record.send(p.to_path_buf()).unwrap();
            Err(FsError::automount_not_triggered())
        }),
    );
    assert!(calls.is_empty() && volumes.is_empty());
    assert_eq!(mounts_now(), before, "explorer capacity changed the mounts");

    let e = p
        .open_dir(&point, p.lstat(&point).unwrap().id())
        .unwrap_err();
    assert_eq!(e, FsError::automount_not_triggered());

    // Configuration discovery below the point binds nothing there either.
    assert_eq!(
        config::discover(&point.join("user-dirs.dirs"), &|| false).unwrap_err(),
        ConfigError::Incomplete
    );

    assert_eq!(mounts_now(), before, "a scan mounted a filesystem");
}

/// LINUX.3a: the live observer reports a mount inside a unit as a
/// boundary, whether it changes the device (tmpfs) or only the mount ID
/// (a bind mount), and keeps a stacked mount's whole stack as its key.
#[test]
#[ignore = "needs privileged mount fixtures (scripts/linux_mounts.sh)"]
fn mounts_live_boundaries_and_stacks() {
    use sweep::platform::linux::live::Live;
    use sweep::qualify::{FileObserver, MountKey};
    let Some(m) = mounts() else { return };
    let m = fs::canonicalize(m).unwrap();
    let tree = m.join("tree");
    let listed = Live
        .directory(&tree, &[], Some(16), true, &|| false)
        .unwrap();
    assert_eq!(listed.boundary, Some(false));
    let image = Live.directory(&m, &[], None, true, &|| false).unwrap();
    assert_eq!(image.boundary, Some(true), "the loop image is a mount");
    for name in ["tmp", "bind", "leaf"] {
        assert!(listed.children[name.as_bytes()].mount_point, "{name}");
    }
    assert!(!listed.children[&b"plain"[..]].mount_point);
    for name in ["tmp", "bind"] {
        let d = Live
            .directory(&tree.join(name), &[], Some(16), true, &|| false)
            .unwrap();
        assert_eq!(d.boundary, Some(true), "{name}");
        assert!(
            d.children.is_empty(),
            "a unit never lists across a boundary"
        );
    }
    let plain = Live
        .directory(&tree.join("plain"), &[], Some(16), true, &|| false)
        .unwrap();
    assert_eq!(plain.boundary, Some(false));
    let leaf = Live.root_binding(&tree.join("leaf"), &|| false).unwrap();
    assert!(
        leaf.entry.mount_point,
        "a bind-mounted file is a mount point"
    );

    let table = Live.mounts().unwrap();
    let stack = &table[&m.join("stack")];
    let ids = |p: &Path| {
        let x = rustix::fs::statx(
            rustix::fs::CWD,
            p,
            rustix::fs::AtFlags::SYMLINK_NOFOLLOW | rustix::fs::AtFlags::NO_AUTOMOUNT,
            rustix::fs::StatxFlags::MNT_ID,
        )
        .unwrap();
        x.stx_mnt_id
    };
    assert_ne!(stack, &MountKey::stack(vec![ids(&m.join("stack"))]));
    assert!(table.contains_key(&tree.join("tmp")));
    // A path below the stacked mount still walks: its ancestor's stack is
    // an ordinary location, not an error.
    let d = Live
        .directory(&m.join("stack"), &[], Some(4), false, &|| false)
        .unwrap();
    assert!(d.partial.is_none(), "{:?}", d.partial);
    assert_eq!(d.boundary, Some(true));
}

/// LINUX.3a: a name looked up in a case-folded directory is never
/// confirmed; the same walk in a case-sensitive directory of that
/// filesystem is. Skipped where the kernel has no ext4 case-folding.
#[test]
#[ignore = "needs privileged mount fixtures (scripts/linux_mounts.sh)"]
fn mounts_live_casefold_names_are_unconfirmed() {
    use sweep::platform::linux::live::Live;
    use sweep::qualify::{FileObserver, Reason};
    let Some(m) = mounts() else { return };
    let fold = fs::canonicalize(m).unwrap().join("fold");
    if !fold.exists() {
        eprintln!("skipping: no casefold fixture (kernel without ext4 case-folding)");
        return;
    }
    assert!(
        Live.root_binding(&fold.join("plain/sub"), &|| false)
            .is_ok()
    );
    assert_eq!(
        Live.root_binding(&fold.join("ci/sub"), &|| false).err(),
        Some(Reason::NamespaceUnconfirmed)
    );
    // Another spelling reaches the same directory in a folded parent.
    assert!(fs::metadata(fold.join("ci/SUB")).is_ok());
    assert_eq!(
        Live.root_binding(&fold.join("ci/SUB"), &|| false).err(),
        Some(Reason::NamespaceUnconfirmed)
    );
}
