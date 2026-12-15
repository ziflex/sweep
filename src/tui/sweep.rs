//! Manual Sweep. This is the only bridge from the explorer to the executor.
//! The app holds display data. Only the runtime owns a prepared request.
use super::{
    App, Runtime, TuiSlot, View,
    app::{Explorer, Mode, Phase, QueryList, SelectionState},
    locate,
    query::QueryKind,
    reconcile::Fingerprint,
    text,
};
use crate::classify::Analysis;
use crate::execute as engine;
use crate::scanner::CancelToken;
use crate::storage::{NodeId, ScanIdentity, ScanResult, Stats};
use crossbeam_channel::{Receiver, Sender, bounded, never};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use std::sync::Arc;
use std::time::{Duration, Instant};

mod rows;
mod worker;
pub(super) use worker::{Controller, Retained, SHUTDOWN_WAIT};
#[cfg(test)]
mod tests;

/// Created only by the private confirmation transition. Never part of a
/// cloneable event, display object or public effect.
#[derive(Debug)]
pub(crate) struct Affirmed(());

#[derive(Debug)]
enum Action {
    Prepare,
    Discard,
    Cancel,
    Commit(Affirmed),
}

#[derive(Debug, PartialEq, Eq, Default)]
pub(super) enum Page {
    #[default]
    Closed,
    Preparing,
    Confirm,
    Blocked,
    Running,
    Report,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ReportState {
    Refreshing,
    Stopping,
    Ready,
    Retry,
    ScannerStopped,
}

#[derive(Debug)]
pub(super) struct Preview {
    pub roots: Vec<String>,
    pub total: usize,
    pub stats: Stats,
    pub warnings: Vec<String>,
}

/// Summary for a dispatched Sweep whose report did not arrive before exit.
pub(super) fn unreported_summary() -> String {
    Record::unreported().summary()
}

fn path(scan: &ScanResult, id: NodeId) -> String {
    text::display(&locate::path_of(scan, id))
}

fn preview(
    req: &engine::Request,
    analysis: Option<&Analysis>,
    stop: &CancelToken,
) -> Result<Preview, engine::Error> {
    use std::collections::BTreeMap;
    let scan = req.scan();
    let mut stats = Stats::default();
    let mut roots = Vec::with_capacity(req.roots().len());
    let mut labels = BTreeMap::new();
    let mut warnings = Vec::new();
    let index = analysis
        .map(|a| &a.classification)
        .filter(|c| c.belongs_to(scan));
    for &id in req.roots() {
        engine::check(stop)?;
        let node = scan.node(id);
        stats.add(&node.stats());
        let kind = if node.is_dir() {
            "directory + contents"
        } else if node.kind() == crate::platform::Kind::Symlink {
            "symlink only"
        } else {
            "file"
        };
        roots.push(format!("{kind}  {}", path(scan, id)));
        if let Some(index) = index {
            let e = index
                .effective(scan, id)
                .map_err(|_| engine::Error::Stale)?;
            for inherited in e.primary.iter().chain(&e.also).filter(|e| !e.is_direct()) {
                labels
                    .entry((
                        inherited.rule().label,
                        inherited.confidence.as_str(),
                        "inherited",
                    ))
                    .or_insert(id);
            }
        }
    }
    if let Some(index) = index {
        // Include labels deep in a selected directory without walking its
        // ancestors again for every descendant.
        for &id in req.order() {
            engine::check(stop)?;
            if let Some(d) = index.find(id.0) {
                for l in index.direct_labels(d) {
                    if let Some(rule) = l.rule_id() {
                        labels
                            .entry((rule.rule().label, l.confidence.as_str(), "direct"))
                            .or_insert(id);
                    }
                }
            }
        }
        for ((label, confidence, via), id) in labels {
            warnings.push(format!(
                "{label} ({confidence}, {via}) · {}",
                path(scan, id)
            ));
        }
    } else {
        warnings.push("Classification unavailable. Check each selected location.".into());
    }
    Ok(Preview {
        roots,
        total: req.order().len(),
        stats,
        warnings,
    })
}

fn reason(err: engine::Error) -> String {
    use engine::Error::*;
    match err {
        Empty => "Select at least one entry",
        Stale => "The scan or selection changed. Review again",
        Incomplete => "Incomplete scan or identity evidence. Rescan before retrying",
        Changed => "The entry, parent or spelling changed. Rescan before retrying",
        Unexpected => "Directory contents changed. Rescan before retrying",
        Protected => "Protected location, home directory or account restriction",
        Boundary => "Requires writable local APFS without mount boundaries",
        Unsupported => "Only files, directories and symbolic links are supported",
        Cancelled => "Cancellation requested",
        Io(errno) => return std::io::Error::from_raw_os_error(errno).to_string(),
        Uncertain => "Could not verify the effect of the native call",
        Internal => "Internal worker error",
    }
    .into()
}

/// Explain the failed check using only evidence from the reviewed scan.
fn blocked_reason(scan: &ScanResult, err: engine::Error, current: Option<NodeId>) -> String {
    use crate::{platform::ErrClass, storage::State};
    if err != engine::Error::Incomplete {
        return reason(err);
    }
    if scan.info().interrupted {
        return "The scan was interrupted. Rescan before retrying.".into();
    }
    let Some(id) = current else {
        return reason(err);
    };
    let node = scan.node(id);
    if let Some(issue) = node
        .issues()
        .iter()
        .find(|i| i.class() != ErrClass::SymlinkNotFollowed)
    {
        return format!("Incomplete scan · {}", issue.err.reason());
    }
    if node.state() != State::Scanned {
        return format!(
            "Incomplete scan · {}",
            super::app::state_label(node.state())
        );
    }
    if node.object_id().is_some_and(|id| id.weak()) {
        return "Could not verify identity · file creation time unavailable".into();
    }
    "Could not verify the entry or its parent. Rescan before retrying.".into()
}

/// Outcome of one dispatched Sweep. `label` is its only wording: the
/// report and the exit summary both use it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Outcome {
    Completed,
    PartiallyUncertain,
    Uncertain,
    PartiallyCancelled,
    PartiallyStopped,
    Cancelled,
    Rejected,
    Failed,
    Unknown,
}
impl Outcome {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Completed => "Removal complete",
            Self::PartiallyUncertain => "Partially completed · uncertain effect",
            Self::Uncertain => "Uncertain effect",
            Self::PartiallyCancelled => "Partially completed · cancelled",
            Self::PartiallyStopped => "Partially completed · stopped",
            Self::Cancelled => "Cancelled",
            Self::Rejected => "Rejected before mutation",
            Self::Failed => "Failed",
            Self::Unknown => "Outcome unknown",
        }
    }
}

#[derive(Debug)]
pub(super) struct Record {
    pub outcome: Outcome,
    pub counts: String,
    pub detail: String,
    report: Option<engine::Report>,
}
impl Record {
    fn new(r: engine::Report) -> Self {
        // Only the last attempt can be inconclusive. A failed call can
        // also have an uncertain postcondition. Report both facts.
        let last = r.attempts.last();
        let failed = last.is_some_and(|a| a.call.is_err());
        let uncertain = r.interrupted_step.is_some()
            || last.is_some_and(|a| {
                a.uncertainty.is_some()
                    || (a.call.is_ok() && a.observed != engine::Observation::Absent)
                    || (a.call.is_err() && a.observed != engine::Observation::Remains)
            });
        let cancelled = matches!(r.stopped, Some((_, engine::Error::Cancelled)));
        let outcome = if uncertain {
            if r.partial() {
                Outcome::PartiallyUncertain
            } else {
                Outcome::Uncertain
            }
        } else if r.stopped.is_none() {
            Outcome::Completed
        } else if r.partial() {
            if cancelled {
                Outcome::PartiallyCancelled
            } else {
                Outcome::PartiallyStopped
            }
        } else if cancelled {
            Outcome::Cancelled
        } else if r.attempts.is_empty() && !matches!(r.stopped, Some((_, engine::Error::Internal)))
        {
            Outcome::Rejected
        } else {
            Outcome::Failed
        };
        let counts = format!(
            "{} confirmed removed · {} failed calls · {} uncertain · {} unattempted",
            r.removed,
            usize::from(failed),
            usize::from(uncertain),
            r.unattempted().len()
        );
        let mut detail = String::new();
        if let Some((id, e)) = r.stopped {
            detail = reason(e);
            if let Some(id) = id {
                detail.push_str(&format!(" · {}", path(r.request.scan(), id)));
            }
        }
        if let Some(a) = last.filter(|_| r.interrupted_step.is_none() && (failed || uncertain)) {
            let call = if a.call.is_ok() {
                "succeeded"
            } else {
                "failed"
            };
            detail.push_str(&format!(
                " · call {call}, subsequent observation {:?}",
                a.observed
            ));
            if a.call.is_ok() && uncertain {
                detail.push_str(" · deletion may have occurred");
            }
        }
        if r.interrupted_step.is_some() {
            detail.push_str(" · native result unknown, deletion may have occurred");
        }
        Self {
            outcome,
            counts,
            detail,
            report: Some(r),
        }
    }
    fn lost() -> Self {
        Self {
            outcome: Outcome::Uncertain,
            counts: "Worker stopped without a report".into(),
            detail: "Deletion may have occurred. Inspect the refreshed scan.".into(),
            report: None,
        }
    }
    /// No report arrived before exit. A dispatched native call cannot be
    /// recalled: never describe it as cancelled or as without effect.
    pub(super) fn unreported() -> Self {
        Self {
            outcome: Outcome::Unknown,
            counts: "No report before exit".into(),
            detail: "A dispatched native call may still complete. Deletion may have occurred. \
                     Cancellation was requested. Rescan to inspect."
                .into(),
            report: None,
        }
    }
    pub(super) fn summary(&self) -> String {
        let mut summary = format!("Sweep · {} · {}", self.outcome.label(), self.counts);
        if !self.detail.is_empty() {
            summary.push_str(" · ");
            summary.push_str(&self.detail);
        }
        summary
    }
    pub(super) fn len(&self) -> usize {
        self.report.as_ref().map_or(0, |r| r.request.order().len())
    }
    pub(super) fn entry(&self, i: usize) -> Option<String> {
        let r = self.report.as_ref()?;
        let id = *r.request.order().get(i)?;
        let state = if i < r.removed {
            "removed"
        } else if r.interrupted_step == Some(id) {
            "uncertain"
        } else if let Some(a) = r.attempts.get(i) {
            if a.call.is_err() {
                if a.uncertainty.is_some() {
                    "failed, uncertain"
                } else {
                    "failed"
                }
            } else {
                "uncertain"
            }
        } else {
            "unattempted"
        };
        Some(format!("{state}  {}", path(r.request.scan(), id)))
    }
}

#[derive(Debug, Default)]
pub(super) struct Sweep {
    pub page: Page,
    pub available: bool,
    pub preview: Option<Arc<Preview>>,
    pub record: Option<Arc<Record>>,
    pub blocked: Vec<String>,
    blocked_root: Option<NodeId>,
    pub progress: String,
    pub counts: String,
    pub current: String,
    pub cancelling: bool,
    pub delete: bool,
    pub scroll: usize,
    // Only navigation changes the anchor. Reflow can temporarily move
    // report_top above it to fill the last page.
    report_anchor: rows::Position,
    pub report_top: rows::Position,
    pub lines: Vec<String>,
    pub refreshing: bool,
    pub revision: u64,
    binding: Option<(ScanIdentity, u64)>,
    drawn: bool,
    visible_since: Option<Instant>,
    action: Option<Action>,
    navigation: Option<Navigation>,
}

#[derive(Debug)]
struct Navigation {
    dir: Vec<(Vec<u8>, Fingerprint)>,
    row: Option<(Vec<u8>, Fingerprint)>,
    index: usize,
}

impl App {
    pub(super) fn report_state(&self) -> ReportState {
        if self.sweep.refreshing {
            if self.phase == Phase::Cancelling {
                ReportState::Stopping
            } else {
                ReportState::Refreshing
            }
        } else if self.data.is_some() {
            ReportState::Ready
        } else if self.scanner_lost {
            ReportState::ScannerStopped
        } else {
            ReportState::Retry
        }
    }

    pub(super) fn sweep_drawn(&mut self, size: (u16, u16), at: Instant) {
        let waiting = self.sweep.page == Page::Report && self.report_state() != ReportState::Ready;
        let s = &mut self.sweep;
        // A waiting frame counts for quit, but cannot enable navigation.
        if waiting {
            s.visible_since = None;
        } else if !s.drawn || s.visible_since.is_none() {
            s.visible_since = Some(at);
        }
        s.drawn = size == self.size
            && size.0 >= super::views::MIN_WIDTH
            && size.1 >= super::views::MIN_HEIGHT;
        if !s.drawn {
            s.delete = false;
        }
    }
    // The runtime drains a batch of queued keys after each state change. A
    // key stamped before the current frame reached the terminal must not act
    // on what that frame shows.
    pub(super) fn accept_sweep_input(&self, at: Instant, msg: &super::Msg) -> bool {
        // Navigate only after the refreshed report controls were drawn.
        if self.sweep.page == Page::Report
            && let super::Msg::Key(k) = msg
            && matches!(k.code, KeyCode::Char('1') | KeyCode::Enter | KeyCode::Esc)
        {
            return self.sweep.drawn && self.sweep.visible_since.is_some_and(|t| at >= t);
        }
        // A key queued before the prompt or changed focus reached the
        // terminal must not select or activate the destructive button. Keys
        // that can move focus away from it always pass: `sweep_key` turns an
        // early one into a reset to Cancel instead of dropping it.
        if self.sweep.page == Page::Confirm
            && let super::Msg::Key(k) = msg
        {
            let current = self.sweep.drawn && self.sweep.visible_since.is_some_and(|t| at >= t);
            return match k.code {
                KeyCode::Enter | KeyCode::Right => current,
                // The focus might have been drawn while this key waited
                // in the input queue. Only a fresh toggle can arm Delete.
                KeyCode::Tab | KeyCode::BackTab if self.sweep.drawn && !self.sweep.delete => {
                    current
                }
                _ => true,
            };
        }
        true
    }
    pub(super) fn sweep_resize(&mut self) {
        self.sweep.drawn = false;
        self.sweep.delete = false;
        self.sweep.scroll = 0;
        self.sweep.lines = super::views::sweep_lines(&self.sweep, self.size);
        if self.sweep.page == Page::Report {
            self.sweep.reflow_report(self.size);
        }
    }
    pub(super) fn discard_preview(&mut self) {
        let s = &mut self.sweep;
        if matches!(s.page, Page::Confirm | Page::Preparing | Page::Blocked) {
            s.page = Page::Closed;
            s.binding = None;
            s.preview = None;
            s.blocked.clear();
            s.blocked_root = None;
            s.lines.clear();
            s.action = Some(Action::Discard);
        }
    }
    fn block_sweep(&mut self, message: String, current: Option<NodeId>) {
        let mut details = vec![message];
        let mut root = None;
        if let Some(id) = current
            && let Some(scan) = self.result()
            && self.sweep.binding.as_ref() == Some(&(scan.identity().clone(), self.sweep.revision))
        {
            // Nested marks are covered by the outermost selected directory.
            let mut cursor = Some(id);
            while let Some(n) = cursor {
                if self.is_selected(n) {
                    root = Some(n);
                }
                cursor = scan.node(n).parent();
            }
            if let Some(folder) = root.filter(|&n| n != id) {
                details.push(format!("Selected folder · {}", path(scan, folder)));
            }
            details.push(format!("Blocked entry · {}", path(scan, id)));
        }
        let s = &mut self.sweep;
        s.page = Page::Blocked;
        s.scroll = 0;
        s.preview = None;
        s.blocked = details;
        s.blocked_root = root;
        self.sweep_resize();
    }
    fn begin_sweep(&mut self) {
        let error = if !self.sweep.available {
            Some(
                "Sweep unavailable · requires the native Apple silicon explorer and writable local APFS",
            )
        } else if self.scanner_lost {
            Some("Sweep unavailable · scanner stopped")
        } else if self.phase != Phase::Browsing {
            Some("Finish scanning before Sweep")
        } else if self.selection.set.is_empty() {
            Some("Space selects entries for Sweep")
        } else {
            None
        };
        if let Some(e) = error {
            self.message = Some(e.into());
            return;
        }
        let Some(scan) = self.result().cloned() else {
            return;
        };
        self.dismiss_details();
        let s = &mut self.sweep;
        s.binding = Some((scan.identity().clone(), s.revision));
        s.page = Page::Preparing;
        s.cancelling = false;
        s.drawn = false;
        s.delete = false;
        s.scroll = 0;
        s.progress = "Preparing selection".into();
        s.counts.clear();
        s.current.clear();
        s.action = Some(Action::Prepare);
    }

    pub(super) fn sweep_key(&mut self, k: KeyEvent) -> bool {
        use KeyCode::*;
        let ctrl_c =
            k.modifiers.contains(KeyModifiers::CONTROL) && matches!(k.code, Char('c' | 'C'));
        let press = k.kind == KeyEventKind::Press && (k.modifiers - KeyModifiers::SHIFT).is_empty();
        let cancel = ctrl_c || matches!(k.code, Esc | Char('q' | 'n'));
        match self.sweep.page {
            Page::Closed => {
                if self.view == View::Review
                    || self.mode != Mode::Normal
                    || self.details_focus
                    || !press
                {
                    return false;
                }
                match k.code {
                    Char('W') => self.begin_sweep(),
                    Char('V') if self.sweep.record.is_some() => self.open_report(),
                    _ => return false,
                }
            }
            Page::Preparing | Page::Running => {
                // In raw mode Ctrl+C is keyboard input. Exit through the
                // session so restoration still precedes the bounded wait.
                if ctrl_c && k.kind != KeyEventKind::Press {
                    return true;
                }
                if ctrl_c && self.sweep.cancelling {
                    self.quit(super::EXIT_INTERRUPTED);
                } else if (cancel || k.code == Char('x')) && !self.sweep.cancelling {
                    self.sweep.cancelling = true;
                    self.sweep.action = Some(Action::Cancel);
                }
            }
            Page::Blocked => {
                if cancel || k.code == Enter {
                    self.discard_preview();
                } else if press && matches!(k.code, Char('4' | 'r')) {
                    if k.code == Char('4')
                        && let Some(root) = self.sweep.blocked_root
                        && let Some(i) = self.selection.rows.iter().position(|&id| id == root)
                    {
                        self.selection.cursor.index = i;
                    }
                    self.discard_preview();
                    // Normal handling keeps the row visible or asks to rescan.
                    return false;
                } else {
                    self.scroll_sweep(&k);
                }
            }
            Page::Confirm => {
                if cancel {
                    self.discard_preview();
                } else if matches!(k.code, Left | Tab | BackTab) && !(press && self.sweep.drawn) {
                    // Received before the current focus was drawn: the user
                    // may be backing out. Disarm rather than ignore it.
                    self.sweep.delete = false;
                    self.sweep.drawn = false;
                } else if press && self.sweep.drawn {
                    match k.code {
                        Left | Right | Tab | BackTab => {
                            self.sweep.delete = match k.code {
                                Left => false,
                                Right => true,
                                _ => !self.sweep.delete,
                            };
                            self.sweep.drawn = false;
                        }
                        Enter if !self.sweep.delete => self.discard_preview(),
                        Enter => {
                            self.invalidate_live();
                            let s = &mut self.sweep;
                            s.page = Page::Running;
                            s.drawn = false;
                            s.progress = "Validating".into();
                            s.counts.clear();
                            s.current.clear();
                            s.action = Some(Action::Commit(Affirmed(())));
                        }
                        _ => self.scroll_sweep(&k),
                    }
                }
            }
            Page::Report => {
                let state = self.report_state();
                if matches!(state, ReportState::Refreshing | ReportState::Stopping)
                    && (ctrl_c || k.code == Char('x'))
                {
                    if state == ReportState::Refreshing {
                        self.effects.push(super::app::Effect::Cancel);
                        self.phase = Phase::Cancelling;
                    } else if ctrl_c {
                        // As elsewhere in the explorer: Ctrl+C again quits.
                        self.quit(super::EXIT_INTERRUPTED);
                    }
                } else if (self.sweep.drawn
                    || self.size.0 < super::views::MIN_WIDTH
                    || self.size.1 < super::views::MIN_HEIGHT)
                    && (k.code == Char('q') || ctrl_c)
                {
                    self.quit(if ctrl_c { super::EXIT_INTERRUPTED } else { 0 });
                } else if state == ReportState::Retry && k.code == Char('r') {
                    self.start_refresh();
                } else if state == ReportState::Ready
                    && press
                    && self.sweep.drawn
                    && self.sweep.visible_since.is_some()
                    && matches!(k.code, Char('1') | Esc | Enter)
                {
                    self.sweep.page = Page::Closed;
                    if k.code == Char('1') {
                        self.switch_view(View::Overview);
                    }
                } else {
                    self.scroll_sweep(&k);
                }
            }
        }
        true
    }

    fn scroll_sweep(&mut self, k: &KeyEvent) {
        let s = &mut self.sweep;
        if s.page == Page::Report {
            s.scroll_report(self.size, k);
        } else {
            let h = self.size.1.saturating_sub(6) as usize;
            if let Some(i) = super::app::scroll_key(k, s.scroll, h, s.lines.len().saturating_sub(1))
            {
                s.scroll = i;
            }
        }
    }

    fn start_refresh(&mut self) {
        self.sweep.refreshing = true;
        self.start_scan(self.request.clone());
    }

    fn open_report(&mut self) {
        self.sweep.page = Page::Report;
        self.sweep.report_anchor = Default::default();
        self.sweep.report_top = Default::default();
        self.sweep_resize();
    }

    fn swept(&mut self, record: Arc<Record>) {
        self.sweep.record = Some(record);
        self.open_report();
        self.sweep.preview = None;
        self.sweep.binding = None;
        self.sweep.cancelling = false;
        // The old arena now belongs to the report, never to live views.
        if let Some(d) = self.data.take() {
            let r = &d.result;
            let capture = |id| (locate::path_of(r, id), Fingerprint::of(r, id));
            let mut dir = Vec::new();
            let mut cur = self.explorer.dir;
            while let Some(id) = cur {
                dir.push(capture(id));
                cur = r.node(id).parent();
            }
            self.sweep.navigation = Some(Navigation {
                dir,
                row: self.explorer_row().map(capture),
                index: self.explorer.cursor.index,
            });
            self.request = d.request;
        }
        self.invalidate_live();
        self.invalidate_review();
        for kind in [
            QueryKind::Search,
            QueryKind::Files,
            QueryKind::Classify,
            QueryKind::Selection,
        ] {
            self.effects.push(super::app::Effect::CancelQuery(kind));
        }
        self.selection = SelectionState::default();
        self.sweep.revision += 1;
        self.explorer = Explorer::default();
        self.overview = Default::default();
        self.files.list = QueryList::default();
        self.search.list = QueryList::default();
        self.artifacts = Default::default();
        self.view = View::Overview;
        self.dismiss_details();
        if self.scanner_lost {
            self.refresh_failed("Scanner stopped. Restart Sweep")
        } else {
            self.start_refresh();
        }
    }
    pub(super) fn refresh_failed(&mut self, msg: &str) {
        self.sweep.refreshing = false;
        self.phase = Phase::Failed(msg.into());
    }
    pub(super) fn refreshed(&mut self) {
        let Some(r) = self.result().cloned() else {
            return;
        };
        self.sweep.refreshing = false;
        self.sweep.visible_since = None;
        let Some(nav) = self.sweep.navigation.take() else {
            return;
        };
        let points = r.entry_points();
        let find = |(p, fp): &(Vec<u8>, Fingerprint)| {
            let id = points.find(p)?;
            fp.check(&Fingerprint::of(&r, id)).ok().map(|_| id)
        };
        if let Some(id) = nav.dir.iter().find_map(find) {
            self.root_row_for(id);
            self.open_dir(id);
            self.view = View::Explorer;
            let len = self.list_len();
            let h = self.list_height();
            self.explorer.cursor.set(nav.index, len, h);
            if let Some(row) = nav.row.as_ref().and_then(find) {
                self.highlight(row);
            }
        } else if !nav.dir.is_empty() {
            self.view = View::Overview;
        }
    }
}

#[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
impl App {
    pub(crate) fn confirming_sweep(&self) -> bool {
        self.sweep.page == Page::Confirm
    }
    pub(crate) fn sweep_reported(&self) -> bool {
        self.sweep.page == Page::Report
    }
    pub(crate) fn sweep_refreshed(&self) -> bool {
        self.sweep_reported() && !self.sweep.refreshing
    }
    pub(crate) fn sweep_removing(&self) -> bool {
        self.sweep.page == Page::Running && self.sweep.progress == "Deleting permanently"
    }
}
