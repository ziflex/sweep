//! Snapshot hints for removing names. File modes do not govern unlink.
use super::{CheckSource, Error, Finding, check};
use crate::scanner::CancelToken;
use crate::storage::{Node, NodeId, ScanResult};
use std::collections::{BTreeSet, HashSet};

pub(super) fn blocks_contents(dir: Node<'_>) -> bool {
    dir.child_count() > 0 && dir.has_no_write_bits()
}

/// Only reached for an otherwise valid group. Keep each outermost
/// read-only subtree intact, including separately marked descendants.
pub(super) fn partition(
    scan: &ScanResult,
    root: Node<'_>,
    remaining: &mut BTreeSet<NodeId>,
    cancel: &CancelToken,
) -> Result<Vec<Finding>, Error> {
    if root.parent_has_no_write_bits() {
        return Ok(vec![Finding {
            node: root.id(),
            source: CheckSource::Enclosing(root.parent()),
            error: Error::ReadOnlyDirectory,
            unchecked_contents: false,
        }]);
    }

    let mut findings = Vec::new();
    let mut retained = HashSet::new();
    let mut stack = vec![root.id()];

    while let Some(id) = stack.pop() {
        check(cancel)?;
        let dir = scan.node(id);

        if !blocks_contents(dir) {
            for child in dir.children() {
                check(cancel)?;
                if scan.node(child).is_dir() {
                    stack.push(child);
                }
            }

            continue;
        }

        findings.push(Finding {
            node: id,
            source: CheckSource::Entry,
            error: Error::ReadOnlyDirectory,
            unchecked_contents: false,
        });

        // Stop at a shared ancestor. Each retained path is marked once.
        let mut current = Some(id);
        while let Some(n) = current {
            check(cancel)?;

            if !retained.insert(n) || n == root.id() {
                break;
            }

            current = scan.node(n).parent();
        }
    }

    // The new marks cover maximal complete siblings only. Never offer
    // the contents of a read-only folder, even if a child is writable.
    for &id in &retained {
        check(cancel)?;
        let dir = scan.node(id);

        if blocks_contents(dir) {
            continue;
        }

        for child in dir.children() {
            check(cancel)?;
            if !retained.contains(&child) {
                remaining.insert(child);
            }
        }
    }

    Ok(findings)
}
