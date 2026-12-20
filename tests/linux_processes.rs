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
use sweep::qualify::process::Use;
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
        assert_eq!(r.pid, pid);
        assert!(r.start.0 > 0);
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
    assert_eq!((*owner, lock.pid, lock.object.btime), (5, pid, 0));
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
