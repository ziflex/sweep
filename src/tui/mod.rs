//! Interactive storage explorer (docs/tui.md).
//!
//! ```text
//! input thread ── key/paste/resize ─┐
//! driver thread ─ scan lifecycle ───┤  (generation-tagged)
//! driver thread ─ progress ─────────┤  (latest-wins)
//! query thread ── answers ──────────┤  (query-id-tagged)
//! manual worker ─ progress, result ─┤  (one operation at a time)
//! signals (SIGINT/SIGTERM/SIGHUP) ──┤
//! tick, only while a scan runs ─────┘
//!          ▼ select! on the UI thread (sleeps when idle)
//!   App::update(msg) → effects (start/cancel scan, query, quit) → draw
//! ```
//!
//! The explorer consumes the same immutable [`crate::storage::ScanResult`]
//! as the reports. Scans, live qualification and manual removal use separate
//! workers. Only manual Sweep can authorize a permanent deletion.

pub mod app;
mod applications;
mod diagnostics;
pub mod driver;
mod filter;
mod inline_broom;
pub mod input;
pub mod listing;
pub mod live;
pub mod locate;
pub mod query;
pub mod reconcile;
pub mod review;
mod scope;
pub mod state;
mod sweep;
pub(crate) use sweep::Affirmed;
pub use sweep::Projection;
pub mod terminal;
pub mod text;
mod tree_time;
pub mod views;
mod visit;
pub use views::Theme;

pub use app::{App, Component, Config, EXIT_INTERRUPTED, Msg, View};
pub use driver::{DriverEnv, ScanRequest, Scope};
pub use terminal::{Session, TuiSlot};

use crate::platform::Provider;
use crate::scanner::{CancelToken, Engine};
use app::Effect;
use crossbeam_channel::{Receiver, after, never, select};
use driver::{Driver, DriverEvent, Start};
use query::QueryWorker;
use ratatui::Terminal;
use ratatui::backend::{Backend, TestBackend};
use ratatui::crossterm::event::Event;
use ratatui::layout::Size;
use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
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

/// The text of a panic payload.
pub(crate) fn panic_text(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic payload".into())
}

/// Everything except the terminal: application state plus the background
/// threads it talks to. Shared by the real event loop and [`Harness`].
///
/// Shutdown contract: [`Runtime::shutdown`] — run by `Drop`, hence on
/// every exit path including errors and unwinding — cancels and aborts the
/// running generation, cancels every query, releases all channel ends and
/// ignores any later message. It never waits for a background thread (one
/// may be inside a blocked system call); each thread ends on its own as
/// soon as it next checks cancellation or reports.
#[derive(Debug)]
pub struct Runtime {
    pub app: App,
    broom: Option<inline_broom::Image>,
    driver: Driver,
    queries: QueryWorker,
    live: Option<live::Worker>,
    manual: sweep::Controller,
    inspect: live::Inspect,
    /// Tokens of the running generation: (cancel, abort).
    current: Option<(CancelToken, CancelToken)>,
    closed: bool,
}

/// What [`Runtime::next`] produced.
#[derive(Debug)]
pub enum Next {
    Msg(Msg),
    Timeout,
    InputClosed,
}

/// The outcome of a `select!` before the runtime reacts to it.
enum Got {
    Next(Next),
    Lost(Component),
}

impl Runtime {
    pub fn new<P: Provider>(
        engine: Engine<P>,
        cfg: Config,
        env: DriverEnv,
        now: Instant,
    ) -> std::io::Result<Runtime> {
        Runtime::with_queries(engine, cfg, env, now, QueryWorker::spawn()?)
    }

    /// [`Runtime::new`] with a given query worker (tests inject failures).
    #[doc(hidden)]
    pub fn with_queries<P: Provider>(
        engine: Engine<P>,
        cfg: Config,
        env: DriverEnv,
        now: Instant,
        queries: QueryWorker,
    ) -> std::io::Result<Runtime> {
        let driver = Driver::spawn(Arc::new(engine), env)?;
        Ok(Runtime {
            app: App::new(cfg, now),
            broom: None,
            driver,
            queries,
            live: None,
            manual: Default::default(),
            inspect: live::Inspect(Arc::new(|_, _, _| {
                Err("Live inspection unavailable for this provider".into())
            })),
            current: None,
            closed: false,
        })
    }

    #[doc(hidden)]
    pub fn set_inspector(&mut self, inspect: live::Inspect) {
        self.inspect = inspect;
    }

    #[doc(hidden)]
    pub fn set_application_reader(&mut self, reader: driver::ApplicationReader) {
        self.driver.applications = Some(reader);
    }

    /// Sets the screen size and starts the first scan.
    pub fn begin(&mut self, w: u16, h: u16) {
        let now = Instant::now();
        self.app.update(Msg::Resize(w, h), now);
        self.app.start();
        self.apply_effects();
    }

    /// Feeds one message to the application and carries out its effects.
    /// Ignored after shutdown: a late event never touches the state.
    pub fn handle(&mut self, msg: Msg) {
        if self.closed {
            return;
        }
        self.app.update(msg, Instant::now());
        self.apply_effects();
    }

    /// Whether [`Runtime::shutdown`] ran.
    pub fn closed(&self) -> bool {
        self.closed
    }

    /// Disconnects once the driver thread has ended.
    pub fn driver_exited(&self) -> &Receiver<()> {
        self.driver.exited()
    }

    /// Disconnects once the query thread has ended.
    pub fn queries_exited(&self) -> &Receiver<()> {
        self.queries.exited()
    }

    /// Makes the driver thread end as if it had failed (tests).
    #[doc(hidden)]
    pub fn stop_driver_for_test(&mut self) {
        self.driver.stop_accepting();
    }

    /// Makes the query thread end as if it had failed (tests).
    #[doc(hidden)]
    pub fn stop_queries_for_test(&mut self) {
        self.queries.stop_thread();
    }

    /// See the shutdown contract on [`Runtime`]. Idempotent.
    pub fn shutdown(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.manual.close();
        if let Some((c, a)) = self.current.take() {
            c.cancel();
            a.cancel();
        }
        self.app.take_effects();
        self.live.take();
        self.queries.shutdown();
        self.driver.close();
    }

    pub fn apply_effects(&mut self) {
        self.apply_sweep();
        for e in self.app.take_effects() {
            if self.closed {
                return;
            }
            match e {
                Effect::PreviewApplications => self.app.update(
                    Msg::ApplicationLocations(self.driver.application_locations()),
                    Instant::now(),
                ),
                Effect::IncludeCaches(locations) => self.app.update(
                    Msg::ApplicationLocations(self.driver.include_caches(locations)),
                    Instant::now(),
                ),
                Effect::Start {
                    generation,
                    request,
                    confirmed_defaults,
                } => {
                    if let Some((c, a)) = self.current.take() {
                        c.cancel();
                        a.cancel();
                    }
                    let (cancel, abort) = (CancelToken::new(), CancelToken::new());
                    let started = self.driver.start_with(
                        Start {
                            generation,
                            request,
                            confirmed_defaults,
                            cancel: cancel.clone(),
                            abort: abort.clone(),
                        },
                        self.manual.read_temp.clone(),
                    );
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
                Effect::Abort => {
                    if let Some((cancel, abort)) = self.current.take() {
                        cancel.cancel();
                        abort.cancel();
                    }
                }
                Effect::Cancel => {
                    if let Some((c, _)) = &self.current {
                        c.cancel();
                    }
                }
                Effect::Inspect(req) => {
                    let binding = req.binding().clone();
                    let worker = match &mut self.live {
                        Some(worker) => Ok(worker),
                        slot => live::Worker::spawn(self.inspect.clone())
                            .map(|worker| slot.insert(worker)),
                    };
                    let failure = match worker {
                        Ok(worker) => worker.submit(req).map(|request| {
                            (request, String::from("Inspection worker unavailable"))
                        }),
                        Err(error) => Some((req, error.to_string())),
                    };
                    if let Some((request, e)) = failure {
                        let report = request.initial_report(
                            std::time::SystemTime::now(),
                            crate::qualify::Outcome::Failed,
                            crate::qualify::Reason::InspectionFailed,
                        );
                        self.app.update(
                            Msg::Live(live::Event {
                                binding,
                                update: live::Update::Failure(Arc::new(report), e),
                            }),
                            Instant::now(),
                        )
                    }
                }
                Effect::InterruptInspection => {
                    if let Some(w) = &self.live {
                        w.interrupt()
                    }
                }
                Effect::CancelInspection => {
                    if let Some(w) = &mut self.live {
                        w.cancel()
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
    /// scan ticks) for the next message. A background channel that
    /// disconnects is reported once as [`Msg::Lost`] and then never
    /// selected again, so a dead component cannot make the loop spin.
    pub fn next(
        &mut self,
        input: &Receiver<Event>,
        signals: &Receiver<()>,
        timeout: Option<Duration>,
    ) -> Next {
        self.next_input(input, signals, timeout, |event| (Instant::now(), event))
    }

    fn next_input<E>(
        &mut self,
        input: &Receiver<E>,
        signals: &Receiver<()>,
        timeout: Option<Duration>,
        stamp: impl Fn(E) -> (Instant, Event),
    ) -> Next {
        let tick = if self.app.needs_tick() {
            after(TICK)
        } else {
            never()
        };
        let limit = timeout.map_or_else(never, after);
        let live_events = self.live.as_ref().map_or_else(never, |w| w.events.clone());
        let got = select! {
            recv(self.manual.done) -> e => {
                self.sweep_reply(e);
                Got::Next(Next::Msg(Msg::Tick))
            },
            recv(self.manual.progress) -> e => {
                self.sweep_snapshot(e);
                Got::Next(Next::Msg(Msg::Tick))
            },
            recv(input) -> e => match e {
                Ok(e) => {
                    let (at,event) = stamp(e);
                    let msg = event_msg(event).filter(|msg|self.app.accept_sweep_input(at,msg));
                    Got::Next(msg.map_or(Next::Timeout, Next::Msg))
                },
                Err(_) => Got::Next(Next::InputClosed),
            },
            recv(self.driver.events()) -> e => match e {
                Ok(e) => Got::Next(Next::Msg(Msg::Driver(e))),
                Err(_) => Got::Lost(Component::Driver),
            },
            recv(self.driver.progress()) -> p => match p {
                Ok(p) => Got::Next(Next::Msg(Msg::Progress(p))),
                Err(_) => Got::Lost(Component::Driver),
            },
            recv(self.queries.answers()) -> a => match a {
                Ok(a) => Got::Next(Next::Msg(Msg::Answer(a))),
                Err(_) => Got::Lost(Component::Queries),
            },
            recv(live_events) -> e => match e {Ok(e)=>Got::Next(Next::Msg(Msg::Live(e))),Err(_)=>{self.live.take();Got::Next(Next::Timeout)}},
            recv(signals) -> _ => Got::Next(Next::Msg(Msg::Signal)),
            recv(tick) -> _ => Got::Next(Next::Msg(Msg::Tick)),
            recv(limit) -> _ => Got::Next(Next::Timeout),
        };
        match got {
            Got::Next(n) => n,
            Got::Lost(c) => {
                match c {
                    Component::Driver => self.driver.close(),
                    Component::Queries => self.queries.shutdown(),
                }
                Next::Msg(Msg::Lost(c))
            }
        }
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        self.shutdown();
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

/// The end of an explorer session.
#[derive(Debug)]
pub struct Outcome {
    /// The exit status (0, or 130 after a signal or a forced quit during a
    /// scan), or why the session failed. Either way the terminal has been
    /// restored.
    pub result: Result<i32, TuiError>,
    /// Panics of background threads recorded during the session (reported
    /// after restoration instead of being printed into the interface).
    pub diagnostics: Vec<String>,
    /// Settings reads to disclose after restoring the terminal.
    pub fallbacks: Vec<crate::targets::TargetGap>,
    /// An execution result that could not be shown before restoration.
    pub sweep_summary: Option<String>,
}

/// Runs the explorer until the user quits. `out` draws on the terminal
/// whose descriptor `session` owns; `slot` exposes the session to the
/// binary's emergency path; `signals` is the token the signal handler
/// cancels.
pub fn run<P: Provider>(
    engine: Engine<P>,
    cfg: Config,
    env: DriverEnv,
    out: &mut dyn Write,
    session: Arc<terminal::Session>,
    slot: Arc<terminal::TuiSlot>,
    signals: &CancelToken,
) -> Outcome {
    run_with_runtime(
        || {
            // Review refuses `L` where the platform has no live observers;
            // the native inspector is installed only where it has them.
            let live = cfg.platform.live_inspection();
            let broom = inline_broom::Image::detect(cfg.theme, &env.getenv);
            let mut rt = Runtime::new(engine, cfg, env, Instant::now())?;
            rt.broom = broom;

            // Only a scan from the corresponding native provider may supply
            // identities to the host's record reader.
            #[cfg(target_os = "macos")]
            if std::any::TypeId::of::<P>()
                == std::any::TypeId::of::<crate::platform::darwin::Darwin>()
            {
                rt.set_application_reader(driver::ApplicationReader::new(
                    crate::platform::darwin::config::Native,
                ));
            }

            #[cfg(target_os = "linux")]
            if std::any::TypeId::of::<P>()
                == std::any::TypeId::of::<crate::platform::linux::Linux>()
            {
                rt.set_application_reader(driver::ApplicationReader::new(
                    crate::platform::linux::config::Native::<true>,
                ));
            }

            if live {
                rt.set_inspector(live::Inspect(Arc::new(live::native)));
            }
            // Manual Sweep needs the native backend of this platform, bound
            // with its protection policy here, and a terminal to confirm on.
            #[cfg(all(
                not(test),
                any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
            ))]
            {
                use std::io::IsTerminal;
                if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
                    rt.enable_native::<P>();
                }
            }
            Ok(rt)
        },
        out,
        session,
        slot,
        signals,
    )
}

/// Runs a terminal session with an explicitly supplied runtime and observation backend.
pub fn run_with_runtime(
    make_runtime: impl FnOnce() -> std::io::Result<Runtime>,
    out: &mut dyn Write,
    session: Arc<terminal::Session>,
    slot: Arc<terminal::TuiSlot>,
    signals: &CancelToken,
) -> Outcome {
    // The ordinary runtime can discard late read results. A dispatched
    // Sweep retains a second receipt outside the terminal guard, even
    // during unwinding. Restore the terminal before waiting for it; the
    // wait is bounded (`sweep::SHUTDOWN_WAIT`) and never joins the worker.
    let mut fallbacks = Vec::new();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run_session(
            make_runtime,
            out,
            session.clone(),
            slot.clone(),
            signals,
            &mut fallbacks,
        )
    }));
    let sweep_summary = slot.finish_sweep();
    let result = result.unwrap_or_else(|payload| {
        if let Some(summary) = &sweep_summary {
            let _ = writeln!(std::io::stderr(), "{summary}");
            slot.sweep_delivered();
        }
        std::panic::resume_unwind(payload)
    });
    Outcome {
        result,
        sweep_summary,
        diagnostics: session.take_diagnostics(),
        fallbacks,
    }
}

fn run_session(
    make_runtime: impl FnOnce() -> std::io::Result<Runtime>,
    out: &mut dyn Write,
    session: Arc<terminal::Session>,
    slot: Arc<terminal::TuiSlot>,
    signals: &CancelToken,
    fallbacks: &mut Vec<crate::targets::TargetGap>,
) -> Result<i32, TuiError> {
    // Drop order on every path (return, `?`, unwinding) is the reverse of
    // declaration. Cancel work, stop input with a bounded wait, unregister
    // the resize watch and restore the terminal. A panic on this thread
    // restores earlier, in the hook.
    let mut guard = terminal::TerminalGuard::enter(out, session.clone(), slot.clone())?;
    let resized = Arc::new(AtomicBool::new(false));
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    let _watch = crate::platform::signals::ResizeWatch::new(resized.clone())?;
    let input = input::InputThread::spawn()?;
    let mut rt = make_runtime()?;
    let size = frame_size(&mut guard.terminal, &mut rt.broom)?;
    rt.manual.slot = Some(slot);
    rt.begin(size.width, size.height);
    let result = event_loop(
        &mut rt,
        &mut guard.terminal,
        Some(&session),
        &input.events,
        &resized,
        signals.waiter(),
    );
    fallbacks.extend_from_slice(rt.app.fallbacks());
    result
}

/// Crossterm gets both sizes from the same ioctl. Keep its ordinary
/// character-size fallback if the window size is unavailable.
fn frame_size<B: Backend>(
    terminal: &mut Terminal<B>,
    broom: &mut Option<inline_broom::Image>,
) -> Result<Size, B::Error> {
    if let Some(image) = broom
        && let Ok(window) = terminal.backend_mut().window_size()
    {
        image.fit(window);
        return Ok(window.columns_rows);
    }

    terminal.size()
}

/// `session`, when the terminal is real: frames are drawn as session output,
/// so none is written once restoration was claimed.
fn event_loop<B: Backend<Error = std::io::Error>>(
    rt: &mut Runtime,
    terminal: &mut Terminal<B>,
    session: Option<&terminal::Session>,
    input: &Receiver<(Instant, Event)>,
    resized: &AtomicBool,
    signals: &Receiver<()>,
) -> Result<i32, TuiError> {
    let mut repaint = false;

    loop {
        let mut size = (0, 0);
        let mut draw = || {
            // Not `Terminal::clear`: it asks the terminal for the cursor
            // position. Resizing clears too, even to the same size.
            if std::mem::take(&mut repaint) {
                let area = frame_size(terminal, &mut rt.broom)?.into();
                terminal.resize(area)?;
            }

            terminal
                .try_draw(|f| {
                    size = (f.area().width, f.area().height);

                    let placement = views::render_frame(f, &rt.app, rt.broom.is_none());

                    if let (Some(image), Some(session)) = (&rt.broom, session)
                        && image.needs_removal()
                    {
                        session.broom_overlay(placement.is_some())?;
                    }

                    if let (Some(image), Some(area)) = (&rt.broom, placement) {
                        image.place(f.buffer_mut(), area);
                    }

                    Ok::<_, std::io::Error>(())
                })
                .map(drop)
        };
        match session {
            Some(s) => s.output(draw),
            None => draw(),
        }
        .map_err(TuiError::Terminal)?;
        rt.drawn(size);

        if rt.app.sweep_reported()
            && size.0 >= views::MIN_WIDTH
            && size.1 >= views::MIN_HEIGHT
            && let Some(slot) = &rt.manual.slot
        {
            slot.sweep_presented();
        }
        match rt.next_input(input, signals, None, std::convert::identity) {
            Next::Msg(m) => {
                repaint |= deliver(rt, terminal, resized, m)?;
            }
            Next::Timeout => {}
            Next::InputClosed => return Err(TuiError::InputClosed),
        }
        // Drain what is already waiting before drawing again.
        for _ in 0..BATCH {
            if rt.app.exit.is_some() {
                break;
            }
            match rt.next_input(input, signals, Some(Duration::ZERO), std::convert::identity) {
                Next::Msg(m) => {
                    repaint |= deliver(rt, terminal, resized, m)?;
                }
                Next::Timeout => break,
                Next::InputClosed => return Err(TuiError::InputClosed),
            }
        }
        if let Some(code) = rt.app.exit {
            return Ok(code);
        }
    }
}

/// Crossterm can deliver a key before a pending resize. Check the flag
/// after reading the size so a resize during the query also disarms Delete.
///
/// Returns whether the next frame must repaint the whole screen. A terminal
/// that shrank has dropped cells, and ratatui notices only a changed size.
fn deliver<B: Backend>(
    rt: &mut Runtime,
    terminal: &Terminal<B>,
    resized: &AtomicBool,
    msg: Msg,
) -> Result<bool, B::Error> {
    let mut repaint = matches!(msg, Msg::Resize(..));

    match msg {
        // This event already resets the choice, even at the same size.
        Msg::Resize(..) => resized.store(false, Ordering::SeqCst),
        Msg::Key(_) if rt.app.confirming_sweep() => {
            let size = terminal.size()?;

            if resized.swap(false, Ordering::SeqCst) || (size.width, size.height) != rt.app.size {
                rt.handle(Msg::Resize(size.width, size.height));
                repaint = true;
            }
        }
        _ => {}
    }

    rt.handle(msg);

    Ok(repaint)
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
        let rt = match Runtime::new(engine, cfg, env, Instant::now()) {
            Ok(rt) => rt,
            Err(e) => panic!("cannot start the explorer runtime: {e}"),
        };
        Harness::with_runtime(rt, w, h)
    }

    /// A harness around a prepared runtime (for injected query workers).
    pub fn with_runtime(mut rt: Runtime, w: u16, h: u16) -> Harness {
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
            let (no_input, signals) = (&self.no_input, self.signals.waiter());
            if let Next::Msg(m) = self.rt.next(no_input, signals, Some(left)) {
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
                && a.data.as_ref().is_some_and(|d| d.volumes.is_some())
                && !a
                    .data
                    .as_ref()
                    .is_some_and(|d| d.analysis.pending() || d.tree.pending().is_some())
                && a.files.list.pending.is_none()
                && a.search.list.pending.is_none()
                && a.selection.pending.is_none()
                && a.diagnostics.pending.is_none()
                && !matches!(a.review.preparation, review::Preparation::Preparing(_))
                && a.review.rows_pending().is_none()
                && a.review.accounting_pending.is_none()
        })
    }

    /// Draws a frame and returns it as text (one line per row). This is
    /// the frame ratatui composed, not `TestBackend`'s accumulated cells:
    /// the incremental diff skips the cell after a wide character (a real
    /// terminal clears both columns when it writes one), so the backend
    /// can keep a stale cell there that no terminal would show.
    pub fn render(&mut self) -> String {
        screen_text(self.render_buffer())
    }

    /// The completed frame including styles, before terminal diffing.
    pub fn render_buffer(&mut self) -> &ratatui::buffer::Buffer {
        let app = &self.rt.app;
        match self.terminal.draw(|f| views::render(f, app)) {
            Ok(frame) => {
                self.rt.drawn((frame.area.width, frame.area.height));
                frame.buffer
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::Exclude;
    use crate::testkit::MemFs;
    use crossbeam_channel::{RecvTimeoutError, bounded};
    use ratatui::backend::CrosstermBackend;
    use ratatui::layout::Rect;
    use ratatui::{TerminalOptions, Viewport};
    use std::path::{Path, PathBuf};

    fn runtime() -> Runtime {
        let fs = Arc::new(MemFs::new());
        fs.file("/r/a", 10, 4096);
        let cfg = Config {
            request: ScanRequest {
                scope: Scope::Paths(vec![PathBuf::from("/r")]),
                exclude: Exclude::default(),
                exclude_raw: Vec::new(),
                cross_devices: false,
                probe: false,
            },
            measure: state::Measure::Allocated,
            min_size: 0,
            home: "/home/u".into(),
            age: Default::default(),
            sort: Default::default(),
            theme: crate::tui::Theme::Mono,
            platform: crate::platform::Platform::Darwin,
        };
        let env = DriverEnv {
            platform: crate::platform::Platform::Darwin,
            home: "/home/u".into(),
            getenv: Arc::new(|_: &str| None),
            read_file: Arc::new(|_, _| Ok(crate::targets::ConfigRead::absent())),
            probe: Arc::new(|_, _, _| None),
            important_capacity: None,
            volume_of: Arc::new(|_: &Path| {
                Err(crate::platform::FsError::os(
                    crate::platform::SysOp::Lstat,
                    libc::ENOENT,
                ))
            }),
        };
        let mut rt = Runtime::new(Engine::new(fs, 1), cfg, env, Instant::now()).unwrap();
        rt.begin(80, 24);
        rt
    }

    fn ended(r: &Receiver<()>) -> bool {
        r.recv_timeout(Duration::from_secs(10)) == Err(RecvTimeoutError::Disconnected)
    }

    #[test]
    fn closed_input_ends_the_loop_and_shutdown_cancels() {
        let mut rt = runtime();
        let (tx, input) = bounded::<(Instant, Event)>(1);
        drop(tx);
        let mut term = Terminal::with_options(
            CrosstermBackend::new(Vec::<u8>::new()),
            TerminalOptions {
                viewport: Viewport::Fixed(Rect::new(0, 0, 80, 24)),
            },
        )
        .unwrap();
        let r = event_loop(
            &mut rt,
            &mut term,
            None,
            &input,
            &AtomicBool::new(false),
            &never(),
        );
        assert!(matches!(r, Err(TuiError::InputClosed)));
        let (d, q) = (rt.driver_exited().clone(), rt.queries_exited().clone());
        drop(rt); // what `run` does on the error path
        assert!(ended(&d) && ended(&q));
    }

    struct Failing;
    impl Write for Failing {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("injected render failure"))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Err(std::io::Error::other("injected render failure"))
        }
    }

    #[test]
    fn rendering_failure_ends_the_loop() {
        let mut rt = runtime();
        let mut term = Terminal::with_options(
            CrosstermBackend::new(Failing),
            TerminalOptions {
                viewport: Viewport::Fixed(Rect::new(0, 0, 80, 24)),
            },
        )
        .unwrap();
        let r = event_loop(
            &mut rt,
            &mut term,
            None,
            &never(),
            &AtomicBool::new(false),
            &never(),
        );
        assert!(matches!(r, Err(TuiError::Terminal(e)) if e.to_string().contains("injected")));
        let d = rt.driver_exited().clone();
        drop(rt);
        assert!(ended(&d));
    }
}
