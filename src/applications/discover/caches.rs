//! Match declarations only after APP.1 has checked them and resolved
//! desktop priority. A fixed layout costs one lookup across all copies.

use super::{Catalog, Declaration, Gap, Lookup, Measurement, Priority, Reference};
use crate::platform::Kind;
use crate::storage::{NodeId, State};
use std::path::PathBuf;

#[derive(Debug)]
pub(crate) struct Cache {
    pub path: Option<PathBuf>,
    pub entry: Result<NodeId, CacheGap>,
    rule: Rule,
    /// Indices in the final installation order and each row's references.
    pub sources: Vec<(usize, usize)>,
}

impl Cache {
    pub(crate) fn reason(&self) -> &'static str {
        self.rule.reason
    }

    pub(crate) fn gap(&self) -> bool {
        matches!(self.entry, Err(ref issue) if !matches!(issue, CacheGap::Absent))
    }
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum CacheGap {
    #[error("No cache location available")]
    Unavailable,
    #[error("Cache home coincides with data or settings · standard layout unsupported")]
    Mixed,
    #[error("Cache location incomplete or inaccessible · {0}")]
    Root(&'static str),
    #[error("No observed match in the scanned directory")]
    Absent,
    #[error("Directory inaccessible or skipped · {0}")]
    Skipped(&'static str),
    #[error("Symlink not followed")]
    Link,
    #[error("Expected a directory")]
    Kind,
    #[error("Filesystem boundary")]
    Boundary,
    #[error("{0}")]
    Binding(Gap),
}

#[derive(Debug)]
struct Rule {
    relative: &'static str,
    reason: &'static str,
}

impl Rule {
    fn for_source(measurement: Measurement, reference: &Reference) -> Option<Self> {
        match reference.declared.as_ref()? {
            Declaration::Bundle(bundle) if matches!(measurement, Measurement::Bundle(_)) => {
                match bundle.identifier.as_str() {
                    "org.godotengine.godot" => Some(Self {
                        relative: "Godot",
                        reason: "Verified bundle ID · Godot 4.5 standard editor layout",
                    }),
                    #[cfg(test)]
                    id => fixture_rule(id),
                    #[cfg(not(test))]
                    _ => None,
                }
            }
            Declaration::Desktop(entry)
                if reference.priority == Some(Priority::First)
                    && !entry.hidden
                    && !entry.dbus
                    && !entry.flatpak =>
            {
                let name = reference.path.file_name()?.to_str()?;

                match name.strip_suffix(".desktop")? {
                    "org.godotengine.Godot"
                        if entry.godot_command || matches!(measurement, Measurement::File(_)) =>
                    {
                        Some(Self {
                            relative: "godot",
                            reason: "Active desktop ID · Godot 4.5 standard editor layout",
                        })
                    }
                    #[cfg(test)]
                    id => fixture_rule(id),
                    #[cfg(not(test))]
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

// Only the confined and in-memory library fixtures can supply these
// synthetic associations. None are compiled into the explorer.
#[cfg(test)]
fn fixture_rule(id: &str) -> Option<Rule> {
    match id {
        "test.sweep.Toolbox" => Some(Rule {
            relative: "JetBrains/Toolbox",
            reason: "Synthetic Toolbox declaration · test fixture only",
        }),
        "test.sweep.First" | "test.sweep.Second" => Some(Rule {
            relative: "shared",
            reason: "Synthetic shared layout · test fixture only",
        }),
        _ => None,
    }
}

pub(super) fn collect(catalog: &mut Catalog, lookup: &mut Lookup<'_, '_>) -> Result<(), Gap> {
    if catalog.locations.cache.is_none() {
        return Ok(());
    }

    for (row, app) in catalog.rows.iter().enumerate() {
        for (source, reference) in app.references.iter().enumerate() {
            lookup.check()?;
            let Some(rule) = Rule::for_source(app.measurement, reference) else {
                continue;
            };

            if let Some(cache) = catalog
                .caches
                .iter_mut()
                .find(|c| c.rule.relative == rule.relative)
            {
                cache.sources.push((row, source));
                continue;
            }

            let path = catalog
                .locations
                .cache_root()
                .map(|i| catalog.locations.paths[i].join(rule.relative));
            let entry = candidate(catalog, lookup, rule.relative);

            match entry {
                Err(CacheGap::Binding(Gap::Stopped)) => return Err(Gap::Stopped),
                Err(CacheGap::Binding(Gap::Components)) => catalog.limit = Some(Gap::Components),
                _ => {}
            }

            catalog.caches.push(Cache {
                path,
                entry,
                rule,
                sources: vec![(row, source)],
            });
        }
    }

    Ok(())
}

fn candidate(
    catalog: &Catalog,
    lookup: &mut Lookup<'_, '_>,
    relative: &str,
) -> Result<NodeId, CacheGap> {
    let locations = &catalog.locations;
    let root = locations.cache_root().ok_or(CacheGap::Unavailable)?;

    if locations.cache.as_ref().is_some_and(|c| c.mixed) {
        return Err(CacheGap::Mixed);
    }

    if let Some(issue) = catalog.coverage[root].issue {
        return Err(CacheGap::Root(issue));
    }

    let scan = lookup.scan;
    let mut id = locations
        .confirmed_node(scan, root)
        .ok_or(CacheGap::Unavailable)?;

    // Follow only the materialized branch from this exact root. An
    // independently requested nested tree cannot bridge a skipped entry.
    for name in relative.split('/') {
        id = scan
            .node(id)
            .child(name.as_bytes())
            .ok_or(CacheGap::Absent)?;
        let node = scan.node(id);

        if node.is_fs_boundary() {
            return Err(CacheGap::Boundary);
        }

        if node.state() != State::Scanned || !node.has_meta() {
            return Err(CacheGap::Skipped(node.state().as_str()));
        }

        match node.kind() {
            Kind::Dir => {}
            Kind::Symlink => return Err(CacheGap::Link),
            _ => return Err(CacheGap::Kind),
        }
    }

    lookup.verify(id).map_err(CacheGap::Binding)?;
    Ok(id)
}
