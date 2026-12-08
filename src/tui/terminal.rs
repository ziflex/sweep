//! Terminal ownership and restoration (docs/architecture.md, *Terminal
//! ownership*).
//!
//! One [`Session`] exists while the explorer owns the terminal. It records
//! which terminal modes were changed (raw mode, alternate screen, hidden
//! cursor, bracketed paste) and owns a duplicate of the descriptor of the
//! terminal the explorer draws on. [`Session::restore`] undoes exactly the
//! recorded changes, writing the undo sequences to that descriptor: it never
//! writes to a redirected standard error, never takes the standard-stream
//! locks and is idempotent (the record is swapped out atomically, so normal
//! and emergency restoration never both emit a sequence).
//!
//! Who restores:
//! * [`TerminalGuard`] (RAII) on every return, error and unwinding path of
//!   the terminal-owning thread, including a partially completed
//!   [`TerminalGuard::enter`];
//! * the panic hook, *only* for a panic on the terminal-owning thread (so
//!   the panic message lands on the normal screen);
//! * [`TuiSlot::emergency_restore`], called by the binary before a forced
//!   exit on a second termination signal.
//!
//! A panic on any other thread while the session is active is a recoverable
//! background failure (the scanner and the query worker catch theirs): the
//! hook does not touch the terminal and does not print into the interface;
//! it records the message, and the caller reports it once the terminal is
//! restored ([`Session::take_diagnostics`]).
//!
//! Not recoverable: SIGKILL and SIGSTOP (the terminal stays in raw mode on
//! the alternate screen; `reset` or `stty sane` fixes it).

use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::cursor::{Hide, MoveTo};
use ratatui::crossterm::event::EnableBracketedPaste;
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    Clear, ClearType, EnterAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::OwnedFd;
use std::panic::PanicHookInfo;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::thread::ThreadId;

type Hook = Box<dyn Fn(&PanicHookInfo<'_>) + Sync + Send + 'static>;

/// Terminal changes a session may have made (bits of [`Session::applied`]).
const RAW: u8 = 1;
const ALT: u8 = 2;
const HIDDEN: u8 = 4;
const PASTE: u8 = 8;

/// Undo sequences (the inverse of crossterm's `EnableBracketedPaste`,
/// `Hide` and `EnterAlternateScreen`).
pub const PASTE_OFF: &[u8] = b"\x1b[?2004l";
pub const SHOW_CURSOR: &[u8] = b"\x1b[?25h";
pub const LEAVE_ALT: &[u8] = b"\x1b[?1049l";

/// Background panic messages kept per session, and their length limit.
const MAX_DIAGNOSTICS: usize = 16;
const MAX_DIAGNOSTIC_LEN: usize = 2048;

/// The terminal state of one explorer session, shared by the guard, the
/// panic hook and the emergency path.
#[derive(Debug)]
pub struct Session {
    owner: ThreadId,
    applied: AtomicU8,
    /// Registered and not yet torn down (the hook acts only while set).
    active: AtomicBool,
    /// Duplicate of the terminal's descriptor; owned by the session and
    /// closed with it. Written with `&File` (no user-space lock).
    tty: File,
    /// Whether raw mode is changed through crossterm (false only in tests
    /// that exercise the escape sequences without touching termios).
    manage_raw: bool,
    diagnostics: Mutex<Vec<String>>,
    dropped: AtomicUsize,
}

impl Session {
    /// A session for the terminal behind `tty`, owned by the calling thread.
    pub fn new(tty: OwnedFd) -> Session {
        Session {
            owner: std::thread::current().id(),
            applied: AtomicU8::new(0),
            active: AtomicBool::new(false),
            tty: File::from(tty),
            manage_raw: true,
            diagnostics: Mutex::new(Vec::new()),
            dropped: AtomicUsize::new(0),
        }
    }

    /// A session that never changes raw mode (unit tests of the sequences).
    #[doc(hidden)]
    pub fn without_raw_mode(tty: OwnedFd) -> Session {
        Session {
            manage_raw: false,
            ..Session::new(tty)
        }
    }

    /// Records that `bit` is about to be changed. Recorded before the
    /// change is attempted: undoing a change that did not happen is
    /// harmless, missing one that half happened is not.
    fn mark(&self, bit: u8) {
        self.applied.fetch_or(bit, Ordering::SeqCst);
    }

    #[doc(hidden)]
    pub fn mark_for_test(&self, alt: bool, hidden: bool, paste: bool) {
        for (on, bit) in [(alt, ALT), (hidden, HIDDEN), (paste, PASTE)] {
            if on {
                self.mark(bit);
            }
        }
    }

    /// Whether any terminal change is still recorded.
    pub fn changed(&self) -> bool {
        self.applied.load(Ordering::SeqCst) != 0
    }

    /// Undoes every recorded change, once: concurrent and repeated calls
    /// find nothing left to do. Best effort; errors are ignored because
    /// there is nowhere sensible to report them.
    pub fn restore(&self) {
        let bits = self.applied.swap(0, Ordering::SeqCst);
        let mut out = &self.tty;
        let mut seq: Vec<u8> = Vec::with_capacity(24);
        if bits & PASTE != 0 {
            seq.extend_from_slice(PASTE_OFF);
        }
        if bits & HIDDEN != 0 {
            seq.extend_from_slice(SHOW_CURSOR);
        }
        if bits & ALT != 0 {
            seq.extend_from_slice(LEAVE_ALT);
        }
        if !seq.is_empty() {
            let _ = out.write_all(&seq);
            let _ = out.flush();
        }
        if bits & RAW != 0 && self.manage_raw {
            let _ = disable_raw_mode();
        }
    }

    fn record(&self, info: &PanicHookInfo<'_>) {
        let t = std::thread::current();
        let name = t.name().unwrap_or("<unnamed>");
        let payload = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "Box<dyn Any>".into());
        let at = info
            .location()
            .map(|l| format!(" at {}:{}", l.file(), l.line()))
            .unwrap_or_default();
        let mut msg = format!("thread '{name}' panicked{at}: {payload}");
        if msg.len() > MAX_DIAGNOSTIC_LEN {
            let mut cut = MAX_DIAGNOSTIC_LEN;
            while !msg.is_char_boundary(cut) {
                cut -= 1;
            }
            msg.truncate(cut);
            msg.push('…');
        }
        let mut d = self.diagnostics.lock().unwrap_or_else(|e| e.into_inner());
        if d.len() < MAX_DIAGNOSTICS {
            d.push(msg);
        } else {
            self.dropped.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// Background panic messages recorded while the session was active
    /// (plus a line counting those that did not fit).
    pub fn take_diagnostics(&self) -> Vec<String> {
        let mut d =
            std::mem::take(&mut *self.diagnostics.lock().unwrap_or_else(|e| e.into_inner()));
        let n = self.dropped.swap(0, Ordering::SeqCst);
        if n > 0 {
            d.push(format!("{n} more background panic(s) not recorded"));
        }
        d
    }
}

/// Where the binary finds the active session for emergency restoration.
/// Holds at most one session; the lock is held only to clone or replace the
/// `Arc`, never across I/O.
#[derive(Debug, Default)]
pub struct TuiSlot {
    current: Mutex<Option<Arc<Session>>>,
}

impl TuiSlot {
    pub fn new() -> Arc<TuiSlot> {
        Arc::new(TuiSlot::default())
    }

    fn set(&self, s: Option<Arc<Session>>) {
        *self.current.lock().unwrap_or_else(|e| e.into_inner()) = s;
    }

    /// The active session, if any.
    pub fn current(&self) -> Option<Arc<Session>> {
        self.current
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Restores the active session's terminal (if any) before a forced
    /// exit. Safe to call repeatedly and from any ordinary thread (the
    /// binary's signal handler runs on its own thread, not in signal
    /// context).
    pub fn emergency_restore(&self) {
        if let Some(s) = self.current() {
            s.restore();
        }
    }
}

/// Owns the ratatui terminal while the explorer runs.
pub struct TerminalGuard<'a> {
    pub terminal: Terminal<CrosstermBackend<&'a mut dyn Write>>,
    session: Arc<Session>,
    slot: Arc<TuiSlot>,
    hook: Option<Arc<Hook>>,
}

impl std::fmt::Debug for TerminalGuard<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TerminalGuard")
            .field("session", &self.session)
            .finish_non_exhaustive()
    }
}

impl<'a> TerminalGuard<'a> {
    /// Prepares the terminal: `out` is what the explorer draws through and
    /// `session` holds the descriptor of the same terminal. If a step
    /// fails, the steps already taken are undone before the error is
    /// returned.
    pub fn enter(
        out: &'a mut dyn Write,
        session: Arc<Session>,
        slot: Arc<TuiSlot>,
    ) -> io::Result<TerminalGuard<'a>> {
        let terminal = Terminal::new(CrosstermBackend::new(out))?;
        let mut g = TerminalGuard {
            terminal,
            session,
            slot,
            hook: None,
        };
        g.session.active.store(true, Ordering::SeqCst);
        g.slot.set(Some(g.session.clone()));
        g.install_hook();
        if g.session.manage_raw {
            enable_raw_mode()?;
            g.session.mark(RAW);
        }
        g.session.mark(ALT);
        execute!(g.terminal.backend_mut(), EnterAlternateScreen)?;
        g.session.mark(HIDDEN);
        execute!(g.terminal.backend_mut(), Hide)?;
        g.session.mark(PASTE);
        execute!(g.terminal.backend_mut(), EnableBracketedPaste)?;
        // Not `Terminal::clear`: it asks the terminal for the cursor
        // position (DSR) and fails after a timeout where nobody answers.
        execute!(
            g.terminal.backend_mut(),
            Clear(ClearType::All),
            MoveTo(0, 0)
        )?;
        Ok(g)
    }

    pub fn session(&self) -> &Arc<Session> {
        &self.session
    }

    fn install_hook(&mut self) {
        let prev: Arc<Hook> = Arc::new(std::panic::take_hook());
        let chained = prev.clone();
        let session: Weak<Session> = Arc::downgrade(&self.session);
        std::panic::set_hook(Box::new(move |info| {
            match session.upgrade() {
                Some(s) if s.active.load(Ordering::SeqCst) => {
                    if std::thread::current().id() == s.owner {
                        // Fatal for the explorer: restore first so the
                        // message below is readable.
                        s.restore();
                        chained(info);
                    } else {
                        // A background thread: recoverable by contract
                        // (or surfaced through its channel). The terminal
                        // stays as it is; the message is reported after
                        // restoration.
                        s.record(info);
                    }
                }
                _ => chained(info),
            }
        }));
        self.hook = Some(prev);
    }
}

impl Drop for TerminalGuard<'_> {
    fn drop(&mut self) {
        // Pending frame bytes first, so nothing is drawn after restoration.
        let _ = self.terminal.backend_mut().flush();
        self.session.restore();
        self.session.active.store(false, Ordering::SeqCst);
        self.slot.set(None);
        // Hooks cannot be changed while panicking; the chained hook is
        // harmless once `active` is false.
        if !std::thread::panicking()
            && let Some(prev) = self.hook.take()
        {
            let ours = std::panic::take_hook();
            drop(ours); // releases the clone of `prev` it captured
            match Arc::try_unwrap(prev) {
                Ok(h) => std::panic::set_hook(h),
                Err(shared) => std::panic::set_hook(Box::new(move |i| shared(i))),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emergency_restore_without_a_session_does_nothing() {
        let slot = TuiSlot::new();
        slot.emergency_restore();
        assert!(slot.current().is_none());
    }
}
