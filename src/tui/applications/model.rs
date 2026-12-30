//! Build display strings on the driver. Only the current explanation
//! needs rewrapping when terminal dimensions change.

use crate::applications::{
    self, Declaration, Locations, Measurement, Observe, Priority, Reference, Row,
};
use crate::platform::Platform;
use crate::storage::{NodeId, ScanIdentity, ScanResult};
use crate::tui::text;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

#[derive(Debug)]
pub struct Index {
    scan: ScanIdentity,
    pub(super) locations: Locations,
    pub(in crate::tui) rows: Vec<Item>,
    pub(super) ascending: Vec<usize>,
    pub(super) coverage: Vec<String>,
    pub(super) cache_hint: Vec<String>,
    pub(in crate::tui) summary: String,
    pub(in crate::tui) gaps: bool,
}

impl Index {
    pub(in crate::tui) fn prepare(
        scan: &ScanResult,
        locations: Locations,
        observe: &mut Observe<'_>,
        desktops: Option<&str>,
        stop: &dyn Fn() -> bool,
    ) -> Option<Self> {
        let catalog = applications::discover(scan, locations, observe, stop).ok()?;
        let mut coverage = Vec::new();
        let mut gaps = catalog.limit.is_some();
        let mut metadata = 0;
        let mut rows = Vec::new();

        for row in &catalog.rows {
            if stop() {
                return None;
            }

            metadata += usize::from(row.gap.is_some());
            gaps |= row.references.iter().any(uncertain);
            rows.push(Item::new(scan, row, desktops, stop)?);
        }

        if let Some(limit) = catalog.limit {
            coverage.push(limit.to_string());
        }

        coverage.push(format!(
            "{} locations · {metadata} unresolved records or folders",
            catalog.coverage.len()
        ));
        coverage.push(match catalog.locations.platform {
            Platform::Darwin => "Direct .app folders · UTF-8 XML Info.plist only. Helpers count inside the parent bundle.",
            Platform::Linux => "Direct .desktop entries in priority order. Only literal absolute Exec paths to direct files in Files locations can bind.",
        }.into());

        for (i, root) in catalog.coverage.iter().enumerate() {
            let role = catalog.locations.role(i);
            let path = display(&catalog.locations.paths[i]);
            let status = root
                .issue
                .unwrap_or_else(|| scan.roots()[i].status.as_str());
            gaps |= root.issue.is_some() || root.skips + root.unreadable != 0;
            coverage.push(format!("{}. {role} · {path}", i + 1));
            coverage.push(format!(
                "   {status} · {} unread · {} skipped",
                root.unreadable, root.skips
            ));
        }

        let measured = rows.iter().filter(|r| r.entry.is_some()).count();
        let summary = format!("{measured} measured · {} unknown", rows.len() - measured);

        let mut index = Self {
            scan: catalog.scan,
            locations: catalog.locations,
            rows,
            ascending: catalog.ascending,
            coverage,
            cache_hint: Vec::new(),
            summary,
            gaps: gaps || metadata > 0,
        };
        index.prepare_caches(scan, catalog.caches, stop)?;
        index.coverage.push("The list excludes external caches and profiles. Hard links count per path. Do not add these sizes to estimate freed space.".into());
        Some(index)
    }

    pub(in crate::tui) fn matches(&self, scan: &ScanResult, locations: &Locations) -> bool {
        self.scan == *scan.identity() && self.locations == *locations
    }
}

#[derive(Debug)]
pub(in crate::tui) struct Item {
    pub entry: Option<NodeId>,
    pub path: String,
    pub label: String,
    pub size: String,
    pub kind: &'static str,
    pub note: String,
    pub gap: bool,
    pub details: Vec<String>,
    pub references: Vec<Vec<String>>,
    pub(super) cache: Option<super::caches::CacheLink>,
}

impl Item {
    fn new(
        scan: &ScanResult,
        row: &Row,
        desktops: Option<&str>,
        stop: &dyn Fn() -> bool,
    ) -> Option<Self> {
        let path = display(&row.path);
        let entry = row.measurement.node();

        let kind = match row.measurement {
            Measurement::Bundle(_) => "bundle",
            Measurement::Folder(_) => "folder",
            Measurement::File(_) => "file size",
            Measurement::Unresolved => "launcher",
        };

        let mut details = vec![format!("Path · {path}")];
        let size = measured_size(scan, entry, kind, &mut details);

        let reason = row.gap.map(|g| g.to_string());

        let note = match row.measurement {
            Measurement::Bundle(_) => "Bundle tree · includes embedded helpers".to_owned(),
            Measurement::File(_) => "File size only · Installation size unknown".to_owned(),
            Measurement::Folder(_) => "Observed folder only · Installation size unknown".to_owned(),
            Measurement::Unresolved => "Installation size unknown".to_owned(),
        };

        details.push(note.clone());

        if let Some(reason) = &reason {
            details.push(format!("Reason · {reason}"));
        }

        details.push("Installation method unknown".into());
        let count = row.references.len();
        details.push(format!(
            "{count} source {}",
            if count == 1 { "record" } else { "records" }
        ));
        let mut references = Vec::with_capacity(count);

        for reference in &row.references {
            if stop() {
                return None;
            }

            references.push(explain(reference, desktops));
        }

        details.push("Allocation counts per path. Sharing, clones and snapshots can change what would be freed.".into());
        details.push("c shows all selected locations and coverage gaps.".into());

        Some(Self {
            entry,
            label: label(row, &path),
            path,
            size,
            kind,
            note: reason.unwrap_or(note),
            gap: row.gap.is_some(),
            details,
            references,
            cache: None,
        })
    }
}

pub(super) fn measured_size(
    scan: &ScanResult,
    entry: Option<NodeId>,
    kind: &str,
    details: &mut Vec<String>,
) -> String {
    let mut size = String::from("?");

    if let Some(id) = entry {
        let node = scan.node(id);
        let stats = node.stats();
        let partial = !stats.complete() || stats.skipped > 0;
        size = text::size(stats.allocated, partial);
        let bound = if partial { "≥ " } else { "" };
        details.push(format!(
            "Measured {kind} · {bound}{} B allocated",
            stats.allocated
        ));
        details.push(format!("Logical · {bound}{} B", stats.logical));
        details.push(if partial {
            format!(
                "Traversal partial · {} unread · {} skipped",
                stats.unreadable + stats.not_scanned,
                stats.skipped
            )
        } else {
            "Traversal complete for this path".into()
        });

        if let Some(links) = node.link_group() {
            details.push(format!(
                "Hard links · {} paths observed · {} links reported",
                links.paths, links.nlink_max
            ));
        }
    }

    size
}

fn label(row: &Row, path: &str) -> String {
    // Rank the sources before looking for a name. A nameless active
    // launcher must not inherit a masked name from another desktop ID.
    let declared = row
        .references
        .iter()
        .map(|reference| {
            let rank = match reference.priority {
                None | Some(Priority::First) => 0,
                Some(Priority::Shadowed { .. }) => 2,
                _ => 1,
            };

            let name = match &reference.declared {
                Some(Declaration::Bundle(bundle)) => bundle.name.as_deref(),
                Some(Declaration::Desktop(desktop)) => desktop.name.as_deref(),
                None => None,
            };

            (rank, name.filter(|s| !s.trim().is_empty()))
        })
        .min_by_key(|&(rank, name)| (rank, name.is_none()))
        .and_then(|(_, name)| name);
    let label = declared.map_or_else(
        || {
            row.path
                .file_name()
                .map_or_else(|| path.to_owned(), |s| text::display(s.as_bytes()))
        },
        |s| text::display(s.as_bytes()),
    );
    let count = row.references.len();
    let mut label = label;

    if row
        .references
        .iter()
        .all(|r| matches!(r.priority, Some(Priority::Shadowed { .. })))
    {
        label = format!("Shadowed · {label}");
    } else if row.references.iter().any(uncertain) {
        label = format!("Priority ? · {label}");
    }

    if count > 1 {
        label.push_str(&format!(" · {count} refs"));
    }

    label
}

fn uncertain(reference: &Reference) -> bool {
    matches!(
        reference.priority,
        Some(Priority::Uncertain | Priority::PossibleNested)
    )
}

fn explain(reference: &Reference, desktops: Option<&str>) -> Vec<String> {
    let source = display(&reference.path);
    let mut lines = vec![format!("Source {} · {source}", reference.root + 1)];

    if let Some(priority) = reference.priority {
        let id = reference
            .path
            .file_name()
            .map_or_else(String::new, |s| text::display(s.as_bytes()));
        lines.push(format!("Desktop ID · {id}"));
        lines.push(match priority {
            Priority::First => "First in selected desktop order".into(),
            Priority::Uncertain => "Precedence uncertain · higher source unavailable".into(),
            Priority::PossibleNested => "Precedence uncertain · possible nested desktop ID".into(),
            Priority::Shadowed { by, masked } => {
                let why = if masked { " · Hidden=true" } else { "" };
                format!("Shadowed by source {}{why}", by + 1)
            }
        });
    }

    match &reference.declared {
        Some(Declaration::Bundle(bundle)) => {
            lines.push("XML · CFBundlePackageType = APPL".into());
            lines.push(format!(
                "CFBundleIdentifier · {}",
                text::display(bundle.identifier.as_bytes())
            ));
            lines.push(format!(
                "Main · Contents/MacOS/{}",
                text::display(bundle.executable.as_bytes())
            ));

            if let Some(name) = &bundle.name {
                lines.push(format!(
                    "Declared name · {}",
                    text::display(name.as_bytes())
                ));
            }
        }
        Some(Declaration::Desktop(entry)) => {
            lines.push("[Desktop Entry] · Type=Application".into());

            if let Some(name) = &entry.name {
                lines.push(format!("Name · {}", text::display(name.as_bytes())));
            }

            if let Some(path) = &entry.target {
                lines.push(format!("Exec · {}", text::display(path.as_bytes())));
            }

            if entry.godot_command {
                lines.push("Exec · godot %f · unresolved".into());
            }

            if entry.flatpak {
                lines.push("Flatpak declaration · host cache rule unavailable".into());
            }

            if entry.no_display {
                lines.push("NoDisplay=true · hidden from menus".into());
            }

            if entry.only_show_in.is_some() || entry.not_show_in.is_some() {
                for (key, list) in [
                    ("OnlyShowIn", &entry.only_show_in),
                    ("NotShowIn", &entry.not_show_in),
                ] {
                    if let Some(list) = list {
                        lines.push(format!("{key} · {}", text::display(list.as_bytes())));
                    }
                }

                let rule = match entry.menu_visible(desktops) {
                    Some(true) => "allows this desktop",
                    Some(false) => "hidden on this desktop",
                    None => "desktop unknown",
                };

                lines.push(format!("Menu visibility · {rule}"));
            }

            if entry.try_exec {
                lines.push("TryExec present · never run or searched".into());
            }
        }
        None => {}
    }

    lines
}

pub(super) fn display(path: &Path) -> String {
    text::display(path.as_os_str().as_bytes())
}
