//! The scan coordinator: the only owner of a scan's construction state.

use super::pool::{Job, JobKind, Msg, ScanShared};
use super::{CancelToken, Progress, ScanError, ScanOptions, Stall};
use crate::platform::{ErrClass, FileId, FsError, Kind, Meta, Resolved, SysOp};
use crate::storage::{
    ChildSpec, Issue, IssueOp, NodeId, RootRecord, RootStatus, ScanBuilder, ScanInfo, ScanResult,
    State,
};
use crossbeam_channel::{Receiver, Sender, TrySendError, after, never, select, tick, unbounded};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime};

/// Jobs of one scan that may be outstanding per pool thread: one running and
/// one queued (see [`Coordinator::dispatch`]).
const OUTSTANDING_PER_WORKER: usize = 2;

/// A directory waiting to be read.
#[derive(Debug, Clone, Copy)]
struct Pending {
    node: NodeId,
    /// Device of the tree root: the filesystem boundary.
    root_dev: u64,
}

#[derive(Debug)]
struct RootState {
    requested: PathBuf,
    answered: bool,
    resolved: Option<Resolved>,
    error: Option<FsError>,
    ancestors: Vec<FileId>,
    dup_of: Option<usize>,
    status: Option<RootStatus>,
    node: Option<NodeId>,
}

/// What the coordinator decided for one listed entry.
#[derive(Debug, Clone, Copy)]
struct Decision {
    entry: usize,
    state: State,
    issue: Option<Issue>,
}

pub(crate) struct Coordinator<'a> {
    opts: &'a ScanOptions,
    cancel: CancelToken,
    workers: usize,
    jobs: &'a Sender<Job>,
    shared: Arc<ScanShared>,
    rx: Receiver<Msg>,
    b: ScanBuilder,
    roots: Vec<RootState>,
    roots_pending: usize,
    /// Unbound nested roots by identity.
    nested: HashMap<FileId, usize>,
    /// Identities of every directory admitted for reading.
    visited: HashSet<FileId>,
    frontier: Vec<Pending>,
    /// Jobs built but not yet accepted by the (bounded) pool queue.
    outbox: VecDeque<(Job, u64)>,
    inflight: HashMap<NodeId, (Instant, u64)>,
    outstanding: usize,
    starved: bool,
    last_dispatched: Option<NodeId>,
    entries: u64,
    dirs_read: u64,
    errors: u64,
    allocated: u64,
    start: Instant,
    started: SystemTime,
    path_buf: Vec<u8>,
    full_buf: Vec<u8>,
    decisions: Vec<Decision>,
}

impl<'a> Coordinator<'a> {
    pub(crate) fn new(
        opts: &'a ScanOptions,
        cancel: CancelToken,
        workers: usize,
        jobs: &'a Sender<Job>,
    ) -> Self {
        let (tx, rx) = unbounded();
        let shared = Arc::new(ScanShared {
            cancel: cancel.clone(),
            closed: Default::default(),
            tx,
        });
        let mut outbox = VecDeque::new();
        let mut roots = Vec::with_capacity(opts.roots.len());
        for (idx, r) in opts.roots.iter().enumerate() {
            outbox.push_back((
                Job {
                    scan: shared.clone(),
                    kind: JobKind::Root {
                        idx,
                        path: r.clone(),
                    },
                },
                0,
            ));
            roots.push(RootState {
                requested: r.clone(),
                answered: false,
                resolved: None,
                error: None,
                ancestors: Vec::new(),
                dup_of: None,
                status: None,
                node: None,
            });
        }
        Coordinator {
            opts,
            cancel,
            workers,
            jobs,
            shared,
            rx,
            b: ScanBuilder::new(),
            roots_pending: roots.len(),
            roots,
            nested: HashMap::new(),
            visited: HashSet::new(),
            frontier: Vec::new(),
            outbox,
            inflight: HashMap::new(),
            outstanding: 0,
            starved: false,
            last_dispatched: None,
            entries: 0,
            dirs_read: 0,
            errors: 0,
            allocated: 0,
            start: Instant::now(),
            started: SystemTime::now(),
            path_buf: Vec::new(),
            full_buf: Vec::new(),
            decisions: Vec::new(),
        }
    }

    pub(crate) fn run(
        mut self,
        mut progress: Option<&mut dyn FnMut(&Progress)>,
    ) -> Result<ScanResult, ScanError> {
        let ticker = if progress.is_some() {
            tick(self.opts.progress_interval)
        } else {
            never()
        };
        let result = self.drive(&ticker, &mut progress);
        // From here on no job of this scan does any more work, and any result
        // still in flight is discarded when `self.rx` is dropped.
        self.shared.closed.store(true, Ordering::SeqCst);
        let interrupted = result?;
        if let Some(cb) = progress.as_mut() {
            let mut p = self.snapshot();
            p.done = true;
            cb(&p);
        }
        Ok(self.finish(interrupted))
    }

    /// Returns whether the scan was interrupted with work outstanding.
    fn drive(
        &mut self,
        ticker: &Receiver<Instant>,
        progress: &mut Option<&mut dyn FnMut(&Progress)>,
    ) -> Result<bool, ScanError> {
        loop {
            if self.cancel.is_cancelled() {
                return Ok(!self.idle() || !self.nested.is_empty() || self.roots_pending > 0);
            }
            self.dispatch()?;
            if self.idle() && self.roots_pending == 0 {
                if !self.seed_unbound_nested()? {
                    return Ok(false);
                }
                continue; // seeds were added
            }
            let retry = if self.starved {
                after(Duration::from_millis(2))
            } else {
                never()
            };
            let waiter = self.cancel.waiter().clone();
            select! {
                recv(self.rx) -> m => {
                    if let Ok(msg) = m {
                        self.handle(msg)?;
                    }
                }
                recv(waiter) -> _ => {}
                recv(ticker) -> _ => {
                    if let Some(cb) = progress.as_mut() {
                        let p = self.snapshot();
                        cb(&p);
                    }
                }
                recv(retry) -> _ => {}
            }
        }
    }

    fn idle(&self) -> bool {
        self.outstanding == 0 && self.frontier.is_empty() && self.outbox.is_empty()
    }

    /// Hands work to the pool without ever blocking: at most
    /// `workers × OUTSTANDING_PER_WORKER` jobs of this scan are outstanding,
    /// and the pool queue is bounded.
    ///
    /// Keeping one job queued per worker means a worker that finishes a
    /// directory starts the next one immediately instead of waiting for the
    /// coordinator to process its listing (with `outstanding ≤ workers`, a
    /// single-worker scan of 224k entries was 25% slower than the Go
    /// prototype). Queued jobs hold a path, not a descriptor: descriptors are
    /// opened when a job runs, so they stay bounded by the number of threads.
    fn dispatch(&mut self) -> Result<(), ScanError> {
        self.starved = false;
        while self.outstanding < self.workers * OUTSTANDING_PER_WORKER {
            let (job, root_dev) = if let Some(j) = self.outbox.pop_front() {
                j
            } else if let Some(p) = self.frontier.pop() {
                let path = self.b.path(p.node);
                let expect = self.b.file_id(p.node);
                (
                    Job {
                        scan: self.shared.clone(),
                        kind: JobKind::Dir {
                            node: p.node,
                            path,
                            expect,
                        },
                    },
                    p.root_dev,
                )
            } else {
                break;
            };
            let dir_node = match &job.kind {
                JobKind::Dir { node, .. } => Some(*node),
                JobKind::Root { .. } => None,
            };
            match self.jobs.try_send(job) {
                Ok(()) => {
                    self.outstanding += 1;
                    if let Some(n) = dir_node {
                        self.inflight.insert(n, (Instant::now(), root_dev));
                        self.last_dispatched = Some(n);
                    }
                }
                Err(TrySendError::Full(job)) => {
                    // The pool is busy (possibly with reads of a cancelled
                    // scan still blocked in the kernel): retry shortly.
                    self.outbox.push_front((job, root_dev));
                    self.starved = true;
                    break;
                }
                Err(TrySendError::Disconnected(_)) => return Err(ScanError::PoolClosed),
            }
        }
        Ok(())
    }

    fn handle(&mut self, msg: Msg) -> Result<(), ScanError> {
        self.outstanding = self.outstanding.saturating_sub(1);
        match msg {
            Msg::Root {
                idx,
                result,
                ancestors,
            } => {
                let r = &mut self.roots[idx];
                if r.answered {
                    return Ok(());
                }
                r.answered = true;
                match result {
                    Ok(res) => r.resolved = Some(res),
                    Err(e) => r.error = Some(e),
                }
                r.ancestors = ancestors;
                self.roots_pending -= 1;
                if self.roots_pending == 0 {
                    self.classify_roots()?;
                }
                Ok(())
            }
            Msg::Dir {
                node,
                listing,
                error,
                opened,
            } => self.commit_dir(node, listing, error, opened),
        }
    }

    /// Duplicate and nested roots are decided by file identity only, which
    /// is correct for case-insensitive names, Unicode normalisation variants
    /// and firmlink aliases alike.
    fn classify_roots(&mut self) -> Result<(), ScanError> {
        let mut primary: HashMap<FileId, usize> = HashMap::new();
        for idx in 0..self.roots.len() {
            let Some(res) = &self.roots[idx].resolved else {
                continue;
            };
            let id = res.meta.id();
            match primary.get(&id) {
                Some(&p) => self.roots[idx].dup_of = Some(p),
                None => {
                    primary.insert(id, idx);
                }
            }
        }
        for idx in 0..self.roots.len() {
            let r = &self.roots[idx];
            let Some(res) = &r.resolved else { continue };
            if r.dup_of.is_some() {
                continue;
            }
            let id = res.meta.id();
            let inside_other = r
                .ancestors
                .iter()
                .any(|a| *a != id && primary.contains_key(a));
            if inside_other {
                self.nested.insert(id, idx);
            } else {
                self.add_root_tree(idx)?;
            }
        }
        Ok(())
    }

    fn add_root_tree(&mut self, idx: usize) -> Result<(), ScanError> {
        let res = self.roots[idx].resolved.clone().expect("resolved root");
        let m = res.meta;
        let state = if m.kind == Kind::Dir {
            State::NotScanned
        } else {
            State::Scanned
        };
        let id = self
            .b
            .add_tree(res.path.as_os_str().as_encoded_bytes(), &m, state)?;
        if m.kind == Kind::Dir {
            self.visited.insert(m.id());
            self.frontier.push(Pending {
                node: id,
                root_dev: m.dev,
            });
        }
        if m.kind == Kind::Symlink {
            let issue = Issue {
                op: IssueOp::Resolve,
                err: FsError {
                    sys: SysOp::Lstat,
                    class: ErrClass::SymlinkNotFollowed,
                    errno: 0,
                },
                warning: true,
            };
            self.b.add_issue(id, issue);
        }
        let r = &mut self.roots[idx];
        r.node = Some(id);
        r.status = Some(RootStatus::Scanned);
        Ok(())
    }

    /// Nested roots the covering traversal did not reach (inside an excluded,
    /// other-filesystem, unreadable or changed location) get trees of their
    /// own. Only the outermost of them are seeded; inner ones are bound when
    /// that traversal reaches them. Returns whether anything was seeded.
    fn seed_unbound_nested(&mut self) -> Result<bool, ScanError> {
        if self.nested.is_empty() {
            return Ok(false);
        }
        let unbound: HashSet<FileId> = self.nested.keys().copied().collect();
        let mut seeds: Vec<usize> = self
            .nested
            .iter()
            .filter(|(id, idx)| {
                !self.roots[**idx]
                    .ancestors
                    .iter()
                    .any(|a| a != *id && unbound.contains(a))
            })
            .map(|(_, idx)| *idx)
            .collect();
        seeds.sort_unstable();
        if seeds.is_empty() {
            // Cannot happen for a tree-shaped namespace; never loop forever.
            seeds = self.nested.values().copied().collect();
            seeds.sort_unstable();
        }
        for idx in seeds {
            let id = self.roots[idx]
                .resolved
                .as_ref()
                .expect("resolved")
                .meta
                .id();
            self.nested.remove(&id);
            self.add_root_tree(idx)?;
        }
        Ok(true)
    }

    /// Commits one directory listing and admits its subdirectories, as one
    /// single-threaded step.
    fn commit_dir(
        &mut self,
        node: NodeId,
        mut listing: crate::platform::Listing,
        error: Option<FsError>,
        opened: bool,
    ) -> Result<(), ScanError> {
        let Some((_, root_dev)) = self.inflight.remove(&node) else {
            // Not dispatched by this scan: impossible by construction.
            return Ok(());
        };
        self.dirs_read += 1;
        if !opened {
            let err = error.unwrap_or_else(super::pool::internal_error);
            self.b.set_state(node, State::Unreadable);
            self.b.add_issue(
                node,
                Issue {
                    op: IssueOp::Readdir,
                    err,
                    warning: false,
                },
            );
            self.errors += 1;
            return Ok(());
        }

        listing.sort_by_name();
        let need_path = self.opts.exclude.needs_path();
        if need_path {
            self.path_buf.clear();
            self.b.path_bytes(node, &mut self.path_buf);
        }
        self.decisions.clear();
        let cross = self.opts.cross_devices;
        for (i, e) in listing.entries().iter().enumerate() {
            let name = listing.name(e);
            if let Some(err) = e.error {
                if err.class == ErrClass::Vanished {
                    // Removed between readdir and lstat: it no longer exists.
                    self.b.add_issue(
                        node,
                        Issue {
                            op: IssueOp::Lstat,
                            err,
                            warning: true,
                        },
                    );
                    continue;
                }
                self.errors += 1;
                let issue = Issue {
                    op: IssueOp::Lstat,
                    err,
                    warning: false,
                };
                self.decisions.push(Decision {
                    entry: i,
                    state: State::Unreadable,
                    issue: Some(issue),
                });
                continue;
            }
            let m: &Meta = &e.meta;
            let full = if need_path {
                self.full_buf.clear();
                self.full_buf.extend_from_slice(&self.path_buf);
                if self.full_buf.last() != Some(&b'/') {
                    self.full_buf.push(b'/');
                }
                self.full_buf.extend_from_slice(name);
                Some(self.full_buf.as_slice())
            } else {
                None
            };
            let mut issue = None;
            let state = if self.opts.exclude.is_excluded(name, full) {
                State::Excluded
            } else if m.kind == Kind::Dir {
                if !cross && (m.mount_point || m.dev != root_dev) {
                    State::OtherFs
                } else if !self.visited.insert(m.id()) {
                    issue = Some(Issue {
                        op: IssueOp::Readdir,
                        err: FsError {
                            sys: SysOp::Identity,
                            class: ErrClass::Changed,
                            errno: 0,
                        },
                        warning: true,
                    });
                    State::AlreadyVisited
                } else {
                    State::NotScanned // pending until its own listing is committed
                }
            } else {
                State::Scanned
            };
            self.decisions.push(Decision {
                entry: i,
                state,
                issue,
            });
        }

        let entries = listing.entries();
        let first = self.b.add_children(
            node,
            self.decisions.iter().map(|d| {
                let e = &entries[d.entry];
                ChildSpec {
                    name: listing.name(e),
                    meta: if e.error.is_none() {
                        Some(&e.meta)
                    } else {
                        None
                    },
                    kind: e.meta.kind,
                    state: d.state,
                }
            }),
        )?;
        for (k, d) in self.decisions.iter().enumerate() {
            let id = NodeId(first.0 + k as u32);
            let e = &entries[d.entry];
            if let Some(issue) = d.issue {
                self.b.add_issue(id, issue);
            }
            if e.error.is_none() {
                self.allocated += e.meta.allocated;
                if d.state == State::NotScanned {
                    self.frontier.push(Pending { node: id, root_dev });
                }
                if !d.state.skipped()
                    && !self.nested.is_empty()
                    && let Some(idx) = self.nested.remove(&e.meta.id())
                {
                    let r = &mut self.roots[idx];
                    r.node = Some(id);
                    r.status = Some(RootStatus::Covered);
                }
            }
        }
        self.entries += self.decisions.len() as u64;

        match error {
            Some(err) => {
                self.b.set_state(node, State::Unreadable);
                self.b.add_issue(
                    node,
                    Issue {
                        op: IssueOp::Readdir,
                        err,
                        warning: false,
                    },
                );
                self.errors += 1;
            }
            None => self.b.set_state(node, State::Scanned),
        }
        Ok(())
    }

    fn snapshot(&self) -> Progress {
        let now = Instant::now();
        let mut stalled: Vec<Stall> = self
            .inflight
            .iter()
            .filter_map(|(n, (since, _))| {
                let waiting = now.duration_since(*since);
                (waiting >= self.opts.stall_threshold).then(|| Stall {
                    path: self.b.path(*n),
                    waiting,
                })
            })
            .collect();
        stalled.sort_by(|a, b| b.waiting.cmp(&a.waiting).then_with(|| a.path.cmp(&b.path)));
        Progress {
            entries: self.entries,
            dirs_read: self.dirs_read,
            errors: self.errors,
            allocated: self.allocated,
            in_flight: self.inflight.len(),
            queued: self.frontier.len() + self.outbox.len(),
            current: self.last_dispatched.map(|n| self.b.path(n)),
            stalled,
            elapsed: self.start.elapsed(),
            done: false,
        }
    }

    fn finish(self, interrupted: bool) -> ScanResult {
        let Coordinator {
            roots,
            b,
            opts,
            workers,
            start,
            started,
            ..
        } = self;
        let mut records: Vec<RootRecord> = Vec::with_capacity(roots.len());
        for r in &roots {
            let lexical = absolute_lexical(&r.requested);
            let rec = if let Some(err) = r.error {
                let status = if err.class == ErrClass::Vanished {
                    RootStatus::Missing
                } else {
                    RootStatus::Inaccessible
                };
                RootRecord {
                    requested: r.requested.clone(),
                    path: Some(lexical),
                    status,
                    node: None,
                    issue: Some(Issue {
                        op: IssueOp::Resolve,
                        err,
                        warning: false,
                    }),
                }
            } else if let Some(res) = &r.resolved {
                let (status, node) = match r.dup_of {
                    Some(p) => (RootStatus::Duplicate, roots[p].node),
                    None => match (r.status, r.node) {
                        (Some(s), Some(n)) => (s, Some(n)),
                        _ => (RootStatus::NotScanned, None),
                    },
                };
                // A duplicate of a root that was itself never reached.
                let status = if node.is_none() {
                    RootStatus::NotScanned
                } else {
                    status
                };
                RootRecord {
                    requested: r.requested.clone(),
                    path: Some(res.path.clone()),
                    status,
                    node,
                    issue: None,
                }
            } else {
                RootRecord {
                    requested: r.requested.clone(),
                    path: Some(lexical),
                    status: RootStatus::NotScanned,
                    node: None,
                    issue: None,
                }
            };
            records.push(rec);
        }
        let info = ScanInfo {
            started,
            duration: start.elapsed(),
            interrupted,
            workers,
            cross_devices: opts.cross_devices,
            exclude: opts.exclude.patterns().to_vec(),
            finalize: Duration::ZERO,
        };
        b.finish(records, info)
    }
}

/// `path` made absolute without touching the filesystem (for reporting roots
/// that could not be resolved).
fn absolute_lexical(path: &Path) -> PathBuf {
    if path.is_absolute() {
        return path.to_path_buf();
    }
    match std::env::current_dir() {
        Ok(cwd) => cwd.join(path),
        Err(_) => path.to_path_buf(),
    }
}
