//! The real `sweep` binary on a pseudoterminal: the explorer starts, draws,
//! quits on keys and signals, and leaves the terminal exactly as it found
//! it. Output that is not a terminal never receives escape sequences.
//!
//! Fixtures are temporary directories; `HOME` points into one, so nothing
//! reads the developer's data. Waiting is bounded by channel timeouts on
//! the terminal output, not by sleeps.
#![cfg(target_os = "macos")]
#![allow(clippy::disallowed_methods)] // builds its own fixtures

use crossbeam_channel::{Receiver, RecvTimeoutError, bounded, unbounded};
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use rustix::termios::{Termios, Winsize, tcgetattr, tcsetwinsize};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(20);

/// Terminal modes that must survive a session unchanged.
fn modes(t: &Termios) -> String {
    format!(
        "{:?} {:?} {:?} {:?}",
        t.input_modes, t.output_modes, t.control_modes, t.local_modes
    )
}

struct Pty {
    master: File,
    slave: OwnedFd,
    rx: Receiver<Vec<u8>>,
    seen: Vec<u8>,
}

impl Pty {
    fn open(cols: u16, rows: u16) -> Pty {
        let m = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
        grantpt(&m).unwrap();
        unlockpt(&m).unwrap();
        let name = ptsname(&m, Vec::new()).unwrap();
        let slave: OwnedFd = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(Path::new(name.to_str().unwrap()))
            .unwrap()
            .into();
        tcsetwinsize(
            &slave,
            Winsize {
                ws_row: rows,
                ws_col: cols,
                ws_xpixel: 0,
                ws_ypixel: 0,
            },
        )
        .unwrap();
        let master = File::from(m);
        let mut reader = master.try_clone().unwrap();
        let (tx, rx) = unbounded();
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if tx.send(buf[..n].to_vec()).is_err() {
                            break;
                        }
                    }
                }
            }
        });
        Pty {
            master,
            slave,
            rx,
            seen: Vec::new(),
        }
    }

    fn stdio(&self) -> Stdio {
        Stdio::from(self.slave.try_clone().unwrap())
    }

    /// Collects output until `needle` appeared (anywhere so far).
    fn wait_for(&mut self, needle: &[u8]) {
        let deadline = Instant::now() + WAIT;
        while !contains(&self.seen, needle) {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.rx.recv_timeout(left) {
                Ok(chunk) => self.seen.extend(chunk),
                Err(RecvTimeoutError::Timeout) | Err(RecvTimeoutError::Disconnected) => panic!(
                    "{:?} did not appear; output so far:\n{}",
                    String::from_utf8_lossy(needle),
                    String::from_utf8_lossy(&self.seen)
                ),
            }
        }
    }

    /// Collects whatever arrives until the reader goes quiet for a moment
    /// after the child exited (the slave stays open here).
    fn drain(&mut self) {
        while let Ok(chunk) = self.rx.recv_timeout(Duration::from_millis(200)) {
            self.seen.extend(chunk);
        }
    }

    fn send(&mut self, bytes: &[u8]) {
        self.master.write_all(bytes).unwrap();
        self.master.flush().unwrap();
    }
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

fn wait_exit(mut child: Child) -> ExitStatus {
    let (tx, rx) = bounded(1);
    let pid = child.id();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait());
    });
    match rx.recv_timeout(WAIT) {
        Ok(status) => status.unwrap(),
        Err(_) => {
            let _ = Command::new("kill")
                .args(["-KILL", &pid.to_string()])
                .status();
            panic!("sweep did not exit");
        }
    }
}

/// A home directory with a cache and a project.
fn home() -> (tempfile::TempDir, PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let h = std::fs::canonicalize(d.path()).unwrap();
    std::fs::create_dir_all(h.join("Library/Caches/app")).unwrap();
    std::fs::write(h.join("Library/Caches/app/blob"), vec![7u8; 64 * 1024]).unwrap();
    std::fs::create_dir_all(h.join("proj/src")).unwrap();
    std::fs::write(h.join("proj/src/main.rs"), b"fn main() {}\n").unwrap();
    std::fs::write(h.join("proj/big.bin"), vec![1u8; 256 * 1024]).unwrap();
    (d, h)
}

fn sweep(home: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_sweep"));
    c.env_clear()
        .env("HOME", home)
        .env("PATH", "/usr/bin:/bin")
        .env("TERM", "xterm-256color")
        .current_dir(home);
    c
}

const ENTER_ALT: &[u8] = b"\x1b[?1049h";
const LEAVE_ALT: &[u8] = b"\x1b[?1049l";
const SHOW_CURSOR: &[u8] = b"\x1b[?25h";
const PASTE_OFF: &[u8] = b"\x1b[?2004l";

fn assert_restored(pty: &Pty, before: &Termios) {
    for (what, seq) in [
        ("leave the alternate screen", LEAVE_ALT),
        ("show the cursor", SHOW_CURSOR),
        ("disable bracketed paste", PASTE_OFF),
    ] {
        assert!(contains(&pty.seen, seq), "did not {what}");
    }
    let after = tcgetattr(&pty.slave).unwrap();
    assert_eq!(modes(&after), modes(before), "terminal modes changed");
}

#[test]
fn explore_draws_and_q_restores_the_terminal() {
    let (_d, h) = home();
    let mut pty = Pty::open(100, 30);
    let before = tcgetattr(&pty.slave).unwrap();
    let child = sweep(&h)
        .args(["explore", "proj"])
        .stdin(pty.stdio())
        .stdout(pty.stdio())
        .stderr(pty.stdio())
        .spawn()
        .unwrap();
    pty.wait_for(ENTER_ALT);
    pty.wait_for(b"big.bin");
    // Raw mode while running: no echo, no line buffering.
    let during = tcgetattr(&pty.slave).unwrap();
    assert_ne!(modes(&during), modes(&before), "raw mode while running");
    pty.send(b"j");
    pty.send(b"q");
    let status = wait_exit(child);
    pty.drain();
    assert_eq!(status.code(), Some(0));
    assert_restored(&pty, &before);
}

#[test]
fn ctrl_c_and_quit_leave_a_sane_terminal() {
    let (_d, h) = home();
    let mut pty = Pty::open(80, 24);
    let before = tcgetattr(&pty.slave).unwrap();
    let child = sweep(&h)
        .args(["explore", "--workers", "1", "proj", "Library"])
        .stdin(pty.stdio())
        .stdout(pty.stdio())
        .stderr(pty.stdio())
        .spawn()
        .unwrap();
    pty.wait_for(ENTER_ALT);
    // The first frame (text of later frames arrives as diffs, split by
    // cursor moves, so only whole first-frame text is matched).
    pty.wait_for(b" sweep ");
    // Ctrl+C arrives as a key (raw mode): cancels a running scan or quits.
    pty.send(b"\x03");
    pty.send(b"q");
    let status = wait_exit(child);
    pty.drain();
    assert!(matches!(status.code(), Some(0) | Some(130)), "{status:?}");
    assert_restored(&pty, &before);
}

#[test]
fn sigterm_restores_the_terminal_and_exits_130() {
    let (_d, h) = home();
    let mut pty = Pty::open(100, 30);
    let before = tcgetattr(&pty.slave).unwrap();
    let child = sweep(&h)
        .args(["explore", "proj"])
        .stdin(pty.stdio())
        .stdout(pty.stdio())
        .stderr(pty.stdio())
        .spawn()
        .unwrap();
    pty.wait_for(b"big.bin");
    Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .unwrap();
    let status = wait_exit(child);
    pty.drain();
    assert_eq!(status.code(), Some(130));
    assert_restored(&pty, &before);
}

/// Ignored by default: bare `sweep` scans the default targets, and some of
/// them are system locations (`/Library/Caches`, `/opt/homebrew`, ...) that
/// a fake `HOME` cannot redirect. Metadata only; it quits after the first
/// frame. Run with `cargo test --test tui_pty -- --ignored`.
#[test]
#[ignore = "reads system default targets (metadata only)"]
fn bare_sweep_on_a_terminal_opens_the_explorer() {
    let (_d, h) = home();
    let mut pty = Pty::open(120, 40);
    let before = tcgetattr(&pty.slave).unwrap();
    let child = sweep(&h)
        .stdin(pty.stdio())
        .stdout(pty.stdio())
        .stderr(pty.stdio())
        .spawn()
        .unwrap();
    pty.wait_for(ENTER_ALT);
    pty.wait_for(b" sweep ");
    pty.send(b"q");
    let status = wait_exit(child);
    pty.drain();
    assert_eq!(status.code(), Some(0));
    assert_restored(&pty, &before);

    // With standard output redirected, the same command prints the report.
    let out = sweep(&h)
        .stdin(pty.stdio())
        .stderr(Stdio::piped())
        .stdout(Stdio::piped())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("macOS caches"), "{text}");
    assert!(
        !out.stdout.contains(&0x1b),
        "escape bytes in the piped report"
    );
}

/// Standard output that is not a terminal gets the plain report or a
/// diagnostic (`explore`), never control sequences, even with a terminal on
/// stdin and stderr.
#[test]
fn piped_output_never_gets_escape_sequences() {
    let (_d, h) = home();
    let pty = Pty::open(100, 30);
    for args in [
        &["scan", "proj"][..],
        &["files", "proj"],
        &["scan", "--json", "proj"],
    ] {
        let out = sweep(&h)
            .args(args)
            .stdin(pty.stdio())
            .stderr(Stdio::piped())
            .stdout(Stdio::piped())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{args:?}");
        assert!(!out.stdout.is_empty());
        assert!(!out.stdout.contains(&0x1b), "{args:?}: escape bytes");
    }

    let out = sweep(&h)
        .args(["explore", "proj"])
        .stdin(pty.stdio())
        .stderr(Stdio::piped())
        .stdout(Stdio::piped())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("interactive terminal"));
}
