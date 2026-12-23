use super::{Error, check};
use crate::storage::{AllocId, LinkGroup, Node, NodeId, ScanResult, Stats};
use std::collections::BTreeMap;
use std::mem::size_of;

/// Snapshot estimate for the selected non-directory allocations. Physical
/// block release remains unknown even when the snapshot bound is available.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Estimate {
    pub eligible_observed_bytes: u64,
    pub observed_file_allocation_upper_bound_bytes: Option<u64>,
    pub observed_surviving_allocations: u64,
    pub inferred_unobserved_allocations: u64,
    pub indeterminate_allocations: u64,
    pub indeterminate_entries: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Totals {
    pub units: usize,
    pub measured: Stats,
    pub estimate: Estimate,
}

#[derive(Debug, Clone, Copy)]
struct Shares {
    group: LinkGroup,
    paths: u32,
    bytes: u64,
    logical: u64,
    kind: crate::platform::Kind,
    consistent: bool,
}

impl Shares {
    fn merge(&mut self, other: Self) {
        self.paths += other.paths;
        self.consistent &= other.consistent
            && self.bytes == other.bytes
            && self.logical == other.logical
            && self.kind == other.kind;
    }

    fn accumulate(self, totals: &mut Estimate) {
        let g = self.group;
        if self.paths < g.paths {
            totals.observed_surviving_allocations += 1;
        }
        if !self.consistent
            || g.nlink_min != g.nlink_max
            || g.nlink_max < g.paths
            || self.paths > g.paths
        {
            totals.indeterminate_allocations += 1;
        } else if g.nlink_max > g.paths {
            totals.inferred_unobserved_allocations += 1;
        } else if self.paths == g.paths {
            totals.eligible_observed_bytes =
                totals.eligible_observed_bytes.saturating_add(self.bytes);
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct UnitAccounting {
    unshared_bytes: u64,
    indeterminate_entries: u64,
    groups: Vec<(AllocId, Shares)>,
}

impl UnitAccounting {
    pub(super) fn collect(
        scan: &ScanResult,
        root: NodeId,
        stop: &dyn Fn() -> bool,
    ) -> Result<Self, Error> {
        let mut out = Self::default();
        let mut groups = BTreeMap::new();
        // Save one iterator per ancestor, rather than pushing every child of
        // a potentially wide directory before the next cancellation check.
        let mut stack = vec![scan.node(root).children()];
        while let Some(children) = stack.last_mut() {
            let Some(child) = children.next() else {
                stack.pop();
                continue;
            };
            check(stop)?;
            let node = scan.node(child);
            if node.is_dir() {
                stack.push(node.children());
            } else {
                out.observe(node, &mut groups);
            }
        }
        out.groups = groups.into_iter().collect();
        Ok(out)
    }

    fn observe(&mut self, node: Node<'_>, groups: &mut BTreeMap<AllocId, Shares>) {
        let Some(id) = node.alloc_id().filter(|id| !id.weak()) else {
            self.indeterminate_entries += 1;
            return;
        };
        if let Some(group) = node.link_group() {
            let one = Shares {
                group,
                paths: 1,
                bytes: node.allocated(),
                logical: node.logical(),
                kind: node.kind(),
                consistent: !node.has_weak_allocation_peer(),
            };
            groups.entry(id).and_modify(|g| g.merge(one)).or_insert(one);
        } else if node.nlink() == 1 && !node.has_weak_allocation_peer() {
            self.unshared_bytes = self.unshared_bytes.saturating_add(node.allocated());
        } else {
            self.indeterminate_entries += 1;
        }
    }

    pub(super) fn memory_usage(&self) -> usize {
        self.groups.capacity() * size_of::<(AllocId, Shares)>()
    }
}

pub(super) fn aggregate<'a>(
    units: impl IntoIterator<Item = (Stats, &'a UnitAccounting)>,
    stop: &dyn Fn() -> bool,
) -> Result<Totals, Error> {
    let mut count = 0;
    let mut measured = Stats::default();
    let mut estimate = Estimate::default();
    let mut groups = BTreeMap::<AllocId, Shares>::new();
    for (stats, unit) in units {
        check(stop)?;
        count += 1;
        measured.add(&stats);
        estimate.eligible_observed_bytes = estimate
            .eligible_observed_bytes
            .saturating_add(unit.unshared_bytes);
        estimate.indeterminate_entries += unit.indeterminate_entries;
        for &(key, group) in &unit.groups {
            check(stop)?;
            groups
                .entry(key)
                .and_modify(|g| g.merge(group))
                .or_insert(group);
        }
    }
    for group in groups.into_values() {
        check(stop)?;
        group.accumulate(&mut estimate);
    }
    if estimate.indeterminate_entries == 0
        && estimate.indeterminate_allocations == 0
        && estimate.inferred_unobserved_allocations == 0
    {
        estimate.observed_file_allocation_upper_bound_bytes =
            Some(estimate.eligible_observed_bytes);
    }
    check(stop)?;
    Ok(Totals {
        units: count,
        measured,
        estimate,
    })
}
