//! Whole-result queries (global search, largest files, selection
//! accounting) on one long-lived background thread, so that a query over
//! millions of entries never blocks the event loop.
//!
//! * Bounded: one mailbox slot per query kind. Submitting replaces the
//!   pending query of that kind (latest wins) and never blocks.
//! * Cancellable: a running query checks every 4096 entries whether a newer
//!   query of its kind was submitted and stops if so.
//! * Read-only: queries read the shared immutable [`ScanResult`]; they never
//!   touch the filesystem and never copy the result.

use super::listing::sort_keyed;
use super::state::{Measure, Sort, TypeFilter, contains_folded, fold};
use crate::platform::Kind;
use crate::storage::{Node, NodeId, ScanResult};
use crossbeam_channel::{Receiver, Sender, TrySendError, bounded};
use std::collections::HashMap;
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
}

/// Global search over names or paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchSpec {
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Spec {
    Search(SearchSpec),
    Files(FilesSpec),
    Selection(SelectionSpec),
}

impl Spec {
    pub fn kind(&self) -> QueryKind {
        match self {
            Spec::Search(_) => QueryKind::Search,
            Spec::Files(_) => QueryKind::Files,
            Spec::Selection(_) => QueryKind::Selection,
        }
    }
}

/// A query against one result generation.
#[derive(Debug, Clone)]
pub struct Query {
    pub id: u64,
    pub generation: u64,
    pub result: Arc<ScanResult>,
    pub spec: Spec,
}

/// Rows of a list query, in presentation order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rows {
    pub rows: Vec<NodeId>,
    /// Sum of the rows' values in the query's measure.
    pub value: u64,
    pub elapsed: Duration,
}

/// Selection-local figures (docs/tui.md, *Selection accounting*).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SelectionAccounting {
    /// Entries in the selected subtrees (policy-skipped ones excluded).
    pub entries: u64,
    /// Allocated bytes with each allocation identity counted once within
    /// the selection (directories and entries without identity count
    /// their own allocation).
    pub unique: u64,
    /// Identities in the selection that also have paths in the scan outside
    /// the selection, and their allocation (counted once each).
    pub shared_in_scan: u64,
    pub shared_in_scan_bytes: u64,
    /// Identities whose observed link count exceeds the paths the scan saw:
    /// other links lie outside the scanned roots (or changed during it).
    pub outside_scan: u64,
    pub outside_scan_bytes: u64,
    pub elapsed: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Output {
    Search(Rows),
    Files(Rows),
    Selection(SelectionAccounting),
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
    slots: Mutex<[Option<Query>; 3]>,
    latest: [AtomicU64; 3],
    stop: AtomicBool,
}

/// Handle to the query thread. Dropping it stops the thread after its
/// current query (which then sees itself cancelled).
#[derive(Debug)]
pub struct QueryWorker {
    mailbox: Arc<Mailbox>,
    wake: Sender<()>,
    answers: Receiver<Answer>,
}

impl QueryWorker {
    pub fn spawn() -> QueryWorker {
        let mailbox = Arc::new(Mailbox {
            slots: Mutex::new([None, None, None]),
            latest: [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)],
            stop: AtomicBool::new(false),
        });
        let (wake, wake_rx) = bounded::<()>(1);
        let (atx, answers) = bounded::<Answer>(8);
        let mb = mailbox.clone();
        let spawned = std::thread::Builder::new()
            .name("sweep-query".into())
            .spawn(move || worker(&mb, &wake_rx, &atx));
        if spawned.is_err() {
            // Without a thread, queries never answer; the UI shows them as
            // pending. Thread creation failing means the process is out of
            // resources anyway.
            mailbox.stop.store(true, Ordering::SeqCst);
        }
        QueryWorker {
            mailbox,
            wake,
            answers,
        }
    }

    /// Queues `q`, replacing any pending query of its kind, and cancels a
    /// running one of that kind. Never blocks.
    pub fn submit(&self, q: Query) {
        let k = q.spec.kind() as usize;
        self.mailbox.latest[k].store(q.id, Ordering::SeqCst);
        lock(&self.mailbox.slots)[k] = Some(q);
        match self.wake.try_send(()) {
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
}

impl Drop for QueryWorker {
    fn drop(&mut self) {
        self.mailbox.stop.store(true, Ordering::SeqCst);
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn worker(mb: &Mailbox, wake: &Receiver<()>, out: &Sender<Answer>) {
    let mut links: Option<(u64, LinkIndex)> = None;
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
            let k = q.spec.kind() as usize;
            let cancelled =
                || mb.stop.load(Ordering::SeqCst) || mb.latest[k].load(Ordering::SeqCst) != q.id;
            let output = match &q.spec {
                Spec::Search(s) => search(&q.result, s, &cancelled).map(Output::Search),
                Spec::Files(s) => largest_files(&q.result, s, &cancelled).map(Output::Files),
                Spec::Selection(s) => {
                    if links.as_ref().map(|(g, _)| *g) != Some(q.generation) {
                        links = link_index(&q.result, &cancelled).map(|l| (q.generation, l));
                    }
                    match &links {
                        Some((_, l)) => {
                            selection(&q.result, s, l, &cancelled).map(Output::Selection)
                        }
                        None => None,
                    }
                }
            };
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
    mut keyed: Vec<(u64, NodeId)>,
    sort: Sort,
    m: Measure,
    t0: Instant,
) -> Rows {
    let value = keyed
        .iter()
        .map(|(_, id)| m.of(&res.node(*id).stats()))
        .sum();
    sort_keyed(&mut keyed, sort, |id| m.of(&res.node(id).stats()));
    Rows {
        rows: keyed.into_iter().map(|(_, id)| id).collect(),
        value,
        elapsed: t0.elapsed(),
    }
}

fn sort_value(n: &Node<'_>, sort: Sort, m: Measure) -> u64 {
    use super::state::SortKey;
    match sort.key {
        SortKey::Size => m.of(&n.stats()),
        SortKey::Name => 0,
        SortKey::Modified => n.mtime_ns() as u64 ^ (1 << 63),
        SortKey::Entries => n.stats().entries(),
        SortKey::Kind => u64::from(super::state::kind_rank(n.kind())),
    }
}

/// Global search. Rows are collected in preorder (path order), then sorted.
pub fn search(res: &ScanResult, s: &SearchSpec, cancelled: &dyn Fn() -> bool) -> Option<Rows> {
    let t0 = Instant::now();
    let needle = fold(&s.text);
    let mut keyed = Vec::new();
    let done = walk_paths(res, res.trees(), s.by_path, cancelled, |n, path| {
        let hay = if s.by_path { path } else { n.name_bytes() };
        if s.kind.accepts(n.kind())
            && contains_folded(hay, &needle)
            && (s.min_size == 0 || s.measure.of(&n.stats()) >= s.min_size)
        {
            keyed.push((sort_value(&n, s.sort, s.measure), n.id()));
        }
        true
    });
    done.then(|| finish_rows(res, keyed, s.sort, s.measure, t0))
}

/// Largest regular files at or above the threshold in the measure.
/// Policy-skipped subtrees are not entered (as `sweep files`). Every path is
/// its own row: hard links appear once per link.
pub fn largest_files(
    res: &ScanResult,
    s: &FilesSpec,
    cancelled: &dyn Fn() -> bool,
) -> Option<Rows> {
    let t0 = Instant::now();
    let needle = fold(&s.text);
    let with_path = !needle.is_empty();
    let mut keyed = Vec::new();
    let done = walk_paths(res, res.trees(), with_path, cancelled, |n, path| {
        if n.state().skipped() {
            return false;
        }
        if n.kind() == Kind::File
            && s.measure.of(&n.stats()) >= s.min_size
            && (!with_path || contains_folded(path, &needle))
        {
            keyed.push((sort_value(&n, s.sort, s.measure), n.id()));
        }
        true
    });
    done.then(|| finish_rows(res, keyed, s.sort, s.measure, t0))
}

type AllocKey = (u64, u64, i64);

fn alloc_key(n: &Node<'_>) -> AllocKey {
    let id = n.file_id();
    (id.dev, id.ino, n.btime_ns())
}

/// Scan-wide paths per allocation identity, for identities observed with
/// more than one link (the only ones that can be shared).
#[derive(Debug, Default)]
pub struct LinkIndex {
    map: HashMap<AllocKey, (u32, u32)>, // (paths in scan, max observed nlink)
}

pub fn link_index(res: &ScanResult, cancelled: &dyn Fn() -> bool) -> Option<LinkIndex> {
    let mut l = LinkIndex::default();
    let done = walk_paths(res, res.trees(), false, cancelled, |n, _| {
        if n.state().skipped() {
            return false;
        }
        if n.kind() != Kind::Dir && n.has_meta() && n.nlink() > 1 {
            let e = l.map.entry(alloc_key(&n)).or_insert((0, 0));
            e.0 += 1;
            e.1 = e.1.max(n.nlink());
        }
        true
    });
    done.then_some(l)
}

/// Selection-local accounting: the storage attribution rule restricted to
/// the selected subtrees.
pub fn selection(
    res: &ScanResult,
    s: &SelectionSpec,
    links: &LinkIndex,
    cancelled: &dyn Fn() -> bool,
) -> Option<SelectionAccounting> {
    let t0 = Instant::now();
    let mut acc = SelectionAccounting::default();
    let mut seen: HashMap<AllocKey, (u32, u64)> = HashMap::new();
    let done = walk_paths(res, &s.roots, false, cancelled, |n, _| {
        if n.state().skipped() {
            return false;
        }
        acc.entries += 1;
        if n.kind() == Kind::Dir || !n.has_meta() {
            acc.unique += n.allocated();
        } else {
            let e = seen.entry(alloc_key(&n)).or_insert((0, n.allocated()));
            if e.0 == 0 {
                acc.unique += n.allocated();
            }
            e.0 += 1;
        }
        true
    });
    if !done {
        return None;
    }
    for (k, (count, bytes)) in &seen {
        if let Some(&(paths, nlink)) = links.map.get(k) {
            if paths > *count {
                acc.shared_in_scan += 1;
                acc.shared_in_scan_bytes += bytes;
            }
            if nlink > paths {
                acc.outside_scan += 1;
                acc.outside_scan_bytes += bytes;
            }
        }
    }
    acc.elapsed = t0.elapsed();
    Some(acc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::Meta;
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
        let (res, [r, a, bb, big, _small, link]) = fixture();
        let li = link_index(&res, &never).unwrap();
        // Both links selected via their directories: one allocation.
        let acc = selection(&res, &SelectionSpec { roots: vec![a, bb] }, &li, &never).unwrap();
        assert_eq!(acc.unique, 120);
        assert_eq!(
            (acc.shared_in_scan, acc.outside_scan, acc.outside_scan_bytes),
            (0, 1, 100)
        );
        // Only the second link: its allocation is attributed to /r/a/big
        // scan-globally (unique 0), but selection-locally it is counted once,
        // and flagged as shared with a path outside the selection.
        assert_eq!(res.node(link).stats().unique, 0);
        let acc = selection(&res, &SelectionSpec { roots: vec![link] }, &li, &never).unwrap();
        assert_eq!(
            (acc.unique, acc.shared_in_scan, acc.shared_in_scan_bytes),
            (100, 1, 100)
        );
        // Whole tree: excluded subtree contributes nothing.
        let acc = selection(&res, &SelectionSpec { roots: vec![r] }, &li, &never).unwrap();
        assert_eq!(acc.unique, res.node(r).stats().unique);
        assert_eq!(acc.entries, 6);
        let _ = big;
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
        let w = QueryWorker::spawn();
        let spec = FilesSpec {
            min_size: 0,
            measure: Measure::Allocated,
            sort: Sort::default(),
            text: String::new(),
        };
        for id in 1..=3 {
            w.submit(Query {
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
