//! Latest observed modification within each physical scan subtree. This
//! index is independent of report visibility, selection and presentation.

use super::units::rfc3339_utc;
use crate::storage::{IssueOp, Node, NodeId, ScanIdentity, ScanResult};
use serde::{Serialize, Serializer};
use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

const CHECK_EVERY: usize = 4096;

/// Shared by every view of this scan that requests tree evidence.
#[derive(Clone)]
pub struct TreeTimes(Arc<Index>);

impl TreeTimes {
    pub fn build(scan: &ScanResult) -> Self {
        match Self::try_build(scan, || Ok::<_, std::convert::Infallible>(())) {
            Ok(times) => times,
            Err(never) => match never {},
        }
    }

    pub(crate) fn try_build<E>(
        scan: &ScanResult,
        check: impl Fn() -> Result<(), E>,
    ) -> Result<Self, E> {
        check()?;
        let mut slots = Vec::with_capacity(scan.len());

        while slots.len() < scan.len() {
            check()?;
            slots.resize(
                slots.len().saturating_add(CHECK_EVERY).min(scan.len()),
                Slot::Unknown,
            );
        }

        // A name that vanished before lstat has no child slot. Its warning
        // lives on the parent. Keep the gap local without changing Stats.
        for (i, (owner, issue)) in scan.issue_records().enumerate() {
            if i.is_multiple_of(CHECK_EVERY) {
                check()?;
            }

            if issue.op == IssueOp::Lstat && issue.warning {
                slots[owner.index()] = Slot::Vanished;
            }
        }

        // Children are appended after their parent. Their consecutive slots
        // are in bytewise name order even when entire listings arrive out of
        // order. Starting with self and replacing only on a strict increase
        // therefore picks the first winner in preorder.
        for i in (0..scan.len()).rev() {
            if i.is_multiple_of(CHECK_EVERY) {
                check()?;
            }

            let id = NodeId::from_index(i);
            let node = scan.node(id);

            if node.state().skipped() {
                slots[i] = Slot::Unknown;
                continue;
            }

            let mut latest =
                (node.has_meta() && node.mtime_ns() != 0).then_some((node.mtime_ns(), id));
            let mut gap =
                latest.is_none() || node.state().incomplete() || matches!(slots[i], Slot::Vanished);

            for child in node.children() {
                // Also bound cancellation latency for a single wide listing.
                if child.index().is_multiple_of(CHECK_EVERY) {
                    check()?;
                }

                let slot = slots[child.index()];
                gap |= !matches!(slot, Slot::Known(_));

                if let Slot::Known(winner) | Slot::Partial(winner) = slot {
                    let time = scan.node(winner).mtime_ns();

                    if latest.is_none_or(|(best, _)| time > best) {
                        latest = Some((time, winner));
                    }
                }
            }

            slots[i] = match latest {
                Some((_, winner)) if gap => Slot::Partial(winner),
                Some((_, winner)) => Slot::Known(winner),
                None => Slot::Unknown,
            };
        }

        check()?;
        Ok(Self(Arc::new(Index {
            scan: scan.identity().clone(),
            slots,
        })))
    }

    pub fn belongs_to(&self, scan: &ScanResult) -> bool {
        &self.0.scan == scan.identity()
    }

    /// A missing lookup denotes a foreign scan or invalid ID. Unknown
    /// evidence on a valid row is an explicit result.
    #[inline]
    pub fn get<'a>(&self, scan: &'a ScanResult, id: NodeId) -> Option<TreeTime<'a>> {
        if !self.belongs_to(scan) {
            return None;
        }

        let (status, contributor) = match *self.0.slots.get(id.index())? {
            Slot::Unknown | Slot::Vanished => (TreeStatus::Unknown, None),
            Slot::Known(winner) => (TreeStatus::Known, Some(scan.node(winner))),
            Slot::Partial(winner) => (TreeStatus::Partial, Some(scan.node(winner))),
        };

        Some(TreeTime {
            status,
            contributor,
        })
    }

    /// Retained heap storage for the per-node table, excluding the shared header.
    pub fn table_bytes(&self) -> usize {
        self.0.slots.capacity() * size_of::<Slot>()
    }
}

impl fmt::Debug for TreeTimes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TreeTimes")
            .field("rows", &self.0.slots.len())
            .finish()
    }
}

// Query and listing keys compare handles in constant time, never the table.
impl PartialEq for TreeTimes {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for TreeTimes {}

impl Hash for TreeTimes {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

struct Index {
    scan: ScanIdentity,
    slots: Vec<Slot>,
}

#[derive(Clone, Copy)]
enum Slot {
    Unknown,
    Known(NodeId),
    Partial(NodeId),
    /// Temporary marker on the parent, consumed by the reverse pass.
    Vanished,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TreeStatus {
    Known,
    Partial,
    Unknown,
}

impl TreeStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Known => "known",
            Self::Partial => "partial",
            Self::Unknown => "unknown",
        }
    }
}

/// The winner borrows its own scan. Reconstruct its path only for a
/// displayed contributor, never during aggregation, filtering or sorting.
#[derive(Clone, Copy)]
pub struct TreeTime<'a> {
    pub status: TreeStatus,
    pub contributor: Option<Node<'a>>,
}

impl TreeTime<'_> {
    pub fn mtime_ns(self) -> Option<i64> {
        self.contributor.map(|n| n.mtime_ns())
    }

    /// Map the signed range to an unsigned rank. Move the unused epoch
    /// sentinel below i64::MIN so even pre-1970 observations sort correctly.
    pub(crate) fn rank(self) -> u64 {
        self.mtime_ns()
            .map_or(0, |ns| (ns as u64 ^ (1 << 63)) + u64::from(ns < 0))
    }
}

impl fmt::Debug for TreeTime<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TreeTime")
            .field("status", &self.status)
            .field("contributor", &self.contributor.map(|n| n.id()))
            .finish()
    }
}

impl Serialize for TreeTime<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("status", &self.status)?;

        if let Some(node) = self.contributor {
            let mut path = Vec::new();
            node.path_bytes(&mut path);
            map.serialize_entry("modified_at", &rfc3339_utc(node.mtime_ns()))?;
            map.serialize_entry("path", &super::json_string(&path))?;

            if std::str::from_utf8(&path).is_err() {
                map.serialize_entry("path_b64", &super::base64(&path))?;
            }
        }

        map.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::{Kind, Meta};
    use crate::storage::{ChildSpec, ScanBuilder, ScanInfo, State};
    use std::cell::Cell;

    #[test]
    fn fold_uses_preorder_and_binds_gaps_and_winners_to_one_scan() {
        let meta = |mtime| Meta {
            kind: Kind::Dir,
            mtime,
            ..Default::default()
        };
        let mut builder = ScanBuilder::new();
        let root = builder
            .add_tree(b"/r", &meta(i64::MIN), State::Scanned)
            .unwrap();
        let old = meta(-100);
        let tied = meta(-1);
        let newer = meta(i64::MAX);
        let children = [
            (b"a", Some(&old), State::Scanned),
            (b"b", Some(&tied), State::Scanned),
            (b"c", None, State::Scanned),
            (b"d", Some(&newer), State::AlreadyVisited),
            (b"e", Some(&old), State::NotScanned),
        ];
        let first = builder
            .add_children(
                root,
                children.map(|(name, meta, state)| ChildSpec {
                    name,
                    meta,
                    state,
                    kind: Kind::Dir,
                }),
            )
            .unwrap();
        let child = |offset| NodeId::from_index(first.index() + offset);
        let spec = |m| ChildSpec {
            name: b"file",
            meta: Some(m),
            state: State::Scanned,
            kind: Kind::Dir,
        };

        // Later siblings finish first. The first preorder winner has the
        // highest arena ID, including a tie with the next directory itself.
        builder.add_children(child(2), [spec(&old)]).unwrap();
        builder.add_children(child(1), [spec(&tied)]).unwrap();
        let winner = builder.add_children(child(0), [spec(&tied)]).unwrap();
        let scan = builder.finish(
            vec![],
            ScanInfo {
                interrupted: true,
                ..Default::default()
            },
        );
        let times = TreeTimes::build(&scan);

        let evidence = |id| {
            let t = times.get(&scan, id).unwrap();
            (t.status, t.contributor.map(|n| n.id()), t.mtime_ns())
        };

        assert_eq!(
            evidence(root),
            (TreeStatus::Partial, Some(winner), Some(-1))
        );
        assert_eq!(evidence(first), (TreeStatus::Known, Some(winner), Some(-1)));
        assert_eq!(
            evidence(child(1)),
            (TreeStatus::Known, Some(child(1)), Some(-1))
        );
        assert_eq!(evidence(child(2)).0, TreeStatus::Partial);
        assert_eq!(evidence(child(2)).2, Some(-100));
        assert_eq!(evidence(child(3)), (TreeStatus::Unknown, None, None));
        assert_eq!(
            evidence(child(4)),
            (TreeStatus::Partial, Some(child(4)), Some(-100))
        );
        assert_eq!(times.table_bytes(), 8 * scan.len());
        assert!(times.get(&scan, NodeId::from_index(scan.len())).is_none());
        let other = ScanBuilder::new().finish(vec![], ScanInfo::default());
        assert!(!times.belongs_to(&other));
        assert!(times.get(&other, root).is_none());

        let calls = Cell::new(0);
        let stopped = TreeTimes::try_build(&scan, || {
            calls.set(calls.get() + 1);
            if calls.get() == 2 {
                Err("stop")
            } else {
                Ok(())
            }
        });
        assert_eq!(stopped.unwrap_err(), "stop");
        assert_eq!(calls.get(), 2);
    }
}
