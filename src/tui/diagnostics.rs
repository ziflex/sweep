//! Read-only scan evidence. Build a sparse index on the existing query worker.
//! The app keeps only cursors and a reference to that scan's finished index.

use super::app::{App, ArtRow, Cursor, Effect, Explorer, Loaded, Mode, View, scroll_key};
use super::query::{QueryKind, Spec};
use super::state::Filter;
use super::{Projection, locate};
use crate::platform::{ErrClass, SysOp};
use crate::storage::{Issue, IssueOp, NodeId, RootRecord, RootStatus, ScanIdentity, ScanResult};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::collections::{BTreeMap, HashMap};
use std::os::unix::ffi::OsStrExt;
use std::sync::Arc;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Cause {
    Permission,
    Privacy,
    Changed,
    Missing,
    Symlink,
    /// Linux: a directory that opening would have mounted; never entered.
    Automount,
    Other,
    Internal,
}

impl Cause {
    pub fn label(self) -> &'static str {
        match self {
            Self::Permission => "Permission denied",
            Self::Privacy => "Operation not permitted",
            Self::Changed => "Changed during scan",
            Self::Missing => "Missing root",
            Self::Symlink => "Symlink not followed",
            Self::Automount => "Automount not entered",
            Self::Other => "Other read failure",
            Self::Internal => "Internal failure",
        }
    }
}

/// A failed root lookup has no arena entry. Never resolve its path again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Source {
    Node(NodeId),
    Root(usize),
}

fn root_source(i: usize, root: &RootRecord) -> Source {
    root.node.map_or(Source::Root(i), Source::Node)
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Record {
    pub source: Source,
    pub issue: Issue,
    pub path: Vec<u8>,
}

impl Record {
    pub fn cause(&self) -> Cause {
        match self.issue.class() {
            ErrClass::Permission => Cause::Permission,
            ErrClass::Privacy => Cause::Privacy,
            ErrClass::Vanished if matches!(self.source, Source::Root(_)) => Cause::Missing,
            ErrClass::Changed | ErrClass::Vanished => Cause::Changed,
            ErrClass::SymlinkNotFollowed => Cause::Symlink,
            ErrClass::AutomountNotTriggered => Cause::Automount,
            ErrClass::Other if self.issue.err.sys == SysOp::Internal => Cause::Internal,
            ErrClass::Other => Cause::Other,
        }
    }

    // The coordinator records this on the listing directory without a name.
    pub fn parent_only(&self) -> bool {
        self.issue.warning
            && self.issue.op == IssueOp::Lstat
            && self.issue.class() == ErrClass::Vanished
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Groups {
    pub all: Vec<usize>,
    pub causes: BTreeMap<Cause, Vec<usize>>,
    pub unreadable: usize,
    pub roots: usize,
    pub warnings: usize,
}

impl Groups {
    fn push(&mut self, i: usize, record: &Record) {
        self.all.push(i);
        self.causes.entry(record.cause()).or_default().push(i);
        if record.issue.warning {
            self.warnings += 1;
        } else if matches!(record.source, Source::Root(_)) {
            self.roots += 1;
        } else {
            self.unreadable += 1;
        }
    }

    pub fn group(&self, index: usize) -> (Option<Cause>, &[usize]) {
        if let Some((cause, rows)) = index.checked_sub(1).and_then(|n| self.causes.iter().nth(n)) {
            (Some(*cause), rows)
        } else {
            (None, &self.all)
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Index {
    pub(super) scan: ScanIdentity,
    pub(super) records: Vec<Record>,
    pub(super) all: Groups,
    by_root: HashMap<Source, Groups>,
    pub(super) unvisited_roots: usize,
}

impl Index {
    pub(super) fn build(
        scan: &ScanResult,
        roots: &[usize],
        projection: &Projection,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<Self> {
        let mut records = Vec::with_capacity(scan.issue_count());
        let mut by_root = HashMap::<Source, Groups>::new();
        let mut unvisited_roots = 0;
        for &i in roots {
            if cancelled() {
                return None;
            }
            let root = scan.roots().get(i)?;
            by_root.entry(root_source(i, root)).or_default();
            unvisited_roots += usize::from(root.status == RootStatus::NotScanned);
            if let Some(issue) = root.issue {
                let path = root.path.as_ref().unwrap_or(&root.requested);
                records.push(Record {
                    source: Source::Root(i),
                    issue,
                    path: path.as_os_str().as_bytes().to_vec(),
                });
            }
        }
        for (id, issue) in scan.issue_records() {
            if cancelled() {
                return None;
            }
            if !projection.hidden(id) {
                records.push(Record {
                    source: Source::Node(id),
                    issue,
                    path: locate::path_of(scan, id),
                });
            }
        }
        // Arena order depends on worker completion. Compare the raw spelling
        // before escaping it. Keep repeated warnings on the same directory.
        records.sort_by(|a, b| {
            let key = |i: Issue| (i.op as u8, i.class(), i.err.sys as u8, i.err.errno);
            a.issue
                .warning
                .cmp(&b.issue.warning)
                .then_with(|| a.path.cmp(&b.path))
                .then_with(|| key(a.issue).cmp(&key(b.issue)))
        });
        let mut all = Groups::default();
        for (i, record) in records.iter().enumerate() {
            if cancelled() {
                return None;
            }
            all.push(i, record);
            // A nested request also sees its subtree. Duplicate requests
            // share the same bucket. Neither changes the all-roots count.
            let mut source = Some(record.source);
            while let Some(owner) = source {
                if let Some(group) = by_root.get_mut(&owner) {
                    group.push(i, record);
                }
                source = match owner {
                    Source::Node(id) => scan.node(id).parent().map(Source::Node),
                    Source::Root(_) => None,
                };
            }
        }
        (!cancelled()).then(|| Self {
            scan: scan.identity().clone(),
            records,
            all,
            by_root,
            unvisited_roots,
        })
    }

    pub(super) fn groups(&self, data: &Loaded, root: Option<usize>) -> &Groups {
        root.and_then(|i| {
            let r = data.result.roots().get(i)?;
            self.by_root.get(&root_source(i, r))
        })
        .unwrap_or(&self.all)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Page {
    #[default]
    Causes,
    Roots,
    Issues,
    Details,
    Fallbacks,
}

impl Page {
    pub(super) fn scrollable(self) -> bool {
        matches!(self, Self::Details | Self::Fallbacks)
    }
}

/// Move the old listing out of the way rather than copying it or clearing
/// the user's filters. Marks are always the ordinary, live selection.
#[derive(Debug)]
struct Origin {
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

#[derive(Debug, Default)]
pub(super) struct Diagnostics {
    pub pending: Option<u64>,
    pub error: Option<String>,
    pub index: Option<Arc<Index>>,
    pub page: Page,
    pub help: bool,
    pub root: Option<usize>,
    pub roots: Cursor,
    pub causes: Cursor,
    pub issues: Cursor,
    pub scroll: usize,
    origin: Option<Box<Origin>>,
}

impl Diagnostics {
    pub fn visiting(&self) -> bool {
        self.origin.is_some()
    }

    pub fn current<'a>(&'a self, data: &Loaded) -> Option<(&'a Index, &'a Groups)> {
        let index = self
            .index
            .as_deref()
            .filter(|i| &i.scan == data.result.identity())?;
        Some((index, index.groups(data, self.root)))
    }

    pub fn selected(&self, data: &Loaded) -> Option<&Record> {
        let (index, groups) = self.current(data)?;
        let (_, rows) = groups.group(self.causes.index);
        index.records.get(*rows.get(self.issues.index)?)
    }
}

impl App {
    pub(super) fn open_diagnostics(&mut self) {
        let Some(data) = &self.data else { return };
        if self.diagnostics.visiting() {
            self.return_to_diagnostics();
            return;
        }
        self.mode = Mode::Diagnostics;
        if self.diagnostics.index.is_none() && self.diagnostics.pending.is_none() {
            let roots = data.rows.iter().map(|row| row.root).collect();
            self.diagnostics.error = None;
            self.diagnostics.pending = self.query(Spec::Diagnostics(roots));
        }
    }

    fn close_diagnostics(&mut self) {
        if self.diagnostics.pending.take().is_some() {
            self.effects
                .push(Effect::CancelQuery(QueryKind::Diagnostics));
        }
        if self.mode == Mode::Diagnostics {
            self.mode = Mode::Normal;
        }
    }

    pub(super) fn invalidate_diagnostics(&mut self) {
        self.close_diagnostics();
        self.diagnostics = Diagnostics::default();
    }

    fn reveal_issue(&mut self) {
        let Some(data) = &self.data else { return };
        let Some(record) = self.diagnostics.selected(data) else {
            return;
        };
        let Source::Node(id) = record.source else {
            if self.diagnostics.page != Page::Details {
                self.diagnostics.page = Page::Details;
                self.diagnostics.scroll = 0;
            }
            return;
        };
        if data.projection.hidden(id) {
            return;
        }
        let node = data.result.node(id);
        let parent_only = record.parent_only();
        // A non-directory tree root has no listing to open. Show its
        // exact Overview row, never an empty folder or a path match.
        let overview = if node.parent().is_none() && !node.is_dir() {
            let Some(row) = data.rows.iter().position(|r| r.node == Some(id)) else {
                return;
            };
            Some(row)
        } else {
            None
        };
        let root_at = |i: usize| data.rows.get(i).map(|row| row.root);
        self.diagnostics.origin = Some(Box::new(Origin {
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
        }));
        self.mode = Mode::Normal;
        self.dismiss_details();
        if let Some(row) = overview {
            self.view = View::Overview;
            self.overview.index = row;
            self.clamp_all();
            self.message = Some("Root entry shown in Overview".into());
        } else {
            self.goto(id);
            if parent_only {
                self.message = Some("Recorded folder · child name unknown".into());
            }
        }
    }

    pub(super) fn return_to_diagnostics(&mut self) {
        let Some(origin) = self.diagnostics.origin.take() else {
            return;
        };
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
        self.mode = Mode::Diagnostics;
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
        self.resize_diagnostics();
    }

    pub(super) fn resize_diagnostics(&mut self) {
        let Some(data) = &self.data else { return };
        let Some((_, groups)) = self.diagnostics.current(data) else {
            return;
        };
        let causes = groups.causes.len() + 1;
        let issues = groups.group(self.diagnostics.causes.index).1.len();
        let height = |page| super::views::diagnostics::height(self.size, page);
        self.diagnostics.causes.clamp(causes, height(Page::Causes));
        self.diagnostics.issues.clamp(issues, height(Page::Issues));
        self.diagnostics
            .roots
            .clamp(data.rows.len() + 1, height(Page::Roots));
        if self.diagnostics.page.scrollable() {
            let max = super::views::diagnostics::details(self)
                .len()
                .saturating_sub(height(self.diagnostics.page));
            self.diagnostics.scroll = self.diagnostics.scroll.min(max);
        }
    }

    pub(super) fn diagnostics_key(&mut self, k: KeyEvent) {
        use KeyCode::*;
        let page = self.diagnostics.page;
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        if !ctrl {
            match k.code {
                Esc | Left | Backspace | Char('h' | 'q') => {
                    self.diagnostics.page = match page {
                        Page::Details => Page::Issues,
                        Page::Issues | Page::Roots | Page::Fallbacks => Page::Causes,
                        Page::Causes => return self.close_diagnostics(),
                    };
                    return;
                }
                Char('?') => {
                    self.diagnostics.help = true;
                    self.mode = super::views::help::open(self, 0);
                    return;
                }
                Char(c @ ('x' | 'r')) if self.provisional() => return self.refresh_key(c),
                Char(c @ '1'..='7') => {
                    self.close_diagnostics();
                    return self.switch_view(View::ALL[c as usize - '1' as usize]);
                }
                Tab | BackTab => {
                    self.close_diagnostics();
                    return self.cycle_view(k.code == Tab);
                }
                _ => {}
            }
        }
        let Some(data) = &self.data else { return };
        let Some((_, groups)) = self.diagnostics.current(data) else {
            return;
        };
        let height = super::views::diagnostics::height(self.size, page);
        let issues = groups.group(self.diagnostics.causes.index).1.len();
        let len = match page {
            Page::Causes => groups.causes.len() + 1,
            Page::Roots => data.rows.len() + 1,
            Page::Issues => issues,
            Page::Details | Page::Fallbacks => super::views::diagnostics::details(self).len(),
        };
        let state = &mut self.diagnostics;

        if page.scrollable() {
            if let Some(n) = scroll_key(&k, state.scroll, height, len.saturating_sub(height)) {
                state.scroll = n;
                return;
            }
        } else {
            let cursor = match page {
                Page::Causes => &mut state.causes,
                Page::Roots => &mut state.roots,
                _ => &mut state.issues,
            };
            if let Some(n) = scroll_key(&k, cursor.index, height, len.saturating_sub(1)) {
                cursor.set(n, len, height);
                return;
            }
        }
        if ctrl {
            return;
        }
        match k.code {
            Char('d') if page == Page::Causes && !data.fallbacks().is_empty() => {
                state.scroll = 0;
                state.page = Page::Fallbacks;
            }
            Char('f') if page == Page::Causes && !data.rows.is_empty() => {
                let row = data.rows.iter().position(|r| Some(r.root) == state.root);
                state.roots.set(
                    row.map_or(0, |i| i + 1),
                    data.rows.len() + 1,
                    super::views::diagnostics::height(self.size, Page::Roots),
                );
                state.page = Page::Roots;
            }
            Char('i' | 'I') if page == Page::Issues => {
                state.scroll = 0;
                state.page = Page::Details;
            }
            Char('i' | 'I') if page == Page::Details => state.page = Page::Issues,
            Enter | Right | Char('l') => match page {
                Page::Causes if issues > 0 => {
                    state.issues = Cursor::default();
                    state.page = Page::Issues;
                }
                Page::Roots => {
                    state.root = state
                        .roots
                        .index
                        .checked_sub(1)
                        .and_then(|i| data.rows.get(i))
                        .map(|r| r.root);
                    state.causes = Cursor::default();
                    state.page = Page::Causes;
                }
                Page::Issues | Page::Details => self.reveal_issue(),
                _ => {}
            },
            _ => {}
        }
    }
}
