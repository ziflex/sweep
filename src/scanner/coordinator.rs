//! The scan coordinator: the only owner of a scan's construction state.

use super::pool::{Job, JobKind, Msg, ScanShared};
use super::{CancelToken, Phase, Progress, ScanError, ScanOptions, Stall};
use crate::platform::{ErrClass, FileId, FsError, Kind, Meta, Resolved, SpecialEvidence, SysOp};
use crate::storage::{
    AllocId, ChildSpec, Issue, IssueOp, NodeId, RootRecord, RootStatus, ScanBuilder, ScanInfo,
    ScanResult, State,
};
use crossbeam_channel::{Receiver, Sender, TrySendError, after, never, select, tick, unbounded};
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime};

/// Jobs of one scan that may be outstanding per pool thread: one running and
/// one queued (see [`Coordinator::dispatch`]).
const OUTSTANDING_PER_WORKER: usize = 2;

/// How long one poll for the next listing may last (see [`ListingPoll`]).
const POLL_LIMIT: Duration = Duration::from_micros(50);

/// Most waits in a row that go without a poll after failed ones.
const MAX_SKIPPED_POLLS: u32 = 512;

/// Brief polling before the coordinator blocks for the next listing, for
/// providers that ask for it ([`crate::platform::Provider::POLL_LISTINGS`]).
///
/// Reading a small cached directory takes about 10 µs, and blocking and
/// waking a thread can cost several times that. A poll that sees the listing
/// arrive saves both.
///
/// A poll only wastes time when the listing cannot arrive soon: the worker
/// shares this thread's CPU, or the directory is large or slow. Each failed
/// poll therefore doubles the number of waits that skip polling, up to
/// [`MAX_SKIPPED_POLLS`], and the next success resets it. It spins instead
/// of yielding because on a busy machine one yield can give up a time slice
/// of several milliseconds. Measurements are in docs/performance.md.
#[derive(Debug, Default)]
struct ListingPoll {
    /// Waits left that go without a poll.
    skip: u32,
    /// Waits to skip after the latest failed poll; 0 after a success.
    penalty: u32,
}

impl ListingPoll {
    /// Returns once `ready` holds, [`POLL_LIMIT`] has passed or this wait is
    /// one to skip.
    fn wait(&mut self, ready: impl Fn() -> bool) {
        if ready() {
            return;
        }

        if self.skip > 0 {
            self.skip -= 1;
            return;
        }

        let start = Instant::now();

        loop {
            std::hint::spin_loop();

            if ready() {
                self.penalty = 0;
                return;
            }

            if start.elapsed() >= POLL_LIMIT {
                break;
            }
        }

        self.penalty = (self.penalty * 2).clamp(1, MAX_SKIPPED_POLLS);
        self.skip = self.penalty;
    }
}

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
    special: SpecialEvidence,
    error: Option<FsError>,
    ancestors: Vec<super::pool::Ancestor>,
    parent_mount: Option<u64>,
    parent_mode: Option<u16>,
    dup_of: Option<usize>,
    status: Option<RootStatus>,
    node: Option<NodeId>,
}

impl RootState {
    fn parent_ids(&self) -> impl ExactSizeIterator<Item = AllocId> {
        self.ancestors.iter().map(|a| AllocId {
            dev: a.id.dev,
            ino: a.id.ino,
            btime: a.btime,
        })
    }
}

/// Namespace-entry identity of a requested root: what makes two requests
/// "the same entry" (see docs/architecture.md, *Identities*).
///
/// * A directory is identified by `(dev, ino)`, which is also its traversal
///   identity: case and normalisation aliases and firmlinks collapse.
/// * A non-directory is identified by its parent directory's identity and
///   its stored name. Distinct hard links (same inode) are distinct entries;
///   their shared allocation is deduplicated separately, by allocation
///   identity, in `ScanBuilder::finish`.
/// * `Path` is the fallback when the parent could not be examined.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum EntryKey {
    Dir(FileId),
    Entry { parent: FileId, name: Box<[u8]> },
    Path(Box<[u8]>),
}

impl EntryKey {
    fn of(res: &Resolved) -> EntryKey {
        if res.meta.kind == Kind::Dir {
            return EntryKey::Dir(res.meta.id());
        }
        match (res.parent, &res.name) {
            (Some(parent), Some(name)) => EntryKey::Entry {
                parent,
                name: name.clone().into_boxed_slice(),
            },
            _ => EntryKey::Path(res.path.as_os_str().as_encoded_bytes().into()),
        }
    }
}

/// Unbound nested non-directory roots of one directory: (stored name, root
/// index).
type NestedFiles = Vec<(Box<[u8]>, usize)>;

/// What the coordinator decided for one listed entry.
#[derive(Debug, Clone, Copy)]
struct Decision {
    entry: usize,
    state: State,
    issue: Option<Issue>,
}

pub(crate) struct Coordinator<'a> {
    opts: &'a ScanOptions,
    pub(super) previewed: bool,
    cancel: CancelToken,
    workers: usize,
    jobs: &'a Sender<Job>,
    shared: Arc<ScanShared>,
    rx: Receiver<Msg>,
    b: ScanBuilder,
    roots: Vec<RootState>,
    roots_pending: usize,
    /// Requested names by parent, independent of traversal and coverage.
    root_names: HashMap<FileId, HashMap<Box<[u8]>, usize>>,
    /// Unbound nested directory roots, by directory identity.
    nested_dirs: HashMap<FileId, usize>,
    /// Unbound nested non-directory roots: parent directory identity →
    /// (stored name, root index). Looked up once per committed directory.
    nested_files: HashMap<FileId, NestedFiles>,
    /// Every directory admitted for reading, by identity, with the node
    /// that reads it. A requested root replaces an earlier claim.
    visited: HashMap<FileId, NodeId>,
    /// Directories skipped because their identity was already claimed.
    /// Settled in [`Coordinator::settle_aliases`].
    aliases: Vec<(NodeId, FileId)>,
    frontier: Vec<Pending>,
    /// Jobs built but not yet accepted by the (bounded) pool queue.
    outbox: VecDeque<(Job, u64)>,
    inflight: HashMap<NodeId, (Instant, u64)>,
    /// Root resolutions the pool accepted, by root index, since when.
    resolving: HashMap<usize, Instant>,
    outstanding: usize,
    starved: bool,
    /// Since when the pool has refused the job at the front of the outbox.
    refused: Option<Instant>,
    /// Absent when the provider does not ask for polling.
    poll: Option<ListingPoll>,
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
        poll_listings: bool,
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
                special: SpecialEvidence::None,
                error: None,
                ancestors: Vec::new(),
                parent_mount: None,
                parent_mode: None,
                dup_of: None,
                status: None,
                node: None,
            });
        }
        Coordinator {
            opts,
            previewed: false,
            cancel,
            workers,
            jobs,
            shared,
            rx,
            b: ScanBuilder::new(),
            roots_pending: roots.len(),
            roots,
            root_names: HashMap::new(),
            nested_dirs: HashMap::new(),
            nested_files: HashMap::new(),
            visited: HashMap::new(),
            aliases: Vec::new(),
            frontier: Vec::new(),
            outbox,
            inflight: HashMap::new(),
            resolving: HashMap::new(),
            outstanding: 0,
            starved: false,
            refused: None,
            poll: poll_listings.then(ListingPoll::default),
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
        // Finalization is bounded CPU work over the arena and always runs to
        // completion, also when cancellation arrives meanwhile: the only
        // coherent partial result is a finalized one. `done` is reported
        // only once the result exists.
        let mut last = None;
        if let Some(cb) = progress.as_mut() {
            let mut p = self.snapshot();
            p.phase = Phase::Finalizing;
            cb(&p);
            last = Some(p);
        }
        let start = self.start;
        let res = self.finish(interrupted);
        if let (Some(cb), Some(mut p)) = (progress.as_mut(), last) {
            p.phase = Phase::Complete;
            p.done = true;
            p.elapsed = start.elapsed();
            cb(&p);
        }
        Ok(res)
    }

    /// Returns whether the scan was interrupted with work outstanding.
    fn drive(
        &mut self,
        ticker: &Receiver<Instant>,
        progress: &mut Option<&mut dyn FnMut(&Progress)>,
    ) -> Result<bool, ScanError> {
        loop {
            if self.cancel.is_cancelled() {
                return Ok(!self.idle() || self.has_nested() || self.roots_pending > 0);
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

            // Only looks: `select!` still receives every event, so progress
            // ticks and cancellation keep their turn.
            if let Some(poll) = &mut self.poll {
                poll.wait(|| !self.rx.is_empty() || self.cancel.is_cancelled());
            }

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

    fn has_nested(&self) -> bool {
        !self.nested_dirs.is_empty() || !self.nested_files.is_empty()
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

            let (dir_node, root) = match &job.kind {
                JobKind::Dir { node, .. } => (Some(*node), None),
                JobKind::Root { idx, .. } => (None, Some(*idx)),
                JobKind::Task(_) => (None, None),
            };
            match self.jobs.try_send(job) {
                Ok(()) => {
                    self.outstanding += 1;
                    self.refused = None;

                    if let Some(n) = dir_node {
                        self.inflight.insert(n, (Instant::now(), root_dev));
                        self.last_dispatched = Some(n);
                    }

                    if let Some(idx) = root {
                        self.resolving.insert(idx, Instant::now());
                    }
                }
                Err(TrySendError::Full(job)) => {
                    // The pool is busy (possibly with reads of a cancelled
                    // scan still blocked in the kernel): retry shortly.
                    self.outbox.push_front((job, root_dev));
                    self.starved = true;
                    self.refused.get_or_insert_with(Instant::now);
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
                evidence,
                ancestors,
                parent_mode,
            } => {
                self.resolving.remove(&idx);
                let r = &mut self.roots[idx];
                if r.answered {
                    return Ok(());
                }
                r.answered = true;
                self.b.displaced.extend(evidence.displaced);

                match result {
                    Ok(root) => {
                        r.resolved = Some(root);
                        r.special = evidence.special;
                    }
                    Err(e) => r.error = Some(e),
                }
                r.ancestors = ancestors;
                r.parent_mount = evidence.parent_mount;
                r.parent_mode = parent_mode;
                self.roots_pending -= 1;
                if self.roots_pending == 0 {
                    self.classify_roots()?;
                }
                Ok(())
            }
            Msg::Dir {
                node,
                listing,
                mount,
                error,
                opened,
            } => self.commit_dir(node, listing, mount, error, opened),
        }
    }

    // Even a directory and a non-directory can be conflicting observations
    // of the same name. The normal duplicate key deliberately separates them.
    fn index_root_names(&mut self) {
        if self.roots.len() < 2 {
            return;
        }

        for i in 0..self.roots.len() {
            let Some(root) = &self.roots[i].resolved else {
                continue;
            };
            let (Some(parent), Some(name)) = (root.parent, &root.name) else {
                continue;
            };
            let names = self.root_names.entry(parent).or_default();

            if let Some(&first) = names.get(name.as_slice()) {
                let prior = &self.roots[first];

                if let Some(original) = &prior.resolved {
                    let special =
                        prior
                            .special
                            .reconcile(&original.meta, self.roots[i].special, &root.meta);
                    self.roots[first].special = special;
                    self.roots[i].special = special;
                }
            } else {
                names.insert(name.clone().into_boxed_slice(), i);
            }
        }
    }

    /// Duplicate roots are decided by namespace-entry identity
    /// ([`EntryKey`]), nesting by the directory identities of ancestors.
    /// Neither depends on the spelling of a path, so case-insensitive names,
    /// Unicode normalisation variants and firmlink aliases are recognised,
    /// while distinct hard links stay distinct roots.
    fn classify_roots(&mut self) -> Result<(), ScanError> {
        // Resolution may canonicalize a linked ancestor. Compare native spellings
        // here, where all resolutions are final and no listing has been admitted.
        if self.previewed {
            let paths = self.roots.iter().map(|r| {
                r.resolved
                    .as_ref()
                    .map_or(&r.requested, |entry| &entry.path)
            });

            if !paths.clone().map(|p| p.as_os_str()).eq(self
                .opts
                .roots
                .iter()
                .map(|p| p.as_os_str()))
            {
                return Err(ScanError::LocationsChanged(paths.cloned().collect()));
            }
        }

        self.index_root_names();
        let mut primary: HashMap<EntryKey, usize> = HashMap::new();
        for idx in 0..self.roots.len() {
            let Some(res) = &self.roots[idx].resolved else {
                continue;
            };
            let key = EntryKey::of(res);
            match primary.get(&key) {
                Some(&p) => self.roots[idx].dup_of = Some(p),
                None => {
                    primary.insert(key, idx);
                }
            }
        }
        let primary_dirs: HashSet<FileId> = primary
            .keys()
            .filter_map(|k| match k {
                EntryKey::Dir(id) => Some(*id),
                _ => None,
            })
            .collect();
        for idx in 0..self.roots.len() {
            let r = &self.roots[idx];
            let Some(res) = &r.resolved else { continue };
            if r.dup_of.is_some() {
                continue;
            }
            let own = (res.meta.kind == Kind::Dir).then(|| res.meta.id());
            let inside_other = r
                .ancestors
                .iter()
                .any(|a| Some(a.id) != own && primary_dirs.contains(&a.id));

            if !inside_other {
                self.add_root_tree(idx)?;
                continue;
            }
            match (res.meta.kind, res.parent, &res.name) {
                (Kind::Dir, _, _) => {
                    self.nested_dirs.insert(res.meta.id(), idx);
                }
                (_, Some(parent), Some(name)) => {
                    let name = name.clone().into_boxed_slice();
                    self.nested_files
                        .entry(parent)
                        .or_default()
                        .push((name, idx));
                }
                // Cannot be matched to a listing entry: its own tree (its
                // allocation is still deduplicated by allocation identity).
                _ => self.add_root_tree(idx)?,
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
        self.b.record_special(id, self.roots[idx].special);

        // A tree root has no arena parent. Retain only a complete, consistent
        // chain from resolution, never fill gaps with a later observation.
        let parents = &self.roots[idx].ancestors;
        if parents.len() == res.path.ancestors().skip(1).count()
            && parents.first().map(|a| a.id) == res.parent
        {
            if let Some(mount) = self.roots[idx].parent_mount {
                self.b.root_parent_mounts.insert(id, mount);
            }

            if let Some(mode) = self.roots[idx].parent_mode {
                self.b.record_root_parent_mode(id, mode);
            }

            self.b
                .root_parents
                .insert(id, self.roots[idx].parent_ids().collect());

            // Evidence for manual removal only: which of those zero
            // creation times the provider reported as the epoch.
            if parents.iter().any(|a| a.epoch) {
                self.b
                    .root_parent_epochs
                    .insert(id, parents.iter().map(|a| a.epoch).collect());
            }
        }
        if m.kind == Kind::Dir {
            self.visited.insert(m.id(), id);

            // A directly requested directory can become a pipe or socket before its
            // covering listing. Do not schedule an open on that stale name.
            if self.roots[idx].special == SpecialEvidence::Unverified {
                self.directory_error(id, FsError::identity_changed());
            } else {
                self.frontier.push(Pending {
                    node: id,
                    root_dev: m.dev,
                });
            }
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
    /// other-filesystem, unreadable or changed location, or renamed during
    /// the scan) get trees of their own. Only the outermost of them are
    /// seeded; inner ones are bound when that traversal reaches them.
    /// Returns whether anything was seeded.
    fn seed_unbound_nested(&mut self) -> Result<bool, ScanError> {
        if !self.has_nested() {
            return Ok(false);
        }
        let unbound: HashSet<FileId> = self.nested_dirs.keys().copied().collect();
        let outermost = |idx: usize, own: Option<FileId>| {
            !self.roots[idx]
                .ancestors
                .iter()
                .any(|a| Some(a.id) != own && unbound.contains(&a.id))
        };
        let mut seeds: Vec<usize> = self
            .nested_dirs
            .iter()
            .filter(|(id, idx)| outermost(**idx, Some(**id)))
            .map(|(_, idx)| *idx)
            .chain(
                self.nested_files
                    .values()
                    .flatten()
                    .filter(|(_, idx)| outermost(*idx, None))
                    .map(|(_, idx)| *idx),
            )
            .collect();
        if seeds.is_empty() {
            // Cannot happen for a tree-shaped namespace; never loop forever.
            seeds = self
                .nested_dirs
                .values()
                .copied()
                .chain(self.nested_files.values().flatten().map(|(_, i)| *i))
                .collect();
        }
        seeds.sort_unstable();
        for &idx in &seeds {
            self.nested_dirs.retain(|_, i| *i != idx);
        }
        for list in self.nested_files.values_mut() {
            list.retain(|(_, i)| seeds.binary_search(i).is_err());
        }
        self.nested_files.retain(|_, list| !list.is_empty());
        for idx in seeds {
            self.add_root_tree(idx)?;
        }
        Ok(true)
    }

    fn directory_error(&mut self, node: NodeId, err: FsError) {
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

    /// Commits one directory listing and admits its subdirectories, as one
    /// single-threaded step.
    fn commit_dir(
        &mut self,
        node: NodeId,
        mut listing: crate::platform::Listing,
        mount: Option<u64>,
        error: Option<FsError>,
        opened: bool,
    ) -> Result<(), ScanError> {
        let Some((_, root_dev)) = self.inflight.remove(&node) else {
            // Not dispatched by this scan: impossible by construction.
            return Ok(());
        };
        self.dirs_read += 1;
        if !opened {
            self.directory_error(node, error.unwrap_or_else(super::pool::internal_error));
            return Ok(());
        }

        if let Some(mount) = mount {
            self.b.directory_mounts.push((node, mount));
        }

        if !listing.displaced.is_empty() {
            self.b
                .displaced
                .extend(std::mem::take(&mut listing.displaced));
        }

        listing.sort_by_name();

        // A skipped row still observes the name. Check it even if we will
        // later seed the requested root separately or the type has changed.
        let requested = if self.root_names.is_empty() {
            None
        } else {
            self.root_names.remove(&self.b.file_id(node))
        };

        if let Some(names) = &requested {
            for (name, &idx) in names {
                let root = &mut self.roots[idx];

                if let Some(res) = &root.resolved {
                    root.special =
                        listing.reconcile_root(name, &res.meta, root.special, error.is_none());

                    if let Some(id) = root.node {
                        self.b.record_special(id, root.special);
                    }
                }
            }
        }

        let need_path = self.opts.exclude.needs_path();
        if need_path {
            self.path_buf.clear();
            self.b.path_bytes(node, &mut self.path_buf);
        }
        self.decisions.clear();
        // Nested non-directory roots inside this directory (one lookup per
        // directory, none per entry).
        let mut files_here = if self.nested_files.is_empty() {
            None
        } else {
            self.nested_files.remove(&self.b.file_id(node))
        };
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
                } else if let Entry::Vacant(claim) = self.visited.entry(m.id()) {
                    // The entry has no node yet. The claim names this
                    // directory until the node exists, a few lines below.
                    claim.insert(node);
                    State::NotScanned // pending until its own listing is committed
                } else {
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
                }
            } else if !cross && m.mount_point {
                // A mounted non-directory (a bind-mounted file, a device
                // node mounted over a name) belongs to another mount, like a
                // mount-point directory. Only providers that can tell flag
                // it (Linux mount IDs); Darwin flags directories only.
                State::OtherFs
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
                self.b.record_special(id, e.special);

                // A matching excluded row will be seeded as its own
                // tree. Count the name only once in the private check.
                if d.state == State::Excluded
                    && e.special.identified()
                    && requested
                        .as_ref()
                        .is_some_and(|names| names.contains_key(listing.name(e)))
                {
                    self.b.special_placeholders.insert(id);
                }

                match d.state {
                    State::NotScanned => {
                        self.visited.insert(e.meta.id(), id);
                        self.frontier.push(Pending { node: id, root_dev });
                    }
                    State::AlreadyVisited => self.aliases.push((id, e.meta.id())),
                    _ => {}
                }
                if !d.state.skipped() {
                    self.allocated = self.allocated.saturating_add(e.meta.allocated);

                    let bound = if e.meta.kind == Kind::Dir {
                        if self.nested_dirs.is_empty() {
                            None
                        } else {
                            self.nested_dirs.remove(&e.meta.id())
                        }
                    } else if let Some(list) = files_here.as_mut() {
                        let name = listing.name(e);
                        list.iter()
                            .position(|(n, _)| &**n == name)
                            .map(|p| list.swap_remove(p).1)
                    } else {
                        None
                    };
                    if let Some(idx) = bound {
                        let r = &mut self.roots[idx];
                        r.node = Some(id);
                        r.status = Some(RootStatus::Covered);
                    }
                }
            }
        }
        if let Some(rest) = files_here.filter(|l| !l.is_empty()) {
            // Not found (excluded, unreadable, renamed): seeded later.
            self.nested_files.insert(self.b.file_id(node), rest);
        }
        self.entries += self.decisions.len() as u64;

        match error {
            Some(err) => self.directory_error(node, err),
            None => self.b.set_state(node, State::Scanned),
        }
        Ok(())
    }

    fn snapshot(&self) -> Progress {
        let now = Instant::now();

        let stall = |since: Instant, path: &dyn Fn() -> PathBuf| {
            let waiting = now.duration_since(since);
            (waiting >= self.opts.stall_threshold).then(|| Stall {
                path: path(),
                waiting,
            })
        };

        let reads = self
            .inflight
            .iter()
            .filter_map(|(n, (since, _))| stall(*since, &|| self.b.path(*n)));
        // A root the pool accepted and has not answered waits like a read.
        let roots = self
            .resolving
            .iter()
            .filter_map(|(idx, since)| stall(*since, &|| self.roots[*idx].requested.clone()));
        // So does the next job while every thread and queue slot is taken,
        // for example by reads of a cancelled scan that the kernel holds.
        let refused = self
            .refused
            .zip(self.outbox.front())
            .and_then(|(since, (job, _))| {
                stall(since, &|| match &job.kind {
                    JobKind::Root { path, .. } | JobKind::Dir { path, .. } => path.clone(),
                    JobKind::Task(_) => PathBuf::new(),
                })
            });
        let mut stalled: Vec<Stall> = reads.chain(roots).chain(refused).collect();
        stalled.sort_by(|a, b| b.waiting.cmp(&a.waiting).then_with(|| a.path.cmp(&b.path)));
        Progress {
            phase: if self.roots_pending > 0 {
                Phase::Resolving
            } else {
                Phase::Traversing
            },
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

    /// Decides what a directory skipped as already visited means, once
    /// every read has ended.
    ///
    /// The skip is a policy decision only while the path that claimed the
    /// identity was read: then the contents are counted there. A directory
    /// renamed between discovery and its read is found at its new path,
    /// skipped, and then missing at the old one. Its contents were counted
    /// nowhere, so the new path takes the state of the failed claim and
    /// every total above it becomes a lower bound.
    fn settle_aliases(&mut self) {
        for (alias, identity) in std::mem::take(&mut self.aliases) {
            let claim = self.visited.get(&identity).map(|&node| self.b.state(node));

            let state = match claim {
                Some(State::Scanned) => continue,
                Some(State::Unreadable) => State::Unreadable,
                // Cancelled before the claim was read, or never claimed.
                _ => State::NotScanned,
            };

            self.b.set_state(alias, state);

            if state == State::Unreadable {
                self.b.add_issue(
                    alias,
                    Issue {
                        op: IssueOp::Readdir,
                        err: FsError {
                            sys: SysOp::Identity,
                            class: ErrClass::Changed,
                            errno: 0,
                        },
                        warning: false,
                    },
                );
            }
        }
    }

    fn finish(mut self, interrupted: bool) -> ScanResult {
        self.settle_aliases();

        // Alias settlement is the last use of directory claims. Release
        // them before the builder allocates its traversal order and stats.
        drop(self.visited);

        let Coordinator {
            roots,
            mut b,
            opts,
            workers,
            start,
            started,
            ..
        } = self;
        let mut records: Vec<RootRecord> = Vec::with_capacity(roots.len());
        let mut conflicts = Vec::new();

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
                // A covered or duplicate root may now point to a different
                // allocation. Its original observation still constrains peers.
                if r.special == SpecialEvidence::Unverified && res.meta.kind != Kind::Dir {
                    b.displaced.insert((res.meta.id(), res.meta.btime));
                }

                let (status, node) = match r.dup_of {
                    Some(p) => (RootStatus::Duplicate, roots[p].node),
                    None => match (r.status, r.node) {
                        (Some(s), Some(n)) => (s, Some(n)),
                        _ => (RootStatus::NotScanned, None),
                    },
                };

                if matches!(status, RootStatus::Covered | RootStatus::Duplicate)
                    && let Some(id) = node
                    && let Some(conflict) = b.attached_conflict(id, res, r.parent_ids())
                {
                    conflicts.push((records.len(), conflict));
                }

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
        let mut result = b.finish(records, info);
        result.root_conflicts = conflicts;
        result.home_exclusions = opts.exclude.replay.clone();
        result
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn failed_polls_back_off_until_one_succeeds() {
        let mut poll = ListingPoll::default();
        let mut gaps = Vec::new();
        let mut skipped = 0;

        while gaps.len() < 12 {
            if poll.skip == 0 {
                gaps.push(skipped);
                skipped = 0;
            } else {
                skipped += 1;
            }

            poll.wait(|| false);
        }

        assert_eq!(gaps, [0, 1, 2, 4, 8, 16, 32, 64, 128, 256, 512, 512]);

        // A listing that is already there needs no poll and says nothing
        // about whether polling would pay off.
        let skip = poll.skip;
        poll.wait(|| true);
        assert_eq!((poll.skip, poll.penalty), (skip, MAX_SKIPPED_POLLS));

        // Skipped waits look once. The next poll sees the listing arrive.
        for _ in 0..skip {
            let looks = Cell::new(0);
            poll.wait(|| {
                looks.set(looks.get() + 1);
                false
            });
            assert_eq!(looks.get(), 1);
        }

        let looks = Cell::new(0);
        poll.wait(|| {
            looks.set(looks.get() + 1);
            looks.get() == 2
        });
        assert_eq!((poll.skip, poll.penalty), (0, 0));
    }

    #[test]
    fn changed_preview_stops_before_the_first_listing() {
        use crate::scanner::{Engine, ScanError, ScanOptions};
        use crate::testkit::MemFs;
        use std::sync::Arc;

        for workers in [1, 4] {
            let fs = Arc::new(MemFs::new());
            fs.mkdir_all("/desktop")
                .file("/resolved/apps/tool", 7, 8)
                .symlink("/alias", "/resolved");
            let engine = Arc::new(Engine::new(fs.clone(), workers));
            let opts = ScanOptions::new(vec!["/desktop".into(), "/alias/apps".into()]);
            let changed = engine.spawn_with_preview(opts, true).join();
            let Err(ScanError::LocationsChanged(paths)) = changed else {
                panic!("expected revised preview");
            };
            assert_eq!(paths[0].as_os_str(), "/desktop");
            assert_eq!(paths[1].as_os_str(), "/resolved/apps");
            assert!(fs.opened().is_empty());
            let result = engine
                .spawn_with_preview(ScanOptions::new(paths), true)
                .join()
                .unwrap();
            assert_eq!(result.totals().allocated, 8);
            assert_eq!(fs.opened().len(), 2);
        }
    }

    /// The chain above a root keeps, per directory, whether the provider
    /// reported its zero creation time as the epoch. A zero it did not
    /// report and a later creation time never carry that record.
    #[test]
    fn roots_record_which_ancestors_reported_the_epoch() {
        use crate::scanner::{CancelToken, Engine, ScanOptions};
        use crate::testkit::MemFs;
        use std::sync::Arc;

        let fs = Arc::new(MemFs::new());
        fs.file("/a/b/c/f", 1, 1)
            .reported_epoch("/a/b")
            .set_btime("/a", 0);

        for workers in [1, 4] {
            let scan = Engine::new(fs.clone(), workers)
                .scan(
                    &ScanOptions::new(vec!["/a/b/c".into()]),
                    &CancelToken::new(),
                    None,
                )
                .unwrap();
            let tree = scan.trees()[0];
            let chain = scan.root_parents(tree).unwrap();
            let weak: Vec<bool> = chain.iter().map(crate::storage::AllocId::weak).collect();
            let recorded: Vec<bool> = (0..chain.len() + 1)
                .map(|depth| scan.root_parent_epoch(tree, depth))
                .collect();

            // `/a/b` reported the epoch, `/a` reported nothing, `/` is later.
            assert_eq!(weak, [true, true, false], "{workers} workers");
            assert_eq!(recorded, [true, false, false, false], "{workers} workers");
        }
    }
}
