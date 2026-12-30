//! Selection across rescans (docs/tui.md, *Selection across rescans*).
//!
//! Node ids are only valid within one result, so the selection is carried
//! to a new result by path (raw bytes) — but a path is only a name. An
//! entry stays selected only if the new result has, at exactly the same
//! path, an entry that is demonstrably the same object:
//!
//! * same kind, including no-follow FIFO and socket evidence within Other;
//! * same `(device, inode, birth time)` ([`crate::storage::Node::object_id`]):
//!   a reused inode number has a different birth time;
//! * for a non-directory, the same parent directory `(device, inode)`
//!   (namespace-entry identity: a different hard link that now sits at
//!   this path through a replaced parent is not the selected entry);
//! * the same skipped status. A skipped row may share its path and
//!   identity with a separately measured tree.
//!
//! Anything else drops the entry with a reason. Identity is never inferred
//! from a matching `(device, inode)` alone, never followed to another path
//! (renames, other hard links) and never assumed when metadata or birth time
//! is missing. Content changes (size, modification time) of the same
//! object keep the selection: identity is not content.
//!
//! The reason for a dropped entry comes from two kinds of evidence about
//! the new scan: its materialized trees (what was listed, and whether each
//! listing was complete) and its requested root records (a requested root
//! that is missing, inaccessible or was never resolved has no tree). See
//! [`Scope::classify`] for the precedence.
//!
//! This is a selection-safety measure for presentation; it does not
//! revalidate the live filesystem.

use super::locate;
use crate::platform::{Kind, SpecialEvidence};
use crate::storage::{AllocId, NodeId, RootRecord, RootStatus, ScanResult, State};
use std::collections::{BTreeSet, HashMap};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// Why a selected entry was not carried to the new result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Reason {
    /// The path no longer exists: a complete listing of its parent does not
    /// contain it, or its requested root does not exist.
    Missing,
    /// The path lies outside every requested root of the new scan (a
    /// narrower rescan).
    OutsideScope,
    /// The rescan did not examine the path: a parent directory was not read
    /// (unreadable, cancelled or skipped by policy), or its requested root
    /// was inaccessible or not resolved before cancellation. Existence is
    /// unknown.
    NotExamined,
    /// A different object is at this path now.
    Replaced,
    /// Metadata or birth time is unavailable on either side: sameness
    /// cannot be established.
    Unverifiable,
    /// A skipped row and a measured entry represent different scopes.
    CoverageChanged,
    /// A reduced review kept a folder and marked its contents. That folder
    /// was not matched, so its home and alias checks cannot be repeated.
    SplitUnverified,
}

impl Reason {
    pub fn label(self) -> &'static str {
        match self {
            Reason::Missing => "path no longer exists",
            Reason::OutsideScope => "outside the rescanned scope",
            Reason::NotExamined => {
                "not examined by the rescan (root or parent unavailable, or rescan interrupted)"
            }
            Reason::Replaced => "a different object is at this path now",
            Reason::Unverifiable => "identity could not be established",
            Reason::CoverageChanged => "scan coverage changed between skipped and measured",
            Reason::SplitUnverified => "the folder kept around it could not be verified",
        }
    }
}

/// A selected entry that the rescan dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dropped {
    pub path: Vec<u8>,
    pub reason: Reason,
}

/// Identity of an entry as one scan observed it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fingerprint {
    kind: Kind,
    special: SpecialEvidence,
    object: Option<AllocId>,
    /// Parent directory `(device, inode)` from the tree or root resolution.
    parent: Option<(u64, u64)>,
    skipped: bool,
}

impl Fingerprint {
    pub fn of(res: &ScanResult, id: NodeId) -> Fingerprint {
        let n = res.node(id);
        let parent = match n.parent() {
            Some(p) => res.node(p).object_id(),
            None => res
                .root_parents(id)
                .and_then(|chain| chain.first().copied()),
        };
        Fingerprint {
            kind: n.kind(),
            special: n.special(),
            object: n.object_id(),
            parent: parent.map(|p| (p.dev, p.ino)),
            skipped: n.state().skipped(),
        }
    }

    /// Whether `new` is demonstrably the same object as `self`.
    pub fn check(&self, new: &Fingerprint) -> Result<(), Reason> {
        if self.special == SpecialEvidence::Unverified || new.special == SpecialEvidence::Unverified
        {
            return Err(Reason::Unverifiable);
        }

        if self.kind != new.kind || self.special != new.special {
            return Err(Reason::Replaced);
        }
        let (Some(o), Some(n)) = (self.object, new.object) else {
            return Err(Reason::Unverifiable);
        };
        if (o.dev, o.ino) != (n.dev, n.ino) {
            return Err(Reason::Replaced);
        }
        if o.weak() || n.weak() {
            return Err(Reason::Unverifiable);
        }
        if o.btime != n.btime {
            return Err(Reason::Replaced);
        }
        if self.kind != Kind::Dir {
            let (Some(a), Some(b)) = (self.parent, new.parent) else {
                return Err(Reason::Unverifiable);
            };
            if a != b {
                return Err(Reason::Replaced);
            }
        }
        if self.skipped != new.skipped {
            return Err(Reason::CoverageChanged);
        }
        Ok(())
    }
}

/// A selected entry captured from the old result.
#[derive(Debug, Clone)]
pub struct Carried {
    pub path: Vec<u8>,
    pub fingerprint: Fingerprint,
    /// The entry in the old result (to find the requested roots it was
    /// reached through).
    pub node: NodeId,
}

pub fn capture(res: &ScanResult, ids: impl Iterator<Item = NodeId>) -> Vec<Carried> {
    ids.map(|id| Carried {
        path: locate::path_of(res, id),
        fingerprint: Fingerprint::of(res, id),
        node: id,
    })
    .collect()
}

/// The outcome of carrying a selection to a new result.
#[derive(Debug, Clone, Default)]
pub struct Reconciled {
    pub kept: Vec<NodeId>,
    /// Sorted by path bytes (the selection view's order).
    pub dropped: Vec<Dropped>,
}

impl Reconciled {
    pub fn count(&self, r: Reason) -> usize {
        self.dropped.iter().filter(|d| d.reason == r).count()
    }
}

/// Carries the selection captured from `old` to `new`.
pub fn reconcile(carried: Vec<Carried>, old: &ScanResult, new: &ScanResult) -> Reconciled {
    reconcile_split(carried, &BTreeSet::new(), old, new).0
}

/// Carries the selection with the folders a reduced review split. A mark
/// stays only while each such folder around it is the same object and still
/// encloses it. Otherwise it would silently lose that folder's checks.
pub(super) fn reconcile_split(
    carried: Vec<Carried>,
    split_roots: &BTreeSet<NodeId>,
    old: &ScanResult,
    new: &ScanResult,
) -> (Reconciled, BTreeSet<NodeId>) {
    let scope = Scope::new(old, new);
    let folders: HashMap<NodeId, Option<NodeId>> = capture(old, split_roots.iter().copied())
        .iter()
        .map(|c| (c.node, scope.find(c).ok()))
        .collect();

    let protected = |c: &Carried, id| {
        folders.is_empty()
            || locate::ancestors(old, c.node)
                .filter_map(|p| folders.get(&p))
                .all(|f| f.is_some_and(|f| locate::is_below(new, id, f)))
    };

    let mut out = Reconciled::default();
    for c in carried {
        let found = scope.find(&c).and_then(|id| {
            protected(&c, id)
                .then_some(id)
                .ok_or(Reason::SplitUnverified)
        });
        match found {
            Ok(id) => out.kept.push(id),
            Err(reason) => out.dropped.push(Dropped {
                path: c.path,
                reason,
            }),
        }
    }
    out.dropped.sort_by(|a, b| a.path.cmp(&b.path));
    (out, folders.into_values().flatten().collect())
}

/// What the new scan says about where it looked, built once per
/// reconciliation (proportional to the number of roots).
struct Scope<'a> {
    new: &'a ScanResult,
    old: &'a ScanResult,
    /// Where descent may start: every tree, and every requested root that
    /// was matched to an entry (scanned, covered, duplicate) at its own
    /// resolved path — so an alias resolves through the scanner's identity
    /// match, not through text.
    entries: Vec<(&'a [u8], NodeId)>,
    /// Requested roots without an entry, by their recorded path.
    unavailable: Vec<(&'a Path, RootStatus)>,
    /// New root records by the request exactly as given.
    requests: HashMap<&'a OsStr, Vec<&'a RootRecord>>,
    /// Old entries that requested roots referred to, and those requests.
    old_roots: HashMap<NodeId, Vec<&'a OsStr>>,
}

/// One observation about a path that is not in the new result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Evidence {
    /// Components of the deepest location the observation covers.
    depth: usize,
    /// The observation establishes absence (otherwise: not examined).
    absent: bool,
}

impl Evidence {
    fn reason(self) -> Reason {
        if self.absent {
            Reason::Missing
        } else {
            Reason::NotExamined
        }
    }
}

fn components(p: &[u8]) -> usize {
    Path::new(OsStr::from_bytes(p)).components().count()
}

impl<'a> Scope<'a> {
    fn new(old: &'a ScanResult, new: &'a ScanResult) -> Scope<'a> {
        // The storage layer's entry points: every tree, and every requested
        // root matched to an entry at its resolved path.
        let entries: Vec<(&[u8], NodeId)> = new
            .entry_points()
            .iter()
            .map(|e| (e.path, e.node))
            .collect();
        let mut unavailable = Vec::new();
        let mut requests: HashMap<&OsStr, Vec<&RootRecord>> = HashMap::new();
        for r in new.roots() {
            requests.entry(r.requested.as_os_str()).or_default().push(r);
            if let (None, Some(p)) = (r.node, r.path.as_deref()) {
                unavailable.push((p, r.status));
            }
        }
        let mut old_roots: HashMap<NodeId, Vec<&OsStr>> = HashMap::new();
        for r in old.roots() {
            if let Some(n) = r.node {
                old_roots
                    .entry(n)
                    .or_default()
                    .push(r.requested.as_os_str());
            }
        }
        Scope {
            new,
            old,
            entries,
            unavailable,
            requests,
            old_roots,
        }
    }

    /// The carried entry in the new result, or why it cannot be kept.
    fn find(&self, c: &Carried) -> Result<NodeId, Reason> {
        let id = self.classify(c)?;
        c.fingerprint.check(&Fingerprint::of(self.new, id))?;
        Ok(id)
    }

    /// The entry now at the carried path, or why there is none. Precedence:
    ///
    /// 1. found by descending from any entry point;
    /// 2. otherwise the deepest observation decides: the deepest ancestor
    ///    reached in a tree (its complete listing lacks the next component,
    ///    or it is not a directory → `Missing`; unreadable, not scanned or
    ///    skipped → `NotExamined`), against a requested root recorded as
    ///    missing whose path covers the entry (`Missing`, but only if it
    ///    lies deeper than that ancestor: a listing that saw the root exist
    ///    contradicts it, and the conflict stays `NotExamined`);
    /// 3. no tree covers the path: a covering root that is inaccessible or
    ///    was not resolved → `NotExamined`;
    /// 4. no recorded path covers it: the requests the entry was reached
    ///    through in the old scan, made again (byte-identical) — missing →
    ///    `Missing`; inaccessible, not resolved, or now resolved somewhere
    ///    that does not cover the path → `NotExamined`;
    /// 5. otherwise `OutsideScope`.
    fn classify(&self, c: &Carried) -> Result<NodeId, Reason> {
        let path = c.path.as_slice();
        let mut tree: Option<Evidence> = None;
        for &(root, entry) in &self.entries {
            let Some(rest) = locate::below(root, path) else {
                continue;
            };
            match locate::descend_from(self.new, entry, rest) {
                Ok(id) => return Ok(id),
                Err((at, matched)) => {
                    let a = self.new.node(at);
                    let e = Evidence {
                        depth: components(root) + matched,
                        absent: !a.is_dir() || a.state() == State::Scanned,
                    };
                    tree = tree.max(Some(e));
                }
            }
        }

        let p = Path::new(OsStr::from_bytes(path));
        let missing_root = self
            .unavailable
            .iter()
            .filter(|(rp, st)| *st == RootStatus::Missing && p.starts_with(rp))
            .map(|(rp, _)| rp.components().count())
            .max();
        match (tree, missing_root) {
            (Some(t), Some(d)) if d > t.depth => return Err(Reason::Missing),
            (Some(t), _) => return Err(t.reason()),
            (None, Some(_)) => return Err(Reason::Missing),
            (None, None) => {}
        }
        if self.unavailable.iter().any(|(rp, _)| p.starts_with(rp)) {
            return Err(Reason::NotExamined);
        }

        let mut unknown = false;
        for req in self.requests_of(c.node) {
            for r in self.requests.get(req).into_iter().flatten() {
                match r.status {
                    RootStatus::Missing => return Err(Reason::Missing),
                    RootStatus::Inaccessible
                    | RootStatus::NotScanned
                    | RootStatus::Scanned
                    | RootStatus::Covered
                    | RootStatus::Duplicate => unknown = true,
                }
            }
        }
        Err(if unknown {
            Reason::NotExamined
        } else {
            Reason::OutsideScope
        })
    }

    /// Requests whose root, in the old scan, was `id` or an ancestor of it.
    fn requests_of(&self, id: NodeId) -> Vec<&'a OsStr> {
        let mut out = Vec::new();
        let mut cur = Some(id);
        while let Some(n) = cur {
            if let Some(r) = self.old_roots.get(&n) {
                out.extend(r.iter().copied());
            }
            cur = self.old.node(n).parent();
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::Meta;
    use crate::storage::{ChildSpec, ScanBuilder, ScanInfo};

    fn m(kind: Kind, ino: u64, btime: i64) -> Meta {
        Meta {
            kind,
            dev: 1,
            ino,
            nlink: 1,
            btime,
            ..Meta::default()
        }
    }

    /// /r/{d/ (ino 2) {f (ino 3)}, g (ino 4)} with overrides.
    fn tree(d: Meta, f: Option<Meta>, g: Meta) -> ScanResult {
        let mut b = ScanBuilder::new();
        let r = b
            .add_tree(b"/r", &m(Kind::Dir, 1, 5), State::Scanned)
            .unwrap();
        let first = b
            .add_children(
                r,
                [
                    ChildSpec {
                        name: b"d",
                        meta: Some(&d),
                        kind: d.kind,
                        state: State::Scanned,
                    },
                    ChildSpec {
                        name: b"g",
                        meta: Some(&g),
                        kind: g.kind,
                        state: State::Scanned,
                    },
                ],
            )
            .unwrap();
        if d.kind == Kind::Dir {
            b.add_children(
                first,
                [ChildSpec {
                    name: b"f",
                    meta: f.as_ref(),
                    kind: f.map_or(Kind::File, |f| f.kind),
                    state: if f.is_some() {
                        State::Scanned
                    } else {
                        State::Unreadable
                    },
                }],
            )
            .unwrap();
        }
        b.finish(Vec::new(), ScanInfo::default())
    }

    fn base() -> ScanResult {
        tree(
            m(Kind::Dir, 2, 5),
            Some(m(Kind::File, 3, 5)),
            m(Kind::File, 4, 5),
        )
    }

    fn carry(old: &ScanResult, paths: &[&str], new: &ScanResult) -> Reconciled {
        let ids = paths
            .iter()
            .map(|p| locate::find(old, p.as_bytes()).unwrap());
        reconcile(capture(old, ids), old, new)
    }

    fn reasons(r: &Reconciled) -> Vec<Reason> {
        r.dropped.iter().map(|d| d.reason).collect()
    }

    #[test]
    fn unchanged_entries_are_kept() {
        let (old, new) = (base(), base());
        let r = carry(&old, &["/r/d", "/r/d/f", "/r/g"], &new);
        assert_eq!(r.kept.len(), 3);
        assert!(r.dropped.is_empty());
    }

    #[test]
    fn modified_in_place_is_kept() {
        let old = base();
        let new = tree(
            m(Kind::Dir, 2, 5),
            Some(Meta {
                size: 999,
                mtime: 77,
                ..m(Kind::File, 3, 5)
            }),
            m(Kind::File, 4, 5),
        );
        assert_eq!(carry(&old, &["/r/d/f"], &new).kept.len(), 1);
    }

    #[test]
    fn replacements_are_dropped() {
        let old = base();
        // File replaced by another file (new inode), by a reused inode with
        // another birth time, by a symlink; directory replaced.
        for (new, path) in [
            (
                tree(
                    m(Kind::Dir, 2, 5),
                    Some(m(Kind::File, 9, 5)),
                    m(Kind::File, 4, 5),
                ),
                "/r/d/f",
            ),
            (
                tree(
                    m(Kind::Dir, 2, 5),
                    Some(m(Kind::File, 3, 6)),
                    m(Kind::File, 4, 5),
                ),
                "/r/d/f",
            ),
            (
                tree(
                    m(Kind::Dir, 2, 5),
                    Some(m(Kind::Symlink, 3, 5)),
                    m(Kind::File, 4, 5),
                ),
                "/r/d/f",
            ),
            (
                tree(
                    m(Kind::Dir, 8, 5),
                    Some(m(Kind::File, 3, 5)),
                    m(Kind::File, 4, 5),
                ),
                "/r/d",
            ),
            (
                tree(
                    m(Kind::Dir, 2, 9),
                    Some(m(Kind::File, 3, 5)),
                    m(Kind::File, 4, 5),
                ),
                "/r/d",
            ),
        ] {
            let r = carry(&old, &[path], &new);
            assert_eq!(reasons(&r), [Reason::Replaced], "{path}");
        }
    }

    #[test]
    fn same_inode_under_a_different_parent_is_another_entry() {
        // /r/d was replaced by a new directory holding another hard link
        // of the same file: same allocation, different namespace entry.
        let old = base();
        let new = tree(
            m(Kind::Dir, 8, 5),
            Some(m(Kind::File, 3, 5)),
            m(Kind::File, 4, 5),
        );
        assert_eq!(reasons(&carry(&old, &["/r/d/f"], &new)), [Reason::Replaced]);
    }

    #[test]
    fn a_pipe_mark_needs_the_same_precise_type() {
        let root = |special| {
            let mut b = ScanBuilder::new();
            let id = b
                .add_tree(b"/channel", &m(Kind::Other, 4, 5), State::Scanned)
                .unwrap();
            b.record_special(id, special);
            b.root_parents.insert(
                id,
                [AllocId {
                    dev: 1,
                    ino: 1,
                    btime: 5,
                }]
                .into(),
            );
            b.finish(vec![], ScanInfo::default())
        };

        let pipe = root(SpecialEvidence::Fifo);
        let socket = root(SpecialEvidence::Socket);
        let other = root(SpecialEvidence::None);
        let incomplete = root(SpecialEvidence::Unverified);
        assert_eq!(
            carry(&pipe, &["/channel"], &root(SpecialEvidence::Fifo))
                .kept
                .len(),
            1
        );

        assert_eq!(
            carry(&socket, &["/channel"], &root(SpecialEvidence::Socket))
                .kept
                .len(),
            1
        );

        for (old, new) in [
            (&pipe, &other),
            (&other, &pipe),
            (&socket, &pipe),
            (&pipe, &socket),
            (&socket, &other),
            (&other, &socket),
        ] {
            assert_eq!(reasons(&carry(old, &["/channel"], new)), [Reason::Replaced]);
        }

        for (old, new) in [
            (&pipe, &incomplete),
            (&socket, &incomplete),
            (&incomplete, &socket),
            (&incomplete, &pipe),
            (&incomplete, &incomplete),
        ] {
            assert_eq!(
                reasons(&carry(old, &["/channel"], new)),
                [Reason::Unverifiable]
            );
        }
    }

    #[test]
    fn file_root_requires_parent_evidence_on_both_sides() {
        let root = |known: bool| {
            let mut b = ScanBuilder::new();
            let id = b
                .add_tree(b"/r/g", &m(Kind::File, 4, 5), State::Scanned)
                .unwrap();
            if known {
                b.root_parents.insert(
                    id,
                    [AllocId {
                        dev: 1,
                        ino: 1,
                        btime: 5,
                    }]
                    .into(),
                );
            }
            b.finish(vec![], ScanInfo::default())
        };
        let known = root(true);
        let unknown = root(false);
        let tree = base();
        for (old, new) in [(&tree, &known), (&known, &tree), (&known, &known)] {
            assert_eq!(carry(old, &["/r/g"], new).kept.len(), 1);
        }
        for (old, new) in [(&known, &unknown), (&unknown, &known), (&unknown, &unknown)] {
            assert_eq!(reasons(&carry(old, &["/r/g"], new)), [Reason::Unverifiable]);
        }
    }

    #[test]
    fn missing_identity_is_never_assumed() {
        let old = base();
        let new = tree(m(Kind::Dir, 2, 5), None, m(Kind::File, 4, 5));
        assert_eq!(
            reasons(&carry(&old, &["/r/d/f"], &new)),
            [Reason::Unverifiable]
        );
        // No birth time on either side: (dev, ino) alone proves nothing.
        let old = tree(
            m(Kind::Dir, 2, 5),
            Some(m(Kind::File, 3, 0)),
            m(Kind::File, 4, 5),
        );
        let new = tree(
            m(Kind::Dir, 2, 5),
            Some(m(Kind::File, 3, 0)),
            m(Kind::File, 4, 5),
        );
        assert_eq!(
            reasons(&carry(&old, &["/r/d/f"], &new)),
            [Reason::Unverifiable]
        );
    }

    #[test]
    fn missing_outside_and_unexamined_paths() {
        let old = base();
        // /r/d is a file now: /r/d/f is gone.
        let new = tree(m(Kind::File, 2, 5), None, m(Kind::File, 4, 5));
        assert_eq!(reasons(&carry(&old, &["/r/d/f"], &new)), [Reason::Missing]);
        // Renamed: never followed.
        let mut b = ScanBuilder::new();
        let r = b
            .add_tree(b"/r", &m(Kind::Dir, 1, 5), State::Scanned)
            .unwrap();
        let gm = m(Kind::File, 4, 5);
        b.add_children(
            r,
            [ChildSpec {
                name: b"renamed",
                meta: Some(&gm),
                kind: Kind::File,
                state: State::Scanned,
            }],
        )
        .unwrap();
        let renamed = b.finish(Vec::new(), ScanInfo::default());
        assert_eq!(
            reasons(&carry(&old, &["/r/g"], &renamed)),
            [Reason::Missing]
        );
        // Narrower rescan.
        let mut b = ScanBuilder::new();
        b.add_tree(b"/r/d", &m(Kind::Dir, 2, 5), State::Unreadable)
            .unwrap();
        let narrow = b.finish(Vec::new(), ScanInfo::default());
        let r = carry(&old, &["/r/g", "/r/d/f"], &narrow);
        assert_eq!(reasons(&r), [Reason::NotExamined, Reason::OutsideScope]);
    }

    // ------------------------------------------ requested roots and scope

    /// A tree: path, state, and directory children `(name, ino)`, each with
    /// one file child `f` (ino + 100) when the tree is `Scanned`.
    type TreeSpec<'a> = (&'a [u8], u64, State, &'a [(&'a [u8], u64)]);

    /// Where a root record points: a tree root, or a child of one.
    #[derive(Clone, Copy)]
    enum At {
        Nothing,
        Tree(usize),
        Child(usize, usize),
    }

    fn rec(requested: &[u8], path: Option<&[u8]>, status: RootStatus, at: At) -> (RootRecord, At) {
        use std::path::PathBuf;
        let pb = |b: &[u8]| PathBuf::from(OsStr::from_bytes(b));
        (
            RootRecord {
                requested: pb(requested),
                path: path.map(pb),
                status,
                node: None,
                issue: None,
            },
            at,
        )
    }

    fn scan(trees: &[TreeSpec<'_>], roots: Vec<(RootRecord, At)>) -> ScanResult {
        let mut b = ScanBuilder::new();
        let mut ids = Vec::new();
        for &(path, ino, state, children) in trees {
            let t = b.add_tree(path, &m(Kind::Dir, ino, 5), state).unwrap();
            let metas: Vec<Meta> = children.iter().map(|&(_, i)| m(Kind::Dir, i, 5)).collect();
            let mut kids = Vec::new();
            if state == State::Scanned && !children.is_empty() {
                let first = b
                    .add_children(
                        t,
                        children
                            .iter()
                            .zip(&metas)
                            .map(|(&(name, _), meta)| ChildSpec {
                                name,
                                meta: Some(meta),
                                kind: Kind::Dir,
                                state: State::Scanned,
                            }),
                    )
                    .unwrap();
                for (k, &(_, i)) in children.iter().enumerate() {
                    let id = NodeId::from_index(first.index() + k);
                    let fm = m(Kind::File, i + 100, 5);
                    b.add_children(
                        id,
                        [ChildSpec {
                            name: b"f",
                            meta: Some(&fm),
                            kind: Kind::File,
                            state: State::Scanned,
                        }],
                    )
                    .unwrap();
                    kids.push(id);
                }
            }
            ids.push((t, kids));
        }
        let roots = roots
            .into_iter()
            .map(|(mut r, at)| {
                r.node = match at {
                    At::Nothing => None,
                    At::Tree(t) => Some(ids[t].0),
                    At::Child(t, k) => Some(ids[t].1[k]),
                };
                r
            })
            .collect();
        b.finish(roots, ScanInfo::default())
    }

    /// The old scan: `/r` with `d/f` and `e/f`, requested as `/r`.
    fn old_r() -> ScanResult {
        scan(
            &[(b"/r", 1, State::Scanned, &[(b"d", 2), (b"e", 3)])],
            vec![rec(b"/r", Some(b"/r"), RootStatus::Scanned, At::Tree(0))],
        )
    }

    fn carry_bytes(old: &ScanResult, paths: &[&[u8]], new: &ScanResult) -> Vec<(Vec<u8>, Reason)> {
        let ids = paths.iter().map(|p| locate::find(old, p).unwrap());
        let r = reconcile(capture(old, ids), old, new);
        assert!(r.kept.is_empty(), "kept {:?}", r.kept);
        r.dropped.into_iter().map(|d| (d.path, d.reason)).collect()
    }

    fn reasons_of(old: &ScanResult, paths: &[&str], new: &ScanResult) -> Vec<Reason> {
        let p: Vec<&[u8]> = paths.iter().map(|p| p.as_bytes()).collect();
        carry_bytes(old, &p, new)
            .into_iter()
            .map(|(_, r)| r)
            .collect()
    }

    #[test]
    fn unavailable_requested_roots_explain_their_entries() {
        let old = old_r();
        for (status, want) in [
            (RootStatus::Missing, Reason::Missing),
            (RootStatus::Inaccessible, Reason::NotExamined),
            (RootStatus::NotScanned, Reason::NotExamined),
        ] {
            let new = scan(&[], vec![rec(b"/r", Some(b"/r"), status, At::Nothing)]);
            // The root itself and a descendant.
            assert_eq!(
                reasons_of(&old, &["/r", "/r/d/f"], &new),
                [want, want],
                "{status:?}"
            );
        }
        // Cancelled before the root's path was known: the request itself
        // still covers what it reached before.
        let new = scan(
            &[],
            vec![rec(b"/r", None, RootStatus::NotScanned, At::Nothing)],
        );
        assert_eq!(reasons_of(&old, &["/r/d/f"], &new), [Reason::NotExamined]);
    }

    #[test]
    fn partial_resolution_and_narrower_scopes() {
        // Old: /r and /s. New: /r scanned (d removed), /s not resolved.
        let old = scan(
            &[
                (b"/r", 1, State::Scanned, &[(b"d", 2), (b"e", 3)]),
                (b"/s", 4, State::Scanned, &[(b"x", 5)]),
            ],
            vec![
                rec(b"/r", Some(b"/r"), RootStatus::Scanned, At::Tree(0)),
                rec(b"/s", Some(b"/s"), RootStatus::Scanned, At::Tree(1)),
            ],
        );
        let new = scan(
            &[(b"/r", 1, State::Scanned, &[(b"e", 3)])],
            vec![
                rec(b"/r", Some(b"/r"), RootStatus::Scanned, At::Tree(0)),
                rec(b"/s", Some(b"/s"), RootStatus::NotScanned, At::Nothing),
            ],
        );
        assert_eq!(
            reasons_of(&old, &["/r/d/f", "/s/x/f"], &new),
            [Reason::Missing, Reason::NotExamined]
        );
        // A rescan of /r only: /s is outside it, not missing.
        let narrow = scan(
            &[(b"/r", 1, State::Scanned, &[(b"d", 2), (b"e", 3)])],
            vec![rec(b"/r", Some(b"/r"), RootStatus::Scanned, At::Tree(0))],
        );
        assert_eq!(
            reasons_of(&old, &["/s/x/f"], &narrow),
            [Reason::OutsideScope]
        );
        // A rescan of /r/e only: the request differs, /r/d is outside.
        let narrower = scan(
            &[(b"/r/e", 3, State::Scanned, &[])],
            vec![rec(
                b"/r/e",
                Some(b"/r/e"),
                RootStatus::Scanned,
                At::Tree(0),
            )],
        );
        assert_eq!(
            reasons_of(&old, &["/r/d/f"], &narrower),
            [Reason::OutsideScope]
        );
    }

    #[test]
    fn split_folders_must_still_enclose_their_marks() {
        let root =
            |path: &'static [u8], tree| rec(path, Some(path), RootStatus::Scanned, At::Tree(tree));
        let old = old_r();

        let split = |paths: &[&str], new| {
            let ids = |paths: &[&str]| -> BTreeSet<NodeId> {
                let find = |p: &&str| locate::find(&old, p.as_bytes()).unwrap();
                paths.iter().map(find).collect()
            };

            let marks = capture(&old, ids(&["/r/d/f", "/r/e/f"]).into_iter());
            reconcile_split(marks, &ids(paths), &old, new)
        };

        let same = old_r();
        let (marks, folders) = split(&["/r", "/r/d"], &same);
        assert_eq!((marks.kept.len(), folders.len()), (2, 2));

        // Replacing one folder drops only the marks it protected. The file
        // below it is a different entry anyway.
        let replaced = scan(
            &[(b"/r", 1, State::Scanned, &[(b"d", 9), (b"e", 3)])],
            vec![root(b"/r", 0)],
        );
        let (marks, folders) = split(&["/r/d"], &replaced);
        assert_eq!(marks.kept, [locate::find(&replaced, b"/r/e/f").unwrap()]);
        assert_eq!(reasons(&marks), [Reason::Replaced]);
        assert!(folders.is_empty());

        // A narrower rescan still finds the mark, but not its folder. In
        // the second scan both exist and the folder no longer encloses it.
        let e: TreeSpec<'_> = (b"/r/e", 3, State::Scanned, &[]);
        let narrow = scan(&[e], vec![root(b"/r/e", 0)]);
        let apart = scan(
            &[(b"/r", 1, State::Scanned, &[(b"d", 2)]), e],
            vec![root(b"/r", 0), root(b"/r/e", 1)],
        );

        for new in [&narrow, &apart] {
            let mark = capture(&old, [locate::find(&old, b"/r/e").unwrap()].into_iter());
            assert_eq!(reconcile(mark.clone(), &old, new).kept.len(), 1);
            let folder = [locate::find(&old, b"/r").unwrap()].into();
            let (marks, _) = reconcile_split(mark, &folder, &old, new);
            assert_eq!(reasons(&marks), [Reason::SplitUnverified]);
            assert_eq!(marks.dropped[0].path, b"/r/e");
        }
    }

    #[test]
    fn listings_outrank_root_records() {
        let old = old_r();
        // /r and /r/d requested; /r/d now missing, and /r's complete
        // listing agrees.
        let new = scan(
            &[(b"/r", 1, State::Scanned, &[(b"e", 3)])],
            vec![
                rec(b"/r", Some(b"/r"), RootStatus::Scanned, At::Tree(0)),
                rec(b"/r/d", Some(b"/r/d"), RootStatus::Missing, At::Nothing),
            ],
        );
        assert_eq!(reasons_of(&old, &["/r/d/f"], &new), [Reason::Missing]);
        // /r/d inaccessible, but /r's complete listing no longer has it.
        let new = scan(
            &[(b"/r", 1, State::Scanned, &[(b"e", 3)])],
            vec![
                rec(b"/r", Some(b"/r"), RootStatus::Scanned, At::Tree(0)),
                rec(
                    b"/r/d",
                    Some(b"/r/d"),
                    RootStatus::Inaccessible,
                    At::Nothing,
                ),
            ],
        );
        assert_eq!(reasons_of(&old, &["/r/d/f"], &new), [Reason::Missing]);
        // /r unreadable: its listing says nothing; the deeper missing root
        // record does.
        let new = scan(
            &[(b"/r", 1, State::Unreadable, &[])],
            vec![
                rec(b"/r", Some(b"/r"), RootStatus::Scanned, At::Tree(0)),
                rec(b"/r/d", Some(b"/r/d"), RootStatus::Missing, At::Nothing),
            ],
        );
        assert_eq!(
            reasons_of(&old, &["/r/d/f", "/r/e/f"], &new),
            [Reason::Missing, Reason::NotExamined]
        );
        // /r/d listed (it exists) but unreadable, while its own root record
        // says missing: the observations conflict, so existence is unknown.
        let mut b = ScanBuilder::new();
        let r = b
            .add_tree(b"/r", &m(Kind::Dir, 1, 5), State::Scanned)
            .unwrap();
        let dm = m(Kind::Dir, 2, 5);
        b.add_children(
            r,
            [ChildSpec {
                name: b"d",
                meta: Some(&dm),
                kind: Kind::Dir,
                state: State::Unreadable,
            }],
        )
        .unwrap();
        let mut roots = vec![
            rec(b"/r", Some(b"/r"), RootStatus::Scanned, At::Nothing).0,
            rec(b"/r/d", Some(b"/r/d"), RootStatus::Missing, At::Nothing).0,
        ];
        roots[0].node = Some(r);
        let new = b.finish(roots, ScanInfo::default());
        assert_eq!(reasons_of(&old, &["/r/d/f"], &new), [Reason::NotExamined]);
    }

    #[test]
    fn covered_and_duplicate_roots_are_entry_points() {
        // The old scan reached the entries through an alias of /r (another
        // path to the same directory); the new one covers that alias inside
        // /data/r (matched by identity), or lists it as a duplicate.
        let old = scan(
            &[(b"/r", 1, State::Scanned, &[(b"d", 2), (b"e", 3)])],
            vec![rec(b"/r", Some(b"/r"), RootStatus::Scanned, At::Tree(0))],
        );
        for status in [RootStatus::Covered, RootStatus::Duplicate] {
            let new = scan(
                &[(b"/data", 9, State::Scanned, &[(b"r", 1)])],
                vec![
                    rec(b"/data", Some(b"/data"), RootStatus::Scanned, At::Tree(0)),
                    rec(b"/r", Some(b"/r"), status, At::Child(0, 0)),
                ],
            );
            let ids = [locate::find(&old, b"/r").unwrap()].into_iter();
            let r = reconcile(capture(&old, ids), &old, &new);
            assert_eq!(r.kept.len(), 1, "{status:?}: {:?}", r.dropped);
            // Below it: d is not in /data/r's complete listing.
            assert_eq!(reasons_of(&old, &["/r/d/f"], &new), [Reason::Missing]);
        }
    }

    #[test]
    fn requests_map_aliased_roots() {
        // `/tmp/x` resolved to `/private/tmp/x` before; now it cannot be
        // resolved, and its record carries only the lexical path.
        let old = scan(
            &[(b"/private/tmp/x", 1, State::Scanned, &[(b"d", 2)])],
            vec![rec(
                b"/tmp/x",
                Some(b"/private/tmp/x"),
                RootStatus::Scanned,
                At::Tree(0),
            )],
        );
        for (status, want) in [
            (RootStatus::Missing, Reason::Missing),
            (RootStatus::Inaccessible, Reason::NotExamined),
        ] {
            let new = scan(
                &[],
                vec![rec(b"/tmp/x", Some(b"/tmp/x"), status, At::Nothing)],
            );
            assert_eq!(reasons_of(&old, &["/private/tmp/x/d/f"], &new), [want]);
        }
        // The same request now resolves elsewhere: the old location was not
        // examined.
        let new = scan(
            &[(b"/other/x", 7, State::Scanned, &[])],
            vec![rec(
                b"/tmp/x",
                Some(b"/other/x"),
                RootStatus::Scanned,
                At::Tree(0),
            )],
        );
        assert_eq!(
            reasons_of(&old, &["/private/tmp/x/d/f"], &new),
            [Reason::NotExamined]
        );
        // Never folded: another request that differs only in case.
        let new = scan(
            &[],
            vec![rec(
                b"/TMP/x",
                Some(b"/TMP/x"),
                RootStatus::Missing,
                At::Nothing,
            )],
        );
        assert_eq!(
            reasons_of(&old, &["/private/tmp/x/d/f"], &new),
            [Reason::OutsideScope]
        );
    }

    #[test]
    fn containment_respects_component_boundaries() {
        let old = scan(
            &[(b"/rs", 1, State::Scanned, &[(b"d", 2)])],
            vec![rec(b"/rs", Some(b"/rs"), RootStatus::Scanned, At::Tree(0))],
        );
        // /r is missing, /r/./q is missing (lexical path): neither covers
        // /rs. The request /rs is gone from the new scan.
        let new = scan(
            &[(b"/r", 3, State::Scanned, &[])],
            vec![
                rec(b"/r", Some(b"/r"), RootStatus::Scanned, At::Tree(0)),
                rec(b"/r/./q", Some(b"/r/./q"), RootStatus::Missing, At::Nothing),
            ],
        );
        assert_eq!(reasons_of(&old, &["/rs/d/f"], &new), [Reason::OutsideScope]);
        // A lexical record path still covers by components.
        let old = scan(
            &[(b"/q/r", 1, State::Scanned, &[(b"d", 2)])],
            vec![rec(
                b"/q/r",
                Some(b"/q/r"),
                RootStatus::Scanned,
                At::Tree(0),
            )],
        );
        let new = scan(
            &[],
            vec![rec(
                b"q/r",
                Some(b"/q/./r"),
                RootStatus::Missing,
                At::Nothing,
            )],
        );
        assert_eq!(reasons_of(&old, &["/q/r/d/f"], &new), [Reason::Missing]);
    }

    #[test]
    fn non_utf8_roots_are_matched_by_bytes() {
        let old = scan(
            &[(b"/r\xff", 1, State::Scanned, &[(b"d\xfe", 2)])],
            vec![rec(
                b"/r\xff",
                Some(b"/r\xff"),
                RootStatus::Scanned,
                At::Tree(0),
            )],
        );
        let new = scan(
            &[],
            vec![rec(
                b"/r\xff",
                Some(b"/r\xff"),
                RootStatus::Missing,
                At::Nothing,
            )],
        );
        assert_eq!(
            carry_bytes(&old, &[b"/r\xff/d\xfe/f"], &new),
            [(b"/r\xff/d\xfe/f".to_vec(), Reason::Missing)]
        );
        // A different invalid byte is a different root.
        let new = scan(
            &[],
            vec![rec(
                b"/r\xfe",
                Some(b"/r\xfe"),
                RootStatus::Missing,
                At::Nothing,
            )],
        );
        assert_eq!(
            carry_bytes(&old, &[b"/r\xff/d\xfe/f"], &new),
            [(b"/r\xff/d\xfe/f".to_vec(), Reason::OutsideScope)]
        );
    }
}
