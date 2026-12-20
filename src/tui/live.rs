//! One lazy worker and one replaceable waiting request, independent of queries.
use crate::qualify::{Binding, Progress, Report, Request};
use crate::scanner::CancelToken;
use crossbeam_channel::{Receiver, Sender, bounded};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
#[derive(Debug, Clone)]
pub enum Update {
    Progress(Progress),
    Complete(Arc<Report>),
    Failure(Arc<Report>, String),
}
#[derive(Debug, Clone)]
pub struct Event {
    pub binding: Binding,
    pub update: Update,
}
type Job = (Request, CancelToken);
type InspectFn =
    dyn Fn(&Request, &dyn Fn() -> bool, &dyn Fn(Progress)) -> Result<Report, String> + Send + Sync;
#[derive(Clone)]
pub struct Inspect(pub Arc<InspectFn>);
impl std::fmt::Debug for Inspect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Live inspector")
    }
}

pub fn native(
    req: &Request,
    stop: &dyn Fn() -> bool,
    progress: &dyn Fn(Progress),
) -> Result<Report, String> {
    #[cfg(target_os = "macos")]
    {
        use crate::platform::darwin::{live::Live, processes::Processes};
        Ok(req.inspect(&Live, &Processes, stop, progress))
    }
    #[cfg(target_os = "linux")]
    {
        use crate::platform::linux::{live::Live, processes::Processes};
        Ok(req.inspect(&Live, &Processes, stop, progress))
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (req, stop, progress);
        Err("Native inspection unavailable on this platform".into())
    }
}
#[derive(Debug)]
pub struct Worker {
    jobs: Sender<Job>,
    pending: Receiver<Job>,
    pub events: Receiver<Event>,
    token: Option<CancelToken>,
}
impl Worker {
    pub fn spawn(inspect: Inspect) -> std::io::Result<Self> {
        let (jobs, pending) = bounded::<Job>(1);
        let work = pending.clone();
        let (tx, events) = bounded::<Event>(1);
        let stale = events.clone();
        std::thread::Builder::new()
            .name("sweep-qualification".into())
            .spawn(move || {
                while let Ok((req, cancel)) = work.recv() {
                    let publish = |update| {
                        let _ = stale.try_recv();
                        let _ = tx.try_send(Event {
                            binding: req.binding().clone(),
                            update,
                        });
                    };
                    let start = std::time::SystemTime::now();
                    let result = catch_unwind(AssertUnwindSafe(|| {
                        (inspect.0)(&req, &|| cancel.is_cancelled(), &|p| {
                            publish(Update::Progress(p))
                        })
                    }));
                    publish(match result {
                        Ok(Ok(report)) => Update::Complete(Arc::new(report)),
                        Ok(Err(e)) => Update::Failure(
                            Arc::new(req.initial_report(
                                start,
                                crate::qualify::Outcome::Failed,
                                crate::qualify::Reason::InspectionFailed,
                            )),
                            e,
                        ),
                        Err(e) => Update::Failure(
                            Arc::new(req.initial_report(
                                start,
                                crate::qualify::Outcome::Failed,
                                crate::qualify::Reason::InspectionFailed,
                            )),
                            super::panic_text(&*e),
                        ),
                    });
                }
            })?;
        Ok(Self {
            jobs,
            pending,
            events,
            token: None,
        })
    }
    pub fn submit(&mut self, req: Request) -> Option<Request> {
        self.cancel();
        let token = CancelToken::new();
        self.token = Some(token.clone());
        self.jobs
            .try_send((req, token))
            .err()
            .map(|e| e.into_inner().0)
    }
    pub fn interrupt(&self) {
        if let Some(token) = &self.token {
            token.cancel()
        }
    }
    pub fn cancel(&mut self) {
        if let Some(token) = self.token.take() {
            token.cancel()
        }
        let _ = self.pending.try_recv();
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.cancel()
    }
}
