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
use crate::storage::{NodeId, ScanResult, Stats};
use crossbeam_channel::{Receiver, Sender, bounded, never};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use std::collections::BTreeSet;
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

// The blocked counts header must fit the smallest terminal on one line:
// its width less the padding cell on each side.
const COUNTS_WIDTH: usize = super::views::MIN_WIDTH as usize - 2;

fn reason(err: engine::Error) -> String {
    use engine::Error::*;
    match err {
        Empty => "Select at least one entry",
        Stale => "The scan or selection changed. Review again",
        Incomplete => "Incomplete scan or identity evidence. Rescan before retrying",
        UnverifiedEpoch => "Creation time missing or epoch unverified",
        Changed => "The entry, parent or spelling changed. Rescan before retrying",
        Overlap => "Two marks reach one location by different paths. Unmark one and review again",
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
    "Could not verify the entry or its parent. Rescan before retrying.".into()
}

// Store node references, not expanded paths for an entire failed subtree.
// Format only visible summaries and details, even after refresh.
#[derive(Debug, Clone)]
struct SummaryRow {
    group: usize,
    first: Option<usize>,
    count: usize,
}

#[derive(Debug, Clone)]
pub(super) struct Diagnostics {
    scan: Arc<ScanResult>,
    groups: Vec<engine::BlockedGroup>,
    summaries: Vec<SummaryRow>,
    details: Vec<(usize, usize)>,
    skipped: bool,
}

impl Diagnostics {
    fn new(scan: Arc<ScanResult>, groups: Vec<engine::BlockedGroup>) -> Self {
        let mut summaries = Vec::new();
        let mut details = Vec::new();
        for (i, g) in groups.iter().enumerate() {
            summaries.push(SummaryRow {
                group: i,
                first: None,
                count: 0,
            });
            // Never merge two causes just because both are Incomplete.
            // First occurrence in raw path order determines the example.
            let mut by_reason = std::collections::HashMap::new();
            let mut rows = Vec::with_capacity(g.findings.len());
            for (j, f) in g.findings.iter().enumerate() {
                let key = (Self::explanation(&scan, f), f.source);
                let row = *by_reason.entry(key).or_insert_with(|| {
                    summaries.push(SummaryRow {
                        group: i,
                        first: Some(j),
                        count: 0,
                    });
                    summaries.len() - 1
                });
                summaries[row].count += 1;
                rows.push(row);
            }
            for (j, row) in rows.into_iter().enumerate() {
                if summaries[row].count > 1 {
                    details.push((i, j));
                }
            }
        }
        Self {
            scan,
            groups,
            summaries,
            details,
            skipped: false,
        }
    }

    fn skipped(mut self) -> Self {
        self.skipped = true;
        self
    }

    fn explanation(scan: &ScanResult, f: &engine::Finding) -> String {
        let mut value = match f.source {
            engine::CheckSource::Enclosing(None) => {
                "Enclosing directory outside scan · identity unavailable".into()
            }
            engine::CheckSource::Enclosing(Some(_)) if f.error != engine::Error::Incomplete => {
                format!("Enclosing directory · {}", reason(f.error))
            }
            engine::CheckSource::Enclosing(Some(_)) => {
                "Enclosing directory identity unavailable".into()
            }
            engine::CheckSource::Entry => blocked_reason(scan, f.error, Some(f.node)),
        };
        if f.unchecked_contents {
            value.push_str(" · Contents not fully checked.");
        }
        value
    }

    fn summary(&self, i: usize) -> Option<String> {
        let row = self.summaries.get(i)?;
        let g = &self.groups[row.group];
        let Some(j) = row.first else {
            return Some(format!(
                "{} · {}",
                match (self.skipped, self.scan.node(g.root).is_dir()) {
                    (true, true) => "Skipped folder",
                    (true, false) => "Skipped entry",
                    (false, true) => "Selected folder",
                    (false, false) => "Blocked entry",
                },
                path(&self.scan, g.root)
            ));
        };
        let f = &g.findings[j];
        let reason = Self::explanation(&self.scan, f);
        let id = match f.source {
            engine::CheckSource::Enclosing(Some(parent)) => parent,
            _ => f.node,
        };
        Some(if row.count > 1 {
            format!(
                "  {} × {reason} · example {} · see Details",
                row.count,
                path(&self.scan, id)
            )
        } else if id == g.root {
            format!("  {reason}")
        } else {
            format!("  Blocked entry · {} · {reason}", path(&self.scan, id))
        })
    }

    fn details_len(&self) -> usize {
        self.details.len() + usize::from(!self.details.is_empty())
    }

    fn detail(&self, i: usize) -> Option<String> {
        if i == 0 && !self.details.is_empty() {
            return Some("Details · all entries with repeated reasons".into());
        }
        let &(group, index) = self.details.get(i.checked_sub(1)?)?;
        let f = &self.groups[group].findings[index];
        Some(format!(
            "  {} · {}",
            path(&self.scan, f.node),
            Self::explanation(&self.scan, f)
        ))
    }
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
    skipped: Option<Arc<Diagnostics>>,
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
        let cancelled = r
            .stopped
            .is_some_and(|(_, f)| f.error == engine::Error::Cancelled);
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
        } else if r.attempts.is_empty()
            && !r
                .stopped
                .is_some_and(|(_, f)| f.error == engine::Error::Internal)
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
        if let Some((id, failure)) = r.stopped {
            detail = match failure.error {
                engine::Error::UnverifiedEpoch => {
                    "Could not verify the reported epoch creation time again. Rescan before retrying".into()
                }
                error => reason(error),
            };
            match failure.source {
                engine::CheckSource::Enclosing(Some(p)) => {
                    detail.push_str(&format!(
                        " · Directory check · {}",
                        path(r.request.scan(), p)
                    ));
                }
                engine::CheckSource::Enclosing(None) => {
                    detail.push_str(" · Enclosing directory outside scan")
                }
                engine::CheckSource::Entry => {}
            }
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
            skipped: None,
            outcome,
            counts,
            detail,
            report: Some(r),
        }
    }
    fn lost() -> Self {
        Self {
            skipped: None,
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
            skipped: None,
            outcome: Outcome::Unknown,
            counts: "No report before exit".into(),
            detail: "A dispatched native call may still complete. Deletion may have occurred. \
                     Cancellation was requested. Rescan to inspect."
                .into(),
            report: None,
        }
    }
    fn with_skipped(mut self, skipped: Option<Arc<Diagnostics>>) -> Self {
        if let Some(list) = &skipped {
            self.counts
                .push_str(&format!(" · {} skipped", list.groups.len()));
        }
        self.skipped = skipped;
        self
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
        self.report
            .as_ref()
            .map_or(0, |r| 1 + r.request.order().len())
            + self
                .skipped
                .as_ref()
                .map_or(0, |s| 1 + s.summaries.len() + s.details_len())
    }
    pub(super) fn entry(&self, mut i: usize) -> Option<String> {
        // Keep skipped summaries above even a very long operation list.
        // The complete list of repeated paths follows the receipt.
        if let Some(list) = &self.skipped {
            if i == 0 {
                return Some(format!(
                    "Skipped groups · {} · outside this request",
                    list.groups.len()
                ));
            }
            i -= 1;
            if i < list.summaries.len() {
                return list.summary(i);
            }
            i -= list.summaries.len();
        }
        let Some(r) = &self.report else {
            return self.skipped.as_ref()?.detail(i);
        };
        if i == 0 {
            return Some("Operation order".into());
        }
        i -= 1;
        let operations = r.request.order();
        if i >= operations.len() {
            return self.skipped.as_ref()?.detail(i - operations.len());
        }
        let id = operations[i];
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
    pub blocked_counts: String,
    blocked_groups: Option<Diagnostics>,
    remaining: Option<BTreeSet<NodeId>>,
    skipped: Option<Arc<Diagnostics>>,
    original: Option<BTreeSet<NodeId>>,
    pub progress: String,
    pub counts: String,
    pub current: String,
    pub cancelling: bool,
    pub delete: bool,
    pub scroll: usize,
    preview_anchor: Option<usize>,
    // Only navigation changes the anchor. Reflow can temporarily move
    // report_top above it to fill the last page.
    report_anchor: rows::Position,
    pub report_top: rows::Position,
    pub lines: Vec<String>,
    pub refreshing: bool,
    pub revision: u64,
    binding: Option<Arc<engine::Selection>>,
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
        if self.sweep.page == Page::Blocked
            && matches!(msg, super::Msg::Key(k) if k.code == KeyCode::Char('s'))
        {
            return self.sweep.drawn && self.sweep.visible_since.is_some_and(|t| at >= t);
        }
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
        let s = &mut self.sweep;
        if s.paged() {
            s.scroll = 0;
            s.lines = super::views::sweep_lines(s, self.size);
            s.reflow_report(self.size);
        } else if s.page == Page::Confirm {
            // Wrapping preserves the escaped bytes. Only measure the old
            // prefix on resize, never when moving by one line.
            let anchor = *s
                .preview_anchor
                .get_or_insert_with(|| s.lines.iter().take(s.scroll).map(String::len).sum());
            let height = super::views::manual_height(self.size, &s.page);
            if height == 0 {
                return;
            }
            s.lines = super::views::sweep_lines(s, self.size);
            let mut bytes = 0;
            let row = s
                .lines
                .iter()
                .take_while(|line| {
                    bytes += line.len();
                    bytes <= anchor
                })
                .count();
            s.scroll = row.min(s.lines.len().saturating_sub(height));
        } else {
            s.scroll = 0;
            s.lines = super::views::sweep_lines(s, self.size);
        }
    }
    fn sweep_matches(&self) -> bool {
        self.result().is_some_and(|r| {
            self.sweep
                .binding
                .as_ref()
                .is_some_and(|b| b.matches(r, self.sweep.revision, &self.selection.set))
        })
    }

    pub(super) fn discard_preview(&mut self) {
        if !matches!(
            self.sweep.page,
            Page::Confirm | Page::Preparing | Page::Blocked
        ) {
            return;
        }
        let restore = self.sweep_matches();
        let s = &mut self.sweep;
        s.page = Page::Closed;
        s.binding = None;
        s.preview = None;
        s.blocked.clear();
        s.blocked_groups = None;
        s.remaining = None;
        s.skipped = None;
        s.lines.clear();
        s.action = Some(Action::Discard);
        if let Some(original) = s.original.take().filter(|_| restore) {
            self.selection.set = original;
            self.selection_changed();
        }
    }

    fn block_sweep(
        &mut self,
        message: String,
        groups: Option<(Diagnostics, BTreeSet<NodeId>, usize)>,
    ) {
        let s = &mut self.sweep;
        s.page = Page::Blocked;
        s.scroll = 0;
        s.preview_anchor = None;
        s.preview = None;
        s.remaining = None;
        s.blocked_groups = None;
        let marks = self.selection.set.len();
        s.blocked_counts = format!("{marks} selected · Entire request blocked");
        s.blocked = vec![message];
        if let Some((details, remaining, left)) = groups {
            let count = details.groups.len();
            let roots = count + left;
            s.blocked.clear();
            let counts = format!("{count} blocked · {left} remaining");
            let summary = format!("{marks} selected · {counts}");
            if marks == roots && summary.chars().count() <= COUNTS_WIDTH {
                s.blocked_counts = summary;
            } else {
                s.blocked_counts = format!("{marks} marks · {roots} top-level items");
                s.blocked.push(counts);
            }
            if left > 0 && !remaining.is_empty() {
                s.blocked
                    .push("Review skips whole blocked folders and all marks inside them.".into());
                s.remaining = Some(remaining);
            } else {
                s.blocked
                    .push("All items blocked. Nothing to review.".into());
            }
            s.blocked_groups = Some(details);
        } else {
            s.blocked
                .push("Cannot isolate a remaining selection.".into());
        }
        s.report_anchor = Default::default();
        s.report_top = Default::default();
        self.sweep_resize();
    }

    fn review_remaining(&mut self) {
        if !self.sweep.drawn || self.sweep.remaining.is_none() {
            return;
        }
        if !self.sweep_matches() || self.scanner_lost || self.phase != Phase::Browsing {
            self.block_sweep(reason(engine::Error::Stale), None);
            return;
        }
        let s = &mut self.sweep;
        let (Some(ids), Some(mut blocked)) = (s.remaining.take(), s.blocked_groups.take()) else {
            return;
        };
        let original = s
            .original
            .take()
            .unwrap_or_else(|| self.selection.set.clone());
        if let Some(old) = s.skipped.take() {
            let old = Arc::unwrap_or_clone(old);
            blocked.groups.extend(old.groups);
            blocked
                .groups
                .sort_by_cached_key(|g| locate::path_of(&blocked.scan, g.root));
            blocked = Diagnostics::new(blocked.scan, blocked.groups);
        }
        let skipped = blocked.skipped();
        self.selection.set = ids;
        self.selection_changed();
        self.sweep.original = Some(original);
        self.sweep.skipped = Some(Arc::new(skipped));
        self.begin_sweep();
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
            Some("Select entries before starting Sweep")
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
        s.binding = Some(Arc::new(engine::Selection::capture(
            &scan,
            s.revision,
            &self.selection.set,
        )));
        s.report_anchor = Default::default();
        s.report_top = Default::default();
        s.page = Page::Preparing;
        s.cancelling = false;
        s.drawn = false;
        s.delete = false;
        s.scroll = 0;
        s.preview_anchor = None;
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
                } else if press && k.code == Char('s') {
                    self.review_remaining();
                } else if press && matches!(k.code, Char('4' | 'r')) {
                    let focus = self
                        .sweep
                        .blocked_groups
                        .as_ref()
                        .or(self.sweep.skipped.as_deref())
                        .and_then(|d| d.groups.first())
                        .map(|g| g.root)
                        .filter(|_| self.sweep_matches());
                    self.discard_preview();
                    if k.code == Char('4')
                        && let Some(root) = focus
                        && let Some(i) = self.selection.rows.iter().position(|&id| id == root)
                    {
                        self.selection.cursor.index = i;
                    }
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
                            s.progress = "Checking account and home".into();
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
        if s.paged() {
            s.scroll_report(self.size, k);
        } else {
            let h = super::views::manual_height(self.size, &s.page);
            if h > 0
                && let Some(i) =
                    super::app::scroll_key(k, s.scroll, h, s.lines.len().saturating_sub(h))
            {
                s.scroll = i;
                s.preview_anchor = None;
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
        self.sweep.original = None;
        self.sweep.skipped = None;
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
    pub(crate) fn sweep_blocked(&self) -> bool {
        self.sweep.page == Page::Blocked
    }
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
        self.sweep.page == Page::Running && self.sweep.progress == "Verifying and deleting"
    }
}
