//! One serial worker, one outstanding job. Progress may be overwritten.
//! Completion has a separate channel and survives terminal teardown.
use super::*;
use std::panic::{AssertUnwindSafe, catch_unwind};

/// How long shutdown waits for a dispatched Sweep to report. Cancellation
/// stops further steps, but a native call in progress cannot be recalled.
pub const SHUTDOWN_WAIT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
pub(in crate::tui) struct Retained {
    pub cancel: CancelToken,
    report: Receiver<Arc<Record>>,
}
impl Retained {
    /// The report if it has already arrived (or was lost), never waiting.
    pub(in crate::tui) fn try_report(&self) -> Option<String> {
        match self.report.try_recv() {
            Ok(r) => Some(r.summary()),
            Err(crossbeam_channel::TryRecvError::Disconnected) => Some(Record::lost().summary()),
            Err(crossbeam_channel::TryRecvError::Empty) => None,
        }
    }

    /// Requests cancellation and waits at most `wait`, or until `force`
    /// disconnects, for the report. Never joins the worker: it may be
    /// blocked in a native call.
    pub(in crate::tui) fn finish_within(&self, wait: Duration, force: &Receiver<()>) -> String {
        self.cancel.cancel();
        if let Some(summary) = self.try_report() {
            return summary;
        }
        crossbeam_channel::select! {
            recv(self.report) -> r => {
                return r.map_or_else(|_| Record::lost().summary(), |r| r.summary());
            },
            recv(force) -> _ => {},
            recv(crossbeam_channel::after(wait)) -> _ => {},
        }
        // A report that raced the deadline still wins over "unknown".
        self.try_report()
            .unwrap_or_else(|| Record::unreported().summary())
    }
}

enum Work {
    Prepare(
        Arc<ScanResult>,
        Arc<engine::Selection>,
        Option<Arc<Analysis>>,
        u16,
        engine::Protection,
        bool,
    ),
    Commit(
        engine::Native,
        Box<engine::Request>,
        engine::Selection,
        Affirmed,
        Sender<Arc<Record>>,
        Option<Arc<Diagnostics>>,
    ),
}
struct Job {
    work: Work,
    #[cfg(test)]
    prepare_gate: Option<(Sender<()>, Receiver<()>)>,
    cancel: CancelToken,
    progress: Sender<Snapshot>,
    stale: Receiver<Snapshot>,
    done: Sender<Reply>,
}
#[derive(Debug)]
pub(in crate::tui) enum Reply {
    Ready(
        Arc<engine::Selection>,
        engine::Request,
        Arc<Preview>,
        u16,
        Vec<String>,
    ),
    Blocked(
        Arc<engine::Selection>,
        String,
        Option<(Diagnostics, BTreeSet<NodeId>, usize)>,
    ),
    Finished(Arc<Record>, Projection),
}
#[derive(Debug)]
pub(in crate::tui) struct Snapshot {
    phase: &'static str,
    id: Option<NodeId>,
    counts: String,
}

fn serve(job: Job) {
    let Job {
        work,
        #[cfg(test)]
        prepare_gate,
        cancel,
        progress,
        stale,
        done,
    } = job;
    let mut last = None;
    let mut send = |phase: &'static str, id, counts: &dyn Fn() -> String| {
        let now = Instant::now();
        if last.is_some_and(|(name, time)| {
            phase == name && now.duration_since(time) < Duration::from_millis(100)
        }) {
            return;
        }
        last = Some((phase, now));
        let _ = stale.try_recv();
        let _ = progress.try_send(Snapshot {
            phase,
            id,
            counts: counts(),
        });
    };
    let reply = match work {
        Work::Prepare(scan, selection, analysis, width, protection, after_sweep) => {
            #[cfg(test)]
            if let Some((entered, release)) = prepare_gate {
                let _ = entered.try_send(());
                let _ = release.recv_timeout(Duration::from_secs(10));
            }
            let result = (|| {
                engine::check(&cancel)?;
                let mut visited = 0usize;
                let prepared = engine::Request::prepare_with(
                    scan.clone(),
                    (*selection).clone(),
                    protection,
                    &cancel,
                    |id| {
                        visited += 1;
                        send("Reviewing snapshot", Some(id), &|| {
                            format!("{visited} visited")
                        });
                    },
                )?;
                let req = match prepared {
                    engine::Preparation::Ready(req) => req,
                    engine::Preparation::Blocked(b) => {
                        let groups = Diagnostics::new(scan.clone(), b.groups, protection);
                        engine::check(&cancel)?;
                        return Ok(Reply::Blocked(
                            selection.clone(),
                            String::new(),
                            Some((groups, b.remaining, b.remaining_roots)),
                        ));
                    }
                };
                send("Preparing confirmation", None, &String::new);
                let display = preview(&req, analysis.as_deref(), after_sweep, &cancel)?;
                // Wrapping all selected paths can also be expensive.
                let lines = super::super::views::preview_lines(&display, width);
                engine::check(&cancel)?;
                Ok::<_, engine::InspectionFailure>(Reply::Ready(
                    selection.clone(),
                    req,
                    Arc::new(display),
                    width,
                    lines,
                ))
            })();
            result.unwrap_or_else(|failure| {
                let message = match failure.source {
                    engine::CheckSource::Entry => {
                        blocked_reason(&scan, failure.error, None, protection)
                    }
                    engine::CheckSource::Enclosing(Some(parent)) => format!(
                        "Enclosing directory · {} · {}",
                        path(&scan, parent),
                        blocked_reason(&scan, failure.error, Some(parent), protection)
                    ),
                    engine::CheckSource::Enclosing(None) => {
                        "Enclosing directory outside scan · identity unavailable".into()
                    }
                };
                Reply::Blocked(selection, message, None)
            })
        }
        Work::Commit(native, req, selection, decision, retained, skipped) => {
            let scan = req.scan().clone();
            let report = engine::confirmed(*req, decision, &selection, &native, &cancel, |p| {
                let phase = match p.phase {
                    engine::Phase::Removing => "Verifying and deleting",
                    engine::Phase::Finished => "Finishing report",
                };
                send(phase, p.current, &|| {
                    let c = p.counts;

                    if c.failed == 0 && c.uncertain == 0 {
                        return format!("{} / {} removed", c.removed, p.total);
                    }

                    format!(
                        "{} / {} reviewed · {} removed · {} failed · {} skipped · {} kept · {} uncertain",
                        p.total - c.unattempted,
                        p.total,
                        c.removed,
                        c.failed,
                        c.skipped,
                        c.kept,
                        c.uncertain
                    )
                });
            });
            let record = Arc::new(Record::new(report).with_skipped(skipped));
            let _ = retained.try_send(record.clone());
            // The retained receipt is already deliverable on early exit.
            // Build the sparse adjustments here, off the terminal thread.
            let projection = Projection::build(&scan, &record);
            Reply::Finished(record, projection)
        }
    };
    let _ = done.try_send(reply);
}

pub(in crate::tui) struct Controller {
    pub slot: Option<Arc<TuiSlot>>,
    // The session's policy and backend constructor, bound at setup.
    native: Option<engine::Native>,
    jobs: Option<Sender<Job>>,
    pending: Option<engine::Request>,
    cancel: Option<CancelToken>,
    pub done: Receiver<Reply>,
    pub progress: Receiver<Snapshot>,
    #[cfg(test)]
    pub exited: Receiver<()>,
    #[cfg(test)]
    pub(super) prepare_gate: Option<(Sender<()>, Receiver<()>)>,
}
impl std::fmt::Debug for Controller {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SweepWorker")
            .field("active", &self.cancel.is_some())
            .finish_non_exhaustive()
    }
}
impl Default for Controller {
    fn default() -> Self {
        Self {
            slot: None,
            native: None,
            jobs: None,
            pending: None,
            cancel: None,
            done: never(),
            progress: never(),
            #[cfg(test)]
            exited: never(),
            #[cfg(test)]
            prepare_gate: None,
        }
    }
}

impl Controller {
    fn start(&mut self, work: Work, cancel: CancelToken) -> Result<(), String> {
        if self.cancel.is_some() {
            return Err("Sweep already active".into());
        }
        if self.jobs.is_none() {
            let (tx, rx) = bounded(1);
            #[cfg(test)]
            let (alive, exited) = bounded::<()>(0);
            std::thread::Builder::new()
                .name("sweep-manual".into())
                .spawn(move || {
                    #[cfg(test)]
                    let _alive = alive;
                    for job in rx {
                        // A panic disconnects only this job's completion channel.
                        let _ = catch_unwind(AssertUnwindSafe(|| serve(job)));
                    }
                })
                .map_err(|e| e.to_string())?;
            #[cfg(test)]
            {
                self.exited = exited;
            }
            self.jobs = Some(tx);
        }
        let (progress, stale) = bounded(1);
        let (done, reply) = bounded(1);
        let job = Job {
            work,
            #[cfg(test)]
            prepare_gate: self.prepare_gate.take(),
            cancel: cancel.clone(),
            progress,
            stale: stale.clone(),
            done,
        };
        self.jobs
            .as_ref()
            .ok_or("Sweep worker stopped")?
            .try_send(job)
            .map_err(|_| "Sweep worker unavailable")?;
        self.cancel = Some(cancel);
        self.done = reply;
        self.progress = stale;
        Ok(())
    }

    fn reset(&mut self) {
        if let Some(token) = self.cancel.take() {
            token.cancel();
        }
        self.done = never();
        self.progress = never();
        self.pending = None;
    }
    pub(in crate::tui) fn close(&mut self) {
        self.reset();
        self.jobs = None;
    }
}

impl Runtime {
    /// Binds the native policy and its backend constructor to this
    /// session, only for the matching native provider. Nothing is
    /// constructed until a confirmed request reaches the worker.
    #[cfg(all(not(test), target_os = "macos", target_arch = "aarch64"))]
    pub(in crate::tui) fn enable_native<P: crate::platform::Provider>(&mut self) {
        use std::any::TypeId;
        if TypeId::of::<P>() == TypeId::of::<crate::platform::darwin::Darwin>() {
            self.install_native(engine::Native::darwin());
        }
    }

    /// The same binding for the Linux provider, on every architecture.
    #[cfg(all(not(test), target_os = "linux"))]
    pub(in crate::tui) fn enable_native<P: crate::platform::Provider>(&mut self) {
        use std::any::TypeId;
        if TypeId::of::<P>() == TypeId::of::<crate::platform::linux::Linux>() {
            self.install_native(engine::Native::linux());
        }
    }

    #[cfg(any(
        test,
        target_os = "linux",
        all(target_os = "macos", target_arch = "aarch64")
    ))]
    fn install_native(&mut self, native: engine::Native) {
        self.app.sweep.native = Some(native.protection());
        self.manual.native = Some(native);
    }

    #[cfg(test)]
    pub(crate) fn fixture_sweep(&mut self, native: engine::Native) {
        self.install_native(native);
    }

    pub(in crate::tui) fn apply_sweep(&mut self) {
        if self.closed {
            return;
        }
        let Some(action) = self.app.sweep.action.take() else {
            return;
        };
        if let Err(message) = self.try_sweep(action) {
            self.manual.reset();
            self.app.block_sweep(message, None);
        } else if self.app.sweep.page == Page::Running {
            self.app.sweep.original = None;
            self.app.sweep.preview = None;
            self.app.sweep.lines.clear();
        }
    }

    fn try_sweep(&mut self, action: Action) -> Result<(), String> {
        let a = &self.app;
        let m = &mut self.manual;
        match action {
            Action::Discard => m.reset(),
            Action::Cancel => {
                if let Some(c) = &m.cancel {
                    c.cancel()
                }
            }
            action => {
                let Some(d) = &a.data else {
                    return Err(STALE.to_owned());
                };
                let r = &d.result;
                if !a.sweep_matches() || !a.sweep_eligible() {
                    return Err(STALE.to_owned());
                }
                let selected = a.sweep.binding.clone().ok_or_else(|| STALE.to_owned())?;
                let cancel = CancelToken::new();
                if let Action::Commit(decision) = action {
                    let native = m.native.clone().ok_or("Sweep unavailable")?;
                    let req = m
                        .pending
                        .take()
                        .filter(|req| req.matches(r, a.sweep.revision, &a.selection.set))
                        .ok_or_else(|| STALE.to_owned())?;
                    let (tx, report) = bounded(1);
                    if let Some(slot) = &m.slot
                        && !slot.retain_sweep(Retained {
                            cancel: cancel.clone(),
                            report,
                        })
                    {
                        return Err("Session is closing".into());
                    }
                    if let Err(e) = m.start(
                        Work::Commit(
                            native,
                            Box::new(req),
                            a.capture_selection(r),
                            decision,
                            tx,
                            a.sweep.skipped.clone(),
                        ),
                        cancel,
                    ) {
                        if let Some(slot) = &m.slot {
                            slot.sweep_presented();
                        }
                        return Err(e);
                    }
                } else {
                    m.pending = None;
                    let protection = m
                        .native
                        .as_ref()
                        .map(engine::Native::protection)
                        .ok_or("Sweep unavailable")?;
                    m.start(
                        Work::Prepare(
                            r.clone(),
                            selected,
                            d.analysis.ready().cloned(),
                            a.size.0,
                            protection,
                            a.sweep.record.is_some(),
                        ),
                        cancel,
                    )?;
                }
            }
        }
        Ok(())
    }

    pub(in crate::tui) fn sweep_snapshot(
        &mut self,
        update: Result<Snapshot, crossbeam_channel::RecvError>,
    ) {
        let Ok(p) = update else {
            self.manual.progress = never();
            return;
        };
        if !self.app.sweep_matches() {
            return;
        }
        let current =
            p.id.zip(self.app.result())
                .map(|(id, r)| path(r, id))
                .unwrap_or_default();
        let s = &mut self.app.sweep;
        s.progress = p.phase.into();
        s.counts = p.counts;
        s.current = current;
    }
    pub(in crate::tui) fn sweep_reply(
        &mut self,
        reply: Result<Reply, crossbeam_channel::RecvError>,
    ) {
        // Ignore an older completion before touching the active job.
        if let Ok(Reply::Ready(key, ..) | Reply::Blocked(key, ..)) = &reply
            && (self.app.sweep.page != Page::Preparing
                || !self
                    .app
                    .sweep
                    .binding
                    .as_ref()
                    .is_some_and(|b| Arc::ptr_eq(key, b)))
        {
            return;
        }

        // Only the request confirmed for this frozen selection can seed
        // its refresh. A late receipt must not consume a newer job.
        if let Ok(Reply::Finished(record, _)) = &reply {
            let a = &self.app;

            if a.sweep.page != Page::Running {
                return;
            }

            if let (Some(r), Some(scan)) = (&record.report, a.result())
                && !r.request.matches(scan, a.sweep.revision, &a.selection.set)
            {
                return;
            }
        }

        self.manual.reset();
        if self.app.sweep.page == Page::Running {
            let (record, projection) = match reply {
                Ok(Reply::Finished(record, projection)) => (record, projection),
                _ => (
                    Arc::new(Record::lost().with_skipped(self.app.sweep.skipped.clone())),
                    Projection::default(),
                ),
            };
            // A final native call may have outlasted the last progress
            // message. The refresh clock starts with this outcome.
            self.app.clock = Instant::now();
            self.app.swept(record, projection);
            self.apply_effects();
        } else if self.app.sweep.page == Page::Preparing {
            if self.app.sweep.cancelling {
                self.app.discard_preview();
                self.app.message = Some("Sweep cancelled · no deletion requested".into());
                self.apply_effects();
                return;
            }
            if !self.app.sweep_matches() || !self.app.sweep_eligible() {
                self.app.block_sweep(STALE.to_owned(), None);
                return;
            }
            let a = &mut self.app;
            let s = &mut a.sweep;
            match reply {
                Ok(Reply::Ready(_, req, preview, width, lines))
                    if a.data
                        .as_ref()
                        .is_some_and(|d| req.matches(&d.result, s.revision, &a.selection.set)) =>
                {
                    self.manual.pending = Some(req);
                    s.preview = Some(preview);
                    s.page = Page::Confirm;
                    s.drawn = false;
                    if a.size.0 == width {
                        s.lines = lines;
                        return;
                    }
                }
                Ok(Reply::Blocked(_, message, groups)) => return a.block_sweep(message, groups),
                Ok(_) => return a.block_sweep(STALE.to_owned(), None),
                Err(_) => return a.block_sweep("Preparation worker failed".into(), None),
            }
            self.app.sweep_resize();
        }
    }
}
