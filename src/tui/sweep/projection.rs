//! A sparse view of the last scan, shared by browsing and its queries.
//! The receipt refers to namespace entries in exactly one arena. A removed
//! link never hides another name for the same allocation.

use super::{Record, engine};
use crate::platform::{Kind, SpecialEvidence};
use crate::storage::{AllocId, Node, NodeId, ScanIdentity, ScanResult, Stats, locate};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use engine::Status as Operation;

pub(super) fn label(op: Operation) -> &'static str {
    match op {
        Operation::Removed => "removed",
        Operation::Failed | Operation::Denied => "failed",
        Operation::Uncertain => "uncertain",
        Operation::FailedUncertain => "failed, uncertain",
        Operation::Skipped => "skipped",
        Operation::Kept => "kept",
        Operation::Unattempted => "unattempted",
    }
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

    /// A missing receipt cannot establish which marks are unfinished.
    /// Uncertainty also covers each enclosing directory in this arena.
    pub(in crate::tui) fn unfinished(&self, id: NodeId) -> bool {
        self.0.as_ref().is_some_and(|c| {
            c.operations.contains_key(&id) && !c.removed(id) && !self.unknown(Some(id))
        })
    }

    pub(in crate::tui) fn status(&self, id: NodeId) -> Option<&'static str> {
        self.0.as_ref()?.operations.get(&id).copied().map(label)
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

// A covering tree may use a different spelling for any ancestor. Match
// directories by object, but require the actual entry for other kinds:
// allocation identity alone would also hide surviving hard links.
#[derive(PartialEq, Eq, Hash)]
enum Entry<'a> {
    Directory(AllocId),
    Named {
        parent: AllocId,
        name: &'a [u8],
        kind: Kind,
        special: SpecialEvidence,
        object: AllocId,
    },
}

impl<'a> Entry<'a> {
    fn observed(scan: &ScanResult, n: Node<'a>) -> Option<Self> {
        let object = n.object_id()?;
        Some(if n.is_dir() {
            Self::Directory(object)
        } else {
            Self::Named {
                parent: engine::parent_id(scan, n).ok()?,
                name: locate::components(n.name_bytes()).next_back()?,
                kind: n.kind(),
                special: n.special(),
                object,
            }
        })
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

impl Changes {
    fn removed(&self, id: NodeId) -> bool {
        self.operations.get(&id) == Some(&Operation::Removed)
    }

    fn apply(&mut self, scan: &ScanResult, report: &engine::Report) {
        self.operations.reserve(report.request.order().len());

        for (id, outcome) in report.entries() {
            let op = outcome.status();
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
        self.hide_placeholders(scan);

        // Charge each maximal removed subtree once. Collect surviving
        // ancestors parent-first, stopping at the first shared prefix.
        // The same sparse map holds deltas, then their adjusted stats.
        let mut ancestors = Vec::new();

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

            let start = ancestors.len();

            for ancestor in std::iter::successors(Some(parent), |&n| scan.node(n).parent()) {
                let std::collections::hash_map::Entry::Vacant(slot) = self.adjusted.entry(ancestor)
                else {
                    break;
                };
                slot.insert(Stats::default());
                ancestors.push(ancestor);
            }

            ancestors[start..].reverse();
            let delta = self.adjusted.entry(parent).or_default();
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

        // Fold siblings before propagating their combined delta. Many
        // retained branches can share a long chain of surviving parents.
        for id in ancestors.into_iter().rev() {
            let n = scan.node(id);
            let stats = self.adjusted.entry(id).or_default();
            let delta = std::mem::replace(stats, n.stats());
            subtract(stats, &delta);
            if let Some(parent) = n.parent() {
                self.adjusted.entry(parent).or_default().add(&delta);
            } else {
                subtract(&mut self.totals, &delta);
            }
        }
    }

    fn hide_placeholders(&mut self, scan: &ScanResult) {
        if scan.trees().len() < 2 || scan.totals().skipped == 0 {
            return;
        }
        let removed: HashSet<_> = scan
            .trees()
            .iter()
            .copied()
            .filter(|&id| self.removed(id))
            .filter_map(|id| Entry::observed(scan, scan.node(id)))
            .collect();
        if removed.is_empty() {
            return;
        }
        // Use the scan's subtree counts to prune the walk. Record each
        // matching placeholder before the single accounting pass above.
        for &tree in scan.trees() {
            scan.walk(tree, |n| {
                if !n.state().skipped() {
                    return n.is_dir() && n.stats().skipped != 0;
                }
                if Entry::observed(scan, n).is_some_and(|entry| removed.contains(&entry)) {
                    self.operations.insert(n.id(), Operation::Removed);
                }
                false
            });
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
