//! Real-filesystem tests on macOS. Every fixture lives in a fresh temporary
//! directory; no test reads or modifies the developer's own data (only
//! `/System/Volumes` and `/usr` are listed, read-only, for mount-point and
//! backend equivalence checks).
#![cfg(target_os = "macos")]
// Tests must create fixtures; the read-only guard applies to library code.
#![allow(clippy::disallowed_methods)]

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use sweep::platform::darwin::{Backend, Darwin};
use sweep::platform::{ErrClass, FileId, FsError, Kind, Meta, Provider, Resolved};
use sweep::scanner::{CancelToken, Engine, ScanOptions};
use sweep::storage::{RootStatus, ScanResult, State};

fn tmp() -> (tempfile::TempDir, PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let p = fs::canonicalize(d.path()).unwrap();
    (d, p)
}

fn scan_with<P: Provider>(p: P, roots: &[&Path], workers: usize) -> ScanResult {
    let o = ScanOptions::new(roots.iter().map(|r| r.to_path_buf()).collect());
    Engine::new(p, workers)
        .scan(&o, &CancelToken::new(), None)
        .unwrap()
}

fn scan(roots: &[&Path], workers: usize) -> ScanResult {
    scan_with(Darwin::default(), roots, workers)
}

fn find(r: &ScanResult, path: &Path) -> sweep::storage::NodeId {
    let mut found = None;
    for &t in r.trees() {
        r.walk(t, |n| {
            if n.path() == path {
                found = Some(n.id());
            }
            true
        });
    }
    found.unwrap_or_else(|| panic!("{} not found", path.display()))
}

/// Same shape as the Go prototype's real fixture.
fn fixture(root: &Path) {
    fs::create_dir_all(root.join("a/b/c")).unwrap();
    fs::write(root.join("a/one.bin"), vec![1u8; 10_000]).unwrap();
    fs::write(root.join("a/b/two.bin"), vec![2u8; 300_000]).unwrap();
    fs::write(root.join("a/b/c/.hidden"), b"hello").unwrap();
    fs::create_dir_all(root.join("ünï cödé")).unwrap();
    fs::write(root.join("ünï cödé/日本語 file.txt"), vec![3u8; 1234]).unwrap();
    fs::create_dir_all(root.join("empty")).unwrap();
    fs::hard_link(root.join("a/b/two.bin"), root.join("ünï cödé/hardlink.bin")).unwrap();
    symlink(root.join("a"), root.join("link-to-a")).unwrap();
}

fn du_kib(p: &Path) -> Option<u64> {
    let out = Command::new("du").arg("-sk").arg(p).output().ok()?;
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

#[test]
fn matches_du_and_nested_roots_add_nothing() {
    let (_d, root) = tmp();
    fixture(&root);
    let r = scan(&[&root], 4);
    assert!(r.complete());
    let t = *r.totals();
    if let Some(du) = du_kib(&root) {
        assert_eq!(t.unique / 1024, du, "unique bytes must equal du -sk");
    }
    assert!(
        t.allocated > t.unique,
        "hard link counted per path in allocated"
    );
    assert_eq!(t.files, 5);
    let a = root.join("a");
    let b = root.join("a/b");
    let nested = scan(&[&root, &a, &b], 4);
    assert_eq!(*nested.totals(), t);
    assert_eq!(nested.roots()[1].status, RootStatus::Covered);
}

#[test]
fn hidden_and_unicode_names() {
    let (_d, root) = tmp();
    fixture(&root);
    let nfd = root.join("cafe\u{301}");
    fs::create_dir(&nfd).unwrap();
    let r = scan(&[&root], 2);
    find(&r, &root.join("a/b/c/.hidden"));
    find(&r, &root.join("ünï cödé/日本語 file.txt"));
    // APFS preserves the normalisation used at creation time.
    find(&r, &nfd);
    // A root spelled in the other normalisation is the same directory.
    let nfc = root.join("caf\u{e9}");
    let r = scan(&[&root, &nfc], 2);
    assert_eq!(r.trees().len(), 1);
    assert_eq!(r.roots()[1].status, RootStatus::Covered);
}

#[test]
fn non_utf8_names_when_the_filesystem_allows_them() {
    let (_d, root) = tmp();
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::OsStr::from_bytes(b"bad\xff");
    if fs::write(root.join(name), b"x").is_err() {
        return; // APFS rejects invalid UTF-8 (EILSEQ): nothing to test here
    }
    let r = scan(&[&root], 2);
    find(&r, &root.join(name));
}

#[test]
fn sparse_file() {
    let (_d, root) = tmp();
    let f = fs::File::create(root.join("sparse")).unwrap();
    f.set_len(64 << 20).unwrap();
    drop(f);
    let r = scan(&[&root], 2);
    let n = r.node(find(&r, &root.join("sparse")));
    assert_eq!(n.logical(), 64 << 20);
    assert!(
        n.allocated() < 1 << 20,
        "allocated {} for a sparse file",
        n.allocated()
    );
}

#[test]
fn permission_denied_directory_is_unreadable() {
    if rustix::process::geteuid().is_root() {
        return;
    }
    let (_d, root) = tmp();
    fs::create_dir(root.join("locked")).unwrap();
    fs::write(root.join("locked/f"), b"x").unwrap();
    fs::write(root.join("ok"), b"x").unwrap();
    fs::set_permissions(root.join("locked"), fs::Permissions::from_mode(0o0)).unwrap();
    let r = scan(&[&root], 2);
    fs::set_permissions(root.join("locked"), fs::Permissions::from_mode(0o755)).unwrap();
    let n = r.node(find(&r, &root.join("locked")));
    assert_eq!(n.state(), State::Unreadable);
    assert_eq!(n.issues()[0].class(), ErrClass::Permission);
    assert!(!r.complete());
    assert_eq!(r.totals().files, 1);
}

#[test]
fn symlinks_never_followed_and_root_symlink_recorded() {
    let (_d, root) = tmp();
    fixture(&root);
    symlink(&root, root.join("a/up")).unwrap(); // a cycle if it were followed
    let r = scan(&[&root], 2);
    assert_eq!(r.totals().symlinks, 2);
    assert_eq!(r.totals().files, 5);
    let link = root.join("link-to-a");
    let r = scan(&[&link], 2);
    let n = r.node(r.roots()[0].node.unwrap());
    assert_eq!(n.kind(), Kind::Symlink);
    assert_eq!(n.issues()[0].class(), ErrClass::SymlinkNotFollowed);
    assert_eq!(r.totals().files, 0);
}

#[test]
fn case_insensitive_overlap() {
    let (_d, root) = tmp();
    fs::create_dir_all(root.join("sub")).unwrap();
    fs::write(root.join("sub/f"), b"x").unwrap();
    let upper = root.join("SUB");
    if fs::symlink_metadata(&upper).is_err() {
        return; // case-sensitive volume
    }
    let r = scan(&[&root, &upper], 2);
    assert_eq!(r.trees().len(), 1);
    assert_eq!(r.roots()[1].status, RootStatus::Covered);
}

#[test]
fn missing_root() {
    let (_d, root) = tmp();
    let r = scan(&[&root.join("nope")], 2);
    assert_eq!(r.roots()[0].status, RootStatus::Missing);
    assert_eq!(
        r.roots()[0].issue.unwrap().message(),
        "lstat: no such file or directory"
    );
}

#[derive(Debug, PartialEq, Eq)]
struct Snap {
    mode: u32,
    len: u64,
    mtime: (i64, i64),
    ctime: (i64, i64),
}

fn snapshot(root: &Path) -> Vec<(PathBuf, Snap)> {
    use std::os::unix::fs::MetadataExt;
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(p) = stack.pop() {
        let m = fs::symlink_metadata(&p).unwrap();
        out.push((
            p.clone(),
            Snap {
                mode: m.mode(),
                len: m.len(),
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

/// Nothing observable changes (access times of directories may: reading a
/// directory is what updates it; documented in docs/accounting.md).
#[test]
fn scanning_is_read_only() {
    let (_d, root) = tmp();
    fixture(&root);
    let before = snapshot(&root);
    for backend in [Backend::Fstatat, Backend::Bulk] {
        scan_with(Darwin::new(backend), &[&root], 4);
    }
    assert_eq!(snapshot(&root), before);
}

fn fd_count() -> usize {
    fs::read_dir("/dev/fd").map(|d| d.count()).unwrap_or(0)
}

/// Provider wrapper: runs a hook before each `open_dir`.
struct Hooked {
    inner: Darwin,
    hook: Box<dyn Fn(&Path) + Send + Sync>,
}

impl std::fmt::Debug for Hooked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Hooked")
    }
}

impl Provider for Hooked {
    type Dir = <Darwin as Provider>::Dir;
    fn resolve_root(&self, p: &Path) -> Result<Resolved, FsError> {
        self.inner.resolve_root(p)
    }
    fn lstat(&self, p: &Path) -> Result<Meta, FsError> {
        self.inner.lstat(p)
    }
    fn open_dir(&self, p: &Path, e: FileId) -> Result<Self::Dir, FsError> {
        (self.hook)(p);
        self.inner.open_dir(p, e)
    }
}

#[test]
fn descriptors_bounded_by_workers() {
    // The runner executes the other tests in this binary concurrently, and
    // their fixtures and scans hold descriptors too. Isolate the census.
    const CHILD: &str = "SWEEP_DARWIN_FD_CHILD";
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
        let dir = root.join(format!("d{d}"));
        fs::create_dir(&dir).unwrap();
        for f in 0..10 {
            fs::write(dir.join(format!("f{f}")), b"x").unwrap();
        }
    }
    let workers = 4;
    let base = fd_count();
    let peak = Arc::new(AtomicUsize::new(0));
    let pk = peak.clone();
    // Workers sample concurrently. Each listing of /dev/fd holds a
    // descriptor of its own, so take one census at a time.
    let census = Mutex::new(());
    let hooked = Hooked {
        inner: Darwin::default(),
        hook: Box::new(move |_| {
            let _only = census.lock().unwrap();
            pk.fetch_max(fd_count(), Ordering::SeqCst);
        }),
    };
    let r = scan_with(hooked, &[&root], workers);
    assert_eq!(r.totals().files, 400);
    let extra = peak.load(Ordering::SeqCst).saturating_sub(base);
    // ≤ one directory per worker, plus the sampler's own /dev/fd handle.
    assert!(extra <= workers + 2, "peak extra descriptors {extra}");
}

/// Regression (Go defect 3) on the real filesystem: a directory replaced by
/// a symbolic link after discovery is not traversed at its destination.
#[test]
fn directory_swapped_for_symlink_is_not_followed() {
    let (_d, root) = tmp();
    let (_o, outside) = tmp();
    fs::create_dir_all(root.join("a")).unwrap();
    fs::write(root.join("a/f"), b"x").unwrap();
    for i in 0..20 {
        fs::write(outside.join(format!("secret{i}")), vec![0u8; 10_000]).unwrap();
    }
    let target = root.join("a");
    let out2 = outside.clone();
    let hooked = Hooked {
        inner: Darwin::default(),
        hook: Box::new(move |p| {
            if p == target {
                fs::rename(&target, target.with_extension("moved")).unwrap();
                symlink(&out2, &target).unwrap();
            }
        }),
    };
    let r = scan_with(hooked, &[&root], 2);
    let a = r.node(find(&r, &root.join("a")));
    assert_eq!(a.state(), State::Unreadable);
    assert_eq!(a.issues()[0].class(), ErrClass::Changed);
    assert_eq!(r.totals().files, 0);
}

#[test]
fn directory_replaced_is_detected_by_identity() {
    let (_d, root) = tmp();
    fs::create_dir_all(root.join("a")).unwrap();
    fs::write(root.join("a/f"), b"x").unwrap();
    let target = root.join("a");
    let hooked = Hooked {
        inner: Darwin::default(),
        hook: Box::new(move |p| {
            if p == target {
                fs::rename(&target, target.with_extension("old")).unwrap();
                fs::create_dir(&target).unwrap();
            }
        }),
    };
    let r = scan_with(hooked, &[&root], 2);
    let a = r.node(find(&r, &root.join("a")));
    assert_eq!(a.issues()[0].class(), ErrClass::Changed);
}

#[test]
fn cancellation_is_prompt() {
    let (_d, root) = tmp();
    for d in 0..30 {
        for e in 0..30 {
            fs::create_dir_all(root.join(format!("d{d}/e{e}"))).unwrap();
        }
    }
    let token = CancelToken::new();
    token.cancel();
    let t0 = std::time::Instant::now();
    let o = ScanOptions::new(vec![root.clone()]);
    let r = Engine::new(Darwin::default(), 4)
        .scan(&o, &token, None)
        .unwrap();
    assert!(r.info().interrupted);
    assert!(t0.elapsed() < std::time::Duration::from_secs(1));
}

fn listing(r: &ScanResult) -> Vec<String> {
    let mut out = Vec::new();
    for &t in r.trees() {
        r.walk(t, |n| {
            let s = n.stats();
            out.push(format!(
                "{} {:?} {:?} {} {} {}",
                n.path().display(),
                n.kind(),
                n.state(),
                s.logical,
                s.allocated,
                s.unique
            ));
            true
        });
    }
    out
}

#[test]
fn deterministic_across_workers() {
    let (_d, root) = tmp();
    fixture(&root);
    for i in 0..30 {
        fs::create_dir_all(root.join(format!("w/{i}"))).unwrap();
        fs::write(root.join(format!("w/{i}/f")), vec![0u8; i * 100]).unwrap();
    }
    let one = listing(&scan(&[&root], 1));
    for w in [2, 8, 16] {
        assert_eq!(listing(&scan(&[&root], w)), one);
    }
}

/// Every attribute both backends report, for one entry. Directory access
/// times are excluded: listing a directory can update them between scans.
fn meta_rows(r: &ScanResult) -> Vec<String> {
    let mut out = Vec::new();
    for &t in r.trees() {
        r.walk(t, |n| {
            // Directory atime changes when a backend reads it; directory
            // link counts differ by definition (see `Meta::nlink`).
            let atime = if n.is_dir() { 0 } else { n.atime_ns() };
            let nlink = if n.is_dir() { 0 } else { n.nlink() };
            out.push(format!(
                "{} {:?} {:?} mode={:o} id={:?} nlink={} size={} alloc={} m={} a={} c={} b={} mp={}",
                n.path().display(),
                n.kind(),
                n.state(),
                n.mode(),
                n.file_id(),
                nlink,
                n.logical(),
                n.allocated(),
                n.mtime_ns(),
                atime,
                n.ctime_ns(),
                n.btime_ns(),
                n.mount_point()
            ));
            true
        });
    }
    out
}

fn assert_backends_agree(roots: &[&Path]) {
    let ra = scan_with(Darwin::new(Backend::Fstatat), roots, 4);
    let rb = scan_with(Darwin::new(Backend::Bulk), roots, 4);
    // Accounting equivalence: logical, allocated and unique independently.
    let (ta, tb) = (ra.totals(), rb.totals());
    assert_eq!(
        (ta.logical, ta.allocated, ta.unique, ta.files, ta.unreadable),
        (tb.logical, tb.allocated, tb.unique, tb.files, tb.unreadable),
        "fstatat vs bulk totals"
    );
    let a = meta_rows(&ra);
    let b = meta_rows(&rb);
    assert_eq!(a.len(), b.len());
    let mut diffs = Vec::new();
    for (x, y) in a.iter().zip(&b) {
        if x != y {
            diffs.push(format!("fstatat: {x}\nbulk:    {y}"));
        }
    }
    assert!(
        diffs.is_empty(),
        "{} differences, first:\n{}",
        diffs.len(),
        diffs.iter().take(5).cloned().collect::<Vec<_>>().join("\n")
    );
}

/// Qualification of getattrlistbulk: identical metadata to fstatat for
/// regular, sparse, compressed, hard-linked, symlink, FIFO, empty and
/// Unicode entries.
#[test]
fn bulk_backend_matches_fstatat_on_fixture() {
    let (_d, root) = tmp();
    fixture(&root);
    let f = fs::File::create(root.join("sparse")).unwrap();
    f.set_len(10 << 20).unwrap();
    drop(f);
    fs::write(root.join("compressible"), vec![b'a'; 2_000_000]).unwrap();
    let _ = Command::new("ditto")
        .arg("--hfsCompression")
        .arg(root.join("compressible"))
        .arg(root.join("compressed"))
        .status();
    let _ = Command::new("mkfifo").arg(root.join("fifo")).status();
    fs::create_dir(root.join("cafe\u{301}")).unwrap();
    for i in 0..700 {
        fs::write(root.join(format!("a/many{i:04}")), b"z").unwrap(); // > one bulk buffer
    }
    assert_backends_agree(&[&root]);
}

#[test]
fn bulk_backend_matches_fstatat_on_system_directories() {
    for p in ["/usr/bin", "/usr/lib/dyld", "/System/Volumes"] {
        let p = Path::new(p);
        if p.exists() {
            assert_backends_agree(&[p]);
        }
    }
}

/// Wider qualification run (`cargo test --test darwin -- --ignored`): the two
/// backends agree on every entry of `/usr` and `/Library/Apple`. Read-only.
#[test]
#[ignore = "slow; qualification run"]
fn bulk_backend_matches_fstatat_on_usr() {
    for p in ["/usr", "/Library/Apple"] {
        let p = Path::new(p);
        if p.exists() {
            assert_backends_agree(&[p]);
        }
    }
}

/// Mount points are boundaries for both backends (the bulk backend must not
/// report the covered directory's identity). `/System/Volumes/Data` is the
/// interesting case: as a member of the boot APFS volume group it reports the
/// same `st_dev` as the system volume, so only the mount table / mount status
/// reveals the boundary. Without it a scan of `/System/Volumes` would walk
/// the entire data volume.
#[test]
fn mount_points_are_boundaries() {
    let p = Path::new("/System/Volumes");
    if !p.exists() {
        return;
    }
    for backend in [Backend::Fstatat, Backend::Bulk] {
        let r = scan_with(Darwin::new(backend), &[p], 4);
        let root = r.node(r.trees()[0]);
        let root_dev = root.file_id().dev;
        for c in root.children() {
            let n = r.node(c);
            if n.kind() == Kind::Dir
                && n.has_meta()
                && (n.file_id().dev != root_dev || n.name() == "Data")
            {
                assert_eq!(
                    n.state(),
                    State::OtherFs,
                    "{backend:?} {}",
                    n.path().display()
                );
                assert!(n.mount_point(), "{backend:?} {}", n.path().display());
            }
        }
    }
}

/// Regression (review 1R.a): distinct hard links requested explicitly are
/// distinct roots on real APFS, including case and normalisation aliases of
/// one of them; their shared allocation is unique once.
#[test]
fn requested_hard_links_on_apfs() {
    let (_d, root) = tmp();
    fs::write(root.join("caf\u{e9}.txt"), vec![7u8; 5000]).unwrap();
    fs::hard_link(root.join("caf\u{e9}.txt"), root.join("b.txt")).unwrap();
    fs::create_dir(root.join("sub")).unwrap();
    fs::hard_link(root.join("b.txt"), root.join("sub/c.txt")).unwrap();
    let insensitive = root.join("B.TXT").exists();
    let a = root.join("caf\u{e9}.txt");
    let a_nfd = root.join("cafe\u{301}.txt");
    let a_upper = root.join("CAF\u{c9}.TXT");
    let b = root.join("b.txt");
    let sub = root.join("sub");
    let c = root.join("sub/c.txt");
    for backend in [Backend::Bulk, Backend::Fstatat] {
        let mut roots: Vec<&Path> = vec![&b, &a, &sub, &c];
        if insensitive {
            roots.extend([a_nfd.as_path(), a_upper.as_path()]);
        }
        let r = scan_with(Darwin::new(backend), &roots, 4);
        let st: Vec<RootStatus> = r.roots().iter().map(|x| x.status).collect();
        let mut want = vec![
            RootStatus::Scanned,
            RootStatus::Scanned,
            RootStatus::Scanned,
            RootStatus::Covered,
        ];
        if insensitive {
            want.extend([RootStatus::Duplicate, RootStatus::Duplicate]);
            assert_eq!(r.roots()[4].node, r.roots()[1].node);
            assert_eq!(r.roots()[5].node, r.roots()[1].node);
        }
        assert_eq!(st, want, "{backend:?}");
        assert_eq!(r.node(r.roots()[3].node.unwrap()).path(), c);
        let t = r.totals();
        let dir = r.node(find(&r, &sub));
        assert_eq!(t.logical, 3 * 5000 + dir.logical());
        assert_eq!(
            t.allocated - dir.allocated(),
            3 * (t.unique - dir.allocated())
        );
        // Top-level file roots are not children of any directory, so only
        // `sub/c.txt` counts as a file (pre-existing totals semantics).
        assert_eq!(t.files, 1);
    }
}
