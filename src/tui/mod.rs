//! Interactive storage explorer (docs/tui.md).
//!
//! ```text
//! input thread ── key/paste/resize ─┐
//! driver thread ─ scan lifecycle ───┤  (generation-tagged)
//! driver thread ─ progress ─────────┤  (latest-wins)
//! query thread ── answers ──────────┤  (query-id-tagged)
//! signals (SIGINT/SIGTERM/SIGHUP) ──┤
//! tick, only while a scan runs ─────┘
//!          ▼ select! on the UI thread (sleeps when idle)
//!   App::update(msg) → effects (start/cancel scan, query, quit) → draw
//! ```
//!
//! The explorer consumes the same immutable [`crate::storage::ScanResult`]
//! as the reports; it never computes sizes of its own and never touches
//! the filesystem except through the engine's scans.

pub mod app;
pub mod driver;
pub mod input;
pub mod listing;
pub mod locate;
pub mod query;
pub mod state;
pub mod terminal;
pub mod text;
pub mod views;

pub use app::{App, Config, EXIT_INTERRUPTED, Msg, View};
pub use driver::{DriverEnv, ScanRequest, Scope};
pub use terminal::restore_terminal_best_effort;

use crate::platform::Provider;
use crate::scanner::{CancelToken, Engine};
use app::Effect;
use crossbeam_channel::{Receiver, after, never, select};
use driver::{Driver, DriverEvent, Start};
use query::QueryWorker;
use ratatui::Terminal;
use ratatui::backend::{Backend, TestBackend};
use ratatui::crossterm::event::Event;
use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

/// Redraw cadence while a scan runs (elapsed time, progress).
const TICK: Duration = Duration::from_millis(250);

/// Messages handled between two frames at most (coalesces key repeat).
const BATCH: usize = 64;

/// Why the explorer could not run.
#[derive(Debug, thiserror::Error)]
pub enum TuiError {
    #[error("terminal error: {0}")]
    Terminal(#[from] std::io::Error),
    #[error("terminal input closed")]
    InputClosed,
}

/// Everything except the terminal: application state plus the background
/// threads it talks to. Shared by the real event loop and [`Harness`].
#[derive(Debug)]
pub struct Runtime {
    pub app: App,
    driver: Driver,
    queries: QueryWorker,
    /// Tokens of the running generation: (cancel, abort).
    current: Option<(CancelToken, CancelToken)>,
}

/// What [`Runtime::next`] produced.
#[derive(Debug)]
pub enum Next {
    Msg(Msg),
    Timeout,
    InputClosed,
}

impl Runtime {
    pub fn new<P: Provider>(
        engine: Engine<P>,
        cfg: Config,
        env: DriverEnv,
        now: Instant,
    ) -> std::io::Result<Runtime> {
        let driver = Driver::spawn(Arc::new(engine), env)?;
        Ok(Runtime {
            app: App::new(cfg, now),
            driver,
            queries: QueryWorker::spawn(),
            current: None,
        })
    }

    /// Sets the screen size and starts the first scan.
    pub fn begin(&mut self, w: u16, h: u16) {
        let now = Instant::now();
        self.app.update(Msg::Resize(w, h), now);
        self.app.start();
        self.apply_effects();
    }

    /// Feeds one message to the application and carries out its effects.
    pub fn handle(&mut self, msg: Msg) {
        self.app.update(msg, Instant::now());
        self.apply_effects();
    }

    pub fn apply_effects(&mut self) {
        for e in self.app.take_effects() {
            match e {
                Effect::Start {
                    generation,
                    request,
                } => {
                    if let Some((c, a)) = self.current.take() {
                        c.cancel();
                        a.cancel();
                    }
                    let (cancel, abort) = (CancelToken::new(), CancelToken::new());
                    let started = self.driver.start(Start {
                        generation,
                        request,
                        cancel: cancel.clone(),
                        abort: abort.clone(),
                    });
                    self.current = Some((cancel, abort));
                    if !started {
                        self.app.update(
                            Msg::Driver(DriverEvent::Failed {
                                generation,
                                message: "the scanner is not accepting work".into(),
                                interrupted: false,
                            }),
                            Instant::now(),
                        );
                    }
                }
                Effect::Cancel => {
                    if let Some((c, _)) = &self.current {
                        c.cancel();
                    }
                }
                Effect::Query(q) => self.queries.submit(q),
                Effect::CancelQuery(k) => self.queries.cancel(k),
                Effect::Quit(_) => {
                    if let Some((c, a)) = &self.current {
                        c.cancel();
                        a.cancel();
                    }
                }
            }
        }
    }

    /// Waits up to `timeout` (forever with `None`, except that a running
    /// scan ticks) for the next message.
    pub fn next(
        &self,
        input: &Receiver<Event>,
        signals: &Receiver<()>,
        timeout: Option<Duration>,
    ) -> Next {
        let tick = if self.app.needs_tick() {
            after(TICK)
        } else {
            never()
        };
        let limit = timeout.map_or_else(never, after);
        select! {
            recv(input) -> e => match e {
                Ok(e) => event_msg(e).map_or(Next::Timeout, Next::Msg),
                Err(_) => Next::InputClosed,
            },
            recv(self.driver.events()) -> e => match e {
                Ok(e) => Next::Msg(Msg::Driver(e)),
                Err(_) => Next::Timeout,
            },
            recv(self.driver.progress()) -> p => match p {
                Ok(p) => Next::Msg(Msg::Progress(p)),
                Err(_) => Next::Timeout,
            },
            recv(self.queries.answers()) -> a => match a {
                Ok(a) => Next::Msg(Msg::Answer(a)),
                Err(_) => Next::Timeout,
            },
            recv(signals) -> _ => Next::Msg(Msg::Signal),
            recv(tick) -> _ => Next::Msg(Msg::Tick),
            recv(limit) -> _ => Next::Timeout,
        }
    }
}

fn event_msg(e: Event) -> Option<Msg> {
    match e {
        Event::Key(k) => Some(Msg::Key(k)),
        Event::Paste(s) => Some(Msg::Paste(s)),
        Event::Resize(w, h) => Some(Msg::Resize(w, h)),
        _ => None,
    }
}

/// Runs the explorer on the terminal behind `out` until the user quits.
/// Returns the exit status (0, or 130 after a signal or a forced quit
/// during a scan). `signals` is the process-wide token the signal handler
/// cancels; `active` tells that handler a terminal needs restoring.
pub fn run<P: Provider>(
    engine: Engine<P>,
    cfg: Config,
    env: DriverEnv,
    out: &mut dyn Write,
    signals: &CancelToken,
    active: Arc<AtomicBool>,
) -> Result<i32, TuiError> {
    let mut guard = terminal::TerminalGuard::enter(out, active)?;
    let input = input::InputThread::spawn()?;
    let size = guard.terminal.size()?;
    let mut rt = Runtime::new(engine, cfg, env, Instant::now())?;
    rt.begin(size.width, size.height);
    let code = event_loop(
        &mut rt,
        &mut guard.terminal,
        &input.events,
        signals.waiter(),
    )?;
    drop(input);
    drop(guard);
    Ok(code)
}

fn event_loop<B: Backend>(
    rt: &mut Runtime,
    terminal: &mut Terminal<B>,
    input: &Receiver<Event>,
    signals: &Receiver<()>,
) -> Result<i32, TuiError>
where
    B::Error: Into<std::io::Error>,
{
    loop {
        terminal
            .draw(|f| views::render(f, &rt.app))
            .map_err(|e| TuiError::Terminal(e.into()))?;
        match rt.next(input, signals, None) {
            Next::Msg(m) => rt.handle(m),
            Next::Timeout => {}
            Next::InputClosed => return Err(TuiError::InputClosed),
        }
        // Drain what is already waiting before drawing again.
        for _ in 0..BATCH {
            if rt.app.exit.is_some() {
                break;
            }
            match rt.next(input, signals, Some(Duration::ZERO)) {
                Next::Msg(m) => rt.handle(m),
                Next::Timeout => break,
                Next::InputClosed => return Err(TuiError::InputClosed),
            }
        }
        if let Some(code) = rt.app.exit {
            return Ok(code);
        }
    }
}

/// Drives a [`Runtime`] against ratatui's `TestBackend` with synthetic
/// input: the same state machine, driver, engine and query thread as the
/// real explorer, without a terminal. Used by the tests and benchmarks.
#[derive(Debug)]
pub struct Harness {
    pub rt: Runtime,
    pub terminal: Terminal<TestBackend>,
    signals: CancelToken,
    no_input: Receiver<Event>,
}

impl Harness {
    pub fn new<P: Provider>(
        engine: Engine<P>,
        cfg: Config,
        env: DriverEnv,
        w: u16,
        h: u16,
    ) -> Harness {
        let mut rt = match Runtime::new(engine, cfg, env, Instant::now()) {
            Ok(rt) => rt,
            Err(e) => panic!("cannot start the explorer runtime: {e}"),
        };
        rt.begin(w, h);
        let terminal = match Terminal::new(TestBackend::new(w, h)) {
            Ok(t) => t,
            Err(e) => panic!("test backend: {e}"),
        };
        Harness {
            rt,
            terminal,
            signals: CancelToken::new(),
            no_input: never(),
        }
    }

    pub fn app(&self) -> &App {
        &self.rt.app
    }

    /// Sends a key (no modifiers).
    pub fn key(&mut self, code: ratatui::crossterm::event::KeyCode) {
        self.key_mod(code, ratatui::crossterm::event::KeyModifiers::NONE);
    }

    pub fn key_mod(
        &mut self,
        code: ratatui::crossterm::event::KeyCode,
        m: ratatui::crossterm::event::KeyModifiers,
    ) {
        self.rt
            .handle(Msg::Key(ratatui::crossterm::event::KeyEvent::new(code, m)));
    }

    /// Types `s` character by character.
    pub fn chars(&mut self, s: &str) {
        for c in s.chars() {
            self.key(ratatui::crossterm::event::KeyCode::Char(c));
        }
    }

    pub fn send(&mut self, m: Msg) {
        self.rt.handle(m);
    }

    pub fn resize(&mut self, w: u16, h: u16) {
        self.terminal.backend_mut().resize(w, h);
        self.rt.handle(Msg::Resize(w, h));
    }

    /// Processes background messages until `cond` holds or `timeout`
    /// passes; returns whether it holds.
    pub fn pump_until(&mut self, timeout: Duration, cond: impl Fn(&App) -> bool) -> bool {
        let deadline = Instant::now() + timeout;
        while !cond(&self.rt.app) {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            if let Next::Msg(m) = self
                .rt
                .next(&self.no_input, self.signals.waiter(), Some(left))
            {
                self.rt.handle(m);
            }
        }
        true
    }

    /// Waits until the current generation's result is browsable, its
    /// volumes are looked up and its queries answered.
    pub fn settle(&mut self) -> bool {
        self.pump_until(Duration::from_secs(20), |a| {
            a.phase == app::Phase::Browsing
                && a.data
                    .as_ref()
                    .is_some_and(|d| d.generation == a.generation && d.volumes.is_some())
                && a.files.list.pending.is_none()
                && a.search.list.pending.is_none()
                && a.selection.pending.is_none()
        })
    }

    /// Draws a frame and returns it as text (one line per row). This is
    /// the frame ratatui composed, not `TestBackend`'s accumulated cells:
    /// the incremental diff skips the cell after a wide character (a real
    /// terminal clears both columns when it writes one), so the backend
    /// can keep a stale cell there that no terminal would show.
    pub fn render(&mut self) -> String {
        let app = &self.rt.app;
        match self.terminal.draw(|f| views::render(f, app)) {
            Ok(frame) => screen_text(frame.buffer),
            Err(e) => panic!("draw: {e}"),
        }
    }
}

/// The text content of a buffer, row by row (wide characters once).
pub fn screen_text(b: &ratatui::buffer::Buffer) -> String {
    use unicode_width::UnicodeWidthStr;
    let mut out = String::new();
    for y in 0..b.area.height {
        let mut line = String::new();
        let mut x = 0;
        while x < b.area.width {
            let sym = b[(x, y)].symbol();
            line.push_str(sym);
            x += u16::try_from(sym.width().max(1)).unwrap_or(1);
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}
