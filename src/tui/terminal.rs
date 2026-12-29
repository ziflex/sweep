//! Terminal ownership and restoration (docs/architecture.md, *Terminal
//! ownership*).
//!
//! One [`Session`] exists while the explorer owns the terminal. It records
//! changes to raw mode, the alternate screen, cursor visibility, bracketed
//! paste and the image overlay. [`Session::restore`] undoes exactly those
//! changes through a duplicate of the descriptor the explorer draws on.
//! It never writes to a redirected standard error or takes the standard-stream
//! locks.
//!
//! Restoration has an explicit lifecycle ([`Phase`]): `Active` (changes may
//! be pending) → `Restoring` (one caller *claimed* restoration and is
//! undoing them) → `Restored` or `Failed`. Claiming is not completion:
//! every other caller — including the emergency path before a forced exit —
//! waits for the claimant to finish, bounded by a deadline, and reports
//! [`Restoration::TimedOut`] rather than success if it does not. A claim
//! also closes the session: terminal operations of the owning thread
//! (mode changes in [`TerminalGuard::enter`], frames through
//! [`Session::output`]) are refused from then on, and
//! the claimant first waits (bounded) for one that is already in flight, so
//! nothing an initialization step or a frame writes can land after the undo
//! sequences. Restoration runs once; repeated calls report the outcome.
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
//! Best effort, not unconditional: waits for *other* threads are bounded
//! ([`RESTORE_WAIT`]), but the restoring thread's own write to the terminal
//! can block in the kernel (flow control, a stalled pseudoterminal). When a
//! terminal operation of the owner is still in flight at the deadline, the
//! undo sequences are not written (they would queue behind it); terminal
//! attributes are still restored (`TCSANOW` does not wait for output) and
//! the outcome is `Failed`. Not recoverable at all: SIGKILL and SIGSTOP (the
//! terminal stays in raw mode on the alternate screen; `reset` or
//! `stty sane` fixes it).

use crossbeam_channel::{Receiver, Sender, bounded};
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
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

type Hook = Box<dyn Fn(&PanicHookInfo<'_>) + Sync + Send + 'static>;

/// Terminal changes a session may have made (bits of `Life::pending`).
const RAW: u8 = 1;
const ALT: u8 = 2;
const HIDDEN: u8 = 4;
const PASTE: u8 = 8;
const BROOM: u8 = 16;
const SEQUENCES: u8 = ALT | HIDDEN | PASTE | BROOM;

/// Undo sequences (the inverse of crossterm's `EnableBracketedPaste`,
/// `Hide` and `EnterAlternateScreen`).
pub const PASTE_OFF: &[u8] = b"\x1b[?2004l";
pub const SHOW_CURSOR: &[u8] = b"\x1b[?25h";
pub const LEAVE_ALT: &[u8] = b"\x1b[?1049l";

/// How long a restoration call waits for another thread: for a claimant
/// that is still restoring, or for a terminal operation in flight.
pub const RESTORE_WAIT: Duration = Duration::from_secs(1);

/// Background panic messages kept per session, and their length limit.
const MAX_DIAGNOSTICS: usize = 16;
const MAX_DIAGNOSTIC_LEN: usize = 2048;

/// Where a session is in its restoration lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// The explorer owns the terminal; recorded changes are pending
    /// restoration.
    Active,
    /// Restoration was claimed and is in progress.
    Restoring,
    /// Every recorded change was undone.
    Restored,
    /// Restoration ran but could not complete (an operation failed, or a
    /// terminal operation was still in flight at the deadline). Not retried.
    Failed,
}

/// What a restoration call observed when it returned.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Restoration {
    /// The terminal was restored (by this call or an earlier one), or there
    /// was nothing to restore.
    Restored,
    /// Restoration finished without restoring everything.
    Failed,
    /// Another thread's restoration was still in progress at the deadline.
    TimedOut,
}

/// Lifecycle conditions tests wait for ([`Session::await_for`]).
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Await {
    /// Restoration was claimed (the phase left `Active`).
    Claimed,
    /// At least `n` callers wait for another thread's restoration.
    Waiters(u32),
    /// A terminal operation of the owner is in flight.
    InFlight,
}

/// Restoration state. Guarded by one mutex that is never held across I/O.
#[derive(Debug)]
struct Life {
    phase: Phase,
    /// Changes recorded and not yet undone.
    pending: u8,
    /// The thread performing a terminal operation right now.
    in_flight: Option<ThreadId>,
    /// Callers waiting for another thread's restoration.
    waiters: u32,
}

impl Await {
    fn holds(self, l: &Life) -> bool {
        match self {
            Await::Claimed => l.phase != Phase::Active,
            Await::Waiters(n) => l.waiters >= n,
            Await::InFlight => l.in_flight.is_some(),
        }
    }
}

/// The terminal state of one explorer session, shared by the guard, the
/// panic hook and the emergency path.
#[derive(Debug)]
pub struct Session {
    owner: ThreadId,
    life: Mutex<Life>,
    /// Signalled on every lifecycle change (claim, completion, end of a
    /// terminal operation, a new waiter).
    signal: Condvar,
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

/// Ends a terminal operation (also when it unwinds).
struct InFlight<'a>(&'a Session);

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        self.0.life().in_flight = None;
        self.0.signal.notify_all();
    }
}

impl Session {
    /// A session for the terminal behind `tty`, owned by the calling thread.
    pub fn new(tty: OwnedFd) -> Session {
        Session {
            owner: std::thread::current().id(),
            life: Mutex::new(Life {
                phase: Phase::Active,
                pending: 0,
                in_flight: None,
                waiters: 0,
            }),
            signal: Condvar::new(),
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

    fn life(&self) -> MutexGuard<'_, Life> {
        self.life.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Waits until `done` holds or `deadline` passes (`None`: no deadline).
    fn wait_until<'a>(
        &self,
        mut l: MutexGuard<'a, Life>,
        deadline: Option<Instant>,
        done: impl Fn(&Life) -> bool,
    ) -> MutexGuard<'a, Life> {
        while !done(&l) {
            l = match deadline {
                None => self.signal.wait(l).unwrap_or_else(|e| e.into_inner()),
                Some(d) => {
                    let left = d.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        break;
                    }
                    match self.signal.wait_timeout(l, left) {
                        Ok((g, _)) => g,
                        Err(e) => e.into_inner().0,
                    }
                }
            };
        }
        l
    }

    /// Runs a terminal operation that changes `bit` (0: output only, such as
    /// a frame). Refused once restoration was claimed, so nothing is applied
    /// after the undo sequences. The change is recorded before it is
    /// attempted: undoing a change that did not happen is harmless, missing
    /// one that half happened is not.
    fn change<T>(&self, bit: u8, op: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        {
            let mut l = self.life();
            if l.phase != Phase::Active {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "terminal restoration has started",
                ));
            }
            l.pending |= bit;
            l.in_flight = Some(std::thread::current().id());
        }
        self.signal.notify_all();
        let _done = InFlight(self);
        op()
    }

    /// [`Session::change`] for output that changes no mode (frames).
    pub fn output<T>(&self, op: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        self.change(0, op)
    }

    /// Called inside the owner's frame output. Kitty images survive text
    /// repaints, so remove ours before the next view or during restoration.
    pub(super) fn broom_overlay(&self, visible: bool) -> io::Result<()> {
        if visible {
            self.life().pending |= BROOM;
        } else if self.life().pending & BROOM != 0 {
            (&self.tty).write_all(super::inline_broom::remove_overlay().as_bytes())?;
            self.life().pending &= !BROOM;
        }

        Ok(())
    }

    #[doc(hidden)]
    pub fn mark_for_test(&self, alt: bool, hidden: bool, paste: bool) {
        let mut l = self.life();
        for (on, bit) in [(alt, ALT), (hidden, HIDDEN), (paste, PASTE)] {
            if on {
                l.pending |= bit;
            }
        }
    }

    /// Whether any terminal change is still recorded as pending.
    pub fn changed(&self) -> bool {
        self.life().pending != 0
    }

    /// Where the session is in its restoration lifecycle.
    pub fn phase(&self) -> Phase {
        self.life().phase
    }

    /// Waits up to `timeout` for a lifecycle condition (tests).
    #[doc(hidden)]
    pub fn await_for(&self, what: Await, timeout: Duration) -> bool {
        let deadline = Instant::now().checked_add(timeout);
        let l = self.wait_until(self.life(), deadline, |l| what.holds(l));
        what.holds(&l)
    }

    /// [`Session::restore_within`] with the standard [`RESTORE_WAIT`].
    pub fn restore(&self) -> Restoration {
        self.restore_within(RESTORE_WAIT)
    }

    /// Undoes every recorded change, once. The first caller claims
    /// restoration and performs it; concurrent callers wait for its outcome
    /// and later callers get it at once. Waits for other threads end after
    /// `wait`: a caller still waiting for another restorer then reports
    /// [`Restoration::TimedOut`], never success.
    pub fn restore_within(&self, wait: Duration) -> Restoration {
        let deadline = Instant::now().checked_add(wait);
        let me = std::thread::current().id();
        let mut l = self.life();
        match l.phase {
            Phase::Restored => return Restoration::Restored,
            Phase::Failed => return Restoration::Failed,
            Phase::Restoring => {
                l.waiters += 1;
                self.signal.notify_all();
                let mut l = self.wait_until(l, deadline, |l| l.phase != Phase::Restoring);
                l.waiters -= 1;
                let phase = l.phase;
                drop(l);
                return match phase {
                    Phase::Restored => Restoration::Restored,
                    Phase::Failed => Restoration::Failed,
                    Phase::Active | Phase::Restoring => {
                        self.note("terminal restoration by another thread did not finish in time");
                        Restoration::TimedOut
                    }
                };
            }
            Phase::Active => {}
        }
        // Claim: from here on no terminal operation starts.
        l.phase = Phase::Restoring;
        self.signal.notify_all();
        // An operation already in flight on another thread finishes first,
        // so its bytes cannot follow the undo sequences. The owner's own
        // operation (a panic inside it) is not waited for.
        let mut l = self.wait_until(l, deadline, |l| l.in_flight.is_none_or(|t| t == me));
        let stuck = l.in_flight.is_some_and(|t| t != me);
        let bits = std::mem::take(&mut l.pending);
        drop(l);

        let problem = self.undo(bits, stuck);
        let phase = if problem.is_none() {
            Phase::Restored
        } else {
            Phase::Failed
        };
        self.life().phase = phase;
        self.signal.notify_all();
        match problem {
            None => Restoration::Restored,
            Some(why) => {
                self.note(&format!(
                    "the terminal may not be fully restored ({why}); run `reset` if it misbehaves"
                ));
                Restoration::Failed
            }
        }
    }

    /// Undoes `bits`; the first problem, if any. With `stuck` (an operation
    /// still in flight) no sequence is written: it would queue behind it.
    fn undo(&self, bits: u8, stuck: bool) -> Option<String> {
        let mut problem = None;
        if bits & SEQUENCES != 0 {
            if stuck {
                problem = Some("a terminal operation did not finish in time".to_owned());
            } else {
                let mut seq: Vec<u8> = Vec::with_capacity(24);

                if bits & BROOM != 0 {
                    seq.extend_from_slice(super::inline_broom::remove_overlay().as_bytes());
                }

                if bits & PASTE != 0 {
                    seq.extend_from_slice(PASTE_OFF);
                }
                if bits & HIDDEN != 0 {
                    seq.extend_from_slice(SHOW_CURSOR);
                }
                if bits & ALT != 0 {
                    seq.extend_from_slice(LEAVE_ALT);
                }
                let mut out = &self.tty;
                if let Err(e) = out.write_all(&seq).and_then(|()| out.flush()) {
                    problem = Some(format!("writing the restore sequences failed: {e}"));
                }
            }
        }
        if bits & RAW != 0
            && self.manage_raw
            && let Err(e) = disable_raw_mode()
        {
            problem.get_or_insert_with(|| format!("restoring terminal attributes failed: {e}"));
        }
        problem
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
        self.note(&format!("thread '{name}' panicked{at}: {payload}"));
    }

    /// Keeps a message for after restoration (bounded in count and length).
    fn note(&self, msg: &str) {
        let mut msg = msg.to_owned();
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

    /// Background panic messages and restoration problems recorded while
    /// the session existed (plus a line counting those that did not fit).
    pub fn take_diagnostics(&self) -> Vec<String> {
        let mut d =
            std::mem::take(&mut *self.diagnostics.lock().unwrap_or_else(|e| e.into_inner()));
        let n = self.dropped.swap(0, Ordering::SeqCst);
        if n > 0 {
            d.push(format!("{n} more diagnostic(s) not recorded"));
        }
        d
    }
}

/// Where the binary finds the active session for emergency restoration.
/// Holds at most one session; the lock is held only to clone or replace the
/// `Arc`, never across I/O.
#[derive(Debug)]
pub struct TuiSlot {
    current: Mutex<SlotState>,
    /// Disconnects when a signal forces exit during a Sweep shutdown.
    forced: Receiver<()>,
    /// Disconnects once a summary claimed by the session was written.
    delivered: Receiver<()>,
    /// Upper bound of the shutdown wait for a dispatched Sweep.
    sweep_wait: Duration,
}

impl Default for TuiSlot {
    fn default() -> Self {
        let (force, forced) = bounded(0);
        let (deliver, delivered) = bounded(0);
        TuiSlot {
            current: Mutex::new(SlotState {
                force: Some(force),
                deliver: Some(deliver),
                ..SlotState::default()
            }),
            forced,
            delivered,
            sweep_wait: super::sweep::SHUTDOWN_WAIT,
        }
    }
}

#[derive(Debug, Default)]
struct SlotState {
    session: Option<Arc<Session>>,
    sweep: Option<super::sweep::Retained>,
    stopping: bool,
    /// The session ended and waits (bounded) for the Sweep report.
    shutting_down: bool,
    /// Someone took responsibility for printing the Sweep summary.
    claimed: bool,
    force: Option<Sender<()>>,
    deliver: Option<Sender<()>>,
    /// Set by the emergency path: no session may register afterwards (it
    /// would change the terminal while the process is exiting).
    closed: bool,
}

/// What the binary's signal handler must do next.
#[derive(Debug, PartialEq, Eq)]
pub enum Signal {
    /// Let the session end on its own (the cancellation is enough).
    Continue,
    /// Terminal restoration was attempted (bounded): print what only this
    /// exit can still report, and exit now.
    Exit(Forced),
}

/// What a forced exit prints before the process ends. Nothing else will:
/// the session that would have reported it is abandoned.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Forced {
    /// The Sweep summary no session will deliver.
    pub summary: Option<String>,
    /// Internal errors recorded while the session ran, a terminal that
    /// could not be restored among them ([`Session::take_diagnostics`]).
    pub diagnostics: Vec<String>,
}

impl TuiSlot {
    pub fn new() -> Arc<TuiSlot> {
        Arc::new(TuiSlot::default())
    }

    /// A slot with a different Sweep shutdown wait (tests).
    #[doc(hidden)]
    pub fn with_sweep_wait(wait: Duration) -> Arc<TuiSlot> {
        Arc::new(TuiSlot {
            sweep_wait: wait,
            ..TuiSlot::default()
        })
    }

    fn state(&self) -> MutexGuard<'_, SlotState> {
        self.current.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn retain_sweep(&self, receipt: super::sweep::Retained) -> bool {
        let mut state = self.state();
        if state.stopping || state.closed || state.sweep.is_some() {
            return false;
        }
        state.sweep = Some(receipt);
        true
    }

    /// Signal-handler handshake. Close admission before deciding whether
    /// forced exit would abandon an outstanding native result.
    pub fn interrupt_sweep(&self) -> bool {
        let mut state = self.state();
        state.stopping = true;
        if let Some(receipt) = &state.sweep {
            receipt.cancel.cancel();
            true
        } else {
            false
        }
    }

    pub(super) fn sweep_presented(&self) {
        self.state().sweep = None;
    }

    /// Called once the session has ended and the terminal is restored.
    /// Waits at most the shutdown bound (or until a signal forces exit) for
    /// an outstanding Sweep. Returns the summary this caller must print and
    /// then confirm with [`TuiSlot::sweep_delivered`].
    pub(super) fn finish_sweep(&self) -> Option<String> {
        let receipt = self.begin_shutdown()?;
        self.await_sweep(&receipt)
    }

    pub(super) fn begin_shutdown(&self) -> Option<super::sweep::Retained> {
        let mut state = self.state();
        if state.claimed {
            return None;
        }
        let receipt = state.sweep.clone()?;
        state.shutting_down = true;
        Some(receipt)
    }

    #[cfg(all(test, target_os = "macos"))]
    pub(super) fn waiting_for_sweep(&self) -> bool {
        let state = self.state();
        state.shutting_down && !state.claimed
    }

    pub(super) fn await_sweep(&self, receipt: &super::sweep::Retained) -> Option<String> {
        let summary = receipt.finish_within(self.sweep_wait, &self.forced);
        let mut state = self.state();
        if state.claimed {
            return None;
        }
        state.claimed = true;
        state.sweep = None;
        Some(summary)
    }

    /// The summary returned by [`TuiSlot::finish_sweep`] was written.
    pub fn sweep_delivered(&self) {
        self.state().deliver = None;
    }

    /// The binary's signal handler. The first signal cancels and lets the
    /// session end; a further one, or any signal while shutdown waits for
    /// a Sweep report, restores the terminal (bounded) and asks for an
    /// immediate exit with the summary nobody else will print.
    pub fn on_signal(&self, repeated: bool) -> Signal {
        let pending = self.interrupt_sweep();
        let shutting_down = self.state().shutting_down;
        if !repeated && !(pending && shutting_down) {
            return Signal::Continue;
        }

        // A failed or late restoration is recorded on the session and
        // leaves with its other diagnostics below.
        let session = self.current();
        let _ = self.emergency_restore();
        let (receipt, printing) = {
            let mut state = self.state();
            // Wakes a shutdown wait at once; it then finds the claim taken.
            state.force = None;
            if state.claimed {
                (None, state.deliver.is_some())
            } else {
                let receipt = state.sweep.take();
                state.claimed = receipt.is_some();
                (receipt, false)
            }
        };
        if printing {
            // The session claimed the summary first: let it finish writing.
            let _ = self.delivered.recv_timeout(RESTORE_WAIT);
        }

        Signal::Exit(Forced {
            summary: receipt.map(|r| {
                r.try_report()
                    .unwrap_or_else(super::sweep::unreported_summary)
            }),
            diagnostics: session.map(|s| s.take_diagnostics()).unwrap_or_default(),
        })
    }

    /// Registers `s` before it changes the terminal; refused after an
    /// emergency restoration.
    fn register(&self, s: Arc<Session>) -> io::Result<()> {
        let mut st = self.state();
        if st.closed {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "the process is exiting",
            ));
        }
        st.session = Some(s);
        Ok(())
    }

    fn clear(&self) {
        self.state().session = None;
    }

    /// The active session, if any.
    pub fn current(&self) -> Option<Arc<Session>> {
        self.state().session.clone()
    }

    /// [`TuiSlot::emergency_restore_within`] with [`RESTORE_WAIT`].
    pub fn emergency_restore(&self) -> Restoration {
        self.emergency_restore_within(RESTORE_WAIT)
    }

    /// Restores the active session's terminal (if any) before a forced
    /// exit, and keeps later sessions from registering. Returns only once
    /// restoration completed or failed, or after `wait` if another thread's
    /// restoration or terminal operation did not finish. Safe to call
    /// repeatedly and from any ordinary thread (the binary's signal handler
    /// runs on its own thread, not in signal context).
    pub fn emergency_restore_within(&self, wait: Duration) -> Restoration {
        let s = {
            let mut st = self.state();
            st.closed = true;
            st.session.clone()
        };
        match s {
            Some(s) => s.restore_within(wait),
            None => Restoration::Restored,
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
        // Registered before the first change, so the emergency path can see
        // (and close) the session from then on.
        slot.register(session.clone())?;
        let mut g = TerminalGuard {
            terminal,
            session,
            slot,
            hook: None,
        };
        g.session.active.store(true, Ordering::SeqCst);
        g.install_hook();
        let (s, t) = (&g.session, &mut g.terminal);
        if s.manage_raw {
            s.change(RAW, enable_raw_mode)?;
        }
        s.change(ALT, || execute!(t.backend_mut(), EnterAlternateScreen))?;
        s.change(HIDDEN, || execute!(t.backend_mut(), Hide))?;
        s.change(PASTE, || execute!(t.backend_mut(), EnableBracketedPaste))?;
        // Not `Terminal::clear`: it asks the terminal for the cursor
        // position (DSR) and fails after a timeout where nobody answers.
        s.output(|| execute!(t.backend_mut(), Clear(ClearType::All), MoveTo(0, 0)))?;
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
                        let _ = s.restore();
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
        // Pending frame bytes first, so nothing is drawn after restoration
        // (refused if restoration was already claimed elsewhere).
        let (s, t) = (&self.session, &mut self.terminal);
        let _ = s.output(|| t.backend_mut().flush());
        // The outcome is kept as a diagnostic by the session if restoration
        // fails or times out; nothing else can be done about it here.
        let _ = s.restore();
        s.active.store(false, Ordering::SeqCst);
        self.slot.clear();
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
    use crossbeam_channel::{Receiver, Sender, bounded};
    use std::io::Read;
    use std::thread::JoinHandle;

    const LONG: Duration = Duration::from_secs(30);

    /// A session writing into a pipe, and the pipe's read end.
    fn piped() -> (Arc<Session>, std::io::PipeReader) {
        let (r, w) = std::io::pipe().unwrap();
        let s = Arc::new(Session::without_raw_mode(OwnedFd::from(w)));
        s.mark_for_test(true, true, true);
        (s, r)
    }

    /// Everything written so far (the session is dropped first: EOF).
    fn written(s: Arc<Session>, mut r: std::io::PipeReader) -> Vec<u8> {
        drop(s);
        let mut v = Vec::new();
        r.read_to_end(&mut v).unwrap();
        v
    }

    /// A terminal operation on another thread that stays in flight until
    /// released.
    fn hold_operation(s: &Arc<Session>) -> (Sender<()>, JoinHandle<io::Result<()>>) {
        let (release, wait): (Sender<()>, Receiver<()>) = bounded(0);
        let s2 = s.clone();
        let h = std::thread::spawn(move || {
            s2.output(|| {
                let _ = wait.recv();
                Ok(())
            })
        });
        assert!(s.await_for(Await::InFlight, LONG));
        (release, h)
    }

    fn restore_on_thread(s: &Arc<Session>, wait: Duration) -> JoinHandle<Restoration> {
        let s = s.clone();
        std::thread::spawn(move || s.restore_within(wait))
    }

    const ALL: &[u8] = b"\x1b[?2004l\x1b[?25h\x1b[?1049l";

    #[test]
    fn emergency_restore_without_a_session_closes_the_slot() {
        let slot = TuiSlot::new();
        assert_eq!(slot.emergency_restore(), Restoration::Restored);
        assert!(slot.current().is_none());
        let (s, _r) = piped();
        let e = slot.register(s).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::Interrupted);
    }

    #[test]
    fn a_claim_waits_for_the_operation_in_flight_and_refuses_later_ones() {
        let (s, r) = piped();
        let (release, op) = hold_operation(&s);
        let e = restore_on_thread(&s, LONG);
        assert!(s.await_for(Await::Claimed, LONG));
        // Claimed is not restored: the claimant is still waiting.
        assert_eq!(s.phase(), Phase::Restoring);
        assert!(!e.is_finished());
        release.send(()).unwrap();
        op.join().unwrap().unwrap();
        assert_eq!(e.join().unwrap(), Restoration::Restored);
        assert_eq!(s.phase(), Phase::Restored);
        // Nothing starts after the claim.
        let mut ran = false;
        let refused = s.output(|| {
            ran = true;
            Ok(())
        });
        assert_eq!(refused.unwrap_err().kind(), io::ErrorKind::Interrupted);
        assert!(!ran);
        // Repeated restoration reports the outcome and emits nothing.
        assert_eq!(s.restore(), Restoration::Restored);
        assert_eq!(written(s, r), ALL);
    }

    #[test]
    fn a_stuck_operation_fails_restoration_after_the_deadline() {
        let (s, r) = piped();
        let (release, op) = hold_operation(&s);
        assert_eq!(
            s.restore_within(Duration::from_millis(20)),
            Restoration::Failed
        );
        assert_eq!(s.phase(), Phase::Failed);
        let d = s.take_diagnostics();
        assert!(
            d.iter().any(|m| m.contains("may not be fully restored")),
            "{d:?}"
        );
        release.send(()).unwrap();
        op.join().unwrap().unwrap();
        assert_eq!(s.restore(), Restoration::Failed);
        assert_eq!(
            written(s, r),
            b"",
            "no sequence queued behind the stuck write"
        );
    }

    #[test]
    fn a_second_caller_waits_for_the_claimant_or_times_out() {
        let (s, r) = piped();
        let (release, op) = hold_operation(&s);
        let first = restore_on_thread(&s, LONG);
        assert!(s.await_for(Await::Claimed, LONG));
        // Bounded: the claimant cannot finish yet.
        assert_eq!(
            s.restore_within(Duration::from_millis(20)),
            Restoration::TimedOut
        );
        // Unbounded enough: returns only once restoration completed.
        let second = restore_on_thread(&s, LONG);
        assert!(s.await_for(Await::Waiters(1), LONG));
        assert!(!second.is_finished());
        release.send(()).unwrap();
        op.join().unwrap().unwrap();
        assert_eq!(first.join().unwrap(), Restoration::Restored);
        assert_eq!(second.join().unwrap(), Restoration::Restored);
        assert_eq!(written(s, r), ALL);
    }

    #[test]
    fn the_owner_does_not_wait_for_its_own_operation() {
        // As the panic hook does when an initialization step panics.
        let (s, r) = piped();
        let inner = s.output(|| Ok(s.restore_within(LONG))).unwrap();
        assert_eq!(inner, Restoration::Restored);
        assert_eq!(written(s, r), ALL);
    }

    #[test]
    fn a_forced_exit_carries_what_the_session_recorded() {
        // The terminal cannot be written: restoration fails.
        let ro = File::open("/dev/null").unwrap();
        let s = Arc::new(Session::without_raw_mode(OwnedFd::from(ro)));
        s.mark_for_test(true, false, false);
        s.note("worker panicked");
        let slot = TuiSlot::new();
        slot.register(s).unwrap();
        // The first signal only cancels. Nothing is taken from the session.
        assert_eq!(slot.on_signal(false), Signal::Continue);
        let Signal::Exit(forced) = slot.on_signal(true) else {
            panic!("a repeated signal forces the exit");
        };
        assert_eq!(forced.summary, None);
        let d = &forced.diagnostics;
        assert_eq!(d.len(), 2, "{d:?}");
        assert_eq!(d[0], "worker panicked");
        assert!(d[1].contains("may not be fully restored"), "{d:?}");
        // Each message leaves once.
        assert_eq!(slot.on_signal(true), Signal::Exit(Forced::default()));
    }

    #[test]
    fn a_failed_write_is_reported_once() {
        let ro = File::open("/dev/null").unwrap();
        let s = Session::without_raw_mode(OwnedFd::from(ro));
        s.mark_for_test(true, false, false);
        assert_eq!(s.restore(), Restoration::Failed);
        assert_eq!(s.phase(), Phase::Failed);
        assert!(!s.changed());
        assert_eq!(s.restore(), Restoration::Failed);
        let d = s.take_diagnostics();
        assert_eq!(d.len(), 1, "{d:?}");
        assert!(
            d[0].contains("writing the restore sequences failed"),
            "{d:?}"
        );
    }
}
