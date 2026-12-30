//! PERF.6a. Opt-in, independent of the ordinary release smoke tests.
//! The owner controls the PTY and verifies both sides of the write boundary.
#![cfg(any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64")))]
#![allow(dead_code, reason = "shared PTY support includes other wait routines")]
#![allow(
    clippy::disallowed_methods,
    reason = "test-only disposable labs and child processes"
)]

#[path = "support/marked/audit.rs"]
mod audit;
#[path = "support/marked/child.rs"]
mod child;
#[cfg(target_os = "linux")]
#[path = "support/landlock.rs"]
mod landlock;
#[path = "support/marked/process.rs"]
mod process;
#[path = "support/marked/terminal.rs"]
mod terminal;
#[path = "support/marked/tree.rs"]
mod tree;

use crossbeam_channel::{Receiver, RecvTimeoutError, bounded, unbounded};
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use rustix::termios::{Termios, Winsize, tcgetattr, tcsetwinsize};
use serde_json::{Value, json};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use sweep::tui::terminal::{LEAVE_ALT, PASTE_OFF, SHOW_CURSOR};

use audit::{Audit, attempt};
use process::Group;
use tree::{Identity, Manifest, Shape, listing_len};

#[derive(Clone, Copy)]
struct Job {
    shape: Shape,
    reference: bool,
    sample: bool,
}

impl Job {
    fn get() -> Self {
        let shape = Shape::named(&std::env::var("PERF6A_SHAPE").unwrap());

        let (reference, sample) = match std::env::var("PERF6A_LEG").unwrap().as_str() {
            "sweep" => (false, false),
            "rm" => (true, false),
            "sweep-fds" => (false, true),
            "rm-fds" => (true, true),
            _ => panic!("unknown leg"),
        };

        Self {
            shape,
            reference,
            sample,
        }
    }
}

include!("support/pty.rs");
include!("support/release_binary.rs");

#[test]
#[ignore = "disposable APFS or ext4 benchmark, see docs/performance.md"]
fn run_leg() {
    let job = Job::get();
    let stop = process::interrupt_flag();
    let mut audit = Audit::default();

    let data = audit
        .check("freshness", || {
            fresh_binary();
            assert!(!env!("SWEEP_BUILD_COMMIT").is_empty());
        })
        .and_then(|()| {
            attempt(|| in_lab(job, &stop, &mut audit)).unwrap_or_else(|| {
                audit.record("lab setup", Some(false));
                None
            })
        });

    audit.record("uninterrupted", Some(!stop.load(Ordering::SeqCst)));

    if let Some(failure) = audit.failure() {
        println!("PERF6A_FAILED {failure}");
        panic!("benchmark leg failed");
    }

    let (timings, usage) = data.unwrap();

    let record = json!({
        "shape":job.shape.name, "leg": if job.reference { "rm" } else { "sweep" },
        "measured":env!("SWEEP_BUILD_COMMIT"), "usage":usage, "pty":timings,
        "verified":job.shape.entries(), "survivors":job.shape.remainder+1,
        "control":true, "sentinel":true, "restored":true, "confined":true, "exit":0
    });
    println!("PERF6A {record}");
}

fn in_lab(job: Job, stop: &Arc<AtomicBool>, audit: &mut Audit) -> Option<(Value, Value)> {
    let lab = tempfile::Builder::new()
        .prefix("sweep-perf6a-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(child::parent())
        .unwrap();
    let wd = lab.path().join("writable");
    fs::create_dir(&wd).unwrap();
    child::check_volume(&wd);
    fs::create_dir(wd.join("home")).unwrap();
    assert!(
        !fs::canonicalize(std::env::home_dir().unwrap())
            .unwrap()
            .starts_with(&wd)
    );
    let outside = lab.path().join("outside");
    fs::write(&outside, b"untouched").unwrap();
    let sentinel = Identity::read(&outside, b"untouched", 1);
    let run = attempt(|| exercise(job, &wd, &sentinel, stop, audit));

    if run.is_none() {
        audit.record("session setup", Some(false));
    }

    audit.check("outside sentinel", || {
        assert_eq!(Identity::read(&outside, b"untouched", 1), sentinel);
    });
    audit.check("lab listing", || assert_eq!(listing_len(lab.path()), 2));
    audit.check("cleanup", || lab.close().unwrap());
    run.flatten()
}

fn exercise(
    job: Job,
    wd: &Path,
    sentinel: &Identity,
    stop: &Arc<AtomicBool>,
    audit: &mut Audit,
) -> Option<(Value, Value)> {
    let mut pty = Pty::open(120, 24);
    let before = tcgetattr(&pty.slave).unwrap();
    let mut command = child::launcher(wd, &pty.path, job);
    command
        .args([
            "--ignored",
            "--exact",
            "confined",
            "--nocapture",
            "--test-threads=1",
            "--quiet",
        ])
        .current_dir(wd)
        .env_clear()
        .env("PERF6A_CHILD", "1")
        .env("PERF6A_SHAPE", job.shape.name)
        .env("PERF6A_LEG", std::env::var("PERF6A_LEG").unwrap())
        .env("SWEEP_REMOVAL_FIXTURES", "required")
        .env("HOME", wd.join("home"))
        .env("TMPDIR", wd)
        .stdin(Stdio::piped())
        .stdout(pty.stdio())
        .stderr(Stdio::piped());

    let mut group = Group::spawn(&mut command, stop);
    let mut manifest = None;
    let timings = (|| {
        let mut screen = terminal::Screen::new(&mut pty, &mut group);
        audit.check("scan", || {
            screen.ready();
            assert_ne!(
                modes(&before),
                modes(&tcgetattr(&screen.pty.slave).unwrap())
            );
        })?;
        let (selection, review) =
            audit.check("selection and review", || screen.prepare(job, wd))?;

        // Read the same complete manifest last on each twin. Keep it with
        // the owner even if a receipt, exit or terminal check then fails.
        manifest = Some(audit.check("manifest before", || Manifest::inspect(wd, job.shape))?);
        audit.check("sentinel before", || {
            let outside = wd.parent().unwrap().join("outside");
            assert_eq!(Identity::read(&outside, b"untouched", 1), *sentinel);
        })?;

        if job.reference {
            audit.check("reference release", || group.release_reference())?;
            Some(Value::Null)
        } else {
            let mut times = audit.check("confirmation and receipt", || {
                screen.confirm(&wd.join(job.shape.first()), job.shape.entries())
            })?;
            audit.check("quit", || screen.quit())?;
            times["selection_ns"] = json!(selection.as_nanos());
            times["review_ns"] = json!(review.as_nanos());
            Some(times)
        }
    })();

    if timings.is_some() {
        audit.check("launcher wait", || group.wait(&mut pty));
    }

    let retired = group.retire();
    audit.record("group retirement", Some(retired.stopped));
    audit.record("launcher log", Some(retired.log.is_some()));
    let usage = audit.launcher(retired.status, retired.log.as_deref().unwrap_or_default());
    audit.check("terminal restoration", || {
        pty.drain();
        assert_restored(&pty, &before);
    });
    postcheck(audit, manifest.as_ref(), wd);
    timings.zip(usage)
}

fn postcheck(audit: &mut Audit, manifest: Option<&Manifest>, wd: &Path) {
    if let Some(m) = manifest {
        audit.check("survivors", || m.survivors(wd, true));
        audit.check("removed roots", || m.targets(wd, true));
    } else {
        audit.record("survivors", None);
        audit.record("removed roots", None);
    }
}

#[test]
#[ignore = "private launcher for run_leg"]
fn confined() {
    if std::env::var("PERF6A_CHILD").as_deref() == Ok("1") {
        child::run(Job::get());
    }
}

#[test]
fn failed_receipt_keeps_independent_control_results() {
    use std::os::unix::process::ExitStatusExt;

    // A single surviving name, no executable or removal involved.
    let lab = tempfile::tempdir().unwrap();
    let survivor = lab.path().join("control");
    fs::write(&survivor, b"ok").unwrap();
    let original = Identity::read(&survivor, b"ok", 1);
    let mut audit = Audit::default();
    audit.check("confirmation and receipt", || panic!("unexpected receipt"));
    let status = ExitStatus::from_raw(101 << 8);
    let log = "STAGE grant\nSTAGE sweep\nEXIT 9\nprivate child output";
    assert!(audit.launcher(Some(status), log).is_none());
    audit.check("terminal restoration", || panic!("terminal modes changed"));
    fs::write(&survivor, b"changed").unwrap();
    audit.check("survivors", || {
        assert_eq!(Identity::read(&survivor, b"ok", 1), original);
    });
    audit.check("outside sentinel", || {
        assert_eq!(listing_len(lab.path()), 1)
    });
    let result = audit.failure().unwrap();
    assert_eq!(result["launcher_exit"], 101);
    assert_eq!(result["child_exit"], 9);
    assert_eq!(
        result["failure"],
        "confirmation and receipt, launcher, explorer, terminal restoration, survivors"
    );
    assert_eq!(result["checks"]["survivors"], false);
    assert_eq!(result["checks"]["outside sentinel"], true);
    assert!(!result.to_string().contains("private"));

    let mut early = Audit::default();
    postcheck(&mut early, None, lab.path());
    let result = early.failure().unwrap();
    assert_eq!(result["checks"]["removed roots"], Value::Null);
    assert_eq!(result["checks"]["survivors"], Value::Null);
}

#[test]
fn fixed_namespace_and_counts() {
    for (name, roots, entries, remainder) in [
        ("mixed", 1, 10_134, 0),
        ("wide", 1, 10_001, 0),
        ("deep", 1, 10_101, 0),
        ("marks", 4, 10_004, 0),
        ("small", 1, 101, 10),
        ("large", 1, 101, 20_000),
        ("links", 1, 12 + usize::from(cfg!(target_os = "linux")), 0),
    ] {
        let shape = Shape::named(name);
        assert_eq!(shape.roots.len(), roots);
        assert_eq!(shape.entries(), entries);
        assert_eq!(shape.remainder, remainder);
        assert!(shape.first().starts_with(shape.roots[0]));

        for (i, target) in shape.roots.iter().enumerate() {
            let suffix = if roots == 1 {
                String::new()
            } else {
                i.to_string()
            };

            assert_eq!(*target, format!("root/batch{suffix}"));
        }
    }

    for invalid in ["", "root", "../batch", "/tmp", "-r", "wide/../other"] {
        assert!(std::panic::catch_unwind(|| Shape::named(invalid)).is_err());
    }
}
