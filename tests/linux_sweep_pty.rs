//! The release `sweep` binary removes marked entries on Linux from a real
//! pseudoterminal (LINUX.4). The supervisor owns the lab and the terminal.
//! The launcher (this test binary, re-executed on the PTY) confines its own
//! thread with Landlock to the lab's writable directory and the PTY device,
//! proves that writes outside are denied, then becomes the release
//! executable with the same PID and restrictions. The release binary makes
//! the real account, home and filesystem checks; the account's home is
//! never a scan root and lies outside the grant.
//!
//! Ignored by default: it needs `cargo build --locked --release`, an
//! ordinary account with an existing home, Landlock ABI 3 or later and a
//! temporary directory (`TMPDIR`, else `/tmp`) on writable local ext4. Run it with
//! `cargo test --locked --test linux_sweep_pty -- --ignored --exact release_smoke`.
//! A host that cannot run it prints `skipping:`; with
//! `SWEEP_REMOVAL_FIXTURES=required` (CI) that is a failure instead.
#![cfg(target_os = "linux")]
#![allow(clippy::disallowed_methods)] // builds its own fixtures

use crossbeam_channel::{Receiver, RecvTimeoutError, bounded, unbounded};
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use rustix::termios::{Termios, Winsize, tcgetattr, tcsetwinsize};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, symlink};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};
use sweep::platform::linux::mounts;
use sweep::tui::terminal::{LEAVE_ALT, PASTE_OFF, SHOW_CURSOR};

include!("support/pty.rs");
include!("support/release_binary.rs");

#[path = "support/cache_pty.rs"]
mod cache_pty;
#[path = "support/cache_snapshot.rs"]
mod cache_snapshot;
#[path = "support/denial_pty.rs"]
mod denial_pty;
#[path = "support/denial_tree.rs"]
mod denial_tree;
#[path = "support/landlock.rs"]
mod landlock;
#[path = "support/socket_pty.rs"]
mod socket_pty;

const REQUIRED: &str = "SWEEP_REMOVAL_FIXTURES";
/// Set only for the launcher: the PTY device it may write.
const CHILD: &str = "SWEEP_PTY_CHILD";
/// The lab's parent, passed to the launcher.
const PARENT: &str = "SWEEP_PTY_PARENT";
/// Ratatui hides the cursor after the last cell of every frame.
const FRAME_END: &[u8] = b"\x1b[?25l";

/// Why this host cannot run the confined release case, if it cannot.
fn preflight() -> Result<u32, String> {
    use rustix::process::{getegid, geteuid, getgid, getuid};
    if getuid().is_root() {
        return Err("uid 0: Sweep refuses root, run as an ordinary user".into());
    }
    if getuid() != geteuid() || getgid() != getegid() {
        return Err("real and effective IDs differ".into());
    }
    let caps = rustix::thread::capabilities(None).map_err(|e| format!("capget: {e}"))?;
    if !caps.effective.is_empty() || !caps.permitted.is_empty() {
        return Err("the process holds capabilities".into());
    }
    let abi = landlock::abi()?;
    if abi < 3 {
        return Err(format!("Landlock ABI {abi} is older than 3"));
    }
    Ok(abi)
}

/// The lab's parent: this process's temporary directory (`TMPDIR`, else
/// `/tmp`), which must be on writable local ext4.
fn parent() -> Result<PathBuf, String> {
    let dir = std::env::temp_dir();
    let dir = fs::canonicalize(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let v = mounts::volume_of(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if v.fs_type != "ext4" || v.read_only {
        return Err(format!(
            "the temporary directory is on {} (read-only {}); set TMPDIR to a \
             directory on writable local ext4",
            v.fs_type, v.read_only
        ));
    }
    Ok(dir)
}

#[test]
#[ignore = "confined launcher, invoked by release_smoke on the pseudoterminal"]
fn launch() {
    let Some(tty) = std::env::var_os(CHILD) else {
        return;
    };
    let tty = PathBuf::from(tty);
    let wd = std::env::current_dir().unwrap();
    assert_eq!(wd.file_name().unwrap(), "writable");
    assert_eq!(fs::canonicalize(&wd).unwrap(), wd);
    let lab = wd.parent().unwrap();
    assert_eq!(
        lab.parent().unwrap(),
        Path::new(&std::env::var_os(PARENT).unwrap())
    );
    assert!(
        lab.file_name()
            .unwrap()
            .as_bytes()
            .starts_with(b"sweep-pty-")
    );
    assert!(tty.starts_with("/dev/pts"), "{}", tty.display());
    landlock::confine(&[&wd], &[&tty]).unwrap();
    // Writes outside the grant must fail before the release binary runs.
    landlock::prove(lab, &lab.join("outside"), &wd).unwrap();
    let mut cmd = Command::new(binary());
    cmd.env_clear()
        .env("HOME", wd.join("home"))
        .env("TMPDIR", &wd)
        .env("TERM", "xterm-256color")
        .args(["explore", "--workers", "2", "root"]);
    let cache = wd.join("home/redirected");

    if cache.is_dir() {
        cmd.env("XDG_CACHE_HOME", cache);
    }

    // Same PID, same Landlock domain and no_new_privs across exec.
    panic!("exec failed: {}", cmd.exec());
}

struct Session {
    p: Pty,
    child: Option<Child>,
    parser: vt100::Parser,
    /// Output bytes already fed to `parser`.
    parsed: usize,
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(child) = self.child.as_mut()
            && child.try_wait().ok().flatten().is_none()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Session {
    fn receive(&mut self, end: Instant, what: &str) {
        let left = end.saturating_duration_since(Instant::now());
        match self.p.rx.recv_timeout(left) {
            Ok(chunk) => self.p.seen.extend(chunk),
            Err(e) => panic!(
                "waiting for {what} ({e:?}):\n{}",
                self.parser.screen().contents()
            ),
        }
    }

    /// The first complete frame whose screen satisfies `cond`.
    fn until(&mut self, what: &str, cond: impl Fn(&str) -> bool) -> String {
        let end = Instant::now() + WAIT;
        loop {
            self.parser.process(&self.p.seen[self.parsed..]);
            self.parsed = self.p.seen.len();
            let screen = self.parser.screen().contents();
            if self.p.seen.ends_with(FRAME_END) && cond(&screen) {
                return screen;
            }
            self.receive(end, what);
        }
    }

    fn wait(&mut self, pattern: &str) -> String {
        if matches!(pattern, "[ Cancel ]    Delete" | "Cancel    [ Delete ]") {
            // The buttons start the row above the key hints.
            self.until(pattern, |s| {
                s.lines().rev().nth(1).is_some_and(|row| {
                    row.trim()
                        .strip_prefix(pattern)
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
                })
            })
        } else {
            self.until(pattern, |s| s.contains(pattern))
        }
    }

    fn key(&mut self, bytes: &[u8], pattern: &str) -> String {
        self.p.send(bytes);
        self.wait(pattern)
    }

    /// One more complete frame before a key the dialog judges against
    /// what it has shown; `g` scrolls the preview to its top.
    fn sync(&mut self) {
        let mark = self.p.seen.len();
        self.p.send(b"g");
        let end = Instant::now() + WAIT;
        while !(contains(&self.p.seen[mark..], FRAME_END) && self.p.seen.ends_with(FRAME_END)) {
            self.receive(end, "a redraw");
        }
    }

    fn resize(&mut self, cols: u16, rows: u16) {
        tcsetwinsize(
            &self.p.slave,
            Winsize {
                ws_row: rows,
                ws_col: cols,
                ws_xpixel: 0,
                ws_ypixel: 0,
            },
        )
        .unwrap();
        self.parser.screen_mut().set_size(rows, cols);
        rustix::process::kill_process(
            rustix::process::Pid::from_raw(self.child.as_ref().unwrap().id() as i32).unwrap(),
            rustix::process::Signal::WINCH,
        )
        .unwrap();
    }

    fn preview(&mut self, entries: &str) {
        self.key(b"W", "[ Cancel ]    Delete");
        self.wait(entries);
        self.sync();
    }
}

fn snapshot(p: &Path) -> (u64, u64, u64, Vec<u8>) {
    let m = fs::symlink_metadata(p).unwrap();
    (m.dev(), m.ino(), m.nlink(), fs::read(p).unwrap())
}

fn names(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    out.sort();
    out
}

/// Marks a folder, a file and a hidden file inside the marked folder,
/// cancels on the default choice, then confirms deliberately. The hard link
/// and the symlink inside the folder go; their partner and target stay.
#[test]
#[ignore = "requires cargo build --locked --release, an ordinary account and an ext4 TMPDIR"]
fn release_smoke() {
    let (abi, parent) = match preflight().and_then(|abi| Ok((abi, parent()?))) {
        Ok(found) => found,
        Err(why) => {
            assert_ne!(
                std::env::var(REQUIRED).as_deref(),
                Ok("required"),
                "{REQUIRED}=required, but {why}"
            );
            println!("skipping: {why}");
            return;
        }
    };
    // Refuse a release build that is not the code under test.
    fresh_binary();
    let lab = tempfile::Builder::new()
        .prefix("sweep-pty-")
        .tempdir_in(&parent)
        .unwrap();
    let wd = lab.path().join("writable");
    let root = wd.join("root");
    let tree = root.join("build");
    let hidden = tree.join("nested/.hidden");
    let file = root.join("file");
    let keep = root.join("keep");
    let outside = lab.path().join("outside");
    fs::create_dir_all(hidden.parent().unwrap()).unwrap();
    fs::create_dir(wd.join("home")).unwrap();
    fs::write(&outside, b"untouched").unwrap();
    fs::write(&hidden, [1; 16384]).unwrap();
    fs::write(&file, [2; 8192]).unwrap();
    fs::write(&keep, b"survivor").unwrap();
    fs::hard_link(&keep, tree.join("link")).unwrap();
    symlink(&outside, tree.join("alias")).unwrap();
    let sentinel = snapshot(&outside);
    let survivor = snapshot(&keep);
    assert_eq!(survivor.2, 2);
    let lab_names = names(lab.path());
    // The grant never contains the account's home, and the home is never a
    // scan root. The lab may lie inside it (TMPDIR under the home).
    if let Some(home) = std::env::home_dir() {
        assert!(!home.starts_with(&wd), "{}", home.display());
    }

    run_confined(&wd, &parent, &outside, |s| {
        // Largest first: build, file, keep.
        s.key(b" ", "1 selected");
        s.key(b" ", "2 selected");
        s.key(b"g\r", "nested");
        s.key(b"\r", ".hidden");
        s.key(b" ", "3 selected");
        s.preview("6 entries");
        s.wait("Pause builds and file syncing first. A stop won't undo earlier deletions.");
        s.key(b"\x1b[C", "Cancel    [ Delete ]");
        s.resize(40, 10);
        s.wait("[ Cancel ]    Delete");
        s.wait("Pause builds and file syncing first.");
        s.wait("A stop won't undo earlier deletions.");
        s.wait("Sweep may skip changed folders or");
        s.wait("denied items and delete other entries.");
        s.resize(120, 24);
        s.wait("Pause builds and file syncing first. A stop won't undo earlier deletions.");
        s.sync();
        // Enter on the default choice cancels.
        s.key(b"\r", "? help");
        for p in [&tree, &hidden, &file, &keep] {
            assert!(fs::symlink_metadata(p).is_ok(), "{}", p.display());
        }
        s.preview("6 entries");
        s.key(b"\x1b[C", "Cancel    [ Delete ]");
        s.sync();
        s.key(b"\r", "6 confirmed removed");
        s.wait("Removal complete");
        s.wait("Measurements refreshed");
        s.key(b"\r", "Selected path");
        s.key(b"\r", "keep");
        s.key(b"V", "6 confirmed removed");
        s.key(b"1", "Selected path");
    });

    // Independent of Sweep's report: names, link counts and contents.
    assert_eq!(names(&root), ["keep"]);
    let after = snapshot(&keep);
    assert_eq!(
        (after.0, after.1, after.3.as_slice()),
        (survivor.0, survivor.1, &b"survivor"[..])
    );
    assert_eq!(after.2, 1);
    assert_eq!(snapshot(&outside), sentinel);
    assert_eq!(names(lab.path()), lab_names);

    denial_pty::run(&root, |test| run_confined(&wd, &parent, &outside, test));
    socket_pty::run(&root, |test| run_confined(&wd, &parent, &outside, test));
    cache_pty::run(&wd.join("home"), |test| {
        run_confined(&wd, &parent, &outside, test)
    });
    assert_eq!(snapshot(&keep), after);
    assert_eq!(snapshot(&outside), sentinel);
    assert_eq!(names(lab.path()), lab_names);
    println!(
        "Landlock ABI {abi}: the release binary removed the marked entries; \
         the survivor, the symlink target and the outside sentinel are unchanged"
    );
}

fn run_confined(wd: &Path, parent: &Path, outside: &Path, test: impl FnOnce(&mut Session)) {
    let sentinel = snapshot(outside);
    let p = Pty::open(120, 24);
    let before = tcgetattr(&p.slave).unwrap();
    let child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "launch",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
            "--quiet",
        ])
        .env_clear()
        .env("HOME", wd)
        .env("TMPDIR", wd)
        .env(CHILD, &p.path)
        .env(PARENT, parent)
        .current_dir(wd)
        .stdin(p.stdio())
        .stdout(p.stdio())
        .stderr(p.stdio())
        .spawn()
        .unwrap();
    let mut s = Session {
        p,
        child: Some(child),
        parser: vt100::Parser::new(24, 120, 0),
        parsed: 0,
    };
    s.p.wait_screen(120, 24, |screen| {
        screen.contains("? help") && screen.contains("build")
    });
    assert_ne!(modes(&before), modes(&tcgetattr(&s.p.slave).unwrap()));
    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| test(&mut s)));

    if let Err(payload) = run {
        drop(s);
        assert_eq!(snapshot(outside), sentinel);
        std::panic::resume_unwind(payload);
    }

    s.p.send(b"q");
    s.p.wait_for(LEAVE_ALT);
    let status = wait_exit(s.child.take().unwrap());
    s.p.drain();
    assert!(status.success(), "{status}");
    assert_restored(&s.p, &before);
    assert_eq!(snapshot(outside), sentinel);
}
