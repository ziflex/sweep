//! Reduce a fully checked mark to maximal complete siblings. The retained
//! paths describe a refusal only. A fresh preparation checks the new marks.
use super::{CheckSource, Error, Finding, check};
use crate::scanner::CancelToken;
use crate::storage::{Node, NodeId, ScanResult};
use std::collections::{BTreeSet, HashSet};

pub(super) fn blocks_contents(dir: Node<'_>) -> bool {
    dir.child_count() > 0 && dir.has_no_write_bits()
}

/// Collect socket parents even when another finding prevents a split.
/// Each shared prefix is visited once, in the scan's child order.
pub(super) fn siblings(
    scan: &ScanResult,
    root: Node<'_>,
    findings: &mut Vec<Finding>,
    read_only: bool,
    remaining: &mut BTreeSet<NodeId>,
    cancel: &CancelToken,
) -> Result<Vec<NodeId>, Error> {
    let mut retained = HashSet::new();
    let mut parents = Vec::new();
    let mut blocked = false;

    for f in findings.iter() {
        check(cancel)?;

        if f.error != Error::Socket {
            blocked = true;
            continue;
        }

        let start = parents.len();
        retain(scan, root.id(), f.node, &mut retained, cancel, |id| {
            parents.push(id)
        })?;
        parents[start..].reverse();
    }

    // A socket never relaxes a structural failure, even in a branch
    // that the mode check would keep in its entirety.
    if blocked {
        return Ok(parents);
    }

    if root.parent_has_no_write_bits() {
        findings.push(Finding {
            node: root.id(),
            source: CheckSource::Enclosing(root.parent()),
            error: Error::ReadOnlyDirectory,
            unchecked_contents: false,
        });

        return Ok(parents);
    }

    if read_only {
        let mut stack = vec![root.id()];

        while let Some(id) = stack.pop() {
            check(cancel)?;
            let dir = scan.node(id);

            if blocks_contents(dir) {
                findings.push(Finding {
                    node: id,
                    source: CheckSource::Entry,
                    error: Error::ReadOnlyDirectory,
                    unchecked_contents: false,
                });
                retain(scan, root.id(), id, &mut retained, cancel, |_| {})?;
                continue;
            }

            for child in dir.children() {
                check(cancel)?;

                if scan.node(child).is_dir() {
                    stack.push(child);
                }
            }
        }
    }

    // Only descend through kept parents from the top. A socket beneath
    // a read-only directory must never expose a sibling inside it.
    let mut stack = vec![root.id()];

    while let Some(id) = stack.pop() {
        check(cancel)?;
        let dir = scan.node(id);

        if blocks_contents(dir) {
            continue;
        }

        for child in dir.children() {
            check(cancel)?;

            if retained.contains(&child) {
                stack.push(child);
            } else {
                remaining.insert(child);
            }
        }
    }

    Ok(parents)
}

// The group heading already names the mark. Report each intermediate
// directory once, stopping at the first previously retained ancestor.
fn retain(
    scan: &ScanResult,
    root: NodeId,
    mut id: NodeId,
    retained: &mut HashSet<NodeId>,
    cancel: &CancelToken,
    mut parent: impl FnMut(NodeId),
) -> Result<(), Error> {
    while id != root && retained.insert(id) {
        check(cancel)?;
        id = scan.node(id).parent().ok_or(Error::Internal)?;

        if id != root && !retained.contains(&id) {
            parent(id);
        }
    }

    Ok(())
}
