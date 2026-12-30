//! Candidate collection and joins run in the existing blocking pool.
//! A root's position in the request, never worker order, gives its priority.

use super::{
    Catalog, Coverage, Declaration, Gap, Locations, Measurement, Priority, Reader, Reference, Row,
    desktop, plist,
};
use crate::platform::{FileId, Kind, Platform};
use crate::storage::{NodeId, ScanResult, State, locate};
use crate::targets::CONFIG_LIMIT;
use std::collections::{HashMap, HashSet};
use std::path::Path;

const MAX_ENTRIES: usize = 65_536;
const MAX_RECORDS: usize = 2048;
const MAX_BYTES: u64 = 16 << 20;
const MAX_COMPONENTS: usize = 262_144;

pub(crate) fn discover(
    scan: &ScanResult,
    locations: Locations,
    reader: Option<&Reader>,
    stop: &dyn Fn() -> bool,
) -> Result<Catalog, Gap> {
    let mut catalog = Catalog {
        scan: scan.identity().clone(),
        coverage: (0..locations.paths.len())
            .map(|i| coverage(scan, i))
            .collect(),
        locations,
        rows: Vec::new(),
        ascending: Vec::new(),
        limit: None,
    };
    let mut lookup = Lookup {
        scan,
        reader,
        stop,
        bytes: MAX_BYTES,
        steps: MAX_COMPONENTS,
    };
    let candidates = candidates(&mut catalog, scan, stop)?;

    if let Err(gap) = match catalog.locations.platform {
        Platform::Darwin => bundles(&mut catalog, &mut lookup, candidates),
        Platform::Linux => launchers(&mut catalog, &mut lookup, candidates),
    } {
        if gap == Gap::Stopped {
            return Err(gap);
        }

        catalog.limit = Some(gap);
    }

    lookup.check()?;
    catalog.order(scan);
    lookup.check()?;
    Ok(catalog)
}

fn coverage(scan: &ScanResult, index: usize) -> Coverage {
    let root = &scan.roots()[index];
    let node = root.node.map(|id| scan.node(id));
    let stats = node.map(|n| n.stats()).unwrap_or_default();

    let issue = if scan.root_conflicts.iter().any(|&(i, _)| i == index) {
        Some("conflicting root observations")
    } else if let Some(issue) = root.issue {
        Some(issue.class().as_str())
    } else {
        match node {
            None => Some(root.status.as_str()),
            Some(n) if !n.is_dir() => Some("not a directory"),
            Some(n) if !n.issues().is_empty() => Some(n.issues()[0].class().as_str()),
            Some(n) if n.state() != State::Scanned => Some(n.state().as_str()),
            _ => None,
        }
    };

    Coverage {
        issue,
        skips: stats.skipped,
        unreadable: stats.unreadable + stats.not_scanned,
    }
}

struct Candidate {
    root: usize,
    id: NodeId,
    priority: Priority,
}

fn candidates(
    catalog: &mut Catalog,
    scan: &ScanResult,
    stop: &dyn Fn() -> bool,
) -> Result<Vec<Candidate>, Gap> {
    let mut candidates = Vec::new();
    let mut seen = HashSet::new();
    let mut directories = HashSet::new();
    let mut entries = 0;
    let mut uncertain = false;
    let mac = catalog.locations.platform == Platform::Darwin;

    for (root, record) in scan
        .roots()
        .iter()
        .take(catalog.locations.sources)
        .enumerate()
    {
        let previous_gap = uncertain;
        uncertain |= catalog.coverage[root].issue.is_some();

        let Some(dir) = record.node.filter(|&id| seen.insert(id)) else {
            continue;
        };

        // A second selected directory inside an already measured
        // bundle must not turn its embedded helper into a peer.
        if mac
            && std::iter::successors(Some(dir), |&n| scan.node(n).parent())
                .any(|n| scan.node(n).name_bytes().ends_with(b".app"))
        {
            continue;
        }

        for id in scan.node(dir).children() {
            if stop() {
                return Err(Gap::Stopped);
            }

            if entries >= MAX_ENTRIES {
                catalog.limit = Some(Gap::Entries);
                return Ok(candidates);
            }

            entries += 1;
            let node = scan.node(id);
            let name = node.name_bytes();

            let priority = if mac {
                if !name.ends_with(b".app") || !node.is_dir() {
                    continue;
                }

                Priority::First
            } else {
                if node.is_dir() || node.kind() == Kind::Symlink || !node.has_meta() {
                    directories.insert(name);
                }

                if !name.ends_with(b".desktop") {
                    continue;
                }

                // The spec flattens '/' to '-' in desktop IDs. Never read a
                // nested record. Byte-sorted siblings put any matching prefix
                // before this ID, even within the same source.
                if previous_gap {
                    Priority::Uncertain
                } else if name
                    .iter()
                    .enumerate()
                    .any(|(i, &b)| b == b'-' && directories.contains(&name[..i]))
                {
                    Priority::PossibleNested
                } else {
                    Priority::First
                }
            };

            if candidates.len() == MAX_RECORDS {
                catalog.limit = Some(Gap::Records);
                return Ok(candidates);
            }

            candidates.push(Candidate { root, id, priority });
        }
    }

    Ok(candidates)
}

struct Lookup<'a> {
    scan: &'a ScanResult,
    reader: Option<&'a Reader>,
    stop: &'a dyn Fn() -> bool,
    bytes: u64,
    steps: usize,
}

impl Lookup<'_> {
    fn check(&self) -> Result<(), Gap> {
        if (self.stop)() {
            Err(Gap::Stopped)
        } else {
            Ok(())
        }
    }

    fn charge(&mut self, id: NodeId, walks: usize) -> Result<(), Gap> {
        self.check()?;
        let steps = self.scan.node(id).path().components().count() * walks;
        self.steps = self.steps.checked_sub(steps).ok_or(Gap::Components)?;
        Ok(())
    }

    fn read(&mut self, id: NodeId) -> Result<String, Gap> {
        let node = self.scan.node(id);

        if node.kind() != Kind::File {
            return Err(Gap::Kind);
        }

        if node.state() != State::Scanned || !node.has_meta() {
            return Err(Gap::Skipped);
        }

        if node.logical() > CONFIG_LIMIT {
            return Err(Gap::Oversize);
        }

        self.charge(id, 2)?;
        self.bytes = self.bytes.checked_sub(node.logical()).ok_or(Gap::Bytes)?;
        self.reader
            .ok_or(Gap::Binding)?
            .read(self.scan, id, self.stop)
            .map_err(Gap::from)
    }

    fn verify(&mut self, record: NodeId, target: NodeId) -> Result<(), Gap> {
        let reader = self.reader.ok_or(Gap::Binding)?;
        self.charge(target, 1)?;
        reader.verify(self.scan, target, self.stop)?;
        self.charge(record, 1)?;
        reader.verify(self.scan, record, self.stop)?;
        Ok(())
    }
}

fn stopped(gap: Gap) -> Result<Gap, Gap> {
    match gap {
        Gap::Stopped | Gap::Bytes | Gap::Components => Err(gap),
        _ => Ok(gap),
    }
}

fn bundles(
    catalog: &mut Catalog,
    lookup: &mut Lookup<'_>,
    candidates: Vec<Candidate>,
) -> Result<(), Gap> {
    for Candidate { id, root, .. } in candidates {
        lookup.check()?;
        let scan = lookup.scan;
        let folder = scan.node(id);
        let path = folder.path();
        let mut reference = Reference {
            path: path.join("Contents/Info.plist"),
            root,
            declared: None,
            priority: None,
        };
        let contents = folder.child(b"Contents").map(|id| scan.node(id));
        let verified = (|| {
            let contents = contents.ok_or(Gap::Record)?;
            let record = contents.child(b"Info.plist").ok_or(Gap::Record)?;
            let text = lookup.read(record).map_err(|gap| {
                if gap == Gap::Encoding {
                    Gap::Binary
                } else {
                    gap
                }
            })?;
            let bundle = plist::parse(&text, lookup.stop)?;
            let main = contents
                .child(b"MacOS")
                .and_then(|dir| scan.node(dir).child(bundle.executable.as_bytes()));
            let main = main.filter(|&id| {
                let file = scan.node(id);
                file.kind() == Kind::File && file.state() == State::Scanned && file.has_meta()
            });

            if let Some(main) = main {
                lookup.verify(record, main)?;
            }

            reference.declared = Some(Declaration::Bundle(bundle));
            main.map(drop).ok_or(Gap::Main)
        })();

        let (measurement, gap) = match verified {
            Ok(()) => (Measurement::Bundle(id), None),
            Err(gap) => {
                let measured = folder.has_meta()
                    && !folder.state().skipped()
                    && folder.state() != State::NotScanned;
                (
                    Measurement::Folder(measured.then_some(id)),
                    Some(stopped(gap)?),
                )
            }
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

fn launchers(
    catalog: &mut Catalog,
    lookup: &mut Lookup<'_>,
    candidates: Vec<Candidate>,
) -> Result<(), Gap> {
    let scan = lookup.scan;
    let records: HashSet<_> = candidates
        .iter()
        .map(|c| scan.node(c.id).file_id())
        .collect();
    let mut first = HashMap::new();
    let mut files = HashMap::<NodeId, usize>::new();
    let points = scan.entry_points();

    for Candidate { root, id, priority } in candidates {
        lookup.check()?;
        let node = scan.node(id);
        let record = launcher(lookup, id, &points, &catalog.locations, &records);
        let hidden =
            matches!(record, Err(Gap::Hidden)) || matches!(&record, Ok(Some(r)) if r.entry.hidden);
        let invalid = record.is_err() && !hidden;

        // Reserve the desktop ID even when the higher file is unusable,
        // stale, Hidden or not an Application. Never promote a fallback.
        let priority = match first.get(node.name_bytes()) {
            Some(&(_, _, true)) => Priority::Uncertain,
            Some(&(by, masked, _)) => Priority::Shadowed { by, masked },
            None => {
                first.insert(node.name_bytes(), (root, hidden, invalid));
                priority
            }
        };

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

/// A missing or unsupported target leaves a useful declaration. A failed
/// identity check invalidates the entire association, including its name.
struct Launcher {
    entry: desktop::Entry,
    target: Result<NodeId, Gap>,
}

fn launcher(
    lookup: &mut Lookup<'_>,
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

    if let Ok(file) = target {
        lookup.verify(id, file)?;
    }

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
