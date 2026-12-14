//! Re-execute the library test binary so injected effects stay private.
#![allow(clippy::disallowed_methods)] // pseudoterminal fixture
use super::{Behavior, Fake, config, env};
use crate::{
    scanner::{CancelToken, Engine},
    testkit::MemFs,
    tui::{
        Runtime, Session, TuiSlot,
        terminal::{Await, LEAVE_ALT, PASTE_OFF, SHOW_CURSOR},
    },
};
use crossbeam_channel::{Receiver, RecvTimeoutError, bounded, unbounded};
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use rustix::termios::{Termios, Winsize, tcgetattr, tcsetwinsize};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, atomic::AtomicUsize};
use std::time::{Duration, Instant};

include!("pty.rs");

/// How the child's shutdown meets the held native call.
#[derive(Clone, Copy)]
enum Mode {
    /// The call returns during the wait: the real report is printed.
    Report,
    /// The wait expires first: the outcome is reported as unknown.
    Timeout,
    /// A further signal during shutdown forces exit at once.
    Force,
}

fn session_child(mode: Mode) {
    use crate::tui::terminal::Signal;
    let fs = Arc::new(MemFs::new());
    fs.file("/r/first.bin", 4096, 4096)
        .file("/r/keep.bin", 10, 10);
    let slot = TuiSlot::with_sweep_wait(match mode {
        Mode::Report => WAIT,
        Mode::Timeout => Duration::ZERO,
        Mode::Force => Duration::from_secs(3600),
    });
    let signals = CancelToken::new();
    let session = Arc::new(Session::new(
        std::io::stdout().as_fd().try_clone_to_owned().unwrap(),
    ));
    let (tx, entered) = bounded(1);
    let (release, rx) = bounded(1);
    let signal = signals.clone();
    let tty = session.clone();
    let s = slot.clone();
    let held = release.clone();
    // Acts as the binary's signal handler (`main.rs`).
    let gate = std::thread::spawn(move || {
        entered.recv_timeout(WAIT).unwrap();
        assert_eq!(s.on_signal(false), Signal::Continue);
        signal.cancel();
        // The UI must restore even while the simulated syscall cannot finish.
        assert!(tty.await_for(Await::Claimed, WAIT));
        match mode {
            Mode::Report => held.send(()).unwrap(),
            Mode::Timeout => {}
            Mode::Force => {
                let Signal::Exit(Some(summary)) = s.on_signal(true) else {
                    panic!("a repeated signal must force exit with the summary")
                };
                let mut err = std::io::stderr();
                writeln!(err, "{summary}").unwrap();
                err.flush().unwrap();
                std::process::exit(crate::tui::EXIT_INTERRUPTED);
            }
        }
    });
    let outcome = crate::tui::run_with_runtime(
        || {
            let mut rt = Runtime::new(Engine::new(fs.clone(), 1), config(), env(), Instant::now())?;
            rt.fixture_sweep(Arc::new(move || {
                Ok(Box::new(Fake {
                    fs: fs.clone(),
                    calls: Arc::new(AtomicUsize::new(0)),
                    behavior: Behavior::Remove,
                    gate: Some((tx.clone(), rx.clone())),
                }))
            }));
            Ok(rt)
        },
        &mut std::io::BufWriter::new(std::io::stdout()),
        session,
        slot,
        &signals,
    );
    if let Mode::Force = mode {
        // The handler took the summary; it exits the process.
        assert!(outcome.sweep_summary.is_none());
        gate.join().unwrap();
        unreachable!("the forced exit ends the process");
    }
    gate.join().unwrap();
    assert_eq!(outcome.result.unwrap(), 130);
    eprintln!("{}", outcome.sweep_summary.unwrap());
    // Only now does the simulated call return (after the report, if any).
    let _ = release.send(());
}

/// Confirms a Sweep of one file in a child and returns what it wrote.
fn run_child(test: &str, mode: Mode, marker: &[u8]) -> (Pty, Termios, ExitStatus) {
    if let Ok(m) = std::env::var("SWEEP_PTY_CHILD") {
        assert_eq!(m, test);
        session_child(mode);
        std::process::exit(0);
    }
    let mut pty = Pty::open(100, 22);
    let before = tcgetattr(&pty.slave).unwrap();
    let child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            &format!("tui::sweep::tests::pty::{test}"),
            "--nocapture",
            "--test-threads=1",
        ])
        .env_clear()
        .env("SWEEP_PTY_CHILD", test)
        .env("TERM", "xterm-256color")
        .env("SWEEP_PTY_PATH", &pty.path)
        .stdin(pty.stdio())
        .stdout(pty.stdio())
        .stderr(pty.stdio())
        .spawn()
        .unwrap();
    pty.wait_for(b"first.bin");
    pty.send(b" W");
    pty.wait_for(b"Delete permanently");
    // An inert scroll proves the prompt frame was committed. Ratatui
    // emits only changed cells, so the footer can be fragmented.
    pty.seen.clear();
    pty.send(b"G");
    pty.wait_for(b"\x1b[3;2H");
    pty.seen.clear();
    pty.send(b"\x1b[C");
    pty.wait_for(b"Delete permanently ]");
    // Synchronize with a further frame, not a partial focus write.
    pty.seen.clear();
    pty.send(b"g");
    pty.wait_for(b"\x1b[3;2H");
    pty.send(b"\r");
    pty.wait_for(marker);
    let status = wait_exit(child);
    pty.drain();
    assert_restored(&pty, &before);
    let pos = |word: &[u8]| {
        pty.seen
            .windows(word.len())
            .position(|x| x == word)
            .unwrap()
    };
    assert!(pos(LEAVE_ALT) < pos(marker));
    (pty, before, status)
}

#[test]
fn signal_during_sweep_restores_then_reports() {
    let (_, _, status) = run_child(
        "signal_during_sweep_restores_then_reports",
        Mode::Report,
        b"1 confirmed removed",
    );
    assert!(status.success());
}

#[test]
fn shutdown_timeout_restores_then_reports_unknown() {
    let (pty, _, status) = run_child(
        "shutdown_timeout_restores_then_reports_unknown",
        Mode::Timeout,
        b"Outcome unknown",
    );
    assert!(status.success());
    assert!(contains(&pty.seen, b"Deletion may have occurred"));
    assert!(!contains(&pty.seen, b"confirmed removed"));
}

#[test]
fn second_interrupt_forces_exit_after_restoration() {
    let (pty, _, status) = run_child(
        "second_interrupt_forces_exit_after_restoration",
        Mode::Force,
        b"Outcome unknown",
    );
    assert_eq!(status.code(), Some(crate::tui::EXIT_INTERRUPTED));
    assert!(contains(&pty.seen, b"Deletion may have occurred"));
}

#[cfg(target_arch = "aarch64")]
#[path = "release_pty.rs"]
mod release;
