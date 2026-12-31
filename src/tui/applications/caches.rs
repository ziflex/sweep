//! Cache explanations share measurements without changing the installation list.

use super::model::{Index, Item, display, measured_size};
use crate::applications;
use crate::storage::{NodeId, ScanResult};
use std::sync::Arc;

/// Share one prepared panel across competing declarations. Each opens
/// with its own source first, even when the list order has been reversed.
#[derive(Debug)]
pub(super) struct CacheLink {
    pub panel: Arc<CachePanel>,
    pub source: usize,
}

#[derive(Debug)]
pub(super) struct CachePanel {
    pub entry: Option<NodeId>,
    pub lines: Vec<String>,
    pub sources: Vec<(usize, usize)>,
}

impl CachePanel {
    fn new(scan: &ScanResult, cache: applications::Cache) -> Self {
        let mut lines = Vec::new();

        if cache.entry.is_ok() {
            lines.push("Removal may disrupt running apps. Files may reappear.".into());
        }

        if let Some(path) = &cache.path {
            lines.push(format!("Path · {}", display(path)));
        }

        let reason = cache.reason();

        let entry = match cache.entry {
            Ok(id) => {
                measured_size(scan, Some(id), "cache", &mut lines);
                Some(id)
            }
            Err(gap) => {
                lines.push(format!("Size unknown · {gap}"));
                None
            }
        };

        lines.push(format!("Rule · {reason}"));
        lines.push("Writer unknown. The declaration cannot establish ownership.".into());

        if cache.sources.len() > 1 {
            lines.push(format!(
                "{} competing declarations · [ ] compare sources",
                cache.sources.len()
            ));
        }

        lines.push(
            "Hard links count per path. Cache sizes stay separate from installation sizes.".into(),
        );
        lines.push("Custom and self-contained layouts can differ. c shows coverage.".into());

        Self {
            entry,
            lines,
            sources: cache.sources,
        }
    }
}

impl Index {
    pub(super) fn prepare_caches(
        &mut self,
        scan: &ScanResult,
        caches: Vec<applications::Cache>,
        stop: &dyn Fn() -> bool,
    ) -> Option<()> {
        let Some(home) = &self.locations.cache else {
            self.cache_hint.push("Cache discovery is off.".into());
            self.cache_hint.push("Leave Applications with Esc. Choose O → Applications… and press C to include caches before scanning.".into());
            return Some(());
        };

        self.cache_hint
            .push("No supported cache rule for this application record.".into());

        for note in home.notes() {
            self.gaps = true;
            self.cache_hint.push(note.into());
            self.coverage.push(note.into());
        }

        self.cache_hint.push("Only verified Godot bundles or active Godot editor declarations qualify. c shows coverage.".into());

        for cache in caches {
            if stop() {
                return None;
            }

            self.gaps |= cache.gap();

            if let Err(issue) = &cache.entry {
                self.coverage.push(format!("{} · {issue}", cache.reason()));
            }

            let panel = Arc::new(CachePanel::new(scan, cache));

            for (source, &(row, _)) in panel.sources.iter().enumerate() {
                self.rows[row].cache = Some(CacheLink {
                    panel: panel.clone(),
                    source,
                });
            }
        }

        Some(())
    }

    pub(super) fn cache_lines(&self, row: &Item, source: usize, mut push: impl FnMut(&str)) {
        // Several launchers can name the same file. The list label may
        // come from a different launcher than the one behind this match.
        if row.references.len() > 1 {
            push(&format!("File · {}", row.path));
        } else {
            push(&format!("Application · {}", row.label));
        }

        let Some(link) = &row.cache else {
            for line in &self.cache_hint {
                push(line);
            }

            return;
        };

        let panel = &link.panel;

        for line in &panel.lines {
            push(line);
        }

        let Some(&(app, reference)) = panel.sources.get(source) else {
            return;
        };
        let declaration = &self.rows[app];
        push("");

        if panel.sources.len() > 1 {
            let scope = if source == link.source {
                "Selected"
            } else {
                "Competing"
            };

            push(&format!(
                "{scope} · {} of {} · {}",
                source + 1,
                panel.sources.len(),
                declaration.path
            ));
        }

        if self.locations.platform == crate::platform::Platform::Linux {
            push("Installation size unknown");
        }

        for line in &declaration.references[reference] {
            push(line);
        }
    }
}
