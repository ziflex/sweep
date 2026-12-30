//! The driver owns the joins. Only bounded observations go to the pool.
//! A root's position in the request, never worker order, gives its priority.

mod caches;
mod launchers;

pub(crate) use caches::Cache;

use super::binding::{Access, Request};
use super::{
    Catalog, Coverage, Declaration, Gap, Locations, Measurement, Observe, Priority, Reference, Row,
    plist,
};
use crate::platform::{Kind, Platform};
use crate::storage::{NodeId, ScanResult, State};
use crate::targets::CONFIG_LIMIT;
use std::collections::HashSet;

const MAX_ENTRIES: usize = 65_536;
const MAX_RECORDS: usize = 2048;
const MAX_BYTES: u64 = 16 << 20;
const MAX_COMPONENTS: usize = 262_144;

pub(crate) fn discover(
    scan: &ScanResult,
    locations: Locations,
    observe: &mut Observe<'_>,
    stop: &dyn Fn() -> bool,
) -> Result<Catalog, Gap> {
    let mut catalog = Catalog {
        scan: scan.identity().clone(),
        coverage: (0..locations.paths.len())
            .map(|i| coverage(scan, &locations, i))
            .collect(),
        locations,
        rows: Vec::new(),
        caches: Vec::new(),
        ascending: Vec::new(),
        limit: None,
    };
    let mut lookup = Lookup {
        scan,
        observe,
        stop,
        bytes: MAX_BYTES,
        steps: MAX_COMPONENTS,
    };
    let candidates = candidates(&mut catalog, scan, stop)?;

    if let Err(gap) = match catalog.locations.platform {
        Platform::Darwin => bundles(&mut catalog, &mut lookup, candidates),
        Platform::Linux => launchers::collect(&mut catalog, &mut lookup, candidates),
    } {
        if gap == Gap::Stopped {
            return Err(gap);
        }

        catalog.limit = Some(gap);
    }

    lookup.check()?;
    catalog.order(scan);
    caches::collect(&mut catalog, &mut lookup)?;
    lookup.check()?;
    Ok(catalog)
}

fn coverage(scan: &ScanResult, locations: &Locations, index: usize) -> Coverage {
    let root = &scan.roots()[index];
    let node = locations
        .confirmed_node(scan, index)
        .map(|id| scan.node(id));
    let stats = node.map(|n| n.stats()).unwrap_or_default();

    let issue = if root.node.is_some() && node.is_none() {
        Some("location changed during traversal")
    } else if scan.root_conflicts.iter().any(|&(i, _)| i == index) {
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

    let sources: Vec<_> = (0..catalog.locations.sources)
        .map(|root| catalog.locations.confirmed_node(scan, root))
        .collect();
    let parents: HashSet<_> = sources.iter().copied().flatten().collect();

    for (root, source) in sources.into_iter().enumerate() {
        let previous_gap = uncertain;
        uncertain |= catalog.coverage[root].issue.is_some();

        let Some(dir) = source.filter(|&id| seen.insert(id)) else {
            continue;
        };

        // A second selected directory inside an already measured
        // bundle must not turn its embedded helper into a peer.
        if mac
            && std::iter::successors(Some(dir), |&n| scan.node(n).parent()).any(|n| {
                let node = scan.node(n);
                node.name_bytes().ends_with(b".app")
                    && node
                        .parent()
                        .is_some_and(|parent| parents.contains(&parent))
            })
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

struct Lookup<'a, 'io> {
    scan: &'a ScanResult,
    observe: &'a mut Observe<'io>,
    stop: &'a dyn Fn() -> bool,
    bytes: u64,
    steps: usize,
}

impl Lookup<'_, '_> {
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
        let request = Request::capture(self.scan, id, Access::ReadRecord)?;
        (self.observe)(request).map_err(Gap::from)
    }

    fn verify(&mut self, id: NodeId) -> Result<(), Gap> {
        self.charge(id, 1)?;
        let request = Request::capture(self.scan, id, Access::Verify)?;
        (self.observe)(request)?;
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
    lookup: &mut Lookup<'_, '_>,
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
                lookup.verify(main)?;
                lookup.verify(record)?;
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
