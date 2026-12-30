//! The persistent worker pool.
//!
//! The pool has a fixed number of threads for its whole life. A thread that
//! is blocked inside the kernel on behalf of a cancelled scan (a macOS
//! privacy prompt, a hung network mount) keeps its slot until the kernel
//! returns: it is never replaced. Therefore threads, open descriptors (at most
//! one per thread) and queued jobs (the channel is bounded by the pool size)
//! stay bounded no matter how many scans are started and cancelled.

use super::coordinator::Coordinator;
use super::{CancelToken, Progress, ScanError, ScanHandle, ScanOptions};
use crate::platform::{
    DirReader, FileId, FsError, Listing, Provider, Resolved, RootEvidence, SysOp,
};
use crate::storage::{NodeId, ScanResult};
use crossbeam_channel::{Receiver, Sender, TrySendError, after, bounded, select, unbounded};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

/// State shared between one scan's coordinator and the jobs it dispatched.
#[derive(Debug)]
pub(crate) struct ScanShared {
    pub cancel: CancelToken,
    /// Set when the coordinator has returned (for any reason).
    pub closed: AtomicBool,
    pub tx: Sender<Msg>,
}

impl ScanShared {
    pub fn stale(&self) -> bool {
        self.cancel.is_cancelled() || self.closed.load(Ordering::SeqCst)
    }
}

/// A unit of potentially blocking work run on the pool (target discovery,
/// root resolution without traversal). It reports its own result.
pub(crate) type Task = Box<dyn FnOnce() + Send + 'static>;

pub(crate) enum JobKind {
    /// Resolve a requested root and the identities of its ancestors.
    Root { idx: usize, path: PathBuf },
    /// Read one directory.
    Dir {
        node: NodeId,
        path: PathBuf,
        expect: FileId,
    },
    /// Run a task (see [`Engine::run_blocking`]).
    Task(Task),
}

impl std::fmt::Debug for JobKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            JobKind::Root { idx, path } => f
                .debug_struct("Root")
                .field("idx", idx)
                .field("path", path)
                .finish(),
            JobKind::Dir { node, path, expect } => f
                .debug_struct("Dir")
                .field("node", node)
                .field("path", path)
                .field("expect", expect)
                .finish(),
            JobKind::Task(_) => f.write_str("Task"),
        }
    }
}

#[derive(Debug)]
pub(crate) struct Job {
    pub scan: Arc<ScanShared>,
    pub kind: JobKind,
}

/// One path component above a requested root, as resolution observed it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Ancestor {
    pub(crate) id: FileId,
    /// Zero for a non-directory and for an unavailable creation time.
    pub(crate) btime: i64,
    /// The provider reported that zero as the epoch creation time of a
    /// directory ([`crate::platform::Meta::epoch_birth`]).
    pub(crate) epoch: bool,
}

/// Owned results sent back to the coordinator.
#[derive(Debug)]
pub(crate) enum Msg {
    Root {
        idx: usize,
        result: Result<Resolved, FsError>,
        evidence: RootEvidence,
        ancestors: Vec<Ancestor>,
        parent_mode: Option<u16>,
    },
    Dir {
        node: NodeId,
        listing: Listing,
        mount: Option<u64>,
        error: Option<FsError>,
        opened: bool,
    },
}

/// A long-lived scanning engine: a provider plus a fixed worker pool. Create
/// one per process (CLI) or per session (TUI) and run any number of scans,
/// sequentially or concurrently.
#[derive(Debug)]
pub struct Engine<P: Provider> {
    provider: Arc<P>,
    jobs: Sender<Job>,
    workers: usize,
    live: Arc<AtomicUsize>,
    busy: Arc<AtomicUsize>,
}

impl<P: Provider> Engine<P> {
    /// Starts `workers` threads: at least 1, at most [`super::MAX_WORKERS`].
    pub fn new(provider: P, workers: usize) -> Engine<P> {
        let workers = workers.clamp(1, super::MAX_WORKERS);
        let provider = Arc::new(provider);
        let (tx, rx) = bounded::<Job>(workers);
        let live = Arc::new(AtomicUsize::new(0));
        let busy = Arc::new(AtomicUsize::new(0));
        for i in 0..workers {
            let rx = rx.clone();
            let p = provider.clone();
            let live_w = live.clone();
            let busy = busy.clone();
            live.fetch_add(1, Ordering::SeqCst);
            let spawned = std::thread::Builder::new()
                .name(format!("sweep-worker-{i}"))
                .spawn(move || worker(&*p, &rx, &live_w, &busy));
            if spawned.is_err() {
                live.fetch_sub(1, Ordering::SeqCst);
            }
        }
        Engine {
            provider,
            jobs: tx,
            workers,
            live,
            busy,
        }
    }

    /// Pool size (the bound on concurrent directory reads).
    pub fn workers(&self) -> usize {
        self.workers
    }

    /// Threads currently alive (equals `workers` while the engine exists).
    pub fn live_threads(&self) -> usize {
        self.live.load(Ordering::SeqCst)
    }

    /// Threads currently executing a job (including ones blocked in the
    /// kernel on behalf of an already-cancelled scan).
    pub fn busy_threads(&self) -> usize {
        self.busy.load(Ordering::SeqCst)
    }

    pub fn provider(&self) -> &P {
        &self.provider
    }

    /// Runs a scan on the calling thread (the coordinator) and returns its
    /// immutable result. If `cancel` fires, returns promptly with a partial
    /// result (`info().interrupted`); reads still blocked in the kernel are
    /// abandoned and their late results discarded.
    pub fn scan(
        &self,
        opts: &ScanOptions,
        cancel: &CancelToken,
        progress: Option<&mut dyn FnMut(&Progress)>,
    ) -> Result<ScanResult, ScanError> {
        self.scan_with_preview(opts, cancel, progress, false)
    }

    fn scan_with_preview(
        &self,
        opts: &ScanOptions,
        cancel: &CancelToken,
        progress: Option<&mut dyn FnMut(&Progress)>,
        previewed: bool,
    ) -> Result<ScanResult, ScanError> {
        if opts.roots.is_empty() {
            return Err(ScanError::NoRoots);
        }

        let mut coordinator = Coordinator::new(
            opts,
            cancel.clone(),
            self.workers,
            &self.jobs,
            P::POLL_LISTINGS,
        );
        coordinator.previewed = previewed;
        coordinator.run(progress)
    }

    /// Runs `f` on the engine's fixed pool and waits for its result, or
    /// returns [`ScanError::Interrupted`] as soon as `cancel` fires.
    ///
    /// This is how potentially blocking work outside a scan (target
    /// discovery reads configuration files and may run probes) stays
    /// cancellable without a thread of its own: a task blocked in the kernel
    /// keeps its pool slot until the kernel returns, exactly like an
    /// abandoned directory read, so repeated interrupted calls cannot
    /// accumulate threads. A task still queued when `cancel` fires never
    /// runs.
    pub fn run_blocking<T: Send + 'static>(
        &self,
        cancel: &CancelToken,
        f: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, ScanError> {
        let (tx, rx) = bounded::<T>(1);
        let shared = task_shared(cancel);
        self.submit(
            &shared,
            Box::new(move || {
                let _ = tx.send(f());
            }),
            cancel,
        )?;
        select! {
            recv(rx) -> r => r.map_err(|_| ScanError::TaskFailed),
            recv(cancel.waiter()) -> _ => Err(ScanError::Interrupted),
        }
    }

    /// Resolves `paths` like the roots of a scan ([`Provider::resolve_root`],
    /// concurrently on the pool) without reading any directory. Results are
    /// in request order. Cancellable like [`Engine::run_blocking`].
    pub fn resolve(
        &self,
        paths: &[PathBuf],
        cancel: &CancelToken,
    ) -> Result<Vec<Result<Resolved, FsError>>, ScanError> {
        let (tx, rx) = unbounded::<(usize, Result<Resolved, FsError>)>();
        let shared = task_shared(cancel);
        let mut out: Vec<Option<Result<Resolved, FsError>>> = vec![None; paths.len()];
        let mut got = 0;
        for (i, p) in paths.iter().enumerate() {
            let provider = self.provider.clone();
            let tx = tx.clone();
            let p = p.clone();
            self.submit(
                &shared,
                Box::new(move || {
                    let _ = tx.send((i, provider.resolve_root(&p)));
                }),
                cancel,
            )?;
        }
        drop(tx);
        while got < paths.len() {
            select! {
                recv(rx) -> m => match m {
                    Ok((i, r)) => {
                        out[i] = Some(r);
                        got += 1;
                    }
                    Err(_) => return Err(ScanError::TaskFailed),
                },
                recv(cancel.waiter()) -> _ => return Err(ScanError::Interrupted),
            }
        }
        Ok(out
            .into_iter()
            .map(|r| r.unwrap_or(Err(internal_error())))
            .collect())
    }

    /// Queues a task without ever blocking past cancellation (the pool
    /// queue is bounded; it may be full of reads blocked in the kernel).
    fn submit(
        &self,
        shared: &Arc<ScanShared>,
        task: Task,
        cancel: &CancelToken,
    ) -> Result<(), ScanError> {
        let mut job = Job {
            scan: shared.clone(),
            kind: JobKind::Task(task),
        };
        loop {
            if cancel.is_cancelled() {
                return Err(ScanError::Interrupted);
            }
            match self.jobs.try_send(job) {
                Ok(()) => return Ok(()),
                Err(TrySendError::Disconnected(_)) => return Err(ScanError::PoolClosed),
                Err(TrySendError::Full(j)) => {
                    job = j;
                    select! {
                        recv(cancel.waiter()) -> _ => {}
                        recv(after(Duration::from_millis(2))) -> _ => {}
                    }
                }
            }
        }
    }

    /// Runs a scan on a new thread (for interactive front ends).
    pub fn spawn_scan(self: &Arc<Self>, opts: ScanOptions) -> ScanHandle {
        self.spawn_with_preview(opts, false)
    }

    pub(crate) fn spawn_with_preview(
        self: &Arc<Self>,
        opts: ScanOptions,
        previewed: bool,
    ) -> ScanHandle {
        let cancel = CancelToken::new();
        let (ptx, prx) = bounded::<Progress>(1);
        // The scan thread keeps a receiver too, so that a snapshot the front
        // end has not read yet is replaced instead of the new one dropped.
        let stale = prx.clone();
        let engine = self.clone();
        let token = cancel.clone();
        let join = std::thread::spawn(move || {
            let mut cb = |p: &Progress| {
                let mut p = p.clone();
                loop {
                    match ptx.try_send(p) {
                        Ok(()) | Err(TrySendError::Disconnected(_)) => break,
                        Err(TrySendError::Full(back)) => {
                            let _ = stale.try_recv();
                            p = back;
                        }
                    }
                }
            };

            let r = engine.scan_with_preview(&opts, &token, Some(&mut cb), previewed);
            // Disconnect only after the result exists (the `done` snapshot
            // was the last one sent).
            drop(ptx);
            r
        });
        ScanHandle {
            cancel,
            progress: prx,
            join,
        }
    }
}

fn worker<P: Provider>(p: &P, rx: &Receiver<Job>, live: &AtomicUsize, busy: &AtomicUsize) {
    while let Ok(job) = rx.recv() {
        if job.scan.stale() {
            continue; // queued by a scan that has been cancelled: no syscalls
        }
        busy.fetch_add(1, Ordering::SeqCst);
        let scan = job.scan.clone();
        // A panicking provider must not leave the coordinator waiting for a
        // result that never comes: report it as an error on that entry.
        let fallback = match &job.kind {
            JobKind::Root { idx, .. } => Some(Msg::Root {
                idx: *idx,
                result: Err(internal_error()),
                evidence: RootEvidence::default(),
                ancestors: Vec::new(),
                parent_mode: None,
            }),
            JobKind::Dir { node, .. } => Some(Msg::Dir {
                node: *node,
                listing: Listing::default(),
                mount: None,
                error: Some(internal_error()),
                opened: false,
            }),
            JobKind::Task(_) => None,
        };
        // A panicking task drops its result sender: its caller sees a
        // disconnected channel.
        let msg = catch_unwind(AssertUnwindSafe(|| run_job(p, job))).unwrap_or(fallback);
        busy.fetch_sub(1, Ordering::SeqCst);
        if let Some(msg) = msg {
            // Fails if the scan already returned: the late result is dropped.
            let _ = scan.tx.send(msg);
        }
    }
    live.fetch_sub(1, Ordering::SeqCst);
}

fn run_job<P: Provider>(p: &P, job: Job) -> Option<Msg> {
    match job.kind {
        JobKind::Task(task) => {
            task();
            None
        }
        JobKind::Root { idx, path } => {
            let mut evidence = RootEvidence::default();
            let result = p.resolve_root_for_scan(&path, &|| job.scan.stale(), &mut evidence);

            if job.scan.stale() {
                return None;
            }

            let mut ancestors = Vec::new();
            let resolved_mount = evidence.parent_mount.take();
            let mut parent_mode = None;

            if let Ok(r) = &result {
                let mut cur: Option<&Path> = r.path.parent();
                while let Some(a) = cur {
                    if job.scan.stale() {
                        return None;
                    }
                    if let Ok((m, mount)) = p.lstat_with_mount(a) {
                        if Some(a) == r.path.parent() && m.kind == crate::platform::Kind::Dir {
                            parent_mode = (!m.mode_missing).then_some(m.mode);

                            // Resolution and the ancestor walk must agree.
                            evidence.parent_mount =
                                mount.filter(|&id| id != 0 && Some(id) == resolved_mount);
                        }

                        let dir = m.kind == crate::platform::Kind::Dir;
                        ancestors.push(Ancestor {
                            id: m.id(),
                            btime: if dir { m.btime } else { 0 },
                            epoch: dir && m.epoch_birth && m.btime == 0,
                        });
                    }
                    cur = a.parent();
                }
            }
            Some(Msg::Root {
                idx,
                result,
                evidence,
                ancestors,
                parent_mode,
            })
        }
        JobKind::Dir { node, path, expect } => {
            let mut listing = Listing::default();
            let mut dir = match p.open_dir(&path, expect) {
                Ok(d) => d,
                Err(e) => {
                    return Some(Msg::Dir {
                        node,
                        listing,
                        mount: None,
                        error: Some(e),
                        opened: false,
                    });
                }
            };
            loop {
                if job.scan.stale() {
                    return None; // `dir` is dropped here: descriptor closed
                }
                match dir.read_batch(&mut listing, super::BATCH) {
                    Ok(true) => continue,
                    Ok(false) => {
                        return Some(Msg::Dir {
                            node,
                            listing,
                            mount: dir.mount_id(),
                            error: None,
                            opened: true,
                        });
                    }
                    Err(e) => {
                        return Some(Msg::Dir {
                            node,
                            listing,
                            mount: dir.mount_id(),
                            error: Some(e),
                            opened: true,
                        });
                    }
                }
            }
        }
    }
}

/// Per-call state for tasks: only the cancellation token matters (a queued
/// task of a cancelled call is skipped); tasks report through their own
/// channel.
fn task_shared(cancel: &CancelToken) -> Arc<ScanShared> {
    Arc::new(ScanShared {
        cancel: cancel.clone(),
        closed: AtomicBool::new(false),
        tx: unbounded().0,
    })
}

/// Error sent for a job whose provider call panicked.
pub(crate) fn internal_error() -> FsError {
    FsError {
        sys: SysOp::Internal,
        class: crate::platform::ErrClass::Other,
        errno: 0,
    }
}
