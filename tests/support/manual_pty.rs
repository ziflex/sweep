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

fn session_child() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/first.bin", 4096, 4096)
        .file("/r/keep.bin", 10, 10);
    let slot = TuiSlot::new();
    let signals = CancelToken::new();
    let session = Arc::new(Session::new(
        std::io::stdout().as_fd().try_clone_to_owned().unwrap(),
    ));
    let (tx, entered) = bounded(1);
    let (release, rx) = bounded(1);
    let signal = signals.clone();
    let tty = session.clone();
    let s = slot.clone();
    let gate = std::thread::spawn(move || {
        entered.recv_timeout(WAIT).unwrap();
        assert!(s.interrupt_sweep());
        signal.cancel();
        // The UI must restore even while the simulated syscall cannot finish.
        assert!(tty.await_for(Await::Claimed, WAIT));
        release.send(()).unwrap();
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
    gate.join().unwrap();
    assert_eq!(outcome.result.unwrap(), 130);
    eprintln!("{}", outcome.sweep_summary.unwrap());
}

#[test]
fn signal_during_sweep_restores_then_reports() {
    if std::env::var_os("SWEEP_PTY_CHILD").is_some() {
        session_child();
        return;
    }
    let mut pty = Pty::open(100, 22);
    let before = tcgetattr(&pty.slave).unwrap();
    let child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "tui::sweep::tests::pty::signal_during_sweep_restores_then_reports",
            "--nocapture",
            "--test-threads=1",
        ])
        .env_clear()
        .env("SWEEP_PTY_CHILD", "sweep")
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
    pty.wait_for(b"confirmed removed");
    assert!(wait_exit(child).success());
    pty.drain();
    assert_restored(&pty, &before);
    let pos = |word: &[u8]| {
        pty.seen
            .windows(word.len())
            .position(|x| x == word)
            .unwrap()
    };
    assert!(pos(LEAVE_ALT) < pos(b"1 confirmed removed"));
}
