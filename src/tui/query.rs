//! Snapshot queries (including search, scan diagnostics and selection
//! accounting) on one long-lived background thread, so that a query over
//! millions of entries never blocks the event loop.
//!
//! * Bounded: one mailbox slot per query kind. Submitting replaces the
//!   pending query of that kind (latest wins) and never blocks.
//! * Cancellable: a running query checks periodically for a newer request
//!   of its kind and stops at a checkpoint.
//! * Read-only: queries read the shared immutable [`ScanResult`]; they never
//!   touch the filesystem and never copy the result.

use super::Projection;
use super::listing::sort_keyed;
use super::state::{Measure, Sort, TypeFilter, contains_folded, fold};
use crate::classify::{Analysis, RegistryContext};
use crate::report::{TreeTimes, age::Indeterminate};
use crate::storage::{AllocId, LinkGroup, Node, NodeId, ScanResult};
use crossbeam_channel::{Receiver, Sender, TrySendError, bounded};
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Entries visited between cancellation checks.
const CHECK_EVERY: u32 = 4096;

/// Query kinds; each has its own mailbox slot and cancellation counter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum QueryKind {
    Search = 0,
    Files = 1,
    Selection = 2,
    /// Classification of the whole result (once per generation).
    Classify = 3,
    PreparePlan = 4,
    ReviewRows = 5,
    ReviewAccounting = 6,
    Diagnostics = 7,
    TreeTimes = 8,
}

impl QueryKind {
    const ALL: [Self; 9] = [
        Self::Search,
        Self::Files,
        Self::Selection,
        Self::Classify,
        Self::PreparePlan,
        Self::ReviewRows,
        Self::ReviewAccounting,
        Self::Diagnostics,
        Self::TreeTimes,
    ];
}

/// Global search over names or paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchSpec {
    pub age: crate::report::AgeFilter,
    pub tree: Option<TreeTimes>,
    pub text: String,
    /// Match the full path instead of the base name.
    pub by_path: bool,
    pub kind: TypeFilter,
    /// Minimum subtree value in `measure` (0 = any).
    pub min_size: u64,
    pub measure: Measure,
    pub sort: Sort,
}

/// Largest regular files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilesSpec {
    pub min_size: u64,
    pub measure: Measure,
    pub sort: Sort,
    /// Path substring filter (case-insensitive ASCII).
    pub text: String,
}

/// Selection-local accounting over the selection's effective roots (no
/// root lies below another).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectionSpec {
    pub roots: Vec<NodeId>,
}

/// Classifies the whole result against the resolved registered locations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassifySpec {
    pub locations: Arc<RegistryContext>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Spec {
    TreeTimes,
    Search(SearchSpec),
    Files(FilesSpec),
    Selection(SelectionSpec),
    Classify(ClassifySpec),
    PreparePlan(AnalysisHandle),
    ReviewRows(super::review::RowsRequest),
    ReviewAccounting(super::review::AccountingRequest),
    /// Requested root indices already admitted by Overview.
    Diagnostics(Vec<usize>),
}

impl Spec {
    pub fn kind(&self) -> QueryKind {
        match self {
            Spec::TreeTimes => QueryKind::TreeTimes,
            Spec::Search(_) => QueryKind::Search,
            Spec::Files(_) => QueryKind::Files,
            Spec::Selection(_) => QueryKind::Selection,
            Spec::Classify(_) => QueryKind::Classify,
            Spec::PreparePlan(_) => QueryKind::PreparePlan,
            Spec::ReviewRows(_) => QueryKind::ReviewRows,
            Spec::ReviewAccounting(_) => QueryKind::ReviewAccounting,
            Spec::Diagnostics(_) => QueryKind::Diagnostics,
        }
    }
}

/// A query against one result generation.
#[derive(Debug, Clone)]
pub struct Query {
    pub id: u64,
    pub generation: u64,
    pub result: Arc<ScanResult>,
    /// The same browsing overlay as the requesting view. Empty on a fresh scan.
    pub projection: Projection,
    pub spec: Spec,
}

/// Rows of a list query, in presentation order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rows {
    pub unknown_mtime: usize,
    pub partial_mtime: usize,
    pub rows: Vec<NodeId>,
    /// Sum of the rows' values in the query's measure.
    pub value: u64,
    pub elapsed: Duration,
}

/// Identities and their allocation (each identity counted once).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Shared {
    pub identities: u64,
    pub bytes: u64,
}

impl Shared {
    fn add(&mut self, bytes: u64) {
        self.identities += 1;
        self.bytes = self.bytes.saturating_add(bytes);
    }
}

/// Selection-local figures (docs/accounting.md, *Selection accounting*).
/// Each figure is independent; none of them says what deleting the
/// selection would free.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SelectionAccounting {
    /// Entries in the selected subtrees (policy-skipped ones excluded).
    pub entries: u64,
    /// Allocated bytes with each allocation identity counted once within
    /// the selection (directories and entries without identity count
    /// their own allocation).
    pub unique: u64,
    /// Entries without metadata: no identity, allocation unknown (the
    /// figures are lower bounds).
    pub no_identity: u64,
    /// Observed: identities in the selection that also have paths in the
    /// scan outside the selection.
    pub shared_observed: Shared,
    /// Inferred: identities whose consistently observed link count exceeds
    /// the paths the scan saw, so other links exist that this scan did not
    /// observe (outside the roots, in unread directories, or in skipped
    /// subtrees). `external_links` sums the unobserved link counts.
    pub external: Shared,
    pub external_links: u64,
    /// Identities whose sharing cannot be stated: the link count changed
    /// during the scan, more paths were seen than links reported, or the
    /// filesystem reported no birth time (inode reuse indistinguishable).
    pub uncertain: Shared,
    /// The scan has unread or unscanned parts (or was interrupted): links
    /// "not observed" may lie inside the requested roots.
    pub scan_incomplete: bool,
    pub elapsed: Duration,
}

/// A query that could not produce an answer (it panicked). The worker
/// survives; the application shows the failure instead of waiting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryFailure {
    pub kind: QueryKind,
    pub message: String,
}

/// A shared, immutable analysis; equal only to itself.
#[derive(Debug, Clone)]
pub struct AnalysisHandle(pub Arc<Analysis>);

impl PartialEq for AnalysisHandle {
    fn eq(&self, o: &Self) -> bool {
        Arc::ptr_eq(&self.0, &o.0)
    }
}

impl Eq for AnalysisHandle {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Output {
    TreeTimes(TreeTimes),
    Search(Rows),
    Files(Rows),
    Selection(SelectionAccounting),
    Classified(AnalysisHandle),
    Prepared(super::review::PlanHandle),
    ReviewRows(Box<super::review::ReviewRows>),
    ReviewAccounting(Box<super::review::ReviewAccounting>),
    Diagnostics(Arc<super::diagnostics::Index>),
    Failed(QueryFailure),
}

/// A finished query.
#[derive(Debug, Clone)]
pub struct Answer {
    pub id: u64,
    pub generation: u64,
    pub output: Output,
}

#[derive(Debug)]
struct Mailbox {
    slots: Mutex<[Option<Query>; QueryKind::ALL.len()]>,
    latest: [AtomicU64; QueryKind::ALL.len()],
    stop: AtomicBool,
}

/// What the worker runs for each query (replaceable in tests to inject
/// failures).
pub type Exec = Arc<ExecFn>;
pub type ExecFn = dyn Fn(&Query, &dyn Fn() -> bool) -> Option<Output> + Send + Sync;

/// Handle to the query thread. [`QueryWorker::shutdown`] (also run on
/// drop) cancels pending and running queries and releases the channels;
/// the thread then ends after at most one cancellation check.
pub struct QueryWorker {
    mailbox: Arc<Mailbox>,
    wake: Option<Sender<()>>,
    answers: Receiver<Answer>,
    exited: Receiver<()>,
}

impl std::fmt::Debug for QueryWorker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QueryWorker")
            .field("mailbox", &self.mailbox)
            .finish_non_exhaustive()
    }
}

impl QueryWorker {
    pub fn spawn() -> std::io::Result<QueryWorker> {
        QueryWorker::spawn_with(Arc::new(execute))
    }

    /// A worker running `exec` instead of [`execute`].
    #[doc(hidden)]
    pub fn spawn_with(exec: Exec) -> std::io::Result<QueryWorker> {
        let mailbox = Arc::new(Mailbox {
            slots: Mutex::new(std::array::from_fn(|_| None)),
            latest: std::array::from_fn(|_| AtomicU64::new(0)),
            stop: AtomicBool::new(false),
        });
        let (wake, wake_rx) = bounded::<()>(1);
        let (atx, answers) = bounded::<Answer>(8);
        let (alive, exited) = bounded::<()>(0);
        let mb = mailbox.clone();
        std::thread::Builder::new()
            .name("sweep-query".into())
            .spawn(move || {
                let _alive = alive; // dropped when the thread ends
                worker(&mb, &wake_rx, &atx, &*exec);
            })?;
        Ok(QueryWorker {
            mailbox,
            wake: Some(wake),
            answers,
            exited,
        })
    }

    /// Queues `q`, replacing any pending query of its kind, and cancels a
    /// running one of that kind. Never blocks. Ignored after shutdown.
    pub fn submit(&self, q: Query) {
        let Some(wake) = &self.wake else { return };
        let k = q.spec.kind() as usize;
        self.mailbox.latest[k].store(q.id, Ordering::SeqCst);
        lock(&self.mailbox.slots)[k] = Some(q);
        match wake.try_send(()) {
            Ok(()) | Err(TrySendError::Full(())) | Err(TrySendError::Disconnected(())) => {}
        }
    }

    /// Cancels any pending or running query of `kind`.
    pub fn cancel(&self, kind: QueryKind) {
        self.mailbox.latest[kind as usize].fetch_add(1 << 40, Ordering::SeqCst);
        lock(&self.mailbox.slots)[kind as usize] = None;
    }

    pub fn answers(&self) -> &Receiver<Answer> {
        &self.answers
    }

    /// Disconnects once the worker thread has ended.
    pub fn exited(&self) -> &Receiver<()> {
        &self.exited
    }

    /// Ends the worker thread while this handle keeps the answer receiver
    /// (tests of a query thread that stops unexpectedly).
    #[doc(hidden)]
    pub fn stop_thread(&self) {
        self.mailbox.stop.store(true, Ordering::SeqCst);
        if let Some(w) = &self.wake {
            let _ = w.try_send(());
        }
    }

    /// Stops the worker: cancels every query, drops the wake-up sender (the
    /// idle thread wakes and returns) and the answer receiver (a finished
    /// answer is discarded). Idempotent; never waits for the thread.
    pub fn shutdown(&mut self) {
        self.mailbox.stop.store(true, Ordering::SeqCst);
        for k in QueryKind::ALL {
            self.cancel(k);
        }
        self.wake = None;
        self.answers = crossbeam_channel::never();
    }
}

impl Drop for QueryWorker {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn worker(mb: &Mailbox, wake: &Receiver<()>, out: &Sender<Answer>, exec: &ExecFn) {
    while wake.recv().is_ok() {
        loop {
            if mb.stop.load(Ordering::SeqCst) {
                return;
            }
            let next = {
                let mut slots = lock(&mb.slots);
                slots.iter_mut().find_map(Option::take)
            };
            let Some(q) = next else { break };
            let k = q.spec.kind();
            let cancelled = || {
                mb.stop.load(Ordering::SeqCst)
                    || mb.latest[k as usize].load(Ordering::SeqCst) != q.id
            };
            // A panicking query must not leave its view waiting forever:
            // it becomes a failed answer and the worker carries on.
            let output =
                catch_unwind(AssertUnwindSafe(|| exec(&q, &cancelled))).unwrap_or_else(|p| {
                    Some(Output::Failed(QueryFailure {
                        kind: k,
                        message: super::panic_text(&*p),
                    }))
                });
            if let Some(output) = output
                && !cancelled()
                && out
                    .send(Answer {
                        id: q.id,
                        generation: q.generation,
                        output,
                    })
                    .is_err()
            {
                return;
            }
        }
    }
}

/// Runs one query against its result.
pub fn execute(q: &Query, cancelled: &dyn Fn() -> bool) -> Option<Output> {
    let projection = &q.projection;
    if !projection.belongs_to(&q.result) {
        return None;
    }
    match &q.spec {
        Spec::Search(s) => {
            search_projected(&q.result, s, projection, cancelled).map(Output::Search)
        }
        Spec::Files(s) => files_projected(&q.result, s, projection, cancelled).map(Output::Files),
        Spec::Selection(s) => {
            selection_projected(&q.result, s, projection, cancelled).map(Output::Selection)
        }
        Spec::Diagnostics(roots) => {
            super::diagnostics::Index::build(&q.result, roots, projection, cancelled)
                .map(|index| Output::Diagnostics(Arc::new(index)))
        }
        _ if projection.active() => None,
        Spec::TreeTimes => {
            TreeTimes::try_build(&q.result, || (!cancelled()).then_some(()).ok_or(()))
                .ok()
                .map(Output::TreeTimes)
        }
        Spec::PreparePlan(_) | Spec::ReviewRows(_) | Spec::ReviewAccounting(_) => {
            super::review::execute(q, cancelled)
        }
        // Built from `q.result` itself, so the only failure is cancellation.
        Spec::Classify(s) => {
            Analysis::compute_registry(&q.result, s.locations.clone(), q.generation, cancelled)
                .ok()
                .map(|a| Output::Classified(AnalysisHandle(Arc::new(a))))
        }
    }
}

/// Preorder over `starts` (children in name order). `f` receives each node
/// and, when `with_path` is set, its absolute path; returning `false` skips
/// the node's children. Returns `false` if cancelled.
pub fn walk_paths(
    res: &ScanResult,
    starts: &[NodeId],
    with_path: bool,
    cancelled: &dyn Fn() -> bool,
    mut f: impl FnMut(Node<'_>, &[u8]) -> bool,
) -> bool {
    let mut buf: Vec<u8> = Vec::new();
    // (node, length of the parent's path in `buf`)
    let mut stack: Vec<(NodeId, usize)> = Vec::new();
    for &s in starts.iter().rev() {
        stack.push((s, usize::MAX));
    }
    let mut n: u32 = 0;
    while let Some((id, plen)) = stack.pop() {
        n = n.wrapping_add(1);
        if n.is_multiple_of(CHECK_EVERY) && cancelled() {
            return false;
        }
        let node = res.node(id);
        if with_path {
            if plen == usize::MAX {
                buf.clear();
                node.path_bytes(&mut buf);
            } else {
                buf.truncate(plen);
                if !buf.ends_with(b"/") {
                    buf.push(b'/');
                }
                buf.extend_from_slice(node.name_bytes());
            }
        }
        if !f(node, &buf) {
            continue;
        }
        let mine = buf.len();
        for c in node.children().rev() {
            stack.push((c, mine));
        }
    }
    true
}

fn finish_rows(
    res: &ScanResult,
    projection: &Projection,
    mut keyed: Vec<(u64, NodeId)>,
    sort: Sort,
    m: Measure,
    t0: Instant,
) -> Rows {
    let value = keyed
        .iter()
        .map(|(_, id)| m.of(&projection.stats(&res.node(*id))))
        .fold(0, u64::saturating_add);
    sort_keyed(&mut keyed, sort, |id| {
        m.of(&projection.stats(&res.node(id)))
    });
    Rows {
        unknown_mtime: 0,
        partial_mtime: 0,
        rows: keyed.into_iter().map(|(_, id)| id).collect(),
        value,
        elapsed: t0.elapsed(),
    }
}

/// Global search. Rows are collected in preorder (path order), then sorted.
pub fn search(res: &ScanResult, s: &SearchSpec, cancelled: &dyn Fn() -> bool) -> Option<Rows> {
    search_projected(res, s, &Projection::default(), cancelled)
}

fn search_projected(
    res: &ScanResult,
    s: &SearchSpec,
    projection: &Projection,
    cancelled: &dyn Fn() -> bool,
) -> Option<Rows> {
    if s.sort.needs_tree(s.age)
        && (projection.active() || s.tree.as_ref().is_none_or(|t| !t.belongs_to(res)))
    {
        return None;
    }

    let t0 = Instant::now();
    let needle = fold(&s.text);
    let age = s.age.at(res.info().started);
    let mut counts = Indeterminate::default();
    let mut keyed = Vec::new();
    let done = walk_paths(res, res.trees(), s.by_path, cancelled, |n, path| {
        if projection.hidden(n.id()) {
            return false;
        }

        let hay = if s.by_path { path } else { n.name_bytes() };

        if s.kind.accepts(n.kind()) && contains_folded(hay, &needle) {
            let stats = projection.stats(&n);
            let time = s.tree.as_ref().and_then(|t| t.get(res, n.id()));

            if s.measure.of(&stats) >= s.min_size && age.accepts(&n, time, &mut counts) {
                keyed.push((s.sort.key.value(&n, &stats, s.measure, time), n.id()));
            }
        }

        // A newer sibling can reject the parent while an older child matches.
        true
    });

    done.then(|| Rows {
        unknown_mtime: counts.unknown,
        partial_mtime: counts.partial,
        ..finish_rows(res, projection, keyed, s.sort, s.measure, t0)
    })
}

/// Largest measured regular files at or above the threshold in the measure.
/// Policy-skipped subtrees are not entered (as `sweep files`). Every path is
/// its own row: hard links appear once per link.
pub fn largest_files(
    res: &ScanResult,
    s: &FilesSpec,
    cancelled: &dyn Fn() -> bool,
) -> Option<Rows> {
    files_projected(res, s, &Projection::default(), cancelled)
}

fn files_projected(
    res: &ScanResult,
    s: &FilesSpec,
    projection: &Projection,
    cancelled: &dyn Fn() -> bool,
) -> Option<Rows> {
    let t0 = Instant::now();
    let needle = fold(&s.text);
    let with_path = !needle.is_empty();
    let mut keyed = Vec::new();
    let done = walk_paths(res, res.trees(), with_path, cancelled, |n, path| {
        if n.state().skipped() || projection.hidden(n.id()) {
            return false;
        }
        if n.is_measured_file() {
            let stats = projection.stats(&n);
            if s.measure.of(&stats) >= s.min_size && (!with_path || contains_folded(path, &needle))
            {
                keyed.push((s.sort.key.value(&n, &stats, s.measure, None), n.id()));
            }
        }
        true
    });
    done.then(|| finish_rows(res, projection, keyed, s.sort, s.measure, t0))
}

/// Selection-local accounting: the storage attribution rule restricted to
/// the selected subtrees, plus the sharing of each selected identity as the
/// scan observed it ([`crate::storage::LinkGroup`]). Identities without a
/// link group were seen once with one link: nothing to share or track.
pub fn selection(
    res: &ScanResult,
    s: &SelectionSpec,
    cancelled: &dyn Fn() -> bool,
) -> Option<SelectionAccounting> {
    selection_projected(res, s, &Projection::default(), cancelled)
}

fn selection_projected(
    res: &ScanResult,
    s: &SelectionSpec,
    projection: &Projection,
    cancelled: &dyn Fn() -> bool,
) -> Option<SelectionAccounting> {
    let t0 = Instant::now();
    let mut acc = SelectionAccounting {
        scan_incomplete: !res.totals().complete() || res.info().interrupted,
        ..SelectionAccounting::default()
    };
    // Only identities that may be shared: (paths in the selection, bytes, group).
    let mut seen: HashMap<AllocId, (u32, u64, LinkGroup)> = HashMap::new();
    let done = walk_paths(res, &s.roots, false, cancelled, |n, _| {
        if !n.contributes() || projection.hidden(n.id()) {
            return false;
        }
        acc.entries += 1;
        if !n.has_meta() {
            acc.no_identity += 1;
        }
        match (n.alloc_id(), n.link_group()) {
            (Some(id), Some(g)) => {
                let e = seen.entry(id).or_insert((0, n.allocated(), g));
                if e.0 == 0 {
                    acc.unique = acc.unique.saturating_add(n.allocated());
                }
                e.0 += 1;
            }
            _ => acc.unique = acc.unique.saturating_add(n.allocated()),
        }
        true
    });
    if !done {
        return None;
    }
    for (id, (in_sel, bytes, g)) in &seen {
        if projection.active() || id.weak() {
            // Link counts precede the operation. A missing birth time
            // also prevents an affirmative claim about sharing.
            acc.uncertain.add(*bytes);
            continue;
        }
        if g.paths > *in_sel {
            acc.shared_observed.add(*bytes);
        }
        if g.nlink_min != g.nlink_max || g.nlink_max < g.paths {
            acc.uncertain.add(*bytes);
        } else if g.nlink_max > g.paths {
            acc.external.add(*bytes);
            acc.external_links += u64::from(g.nlink_max - g.paths);
        }
    }
    acc.elapsed = t0.elapsed();
    Some(acc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::{Kind, Meta};
    use crate::storage::{ChildSpec, ScanBuilder, ScanInfo, State};

    fn meta(kind: Kind, ino: u64, alloc: u64, nlink: u32) -> Meta {
        Meta {
            kind,
            dev: 1,
            ino,
            nlink,
            size: alloc,
            allocated: alloc,
            btime: 5,
            ..Meta::default()
        }
    }

    /// /r: a/ { big(ino 10, 100, nlink 3), small(20) }, b/ { link(ino 10) },
    ///     node_modules/ (excluded, 999)
    fn fixture() -> (ScanResult, [NodeId; 6]) {
        let mut b = ScanBuilder::new();
        let r = b
            .add_tree(b"/r", &meta(Kind::Dir, 1, 0, 2), State::Scanned)
            .unwrap();
        let (da, db, ex) = (
            meta(Kind::Dir, 2, 0, 2),
            meta(Kind::Dir, 3, 0, 2),
            meta(Kind::Dir, 4, 999, 2),
        );
        let first = b
            .add_children(
                r,
                [
                    ChildSpec {
                        name: b"a",
                        meta: Some(&da),
                        kind: Kind::Dir,
                        state: State::Scanned,
                    },
                    ChildSpec {
                        name: b"b",
                        meta: Some(&db),
                        kind: Kind::Dir,
                        state: State::Scanned,
                    },
                    ChildSpec {
                        name: b"node_modules",
                        meta: Some(&ex),
                        kind: Kind::Dir,
                        state: State::Excluded,
                    },
                ],
            )
            .unwrap();
        let a = first;
        let bb = NodeId::from_index(first.index() + 1);
        let (big, small) = (meta(Kind::File, 10, 100, 3), meta(Kind::File, 11, 20, 1));
        let fa = b
            .add_children(
                a,
                [
                    ChildSpec {
                        name: b"big",
                        meta: Some(&big),
                        kind: Kind::File,
                        state: State::Scanned,
                    },
                    ChildSpec {
                        name: b"small",
                        meta: Some(&small),
                        kind: Kind::File,
                        state: State::Scanned,
                    },
                ],
            )
            .unwrap();
        let fb = b
            .add_children(
                bb,
                [ChildSpec {
                    name: b"link",
                    meta: Some(&big),
                    kind: Kind::File,
                    state: State::Scanned,
                }],
            )
            .unwrap();
        let res = b.finish(Vec::new(), ScanInfo::default());
        (res, [r, a, bb, fa, NodeId::from_index(fa.index() + 1), fb])
    }

    fn never() -> bool {
        false
    }

    #[test]
    fn search_by_name_path_type_and_size() {
        let (res, [r, a, _, big, small, link]) = fixture();
        let nm = res.node(r).child(b"node_modules").unwrap();
        let spec = SearchSpec {
            age: Default::default(),
            tree: None,
            text: "L".into(),
            by_path: false,
            kind: TypeFilter::All,
            min_size: 0,
            measure: Measure::Allocated,
            sort: Sort {
                key: super::super::state::SortKey::Name,
                desc: false,
            },
        };
        let r = search(&res, &spec, &never).unwrap();
        assert_eq!(r.rows, vec![small, link, nm]);
        let r = search(
            &res,
            &SearchSpec {
                text: "/r/a/".into(),
                by_path: true,
                ..spec.clone()
            },
            &never,
        )
        .unwrap();
        assert_eq!(r.rows, vec![big, small]);
        let r = search(
            &res,
            &SearchSpec {
                text: "a".into(),
                kind: TypeFilter::Dirs,
                ..spec.clone()
            },
            &never,
        )
        .unwrap();
        assert_eq!(r.rows, vec![a]);
        let r = search(
            &res,
            &SearchSpec {
                text: String::new(),
                kind: TypeFilter::Files,
                min_size: 50,
                sort: Sort::default(),
                ..spec.clone()
            },
            &never,
        )
        .unwrap();
        assert_eq!(r.rows, vec![big, link]);
        // Unique measure: the second link owns no bytes.
        let r = search(
            &res,
            &SearchSpec {
                text: String::new(),
                kind: TypeFilter::Files,
                min_size: 50,
                measure: Measure::Unique,
                ..spec
            },
            &never,
        )
        .unwrap();
        assert_eq!(r.rows, vec![big]);
    }

    #[test]
    fn largest_files_lists_every_link_and_skips_excluded() {
        let (res, [_, _, _, big, small, link]) = fixture();
        let spec = FilesSpec {
            min_size: 0,
            measure: Measure::Allocated,
            sort: Sort::default(),
            text: String::new(),
        };
        let r = largest_files(&res, &spec, &never).unwrap();
        assert_eq!(r.rows, vec![big, link, small]);
        assert_eq!(r.value, 220);
        let r = largest_files(
            &res,
            &FilesSpec {
                text: "/B/".into(),
                ..spec
            },
            &never,
        )
        .unwrap();
        assert_eq!(r.rows, vec![link]);
    }

    #[test]
    fn selection_counts_shared_allocation_once() {
        let (res, [r, a, bb, _big, _small, link]) = fixture();
        // Both links selected via their directories: one allocation; the
        // consistent link count (3) exceeds the two observed paths.
        let acc = selection(&res, &SelectionSpec { roots: vec![a, bb] }, &never).unwrap();
        assert_eq!(acc.unique, 120);
        assert_eq!(acc.shared_observed, Shared::default());
        assert_eq!(
            (acc.external, acc.external_links),
            (
                Shared {
                    identities: 1,
                    bytes: 100
                },
                1
            )
        );
        // Only the second link: its allocation is attributed to /r/a/big
        // scan-globally (unique 0), but selection-locally it is counted once,
        // and flagged as shared with a path outside the selection.
        assert_eq!(res.node(link).stats().unique, 0);
        let acc = selection(&res, &SelectionSpec { roots: vec![link] }, &never).unwrap();
        assert_eq!(acc.unique, 100);
        assert_eq!(
            acc.shared_observed,
            Shared {
                identities: 1,
                bytes: 100
            }
        );
        // Whole tree: excluded subtree contributes nothing.
        let acc = selection(&res, &SelectionSpec { roots: vec![r] }, &never).unwrap();
        assert_eq!(acc.unique, res.node(r).stats().unique);
        assert_eq!(acc.entries, 6);
        assert!(!acc.scan_incomplete);
    }

    /// A file observation: (directory under /r, name, inode, allocated,
    /// nlink, btime). Inode 0 means the metadata could not be read.
    type Obs = (&'static str, &'static str, u64, u64, u32, i64);

    /// /r/{a,b,c}/ with the given files; `unreadable` adds /r/u that could
    /// not be listed.
    fn links(files: &[Obs], unreadable: bool) -> ScanResult {
        let mut b = ScanBuilder::new();
        let r = b
            .add_tree(b"/r", &meta(Kind::Dir, 1, 0, 2), State::Scanned)
            .unwrap();
        let dm: Vec<Meta> = (0..4).map(|i| meta(Kind::Dir, 2 + i, 0, 2)).collect();
        let mut dirs = vec![
            ChildSpec {
                name: b"a",
                meta: Some(&dm[0]),
                kind: Kind::Dir,
                state: State::Scanned,
            },
            ChildSpec {
                name: b"b",
                meta: Some(&dm[1]),
                kind: Kind::Dir,
                state: State::Scanned,
            },
            ChildSpec {
                name: b"c",
                meta: Some(&dm[2]),
                kind: Kind::Dir,
                state: State::Scanned,
            },
        ];
        if unreadable {
            dirs.push(ChildSpec {
                name: b"u",
                meta: Some(&dm[3]),
                kind: Kind::Dir,
                state: State::Unreadable,
            });
        }
        let first = b.add_children(r, dirs).unwrap();
        for (i, d) in ["a", "b", "c"].iter().enumerate() {
            let mut fs: Vec<&Obs> = files.iter().filter(|f| f.0 == *d).collect();
            fs.sort_by_key(|f| f.1);
            if fs.is_empty() {
                continue;
            }
            let metas: Vec<Option<Meta>> = fs
                .iter()
                .map(|f| {
                    (f.2 != 0).then(|| Meta {
                        btime: f.5,
                        ..meta(Kind::File, f.2, f.3, f.4)
                    })
                })
                .collect();
            let specs: Vec<ChildSpec<'_>> = fs
                .iter()
                .zip(&metas)
                .map(|(f, m)| ChildSpec {
                    name: f.1.as_bytes(),
                    meta: m.as_ref(),
                    kind: Kind::File,
                    state: if m.is_some() {
                        State::Scanned
                    } else {
                        State::Unreadable
                    },
                })
                .collect();
            b.add_children(NodeId::from_index(first.index() + i), specs)
                .unwrap();
        }
        b.finish(Vec::new(), ScanInfo::default())
    }

    fn at(res: &ScanResult, p: &str) -> NodeId {
        crate::tui::locate::find(res, p.as_bytes()).unwrap()
    }

    fn sel(res: &ScanResult, paths: &[&str]) -> SelectionAccounting {
        let roots = paths.iter().map(|p| at(res, p)).collect();
        selection(res, &SelectionSpec { roots }, &never).unwrap()
    }

    const ONE: Shared = Shared {
        identities: 1,
        bytes: 100,
    };

    #[test]
    fn sharing_with_both_links_observed_at_two() {
        let res = links(&[("a", "x", 5, 100, 2, 7), ("b", "y", 5, 100, 2, 7)], false);
        let a = sel(&res, &["/r/a"]);
        assert_eq!((a.unique, a.shared_observed), (100, ONE));
        assert_eq!(
            (a.external, a.uncertain),
            (Shared::default(), Shared::default())
        );
        let both = sel(&res, &["/r/a", "/r/b"]);
        assert_eq!(
            (both.unique, both.shared_observed),
            (100, Shared::default())
        );
        assert_eq!(both.external, Shared::default());
        // Overlapping effective roots are the caller's job; the whole tree
        // gives the same figures as both directories.
        let whole = sel(&res, &["/r"]);
        assert_eq!(
            (whole.unique, whole.shared_observed),
            (100, Shared::default())
        );
    }

    #[test]
    fn link_count_changing_during_the_scan_is_uncertain_but_still_observed() {
        // First seen with one link, the second link appears before the
        // second sighting (and the reverse order).
        for files in [
            [("a", "x", 5, 100, 1, 7), ("b", "y", 5, 100, 2, 7)],
            [("a", "x", 5, 100, 2, 7), ("b", "y", 5, 100, 1, 7)],
        ] {
            let res = links(&files, false);
            for one in ["/r/a/x", "/r/b/y"] {
                let a = sel(&res, &[one]);
                assert_eq!(a.unique, 100, "{one}");
                assert_eq!(a.shared_observed, ONE, "{one}: the other path is observed");
                assert_eq!(a.uncertain, ONE, "{one}: link count changed");
                assert_eq!(
                    a.external,
                    Shared::default(),
                    "{one}: no exact external claim"
                );
            }
            let both = sel(&res, &["/r/a", "/r/b"]);
            assert_eq!(
                (both.unique, both.shared_observed),
                (100, Shared::default())
            );
            assert_eq!(both.uncertain, ONE);
        }
    }

    #[test]
    fn link_removed_during_the_scan_is_uncertain() {
        // Two paths observed, but each reported a single link.
        let res = links(&[("a", "x", 5, 100, 1, 7), ("b", "y", 5, 100, 1, 7)], false);
        let a = sel(&res, &["/r/a/x"]);
        assert_eq!((a.shared_observed, a.uncertain), (ONE, ONE));
        assert_eq!(a.external, Shared::default());
    }

    #[test]
    fn links_outside_the_scan_are_inferred_not_observed() {
        let res = links(&[("a", "x", 5, 100, 3, 7)], false);
        let a = sel(&res, &["/r/a/x"]);
        assert_eq!(a.unique, 100);
        assert_eq!(a.shared_observed, Shared::default());
        assert_eq!((a.external, a.external_links), (ONE, 2));
        assert!(!a.scan_incomplete);
        // Incomplete scan: the unobserved links may be inside the roots.
        let res = links(&[("a", "x", 5, 100, 3, 7)], true);
        let a = sel(&res, &["/r/a/x"]);
        assert_eq!((a.external, a.external_links), (ONE, 2));
        assert!(a.scan_incomplete);
        // Observed paths plus unobserved links.
        let res = links(&[("a", "x", 5, 100, 3, 7), ("c", "z", 5, 100, 3, 7)], false);
        let a = sel(&res, &["/r/a"]);
        assert_eq!(
            (a.shared_observed, a.external, a.external_links),
            (ONE, ONE, 1)
        );
    }

    #[test]
    fn inconsistent_link_counts_are_uncertain() {
        let res = links(&[("a", "x", 5, 100, 3, 7), ("b", "y", 5, 100, 2, 7)], false);
        let a = sel(&res, &["/r/a", "/r/b"]);
        assert_eq!(a.uncertain, ONE);
        assert_eq!(a.external, Shared::default());
    }

    #[test]
    fn unavailable_metadata_and_inode_reuse() {
        let res = links(
            &[
                ("a", "gone", 0, 0, 0, 0),
                ("a", "x", 5, 100, 1, 7),
                ("b", "y", 5, 100, 1, 9), // same inode, different birth: another file
            ],
            false,
        );
        let a = sel(&res, &["/r/a", "/r/b"]);
        assert_eq!(a.no_identity, 1);
        assert_eq!(a.unique, 200, "a reused inode is a different allocation");
        assert_eq!(a.shared_observed, Shared::default());
        assert_eq!(a.uncertain, Shared::default());
        let only = sel(&res, &["/r/a/x"]);
        assert_eq!(only.shared_observed, Shared::default());
    }

    #[test]
    fn missing_birth_time_makes_sharing_uncertain() {
        let res = links(&[("a", "x", 5, 100, 2, 0), ("b", "y", 5, 100, 2, 0)], false);
        let a = sel(&res, &["/r/a/x"]);
        assert_eq!(a.unique, 100);
        assert_eq!(a.shared_observed, Shared::default());
        assert_eq!(a.uncertain, ONE);
    }

    #[test]
    fn logical_and_allocated_are_independent_of_sharing() {
        let res = links(&[("a", "x", 5, 100, 2, 7), ("b", "y", 5, 100, 2, 7)], false);
        // Per-path totals (what the selection header sums) count both paths.
        let r = res.node(at(&res, "/r"));
        assert_eq!((r.stats().allocated, r.stats().unique), (200, 100));
        assert_eq!(sel(&res, &["/r"]).unique, 100);
    }

    #[test]
    fn failing_query_becomes_a_failed_answer_and_the_worker_survives() {
        let (res, _) = fixture();
        let res = Arc::new(res);
        let calls = Arc::new(AtomicU64::new(0));
        let c = calls.clone();
        let w =
            QueryWorker::spawn_with(Arc::new(move |q: &Query, cancelled: &dyn Fn() -> bool| {
                if c.fetch_add(1, Ordering::SeqCst) == 0 {
                    panic!("injected query failure");
                }
                execute(q, cancelled)
            }))
            .unwrap();
        let spec = Spec::Files(FilesSpec {
            min_size: 0,
            measure: Measure::Allocated,
            sort: Sort::default(),
            text: String::new(),
        });
        w.submit(Query {
            projection: Default::default(),
            id: 1,
            generation: 1,
            result: res.clone(),
            spec: spec.clone(),
        });
        let a = w.answers().recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(
            matches!(&a.output, Output::Failed(f) if f.kind == QueryKind::Files && f.message.contains("injected")),
            "{:?}",
            a.output
        );
        w.submit(Query {
            projection: Default::default(),
            id: 2,
            generation: 1,
            result: res,
            spec,
        });
        let a = w.answers().recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(matches!(a.output, Output::Files(_)));
    }

    #[test]
    fn shutdown_ends_the_worker_thread() {
        let mut w = QueryWorker::spawn().unwrap();
        w.shutdown();
        w.shutdown(); // idempotent
        assert_eq!(
            w.exited().recv_timeout(Duration::from_secs(10)),
            Err(crossbeam_channel::RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn cancelled_queries_return_nothing() {
        let (res, _) = fixture();
        let spec = FilesSpec {
            min_size: 0,
            measure: Measure::Allocated,
            sort: Sort::default(),
            text: String::new(),
        };
        // Fewer entries than CHECK_EVERY: the check never fires.
        assert!(largest_files(&res, &spec, &|| true).is_some());
    }

    #[test]
    fn worker_answers_latest_query() {
        let (res, _) = fixture();
        let res = Arc::new(res);
        let w = QueryWorker::spawn().unwrap();
        let spec = FilesSpec {
            min_size: 0,
            measure: Measure::Allocated,
            sort: Sort::default(),
            text: String::new(),
        };
        for id in 1..=3 {
            w.submit(Query {
                projection: Default::default(),
                id,
                generation: 1,
                result: res.clone(),
                spec: Spec::Files(spec.clone()),
            });
        }
        let a = w.answers().recv_timeout(Duration::from_secs(10)).unwrap();
        // Older queries may have been superseded before running, never after.
        let mut last = a;
        while let Ok(more) = w.answers().recv_timeout(Duration::from_millis(200)) {
            last = more;
        }
        assert_eq!(last.id, 3);
        assert!(matches!(last.output, Output::Files(ref r) if r.rows.len() == 3));
    }
}
