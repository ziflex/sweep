//! A sparse view of the last scan, shared by browsing and its queries.
//! The receipt refers to namespace entries in exactly one arena. A removed
//! link never hides another name for the same allocation.

use super::{Record, engine};
use crate::platform::Kind;
use crate::storage::{Node, NodeId, ScanIdentity, ScanResult, Stats, locate};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Operation {
    Removed,
    Failed,
    Uncertain,
    FailedUncertain,
    Unattempted,
}

impl Operation {
    fn at(r: &engine::Report, i: usize) -> Self {
        if i < r.removed {
            Self::Removed
        } else if r.interrupted_step == Some(r.request.order()[i]) {
            Self::Uncertain
        } else if let Some(a) = r.attempts.get(i) {
            if a.call.is_ok() {
                Self::Uncertain
            } else if a.uncertainty.is_some() || a.observed != engine::Observation::Remains {
                Self::FailedUncertain
            } else {
                Self::Failed
            }
        } else {
            Self::Unattempted
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Removed => "removed",
            Self::Failed => "failed",
            Self::Uncertain => "uncertain",
            Self::FailedUncertain => "failed, uncertain",
            Self::Unattempted => "unattempted",
        }
    }
}

#[derive(Debug)]
struct Changes {
    scan: ScanIdentity,
    operations: HashMap<NodeId, Operation>,
    adjusted: HashMap<NodeId, Stats>,
    totals: Stats,
    uncertain: HashSet<NodeId>,
    unknown: bool,
    unique_pending: bool,
}

/// Empty on an ordinary scan. A dispatched outcome, even one with no
/// confirmed removals, stays provisional until a new result is installed.
#[derive(Debug, Default, Clone)]
pub struct Projection(Option<Arc<Changes>>);

impl Projection {
    pub(super) fn build(scan: &ScanResult, record: &Record) -> Self {
        let mut changes = Changes {
            scan: scan.identity().clone(),
            operations: HashMap::new(),
            adjusted: HashMap::new(),
            totals: *scan.totals(),
            uncertain: HashSet::new(),
            unknown: false,
            unique_pending: false,
        };
        if let Some(r) = &record.report
            && r.request.scan().identity() == scan.identity()
        {
            changes.apply(scan, r);
        } else {
            changes.unknown = true;
        }
        Self(Some(Arc::new(changes)))
    }

    pub(in crate::tui) fn active(&self) -> bool {
        self.0.is_some()
    }

    pub(in crate::tui) fn belongs_to(&self, scan: &ScanResult) -> bool {
        self.0.as_ref().is_none_or(|c| &c.scan == scan.identity())
    }

    pub(in crate::tui) fn hidden(&self, id: NodeId) -> bool {
        self.0.as_ref().is_some_and(|c| c.removed(id))
    }

    pub(in crate::tui) fn status(&self, id: NodeId) -> Option<&'static str> {
        self.0.as_ref()?.operations.get(&id).map(|op| op.label())
    }

    pub(in crate::tui) fn stats(&self, n: &Node<'_>) -> Stats {
        self.0
            .as_ref()
            .and_then(|c| c.adjusted.get(&n.id()).copied())
            .unwrap_or_else(|| n.stats())
    }

    pub(in crate::tui) fn totals<'a>(&'a self, scan: &'a ScanResult) -> &'a Stats {
        self.0.as_ref().map_or_else(|| scan.totals(), |c| &c.totals)
    }

    pub(in crate::tui) fn unique_pending(&self) -> bool {
        self.0.as_ref().is_some_and(|c| c.unique_pending)
    }

    /// A known ambiguous call affects that entry and its ancestors. With
    /// no receipt we cannot even locate the uncertain effect.
    pub(in crate::tui) fn unknown(&self, id: Option<NodeId>) -> bool {
        self.0.as_ref().is_some_and(|c| {
            c.unknown || id.map_or_else(|| !c.uncertain.is_empty(), |id| c.uncertain.contains(&id))
        })
    }
}

impl Record {
    pub(super) fn operation_label(r: &engine::Report, i: usize) -> &'static str {
        Operation::at(r, i).label()
    }
}

impl Changes {
    fn removed(&self, id: NodeId) -> bool {
        self.operations.get(&id) == Some(&Operation::Removed)
    }

    fn apply(&mut self, scan: &ScanResult, report: &engine::Report) {
        let order = report.request.order();
        self.operations.reserve(order.len());
        for (i, &id) in order.iter().enumerate() {
            let op = Operation::at(report, i);
            self.operations.insert(id, op);
            if matches!(op, Operation::Uncertain | Operation::FailedUncertain) {
                self.uncertain
                    .extend(std::iter::successors(Some(id), |&n| scan.node(n).parent()));
            }
            if matches!(
                op,
                Operation::Removed | Operation::Uncertain | Operation::FailedUncertain
            ) && scan.node(id).link_group().is_some_and(|g| g.paths > 1)
            {
                // The scan's first-path attribution may move to a surviving
                // name. Defer it instead of traversing to find a new owner.
                self.unique_pending = true;
            }
        }
        // A separately scanned nested root can also have a zero-byte
        // placeholder in the covering tree. Only suppress a matching
        // observation at a scanner-established spelling.
        if scan.trees().len() > 1 && scan.trees().iter().any(|&id| self.removed(id)) {
            for a in locate::attachments(scan) {
                if self.removed(a.tree)
                    && let Some(id) = a.representation
                {
                    let n = scan.node(id);
                    let root = scan.node(a.tree);
                    if n.state().skipped()
                        && n.kind() == root.kind()
                        && n.object_id().is_some()
                        && n.object_id() == root.object_id()
                    {
                        self.operations.insert(id, Operation::Removed);
                    }
                }
            }
        }

        // The confirmed prefix is postorder. Subtract the stored stats of
        // each maximal removed subtree once, folding siblings before walking
        // up the surviving parent chain. Root rows may alias the same tree.
        let mut parents = HashMap::<NodeId, Stats>::new();
        for (&id, &op) in &self.operations {
            if op != Operation::Removed {
                continue;
            }
            let n = scan.node(id);
            let Some(parent) = n.parent() else {
                subtract(&mut self.totals, &n.stats());
                continue;
            };
            if self.removed(parent) {
                continue;
            }
            let delta = parents.entry(parent).or_default();
            delta.add(&n.stats());
            // The node's own kind counts only in its ancestors.
            if !n.state().skipped() {
                match n.kind() {
                    Kind::Dir => delta.dirs += 1,
                    Kind::File => delta.files += 1,
                    Kind::Symlink => delta.symlinks += 1,
                    _ => delta.others += 1,
                }
            }
        }
        for (parent, delta) in parents {
            subtract(&mut self.totals, &delta);
            for id in std::iter::successors(Some(parent), |&n| scan.node(n).parent()) {
                let stats = self
                    .adjusted
                    .entry(id)
                    .or_insert_with(|| scan.node(id).stats());
                subtract(stats, &delta);
            }
        }
    }
}

fn subtract(s: &mut Stats, delta: &Stats) {
    s.files -= delta.files;
    s.dirs -= delta.dirs;
    s.symlinks -= delta.symlinks;
    s.others -= delta.others;
    s.logical -= delta.logical;
    s.allocated -= delta.allocated;
    s.unique -= delta.unique;
    s.skipped -= delta.skipped;
    s.warnings -= delta.warnings;
    s.errors -= delta.errors;
    // Incomplete subtrees cannot be removed. Keep all lower bounds.
}
