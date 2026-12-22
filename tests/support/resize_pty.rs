//! A terminal resize reaches the deletion prompt as a real SIGWINCH, through
//! the session's own registration. Removal is simulated in a child.
#![allow(clippy::disallowed_methods)] // pseudoterminal fixture
use super::{Behavior, Fake, config, env};
use crate::{
    scanner::{CancelToken, Engine},
    testkit::MemFs,
    tui::{
        Runtime, Session, TuiSlot,
        terminal::{LEAVE_ALT, PASTE_OFF, SHOW_CURSOR},
    },
};
use crossbeam_channel::{Receiver, RecvTimeoutError, bounded, unbounded};
use rustix::io::ioctl_fionread;
use rustix::process::{Pid, Signal, WaitOptions, kill_process, setsid, waitpid};
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use rustix::termios::{Termios, Winsize, tcgetattr, tcsetwinsize};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::{Duration, Instant};

include!("pty.rs");

const TEST: &str = "a_resize_undone_before_enter_is_read_resets_the_choice";
const COLS: u16 = 100;
const ROWS: u16 = 22;

/// The explorer under test. It is killed if an assertion fails, because it
/// inherits the PTY master and would never see the terminal close.
struct Explorer(Option<Child>);

impl Explorer {
    fn spawn(pty: &Pty) -> Explorer {
        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                &format!("tui::sweep::tests::resize_pty::{TEST}"),
                "--nocapture",
                "--test-threads=1",
            ])
            .env_clear()
            .env("SWEEP_PTY_CHILD", TEST)
            .env("TERM", "xterm-256color")
            .stdin(pty.stdio())
            .stdout(pty.stdio())
            .stderr(pty.stdio())
            .spawn()
            .unwrap();
        Explorer(Some(child))
    }

    fn signal(&self, signal: Signal) {
        kill_process(self.pid(), signal).unwrap();
    }

    /// Returns once every thread has stopped.
    fn stop(&self) {
        self.signal(Signal::STOP);
        let (_, status) = waitpid(Some(self.pid()), WaitOptions::UNTRACED)
            .unwrap()
            .unwrap();
        assert!(status.stopped(), "{status:?}");
    }

    fn wait(mut self) -> ExitStatus {
        wait_exit(self.0.take().unwrap())
    }

    fn pid(&self) -> Pid {
        Pid::from_child(self.0.as_ref().unwrap())
    }
}

impl Drop for Explorer {
    fn drop(&mut self) {
        if let Some(child) = &mut self.0 {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// The real session over a simulated backend. Prints how often it was asked
/// to remove something once the terminal is restored.
fn session_child() -> i32 {
    // Crossterm asks /dev/tty for the size before trying stdout. Drop the
    // runner's controlling terminal so it measures our PTY instead.
    setsid().unwrap();

    let fs = Arc::new(MemFs::new());
    fs.file("/r/first.bin", 4096, 4096)
        .file("/r/keep.bin", 10, 10);
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let slot = TuiSlot::new();
    let signals = CancelToken::new();
    let _listener = crate::cli::install_signals(signals.clone(), slot.clone()).unwrap();
    let session = Arc::new(Session::new(
        std::io::stdout().as_fd().try_clone_to_owned().unwrap(),
    ));

    let outcome = crate::tui::run_with_runtime(
        || {
            let mut rt = Runtime::new(Engine::new(fs.clone(), 1), config(), env(), Instant::now())?;
            rt.fixture_sweep(crate::execute::Native::fixture(
                crate::execute::Protection::Darwin,
                move || {
                    Ok(Box::new(Fake {
                        fs: fs.clone(),
                        calls: counter.clone(),
                        behavior: Behavior::Remove,
                        gate: None,
                    }))
                },
            ));
            Ok(rt)
        },
        &mut std::io::BufWriter::new(std::io::stdout()),
        session,
        slot,
        &signals,
    );

    eprintln!("simulated calls: {}", calls.load(Ordering::SeqCst));
    outcome.result.unwrap()
}

fn button_row(screen: &str) -> &str {
    screen.lines().nth(usize::from(ROWS) - 2).unwrap_or("")
}

/// Waits for `focus`, then for one more frame: the explorer has then
/// recorded the first one, and a key sent now may act on it.
fn wait_focus(pty: &mut Pty, focus: &str) {
    pty.wait_screen(COLS, ROWS, |s| button_row(s).contains(focus));
    let start = pty.seen.len();
    pty.send(b"g");

    while !contains(&pty.seen[start..], b"\x1b[?25l") {
        pty.seen.extend(pty.rx.recv_timeout(WAIT).unwrap());
    }
}

/// Waits until a typed key can be read, so it is ready before the resize.
fn wait_key_queued(pty: &Pty) {
    let deadline = Instant::now() + WAIT;

    loop {
        // On Linux typed bytes reach the terminal's queue asynchronously;
        // polling it delivers the ones still on their way.
        #[cfg(target_os = "linux")]
        rustix::event::poll(
            &mut [rustix::event::PollFd::new(
                &pty.slave,
                rustix::event::PollFlags::IN,
            )],
            Some(&rustix::event::Timespec::default()),
        )
        .unwrap();

        if ioctl_fionread(&pty.slave).unwrap() != 0 {
            return;
        }

        assert!(Instant::now() < deadline, "the key was not queued");
        std::thread::yield_now();
    }
}

fn resize(pty: &Pty, explorer: &Explorer, cols: u16, rows: u16) {
    tcsetwinsize(
        &pty.slave,
        Winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        },
    )
    .unwrap();
    // The PTY is not the child's controlling terminal, so the kernel does
    // not signal it.
    explorer.signal(Signal::WINCH);
}

/// Enter waits in the terminal while the window shrinks and grows back.
/// The size is unchanged when the explorer reads the key, so only the
/// session's SIGWINCH flag can disarm Delete. Without a resize the same
/// key confirms.
#[test]
fn a_resize_undone_before_enter_is_read_resets_the_choice() {
    if std::env::var("SWEEP_PTY_CHILD").is_ok_and(|test| test == TEST) {
        std::process::exit(session_child());
    }

    for resized in [false, true] {
        let mut pty = Pty::open(COLS, ROWS);
        assert!(pty.path.is_absolute());
        let before = tcgetattr(&pty.slave).unwrap();
        let explorer = Explorer::spawn(&pty);
        pty.wait_for(b"first.bin");
        pty.send(b" W");
        wait_focus(&mut pty, "[ Cancel ]    Delete");
        pty.send(b"\x1b[C");
        wait_focus(&mut pty, "Cancel    [ Delete ]");

        explorer.stop();
        pty.send(b"\r");
        wait_key_queued(&pty);

        if resized {
            resize(&pty, &explorer, 39, 9);
            resize(&pty, &explorer, COLS, ROWS);
        }

        explorer.signal(Signal::CONT);

        // Either outcome ends the wait, so a wrong one fails at once.
        let cancelled = std::cell::Cell::new(false);
        pty.wait_screen(COLS, ROWS, |s| {
            cancelled.set(button_row(s).contains("[ Cancel ]    Delete"));
            cancelled.get() || s.contains("1 confirmed removed")
        });
        assert_eq!(cancelled.get(), resized, "resized: {resized}");

        explorer.signal(Signal::TERM);
        let calls = format!("simulated calls: {}", u8::from(!resized));
        pty.wait_for(calls.as_bytes());
        assert_eq!(explorer.wait().code(), Some(crate::tui::EXIT_INTERRUPTED));
        pty.drain();
        assert_restored(&pty, &before);
    }
}
