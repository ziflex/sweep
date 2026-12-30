//! Manual Sweep. This is the only bridge from the explorer to the executor.
//! The app holds display data. Only the runtime owns a prepared request.
use super::{
    App, Runtime, TuiSlot, View,
    app::{Confirm, Mode, Phase},
    locate, text,
};
use crate::classify::Analysis;
use crate::execute as engine;
use crate::platform::SpecialEvidence;
use crate::scanner::CancelToken;
use crate::storage::{NodeId, ScanResult, Stats};
use crossbeam_channel::{Receiver, Sender, bounded, never};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The request no longer matches the installed scan or selection.
const STALE: &str = "The scan or selection changed. Review again";
pub(super) const SOCKET_NOTICE: &str = "Local programs may use Unix sockets to communicate. Sweep keeps sockets and their parent folders.";

mod projection;
pub use projection::Projection;
mod rows;
mod worker;
pub(super) use worker::{Controller, Retained, SHUTDOWN_WAIT};
use worker::{Reply, Snapshot};
#[cfg(test)]
mod tests;

/// Created only by the private confirmation transition. Never part of a
/// cloneable event, display object or public effect.
#[derive(Debug)]
pub(crate) struct Affirmed(());

/// What the controller must do next. The transition that asks for it
/// captures everything the job reads, so the controller reads no state.
#[derive(Debug)]
enum Action {
    Prepare(Box<Review>),
    Discard,
    Cancel,
    Commit(Affirmed, Box<Dispatch>),
}

/// The inputs of one review of the marked entries.
#[derive(Debug)]
struct Review {
    scan: Arc<ScanResult>,
    // The same allocation as the binding: a reply is matched by pointer.
    selection: Arc<engine::Selection>,
    analysis: Option<Arc<Analysis>>,
    width: u16,
    show_contents: bool,
}

/// What a confirmed dispatch consumes: the prepared request, the marks as
/// they are now and the diagnostics of what an earlier review left out.
#[derive(Debug)]
struct Dispatch {
    request: engine::Request,
    selection: engine::Selection,
    skipped: Option<Arc<Diagnostics>>,
}

/// One event for the Sweep part of the state, from the worker, its
/// controller or the frame loop. Only the explorer's runtime can build one.
#[derive(Debug)]
pub struct Event(pub(in crate::tui) Signal);

impl Event {
    /// Whether this reports a drawn frame rather than input or work.
    pub(super) fn frame(&self) -> bool {
        matches!(self.0, Signal::Drawn(_))
    }
}

#[derive(Debug)]
pub(in crate::tui) enum Signal {
    /// The session can remove, under this adapter's protection policy.
    Bound(engine::Protection),
    /// A frame of this size reached the terminal.
    Drawn((u16, u16)),
    Progress(Snapshot),
    /// The job's completion, or `None` when its worker was lost. Boxed:
    /// a completion is far larger than any other message.
    Reply(Option<Box<Reply>>),
    /// The controller could not carry out the requested action.
    Refused(String),
    /// The controller carried out an action while a request is running.
    Dispatched,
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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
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
    pub pipes: usize,
    pub stats: Stats,
    pub includes_temp: bool,
    pub warnings: Vec<String>,
    /// False when classification was unavailable. The warnings then hold
    /// that notice, not labels.
    pub classified: bool,
    // Show the exact operations inside folders on reduced and subsequent
    // reviews, and for any selection with pipes. Format visible paths only.
    contents: Option<Contents>,
}

#[derive(Debug)]
struct Contents {
    scan: Arc<ScanResult>,
    order: Vec<NodeId>,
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
    show_contents: bool,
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
        } else if node.special() == SpecialEvidence::Fifo {
            "named pipe"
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

    // Count names in this exact postorder, independent of classification
    // and of overlapping explicit marks. Reduced reviews have a new order.
    let mut pipes = 0;

    for &id in req.order() {
        engine::check(stop)?;

        if scan.node(id).special() == SpecialEvidence::Fifo {
            pipes += 1;
        }

        if let Some(index) = index
            && let Some(d) = index.find(id.0)
        {
            for l in index.direct_labels(d) {
                if let Some(rule) = l.rule_id() {
                    labels
                        .entry((rule.rule().label, l.confidence.as_str(), "direct"))
                        .or_insert(id);
                }
            }
        }
    }

    if index.is_some() {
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
        pipes,
        stats,
        warnings,
        includes_temp: req.darwin_temp.is_some(),
        classified: index.is_some(),
        contents: ((show_contents || pipes > 0) && req.order().len() > req.roots().len()).then(
            || Contents {
                scan: scan.clone(),
                order: req.order().to_vec(),
            },
        ),
    })
}

// The blocked counts header must fit the smallest terminal on one line:
// its width less the padding cell on each side.
const COUNTS_WIDTH: usize = super::views::MIN_WIDTH as usize - 2;

/// Explain a refusal using the filesystem rules of the active adapter.
fn reason(err: engine::Error, protection: engine::Protection) -> String {
    use engine::Error::*;
    match err {
        Empty => "Select at least one entry",
        Stale => STALE,
        Incomplete => "Incomplete scan or identity evidence. Rescan before retrying",
        UnverifiedEpoch => "Creation time missing or epoch unverified",
        Changed => "The entry, parent or spelling changed. Rescan before retrying",
        VerifiedDirectoryChange => "Folder timestamps changed. Review the refreshed scan",
        Overlap => "Two marks reach one location by different paths. Unmark one and review again",
        Unexpected => "Directory contents changed. Rescan before retrying",
        Protected => "Protected location, home directory or account restriction",
        UnverifiedTemp => "Protected location. Only items inside your verified macOS temporary folder qualify here",
        #[cfg(any(target_os = "linux", test))]
        ProtectedAlias => "This entry also appears in a protected location",
        #[cfg(any(target_os = "linux", test))]
        MountMapping => "Cannot verify all backing paths for this mount",
        #[cfg(any(target_os = "linux", test))]
        MountChanged => "The mount changed. Rescan before retrying",
        #[cfg(target_os = "linux")]
        MountTable => "Cannot read the mount table reliably",
        Boundary => match protection {
            engine::Protection::Darwin => "Requires writable local APFS without mount boundaries",
            engine::Protection::Linux => {
                "Requires writable local ext4 without case folding or mount boundaries"
            }
        },
        ReadOnlyDirectory => "Read-only folder · no write bits at scan time",
        Socket => "Unix socket",
        Unsupported => "Only files, folders, symbolic links and named pipes are supported",
        Cancelled => "Cancellation requested",
        Io(libc::EACCES) => "Permission denied (EACCES)",
        Io(libc::EPERM) => "Operation not permitted (EPERM)",
        Io(errno) => return std::io::Error::from_raw_os_error(errno).to_string(),
        Uncertain => "Could not verify the effect of the native call",
        Internal => "Internal worker error",
    }
    .into()
}

/// Explain the failed check using only evidence from the reviewed scan.
fn blocked_reason(
    scan: &ScanResult,
    err: engine::Error,
    current: Option<NodeId>,
    protection: engine::Protection,
) -> String {
    use crate::{platform::ErrClass, storage::State};
    if err != engine::Error::Incomplete {
        return reason(err, protection);
    }
    if scan.info().interrupted {
        return "The scan was interrupted. Rescan before retrying.".into();
    }
    let Some(id) = current else {
        return reason(err, protection);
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
    item: SummaryItem,
    count: usize,
}

#[derive(Debug, Clone, Copy)]
enum SummaryItem {
    Group,
    Parent(NodeId),
    First(usize),
}

#[derive(Debug, Clone)]
pub(super) struct Diagnostics {
    scan: Arc<ScanResult>,
    groups: Vec<engine::BlockedGroup>,
    protection: engine::Protection,
    summaries: Vec<SummaryRow>,
    details: Vec<(usize, usize)>,
    has_sockets: bool,
    skipped: bool,
}

impl Diagnostics {
    fn new(
        scan: Arc<ScanResult>,
        groups: Vec<engine::BlockedGroup>,
        protection: engine::Protection,
    ) -> Self {
        let mut summaries = Vec::new();
        let mut details = Vec::new();
        let mut has_sockets = false;

        for (i, g) in groups.iter().enumerate() {
            summaries.push(SummaryRow {
                group: i,
                item: SummaryItem::Group,
                count: 0,
            });
            summaries.extend(g.socket_parents.iter().map(|&id| SummaryRow {
                group: i,
                item: SummaryItem::Parent(id),
                count: 0,
            }));
            // Never merge two causes just because both are Incomplete.
            // First occurrence in raw path order determines the example.
            let mut by_reason = std::collections::HashMap::new();
            let mut rows = Vec::with_capacity(g.findings.len());
            for (j, f) in g.findings.iter().enumerate() {
                has_sockets |= f.error == engine::Error::Socket;
                let key = (Self::explanation(&scan, f, protection), f.source);
                let row = *by_reason.entry(key).or_insert_with(|| {
                    summaries.push(SummaryRow {
                        group: i,
                        item: SummaryItem::First(j),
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
            protection,
            summaries,
            details,
            has_sockets,
            skipped: false,
        }
    }

    fn skipped(mut self) -> Self {
        self.skipped = true;
        self
    }

    fn explanation(
        scan: &ScanResult,
        f: &engine::Finding,
        protection: engine::Protection,
    ) -> String {
        let mut value = match f.source {
            engine::CheckSource::Enclosing(None) if f.error == engine::Error::ReadOnlyDirectory => {
                let path = scan.node(f.node).path();
                let parent = path
                    .parent()
                    .map(|p| text::display(p.as_os_str().as_encoded_bytes()))
                    .unwrap_or_default();
                format!("Read-only parent folder · {parent} · no write bits at scan time")
            }
            engine::CheckSource::Enclosing(None) => {
                "Enclosing directory outside scan · identity unavailable".into()
            }
            engine::CheckSource::Enclosing(Some(_)) if f.error != engine::Error::Incomplete => {
                format!("Enclosing directory · {}", reason(f.error, protection))
            }
            engine::CheckSource::Enclosing(Some(_)) => {
                "Enclosing directory identity unavailable".into()
            }
            engine::CheckSource::Entry => blocked_reason(scan, f.error, Some(f.node), protection),
        };
        if f.unchecked_contents {
            value.push_str(" · Contents not fully checked.");
        }
        value
    }

    fn summary(&self, i: usize) -> Option<String> {
        let row = self.summaries.get(i)?;
        let g = &self.groups[row.group];

        let j = match row.item {
            SummaryItem::Group => {
                let label = match (self.skipped, self.scan.node(g.root).is_dir()) {
                    (_, true) if g.split => "Kept parent",
                    (true, true) => "Skipped folder",
                    (true, false) => "Skipped entry",
                    (false, true) => "Selected folder",
                    (false, false) => "Blocked entry",
                };

                return Some(format!("{label} · {}", path(&self.scan, g.root)));
            }
            SummaryItem::Parent(id) => {
                return Some(format!("  Kept parent · {}", path(&self.scan, id)));
            }
            SummaryItem::First(j) => j,
        };
        let f = &g.findings[j];
        let reason = Self::explanation(&self.scan, f, self.protection);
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
        } else if f.error == engine::Error::Socket {
            format!("  Kept · {} · {reason}", path(&self.scan, id))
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
            Self::explanation(&self.scan, f, self.protection)
        ))
    }
}

/// Outcome of one dispatched Sweep. `label` is its only wording: the
/// report and the exit summary both use it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Outcome {
    Completed,
    Skipped,
    Partial,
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
            Self::Skipped => "No entries removed",
            Self::Partial => "Partially completed",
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
        let c = r.counts();
        let cancelled = r
            .stopped
            .is_some_and(|(_, f)| f.error == engine::Error::Cancelled);

        let outcome = if c.uncertain != 0 {
            if r.partial() {
                Outcome::PartiallyUncertain
            } else {
                Outcome::Uncertain
            }
        } else if r.stopped.is_none() {
            match (c.failed, c.skipped, c.removed) {
                (0, 0, _) => Outcome::Completed,
                (0, _, 0) => Outcome::Skipped,
                (_, _, 0) => Outcome::Failed,
                _ => Outcome::Partial,
            }
        } else if r.partial() {
            if cancelled {
                Outcome::PartiallyCancelled
            } else {
                Outcome::PartiallyStopped
            }
        } else if cancelled {
            Outcome::Cancelled
        } else if c.failed == 0
            && !r
                .stopped
                .is_some_and(|(_, f)| f.error == engine::Error::Internal)
        {
            Outcome::Rejected
        } else {
            Outcome::Failed
        };

        let mut counts = format!(
            "{} confirmed removed · {} failed call{}",
            c.removed,
            c.failed,
            if c.failed == 1 { "" } else { "s" }
        );

        if c.skipped + c.kept != 0 {
            counts.push_str(&format!(" · {} skipped · {} kept", c.skipped, c.kept));
        }

        counts.push_str(&format!(
            " · {} uncertain · {} unattempted",
            c.uncertain, c.unattempted
        ));
        let detail = Self::details(&r);
        Self {
            skipped: None,
            outcome,
            counts,
            detail,
            report: Some(r),
        }
    }

    fn details(r: &engine::Report) -> String {
        let mut detail = String::new();
        if let Some((id, failure)) = r.stopped {
            detail = match failure.error {
                engine::Error::UnverifiedEpoch => {
                    "Could not verify the reported epoch creation time again. Rescan before retrying".into()
                }
                error => reason(error, r.request.protection()),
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

        // At most two denial reasons. Keep only counts and one example
        // of each here. The paged operation list has the full evidence.
        let mut denials = std::collections::BTreeMap::new();

        let mut changes = 0;
        let mut example = None;
        let mut last = None;
        let counts = r.counts();

        if counts.failed != 0 || counts.uncertain != 0 || counts.skipped != 0 {
            for (id, result) in r.entries() {
                match result {
                    // Each skipped subtree occupies consecutive slots, even
                    // when cancellation leaves its last slot unattempted.
                    engine::Outcome::SkippedChange { folder } if last != Some(folder) => {
                        changes += 1;
                        example.get_or_insert(folder);
                        last = Some(folder);
                    }
                    engine::Outcome::Attempted(a) if result.status() == engine::Status::Denied => {
                        if let Err(errno) = a.call {
                            denials.entry(errno).or_insert((0usize, id)).0 += 1;
                        }
                    }
                    engine::Outcome::Attempted(a) if result.status() != engine::Status::Removed => {
                        let call = if a.call.is_ok() {
                            "succeeded"
                        } else {
                            "failed"
                        };

                        detail.push_str(&format!(
                            " · call {call}, subsequent observation {:?}",
                            a.observed
                        ));

                        if let Some(error) = a.uncertainty
                            && r.stopped.is_none_or(|(_, stop)| stop.error != error)
                        {
                            detail
                                .push_str(&format!(" · {}", reason(error, r.request.protection())));
                        }

                        if a.call.is_ok() {
                            detail.push_str(" · deletion may have occurred");
                        } else if result.status() == engine::Status::FailedUncertain {
                            detail.push_str(" · effect unknown");
                        }
                    }
                    engine::Outcome::Interrupted => {
                        detail.push_str(" · native result unknown, deletion may have occurred");
                    }
                    _ => {}
                }
            }
        }

        if let Some(folder) = example {
            if !detail.is_empty() {
                detail.push_str(" · ");
            }

            let name = path(r.request.scan(), folder);

            if changes == 1 {
                detail.push_str(&format!("Changed folder skipped · {name}"));
            } else {
                detail.push_str(&format!(
                    "{changes} changed folders skipped · example {name}"
                ));
            }
        }

        for (errno, (count, id)) in denials {
            if !detail.is_empty() {
                detail.push_str(" · ");
            }

            let why = reason(engine::Error::Io(errno), r.request.protection());
            let example = path(r.request.scan(), id);
            if count == 1 {
                detail.push_str(&format!("{why} · {example} · original entry remains"));
            } else {
                detail.push_str(&format!(
                    "{count} × {why} · example {example} · original entries remain"
                ));
            }
        }

        detail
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
                .push_str(&format!(" · {} excluded at review", list.groups.len()));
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
        let outcome = r.outcome(i);
        let state = projection::label(outcome.status());
        let scan = r.request.scan();
        let mut line = format!("{state}  {}", path(scan, id));

        match outcome {
            engine::Outcome::Attempted(engine::Attempt {
                call: Err(errno), ..
            }) => {
                line.push_str(&format!(
                    " · {}",
                    reason(engine::Error::Io(errno), r.request.protection())
                ));
            }
            engine::Outcome::Skipped { denied } => {
                line.push_str(&format!(" · same branch as {}", path(scan, denied)));
            }
            engine::Outcome::SkippedChange { folder } => {
                if id == folder {
                    line.push_str(" · folder timestamps changed");
                } else {
                    line.push_str(&format!(" · inside changed folder {}", path(scan, folder)));
                }
            }
            engine::Outcome::Kept { survivor } => {
                line.push_str(&format!(" · contains {}", path(scan, survivor)));
            }
            _ => {}
        }

        Some(line)
    }
}

#[derive(Debug, Default)]
pub(super) struct Sweep {
    pub page: Page,
    /// The native policy bound to this session, if it can remove at all.
    pub native: Option<engine::Protection>,
    pub preview: Option<Arc<Preview>>,
    pub record: Option<Arc<Record>>,
    pub blocked: Vec<String>,
    pub blocked_counts: String,
    blocked_groups: Option<Diagnostics>,
    remaining: Option<BTreeSet<NodeId>>,
    skipped: Option<Arc<Diagnostics>>,
    // The marks and split folders before the reduction.
    original: Option<(BTreeSet<NodeId>, BTreeSet<NodeId>)>,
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
    pub replay: bool,
    // A retry never brings back estimates suspended by a stop or failure.
    estimates: bool,
    // A provisional fallback lasts until a new scan or an explicit change.
    pub resume_measure: Option<super::state::Measure>,
    pub revision: u64,
    binding: Option<Arc<engine::Selection>>,
    // The request reviewed for the binding. Only a confirmation takes it.
    prepared: Option<engine::Request>,
    drawn: bool,
    visible_since: Option<Instant>,
    action: Option<Action>,
}

impl Sweep {
    pub(super) fn available(&self) -> bool {
        self.native.is_some()
    }
}

/// `W` in a session without a native binding: a non-native provider, a
/// build without an adapter (macOS on Intel) or no terminal.
fn unavailable(platform: crate::platform::Platform) -> &'static str {
    match platform {
        crate::platform::Platform::Darwin => {
            "Sweep unavailable · requires the native Apple silicon explorer and writable local APFS"
        }
        crate::platform::Platform::Linux => {
            "Sweep unavailable · requires the native Linux explorer and writable local ext4"
        }
    }
}

impl App {
    pub(super) fn provisional(&self) -> bool {
        self.data.as_ref().is_some_and(|d| d.projection.active())
    }

    pub(super) fn refreshing(&self) -> bool {
        self.provisional() && self.phase.scanning()
    }

    pub(super) fn sweep_eligible(&self) -> bool {
        self.sweep.available()
            && !self.scanner_lost
            && self.phase == Phase::Browsing
            && self
                .data
                .as_ref()
                .is_some_and(|d| !d.projection.active() && !d.result.info().interrupted)
    }

    pub(super) fn report_state(&self) -> ReportState {
        if !self.provisional() {
            ReportState::Ready
        } else if self.scanner_lost {
            ReportState::ScannerStopped
        } else if self.phase == Phase::Cancelling {
            ReportState::Stopping
        } else if self.phase.scanning() {
            ReportState::Refreshing
        } else {
            ReportState::Retry
        }
    }

    pub(super) fn sizes_visible(&self) -> bool {
        !self.provisional() || self.sweep.estimates
    }

    pub(super) fn refresh_guidance(&self) -> &'static str {
        match self.report_state() {
            ReportState::ScannerStopped => "Selection kept. Restart Sweep to scan again.",
            ReportState::Retry => "Selection kept. Press r to retry refresh.",
            ReportState::Stopping => "Selection kept. Retry after refresh stops.",
            _ => "Selection kept. You can sweep when refresh finishes.",
        }
    }

    pub(super) fn invalidate_browsing_frame(&mut self) {
        // A new scan or a newly actionable row needs its own frame.
        self.sweep.drawn = false;
        self.sweep.visible_since = None;
    }

    pub(super) fn sweep_drawn(&mut self, size: (u16, u16), at: Instant) {
        let s = &mut self.sweep;
        let usable = size == self.size
            && size.0 >= super::views::MIN_WIDTH
            && size.1 >= super::views::MIN_HEIGHT;

        if size == self.size {
            self.scope_frame.drawn(at, usable);
        }

        if !usable {
            s.visible_since = None;
            s.delete = false;
        } else if !s.drawn {
            s.visible_since = Some(at);
        }
        s.drawn = usable;
    }
    // The runtime drains a batch of queued keys after each state change. A
    // key stamped before the current frame reached the terminal must not act
    // on what that frame shows.
    pub(super) fn accept_sweep_input(&self, at: Instant, msg: &super::Msg) -> bool {
        if !self.scope_frame.accepts(at, msg) {
            return false;
        }

        let super::Msg::Key(k) = msg else { return true };
        let current = self.sweep.drawn && self.sweep.visible_since.is_some_and(|t| at >= t);
        let usable =
            self.size.0 >= super::views::MIN_WIDTH && self.size.1 >= super::views::MIN_HEIGHT;

        // A queued Enter cannot accept a list of locations that has not
        // reached the terminal, including a revision after discovery.
        if let Mode::Scope(chooser) = &self.mode
            && matches!(chooser.page, super::scope::Page::Preview { .. })
            && k.code == KeyCode::Enter
        {
            return current;
        }

        // Ctrl+C stops a running refresh in every mode. Always leave the
        // second interrupt and the way out of an undersized terminal usable.
        if usable
            && k.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(k.code, KeyCode::Char('c' | 'C'))
            && self.report_state() == ReportState::Refreshing
        {
            return current;
        }
        // A buffered stop must not cancel the next scan. Navigation,
        // retry, and actions re-enabled by a fresh result also need a frame.
        let guarded = match self.sweep.page {
            Page::Blocked => k.code == KeyCode::Char('s'),
            Page::Report => {
                matches!(
                    k.code,
                    KeyCode::Char('1' | 'r' | 'x') | KeyCode::Enter | KeyCode::Esc
                ) || (k.code == KeyCode::Char('q') && usable)
            }
            Page::Closed if self.sweep.record.is_some() => match self.mode {
                Mode::Normal | Mode::Details | Mode::Diagnostics => match k.code {
                    KeyCode::Char(' ' | '-' | 'U') => true,
                    KeyCode::Char('x') => self.report_state() == ReportState::Refreshing,
                    KeyCode::Char('r') => {
                        matches!(self.report_state(), ReportState::Retry | ReportState::Ready)
                    }
                    KeyCode::Char('O' | 'W' | 'R' | '7' | 'p')
                    | KeyCode::Tab
                    | KeyCode::BackTab => self.report_state() == ReportState::Ready,
                    _ => false,
                },
                Mode::Confirm(Confirm::ClearSelection) => {
                    matches!(k.code, KeyCode::Char('y' | 'Y') | KeyCode::Enter)
                }
                _ => false,
            },
            _ => false,
        };
        if guarded {
            return current;
        }
        // A key queued before the prompt or changed focus reached the
        // terminal must not select or activate the destructive button. Keys
        // that can move focus away from it always pass: `sweep_key` turns an
        // early one into a reset to Cancel instead of dropping it.
        if self.sweep.page == Page::Confirm {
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
            let height = super::views::manual_height(self.size, s);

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

    /// The current marks, with the folders any reduced review split.
    fn capture_selection(&self, scan: &ScanResult) -> engine::Selection {
        let marks = &self.selection;
        engine::Selection::reduced(scan, self.sweep.revision, &marks.set, &marks.split_roots)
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
        s.prepared = None;
        s.preview = None;
        s.blocked.clear();
        s.blocked_groups = None;
        s.remaining = None;
        s.skipped = None;
        s.lines.clear();
        s.action = Some(Action::Discard);
        if let Some((set, split_roots)) = s.original.take().filter(|_| restore) {
            self.selection.set = set;
            self.selection.split_roots = split_roots;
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
        s.prepared = None;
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
            let split = details.groups.iter().any(|g| g.split);

            // Long parent paths can fill the first page on a narrow screen.
            if details.has_sockets {
                s.blocked.push(SOCKET_NOTICE.into());
            }

            if split {
                s.blocked_counts = format!("{marks} selected · {left} to review");
            } else if marks == roots && summary.chars().count() <= COUNTS_WIDTH {
                s.blocked_counts = summary;
            } else {
                s.blocked_counts = format!("{marks} marks · {roots} top-level items");
                s.blocked.push(counts);
            }

            if split {
                s.blocked.push(
                    "Review includes siblings, even hidden items. Check all proposed removals."
                        .into(),
                );

                if details.groups.iter().any(|g| !g.split) {
                    s.blocked.push(
                        "Other blocked items are skipped whole, with all marks inside them.".into(),
                    );
                }

                s.remaining = Some(remaining);
            } else if left > 0 && !remaining.is_empty() {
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
        if !self.sweep_matches() || !self.sweep_eligible() {
            self.block_sweep(STALE.into(), None);
            return;
        }
        let s = &mut self.sweep;
        let (Some(ids), Some(mut blocked)) = (s.remaining.take(), s.blocked_groups.take()) else {
            return;
        };
        let marks = &mut self.selection;
        let original = s
            .original
            .take()
            .unwrap_or_else(|| (marks.set.clone(), marks.split_roots.clone()));
        marks.set = ids;
        marks
            .split_roots
            .extend(engine::split_roots(&blocked.groups));

        if let Some(old) = s.skipped.take() {
            let old = Arc::unwrap_or_clone(old);
            blocked.groups.extend(old.groups);
            blocked
                .groups
                .sort_by_cached_key(|g| locate::path_of(&blocked.scan, g.root));
            blocked = Diagnostics::new(blocked.scan, blocked.groups, blocked.protection);
        }
        let skipped = blocked.skipped();
        self.selection_changed();
        self.sweep.original = Some(original);
        self.sweep.skipped = Some(Arc::new(skipped));
        self.begin_sweep();
    }
    fn begin_sweep(&mut self) {
        let error = if self.provisional() {
            Some(self.refresh_guidance())
        } else if !self.sweep.available() {
            Some(unavailable(self.platform))
        } else if self.scanner_lost {
            Some("Sweep unavailable · scanner stopped")
        } else if !self.sweep_eligible() {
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
        let selected = Arc::new(self.capture_selection(&scan));
        let review = Review {
            analysis: self.data.as_ref().and_then(|d| d.analysis.ready().cloned()),
            scan,
            selection: selected.clone(),
            width: self.size.0,
            show_contents: self.sweep.skipped.is_some() || self.sweep.record.is_some(),
        };
        let s = &mut self.sweep;
        s.binding = Some(selected);
        s.prepared = None;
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
        s.action = Some(Action::Prepare(Box::new(review)));
    }

    /// The prepared request with the marks as they are now, if it still
    /// binds them. The preparation is consumed either way.
    fn sweep_dispatch(&mut self) -> Option<Box<Dispatch>> {
        let request = self.sweep.prepared.take()?;
        let scan = self.result()?.clone();

        if !self.sweep_binds(&request) {
            return None;
        }

        Some(Box::new(Dispatch {
            selection: self.capture_selection(&scan),
            skipped: self.sweep.skipped.clone(),
            request,
        }))
    }

    /// The single accessor of the pending action. Taking it empties the slot.
    fn take_sweep_action(&mut self) -> Option<Action> {
        self.sweep.action.take()
    }

    /// Whether the state still reviews the marks it bound, on a scan that
    /// can be swept.
    fn sweep_current(&self) -> bool {
        self.data.is_some() && self.sweep_matches() && self.sweep_eligible()
    }

    /// Whether `request` was prepared for the current scan, selection
    /// revision and exact marks.
    fn sweep_binds(&self, request: &engine::Request) -> bool {
        self.sweep_current()
            && self
                .result()
                .is_some_and(|r| request.matches(r, self.sweep.revision, &self.selection.set))
    }

    fn sweep_running(&self) -> bool {
        self.sweep.page == Page::Running
    }

    pub(crate) fn sweep_reported(&self) -> bool {
        self.sweep.page == Page::Report
    }

    pub(crate) fn confirming_sweep(&self) -> bool {
        self.sweep.page == Page::Confirm
    }

    /// Whether `reply` answers the job this state waits for. `None` is a
    /// lost worker, which always ends the wait. A completion of an older
    /// job is dropped whole: it must not consume a newer one.
    fn sweep_awaits(&self, reply: Option<&Reply>) -> bool {
        match reply {
            Some(Reply::Ready(key, ..) | Reply::Blocked(key, ..)) => {
                self.sweep.page == Page::Preparing
                    && self
                        .sweep
                        .binding
                        .as_ref()
                        .is_some_and(|b| Arc::ptr_eq(key, b))
            }
            // Only the request confirmed for this frozen selection can seed
            // its refresh.
            Some(Reply::Finished(record, _)) => {
                self.sweep.page == Page::Running
                    && !record
                        .report
                        .as_ref()
                        .zip(self.result())
                        .is_some_and(|(report, scan)| {
                            !report
                                .request
                                .matches(scan, self.sweep.revision, &self.selection.set)
                        })
            }
            None => true,
        }
    }

    /// Every change the Sweep worker, its controller and the frame loop
    /// can cause. Called by `update` alone, with the time the event arrived.
    pub(super) fn sweep_event(&mut self, Event(signal): Event, at: Instant) {
        match signal {
            Signal::Bound(protection) => self.sweep.native = Some(protection),
            Signal::Drawn(size) => self.sweep_drawn(size, at),
            Signal::Progress(snapshot) => self.sweep_progress(snapshot),
            Signal::Reply(reply) => self.sweep_reply(reply.map(|r| *r)),
            Signal::Refused(message) => self.block_sweep(message, None),
            Signal::Dispatched => {
                if self.sweep.page == Page::Running {
                    self.sweep.original = None;
                    self.sweep.preview = None;
                    self.sweep.lines.clear();
                }
            }
        }
    }

    fn sweep_progress(&mut self, p: Snapshot) {
        if !self.sweep_matches() {
            return;
        }

        let current =
            p.id.zip(self.result())
                .map(|(id, r)| path(r, id))
                .unwrap_or_default();
        let s = &mut self.sweep;
        s.progress = p.phase.into();
        s.counts = p.counts;
        s.current = current;
    }

    fn sweep_reply(&mut self, reply: Option<Reply>) {
        if !self.sweep_awaits(reply.as_ref()) {
            return;
        }

        if self.sweep.page == Page::Running {
            let (record, projection) = match reply {
                Some(Reply::Finished(record, projection)) => (record, projection),
                _ => (
                    Arc::new(Record::lost().with_skipped(self.sweep.skipped.clone())),
                    Projection::default(),
                ),
            };

            // A final native call may have outlasted the last progress
            // message. The refresh clock starts with this outcome, which
            // is the time this event arrived with.
            self.swept(record, projection);
        } else if self.sweep.page == Page::Preparing {
            if self.sweep.cancelling {
                self.discard_preview();
                self.message = Some("Sweep cancelled · no deletion requested".into());
                return;
            }

            if !self.sweep_matches() || !self.sweep_eligible() {
                self.block_sweep(STALE.to_owned(), None);
                return;
            }

            match reply {
                Some(Reply::Ready(_, req, preview, width, lines)) if self.sweep_binds(&req) => {
                    let s = &mut self.sweep;
                    s.prepared = Some(req);
                    s.preview = Some(preview);
                    s.page = Page::Confirm;
                    s.drawn = false;

                    if self.size.0 == width {
                        s.lines = lines;
                        return;
                    }
                }
                Some(Reply::Blocked(_, message, groups)) => {
                    return self.block_sweep(message, groups);
                }
                Some(_) => return self.block_sweep(STALE.to_owned(), None),
                None => return self.block_sweep("Preparation worker failed".into(), None),
            }

            self.sweep_resize();
        }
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
                    || self.switching.is_some()
                    || self.mode != Mode::Normal
                    || self.details_focus
                    || !press
                {
                    return false;
                }
                match k.code {
                    // A just-installed result may not have reached the
                    // terminal yet. Its first W must follow that frame.
                    Char('W')
                        if self.sweep.record.is_some()
                            && self.sweep.visible_since.is_none()
                            && self.sweep_eligible() => {}
                    Char('W') => self.begin_sweep(),
                    Char('V') if self.sweep.record.is_some() => self.open_report(true),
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
                            let dispatch = self.sweep_dispatch();
                            let s = &mut self.sweep;
                            s.page = Page::Running;
                            s.drawn = false;
                            s.progress = "Checking account and home".into();
                            s.counts.clear();
                            s.current.clear();

                            match dispatch {
                                Some(dispatch) => {
                                    s.action = Some(Action::Commit(Affirmed(()), dispatch));
                                }
                                None => self.block_sweep(STALE.to_owned(), None),
                            }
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
                        self.stop_refresh();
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
                } else if state == ReportState::Retry
                    && press
                    && self.sweep.drawn
                    && k.code == Char('r')
                {
                    self.start_refresh();
                } else if press
                    && self.sweep.drawn
                    && self.sweep.visible_since.is_some()
                    && matches!(k.code, Char('1') | Esc | Enter)
                {
                    self.sweep.page = Page::Closed;
                    self.sweep.drawn = false;
                    if k.code == Char('1') || (k.code == Enter && !self.sweep.replay) {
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
            let h = super::views::manual_height(self.size, s);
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
        let Some(d) = &self.data else { return };
        self.sweep.drawn = false;
        self.message = None;
        self.start_scan(d.request.clone(), None);
    }

    pub(super) fn stop_refresh(&mut self) {
        if self.report_state() == ReportState::Refreshing {
            self.effects.push(super::app::Effect::Cancel);
            self.phase = Phase::Cancelling;
            self.sweep.estimates = false;
            self.message = None;
        }
    }

    pub(super) fn refresh_key(&mut self, key: char) {
        match (key, self.report_state()) {
            ('x', _) => self.stop_refresh(),
            ('r', ReportState::Retry) if self.sweep.drawn => self.start_refresh(),
            (_, ReportState::ScannerStopped) => {
                self.message = Some("Scanner stopped. Restart Sweep".into())
            }
            (_, ReportState::Retry) => {
                self.message = Some("Press r to retry the same scope".into())
            }
            _ => self.message = Some("Refresh already in progress".into()),
        }
    }

    fn open_report(&mut self, replay: bool) {
        self.sweep.page = Page::Report;
        self.sweep.replay = replay;
        self.sweep.report_anchor = Default::default();
        self.sweep.report_top = Default::default();
        self.sweep_resize();
    }

    fn swept(&mut self, record: Arc<Record>, projection: Projection) {
        // The controller has consumed the request. Retain only the receipt
        // and the ability to start a *new* review after a fresh scan.
        self.sweep = Sweep {
            native: self.sweep.native,
            revision: self.sweep.revision + 1,
            estimates: record.report.is_some(),
            record: Some(record.clone()),
            ..Sweep::default()
        };
        self.open_report(false);
        if let Some(scan) = self.result() {
            let projection = if projection.active() && projection.belongs_to(scan) {
                projection
            } else {
                Projection::build(scan, &record)
            };
            self.install_projection(projection);
        }
        if self.scanner_lost {
            self.refresh_failed("Scanner stopped. Restart Sweep")
        } else {
            self.start_refresh();
        }
    }

    pub(super) fn refresh_failed(&mut self, msg: &str) {
        self.sweep.estimates = false;
        self.sweep.drawn = false;
        self.message = None;
        self.phase = Phase::Failed(msg.into());
    }
}

#[cfg(all(
    test,
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
))]
impl App {
    pub(crate) fn sweep_blocked(&self) -> bool {
        self.sweep.page == Page::Blocked
    }

    pub(crate) fn sweep_receipt(&self) -> &engine::Report {
        self.sweep.record.as_ref().unwrap().report.as_ref().unwrap()
    }

    pub(crate) fn sweep_refreshed(&self) -> bool {
        self.sweep_reported() && !self.provisional()
    }
    // Only the macOS release timing fixture observes the running page.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub(crate) fn sweep_removing(&self) -> bool {
        self.sweep.page == Page::Running && self.sweep.progress == "Verifying and deleting"
    }
}
