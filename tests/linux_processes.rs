//! The Linux process observer on real processes (docs/qualification.md,
//! *Linux process coverage*). Each fixture process is this test binary
//! re-executed in a child mode, holding resources in a fresh temporary
//! directory; nothing reads other processes' arguments, environment or
//! memory, and no test depends on an installed tool. Permission cases run
//! only as a non-root user; the namespace and `hidepid` case is ignored
//! and needs a restricted procfs prepared by its caller.
#![cfg(target_os = "linux")]
// Fixtures create, lock, map and remove their own files.
#![allow(clippy::disallowed_methods)]

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use sweep::platform::Provider;
use sweep::platform::linux::Linux;
use sweep::platform::linux::processes::{DESCRIPTORS, Processes, inventory};
use sweep::qualify::process::{Holder, Start, Use};
use sweep::qualify::{Index, ProcessObserver, ResourceUse};
use sweep::storage::AllocId;

const CHILD: &str = "SWEEP_QUALIFY_CHILD";
const MODE: &str = "SWEEP_QUALIFY_MODE";

/// The files of the resource fixture, in index order.
const NAMES: [&str; 6] = ["cwd", "read", "write", "deleted", "shared", "locked"];

fn id(path: &Path) -> AllocId {
    let m = Linux::new().unwrap().lstat(path).unwrap();
    AllocId {
        dev: m.dev,
        ino: m.ino,
        btime: m.btime,
    }
}

fn fixture() -> (tempfile::TempDir, PathBuf, Index) {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path().to_owned();
    let mut index = Index::new();
    for (i, name) in NAMES.iter().enumerate() {
        let p = d.join(name);
        if i == 0 {
            fs::create_dir(&p).unwrap();
        } else {
            fs::write(&p, [0u8; 4096]).unwrap();
        }
        index.insert(id(&p), vec![i]);
    }
    (tmp, d, index)
}

/// Re-executes this binary as the fixture child `test` in `mode`; returns
/// once it reported its resources held.
fn spawn(test: &str, dir: &Path, mode: &str) -> Child {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture", "--test-threads=1"])
        .env(CHILD, dir)
        .env(MODE, mode)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    while !line.contains("fixture-ready") {
        line.clear();
        assert_ne!(out.read_line(&mut line).unwrap(), 0, "fixture child failed");
    }
    child.stdout = Some(out.into_inner());
    child
}

fn finish(mut child: Child) {
    drop(child.stdin.take());
    assert!(child.wait().unwrap().success());
}

fn ready_and_wait() {
    println!("fixture-ready");
    std::io::stdout().flush().unwrap();
    let mut byte = [0];
    let _ = std::io::stdin().read(&mut byte);
}

/// The fixture child: holds every kind of resource the observer reports.
#[test]
fn child_holds_resources() {
    let Some(dir) = std::env::var_os(CHILD) else {
        return;
    };
    let d = Path::new(&dir);
    match std::env::var(MODE).unwrap().as_str() {
        "resources" => {
            std::env::set_current_dir(d.join("cwd")).unwrap();
            let _read = fs::File::open(d.join("read")).unwrap();
            let _write = fs::OpenOptions::new()
                .write(true)
                .open(d.join("write"))
                .unwrap();
            let _deleted = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(d.join("deleted"))
                .unwrap();
            fs::remove_file(d.join("deleted")).unwrap();
            let shared = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(d.join("shared"))
                .unwrap();
            // SAFETY: a 4096-byte fixture file, a valid descriptor and a
            // checked result; the mapping lives until this child exits.
            let ptr = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    4096,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_SHARED,
                    shared.as_raw_fd(),
                    0,
                )
            };
            assert_ne!(ptr, libc::MAP_FAILED);
            // Only the mapping refers to the file from now on.
            drop(shared);
            let locked = fs::File::open(d.join("locked")).unwrap();
            rustix::fs::flock(&locked, rustix::fs::FlockOperation::LockExclusive).unwrap();
            ready_and_wait();
        }
        "descriptors" => {
            let limit = (DESCRIPTORS + 64) as u64;
            rustix::process::setrlimit(
                rustix::process::Resource::Nofile,
                rustix::process::Rlimit {
                    current: Some(limit),
                    maximum: rustix::process::getrlimit(rustix::process::Resource::Nofile).maximum,
                },
            )
            .unwrap();
            let held: Vec<_> = (0..DESCRIPTORS)
                .map(|_| fs::File::open("/dev/null").unwrap())
                .collect();
            std::env::set_current_dir(d.join("cwd")).unwrap();
            ready_and_wait();
            drop(held);
        }
        "undumpable" => {
            std::env::set_current_dir(d.join("cwd")).unwrap();
            let _read = fs::File::open(d.join("read")).unwrap();
            rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable)
                .unwrap();
            ready_and_wait();
        }
        "workflow" => {
            // Every name is a hard link to an allocation inside a reviewed
            // unit; the held names are outside every unit.
            std::env::set_current_dir(std::env::var_os("SWEEP_RESOURCE_CWD").unwrap()).unwrap();
            let _read = fs::File::open(d.join("read")).unwrap();
            let _write = fs::OpenOptions::new()
                .write(true)
                .open(d.join("write"))
                .unwrap();
            let shared = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(d.join("shared"))
                .unwrap();
            // SAFETY: a 4096-byte fixture file, a valid descriptor and a
            // checked result; the mapping lives until this child exits.
            let ptr = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    4096,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_SHARED,
                    shared.as_raw_fd(),
                    0,
                )
            };
            assert_ne!(ptr, libc::MAP_FAILED);
            drop(shared);
            let locked = fs::File::open(d.join("locked")).unwrap();
            rustix::fs::flock(&locked, rustix::fs::FlockOperation::LockShared).unwrap();
            ready_and_wait();
        }
        other => panic!("unknown mode {other}"),
    }
}

const RESOURCES: &str = "child_holds_resources";

fn hits_of(pid: i32, index: &Index) -> (sweep::qualify::Coverage, Vec<(usize, ResourceUse)>) {
    let mut hits = Vec::new();
    let c = inventory(&[pid], index, &|| false, &mut |i, r| hits.push((i, r)));
    (c, hits)
}

#[test]
fn descriptors_directories_deleted_files_and_mappings() {
    let (_tmp, d, index) = fixture();
    let child = spawn(RESOURCES, &d, "resources");
    let pid = child.id() as i32;
    // Identity over names: a rename after the review changes nothing.
    fs::rename(d.join("write"), d.join("renamed")).unwrap();
    let time = std::time::Instant::now();
    let (c, hits) = hits_of(pid, &index);
    let elapsed = time.elapsed();
    println!("fixture inspection {elapsed:?} · {c:?}");
    assert_eq!((c.listed, c.identified), (1, 1), "{c:?}");
    assert_eq!((c.denied, c.lost, c.incomplete), (0, 0, 0), "{c:?}");
    let uses = |i: usize| -> Vec<Use> {
        hits.iter()
            .filter(|(o, _)| *o == i)
            .map(|(_, r)| r.usage)
            .collect()
    };
    assert_eq!(uses(0), [Use::WorkingDirectory]);
    assert_eq!(uses(1), [Use::ReadDescriptor]);
    assert_eq!(uses(2), [Use::WritableDescriptor]);
    // Open but unlinked: matched by allocation identity.
    assert_eq!(uses(3), [Use::WritableDescriptor]);
    // `maps` has no birth time: never more than a weak association.
    assert_eq!(uses(4), [Use::WeakAssociation]);
    assert!(!Use::WeakAssociation.known_use() && !Use::WeakAssociation.writer());
    assert_eq!(uses(5), [Use::ReadDescriptor]);
    for (_, r) in &hits {
        assert!(
            matches!(r.holder, Holder::Pinned { pid: p, start: Start::BootTicks(t) } if p == pid && t > 0),
            "{r:?}"
        );
    }
    assert!(Use::WritableDescriptor.writer());

    // The whole inventory adds the lock table, positive-only, and finds
    // the same associations of the child.
    let mut all = Vec::new();
    let c = Processes.observe(&index, &|| false, &mut |i, r| all.push((i, r)));
    println!("system inventory {c:?}");
    assert!(
        !c.unavailable && c.listed >= 2 && c.identified >= 2,
        "{c:?}"
    );
    for hit in &hits {
        assert!(all.contains(hit), "{hit:?} missing from {all:?}");
    }
    let locks: Vec<_> = all
        .iter()
        .filter(|(_, r)| r.usage == Use::LockAssociation)
        .collect();
    assert_eq!(locks.len(), 1, "{all:?}");
    let (owner, lock) = locks[0];
    // The lock table's holder cannot be pinned: no start time is shown.
    assert_eq!(
        (*owner, lock.holder, lock.object.btime),
        (5, Holder::Unpinned { pid }, 0)
    );
    assert!(!Use::LockAssociation.known_use() && !Use::LockAssociation.writer());
    finish(child);
}

/// A process that exits while it is inspected is lost, and nothing found
/// in it is published; one gone before is lost too.
#[test]
fn exit_during_inspection_loses_the_process() {
    let (_tmp, d, index) = fixture();
    let child = std::cell::RefCell::new(Some(spawn(RESOURCES, &d, "resources")));
    let pid = child.borrow().as_ref().unwrap().id() as i32;
    let polls = std::cell::Cell::new(0);
    let c = inventory(
        &[pid],
        &index,
        &|| {
            polls.set(polls.get() + 1);
            // After the first identity read: the child exits and is
            // reaped while its resources are read.
            if polls.get() == 2
                && let Some(child) = child.borrow_mut().take()
            {
                finish(child);
            }
            false
        },
        &mut |_, r| panic!("published an exited process: {r:?}"),
    );
    assert!(child.borrow().is_none(), "the child was not stopped");
    assert_eq!((c.identified, c.denied), (0, 0), "{c:?}");
    assert!(c.lost >= 1, "{c:?}");
    let (c, hits) = hits_of(pid, &index);
    assert!(hits.is_empty());
    assert_eq!((c.lost, c.identified), (1, 0), "{c:?}");
}

/// A cancelled inventory publishes nothing pending and reports itself
/// incomplete.
#[test]
fn cancellation_publishes_nothing() {
    let (_tmp, d, index) = fixture();
    let child = spawn(RESOURCES, &d, "resources");
    let pid = child.id() as i32;
    let polls = std::cell::Cell::new(0);
    let c = inventory(
        &[pid],
        &index,
        &|| {
            polls.set(polls.get() + 1);
            polls.get() > 3
        },
        &mut |_, r| panic!("published an interrupted process: {r:?}"),
    );
    assert!(c.partial() && c.incomplete >= 1, "{c:?}");
    finish(child);
}

/// More descriptors than the bound: the table is incomplete, never read as
/// a complete absence.
#[test]
fn descriptor_bound_is_incomplete_coverage() {
    let (_tmp, d, index) = fixture();
    let child = spawn(RESOURCES, &d, "descriptors");
    let pid = child.id() as i32;
    let (c, hits) = hits_of(pid, &index);
    assert_eq!(c.identified, 1, "{c:?}");
    assert!(c.incomplete >= 1, "{c:?}");
    // What was examined is still reported.
    assert!(
        hits.iter()
            .any(|(i, r)| *i == 0 && r.usage == Use::WorkingDirectory),
        "{hits:?}"
    );
    finish(child);
}

/// An ordinary user cannot read the resources of a non-dumpable process of
/// its own, nor of another user's: denied, never absent.
#[test]
fn denied_processes_are_counted() {
    if rustix::process::geteuid().is_root() {
        eprintln!("skipping: root may read every process");
        return;
    }
    let (_tmp, d, index) = fixture();
    let child = spawn(RESOURCES, &d, "undumpable");
    let pid = child.id() as i32;
    let (c, hits) = hits_of(pid, &index);
    assert!(hits.is_empty(), "{hits:?}");
    assert!(c.denied >= 1, "{c:?}");
    finish(child);

    let mut all = Vec::new();
    let c = Processes.observe(&index, &|| false, &mut |i, r| all.push((i, r)));
    let me = rustix::process::geteuid();
    let others = fs::read_dir("/proc")
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().to_str()?.parse::<u32>().ok())
        .filter_map(|p| {
            use std::os::unix::fs::MetadataExt;
            fs::metadata(format!("/proc/{p}")).ok().map(|m| m.uid())
        })
        .any(|uid| uid != me.as_raw());
    if others {
        assert!(c.denied >= 1, "{c:?}");
    }
}

/// Run inside a PID namespace with its own procfs, or with a `/proc`
/// mounted `hidepid=invisible`: coverage is partial even when every
/// listed process is examined. Needs `SWEEP_PROC_RESTRICTED=1` from the
/// caller that prepared it (see docs/qualification.md).
#[test]
#[ignore = "needs a namespaced or hidepid procfs"]
fn restricted_procfs_is_partial_coverage() {
    if std::env::var_os("SWEEP_PROC_RESTRICTED").is_none() {
        eprintln!("skipping: SWEEP_PROC_RESTRICTED is not set");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let held = tmp.path().join("held");
    fs::write(&held, b"x").unwrap();
    let _file = fs::File::open(&held).unwrap();
    let index = Index::from([(id(&held), vec![0])]);
    let mut hits = Vec::new();
    let c = Processes.observe(&index, &|| false, &mut |i, r| hits.push((i, r)));
    println!("restricted inventory {c:?}");
    assert!(!c.unavailable, "{c:?}");
    assert!(c.incomplete >= 1, "{c:?}");
    // What is visible is still reported.
    assert!(
        hits.iter().any(|(_, r)| r.usage == Use::ReadDescriptor),
        "{hits:?}"
    );
}

const WORKFLOW: &str = "SWEEP_NATIVE_WORKFLOW";
const CASES: [&str; 5] = ["cwd", "read", "write", "shared", "locked"];

/// The explorer's native inspection on a real scan, plan and selection:
/// stable units, then a fixture process holding each kind of resource, a
/// process that exits mid-inventory, cancellation and drift. No unit is
/// ever established, and the inspection leaves no descriptor behind. Runs
/// in a child with a cleared environment and a temporary home, so the
/// registry it resolves is the fixture's.
#[test]
fn native_workflow_never_establishes_a_unit() {
    use std::cell::{Cell, RefCell};
    use std::os::unix::fs::PermissionsExt;
    use std::sync::Arc;
    use sweep::classify::{RegistryContext, classify_registry};
    use sweep::plan::{Plan, QualificationState as Q, Requirement, Status};
    use sweep::platform::Platform;
    use sweep::platform::linux::{config, live::Live};
    use sweep::policy::Precondition as P;
    use sweep::qualify::{
        FileObserver, Outcome, Progress, Reason, Report, Request, RootContextStatus, Unit,
    };
    use sweep::scanner::{CancelToken, Engine, ScanOptions};
    use sweep::tui::live::native;

    let Some(home) = std::env::var_os(WORKFLOW) else {
        // The system temporary directory is a registered location and
        // would change the candidate policy.
        let tmp = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
        let home = fs::canonicalize(tmp.path()).unwrap();
        // The stable inspection expects every name confirmed and every
        // identity strong. Linux confirms names only on some filesystems
        // (docs/qualification.md, *Filesystem evidence on Linux*): skip
        // elsewhere (XFS, ZFS, overlayfs), unless CI requires the fixture.
        let unobservable = match Live.root_binding(&home, &|| false) {
            Ok(b) if b.parents.iter().any(AllocId::weak) => Some(Reason::WeakIdentity),
            Ok(_) => None,
            Err(r @ (Reason::NamespaceUnconfirmed | Reason::WeakIdentity)) => Some(r),
            Err(r) => panic!("{}: {r:?}", home.display()),
        };
        if let Some(reason) = unobservable {
            assert!(
                std::env::var_os("SWEEP_LIVE_FIXTURES").is_none_or(|v| v != "required"),
                "the target directory cannot be observed live: {reason:?}"
            );
            eprintln!("skipping: the target directory cannot be observed live ({reason:?})");
            return;
        }
        let status = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "native_workflow_never_establishes_a_unit",
                "--nocapture",
            ])
            .env_clear()
            .env(WORKFLOW, &home)
            .env("HOME", &home)
            .current_dir(&home)
            .status()
            .unwrap();
        assert!(status.success());
        return;
    };
    let home = Path::new(&home);
    let projects = home.join("projects");
    let resources = home.join("resources");
    fs::create_dir(&resources).unwrap();
    for name in CASES {
        let project = projects.join(name);
        let target = project.join("target");
        fs::create_dir_all(target.join("debug")).unwrap();
        fs::write(
            project.join("Cargo.toml"),
            b"[package]\nname = \"fixture\"\nversion = \"0.0.1\"\n",
        )
        .unwrap();
        fs::write(target.join("CACHEDIR.TAG"), b"fixture").unwrap();
        fs::write(target.join("debug/out"), [0u8; 4096]).unwrap();
        if name != "cwd" {
            fs::hard_link(target.join("debug/out"), resources.join(name)).unwrap();
        }
    }
    fs::write(home.join(".npmrc"), b"cache=~/cache\n").unwrap();
    let resolved = sweep::targets::resolve_observed(
        Platform::Linux,
        home.to_owned(),
        &|k| std::env::var_os(k),
        &config::discover,
        None,
        &|| false,
    );
    let locations = Arc::new(RegistryContext::from(&resolved));
    assert!(!locations.locations().targets.is_empty());
    assert_eq!(
        Live.live_registry(&|| false).unwrap().locations(),
        locations.locations()
    );
    let roots = CASES.iter().map(|name| projects.join(name)).collect();
    let scan = Arc::new(
        Engine::new(Linux::new().unwrap(), 2)
            .scan(&ScanOptions::new(roots), &CancelToken::new(), None)
            .unwrap(),
    );
    assert_eq!(scan.trees().len(), CASES.len());
    let labels = classify_registry(&scan, locations.clone(), 0, &|| false).unwrap();
    let plan = Arc::new(Plan::build_shared(scan, &labels, &|| false).unwrap());
    let mut selection = plan.selection();
    for candidate in plan
        .candidates()
        .iter()
        .filter(|c| c.status() == Status::Potential)
    {
        selection.select(&plan, candidate.id()).unwrap();
    }
    let before = selection.totals(&plan, &|| false).unwrap();
    let request = Request::new(&plan, &selection, 1).unwrap();
    let inspect = |name: &str, stop: &dyn Fn() -> bool, progress: &dyn Fn(Progress)| {
        let report = native(&request, stop, progress).unwrap();
        assert_eq!(report.binding(), request.binding());
        assert_eq!(report.units().len(), CASES.len());
        assert_eq!(selection.totals(&plan, &|| false).unwrap(), before);
        assert!(
            selection
                .ids(&plan)
                .unwrap()
                .eq(report.units().iter().map(|u| &u.id))
        );
        for u in report.units() {
            assert_ne!(u.outcome, Outcome::Established, "{name}: {u:?}");
        }
        println!(
            "{name} {:?} filesystem={:?} replay={:?} inventory={:?} total={:?}",
            report.coverage(),
            report.filesystem_time(),
            report.policy_time(),
            report.process_time(),
            report.elapsed()
        );
        report
    };
    fn state(unit: &Unit, req: Requirement) -> Q {
        unit.checks
            .iter()
            .find(|c| c.requirement == req)
            .unwrap()
            .state
    }
    let unit = |report: &Report, name: &str| {
        report
            .units()
            .iter()
            .position(|u| u.path == projects.join(name).join("target"))
            .unwrap()
    };
    let descriptors = || fs::read_dir("/proc/self/fd").unwrap().count();
    let initial = descriptors();
    let quiet = inspect("stable", &|| false, &|_| {});
    assert_eq!(descriptors(), initial);
    assert!(quiet.coverage().listed > 0 && quiet.coverage().identified > 0);
    for u in quiet.units() {
        assert_eq!(u.root_context.status, RootContextStatus::Equivalent);
        assert_eq!(u.root_context.separate, CASES.len() - 1);
        for requirement in [
            Requirement::Policy(P::IdentityRevalidated),
            Requirement::Policy(P::ObservationComplete),
            Requirement::Policy(P::NoProtectedDescendants),
            Requirement::FilesystemBoundaryAbsent,
        ] {
            assert_eq!(
                state(u, requirement),
                Q::Satisfied,
                "{requirement:?} {:?}",
                u.findings
            );
        }
        assert!(!u.needs_new_plan);
        assert_eq!(
            state(u, Requirement::Policy(P::AppStopped)),
            Q::Indeterminate
        );
        // A quiet inventory never satisfies a process requirement.
        assert_eq!(state(u, Requirement::NoActiveWriter), Q::Indeterminate);
        assert_eq!(u.outcome, Outcome::Insufficient, "{:?}", u.uses);
    }

    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child_holds_resources", "--nocapture"])
        .env(CHILD, &resources)
        .env(MODE, "workflow")
        .env("SWEEP_RESOURCE_CWD", projects.join("cwd/target/debug"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut out = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        while !line.contains("fixture-ready") {
            line.clear();
            assert_ne!(out.read_line(&mut line).unwrap(), 0);
        }
        child.stdout = Some(out.into_inner());
    }
    let pid = child.id() as i32;
    let active = inspect("active", &|| false, &|_| {});
    for (name, expected, outcome) in [
        ("cwd", vec![Use::WorkingDirectory], Outcome::Blocked),
        ("read", vec![Use::ReadDescriptor], Outcome::Blocked),
        ("write", vec![Use::WritableDescriptor], Outcome::Blocked),
        // No birth time in `maps`: weak, never blocking on its own.
        ("shared", vec![Use::WeakAssociation], Outcome::Insufficient),
        (
            "locked",
            vec![Use::ReadDescriptor, Use::LockAssociation],
            Outcome::Blocked,
        ),
    ] {
        let u = &active.units()[unit(&active, name)];
        let mut held: Vec<Use> = u
            .uses
            .iter()
            .filter(|r| r.holder.pid() == Some(pid))
            .map(|r| r.usage)
            .collect();
        held.sort_by_key(|u| format!("{u:?}"));
        held.dedup();
        let mut expected = expected;
        expected.sort_by_key(|u| format!("{u:?}"));
        println!("fixture {name} {held:?}");
        assert_eq!(held, expected, "{name}");
        assert_eq!(u.outcome, outcome, "{name}");
        assert!(!u.needs_new_plan);
        assert_eq!(
            state(u, Requirement::Policy(P::AppStopped)),
            Q::Indeterminate
        );
        assert_eq!(
            state(u, Requirement::NoActiveWriter),
            if name == "write" {
                Q::Unsatisfied
            } else {
                Q::Indeterminate
            }
        );
    }

    // The fixture exits after the process list is taken.
    let processing = Cell::new(false);
    let calls = Cell::new(0);
    let child = RefCell::new(&mut child);
    let lost = inspect(
        "child exit",
        &|| {
            if processing.get() {
                calls.set(calls.get() + 1);
                if calls.get() == 2 {
                    let mut c = child.borrow_mut();
                    drop(c.stdin.take());
                    assert!(c.wait().unwrap().success());
                    drop(c.stdout.take());
                }
            }
            false
        },
        &|p| processing.set(matches!(p, Progress::Processes)),
    );
    assert!(calls.get() >= 2 && lost.coverage().lost > 0 && lost.coverage().partial());
    // Only the lock table may still name the exited holder, as a weak,
    // positive-only association.
    assert!(lost.units().iter().all(|u| {
        u.uses
            .iter()
            .all(|r| r.holder.pid() != Some(pid) || r.usage == Use::LockAssociation)
    }));
    assert_eq!(descriptors(), initial);
    let polls = Cell::new(0);
    let cancelled = inspect(
        "cancel",
        &|| {
            if processing.get() {
                polls.set(polls.get() + 1);
            }
            polls.get() >= 8
        },
        &|p| {
            if matches!(p, Progress::Processes) {
                processing.set(true);
            }
        },
    );
    assert!(cancelled.coverage().partial());
    assert!(
        cancelled
            .units()
            .iter()
            .all(|u| u.outcome == Outcome::Cancelled)
    );

    fs::remove_file(projects.join("read/Cargo.toml")).unwrap();
    fs::write(projects.join("write/target/debug/new"), b"new").unwrap();
    fs::write(projects.join("cwd/target/debug/out"), b"changed").unwrap();
    fs::remove_file(projects.join("locked/target/debug/out")).unwrap();
    fs::write(projects.join("locked/target/debug/out"), b"changed").unwrap();
    let denied = projects.join("shared/target/debug");
    let mode = fs::metadata(&denied).unwrap().permissions();
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o000)).unwrap();
    let drift = inspect("drift", &|| false, &|_| {});
    fs::set_permissions(&denied, mode).unwrap();
    for (name, reason) in [
        ("read", Reason::Missing),
        ("read", Reason::PolicyChanged),
        ("write", Reason::Added),
        ("cwd", Reason::MetadataChanged),
        ("locked", Reason::Replaced),
    ] {
        let u = &drift.units()[unit(&drift, name)];
        assert_eq!(u.outcome, Outcome::Blocked);
        assert!(
            u.needs_new_plan && u.findings.iter().any(|f| f.reason == reason),
            "{name} {:?}",
            u.findings
        );
    }
    let restricted = &drift.units()[unit(&drift, "shared")];
    if rustix::process::geteuid().is_root() {
        println!("directory denial unavailable as root");
    } else {
        assert!(
            restricted
                .findings
                .iter()
                .any(|f| matches!(f.reason, Reason::Unreadable(libc::EACCES | libc::EPERM)))
        );
    }
    fs::write(home.join(".npmrc"), b"cache=~/cache\ncolor=true\n").unwrap();
    assert_eq!(
        Live.live_registry(&|| false).unwrap().locations(),
        locations.locations()
    );
    println!("descriptors before={initial} after={}", descriptors());
    assert_eq!(descriptors(), initial);
}
