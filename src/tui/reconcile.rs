//! Selection across rescans (docs/tui.md, *Selection across rescans*).
//!
//! Node ids are only valid within one result, so the selection is carried
//! to a new result by path (raw bytes) — but a path is only a name. An
//! entry stays selected only if the new result has, at exactly the same
//! path, an entry that is demonstrably the same object:
//!
//! * same kind;
//! * same `(device, inode, birth time)` ([`crate::storage::Node::object_id`]):
//!   a reused inode number has a different birth time;
//! * for a non-directory, the same parent directory `(device, inode)`
//!   (namespace-entry identity: a different hard link that now sits at
//!   this path through a replaced parent is not the selected entry).
//!
//! Anything else drops the entry with a reason. Identity is never inferred
//! from a matching `(device, inode)` alone, never followed to another path
//! (renames, other hard links) and never assumed when metadata or birth time
//! is missing. Content changes (size, modification time) of the same
//! object keep the selection: identity is not content.
//!
//! This is a selection-safety measure for presentation; it does not
//! revalidate the live filesystem.

use super::locate::{self, Lookup};
use crate::platform::Kind;
use crate::storage::{AllocId, NodeId, ScanResult, State};

/// Why a selected entry was not carried to the new result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Reason {
    /// The path is not in the new result (inside its scanned trees).
    Missing,
    /// The path lies outside every tree of the new result (a narrower
    /// rescan).
    OutsideScope,
    /// A parent directory was not read by the rescan (unreadable, cancelled
    /// or skipped by policy): existence is unknown.
    NotExamined,
    /// A different object is at this path now.
    Replaced,
    /// Metadata or birth time is unavailable on either side: sameness
    /// cannot be established.
    Unverifiable,
}

impl Reason {
    pub fn label(self) -> &'static str {
        match self {
            Reason::Missing => "path no longer exists",
            Reason::OutsideScope => "outside the rescanned scope",
            Reason::NotExamined => "not examined by the rescan (parent unreadable or skipped)",
            Reason::Replaced => "a different object is at this path now",
            Reason::Unverifiable => "identity could not be established",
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
    object: Option<AllocId>,
    /// Parent directory `(device, inode)`; `None` for a tree root or a
    /// parent without metadata.
    parent: Option<(u64, u64)>,
}

impl Fingerprint {
    pub fn of(res: &ScanResult, id: NodeId) -> Fingerprint {
        let n = res.node(id);
        let parent = n
            .parent()
            .map(|p| res.node(p))
            .filter(|p| p.has_meta())
            .map(|p| {
                let f = p.file_id();
                (f.dev, f.ino)
            });
        Fingerprint {
            kind: n.kind(),
            object: n.object_id(),
            parent,
        }
    }

    /// Whether `new` is demonstrably the same object as `self`.
    pub fn check(&self, new: &Fingerprint) -> Result<(), Reason> {
        if self.kind != new.kind {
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
        if self.kind != Kind::Dir
            && let (Some(a), Some(b)) = (self.parent, new.parent)
            && a != b
        {
            return Err(Reason::Replaced);
        }
        Ok(())
    }
}

/// A selected entry captured from the old result.
#[derive(Debug, Clone)]
pub struct Carried {
    pub path: Vec<u8>,
    pub fingerprint: Fingerprint,
}

pub fn capture(res: &ScanResult, ids: impl Iterator<Item = NodeId>) -> Vec<Carried> {
    ids.map(|id| Carried {
        path: locate::path_of(res, id),
        fingerprint: Fingerprint::of(res, id),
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

pub fn reconcile(carried: Vec<Carried>, new: &ScanResult) -> Reconciled {
    let mut out = Reconciled::default();
    for c in carried {
        let reason = match locate::lookup(new, &c.path) {
            Lookup::Found(id) => match c.fingerprint.check(&Fingerprint::of(new, id)) {
                Ok(()) => {
                    out.kept.push(id);
                    continue;
                }
                Err(r) => r,
            },
            Lookup::Outside => Reason::OutsideScope,
            Lookup::Below(anc) => {
                let a = new.node(anc);
                // A directory whose listing was committed would have
                // listed the next component; a non-directory has none.
                if !a.is_dir() || a.state() == State::Scanned {
                    Reason::Missing
                } else {
                    Reason::NotExamined
                }
            }
        };
        out.dropped.push(Dropped {
            path: c.path,
            reason,
        });
    }
    out.dropped.sort_by(|a, b| a.path.cmp(&b.path));
    out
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
        reconcile(capture(old, ids), new)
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
}
