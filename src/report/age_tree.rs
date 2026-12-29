//! A nonmatching directory is useful only if a match fits below it within
//! the remaining depth. Covered roots can reach the same node at different
//! depths, so a single "has matches" bit would show spurious context.

use super::{Options, TreeTimes, age::Indeterminate};
use crate::storage::{NodeId, ScanResult};

/// One slot per node, shared by the lazy children of every requested root.
/// Children are appended after their parent in the scan arena.
pub(super) struct AgeTree {
    distance: Vec<u32>,
}

impl AgeTree {
    pub(super) fn build(
        res: &ScanResult,
        options: Options,
        times: Option<&TreeTimes>,
    ) -> (Self, Indeterminate) {
        let mut distance = vec![u32::MAX; res.len()];

        // First find the depth from the nearest requested root. Count an
        // unknown time once, even when the entry has multiple routes.
        for root in res.roots().iter().filter_map(|r| r.node) {
            distance[root.index()] = 0;
        }

        for i in 0..res.len() {
            if distance[i] != 0
                && let Some(parent) = res.node(NodeId::from_index(i)).parent()
            {
                distance[i] = distance[parent.index()].saturating_add(1);
            }
        }

        // Reuse the slots for distance to the closest eligible match.
        // u32::MAX cannot be a real distance in the u32-indexed arena.
        let age = options.age.at(res.info().started);
        let mut counts = Indeterminate::default();

        for i in (0..res.len()).rev() {
            let depth = distance[i];
            distance[i] = u32::MAX;

            if depth == u32::MAX || depth as usize > options.depth {
                continue;
            }

            let node = res.node(NodeId::from_index(i));

            if depth != 0 && !super::passes_size(node.stats(), options.min_size) {
                continue;
            }

            let time = times.and_then(|t| t.get(res, node.id()));

            distance[i] = if age.accepts(&node, time, &mut counts) {
                0
            } else {
                // A covered root is always shown on its own. For the path
                // through its parent, it still has to pass the size filter.
                node.children()
                    .filter(|&child| {
                        distance[child.index()] != u32::MAX
                            && super::passes_size(res.node(child).stats(), options.min_size)
                    })
                    .map(|child| distance[child.index()])
                    .min()
                    .unwrap_or(u32::MAX)
                    .saturating_add(1)
            };
        }

        (Self { distance }, counts)
    }

    pub(super) fn context(&self, id: NodeId) -> bool {
        self.distance[id.index()] != 0
    }

    pub(super) fn visible(&self, id: NodeId, remaining: usize) -> bool {
        let distance = self.distance[id.index()];
        distance != u32::MAX && distance as usize <= remaining
    }
}
