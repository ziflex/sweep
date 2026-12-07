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
use crate::platform::{DirReader, FileId, FsError, Listing, Provider, Resolved, SysOp};
use crate::storage::{NodeId, ScanResult};
use crossbeam_channel::{Receiver, Sender, bounded};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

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

#[derive(Debug)]
pub(crate) enum JobKind {
    /// Resolve a requested root and the identities of its ancestors.
    Root { idx: usize, path: PathBuf },
    /// Read one directory.
    Dir {
        node: NodeId,
        path: PathBuf,
        expect: FileId,
    },
}

#[derive(Debug)]
pub(crate) struct Job {
    pub scan: Arc<ScanShared>,
    pub kind: JobKind,
}

/// Owned results sent back to the coordinator.
#[derive(Debug)]
pub(crate) enum Msg {
    Root {
        idx: usize,
        result: Result<Resolved, FsError>,
        ancestors: Vec<FileId>,
    },
    Dir {
        node: NodeId,
        listing: Listing,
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
    /// Starts `workers` threads (at least 1).
    pub fn new(provider: P, workers: usize) -> Engine<P> {
        let workers = workers.max(1);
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
        if opts.roots.is_empty() {
            return Err(ScanError::NoRoots);
        }
        Coordinator::new(opts, cancel.clone(), self.workers, &self.jobs).run(progress)
    }

    /// Runs a scan on a new thread (for interactive front ends).
    pub fn spawn_scan(self: &Arc<Self>, opts: ScanOptions) -> ScanHandle {
        let cancel = CancelToken::new();
        let (ptx, prx) = bounded::<Progress>(1);
        let engine = self.clone();
        let token = cancel.clone();
        let join = std::thread::spawn(move || {
            let mut cb = |p: &Progress| {
                let _ = ptx.try_send(p.clone());
            };
            engine.scan(&opts, &token, Some(&mut cb))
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
            JobKind::Root { idx, .. } => Msg::Root {
                idx: *idx,
                result: Err(internal_error()),
                ancestors: Vec::new(),
            },
            JobKind::Dir { node, .. } => Msg::Dir {
                node: *node,
                listing: Listing::default(),
                error: Some(internal_error()),
                opened: false,
            },
        };
        let msg = catch_unwind(AssertUnwindSafe(|| run_job(p, job))).unwrap_or(Some(fallback));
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
        JobKind::Root { idx, path } => {
            let result = p.resolve_root(&path);
            let mut ancestors = Vec::new();
            if let Ok(r) = &result {
                let mut cur: Option<&Path> = r.path.parent();
                while let Some(a) = cur {
                    if job.scan.stale() {
                        return None;
                    }
                    if let Ok(m) = p.lstat(a) {
                        ancestors.push(m.id());
                    }
                    cur = a.parent();
                }
            }
            Some(Msg::Root {
                idx,
                result,
                ancestors,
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
                            error: None,
                            opened: true,
                        });
                    }
                    Err(e) => {
                        return Some(Msg::Dir {
                            node,
                            listing,
                            error: Some(e),
                            opened: true,
                        });
                    }
                }
            }
        }
    }
}

/// Error sent for a job whose provider call panicked.
pub(crate) fn internal_error() -> FsError {
    FsError {
        sys: SysOp::Internal,
        class: crate::platform::ErrClass::Other,
        errno: 0,
    }
}
