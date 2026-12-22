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
use rustix::process::{Pid, Signal, kill_process, setsid};
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use rustix::termios::{Termios, Winsize, tcgetattr, tcsetwinsize};
use signal_hook::consts::{SIGUSR1, SIGWINCH};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use std::time::{Duration, Instant};

include!("pty.rs");

const TEST: &str = "a_resize_undone_before_enter_is_read_resets_the_choice";
const COLS: u16 = 100;
const ROWS: u16 = 22;
/// Shrinks the window and restores it, as columns and rows.
const RESIZES: [(u16, u16); 2] = [(39, 9), (COLS, ROWS)];
const CANCEL_FOCUSED: &str = "[ Cancel ]    Delete";
const DELETE_FOCUSED: &str = "Cancel    [ Delete ]";
/// Ratatui hides the cursor last on every draw.
const FRAME_END: &[u8] = b"\x1b[?25l";
/// A window title: visible to the parent, not on the screen. It ends as a
/// frame does, so the parent can still inspect the held one.
const HELD: &[u8] = b"\x1b]0;held\x07\x1b[?25l";

/// The explorer under test. It is killed if an assertion fails, because it
/// inherits the PTY master and would never see the terminal close.
struct Explorer(Option<Child>);

impl Explorer {
    fn spawn(pty: &Pty, resized: bool) -> Explorer {
        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                &format!("tui::sweep::tests::resize_pty::{TEST}"),
                "--nocapture",
                "--test-threads=1",
            ])
            .env_clear()
            .env("SWEEP_PTY_CHILD", TEST)
            .env("SWEEP_PTY_RESIZED", resized.to_string())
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

/// Terminal output that holds the event loop inside a frame until Enter has
/// been read but not handled. Signals raised here are handled on this same
/// thread, so always before the key. A signal sent to the process can be
/// handled on another thread, after the key.
struct Held<W> {
    out: W,
    screen: vt100::Parser,
    frame_ended: bool,
    /// Frames that showed Delete focused.
    focused: usize,
    release: Arc<AtomicBool>,
    resized: bool,
}

impl<W: Write> Held<W> {
    fn hold(&mut self) -> std::io::Result<()> {
        self.out.write_all(HELD)?;
        self.out.flush()?;
        let deadline = Instant::now() + WAIT;

        while !self.release.load(Ordering::SeqCst) {
            assert!(Instant::now() < deadline, "the frame was not released");
            std::thread::yield_now();
        }

        if self.resized {
            for (cols, rows) in RESIZES {
                tcsetwinsize(
                    std::io::stdout(),
                    Winsize {
                        ws_row: rows,
                        ws_col: cols,
                        ws_xpixel: 0,
                        ws_ypixel: 0,
                    },
                )?;
                // The PTY is not this process's controlling terminal, so the
                // kernel does not signal it.
                signal_hook::low_level::raise(SIGWINCH)?;
            }
        }

        Ok(())
    }
}

impl<W: Write> Write for Held<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.out.write(buf)?;
        self.screen.process(&buf[..n]);
        self.frame_ended = buf[..n].ends_with(FRAME_END);
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.out.flush()?;

        if std::mem::take(&mut self.frame_ended)
            && button_row(&self.screen.screen().contents()).contains(DELETE_FOCUSED)
        {
            self.focused += 1;

            // The explorer has recorded the first such frame by the second,
            // so it accepts a key read from now on.
            if self.focused == 2 {
                self.hold()?;
            }
        }

        Ok(())
    }
}

/// The real session over a simulated backend. Prints how often it was asked
/// to remove something once the terminal is restored.
fn session_child(resized: bool) -> i32 {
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
    let release = Arc::new(AtomicBool::new(false));
    signal_hook::flag::register(SIGUSR1, release.clone()).unwrap();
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
        &mut Held {
            out: std::io::BufWriter::new(std::io::stdout()),
            screen: vt100::Parser::new(ROWS, COLS, 0),
            frame_ended: false,
            focused: 0,
            release,
            resized,
        },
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

/// The first frame that shows Cancel focused after the resizes: what the
/// terminal shows, and what it would show had it kept every cell. Shrinking
/// drops the cells outside the window, and growing does not restore them.
fn screens_after_resize(seen: &[u8]) -> (String, String) {
    let end = |hay: &[u8], needle: &[u8]| {
        let start = hay.windows(needle.len()).position(|w| w == needle);
        start.map(|n| n + needle.len())
    };

    let mut shown = vt100::Parser::new(ROWS, COLS, 0);
    let mut whole = vt100::Parser::new(ROWS, COLS, 0);
    let (before, mut rest) = seen.split_at(end(seen, HELD).unwrap());
    shown.process(before);
    whole.process(before);

    for (cols, rows) in RESIZES {
        shown.screen_mut().set_size(rows, cols);
    }

    while let Some(n) = end(rest, FRAME_END) {
        shown.process(&rest[..n]);
        whole.process(&rest[..n]);
        rest = &rest[n..];
        let expected = whole.screen().contents();

        if button_row(&expected).contains(CANCEL_FOCUSED) {
            return (shown.screen().contents(), expected);
        }
    }

    panic!("no frame reset the choice");
}

/// Waits for the prompt, then for one more frame: the explorer has then
/// recorded the first one, and a key sent now may act on it.
fn wait_prompt(pty: &mut Pty) {
    pty.wait_screen(COLS, ROWS, |s| button_row(s).contains(CANCEL_FOCUSED));
    let start = pty.seen.len();
    pty.send(b"g");

    while !contains(&pty.seen[start..], FRAME_END) {
        pty.seen.extend(pty.rx.recv_timeout(WAIT).unwrap());
    }
}

/// Moves the focus to Delete and waits until the event loop is held.
fn hold_on_delete(pty: &mut Pty) {
    pty.send(b"\x1b[C");
    pty.wait_screen(COLS, ROWS, |s| button_row(s).contains(DELETE_FOCUSED));
    // Any key draws the frame to hold. If another event already did, this
    // key waits ahead of Enter and changes nothing by itself.
    pty.send(b"g");
    pty.wait_for(HELD);
}

/// Waits until the input thread has read every typed key. It hands them on
/// before it looks for a resize.
fn wait_keys_read(pty: &Pty) {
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

        if ioctl_fionread(&pty.slave).unwrap() == 0 {
            return;
        }

        assert!(Instant::now() < deadline, "typed keys were not read");
        std::thread::yield_now();
    }
}

/// Enter waits for the event loop while the window shrinks and grows back.
/// The size is unchanged when the explorer handles the key, so only the
/// session's SIGWINCH flag can disarm Delete. The prompt must be whole again
/// on the frame that shows it. Without a resize the same key confirms.
#[test]
fn a_resize_undone_before_enter_is_read_resets_the_choice() {
    if std::env::var("SWEEP_PTY_CHILD").is_ok_and(|test| test == TEST) {
        let resized = std::env::var("SWEEP_PTY_RESIZED").unwrap() == "true";
        std::process::exit(session_child(resized));
    }

    for resized in [false, true] {
        let mut pty = Pty::open(COLS, ROWS);
        assert!(pty.path.is_absolute());
        let before = tcgetattr(&pty.slave).unwrap();
        let explorer = Explorer::spawn(&pty, resized);
        pty.wait_for(b"first.bin");
        pty.send(b" W");
        wait_prompt(&mut pty);
        hold_on_delete(&mut pty);

        pty.send(b"\r");
        wait_keys_read(&pty);
        explorer.signal(Signal::USR1);

        // Either outcome ends the wait, so a wrong one fails at once.
        let cancelled = std::cell::Cell::new(false);
        pty.wait_screen(COLS, ROWS, |s| {
            cancelled.set(button_row(s).contains(CANCEL_FOCUSED));
            cancelled.get() || s.contains("1 confirmed removed")
        });
        assert_eq!(cancelled.get(), resized, "resized: {resized}");

        if resized {
            let (shown, whole) = screens_after_resize(&pty.seen);
            assert!(whole.contains("first.bin"), "{whole}");
            assert_eq!(shown, whole, "the prompt was not redrawn");
        }

        explorer.signal(Signal::TERM);
        let calls = format!("simulated calls: {}", u8::from(!resized));
        pty.wait_for(calls.as_bytes());
        assert_eq!(explorer.wait().code(), Some(crate::tui::EXIT_INTERRUPTED));
        pty.drain();
        assert_restored(&pty, &before);
    }
}
