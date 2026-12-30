//! Temporary Explorer visits shared by Diagnostics and Applications.

use super::app::{App, ArtRow, Cursor, Explorer, Mode, View};
use super::state::Filter;
use crate::storage::NodeId;

/// Move the old listing out of the way rather than copying it or clearing
/// the user's filters. Marks are always the ordinary, live selection.
#[derive(Debug)]
pub(super) struct Origin {
    view: View,
    overview: Cursor,
    overview_root: Option<usize>,
    explorer_root: Option<usize>,
    entry: Option<NodeId>,
    artifact: Option<ArtRow>,
    explorer: Explorer,
    filter: Filter,
    query: String,
    details: bool,
    details_scroll: usize,
}

impl App {
    pub(super) fn begin_visit(&mut self) -> Option<Box<Origin>> {
        let data = self.data.as_ref()?;
        let root_at = |i: usize| data.rows.get(i).map(|row| row.root);
        let origin = Box::new(Origin {
            view: self.view,
            overview: self.overview,
            overview_root: root_at(self.overview.index),
            explorer_root: self.explorer.root_row.and_then(root_at),
            entry: self.inspected(),
            artifact: self
                .artifacts
                .rows
                .get(self.artifacts.cursor.index)
                .copied(),
            explorer: std::mem::take(&mut self.explorer),
            filter: std::mem::take(&mut self.filter),
            query: std::mem::take(&mut self.query),
            details: self.details,
            details_scroll: self.details_scroll,
        });
        self.mode = Mode::Normal;
        self.dismiss_details();
        Some(origin)
    }

    pub(super) fn end_visit(&mut self, origin: Origin, mode: Mode) {
        self.view = origin.view;
        self.overview = origin.overview;
        self.explorer = origin.explorer;

        // A measure change can reorder the requested roots. Duplicate
        // requests share a node but must keep their own Overview rows.
        if let Some(data) = &self.data {
            let row_for = |root| data.rows.iter().position(|r| r.root == root);

            if let Some(i) = origin.overview_root.and_then(row_for) {
                self.overview.index = i;
            }

            self.explorer.root_row = origin.explorer_root.and_then(row_for);
        }

        self.query = origin.query;
        self.filter = origin.filter;
        self.details = origin.details;
        self.details_scroll = origin.details_scroll;
        self.details_entry = origin.entry;
        self.mode = mode;
        // refresh_listing retains the original Explorer child by node.
        self.refresh_listing();

        if let Some(id) = origin.entry {
            match self.view {
                View::Files => self.files.list.restore_entry(id),
                View::Search => self.search.list.restore_entry(id),
                View::Selection => {
                    if let Some(i) = self.selection.rows.iter().position(|&n| n == id) {
                        self.selection.cursor.index = i;
                    }
                }
                View::Artifacts => {
                    if let Some(i) = self
                        .artifacts
                        .rows
                        .iter()
                        .position(|&r| Some(r) == origin.artifact)
                    {
                        self.artifacts.cursor.index = i;
                    }
                }
                _ => {}
            }
        }

        self.clamp_all();
        if self.details && (origin.entry.is_none() || self.inspected() != origin.entry) {
            self.dismiss_details();
        }
    }
}
