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
use std::os::unix::net::UnixDatagram;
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
    KeyboardReport,
    KeyboardTimeout,
}

impl Mode {
    fn keyboard(self) -> bool {
        matches!(self, Self::KeyboardReport | Self::KeyboardTimeout)
    }
}

fn session_child(mode: Mode) -> i32 {
    use crate::tui::terminal::Signal;
    let fs = Arc::new(MemFs::new());
    fs.file("/r/first.bin", 4096, 4096)
        .file("/r/keep.bin", 10, 10);
    let slot = match mode {
        Mode::KeyboardReport => TuiSlot::new(),
        Mode::Report => TuiSlot::with_sweep_wait(WAIT),
        Mode::Timeout | Mode::KeyboardTimeout => TuiSlot::with_sweep_wait(Duration::ZERO),
        Mode::Force => TuiSlot::with_sweep_wait(Duration::from_secs(3600)),
    };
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
    // Keyboard cases notify the parent off-terminal only after apply
    // enters the gate. A progress frame can precede the call itself.
    let gate = std::thread::spawn(move || {
        entered.recv_timeout(WAIT).unwrap();
        if mode.keyboard() {
            UnixDatagram::unbound()
                .unwrap()
                .send_to(b"1", std::env::var_os("SWEEP_PTY_ENTERED").unwrap())
                .unwrap();
        } else {
            assert_eq!(s.on_signal(false), Signal::Continue);
            signal.cancel();
        }
        // The UI must restore even while the simulated syscall cannot finish.
        assert!(tty.await_for(Await::Claimed, WAIT));
        match mode {
            Mode::Report | Mode::KeyboardReport => held.send(()).unwrap(),
            Mode::Timeout | Mode::KeyboardTimeout => {}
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
        session.clone(),
        slot.clone(),
        &signals,
    );
    if let Mode::Force = mode {
        // The handler took the summary; it exits the process.
        assert!(outcome.sweep_summary.is_none());
        gate.join().unwrap();
        unreachable!("the forced exit ends the process");
    }
    gate.join().unwrap();
    let code = outcome.result.unwrap();
    assert_eq!(code, crate::tui::EXIT_INTERRUPTED);
    assert_eq!(session.phase(), crate::tui::terminal::Phase::Restored);
    eprintln!("{}", outcome.sweep_summary.unwrap());
    slot.sweep_delivered();
    // Only now does the simulated call return (after the report, if any).
    let _ = release.send(());
    code
}

/// Confirms a Sweep of one file in a child and returns what it wrote.
fn run_child(test: &str, mode: Mode, marker: &[u8]) -> (Pty, Termios, ExitStatus) {
    if let Ok(m) = std::env::var("SWEEP_PTY_CHILD") {
        assert_eq!(m, test);
        let code = session_child(mode);
        std::process::exit(if mode.keyboard() { code } else { 0 });
    }
    let mut pty = Pty::open(100, 22);
    let before = tcgetattr(&pty.slave).unwrap();
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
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
        .stderr(pty.stdio());
    let ready = mode.keyboard().then(|| {
        let dir = tempfile::tempdir_in("/private/tmp").unwrap();
        let path = dir.path().join("entered");
        let socket = UnixDatagram::bind(&path).unwrap();
        socket.set_read_timeout(Some(WAIT)).unwrap();
        command.env("SWEEP_PTY_ENTERED", path);
        (dir, socket)
    });
    let child = command.spawn().unwrap();
    pty.wait_for(b"first.bin");
    pty.send(b" W");
    // Ratatui writes cell diffs. Check the entire action row on the
    // reconstructed screen, including focus, across successive frames.
    let mut parser = vt100::Parser::new(22, 100, 0);
    parser.process(&pty.seen);
    let mut wait = |pty: &mut Pty, buttons: &str, position: &str| {
        let deadline = Instant::now() + WAIT;
        loop {
            let screen = parser.screen().contents();
            if screen
                .lines()
                .nth(20)
                .is_some_and(|row| row.trim() == buttons)
                && screen.contains(position)
            {
                break;
            }
            let data = pty
                .rx
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap_or_else(|_| panic!("missing {buttons} {position} in {screen}"));
            parser.process(&data);
            pty.seen.extend(data);
        }
    };
    wait(&mut pty, "[ Cancel ]    Delete", "scroll · 1 /");
    pty.send(b"j");
    wait(&mut pty, "[ Cancel ]    Delete", "scroll · 2 /");
    pty.send(b"\x1b[C");
    wait(&mut pty, "Cancel    [ Delete ]", "scroll · 2 /");
    pty.send(b"k");
    wait(&mut pty, "Cancel    [ Delete ]", "scroll · 1 /");
    pty.send(b"\r");
    if let Some((_dir, socket)) = ready {
        assert_eq!(socket.recv(&mut [0]).unwrap(), 1);
        // Wait for the active footer before testing its diff. Ratatui
        // skips the unchanged 't' in "requested" on the next frame.
        pty.wait_for(b"Ctrl+C");
        pty.seen.clear();
        pty.send(b"\x03");
        pty.wait_for(b"Ctrl+C quits");
        assert!(!contains(&pty.seen, LEAVE_ALT));
        pty.send(b"\x03");
    }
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
    assert_eq!(
        pty.seen
            .windows(marker.len())
            .filter(|w| *w == marker)
            .count(),
        1
    );
    (pty, before, status)
}

#[test]
fn keyboard_ctrl_c_restores_then_reports() {
    let (pty, _, status) = run_child(
        "keyboard_ctrl_c_restores_then_reports",
        Mode::KeyboardReport,
        b"1 confirmed removed",
    );
    assert_eq!(status.code(), Some(crate::tui::EXIT_INTERRUPTED));
    assert!(!contains(&pty.seen, b"Outcome unknown"));
}

#[test]
fn keyboard_ctrl_c_restores_then_reports_unknown() {
    let (pty, _, status) = run_child(
        "keyboard_ctrl_c_restores_then_reports_unknown",
        Mode::KeyboardTimeout,
        b"Outcome unknown",
    );
    assert_eq!(status.code(), Some(crate::tui::EXIT_INTERRUPTED));
    assert!(contains(&pty.seen, b"Deletion may have occurred"));
    assert!(!contains(&pty.seen, b"confirmed removed"));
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
