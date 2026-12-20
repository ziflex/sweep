#![cfg(any(target_os = "macos", target_os = "linux"))]
#![allow(clippy::disallowed_methods)] // Only this test builds and changes disposable fixtures.
//! Native file observers against real fixtures: Darwin's on APFS, Linux's
//! on the temporary directory's filesystem (ext4 in CI).
use std::{fs, path::Path, sync::Arc};
#[cfg(target_os = "macos")]
use sweep::platform::darwin::{Backend, Darwin, live::Live};
#[cfg(target_os = "linux")]
use sweep::platform::linux::{Linux, live::Live};
use sweep::{
    classify::{Locations, classify},
    plan::{Plan, QualificationState as Q, Requirement, Status},
    policy::Precondition,
    qualify::*,
    scanner::{CancelToken, Engine, ScanOptions},
    storage::ScanResult,
};

/// Linux has one metadata reader; both names select it.
#[cfg(target_os = "linux")]
#[derive(Debug, Clone, Copy)]
enum Backend {
    Fstatat,
    Bulk,
}

fn scan(p: &Path, backend: Backend) -> ScanResult {
    let options = ScanOptions::new(vec![p.into()]);
    #[cfg(target_os = "macos")]
    let engine = Engine::new(Darwin::new(backend), 2);
    #[cfg(target_os = "linux")]
    let engine = {
        let _ = backend;
        Engine::new(Linux::new().unwrap(), 2)
    };
    engine.scan(&options, &CancelToken::new(), None).unwrap()
}

struct Quiet;
impl ProcessObserver for Quiet {
    fn observe(
        &self,
        _: &Index,
        _: &dyn Fn() -> bool,
        _: &mut dyn FnMut(usize, ResourceUse),
    ) -> Coverage {
        Coverage::default()
    }
}
fn project(p: &Path) {
    fs::create_dir_all(p.join("target/debug")).unwrap();
    for name in ["Cargo.toml", "target/CACHEDIR.TAG", "target/debug/out"] {
        fs::write(p.join(name), b"fixture").unwrap();
    }
}
fn build(p: &Path, backend: Backend) -> (Arc<Plan<'static>>, Request) {
    let scan = Arc::new(scan(p, backend));
    let labels = classify(&scan, &Locations::default(), 0, &|| false).unwrap();
    let plan = Arc::new(Plan::build_shared(scan, &labels, &|| false).unwrap());
    let mut selection = plan.selection();
    for c in plan
        .candidates()
        .iter()
        .filter(|c| c.status() == Status::Potential)
    {
        selection.select(&plan, c.id()).unwrap();
    }
    let req = Request::new(&plan, &selection, 1).unwrap();
    (plan, req)
}

/// A canonical temporary directory in which the native observer confirms
/// every name and reads a birth time along the whole path: what the tests
/// that expect satisfied identity checks or a completed walk need. Linux
/// confirms names only on some filesystems (docs/qualification.md,
/// *Filesystem evidence on Linux*); elsewhere (XFS, ZFS, overlayfs) those
/// tests are skipped, unless `SWEEP_LIVE_FIXTURES=required` (CI) turns the
/// skip into a failure. APFS always qualifies.
fn observable_tmp() -> Option<(tempfile::TempDir, std::path::PathBuf)> {
    let tmp = tempfile::tempdir().unwrap();
    let p = fs::canonicalize(tmp.path()).unwrap();
    #[cfg(target_os = "linux")]
    if let Some(reason) = unobservable(&p) {
        assert!(
            std::env::var_os("SWEEP_LIVE_FIXTURES").is_none_or(|v| v != "required"),
            "the temporary directory cannot be observed live: {reason:?}"
        );
        eprintln!("skipping: the temporary directory cannot be observed live ({reason:?})");
        return None;
    }
    Some((tmp, p))
}

/// Why the Linux observer cannot confirm names and identities along `p`.
#[cfg(target_os = "linux")]
fn unobservable(p: &Path) -> Option<Reason> {
    match Live.root_binding(p, &|| false) {
        Ok(b) if b.parents.iter().any(sweep::storage::AllocId::weak) => Some(Reason::WeakIdentity),
        Ok(_) => None,
        Err(r @ (Reason::NamespaceUnconfirmed | Reason::WeakIdentity)) => Some(r),
        Err(r) => panic!("{}: {r:?}", p.display()),
    }
}
#[test]
fn stable_both_backends_and_snapshot_accounting() {
    let Some((_tmp, p)) = observable_tmp() else {
        return;
    };
    project(&p);
    for backend in [Backend::Fstatat, Backend::Bulk] {
        let (plan, r) = build(&p, backend);
        let before = plan.all_potential();
        let report = r.inspect(&Live, &Quiet, &|| false, &|_| {});
        let unit = &report.units()[0];
        assert_eq!(unit.outcome, Outcome::Insufficient, "{unit:?}");
        for c in &unit.checks {
            let expected = if matches!(
                c.requirement,
                Requirement::NoActiveWriter
                    | Requirement::Policy(
                        Precondition::AppStopped | Precondition::NoProtectedDescendants
                    )
            ) {
                Q::Indeterminate
            } else {
                Q::Satisfied
            };
            assert_eq!(c.state, expected, "{c:?}")
        }
        assert_eq!(before, plan.all_potential());
        println!(
            "{backend:?} entries={} filesystem={:?} policy={:?} outcome={:?}",
            unit.entries,
            report.filesystem_time(),
            report.policy_time(),
            unit.outcome
        );
    }
}
#[test]
fn native_changes_and_namespace_substitution() {
    type Change = fn(&Path);
    for (name, change) in [
        (
            "added",
            (|p: &Path| fs::write(p.join("target/new"), b"new").unwrap()) as Change,
        ),
        ("missing", |p| {
            fs::remove_file(p.join("target/debug/out")).unwrap()
        }),
        ("replace", |p| {
            fs::rename(p.join("target/debug/out"), p.join("old")).unwrap();
            fs::write(p.join("target/debug/out"), b"fixture").unwrap();
        }),
        ("renamed", |p| {
            fs::rename(p.join("target"), p.join("renamed")).unwrap()
        }),
        ("symlink", |p| {
            fs::rename(p.join("target"), p.join("other")).unwrap();
            std::os::unix::fs::symlink("other", p.join("target")).unwrap();
        }),
        ("manifest", |p| {
            fs::remove_file(p.join("Cargo.toml")).unwrap()
        }),
        ("links", |p| {
            fs::hard_link(p.join("target/debug/out"), p.join("alias")).unwrap()
        }),
        ("metadata", |p| {
            fs::write(p.join("target/debug/out"), b"more bytes").unwrap()
        }),
        ("ancestor", |p| {
            fs::rename(p, p.with_file_name("previous")).unwrap();
            project(p);
        }),
    ] {
        let Some((_tmp, root)) = observable_tmp() else {
            return;
        };
        let p = root.join("project");
        project(&p);
        let (_plan, req) = build(&p, Backend::Bulk);
        change(&p);
        let report = req.inspect(&Live, &Quiet, &|| false, &|_| {});
        assert_eq!(
            report.units()[0].outcome,
            Outcome::Blocked,
            "{name} {:?}",
            report.units()[0]
        );
        assert!(report.units()[0].needs_new_plan);
    }
}
#[test]
fn timings_for_scoped_workloads() {
    let Some((_tmp, p)) = observable_tmp() else {
        return;
    };
    for name in ["wide", "deep", "links"] {
        project(&p.join(name));
    }
    let wide = p.join("wide/target");
    let mut deep = p.join("deep/target");
    let links = p.join("links/target");
    for i in 0..256 {
        fs::write(wide.join(i.to_string()), b"").unwrap();
        fs::hard_link(links.join("CACHEDIR.TAG"), links.join(i.to_string())).unwrap();
    }
    for _ in 0..32 {
        deep = deep.join("d");
        fs::create_dir(&deep).unwrap();
    }
    let (_plan, req) = build(&p, Backend::Bulk);
    for _ in 0..3 {
        let r = req.inspect(&Live, &Quiet, &|| false, &|_| {});
        assert_eq!(r.units().len(), 3);
        assert!(
            r.units().iter().all(|u| u.outcome == Outcome::Insufficient),
            "{:?}",
            r.units()
        );
        println!(
            "units=3 entries={} fs={:?} policy={:?} total={:?}",
            r.units().iter().map(|u| u.entries).sum::<usize>(),
            r.filesystem_time(),
            r.policy_time(),
            r.elapsed()
        );
    }
}

#[test]
fn concurrent_change_between_directory_observations() {
    use std::sync::atomic::{AtomicBool, Ordering};
    struct Changing {
        unit: std::path::PathBuf,
        changed: AtomicBool,
    }
    impl FileObserver for Changing {
        fn mounts(&self) -> Result<Mounts, i32> {
            Live.mounts()
        }
        fn directory(
            &self,
            p: &Path,
            a: &[(std::path::PathBuf, sweep::storage::AllocId)],
            list: Option<usize>,
            inside: bool,
            stop: &dyn Fn() -> bool,
        ) -> Result<Directory, Reason> {
            let result = Live.directory(p, a, list, inside, stop)?;
            if p == self.unit && list.is_some() && !self.changed.swap(true, Ordering::Relaxed) {
                fs::write(p.join("concurrent"), b"fixture").unwrap();
            }
            Ok(result)
        }
    }
    let Some((_tmp, p)) = observable_tmp() else {
        return;
    };
    project(&p);
    let (_plan, r) = build(&p, Backend::Bulk);
    let observer = Changing {
        unit: p.join("target"),
        changed: AtomicBool::new(false),
    };
    let report = r.inspect(&observer, &Quiet, &|| false, &|_| {});
    assert_eq!(report.units()[0].outcome, Outcome::Blocked);
    assert!(
        report.units()[0]
            .checks
            .iter()
            .any(|c| c.reason == Reason::DirectoryChanged)
    );
}

#[test]
fn denied_native_directory_and_blocked_call_releases_snapshot() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let p = fs::canonicalize(tmp.path()).unwrap();
    project(&p);
    let (plan, r) = build(&p, Backend::Bulk);
    let dir = p.join("target/debug");
    let original = fs::metadata(&dir).unwrap().permissions();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o000)).unwrap();
    let result = Live.directory(&dir, &[], Some(8), true, &|| false);
    fs::set_permissions(&dir, original).unwrap();
    if rustix::process::geteuid().is_root() {
        println!("denial unavailable as root")
    } else {
        assert!(
            matches!(result, Err(Reason::Unreadable(libc::EACCES | libc::EPERM))),
            "{result:?}"
        )
    }
    struct Block {
        entered: crossbeam_channel::Sender<()>,
        release: crossbeam_channel::Receiver<()>,
    }
    impl FileObserver for Block {
        fn mounts(&self) -> Result<Mounts, i32> {
            Live.mounts()
        }
        fn directory(
            &self,
            _: &Path,
            _: &[(std::path::PathBuf, sweep::storage::AllocId)],
            _: Option<usize>,
            _: bool,
            _: &dyn Fn() -> bool,
        ) -> Result<Directory, Reason> {
            self.entered.send(()).unwrap();
            self.release.recv().unwrap();
            Err(Reason::Cancelled)
        }
    }
    let (enter, entered) = crossbeam_channel::bounded(1);
    let (release, gate) = crossbeam_channel::bounded(1);
    let weak = Arc::downgrade(&plan);
    let job = std::thread::spawn(move || {
        r.inspect(
            &Block {
                entered: enter,
                release: gate,
            },
            &Quiet,
            &|| false,
            &|_| {},
        )
    });
    entered
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    drop(plan);
    assert!(weak.upgrade().is_none());
    release.send(()).unwrap();
    assert_eq!(job.join().unwrap().units()[0].outcome, Outcome::Superseded);
}

#[test]
fn repeated_inspections_release_directory_descriptors() {
    // The test runner executes other tests concurrently. Isolate the descriptor census.
    const CHILD: &str = "SWEEP_QUALIFICATION_FD_FIXTURE";
    if std::env::var_os(CHILD).is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "repeated_inspections_release_directory_descriptors",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let path = fs::canonicalize(tmp.path()).unwrap();
    project(&path);
    let (_plan, req) = build(&path, Backend::Fstatat);
    let count = || fs::read_dir("/dev/fd").unwrap().count();
    let start = count();
    for _ in 0..10 {
        let r = req.inspect(&Live, &Quiet, &|| false, &|_| {});
        assert_eq!(r.units().len(), 1);
        assert_eq!(start, count());
    }
    println!("open descriptors before and after each inspection: {start}");
}

#[test]
fn bounded_native_listing_keeps_additions_without_inventing_missing_names() {
    let Some((_tmp, path)) = observable_tmp() else {
        return;
    };
    project(&path);
    let (_plan, request) = build(&path, Backend::Bulk);
    for i in 0..8 {
        fs::write(path.join(format!("target/debug/new-{i}")), b"fixture").unwrap();
    }
    let report = request.inspect(&Live, &Quiet, &|| false, &|_| {});
    let u = &report.units()[0];
    assert_eq!(u.outcome, Outcome::Blocked);
    assert!(u.findings.iter().any(|f| f.reason == Reason::Added
        && f.path.parent() == Some(path.join("target/debug").as_path())));
    assert!(
        u.findings
            .iter()
            .any(|f| f.reason == Reason::IncompleteWalk)
    );
    assert!(!u.findings.iter().any(|f| f.reason == Reason::Missing));
    assert!(u.checks.iter().any(|c| c.requirement
        == Requirement::Policy(Precondition::IdentityRevalidated)
        && c.state == Q::Indeterminate));
}

#[test]
fn read_only_entry_points_preserve_the_selected_namespace() {
    use std::os::unix::fs::MetadataExt;
    use std::process::Command;
    let tmp = tempfile::tempdir().unwrap();
    let p = fs::canonicalize(tmp.path()).unwrap();
    project(&p);
    let snapshot = || {
        [
            "",
            "Cargo.toml",
            "target",
            "target/CACHEDIR.TAG",
            "target/debug",
            "target/debug/out",
        ]
        .map(|name| {
            let m = fs::symlink_metadata(p.join(name)).unwrap();
            (
                m.dev(),
                m.ino(),
                m.nlink(),
                m.mode(),
                m.len(),
                m.mtime(),
                m.mtime_nsec(),
                m.ctime(),
                m.ctime_nsec(),
            )
        })
    };
    let before = snapshot();
    for command in ["targets", "scan", "files", "artifacts", "plan", "delete"] {
        let mut cli = Command::new(env!("CARGO_BIN_EXE_sweep"));
        cli.env_clear()
            .env("HOME", &p)
            .env("HOMEBREW_CACHE", p.join("brew-cache"))
            .arg(command);
        if command != "targets" {
            cli.arg(&p);
        }
        let out = cli.arg("--json").output().unwrap();
        assert_eq!(
            out.status.code(),
            Some(if command == "delete" { 2 } else { 0 }),
            "{command}"
        );
        assert_eq!(snapshot(), before);
    }
    let (_plan, request) = build(&p, Backend::Bulk);
    let report = request.inspect(&Live, &Quiet, &|| false, &|_| {});
    assert_eq!(report.units().len(), 1);
    assert_eq!(snapshot(), before);
    assert_eq!(fs::read(p.join("target/debug/out")).unwrap(), b"fixture");
}
