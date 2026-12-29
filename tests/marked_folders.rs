//! PERF.6a. Opt-in, independent of the ordinary release smoke tests.
//! The owner controls the PTY and verifies both sides of the write boundary.
#![cfg(any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64")))]
#![allow(dead_code, reason = "shared PTY support includes other wait routines")]
#![allow(
    clippy::disallowed_methods,
    reason = "test-only disposable labs and child processes"
)]

#[path = "support/marked/child.rs"]
mod child;
#[cfg(target_os = "linux")]
#[path = "support/landlock.rs"]
mod landlock;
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
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};
use sweep::tui::terminal::{LEAVE_ALT, PASTE_OFF, SHOW_CURSOR};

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

struct Group(Child);

impl Group {
    fn running(&mut self) {
        if let Some(status) = self.0.try_wait().unwrap() {
            let log = self.log();
            panic!("launcher exited early: {status}, {log}");
        }
    }

    fn finish(&mut self, pty: &mut Pty) -> Value {
        let end = Instant::now() + WAIT * 3;

        let status = loop {
            if let Some(status) = self.0.try_wait().unwrap() {
                break status;
            }

            assert!(Instant::now() < end, "child did not finish");

            if let Ok(bytes) = pty.rx.recv_timeout(Duration::from_millis(20)) {
                pty.seen.extend(bytes);
            }
        };

        let log = self.log();
        assert!(status.success(), "confined child failed: {log}");
        let record = log.trim().strip_prefix("PERF6A ").unwrap();
        serde_json::from_str(record).unwrap()
    }

    fn log(&mut self) -> String {
        std::io::read_to_string(self.0.stderr.take().unwrap()).unwrap()
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        use rustix::process::{Pid, Signal, kill_process_group};

        if matches!(self.0.try_wait(), Ok(None)) {
            let group = Pid::from_raw(self.0.id() as i32).unwrap();
            let _ = kill_process_group(group, Signal::KILL);
            let _ = self.0.wait();
        }
    }
}

include!("support/pty.rs");
include!("support/release_binary.rs");

#[test]
#[ignore = "disposable APFS or ext4 benchmark, see docs/performance.md"]
fn run_leg() {
    let job = Job::get();
    let _sweep = fresh_binary();
    assert!(!env!("SWEEP_BUILD_COMMIT").is_empty());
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
    let result = std::panic::catch_unwind(|| exercise(job, &wd, &outside, &sentinel));
    // Check the boundary even after an early exit, timeout or bad receipt.
    assert_eq!(Identity::read(&outside, b"untouched", 1), sentinel);
    assert_eq!(listing_len(lab.path()), 2);
    lab.close().unwrap();
    let (timings, usage) = result.unwrap_or_else(|err| std::panic::resume_unwind(err));

    let record = json!({
        "shape":job.shape.name, "leg": if job.reference { "rm" } else { "sweep" },
        "measured":env!("SWEEP_BUILD_COMMIT"), "usage":usage, "pty":timings,
        "verified":job.shape.entries(), "survivors":job.shape.remainder+1,
        "control":true, "sentinel":true, "restored":true, "confined":true, "exit":0
    });
    println!("PERF6A {record}");
}

fn exercise(job: Job, wd: &Path, outside: &Path, sentinel: &Identity) -> (Value, Value) {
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
        .process_group(0)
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

    let mut group = Group(command.spawn().unwrap());
    let mut screen = terminal::Screen::new(&mut pty, &mut group);
    screen.ready();
    assert_ne!(
        modes(&before),
        modes(&tcgetattr(&screen.pty.slave).unwrap())
    );
    let (selection, review) = screen.prepare(job, wd);
    // Read the same complete manifest last on each twin. The cancelled
    // explorer must have left every selected name for the reference.
    let manifest = Manifest::inspect(wd, job.shape);
    assert_eq!(Identity::read(outside, b"untouched", 1), *sentinel);

    let timings = if job.reference {
        group.0.stdin.take().unwrap().write_all(&[1]).unwrap();
        Value::Null
    } else {
        let mut times = screen.confirm(&wd.join(job.shape.first()), job.shape.entries());
        screen.quit();
        times["selection_ns"] = json!(selection.as_nanos());
        times["review_ns"] = json!(review.as_nanos());
        times
    };

    let usage = group.finish(&mut pty);
    pty.drain();
    assert_restored(&pty, &before);
    manifest.check(wd, true);
    (timings, usage)
}

#[test]
#[ignore = "private launcher for run_leg"]
fn confined() {
    if std::env::var("PERF6A_CHILD").as_deref() == Ok("1") {
        child::run(Job::get());
    }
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
