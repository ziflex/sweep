//! Group Linux desktop declarations by observed entry after resolving IDs
//! in the order shown in the preview.

use super::{Candidate, Lookup, stopped};
use crate::applications::{
    Catalog, Declaration, Gap, Locations, Measurement, Priority, Reference, Row, desktop,
};
use crate::platform::{FileId, Kind};
use crate::storage::{NodeId, ScanResult, State, locate};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// A missing or unsupported target leaves a useful declaration. A failed
/// identity check invalidates the entire association, including its name.
struct Launcher {
    entry: desktop::Entry,
    target: Result<NodeId, Gap>,
}

pub(super) fn collect(
    catalog: &mut Catalog,
    lookup: &mut Lookup<'_, '_>,
    candidates: Vec<Candidate>,
) -> Result<(), Gap> {
    let scan = lookup.scan;
    let records: HashSet<_> = candidates
        .iter()
        .map(|c| scan.node(c.id).file_id())
        .collect();
    let points = scan.entry_points();
    let mut pending = Vec::with_capacity(candidates.len());

    // Finish reading the bounded declarations before evaluating a shared
    // file. A change during a later record read must invalidate every join.
    for candidate in candidates {
        lookup.check()?;
        let record = launcher(lookup, candidate.id, &points, &catalog.locations, &records);

        match record {
            Err(Gap::Stopped) => return Err(Gap::Stopped),
            Err(gap @ (Gap::Components | Gap::Bytes)) => {
                catalog.limit = Some(gap);
                break;
            }
            record => pending.push((candidate, record)),
        }
    }

    let mut first = HashMap::new();
    let mut files = HashMap::<NodeId, usize>::new();
    let mut verified = HashMap::new();

    for (Candidate { root, id, priority }, record) in pending {
        lookup.check()?;
        let node = scan.node(id);

        let record = recheck(lookup, id, record, &mut verified);
        // Keep the first verified reservation, even for a stale or hidden
        // launcher. An uncertain earlier source leaves this one uncertain,
        // but cannot undo its precedence over still lower sources.
        let prior = first.entry(node.name_bytes()).or_insert(priority);
        let priority = *prior;

        if !matches!(priority, Priority::Shadowed { .. }) {
            *prior = match &record {
                Err(Gap::Hidden) => Priority::Shadowed {
                    by: root,
                    masked: true,
                },
                Err(_) => Priority::Uncertain,
                Ok(launcher) => Priority::Shadowed {
                    by: root,
                    masked: launcher.as_ref().is_some_and(|r| r.entry.hidden),
                },
            };
        }

        let (declared, target) = match record {
            Ok(None) => continue,
            Ok(Some(r)) => (Some(Declaration::Desktop(r.entry)), r.target),
            Err(gap) => (None, Err(gap)),
        };

        let reference = Reference {
            path: node.path(),
            root,
            declared,
            priority: Some(priority),
        };

        let (path, measurement, gap) = match target {
            Ok(target) => {
                if let Some(&row) = files.get(&target) {
                    catalog.rows[row].references.push(reference);
                    continue;
                }

                files.insert(target, catalog.rows.len());
                (scan.node(target).path(), Measurement::File(target), None)
            }
            Err(gap) => (node.path(), Measurement::Unresolved, Some(stopped(gap)?)),
        };

        catalog.rows.push(Row {
            path,
            measurement,
            gap,
            references: vec![reference],
        });
    }

    Ok(())
}

/// A target has one verdict, including a failed observation. A replaced
/// source only invalidates its own declaration.
fn recheck(
    lookup: &mut Lookup<'_, '_>,
    id: NodeId,
    record: Result<Option<Launcher>, Gap>,
    verified: &mut HashMap<NodeId, Result<(), Gap>>,
) -> Result<Option<Launcher>, Gap> {
    if let Ok(Some(launcher)) = &record
        && let Ok(file) = launcher.target
    {
        (*verified.entry(file).or_insert_with(|| lookup.verify(file)))?;
    }

    if record.is_ok() || matches!(record, Err(Gap::Hidden)) {
        lookup.verify(id)?;
    }

    record
}

fn launcher(
    lookup: &mut Lookup<'_, '_>,
    id: NodeId,
    points: &locate::EntryPoints<'_>,
    locations: &Locations,
    records: &HashSet<FileId>,
) -> Result<Option<Launcher>, Gap> {
    let text = lookup.read(id)?;
    let Some(entry) = desktop::parse(&text, lookup.stop)? else {
        return Ok(None);
    };
    let target = entry
        .path()
        .and_then(|path| target(lookup.scan, points, locations, Path::new(path), records));

    Ok(Some(Launcher { entry, target }))
}

fn target(
    scan: &ScanResult,
    points: &locate::EntryPoints<'_>,
    locations: &Locations,
    path: &Path,
    records: &HashSet<FileId>,
) -> Result<NodeId, Gap> {
    let parent = path.parent().ok_or(Gap::Outside)?;
    let root = scan.roots()[locations.sources..]
        .iter()
        .find(|r| r.requested.as_os_str() == parent.as_os_str())
        .ok_or(Gap::Outside)?;
    let dir = root.node.ok_or(Gap::Missing)?;
    let id = points
        .find(path.as_os_str().as_encoded_bytes())
        .ok_or(Gap::Missing)?;
    let node = scan.node(id);

    if node.parent() != Some(dir) || node.path().as_os_str() != path.as_os_str() {
        return Err(Gap::Binding);
    }

    if node.kind() != Kind::File
        || records.contains(&node.file_id())
        || node.name_bytes().ends_with(b".desktop")
    {
        return Err(Gap::Target);
    }

    if node.state() != State::Scanned || !node.has_meta() {
        return Err(Gap::Excluded);
    }

    Ok(id)
}
