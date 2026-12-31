//! Application state and transitions. After `App::start` requests the first
//! scan, `App::update` is the only place state changes: it takes one message
//! (a key, a scanner event, a query answer, a Sweep event, a tick) and the
//! time, and records the side effects it wants (start or cancel a scan, run
//! a query, quit) for the runtime to carry out. It performs no I/O and reads
//! no clock, so the whole interaction model is testable without a terminal.
//!
//! Two things leave the state. The runtime empties the list of cloneable
//! [`Effect`]s with `take_effects`. It also takes the pending Sweep action
//! from its slot, once. That action is not an effect because it can hold
//! the confirmation token, which must never be copied.

use super::Projection;
use super::driver::{DriverEvent, ProgressEvent, ScanRequest, Scope};
use super::listing::{Listing, ListingKey};
use super::locate;
use super::query::{
    Answer, ClassifySpec, FilesSpec, Output, Query, QueryKind, Rows, SearchSpec,
    SelectionAccounting, SelectionSpec, Spec,
};
use super::reconcile::{self, Dropped};
use super::scope::{Chooser, Proposal, ScopeFrame};
use super::state::{Filter, Measure, Sort, SortKey, TypeFilter};
use super::text;
use super::tree_time;
use crate::classify::{
    Acc, Analysis, Contribution, Group, GroupBy, GroupKey, RegistryContext, Selector,
};
use crate::platform::Volume;
use crate::report::{AgeFilter, RootLabel, parse_size};
use crate::scanner::{self, Progress};
use crate::storage::{NodeId, RootStatus, ScanResult};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use std::collections::{BTreeSet, HashMap};
use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Default threshold of the largest-files view (as `sweep files`).
pub const DEFAULT_FILES_MIN: u64 = 100_000_000;

/// Status note after a rescan dropped selected entries: how many were kept
/// and why the others were not.
fn selection_note(carried: usize, r: &reconcile::Reconciled) -> String {
    use reconcile::Reason;
    let mut parts = vec![format!("{} kept", r.kept.len())];
    for (n, what) in [
        (r.count(Reason::Missing), "path gone"),
        (r.count(Reason::OutsideScope), "outside the new scope"),
        (r.count(Reason::Replaced), "a different object at the path"),
        (r.count(Reason::NotExamined), "not examined by the rescan"),
        (r.count(Reason::Unverifiable), "identity not established"),
        (
            r.count(Reason::CoverageChanged),
            Reason::CoverageChanged.label(),
        ),
        (
            r.count(Reason::SplitUnverified),
            Reason::SplitUnverified.label(),
        ),
    ] {
        if n > 0 {
            parts.push(format!("{n} dropped: {what}"));
        }
    }
    format!(
        "Selection after rescan ({carried} before): {}",
        parts.join(" · ")
    )
}

pub(super) enum Scroll {
    Up(usize),
    Down(usize),
    Home,
    End,
}

pub(super) fn scroll_action(k: &KeyEvent, page: usize) -> Option<Scroll> {
    let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
    let page = page.max(1);
    Some(match k.code {
        KeyCode::Up | KeyCode::Char('k') if !ctrl => Scroll::Up(1),
        KeyCode::Down | KeyCode::Char('j') if !ctrl => Scroll::Down(1),
        KeyCode::PageUp => Scroll::Up(page),
        KeyCode::Char('u') if ctrl => Scroll::Up(page),
        KeyCode::PageDown => Scroll::Down(page),
        KeyCode::Char('d') if ctrl => Scroll::Down(page),
        KeyCode::Home | KeyCode::Char('g') if !ctrl => Scroll::Home,
        KeyCode::End | KeyCode::Char('G') if !ctrl => Scroll::End,
        _ => return None,
    })
}

/// New offset for a scrolling key (line, page, first, last), or None.
pub(super) fn scroll_key(k: &KeyEvent, cur: usize, page: usize, max: usize) -> Option<usize> {
    let to = match scroll_action(k, page)? {
        Scroll::Up(n) => cur.saturating_sub(n),
        Scroll::Down(n) => cur.saturating_add(n),
        Scroll::Home => 0,
        Scroll::End => max,
    };
    Some(to.min(max))
}

/// Shown where a whole-result query would appear once the query thread
/// has stopped.
const QUERIES_LOST: &str = "background queries stopped unexpectedly; restart sweep to search";

/// Exit status when the session ends because of a signal or a forced quit
/// during a scan.
pub const EXIT_INTERRUPTED: i32 = 130;

/// Session settings.
#[derive(Debug, Clone)]
pub struct Config {
    pub request: ScanRequest,
    pub measure: Measure,
    pub sort: Sort,
    /// Initial explorer filter threshold.
    pub min_size: u64,
    pub home: crate::Home,
    pub age: AgeFilter,
    /// Resolved once at interactive startup.
    pub theme: super::Theme,
    /// Selects wording, capacity notes and the actions the platform offers.
    pub platform: crate::platform::Platform,
}

/// Inputs to [`App::update`].
#[derive(Debug)]
pub enum Msg {
    ApplicationLocations(super::driver::Locations),
    Key(KeyEvent),
    Paste(String),
    Resize(u16, u16),
    Tick,
    Driver(DriverEvent),
    Progress(ProgressEvent),
    Answer(Answer),
    Live(super::live::Event),
    /// A Sweep worker, controller or frame event. Not cloneable: a reply
    /// carries the prepared request.
    Sweep(super::sweep::Event),
    /// SIGINT/SIGTERM/SIGHUP delivered to the process.
    Signal,
    /// A required background component stopped (its channel disconnected).
    Lost(Component),
}

/// Background components the explorer depends on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Component {
    /// The scan driver thread: no further scans are possible.
    Driver,
    /// The query thread: no further searches, file lists or selection
    /// accounting.
    Queries,
}

/// Side effects requested by [`App::update`].
#[derive(Debug, Clone)]
pub enum Effect {
    PreviewApplications,
    IncludeCaches(super::driver::Locations),
    /// Start generation `generation` (cancelling and aborting the previous).
    Start {
        generation: u64,
        request: Arc<ScanRequest>,
        confirmed_defaults: Option<Arc<[PathBuf]>>,
    },
    /// Discard the whole generation, including any follow-up lookups.
    Abort,
    /// Cancel the running generation (its partial result still arrives).
    Cancel,
    Inspect(crate::qualify::Request),
    CancelInspection,
    InterruptInspection,
    Query(Query),
    CancelQuery(QueryKind),
    Quit(i32),
}

/// Where the session is in its lifecycle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Phase {
    /// Before the first scan was requested.
    Initializing,
    /// Resolving the default targets (environment, configuration files,
    /// optional probes).
    Discovering,
    /// A scanner phase (resolving roots, traversing, finalizing).
    Scanning(scanner::Phase),
    /// Cancellation requested; waiting for the (prompt) partial result.
    Cancelling,
    /// A result is being explored and no scan is running.
    Browsing,
    /// No result could be produced.
    Failed(String),
}

impl Phase {
    pub fn scanning(&self) -> bool {
        matches!(
            self,
            Phase::Discovering | Phase::Scanning(_) | Phase::Cancelling
        )
    }

    pub fn label(&self) -> &str {
        match self {
            Phase::Initializing => "starting",
            Phase::Discovering => "discovering targets",
            Phase::Scanning(scanner::Phase::Resolving) => "resolving roots",
            Phase::Scanning(scanner::Phase::Traversing) => "scanning",
            Phase::Scanning(scanner::Phase::Finalizing) => "finalizing",
            Phase::Scanning(scanner::Phase::Complete) => "complete",
            Phase::Cancelling => "cancelling",
            Phase::Browsing => "browsing",
            Phase::Failed(_) => "failed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum View {
    Overview,
    Explorer,
    Files,
    Selection,
    Search,
    /// Classified storage: groups, artifact roots, unclassified locations.
    Artifacts,
    Review,
}

impl View {
    pub const ALL: [View; 7] = [
        View::Overview,
        View::Explorer,
        View::Files,
        View::Selection,
        View::Search,
        View::Artifacts,
        View::Review,
    ];

    pub fn title(self) -> &'static str {
        match self {
            View::Overview => "Overview",
            View::Explorer => "Explorer",
            View::Files => "Largest files",
            View::Selection => "Selection",
            View::Search => "Search",
            View::Artifacts => "Artifacts",
            View::Review => "Review",
        }
    }
}

/// Single-line text inputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputKind {
    /// Name filter of the current list (explorer, largest files).
    Local,
    /// Global search query.
    Search,
    /// Largest-files threshold.
    Threshold,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Confirm {
    ClearSelection,
    Rescan(Arc<ScanRequestEq>),
}

/// A scan request compared by scope only (for confirmations).
#[derive(Debug, Clone)]
pub struct ScanRequestEq(pub ScanRequest);

impl PartialEq for ScanRequestEq {
    fn eq(&self, o: &Self) -> bool {
        self.0.scope == o.0.scope
    }
}
impl Eq for ScanRequestEq {}

/// Interaction modes. Text-input modes capture every printable key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Scope(Box<Chooser>),
    Diagnostics,
    Applications,
    Input {
        kind: InputKind,
        error: Option<String>,
    },
    Filter(super::filter::Form),
    Confirm(Confirm),
    Help {
        scroll: usize,
        page: super::views::help::Page,
    },
    /// Details as a modal (narrow terminals). Scrolls like the focused
    /// panel ([`App::details_scroll`]).
    Details,
    /// Entries the last rescan dropped from the selection, with reasons.
    Dropped {
        scroll: usize,
    },
}

/// Cursor and scroll offset of a list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cursor {
    pub index: usize,
    pub offset: usize,
}

impl Cursor {
    pub fn clamp(&mut self, len: usize, height: usize) {
        if len == 0 {
            *self = Cursor::default();
            return;
        }
        self.index = self.index.min(len - 1);
        let h = height.max(1);
        if self.index < self.offset {
            self.offset = self.index;
        } else if self.index >= self.offset + h {
            self.offset = self.index + 1 - h;
        }
        self.offset = self.offset.min(len.saturating_sub(h));
    }

    fn apply(&mut self, mv: Move, len: usize, height: usize) {
        if len == 0 {
            return;
        }
        let page = height.max(1);
        self.index = match mv {
            Move::Up => self.index.saturating_sub(1),
            Move::Down => (self.index + 1).min(len - 1),
            Move::PageUp => self.index.saturating_sub(page),
            Move::PageDown => (self.index + page).min(len - 1),
            Move::First => 0,
            Move::Last => len - 1,
        };
        self.clamp(len, height);
    }

    /// Places the cursor on `index`, keeping it visible.
    pub fn set(&mut self, index: usize, len: usize, height: usize) {
        self.index = index;
        self.clamp(len, height);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Move {
    Up,
    Down,
    PageUp,
    PageDown,
    First,
    Last,
}

/// A requested root as presented by the overview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverviewRow {
    /// Index into `ScanResult::roots` (and the labels).
    pub root: usize,
    pub node: Option<NodeId>,
    pub status: RootStatus,
    /// For covered and duplicate roots: the root whose tree holds the entry.
    pub via: Option<usize>,
}

/// Where the classification of the current result stands. It belongs to
/// one [`Loaded`]: a rescan builds a new `Loaded` and with it a new state,
/// so an analysis of an older result can never be shown for a newer one.
#[derive(Debug, Clone)]
pub enum AnalysisState {
    /// Requested from the query thread (query id), or not requested.
    Pending(Option<u64>),
    Ready(Arc<Analysis>),
    /// The classification could not be produced; the explorer works
    /// without labels and says so.
    Failed(String),
}

impl AnalysisState {
    pub fn ready(&self) -> Option<&Arc<Analysis>> {
        match self {
            AnalysisState::Ready(a) => Some(a),
            _ => None,
        }
    }

    pub fn pending(&self) -> bool {
        matches!(self, AnalysisState::Pending(_))
    }
}

/// The current scan result and everything derived from it once.
#[derive(Debug, Clone)]
pub struct Loaded {
    pub generation: u64,
    pub result: Arc<ScanResult>,
    pub projection: Projection,
    pub labels: Arc<Vec<RootLabel>>,
    pub request: Arc<ScanRequest>,
    pub volumes: Option<Vec<Volume>>,
    pub rows: Vec<OverviewRow>,
    /// Default targets that do not exist on this machine (label ids).
    pub not_present: Vec<String>,
    /// Registered locations resolved for this generation.
    pub locations: Arc<RegistryContext>,
    pub analysis: AnalysisState,
    pub(super) tree: tree_time::State,
}

impl Loaded {
    /// Discovery ran for classification even when the roots were explicit.
    pub fn fallbacks(&self) -> &[crate::targets::TargetGap] {
        self.locations
            .evidence
            .as_ref()
            .map_or(&[], |e| &e.fallbacks)
    }

    pub fn default_targets(&self) -> bool {
        self.request.scope == Scope::Defaults
    }

    pub fn complete(&self) -> bool {
        self.result.complete_with(self.default_targets())
    }

    /// Display name of root `i`: its label, else its path.
    pub fn root_name(&self, i: usize, home: &[u8]) -> String {
        if let Some(l) = self.labels.get(i)
            && !l.name.is_empty()
        {
            return l.name.clone();
        }
        let r = &self.result.roots()[i];
        let p = r.path.as_deref().unwrap_or(&r.requested);
        text::display_path(p.as_os_str().as_bytes(), home)
    }
}

/// Explorer state: the directory shown and per-directory cursor memory.
#[derive(Debug, Clone, Default)]
pub struct Explorer {
    pub dir: Option<NodeId>,
    pub cursor: Cursor,
    pub listing: Option<Listing>,
    /// Restore this child after the summary arrives, without letting it act as a row.
    restore: Option<PendingRow>,
    /// Last highlighted child per directory (ordinary navigation keeps it).
    memory: HashMap<NodeId, NodeId>,
    /// Overview row the explorer was entered from (for `[` / `]`).
    pub root_row: Option<usize>,
}

#[derive(Debug, Clone)]
struct PendingRow {
    id: NodeId,
    /// A jump may clear a filter hiding the target. Later edits take precedence.
    reveal_if: Option<Filter>,
}

/// A list computed by the query worker.
#[derive(Debug, Clone, Default)]
pub struct QueryList {
    pub rows: Option<Rows>,
    /// Id of the query whose answer is awaited.
    pub pending: Option<u64>,
    /// The last query failed (shown instead of rows).
    pub error: Option<String>,
    pub cursor: Cursor,
    /// The next answer will have a new order and possibly new node IDs.
    restore: Option<(Cursor, Option<NodeId>)>,
}

impl QueryList {
    /// A measure change during a Diagnostics visit may have reordered the
    /// visible rows, or the replacement order may still be on the worker.
    pub(super) fn restore_entry(&mut self, id: NodeId) {
        if let Some(rows) = &self.rows
            && rows.rows.get(self.cursor.index) != Some(&id)
            && let Some(index) = rows.rows.iter().position(|&n| n == id)
        {
            self.cursor.index = index;
        }
        if self.pending.is_some() {
            self.restore = Some((self.cursor, Some(id)));
        }
    }

    fn reset_for(&mut self, resolve: impl FnOnce(NodeId) -> Option<NodeId>) {
        let (cursor, row) = self.restore.unwrap_or_else(|| {
            (
                self.cursor,
                self.rows
                    .as_ref()
                    .and_then(|r| r.rows.get(self.cursor.index).copied()),
            )
        });
        *self = Self {
            restore: Some((cursor, row.and_then(resolve))),
            ..Self::default()
        };
    }

    fn install(&mut self, rows: Rows, height: usize) {
        if let Some((cursor, id)) = self.restore.take() {
            self.cursor = cursor;
            if let Some(index) = id.and_then(|id| rows.rows.iter().position(|&n| n == id)) {
                self.cursor.index = index;
            }
        }
        self.cursor.clamp(rows.rows.len(), height);
        self.rows = Some(rows);
        self.error = None;
        self.pending = None;
    }
}

#[derive(Debug, Clone)]
pub struct FilesState {
    pub min_size: u64,
    /// Threshold being edited (`t`), if any.
    pub text_input: Option<String>,
    pub sort: Sort,
    pub text: String,
    pub list: QueryList,
}

#[derive(Debug, Clone, Default)]
pub struct SearchState {
    pub age: AgeFilter,
    /// The raw input (may contain a `>SIZE` token).
    pub input: String,
    pub by_path: bool,
    pub kind: TypeFilter,
    pub sort: Sort,
    pub list: QueryList,
    /// Parsed size token, or the parse error.
    pub min_size: u64,
    pub error: Option<String>,
}

/// What the artifacts view lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ArtMode {
    /// Storage grouped by ecosystem, kind, location rule or confidence.
    #[default]
    Groups,
    /// The artifact roots of one group (or all).
    Roots,
    /// Where storage that no label describes sits.
    Unclassified,
}

/// `a` in the explorer's measure.
pub fn acc_measure(m: Measure, a: &Acc) -> u64 {
    match m {
        Measure::Allocated => a.allocated,
        Measure::Logical => a.logical,
        Measure::Unique => a.unique,
    }
}

/// The group whose providers the artifacts view lists.
pub type Focus = GroupKey;

/// One row of the artifacts view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtRow {
    /// Index into [`ArtifactsState::groups`].
    Group(usize),
    /// The storage no label describes.
    Unclassified,
    /// Index into `Summary::artifacts()`: a provider of the focused
    /// group's storage (its attributed figure is in
    /// [`ArtifactsState::attributed`] at the same position).
    Root(u32),
    /// Index into `Analysis::unclassified`.
    Dir(u32),
}

/// Precomputed rows of the artifacts view (rebuilt on change, never while
/// rendering).
#[derive(Debug, Clone, Default)]
pub struct ArtifactsState {
    pub mode: ArtMode,
    pub group_by: GroupBy,
    pub focus: Option<Focus>,
    pub groups: Vec<Group>,
    pub rows: Vec<ArtRow>,
    /// In [`ArtMode::Roots`], what each row's provider contributes to the
    /// focused group (parallel to `rows`).
    pub attributed: Vec<Acc>,
    pub cursor: Cursor,
}

/// Synchronous selection totals (effective roots only).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SelectionTotals {
    pub selected: usize,
    /// Selected entries that lie inside another selected directory.
    pub nested: usize,
    pub logical: u64,
    pub allocated: u64,
    pub lower_bound: bool,
    pub unknown: bool,
}

#[derive(Debug, Clone, Default)]
pub struct SelectionState {
    pub set: BTreeSet<NodeId>,
    /// Folders a reduced review kept while marking their contents. They are
    /// not marks. Every Sweep of a mark below one repeats its home and alias
    /// checks, so they must outlive the review and the refresh.
    pub(super) split_roots: BTreeSet<NodeId>,
    /// Explicit marks strictly below each directory, for display only.
    selected_below: HashMap<NodeId, usize>,
    /// Selected entries in path order (rebuilt on change).
    pub rows: Vec<NodeId>,
    pub cursor: Cursor,
    pub totals: SelectionTotals,
    pub local: Option<SelectionAccounting>,
    pub pending: Option<u64>,
    /// The last accounting query failed.
    pub error: Option<String>,
    /// Entries the last rescan did not carry over, and why.
    pub dropped: Vec<Dropped>,
}

/// The whole application state.
#[derive(Debug)]
pub struct App {
    pub home: Vec<u8>,
    pub(super) scope_home: crate::Home,
    pub(super) previous_paths: Vec<PathBuf>,
    pub(super) switching: Option<Proposal>,
    pub(super) scope_frame: ScopeFrame,
    pub(super) applications: super::applications::Browser,
    pub theme: super::Theme,
    /// The platform whose wording and actions this session follows.
    pub platform: crate::platform::Platform,
    pub phase: Phase,
    /// Generation of the most recently started scan.
    pub generation: u64,
    pub request: Arc<ScanRequest>,
    pub progress: Option<Progress>,
    pub discovered: Option<usize>,
    pub scan_started: Instant,
    pub clock: Instant,
    last_cancel: Option<Instant>,
    pub data: Option<Loaded>,
    pub view: View,
    pub mode: Mode,
    pub measure: Measure,
    pub sort: Sort,
    pub filter: Filter,
    /// Local name filter of the explorer.
    pub query: String,
    pub overview: Cursor,
    pub explorer: Explorer,
    pub files: FilesState,
    pub search: SearchState,
    pub selection: SelectionState,
    pub(super) diagnostics: super::diagnostics::Diagnostics,
    pub(super) sweep: super::sweep::Sweep,
    pub artifacts: ArtifactsState,
    pub review: super::review::Review,
    cancelled_rescan: bool,
    /// Details side panel (wide terminals).
    pub details: bool,
    /// The details panel has the keyboard (scrolling instead of moving).
    pub details_focus: bool,
    /// First details line shown (panel and modal).
    pub details_scroll: usize,
    /// The entry the details scroll position belongs to.
    pub(super) details_entry: Option<NodeId>,
    pub message: Option<String>,
    pub size: (u16, u16),
    /// The scan driver stopped: no rescans (explicit degraded state).
    pub scanner_lost: bool,
    /// The query thread stopped: whole-result queries are unavailable.
    pub queries_lost: bool,
    next_query: u64,
    pub(super) effects: Vec<Effect>,
    pub exit: Option<i32>,
}

impl App {
    pub fn new(cfg: Config, now: Instant) -> App {
        App {
            home: cfg
                .home
                .path()
                .map(|p| p.as_os_str().as_bytes().to_vec())
                .unwrap_or_default(),
            scope_home: cfg.home,
            previous_paths: Vec::new(),
            switching: None,
            scope_frame: ScopeFrame::Unchanged,
            applications: Default::default(),
            theme: cfg.theme,
            platform: cfg.platform,
            phase: Phase::Initializing,
            generation: 0,
            request: Arc::new(cfg.request),
            progress: None,
            discovered: None,
            scan_started: now,
            clock: now,
            last_cancel: None,
            data: None,
            view: View::Overview,
            mode: Mode::Normal,
            measure: cfg.measure,
            sort: cfg.sort,
            filter: Filter {
                min_size: cfg.min_size,
                age: cfg.age,
                ..Filter::default()
            },
            query: String::new(),
            overview: Cursor::default(),
            explorer: Explorer::default(),
            files: FilesState {
                min_size: DEFAULT_FILES_MIN,
                text_input: None,
                sort: Sort::default(),
                text: String::new(),
                list: QueryList::default(),
            },
            search: SearchState::default(),
            selection: SelectionState::default(),
            diagnostics: Default::default(),
            sweep: Default::default(),
            artifacts: ArtifactsState::default(),
            review: super::review::Review::default(),
            cancelled_rescan: false,
            details: false,
            details_focus: false,
            details_scroll: 0,
            details_entry: None,
            message: None,
            size: (80, 24),
            scanner_lost: false,
            queries_lost: false,
            next_query: 0,
            effects: Vec::new(),
            exit: None,
        }
    }

    /// Requests the first scan.
    pub fn start(&mut self) {
        let r = self.request.clone();
        self.start_scan(r, None);
    }

    /// Takes the effects recorded since the last call.
    pub fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    /// Whether the runtime should send periodic ticks (elapsed time).
    pub fn needs_tick(&self) -> bool {
        self.phase.scanning()
    }

    pub fn elapsed(&self) -> Duration {
        self.clock.saturating_duration_since(self.scan_started)
    }

    pub fn result(&self) -> Option<&Arc<ScanResult>> {
        self.data.as_ref().map(|d| &d.result)
    }

    /// Only the installed generation can supply the exit diagnostic.
    pub(super) fn fallbacks(&self) -> &[crate::targets::TargetGap] {
        self.data.as_ref().map_or(&[], Loaded::fallbacks)
    }

    /// Number of list rows the current view shows (page size).
    pub fn list_height(&self) -> usize {
        super::views::list_rows(self)
    }

    /// Whether details are a side panel (wide) rather than a modal.
    pub fn details_as_panel(&self) -> bool {
        self.size.0 >= 120
    }

    // ------------------------------------------------------------ update

    pub fn update(&mut self, msg: Msg, now: Instant) {
        let msg = match msg {
            // A drawn frame reports what the terminal shows. It is not
            // input, so it leaves the display clock and the details panel
            // alone: drawing never changes what the next frame shows.
            Msg::Sweep(e) if e.frame() => return self.sweep_event(e, now),
            other => other,
        };

        self.clock = now;

        // Keep the previous target through a list rebuild. Scan replacement
        // has its own identity checks in load.
        let inspected = match msg {
            Msg::Answer(_) if self.view == View::Explorer && self.details_open() => {
                self.inspected()
            }
            Msg::Answer(_) | Msg::Key(_) | Msg::Paste(_) | Msg::Lost(_) => {
                self.pending_inspection()
            }
            _ => None,
        };

        match msg {
            Msg::ApplicationLocations(locations) => self.application_preview(locations, false),
            Msg::Key(k) => {
                if k.kind != KeyEventKind::Release && !self.sweep_key(k) {
                    self.key(k);
                }
            }
            Msg::Paste(s) => self.paste(&s),
            Msg::Resize(w, h) => {
                self.size = (w, h);
                self.sweep_resize();

                if let Mode::Scope(chooser) = &mut self.mode {
                    chooser.resize(self.size);
                }

                self.refresh_help();
                self.clamp_all();
                self.resize_diagnostics();
                self.resize_applications();
            }
            Msg::Tick => {}
            Msg::Driver(e) => self.driver(e),
            Msg::Progress(p) => {
                if p.generation == self.generation && self.phase.scanning() {
                    if self.phase != Phase::Cancelling {
                        self.phase = Phase::Scanning(p.progress.phase);
                    }
                    self.progress = Some(p.progress);
                }
            }
            Msg::Live(e) => self.live_event(e),
            Msg::Sweep(e) => self.sweep_event(e, now),
            Msg::Answer(a) => self.answer(a),
            Msg::Signal => {
                self.effects.push(Effect::Cancel);
                self.quit(EXIT_INTERRUPTED);
            }
            Msg::Lost(c) => self.lost(c),
        }

        // Navigation or a changed filter can replace the row at the old
        // index. Review suspends the ordinary inspection until return.
        if inspected.is_some() && self.view != View::Review && self.inspected() != inspected {
            self.dismiss_details();
        }

        self.sync_details();
    }

    fn details_open(&self) -> bool {
        self.details || self.mode == Mode::Details
    }

    // The restore target belongs to the installed scan. A sort keeps it
    // by node and load clears or revalidates it on replacement. Keep an
    // existing inspection visible without making the target actionable.
    fn pending_inspection(&self) -> Option<NodeId> {
        if !self.details_open() {
            return None;
        }

        // Search cannot submit its rows query until the shared table is ready.
        let waiting_for_tree =
            self.needs_tree(self.view) && self.data.as_ref()?.tree.pending().is_some();

        let target = match self.view {
            View::Explorer if waiting_for_tree => self.explorer.restore.as_ref()?.id,
            View::Search if waiting_for_tree || self.search.list.pending.is_some() => {
                self.search.list.restore?.1?
            }
            View::Files if self.files.list.pending.is_some() => self.files.list.restore?.1?,
            _ => return None,
        };

        self.details_entry.filter(|&id| id == target)
    }

    pub(super) fn inspected(&self) -> Option<NodeId> {
        self.highlighted().or_else(|| self.pending_inspection())
    }

    /// Keeps the details scroll position tied to the inspected entry
    /// (reset when it changes) and inside the content (after resizes).
    fn sync_details(&mut self) {
        // The ordinary panel is suspended while Diagnostics owns the screen.
        if matches!(self.mode, Mode::Diagnostics | Mode::Applications) {
            return;
        }
        if self.view == View::Review {
            self.sync_review_details();
            return;
        }
        // Shared overlays postpone adapting an ordinary details panel until
        // it owns the interaction again. Review never enters this path.
        match self.mode {
            Mode::Details if self.details_as_panel() => {
                self.mode = Mode::Normal;
                self.details = true;
                self.details_focus = true;
            }
            Mode::Normal if self.details && self.details_focus && !self.details_as_panel() => {
                self.details = false;
                self.details_focus = false;
                self.mode = Mode::Details;
            }
            _ => {}
        }
        let h = self.inspected();
        if h != self.details_entry {
            self.details_entry = h;
            self.details_scroll = 0;
        }
        if let Some(id) = h
            && let Some((lines, height)) = super::views::details::line_count(self, id)
        {
            self.details_scroll = self.details_scroll.min(lines.saturating_sub(height));
        } else if self.mode == Mode::Details || self.details_focus {
            self.dismiss_details();
        }
    }

    pub(super) fn dismiss_details(&mut self) {
        if self.mode == Mode::Details {
            self.mode = Mode::Normal;
        }
        self.details = false;
        self.details_focus = false;
        self.details_scroll = 0;
    }

    /// Scrolls the details (focused panel or modal); `false` if `k` is not
    /// a scrolling key.
    fn details_key(&mut self, k: &KeyEvent) -> bool {
        let Some(id) = self.inspected() else {
            return false;
        };
        let Some((lines, height)) = super::views::details::line_count(self, id) else {
            return false;
        };
        match scroll_key(k, self.details_scroll, height, lines.saturating_sub(height)) {
            Some(s) => {
                self.details_scroll = s;
                true
            }
            None => false,
        }
    }

    /// A background component stopped. The session continues in an
    /// explicit degraded state; nothing stays pending forever.
    fn lost(&mut self, c: Component) {
        match c {
            Component::Driver => {
                if self.scanner_lost {
                    return;
                }
                self.scanner_lost = true;
                self.discard_preview();
                if self.provisional() {
                    self.refresh_failed("Scanner stopped. Restart Sweep");
                    return;
                }
                let msg = "the scanner stopped unexpectedly; rescans are unavailable".to_string();
                if self.data.is_some() {
                    if self.phase.scanning() {
                        self.retain_rescan((!self.cancelled_rescan).then_some(msg.as_str()));
                    } else {
                        self.message = Some(format!("Error: {msg}"));
                    }
                } else {
                    self.phase = Phase::Failed(msg);
                }
            }
            Component::Queries => {
                if self.queries_lost {
                    return;
                }
                self.queries_lost = true;
                self.diagnostics.pending = None;
                let e = QUERIES_LOST.to_string();
                for l in [&mut self.files.list, &mut self.search.list] {
                    if l.pending.take().is_some() || l.rows.is_none() {
                        l.error = Some(e.clone());
                    }
                }
                if self.selection.pending.take().is_some() {
                    self.selection.error = Some(e.clone());
                }
                if let Some(d) = self.data.as_mut()
                    && d.analysis.pending()
                {
                    d.analysis = AnalysisState::Failed(e.clone());
                }

                if let Some(d) = &mut self.data
                    && d.tree.pending().is_some()
                {
                    d.tree = tree_time::State::Failed;
                }

                self.analysis_changed();
                self.review_lost(&e);
                self.message = Some(format!("Error: {e}"));
            }
        }
    }

    pub(super) fn quit(&mut self, code: i32) {
        self.exit = Some(code);
        self.effects.push(Effect::Quit(code));
    }

    pub(super) fn start_scan(&mut self, request: Arc<ScanRequest>, switch: Option<Proposal>) {
        self.switching = switch;
        let confirmed_defaults = self
            .switching
            .as_ref()
            .and_then(Proposal::confirmed_defaults);

        self.discard_preview();
        self.invalidate_live();
        self.cancel_review_preparation();
        self.cancelled_rescan = false;
        self.generation += 1;
        self.request = request.clone();
        self.phase = if request.scope == Scope::Defaults {
            Phase::Discovering
        } else {
            Phase::Scanning(scanner::Phase::Resolving)
        };
        self.progress = None;
        self.discovered = None;
        self.scan_started = self.clock;
        self.last_cancel = None;
        self.effects.push(Effect::Start {
            generation: self.generation,
            request,
            confirmed_defaults,
        });
    }

    fn refresh_help(&mut self) {
        if let Mode::Help { scroll, .. } = self.mode {
            self.mode = super::views::help::open(self, scroll);
        }
    }

    fn driver(&mut self, e: DriverEvent) {
        if e.generation() != self.generation {
            return; // a replaced generation: never overwrites newer state
        }
        match e {
            DriverEvent::RevisedApplications { locations, .. }
                if self.switching.is_some()
                    && matches!(self.request.scope, Scope::Applications(_)) =>
            {
                self.restore_installed();
                self.application_preview(locations, true);
            }
            DriverEvent::Revised { roots, .. }
                if self.switching.is_some() && self.request.scope == Scope::Defaults =>
            {
                self.restore_installed();
                self.revised_scope(roots);
            }
            DriverEvent::Discovered { roots, .. } if self.phase.scanning() => {
                self.discovered = Some(roots);
                if self.phase == Phase::Discovering {
                    self.phase = Phase::Scanning(scanner::Phase::Resolving);
                }
            }
            DriverEvent::Finished {
                result,
                labels,
                locations,
                ..
            } if self.phase.scanning() && !matches!(self.request.scope, Scope::Applications(_)) => {
                self.finished(result, labels, locations, None);
            }
            DriverEvent::Applications {
                result,
                locations,
                index,
                ..
            } if self.phase.scanning() => {
                if let Scope::Applications(selected) = &self.request.scope
                    && index.matches(&result, selected)
                {
                    self.finished(result, Arc::default(), locations, Some(index));
                }
            }
            DriverEvent::Failed {
                message,
                interrupted,
                ..
            } if self.phase.scanning() => {
                if self.refreshing() {
                    if interrupted || self.phase == Phase::Cancelling {
                        self.refresh_failed("Refresh cancelled");
                    } else {
                        self.refresh_failed(&format!("Refresh failed · {message}"));
                    }
                } else if self.data.is_some() {
                    self.retain_rescan(
                        (!self.cancelled_rescan && !interrupted).then_some(message.as_str()),
                    );
                } else {
                    self.phase = Phase::Failed(message);
                }
            }
            DriverEvent::Volumes { volumes, .. } => {
                if let Some(d) = self.data.as_mut()
                    && d.generation == self.generation
                {
                    d.volumes = Some(volumes);
                    self.refresh_help();
                }
            }
            _ => {}
        }
    }

    fn finished(
        &mut self,
        result: Arc<ScanResult>,
        labels: Arc<Vec<RootLabel>>,
        locations: Arc<RegistryContext>,
        applications: Option<Arc<super::applications::Index>>,
    ) {
        let repeated = self
            .result()
            .is_some_and(|old| old.identity() == result.identity());

        if self.refreshing() {
            if self.phase == Phase::Cancelling || result.info().interrupted {
                return self.refresh_failed("Refresh cancelled");
            }

            if repeated {
                return self.refresh_failed("Refresh failed · no new scan");
            }
        } else if self.data.is_some() && (self.cancelled_rescan || result.info().interrupted) {
            return self.retain_rescan(None);
        } else if let Some(proposal) = &self.switching {
            if repeated {
                return self.retain_rescan(Some("No new scan"));
            }

            if let Err(reason) = proposal.check(&result) {
                return self.retain_rescan(Some(reason));
            }
        } else if let Scope::Applications(locations) = &self.request.scope
            && let Err(reason) = locations.check(&result)
        {
            // An ordinary rescan must remain usable. A mandatory refresh
            // above can legitimately find every explicit root missing.
            return self.retain_rescan(Some(reason));
        }

        // A highlighted directory rescan can also displace a browser
        // reopened while that scan was pending. Do not deliver its queued
        // keys to the replacement, even when the new scope is ordinary.
        if applications.is_some() || self.applications.index.is_some() {
            self.scope_frame = ScopeFrame::Waiting;
        }

        let show =
            self.mode == Mode::Applications || self.switching.is_some() || self.data.is_none();
        self.invalidate_applications();
        self.load(result, labels, locations);

        if let Some(index) = applications {
            self.applications.index = Some(index);

            if show {
                self.open_applications();
            }
        }
    }

    /// A pending cancellation key could quit once browsing resumes, even
    /// when the switch ended without installing a replacement.
    fn finish_scope_change(&mut self) -> bool {
        if self.switching.take().is_none() {
            return false;
        }

        self.invalidate_browsing_frame();
        self.scope_frame = ScopeFrame::Waiting;
        true
    }

    fn restore_installed(&mut self) {
        if let Some(data) = &self.data {
            self.request = data.request.clone();
        }

        self.phase = Phase::Browsing;
        self.finish_scope_change();
        self.progress = None;
        self.discovered = None;
    }

    fn retain_rescan(&mut self, failure: Option<&str>) {
        let switching = self.switching.is_some();
        self.restore_installed();

        if switching {
            let reason = failure.unwrap_or("Cancelled");
            self.message = Some(format!("{reason} · original scan retained"));
            return;
        }

        self.message = Some(match failure {
            Some(error) => {
                format!("Rescan failed · original scan and selections retained · {error}")
            }
            None => "Rescan cancelled · original scan and selections retained".into(),
        });
    }

    /// Keep the arena and ordinary navigation. Invalidate every derived
    /// row and pending answer that could reintroduce a confirmed removal.
    pub(super) fn install_projection(&mut self, projection: Projection) {
        self.invalidate_applications();
        self.invalidate_diagnostics();
        self.invalidate_live();
        self.invalidate_review();
        self.dismiss_details();
        for kind in [
            QueryKind::Search,
            QueryKind::Files,
            QueryKind::Classify,
            QueryKind::TreeTimes,
            QueryKind::Selection,
        ] {
            self.effects.push(Effect::CancelQuery(kind));
        }

        // The frozen set matches the confirmed request, including any
        // reduction. Seed it once. Edits and retries use this same set.
        let SelectionState {
            mut set,
            split_roots,
            ..
        } = std::mem::take(&mut self.selection);
        set.retain(|&id| projection.unfinished(id));
        self.selection = SelectionState {
            set,
            split_roots,
            ..SelectionState::default()
        };
        self.artifacts = ArtifactsState::default();
        let row = self.explorer_row();
        let Some(d) = self.data.as_mut() else { return };
        self.request = d.request.clone();
        d.volumes = None;
        d.analysis = AnalysisState::Pending(None);
        let root = d.rows.get(self.overview.index).map(|r| r.root);
        d.rows
            .retain(|r| r.node.is_none_or(|n| !projection.hidden(n)));
        if self.measure == Measure::Unique && projection.unique_pending() {
            self.sweep.resume_measure = Some(self.measure);
            self.measure = Measure::Allocated;
        }
        d.rows = sort_rows(
            &d.result,
            std::mem::take(&mut d.rows),
            self.measure,
            &projection,
        );
        if let Some(index) = d.rows.iter().position(|r| Some(r.root) == root) {
            self.overview.index = index;
        }
        let visible = |id| (!projection.hidden(id)).then_some(id);
        self.files.list.reset_for(visible);
        self.search.list.reset_for(visible);
        let dir = self.explorer.dir.and_then(|dir| {
            std::iter::successors(Some(dir), |&id| d.result.node(id).parent()).find_map(visible)
        });
        d.projection = projection;
        d.tree = tree_time::State::Idle;
        self.explorer.restore = None;
        self.selection_changed();
        self.explorer.listing = None;
        self.explorer.root_row = None;
        self.explorer.dir = dir;
        if let Some(dir) = dir {
            self.root_row_for(dir);
            self.refresh_listing();
            if let Some(id) = row {
                self.highlight(id);
            }
        } else {
            self.explorer_unavailable();
        }
        self.switch_view(self.view);
        self.refresh_help();
    }

    fn explorer_unavailable(&mut self) {
        self.query.clear();
        if self.view == View::Explorer {
            self.view = View::Overview;
            // The local controls disappear with their directory. Do not
            // leave them consuming the Overview's shortcuts invisibly.
            if matches!(
                self.mode,
                Mode::Input {
                    kind: InputKind::Local,
                    ..
                } | Mode::Filter(_)
            ) {
                self.mode = Mode::Normal;
            }
        }
    }

    /// A new scope starts at its own entry point. No query, cursor,
    /// selection or suspended Review origin belongs to the replacement.
    fn reset_scope(&mut self) {
        self.invalidate_review();

        for kind in [QueryKind::Files, QueryKind::Search, QueryKind::Selection] {
            self.effects.push(Effect::CancelQuery(kind));
        }

        self.review = Default::default();
        self.view = View::Overview;
        self.mode = Mode::Normal;
        self.overview = Cursor::default();
        self.dismiss_details();
        self.details_entry = None;
        self.query.clear();
        self.files.list = QueryList::default();
        self.files.text.clear();
        self.files.text_input = None;
        self.search = SearchState::default();
        self.artifacts = ArtifactsState::default();
    }

    /// A chooser switch starts fresh. Rescans carry position by path and
    /// preserve marks only on the same object at the same path
    /// ([`super::reconcile`]).
    fn load(
        &mut self,
        result: Arc<ScanResult>,
        labels: Arc<Vec<RootLabel>>,
        locations: Arc<RegistryContext>,
    ) {
        self.invalidate_diagnostics();
        self.discard_preview();
        self.sweep.revision += 1;
        // Capture at installation, never when the operation started. The
        // user may have navigated or edited marks while the scan ran.
        let refreshing = self.provisional();
        if let Some(measure) = self.sweep.resume_measure.take() {
            self.measure = measure;
        }
        let loaded = build_loaded(
            self.generation,
            result.clone(),
            labels,
            self.request.clone(),
            locations,
            self.measure,
        );
        let mut notes = Vec::new();

        if let Some(old) = &self.data
            && old.request.scope != loaded.request.scope
            && let Scope::Paths(paths) = &old.request.scope
        {
            self.previous_paths.clone_from(paths);
        }

        let switched = self.finish_scope_change();

        if switched {
            self.reset_scope();
        }

        let first = self.data.is_none() || switched;
        let mut explorer = Explorer::default();
        let mut selection = SelectionState::default();
        let mut row = None;
        let mut selected_row = None;

        if let Some(old) = self.data.as_ref().filter(|_| !switched) {
            let scan = &old.result;
            let points = result.entry_points();
            let find = |id| points.find(&locate::path_of(scan, id));
            let surviving = |id| {
                let new = find(id)?;
                if refreshing {
                    reconcile::Fingerprint::of(scan, id)
                        .check(&reconcile::Fingerprint::of(&result, new))
                        .ok()?;
                }
                Some(new)
            };
            let marks = reconcile::capture(scan, self.selection.set.iter().copied());
            let carried = marks.len();
            let (reconciled, split_roots) =
                reconcile::reconcile_split(marks, &self.selection.split_roots, scan, &result);

            if refreshing && carried != 0 {
                let dropped = reconciled.dropped.len();
                let kept = reconciled.kept.len();

                let hint = if dropped == 0 {
                    ""
                } else {
                    " · 4 then D for reasons"
                };

                notes.push(format!("Marks · {kept} kept · {dropped} dropped{hint}"));
            } else if !reconciled.dropped.is_empty() {
                notes.push(selection_note(carried, &reconciled));
            }

            selection.set.extend(reconciled.kept);
            selection.split_roots = split_roots;
            selection.dropped = reconciled.dropped;
            if refreshing {
                explorer.cursor = self.explorer.cursor;
                selection.cursor = self.selection.cursor;
                selected_row = self
                    .selection
                    .rows
                    .get(selection.cursor.index)
                    .copied()
                    .and_then(surviving);
                if let Some(r) = old.rows.get(self.overview.index) {
                    let requested = &scan.roots()[r.root].requested;
                    if let Some(i) = loaded
                        .rows
                        .iter()
                        .position(|r| &result.roots()[r.root].requested == requested)
                    {
                        self.overview.index = i;
                    }
                }
                self.files.list.reset_for(find);
                self.search.list.reset_for(find);
                self.details_entry = self.details_entry.and_then(surviving);
            } else {
                self.overview = Cursor::default();
                self.files.list = QueryList::default();
                self.search.list = QueryList::default();
                // Review keeps the ordinary inspection suspended.
                self.details_entry = self
                    .review
                    .origin
                    .filter(|&(_, modal)| modal || self.details)
                    .and(self.details_entry)
                    .and_then(find);
                self.details_scroll = 0;
            }
            if let Some(dir) = self.explorer.dir {
                explorer.dir = if refreshing {
                    std::iter::successors(Some(dir), |&id| scan.node(id).parent())
                        .find_map(surviving)
                } else {
                    find(dir)
                };
                row = self
                    .explorer_row()
                    .or_else(|| self.explorer.restore.as_ref().map(|r| r.id))
                    .and_then(surviving);
            }
        }
        let had_review = self.review.preparation != super::review::Preparation::NotPrepared;
        self.invalidate_review();

        if self
            .data
            .as_ref()
            .is_some_and(|d| d.tree.pending().is_some())
        {
            self.effects.push(Effect::CancelQuery(QueryKind::TreeTimes));
        }

        self.data = Some(loaded);
        self.sync_tree_times();
        self.start_analysis();
        self.phase = Phase::Browsing;
        self.explorer = explorer;
        self.selection = selection;
        self.artifacts.rows.clear();
        self.artifacts.groups.clear();
        self.artifacts.cursor = Cursor::default();
        let interrupted = result.info().interrupted;
        if !first && self.view == View::Review {
            notes.push("Rescan complete · new scan installed".into());
        }
        if had_review {
            notes.push("Review cleared · p in Review prepares a new plan".into());
        }
        if !first {
            self.invalidate_browsing_frame();
            if let Some(dir) = self.explorer.dir {
                self.root_row_for(dir);
                self.refresh_listing();
                if let Some(id) = row {
                    self.highlight(id);
                }
            } else {
                self.explorer_unavailable();
            }
            self.selection_changed();
            if let Some(i) =
                selected_row.and_then(|id| self.selection.rows.iter().position(|&n| n == id))
            {
                self.selection.cursor.index = i;
            }
            if self.view == View::Files {
                self.run_files();
            }
            if self.view == View::Search {
                self.run_search();
            }
            if refreshing
                && self.details_open()
                && (self.details_entry.is_none() || self.details_entry != self.inspected())
            {
                self.dismiss_details();
            }
        } else {
            // One explicit directory: straight into it.
            let single = self.data.as_ref().and_then(|d| {
                (d.rows.len() == 1 && !d.default_targets())
                    .then(|| d.rows[0].node)
                    .flatten()
                    .filter(|n| d.result.node(*n).is_dir())
            });
            if let Some(n) = single {
                self.explorer.root_row = Some(0);
                self.open_dir(n);
                self.view = View::Explorer;
            }
        }
        if interrupted {
            notes.insert(
                0,
                "Scan interrupted: figures are partial (lower bounds)".into(),
            );
        }

        if !self.fallbacks().is_empty() {
            notes.push("Target settings unread · e Diagnostics".into());
        }

        self.message = (!notes.is_empty()).then(|| notes.join("; "));
        self.refresh_help();
        self.clamp_all();
    }

    fn answer(&mut self, a: Answer) {
        let Some(gen_now) = self.data.as_ref().map(|d| d.generation) else {
            return;
        };
        if a.generation != gen_now {
            return;
        }
        let highlighted = self.highlighted();
        self.review_answer(a.id, &a.output);
        match a.output {
            Output::TreeTimes(times) => self.finish_tree_times(a.id, Some(times)),
            Output::Diagnostics(index) if self.diagnostics.pending == Some(a.id) => {
                self.diagnostics.pending = None;
                if self
                    .result()
                    .is_some_and(|scan| scan.identity() == &index.scan)
                {
                    self.diagnostics.index = Some(index);
                } else {
                    self.diagnostics.error = Some("These issues belong to another scan".into());
                }
            }
            Output::Search(rows) if self.search.list.pending == Some(a.id) => {
                let height = super::views::list_rows_for(self, View::Search);
                self.search.list.install(rows, height);
            }
            Output::Files(rows) if self.files.list.pending == Some(a.id) => {
                let height = super::views::list_rows_for(self, View::Files);
                self.files.list.install(rows, height);
            }
            Output::Selection(acc) if self.selection.pending == Some(a.id) => {
                self.selection.pending = None;
                self.selection.error = None;
                self.selection.local = Some(acc);
            }
            Output::Classified(h) if self.analysis_pending() == Some(a.id) => {
                if let Some(d) = self.data.as_mut() {
                    // Bound by identity, not by generation number: an
                    // analysis of any other result is never installed.
                    d.analysis = if h.0.belongs_to(&d.result) {
                        AnalysisState::Ready(h.0)
                    } else {
                        AnalysisState::Failed(
                            "the classification belongs to another scan result".to_string(),
                        )
                    };
                }
                self.analysis_changed();
            }
            Output::Failed(f) => {
                let msg = format!("query failed: {}", f.message);
                match f.kind {
                    QueryKind::TreeTimes => self.finish_tree_times(a.id, None),
                    QueryKind::Diagnostics if self.diagnostics.pending == Some(a.id) => {
                        self.diagnostics.pending = None;
                        self.diagnostics.error = Some(msg);
                    }
                    QueryKind::Search if self.search.list.pending == Some(a.id) => {
                        self.search.list.pending = None;
                        self.search.list.rows = None;
                        self.search.list.error = Some(msg);
                    }
                    QueryKind::Files if self.files.list.pending == Some(a.id) => {
                        self.files.list.pending = None;
                        self.files.list.rows = None;
                        self.files.list.error = Some(msg);
                    }
                    QueryKind::Selection if self.selection.pending == Some(a.id) => {
                        self.selection.pending = None;
                        self.selection.error = Some(msg);
                    }
                    QueryKind::Classify if self.analysis_pending() == Some(a.id) => {
                        if let Some(d) = self.data.as_mut() {
                            d.analysis = AnalysisState::Failed(msg);
                        }
                        self.analysis_changed();
                    }
                    _ => {}
                }
            }
            _ => {}
        }

        // A result can be drawn before search, ranking or classification
        // finishes. Its row is no longer the target of the next mark.
        if self.sweep.page == super::sweep::Page::Closed && highlighted != self.highlighted() {
            self.invalidate_browsing_frame();
        }
    }

    // -------------------------------------------------------------- keys

    fn key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && matches!(k.code, KeyCode::Char('c') | KeyCode::Char('C')) {
            self.interrupt();
            return;
        }

        if !matches!(
            self.mode,
            Mode::Input { .. } | Mode::Filter(_) | Mode::Scope(_)
        ) && k.code != KeyCode::Char('O')
        {
            self.message = None;
        }
        if self.view == View::Review && self.mode == Mode::Normal && self.review_key(k) {
            return;
        }
        match self.mode.clone() {
            Mode::Scope(chooser) => self.scope_key(chooser, k),
            Mode::Diagnostics => self.diagnostics_key(k),
            Mode::Applications => self.applications_key(k),
            Mode::Normal => self.key_normal(k),
            Mode::Input { kind, .. } => self.key_input(kind, k),
            Mode::Filter(form) => form.key(self, k),
            Mode::Confirm(c) => self.key_confirm(c, k),
            Mode::Help { scroll, page } => match k.code {
                KeyCode::Esc | KeyCode::Char('?') | KeyCode::Char('q') | KeyCode::Enter => {
                    self.mode = if std::mem::take(&mut self.diagnostics.help) {
                        Mode::Diagnostics
                    } else {
                        Mode::Normal
                    }
                }
                _ => {
                    let (height, max) = page.bounds(self.size.1);
                    if let Some(scroll) = scroll_key(&k, scroll, height, max) {
                        self.mode = Mode::Help { scroll, page };
                    }
                }
            },
            Mode::Details => {
                if k.code == KeyCode::Char('p') {
                    self.enter_review(true);
                    return;
                }
                match k.code {
                    KeyCode::Char('7') => {
                        self.enter_review(false);
                        return;
                    }
                    KeyCode::Tab | KeyCode::BackTab => {
                        self.cycle_view(k.code == KeyCode::Tab);
                        return;
                    }
                    _ => {}
                }
                if self.details_key(&k) {
                    return;
                }
                if matches!(
                    k.code,
                    KeyCode::Esc
                        | KeyCode::Char('i')
                        | KeyCode::Char('I')
                        | KeyCode::Char('q')
                        | KeyCode::Enter
                ) {
                    self.mode = Mode::Normal;
                }
            }
            Mode::Dropped { scroll } => {
                let n = self.selection.dropped.len();
                let page = self.size.1.saturating_sub(4).max(1) as usize;
                if let Some(s) = scroll_key(&k, scroll, page, n.saturating_sub(1)) {
                    self.mode = Mode::Dropped { scroll: s };
                } else if matches!(
                    k.code,
                    KeyCode::Esc | KeyCode::Char('D') | KeyCode::Char('q') | KeyCode::Enter
                ) {
                    self.mode = Mode::Normal;
                }
            }
        }
    }

    /// Ctrl+C: cancel a running scan; quit otherwise (or when pressed again
    /// while a cancellation is pending).
    fn interrupt(&mut self) {
        if self.switching.is_some() {
            self.effects.push(Effect::Abort);
            self.retain_rescan(None);
            return;
        }

        if matches!(self.mode, Mode::Scope(_)) {
            self.mode = Mode::Normal;
            return;
        }

        if self.provisional() {
            if self.phase.scanning() && self.phase != Phase::Cancelling {
                self.stop_refresh();
            } else {
                self.quit(EXIT_INTERRUPTED);
            }
            return;
        }
        if self.data.is_some() && self.phase.scanning() && self.phase != Phase::Cancelling {
            self.cancelled_rescan = true;
            self.effects.push(Effect::Cancel);
            self.phase = Phase::Cancelling;
            self.message =
                Some("Cancelling rescan: the original scan and review will be retained".into());
            return;
        }
        match self.phase {
            Phase::Discovering
            | Phase::Scanning(scanner::Phase::Resolving)
            | Phase::Scanning(scanner::Phase::Traversing) => {
                self.effects.push(Effect::Cancel);
                self.phase = Phase::Cancelling;
                self.last_cancel = Some(self.clock);
                self.message = Some("Cancelling: the partial result follows".into());
            }
            Phase::Scanning(scanner::Phase::Complete)
                if self.platform == crate::platform::Platform::Darwin =>
            {
                // Finalization has finished. Only the optional directory
                // observation may still be waiting on the blocking pool.
                self.effects.push(Effect::Cancel);
                self.phase = Phase::Cancelling;
                self.message = Some("Skipping optional checks and opening the scan".into());
            }
            Phase::Scanning(scanner::Phase::Finalizing)
            | Phase::Scanning(scanner::Phase::Complete) => {
                self.message = Some(
                    "Finalizing the result (not interruptible, bounded): it follows shortly".into(),
                );
            }
            Phase::Cancelling => {
                self.effects.push(Effect::Cancel);
                self.quit(EXIT_INTERRUPTED);
            }
            Phase::Initializing | Phase::Browsing | Phase::Failed(_) => self.quit(0),
        }
    }

    fn key_normal(&mut self, k: KeyEvent) {
        if self.switching.is_some() {
            match k.code {
                KeyCode::Esc | KeyCode::Char('x') => return self.interrupt(),
                KeyCode::Char(' ' | '-' | 'U' | 'O' | 'r' | 'R') => return,
                _ => {}
            }
        }

        if self.view != View::Review
            && self.details_focus
            && self.details
            && self.details_as_panel()
        {
            if self.details_key(&k) {
                return;
            }
            match k.code {
                KeyCode::Esc | KeyCode::Char('I') => {
                    self.details_focus = false;
                    return;
                }
                KeyCode::Char('i') => {
                    self.details_focus = false;
                    self.details = false;
                    return;
                }
                _ => {}
            }
        }
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl {
            match k.code {
                KeyCode::Char('d') => self.move_cursor(Move::PageDown),
                KeyCode::Char('u') => self.move_cursor(Move::PageUp),
                _ => {}
            }
            return;
        }
        match k.code {
            KeyCode::Char('O') if !self.details_focus => self.open_scope(),
            KeyCode::Char('A') if !self.details_focus && self.view != View::Review => {
                self.open_applications();
            }
            KeyCode::Char('e') if self.view != View::Review && !self.details_focus => {
                self.open_diagnostics();
            }
            KeyCode::Char('p') => self.enter_review(true),
            KeyCode::Char('q') => self.quit(0),
            KeyCode::Char('?') => self.mode = super::views::help::open(self, 0),
            KeyCode::Tab => self.cycle_view(true),
            KeyCode::BackTab => self.cycle_view(false),
            KeyCode::Char(c @ '1'..='7') => {
                let i = (c as usize) - ('1' as usize);
                self.switch_view(View::ALL[i]);
            }
            KeyCode::Char('m') => {
                self.sweep.resume_measure = None;
                self.measure = self.measure.next();
                if self.measure == Measure::Unique
                    && self
                        .data
                        .as_ref()
                        .is_some_and(|d| d.projection.unique_pending())
                {
                    self.measure = Measure::Allocated;
                    self.message = Some("Unique needs a fresh scan".into());
                }
                self.measure_changed();
            }
            KeyCode::Char(c @ ('r' | 'R' | 'x')) if self.provisional() => self.refresh_key(c),
            KeyCode::Char('r') => {
                let request = self.data.as_ref().map_or(&self.request, |d| &d.request);
                self.request_rescan(request.clone());
            }
            KeyCode::Char('R') => self.rescan_highlighted(),
            KeyCode::Char('F') => {
                self.switch_view(View::Search);
                self.mode = Mode::Input {
                    kind: InputKind::Search,
                    error: None,
                };
            }
            KeyCode::Char('i') => self.toggle_details(),
            KeyCode::Char('I') => self.focus_details(),
            KeyCode::Up | KeyCode::Char('k') => self.move_cursor(Move::Up),
            KeyCode::Down | KeyCode::Char('j') => self.move_cursor(Move::Down),
            KeyCode::PageUp => self.move_cursor(Move::PageUp),
            KeyCode::PageDown => self.move_cursor(Move::PageDown),
            KeyCode::Char('g') if self.view == View::Artifacts => self.key_view(k),
            KeyCode::Home | KeyCode::Char('g') => self.move_cursor(Move::First),
            KeyCode::End | KeyCode::Char('G') => self.move_cursor(Move::Last),
            KeyCode::Char(' ') => self.toggle_selected(),
            KeyCode::Esc => {
                if self.details {
                    self.details = false;
                } else if self.diagnostics.visiting() {
                    self.return_to_diagnostics();
                } else if self.applications.visiting() {
                    self.return_to_applications();
                } else if self.view == View::Explorer && !self.query.is_empty() {
                    self.query.clear();
                    self.refresh_listing();
                } else if self.view == View::Files && !self.files.text.is_empty() {
                    self.files.text.clear();
                    self.run_files();
                } else if self.view == View::Artifacts {
                    self.artifacts_back();
                }
            }
            _ => self.key_view(k),
        }
    }

    fn key_view(&mut self, k: KeyEvent) {
        let enter = matches!(k.code, KeyCode::Enter | KeyCode::Right | KeyCode::Char('l'));
        match self.view {
            View::Review => {}
            View::Overview => match k.code {
                _ if enter => self.open_overview_row(),
                KeyCode::Char('[') => self.move_cursor(Move::Up),
                KeyCode::Char(']') => self.move_cursor(Move::Down),
                _ => {}
            },
            View::Explorer => match k.code {
                _ if enter => self.open_highlighted(),
                KeyCode::Left | KeyCode::Backspace | KeyCode::Char('h') => self.parent(),
                KeyCode::Char('[') => self.next_root(false),
                KeyCode::Char(']') => self.next_root(true),
                KeyCode::Char('/') => {
                    self.mode = Mode::Input {
                        kind: InputKind::Local,
                        error: None,
                    }
                }
                KeyCode::Char('f') => self.open_filters(),
                KeyCode::Char('c') => {
                    self.filter = Filter::default();
                    self.query.clear();
                    self.refresh_listing();
                }
                KeyCode::Char('s') => {
                    self.sort = self.sort.cycled();
                    self.refresh_listing();
                }
                KeyCode::Char('S') => {
                    self.sort = self.sort.reversed();
                    self.refresh_listing();
                }
                _ => {}
            },
            View::Files => match k.code {
                _ if enter => self.goto_highlighted(),
                KeyCode::Char('t') => {
                    self.files.text_input = Some(String::new());
                    self.mode = Mode::Input {
                        kind: InputKind::Threshold,
                        error: None,
                    }
                }
                KeyCode::Char('/') => {
                    self.mode = Mode::Input {
                        kind: InputKind::Local,
                        error: None,
                    }
                }
                KeyCode::Char('c') => {
                    self.files.text.clear();
                    self.run_files();
                }
                KeyCode::Char('s') => {
                    self.files.sort = self.files.sort.cycled_files();
                    self.run_files();
                }
                KeyCode::Char('S') => {
                    self.files.sort = self.files.sort.reversed();
                    self.run_files();
                }
                _ => {}
            },
            View::Search => match k.code {
                KeyCode::Char('f') if !self.queries_lost => self.open_filters(),
                KeyCode::Char('c') => self.set_search_age(AgeFilter::default()),
                _ if enter => self.goto_highlighted(),
                KeyCode::Char('/') => {
                    self.mode = Mode::Input {
                        kind: InputKind::Search,
                        error: None,
                    }
                }
                KeyCode::Char('s' | 'S') if self.search.error.is_none() => {
                    let next = if k.code == KeyCode::Char('s') {
                        self.search.sort.cycled()
                    } else {
                        self.search.sort.reversed()
                    };

                    if self.needs_tree(View::Search) || next.needs_tree(self.search.age) {
                        self.search.list.reset_for(Some);
                    }

                    self.search.sort = next;
                    self.run_search();
                }
                _ => {}
            },
            View::Artifacts => match k.code {
                _ if enter => self.artifacts_enter(),
                KeyCode::Left | KeyCode::Backspace | KeyCode::Char('h') => {
                    self.artifacts_back();
                }
                KeyCode::Char('g') if self.artifacts.mode == ArtMode::Groups => {
                    let all = GroupBy::ALL;
                    let i = all
                        .iter()
                        .position(|x| *x == self.artifacts.group_by)
                        .unwrap_or(0);
                    self.artifacts.group_by = all[(i + 1) % all.len()];
                    self.artifacts.cursor = Cursor::default();
                    self.rebuild_artifacts();
                }
                KeyCode::Char('u') => {
                    if self.artifacts.mode == ArtMode::Unclassified {
                        self.artifacts_back();
                    } else {
                        self.artifacts.mode = ArtMode::Unclassified;
                        self.artifacts.focus = None;
                        self.artifacts.cursor = Cursor::default();
                        self.rebuild_artifacts();
                    }
                }
                _ => {}
            },
            View::Selection => match k.code {
                _ if enter => self.goto_highlighted(),
                KeyCode::Char('-') => self.toggle_selected(),
                KeyCode::Char('D') if !self.selection.dropped.is_empty() => {
                    self.mode = Mode::Dropped { scroll: 0 };
                }
                KeyCode::Char('U') if !self.selection.set.is_empty() => {
                    self.mode = Mode::Confirm(Confirm::ClearSelection);
                }
                _ => {}
            },
        }
    }

    fn key_input(&mut self, kind: InputKind, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let mut changed = false;
        match k.code {
            KeyCode::Esc => {
                // Leave the input; a local filter is cleared, the search
                // query and threshold keep their applied value.
                match kind {
                    InputKind::Local => self.set_local_text(String::new()),
                    InputKind::Threshold => self.files.text_input = None,
                    InputKind::Search => {}
                }
                self.mode = Mode::Normal;
                return;
            }
            KeyCode::Enter => {
                if kind == InputKind::Threshold {
                    let t = self.files.text_threshold_input();
                    match parse_threshold(&t) {
                        Ok(v) => {
                            self.files.min_size = v;
                            self.files.text_input = None;
                            self.mode = Mode::Normal;
                            self.run_files();
                        }
                        Err(e) => {
                            self.mode = Mode::Input {
                                kind,
                                error: Some(e),
                            }
                        }
                    }
                    return;
                }
                self.mode = Mode::Normal;
                return;
            }
            KeyCode::Up => return self.move_cursor(Move::Up),
            KeyCode::Down => return self.move_cursor(Move::Down),
            KeyCode::PageUp => return self.move_cursor(Move::PageUp),
            KeyCode::PageDown => return self.move_cursor(Move::PageDown),
            KeyCode::Backspace => {
                let mut t = self.input_text(kind);
                t.pop();
                self.set_input_text(kind, t);
                changed = true;
            }
            KeyCode::Char('u') if ctrl => {
                self.set_input_text(kind, String::new());
                changed = true;
            }
            KeyCode::Char('w') if ctrl => {
                let t = self.input_text(kind);
                let trimmed = t.trim_end();
                let cut = trimmed.rfind(' ').map(|i| i + 1).unwrap_or(0);
                self.set_input_text(kind, trimmed[..cut].to_string());
                changed = true;
            }
            KeyCode::Char('t') if ctrl && kind == InputKind::Search => {
                self.search.kind = self.search.kind.next();
                changed = true;
            }
            KeyCode::Char('n') if ctrl && kind == InputKind::Search => {
                self.search.by_path = !self.search.by_path;
                changed = true;
            }
            KeyCode::Char(c) if !ctrl && !c.is_control() => {
                let mut t = self.input_text(kind);
                if t.chars().count() < 256 {
                    t.push(c);
                }
                self.set_input_text(kind, t);
                changed = true;
            }
            _ => {}
        }
        if changed && kind == InputKind::Search {
            self.run_search();
        }
    }

    fn paste(&mut self, s: &str) {
        if let Mode::Scope(chooser) = &mut self.mode {
            chooser.paste(s);
            return;
        }

        let s = text::clean_input(s);
        if self.view == View::Review && self.mode == Mode::Normal {
            for c in s.chars().take(256) {
                if self.review.input.is_some() {
                    self.review_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
                }
            }
            return;
        }
        match self.mode.clone() {
            Mode::Input { kind, .. } => {
                let mut t = self.input_text(kind);
                t.extend(s.chars().take(256usize.saturating_sub(t.chars().count())));
                self.set_input_text(kind, t);
                if kind == InputKind::Search {
                    self.run_search();
                }
            }
            Mode::Filter(form) => form.insert(self, &s),
            // Pasted text never triggers commands.
            _ => {}
        }
    }

    /// Current text of an input.
    pub fn input_text(&self, kind: InputKind) -> String {
        match kind {
            InputKind::Local => {
                if self.view == View::Files {
                    self.files.text.clone()
                } else {
                    self.query.clone()
                }
            }
            InputKind::Search => self.search.input.clone(),
            InputKind::Threshold => self.files.text_threshold_input(),
        }
    }

    fn set_input_text(&mut self, kind: InputKind, t: String) {
        match kind {
            InputKind::Local => self.set_local_text(t),
            InputKind::Search => {
                self.search.input = t;
            }
            InputKind::Threshold => self.files.text_input = Some(t),
        }
    }

    fn set_local_text(&mut self, t: String) {
        if self.view == View::Files {
            if self.files.text != t {
                self.files.text = t;
                self.run_files();
            }
        } else if self.query != t {
            self.query = t;
            self.refresh_listing();
        }
    }

    fn key_confirm(&mut self, c: Confirm, k: KeyEvent) {
        let return_mode = if self.applications.confirming {
            Mode::Applications
        } else {
            Mode::Normal
        };

        match k.code {
            KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                self.applications.confirming = false;
                self.mode = return_mode;
                match c {
                    Confirm::ClearSelection => {
                        self.selection = SelectionState::default();
                        self.selection_changed();
                    }
                    Confirm::Rescan(r) => self.rescan(Arc::new(r.0.clone())),
                }
            }
            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc | KeyCode::Char('q') => {
                self.applications.confirming = false;
                self.mode = return_mode;
            }
            _ => {}
        }
    }

    // -------------------------------------------------------- navigation

    pub(super) fn cycle_view(&mut self, forward: bool) {
        let i = View::ALL.iter().position(|v| *v == self.view).unwrap_or(0);
        let n = View::ALL.len() - usize::from(self.provisional() || self.switching.is_some());

        let next = if forward {
            (i + 1) % n
        } else {
            (i + n - 1) % n
        };
        self.switch_view(View::ALL[next]);
    }

    pub fn switch_view(&mut self, v: View) {
        if self.data.is_none() {
            return;
        }
        if v == View::Review {
            self.enter_review(false);
            return;
        }
        let origin = if self.view == View::Review {
            let origin = self.review.origin.take();
            self.review.contextual = None;
            self.mode = Mode::Normal;
            if origin.is_none_or(|(view, _)| view != v) {
                self.details_focus = false;
            }
            origin
        } else {
            if v != self.view && self.mode == Mode::Details {
                self.mode = Mode::Normal;
            }
            None
        };
        self.view = v;
        match v {
            View::Explorer if self.explorer.dir.is_none() => {
                let first = self.data.as_ref().and_then(|d| {
                    d.rows
                        .iter()
                        .enumerate()
                        .find_map(|(i, r)| r.node.map(|n| (i, n)))
                });
                if let Some((i, n)) = first {
                    self.explorer.root_row = Some(i);
                    self.open_dir(n);
                }
            }
            View::Files if self.files.list.rows.is_none() && self.files.list.pending.is_none() => {
                self.run_files()
            }
            View::Search
                if self.search.list.rows.is_none() && self.search.list.pending.is_none() =>
            {
                self.run_search()
            }
            View::Artifacts if self.artifacts.rows.is_empty() => self.rebuild_artifacts(),
            _ => {}
        }
        self.clamp_all();
        if let Some((view, modal)) = origin
            && view == v
            && (modal || self.details)
        {
            if self.details_entry.is_none() || self.details_entry != self.highlighted() {
                self.dismiss_details();
            } else if modal {
                self.mode = Mode::Details;
            }
        }
    }

    fn move_cursor(&mut self, mv: Move) {
        let h = self.list_height();
        if h == 0 {
            return;
        }
        let len = self.list_len();
        let c = match self.view {
            View::Overview => &mut self.overview,
            View::Explorer => &mut self.explorer.cursor,
            View::Files => &mut self.files.list.cursor,
            View::Search => &mut self.search.list.cursor,
            View::Selection => &mut self.selection.cursor,
            View::Artifacts => &mut self.artifacts.cursor,
            View::Review => &mut self.review.cursor,
        };
        let previous = c.index;
        c.apply(mv, len, h);
        if self.view == View::Review && previous != c.index {
            self.review.contextual = None;
            self.review.observation = 0;
            self.review.scroll = 0;
        }
    }

    /// Rows in the current view's list.
    pub fn list_len(&self) -> usize {
        match self.view {
            View::Overview => self.data.as_ref().map_or(0, |d| d.rows.len()),
            View::Explorer => self.explorer.listing.as_ref().map_or(0, |l| l.rows.len()),
            View::Files => self.files.list.rows.as_ref().map_or(0, |r| r.rows.len()),
            View::Search => self.search.list.rows.as_ref().map_or(0, |r| r.rows.len()),
            View::Selection => self.selection.rows.len(),
            View::Artifacts => self.artifacts.rows.len(),
            View::Review => self.review.len(),
        }
    }

    pub(super) fn clamp_all(&mut self) {
        use super::views::list_rows_for;

        let n = self.data.as_ref().map_or(0, |d| d.rows.len());
        self.overview.clamp(n, list_rows_for(self, View::Overview));
        let n = self.explorer.listing.as_ref().map_or(0, |l| l.rows.len());
        self.explorer
            .cursor
            .clamp(n, list_rows_for(self, View::Explorer));
        let n = self.files.list.rows.as_ref().map_or(0, |r| r.rows.len());
        self.files
            .list
            .cursor
            .clamp(n, list_rows_for(self, View::Files));
        let n = self.search.list.rows.as_ref().map_or(0, |r| r.rows.len());
        self.search
            .list
            .cursor
            .clamp(n, list_rows_for(self, View::Search));
        let n = self.selection.rows.len();
        self.selection
            .cursor
            .clamp(n, list_rows_for(self, View::Selection));
        let n = self.artifacts.rows.len();
        self.artifacts
            .cursor
            .clamp(n, list_rows_for(self, View::Artifacts));
    }

    /// The entry under the cursor in the current view.
    pub fn highlighted(&self) -> Option<NodeId> {
        match self.view {
            View::Review => None,
            View::Overview => self
                .data
                .as_ref()
                .and_then(|d| d.rows.get(self.overview.index))
                .and_then(|r| r.node),
            View::Explorer => self.explorer_row(),
            View::Files => self
                .files
                .list
                .rows
                .as_ref()
                .and_then(|r| r.rows.get(self.files.list.cursor.index).copied()),
            View::Search => self
                .search
                .list
                .rows
                .as_ref()
                .and_then(|r| r.rows.get(self.search.list.cursor.index).copied()),
            View::Selection => self
                .selection
                .rows
                .get(self.selection.cursor.index)
                .copied(),
            View::Artifacts => {
                let an = self.analysis()?;
                match self.artifacts.rows.get(self.artifacts.cursor.index)? {
                    ArtRow::Root(i) => Some(an.summary.artifacts()[*i as usize].node),
                    ArtRow::Dir(i) => Some(an.unclassified[*i as usize].node),
                    ArtRow::Group(_) | ArtRow::Unclassified => None,
                }
            }
        }
    }

    pub(super) fn explorer_row(&self) -> Option<NodeId> {
        self.explorer
            .listing
            .as_ref()
            .and_then(|l| l.rows.get(self.explorer.cursor.index).copied())
    }

    fn open_overview_row(&mut self) {
        let Some(d) = self.data.as_ref() else { return };
        let Some(row) = d.rows.get(self.overview.index) else {
            return;
        };
        let Some(n) = row.node else {
            self.message = Some("This location has no scanned entry".into());
            return;
        };
        let idx = self.overview.index;
        if d.result.node(n).is_dir() || d.result.node(n).child_count() > 0 {
            self.explorer.root_row = Some(idx);
            self.open_dir(n);
            self.view = View::Explorer;
        } else {
            self.toggle_details();
        }
    }

    fn open_highlighted(&mut self) {
        let Some(id) = self.explorer_row() else {
            return;
        };
        let Some(res) = self.result().cloned() else {
            return;
        };
        let n = res.node(id);
        if n.is_dir() && n.child_count() > 0 {
            self.open_dir(id);
        } else if n.is_dir() {
            self.message = Some(match n.state() {
                crate::storage::State::Scanned if self.provisional() => {
                    "No children in the previous scan".into()
                }
                crate::storage::State::Scanned => "Empty directory".into(),
                s => format!("Directory not read ({})", state_label(s)),
            });
        } else {
            self.toggle_details();
        }
    }

    /// Shows directory `dir`, remembering where the cursor was.
    pub fn open_dir(&mut self, dir: NodeId) {
        if let (Some(cur), Some(row)) = (self.explorer.dir, self.explorer_row()) {
            self.explorer.memory.insert(cur, row);
        }
        self.explorer.dir = Some(dir);
        self.explorer.restore = None;
        self.explorer.cursor = Cursor::default();
        if !self.query.is_empty() {
            self.query.clear();
        }
        self.refresh_listing();
        if let Some(m) = self.explorer.memory.get(&dir).copied() {
            self.highlight(m);
        }
    }

    fn parent(&mut self) {
        let Some(dir) = self.explorer.dir else { return };
        let Some(res) = self.result().cloned() else {
            return;
        };
        match res.node(dir).parent() {
            Some(p) => {
                self.open_dir(p);
                self.highlight(dir);
            }
            None => {
                // A tree root: back to the overview, on this root's row.
                if let Some(row) = self.explorer_row() {
                    self.explorer.memory.insert(dir, row);
                }
                self.view = View::Overview;
                if let Some(i) = self
                    .data
                    .as_ref()
                    .and_then(|d| d.rows.iter().position(|r| r.node == Some(dir)))
                {
                    let (len, h) = (self.list_len(), self.list_height());
                    self.overview.set(i, len, h);
                }
            }
        }
    }

    fn next_root(&mut self, forward: bool) {
        let Some(d) = self.data.as_ref() else { return };
        let candidates: Vec<(usize, NodeId)> = d
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| {
                r.node
                    .filter(|n| d.result.node(*n).is_dir())
                    .map(|n| (i, n))
            })
            .collect();
        if candidates.is_empty() {
            return;
        }
        let cur = self.explorer.root_row.unwrap_or(0);
        let pos = candidates.iter().position(|(i, _)| *i == cur);
        let next = match (pos, forward) {
            (Some(p), true) => (p + 1) % candidates.len(),
            (Some(p), false) => (p + candidates.len() - 1) % candidates.len(),
            (None, _) => 0,
        };
        let (i, n) = candidates[next];
        self.explorer.root_row = Some(i);
        self.open_dir(n);
        let (len, h) = (
            self.data.as_ref().map_or(0, |d| d.rows.len()),
            super::views::list_rows_for(self, View::Overview),
        );
        self.overview.set(i, len, h);
    }

    /// Puts the explorer cursor on `id` if it is listed.
    pub(super) fn highlight(&mut self, id: NodeId) {
        if self.explorer.listing.is_none() && self.needs_tree(View::Explorer) {
            self.explorer.restore = Some(PendingRow {
                id,
                reveal_if: None,
            });
            return;
        }

        let h = super::views::list_rows_for(self, View::Explorer);
        if let Some(l) = self.explorer.listing.as_ref()
            && let Some(i) = l.position(id)
        {
            let len = l.rows.len();
            self.explorer.cursor.set(i, len, h);
        }
    }

    /// Rebuilds the explorer listing if anything it depends on changed,
    /// keeping the cursor on the same entry.
    pub fn refresh_listing(&mut self) {
        self.sync_tree_times();
        let (Some(d), Some(dir)) = (self.data.as_ref(), self.explorer.dir) else {
            return;
        };

        let tree = if self.needs_tree(View::Explorer) {
            let Some(times) = d.tree.ready() else {
                if let Some(old) = self.explorer.listing.take()
                    && old.key.dir == dir
                {
                    self.explorer.restore =
                        old.rows
                            .get(self.explorer.cursor.index)
                            .map(|&id| PendingRow {
                                id,
                                reveal_if: None,
                            });
                }

                return;
            };

            Some(times.clone())
        } else {
            None
        };

        let key = ListingKey {
            tree,
            generation: d.generation,
            dir,
            measure: self.measure,
            sort: self.sort,
            filter: self.filter.clone(),
            query: self.query.clone(),
            classified: d.analysis.ready().is_some(),
        };
        if self.explorer.listing.as_ref().is_some_and(|l| l.key == key) {
            return;
        }

        let restore = self.explorer.restore.take();
        let keep = restore.as_ref().map(|r| r.id).or_else(|| {
            self.explorer_row().filter(|_| {
                self.explorer
                    .listing
                    .as_ref()
                    .is_some_and(|l| l.key.dir == dir)
            })
        });
        let listing = Listing::projected(
            &d.result,
            key,
            d.analysis.ready().map(|a| &a.classification),
            &d.projection,
        );
        self.explorer.listing = Some(listing);

        if let Some(PendingRow {
            id,
            reveal_if: Some(filter),
        }) = restore
            && self.filter == filter
            && self.query.is_empty()
        {
            self.reveal(id);
            return;
        }

        let h = super::views::list_rows_for(self, View::Explorer);
        let len = self.list_len_explorer();
        match keep.and_then(|id| self.explorer.listing.as_ref().and_then(|l| l.position(id))) {
            Some(i) => self.explorer.cursor.set(i, len, h),
            None => self.explorer.cursor.clamp(len, h),
        }
    }

    fn list_len_explorer(&self) -> usize {
        self.explorer.listing.as_ref().map_or(0, |l| l.rows.len())
    }

    /// Opens the explorer at the directory containing `id`, highlighting it
    /// (clearing filters that would hide it).
    pub fn goto(&mut self, id: NodeId) {
        let Some(res) = self.result().cloned() else {
            return;
        };
        let (dir, target) = match res.node(id).parent() {
            Some(p) => (p, Some(id)),
            None => (id, None),
        };
        self.view = View::Explorer;
        self.root_row_for(dir);
        self.open_dir(dir);
        if let Some(id) = target {
            self.reveal(id);
        }
    }

    fn reveal(&mut self, id: NodeId) {
        let Some(listing) = &self.explorer.listing else {
            self.explorer.restore = Some(PendingRow {
                id,
                reveal_if: Some(self.filter.clone()),
            });
            return;
        };

        if listing.position(id).is_none() {
            self.filter = Filter::default();
            self.query.clear();
            self.refresh_listing();
            self.message = Some("Filters cleared to show the entry".into());
        }

        self.highlight(id);
    }

    pub(super) fn root_row_for(&mut self, dir: NodeId) {
        let Some(d) = self.data.as_ref() else { return };
        let res = &d.result;
        let mut cur = Some(dir);
        while let Some(n) = cur {
            if let Some(i) = d.rows.iter().position(|r| r.node == Some(n)) {
                self.explorer.root_row = Some(i);
                return;
            }
            cur = res.node(n).parent();
        }
    }

    fn goto_highlighted(&mut self) {
        if let Some(id) = self.highlighted() {
            self.goto(id);
        }
    }

    fn toggle_details(&mut self) {
        if self.inspected().is_none() {
            return;
        }
        if self.details_as_panel() {
            self.details = !self.details;
            self.details_focus = false;
        } else {
            self.mode = Mode::Details;
        }
    }

    /// Opens the details (if needed) with the keyboard on them, to scroll.
    fn focus_details(&mut self) {
        if self.inspected().is_none() {
            return;
        }
        if self.details_as_panel() {
            self.details = true;
            self.details_focus = true;
        } else {
            self.mode = Mode::Details;
        }
    }

    fn measure_changed(&mut self) {
        self.refresh_listing();
        self.rebuild_artifacts();
        if let Some(d) = self.data.as_ref() {
            let rows = sort_rows(&d.result, d.rows.clone(), self.measure, &d.projection);
            if let Some(d) = self.data.as_mut() {
                d.rows = rows;
            }
        }
        if self.files.list.rows.is_some() || self.files.list.pending.is_some() {
            self.run_files();
        }
        if self.search.list.rows.is_some() || self.search.list.pending.is_some() {
            self.run_search();
        }
    }

    // ------------------------------------------------------------ queries

    pub(super) fn query(&mut self, spec: Spec) -> Option<u64> {
        if self.queries_lost {
            self.message = Some(format!("Error: {QUERIES_LOST}"));
            return None;
        }
        self.submit(spec)
    }

    /// Asks the query thread to classify the current result. Quiet when the
    /// thread is gone: the explorer then simply has no labels.
    pub(super) fn start_analysis(&mut self) {
        let Some(d) = self.data.as_ref() else { return };
        let spec = Spec::Classify(ClassifySpec {
            locations: d.locations.clone(),
        });
        let id = if self.queries_lost {
            None
        } else {
            self.submit(spec)
        };
        if let Some(d) = self.data.as_mut() {
            d.analysis = match id {
                Some(id) => AnalysisState::Pending(Some(id)),
                None => AnalysisState::Failed(QUERIES_LOST.to_string()),
            };
        }
    }

    fn analysis_pending(&self) -> Option<u64> {
        match self.data.as_ref().map(|d| &d.analysis) {
            Some(AnalysisState::Pending(id)) => *id,
            _ => None,
        }
    }

    /// Labels appeared (or will never appear): rebuild what shows them.
    fn analysis_changed(&mut self) {
        self.review_analysis_changed();
        self.refresh_listing();
        self.rebuild_artifacts();
        self.clamp_all();
    }

    /// Rebuilds the rows of the artifacts view from the analysis.
    pub fn rebuild_artifacts(&mut self) {
        let Some(an) = self.data.as_ref().and_then(|d| d.analysis.ready().cloned()) else {
            self.artifacts.rows.clear();
            self.artifacts.groups.clear();
            return;
        };
        let m = self.measure;
        let a = &mut self.artifacts;
        let sum = &an.summary;
        a.attributed.clear();
        match a.mode {
            ArtMode::Groups => {
                a.groups = sum.groups(a.group_by);
                a.rows = (0..a.groups.len()).map(ArtRow::Group).collect();
                if sum.unclassified().entries > 0 {
                    a.rows.push(ArtRow::Unclassified);
                }
            }
            ArtMode::Roots => {
                // The providers of the focused group's exclusive figure
                // (entry-oriented: a recognized root contributes its inherited
                // entries to the inferred group), largest contribution first,
                // ties in walk order.
                let mut c: Vec<Contribution> = match a.focus {
                    Some(k) => sum.contributors(k, &Selector::default()),
                    None => Vec::new(),
                };
                c.sort_by_key(|x| std::cmp::Reverse(acc_measure(m, &x.attributed)));
                a.rows = c.iter().map(|x| ArtRow::Root(x.root)).collect();
                a.attributed = c.into_iter().map(|x| x.attributed).collect();
            }
            ArtMode::Unclassified => {
                a.rows = (0..an.unclassified.len())
                    .map(|i| ArtRow::Dir(u32::try_from(i).unwrap_or(u32::MAX)))
                    .collect();
            }
        }
        let (h, n) = (
            super::views::list_rows_for(self, View::Artifacts),
            self.artifacts.rows.len(),
        );
        self.artifacts.cursor.clamp(n, h);
    }

    fn artifacts_enter(&mut self) {
        let row = self
            .artifacts
            .rows
            .get(self.artifacts.cursor.index)
            .copied();
        match row {
            Some(ArtRow::Group(i)) => {
                let by = self.artifacts.group_by;
                if let Some(f) = self.artifacts.groups.get(i).map(|g| g.id) {
                    debug_assert_eq!(f.group_by(), by);
                    self.artifacts.focus = Some(f);
                    self.artifacts.mode = ArtMode::Roots;
                    self.artifacts.cursor = Cursor::default();
                    self.rebuild_artifacts();
                }
            }
            Some(ArtRow::Unclassified) => {
                self.artifacts.mode = ArtMode::Unclassified;
                self.artifacts.cursor = Cursor::default();
                self.rebuild_artifacts();
            }
            Some(ArtRow::Root(_) | ArtRow::Dir(_)) => self.goto_highlighted(),
            None => {}
        }
    }

    fn artifacts_back(&mut self) -> bool {
        if self.artifacts.mode == ArtMode::Groups {
            return false;
        }
        self.artifacts.mode = ArtMode::Groups;
        self.artifacts.focus = None;
        self.artifacts.cursor = Cursor::default();
        self.rebuild_artifacts();
        true
    }

    /// The analysis of the current result, once it exists.
    pub fn analysis(&self) -> Option<&Arc<Analysis>> {
        self.data.as_ref().and_then(|d| d.analysis.ready())
    }

    fn submit(&mut self, spec: Spec) -> Option<u64> {
        let d = self.data.as_ref()?;
        self.next_query += 1;
        let id = self.next_query;
        self.effects.push(Effect::Query(Query {
            id,
            generation: d.generation,
            result: d.result.clone(),
            projection: d.projection.clone(),
            spec,
        }));
        Some(id)
    }

    pub fn run_files(&mut self) {
        let spec = FilesSpec {
            min_size: self.files.min_size,
            measure: self.measure,
            sort: self.files.sort,
            text: self.files.text.clone(),
        };
        self.files.list.pending = self.query(Spec::Files(spec));
    }

    pub(super) fn set_search_age(&mut self, age: AgeFilter) {
        if age == self.search.age {
            return;
        }

        // An invalid >SIZE token prevents a replacement query. Keep the
        // last valid bounds and results together until it is corrected.
        if self.search.error.is_some() {
            self.message = Some("Fix the >SIZE token before changing age".into());
            return;
        }

        // The previous answer must never appear under the new bounds.
        self.search.age = age;
        self.search.list.reset_for(Some);
        self.run_search();
    }

    pub fn run_search(&mut self) {
        let (text, min) = match split_size_token(&self.search.input) {
            Ok(v) => v,
            Err(e) => {
                self.search.error = Some(e);
                return;
            }
        };
        self.search.error = None;
        self.search.min_size = min;
        self.sync_tree_times();

        if text.is_empty()
            && min == 0
            && self.search.kind == TypeFilter::All
            && self.search.age == AgeFilter::default()
        {
            self.effects.push(Effect::CancelQuery(QueryKind::Search));
            self.search.list = QueryList::default();
            return;
        }

        let tree = if self.needs_tree(View::Search) {
            let Some(times) = self.data.as_ref().and_then(|d| d.tree.ready()) else {
                self.effects.push(Effect::CancelQuery(QueryKind::Search));
                self.search.list.reset_for(Some);
                return;
            };

            Some(times.clone())
        } else {
            None
        };

        let spec = SearchSpec {
            tree,
            age: self.search.age,
            text,
            by_path: self.search.by_path,
            kind: self.search.kind,
            min_size: min,
            measure: self.measure,
            sort: self.search.sort,
        };
        self.search.list.pending = self.query(Spec::Search(spec));
    }

    // ---------------------------------------------------------- selection

    fn toggle_selected(&mut self) {
        let Some(id) = self.highlighted() else { return };
        if !self.selection.set.remove(&id) {
            self.selection.set.insert(id);
        }
        self.selection_changed();
        if self.view == View::Explorer {
            self.move_cursor(Move::Down);
        }
    }

    /// Whether `id` is explicitly selected.
    pub fn is_selected(&self, id: NodeId) -> bool {
        self.selection.set.contains(&id)
    }

    /// The selected ancestor that includes `id`, if any.
    pub fn selected_ancestor(&self, id: NodeId) -> Option<NodeId> {
        if self.selection.set.is_empty() {
            return None;
        }
        let res = self.result()?;
        locate::ancestors(res, id).find(|&p| self.is_selected(p))
    }

    /// Show a count only on folders outside the selection itself.
    pub(super) fn partial_selection(&self, id: NodeId) -> Option<usize> {
        let &count = self.selection.selected_below.get(&id)?;
        (!self.is_selected(id) && self.selected_ancestor(id).is_none()).then_some(count)
    }

    /// Recomputes the selection list, synchronous totals and requests the
    /// selection-local accounting.
    pub(super) fn selection_changed(&mut self) {
        self.sweep.revision += 1;
        self.discard_preview();
        let Some(res) = self.result().cloned() else {
            return;
        };
        // Use the scan's parent links, independent of visible rows, filters
        // and hard-link peers. Count nested marks just like the status line.
        self.selection.selected_below.clear();
        let mut rows = Vec::with_capacity(self.selection.set.len());
        for &id in &self.selection.set {
            rows.push((locate::path_of(&res, id), id));
            for p in locate::ancestors(&res, id) {
                *self.selection.selected_below.entry(p).or_default() += 1;
            }
        }
        rows.sort();
        self.selection.rows = rows.into_iter().map(|(_, id)| id).collect();
        // Only clearing or unmarking everything below a split folder ends
        // its protection.
        let below = &self.selection.selected_below;
        self.selection.split_roots.retain(|r| below.contains_key(r));
        let effective: Vec<NodeId> = self
            .selection
            .rows
            .iter()
            .copied()
            .filter(|id| self.selected_ancestor(*id).is_none())
            .collect();
        let mut t = SelectionTotals {
            selected: self.selection.set.len(),
            nested: self.selection.set.len() - effective.len(),
            ..SelectionTotals::default()
        };
        let Some(d) = self.data.as_ref() else { return };
        for id in &effective {
            let entry = res.node(*id);
            let st = d.projection.stats(&entry);
            t.unknown |= d.projection.unknown(Some(*id)) || entry.state().skipped();
            t.logical = t.logical.saturating_add(st.logical);
            t.allocated = t.allocated.saturating_add(st.allocated);
            t.lower_bound |= !st.complete();
        }
        self.selection.totals = t;
        self.selection.local = None;
        if effective.is_empty() {
            self.selection.pending = None;
            self.effects.push(Effect::CancelQuery(QueryKind::Selection));
        } else {
            self.selection.pending =
                self.query(Spec::Selection(SelectionSpec { roots: effective }));
        }
        let (len, h) = (
            self.selection.rows.len(),
            super::views::list_rows_for(self, View::Selection),
        );
        self.selection.cursor.clamp(len, h);
    }

    // ------------------------------------------------------------- rescan

    pub(super) fn request_rescan(&mut self, r: Arc<ScanRequest>) {
        if self.scanner_lost || (self.selection.set.is_empty() && self.review.selected() == 0) {
            self.rescan(r);
        } else {
            self.mode = Mode::Confirm(Confirm::Rescan(Arc::new(ScanRequestEq((*r).clone()))));
        }
    }

    fn rescan(&mut self, r: Arc<ScanRequest>) {
        if self.scanner_lost {
            self.message =
                Some("Error: the scanner stopped unexpectedly; rescans are unavailable".into());
            return;
        }

        self.start_scan(r, None);
    }

    fn rescan_highlighted(&mut self) {
        let Some(data) = &self.data else { return };
        let res = &data.result;

        let target = match self.highlighted() {
            Some(id) if res.node(id).is_dir() => Some(id),
            _ => self.explorer.dir.filter(|_| self.view == View::Explorer),
        };
        let Some(id) = target else {
            self.message = Some("Highlight a directory to rescan it".into());
            return;
        };
        let p = PathBuf::from(OsString::from_vec(locate::path_of(res, id)));
        let mut req = (*data.request).clone();
        req.scope = Scope::Paths(vec![p]);
        self.request_rescan(Arc::new(req));
    }
}

impl FilesState {
    fn text_threshold_input(&self) -> String {
        match &self.text_input {
            Some(t) => t.clone(),
            None => String::new(),
        }
    }
}

/// `>SIZE` tokens set a minimum size; the rest is the query text.
pub fn split_size_token(input: &str) -> Result<(String, u64), String> {
    let mut min = 0;
    let mut words = Vec::new();
    for w in input.split(' ') {
        if let Some(s) = w.strip_prefix('>')
            && !s.is_empty()
        {
            min = parse_size(s)?;
        } else {
            words.push(w);
        }
    }
    Ok((words.join(" ").trim().to_string(), min))
}

pub(super) fn parse_threshold(t: &str) -> Result<u64, String> {
    if t.trim().is_empty() {
        Ok(0)
    } else {
        parse_size(t)
    }
}

pub fn state_label(s: crate::storage::State) -> &'static str {
    use crate::storage::State;
    match s {
        State::Scanned => "scanned",
        State::Unreadable => "unreadable",
        State::NotScanned => "not scanned",
        State::Excluded => "excluded",
        State::OtherFs => "other filesystem",
        State::AlreadyVisited => "already visited",
    }
}

fn build_loaded(
    generation: u64,
    result: Arc<ScanResult>,
    labels: Arc<Vec<RootLabel>>,
    request: Arc<ScanRequest>,
    locations: Arc<RegistryContext>,
    measure: Measure,
) -> Loaded {
    let defaults = request.scope == Scope::Defaults;
    let roots = result.roots();
    let mut rows = Vec::new();
    let mut not_present = Vec::new();
    for (i, r) in roots.iter().enumerate() {
        if defaults && r.status == RootStatus::Missing {
            not_present.push(
                labels
                    .get(i)
                    .map(|l| l.id.clone())
                    .unwrap_or_else(|| text::display(r.requested.as_os_str().as_bytes())),
            );
            continue;
        }
        let via = match r.status {
            RootStatus::Covered | RootStatus::Duplicate => r.node.and_then(|n| {
                // The root that owns the tree holding the entry.
                let mut top = n;
                while let Some(p) = result.node(top).parent() {
                    top = p;
                }
                roots.iter().enumerate().find_map(|(j, o)| {
                    (j != i && o.status == RootStatus::Scanned && o.node == Some(top)).then_some(j)
                })
            }),
            _ => None,
        };
        rows.push(OverviewRow {
            root: i,
            node: r.node,
            status: r.status,
            via,
        });
    }
    let projection = Projection::default();
    let rows = sort_rows(&result, rows, measure, &projection);
    Loaded {
        projection,
        generation,
        result,
        labels,
        request,
        volumes: None,
        rows,
        not_present,
        locations,
        analysis: AnalysisState::Pending(None),
        tree: tree_time::State::Idle,
    }
}

/// Overview order: independent roots by size, then covered and duplicate
/// roots (whose bytes are already inside another root), then the rest;
/// request order breaks ties.
fn sort_rows(
    res: &ScanResult,
    mut rows: Vec<OverviewRow>,
    m: Measure,
    projection: &Projection,
) -> Vec<OverviewRow> {
    let group = |r: &OverviewRow| match r.status {
        RootStatus::Scanned | RootStatus::Inaccessible | RootStatus::NotScanned => 0,
        RootStatus::Covered | RootStatus::Duplicate => 1,
        RootStatus::Missing => 2,
    };
    rows.sort_by(|a, b| {
        let va = a.node.map_or(0, |n| m.of(&projection.stats(&res.node(n))));
        let vb = b.node.map_or(0, |n| m.of(&projection.stats(&res.node(n))));
        group(a)
            .cmp(&group(b))
            .then(vb.cmp(&va))
            .then(a.root.cmp(&b.root))
    });
    rows
}

/// The sort key names shown in help.
pub fn sort_keys() -> [SortKey; 6] {
    [
        SortKey::Size,
        SortKey::Name,
        SortKey::Modified,
        SortKey::TreeModified,
        SortKey::Entries,
        SortKey::Kind,
    ]
}

#[cfg(test)]
mod tests {
    //! Pure state-machine tests: results are fed as driver events, effects
    //! are inspected instead of executed (no threads besides the scan that
    //! builds the fixture).
    use super::*;
    use crate::scanner::{Engine, Exclude, ScanOptions};
    use crate::testkit::MemFs;

    fn result() -> Arc<ScanResult> {
        let fs = MemFs::new();
        fs.mkdir_all("/r/d")
            .file("/r/d/big", 5_000_000, 5_001_216)
            .file("/r/small", 10, 4096)
            .file("/r/.dot", 10, 4096);
        let e = Arc::new(Engine::new(fs, 1));
        Arc::new(
            e.spawn_scan(ScanOptions::new(vec!["/r".into()]))
                .join()
                .unwrap(),
        )
    }

    fn app() -> App {
        let cfg = Config {
            request: ScanRequest {
                scope: Scope::Paths(vec!["/r".into()]),
                exclude: Exclude::default(),
                exclude_raw: Vec::new(),
                cross_devices: false,
                probe: false,
            },
            measure: Measure::Allocated,
            min_size: 0,
            home: "/home/u".into(),
            age: Default::default(),
            sort: Default::default(),
            theme: crate::tui::Theme::Mono,
            platform: crate::platform::Platform::Darwin,
        };
        let mut a = App::new(cfg, Instant::now());
        a.update(Msg::Resize(100, 30), Instant::now());
        a.start();
        let effects = a.take_effects();
        assert!(matches!(
            effects.as_slice(),
            [Effect::Start { generation: 1, .. }]
        ));
        a.update(
            Msg::Driver(DriverEvent::Finished {
                generation: 1,
                result: result(),
                labels: Arc::new(Vec::new()),
                locations: Default::default(),
            }),
            Instant::now(),
        );
        a.take_effects();
        a
    }

    fn key(a: &mut App, c: KeyCode) {
        a.update(
            Msg::Key(KeyEvent::new(c, KeyModifiers::NONE)),
            Instant::now(),
        );
    }

    fn names(a: &App) -> Vec<String> {
        let r = a.result().unwrap().clone();
        a.explorer
            .listing
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .map(|id| r.node(*id).name().to_string_lossy().into_owned())
            .collect()
    }

    /// An analysis is installed only for the result it was computed from,
    /// whatever generation number the answer carries (Task 4a, F2).
    #[test]
    fn an_analysis_of_another_result_is_never_installed() {
        use crate::tui::query::{AnalysisHandle, Answer, Output};
        for own in [false, true] {
            let mut a = app();
            let id = a.analysis_pending().expect("classification requested");
            let res = if own {
                a.result().unwrap().clone()
            } else {
                // The same filesystem scanned again: same entries, same
                // paths, same generation, another result.
                result()
            };
            let an = crate::classify::Analysis::compute(&res, &Default::default(), 1, &|| false)
                .unwrap();
            a.update(
                Msg::Answer(Answer {
                    id,
                    generation: 1,
                    output: Output::Classified(AnalysisHandle(Arc::new(an))),
                }),
                Instant::now(),
            );
            let state = &a.data.as_ref().unwrap().analysis;
            if own {
                assert!(state.ready().is_some(), "{state:?}");
            } else {
                assert!(matches!(state, AnalysisState::Failed(_)), "{state:?}");
            }
        }
    }

    #[test]
    fn first_result_opens_the_single_directory() {
        let a = app();
        assert_eq!(a.phase, Phase::Browsing);
        assert_eq!(a.view, View::Explorer);
        assert_eq!(names(&a), ["d", ".dot", "small"]);
    }

    #[test]
    fn filter_form_captures_text_and_never_changes_totals() {
        let mut a = app();
        let total = *a.result().unwrap().totals();
        key(&mut a, KeyCode::Char('f'));
        for c in "1MBq".chars() {
            key(&mut a, KeyCode::Char(c));
        }
        // "1MBq" does not parse: error shown, last valid value kept, no quit.
        assert!(a.exit.is_none());
        assert!(matches!(&a.mode, Mode::Filter(form) if form.error.is_some()));
        key(&mut a, KeyCode::Backspace);
        assert!(matches!(&a.mode, Mode::Filter(form) if form.error.is_none()));
        assert_eq!(a.filter.min_size, 1_000_000);
        assert_eq!(names(&a), ["d"]);
        // Type field: dirs → files.
        key(&mut a, KeyCode::Tab);
        key(&mut a, KeyCode::Char(' '));
        key(&mut a, KeyCode::Char(' '));
        assert_eq!(a.filter.kind, TypeFilter::Files);
        assert!(names(&a).is_empty());
        let hidden = a.explorer.listing.as_ref().unwrap().hidden;
        assert_eq!(hidden, 3);
        key(&mut a, KeyCode::Esc);
        assert_eq!(a.mode, Mode::Normal);
        key(&mut a, KeyCode::Char('c'));
        assert_eq!(names(&a).len(), 3);
        assert_eq!(*a.result().unwrap().totals(), total);
    }

    #[test]
    fn hide_dotfiles_and_measure_cycle() {
        let mut a = app();
        key(&mut a, KeyCode::Char('f'));
        key(&mut a, KeyCode::Down);
        key(&mut a, KeyCode::Down);
        key(&mut a, KeyCode::Enter);
        key(&mut a, KeyCode::Esc);
        assert_eq!(names(&a), ["d", "small"]);
        for want in [Measure::Logical, Measure::Unique, Measure::Allocated] {
            key(&mut a, KeyCode::Char('m'));
            assert_eq!(a.measure, want);
        }
    }

    #[test]
    fn details_are_a_modal_on_narrow_terminals_and_a_panel_on_wide_ones() {
        let mut a = app();
        key(&mut a, KeyCode::Char('i'));
        assert_eq!(a.mode, Mode::Details);
        key(&mut a, KeyCode::Char('j')); // does not move the list underneath
        assert_eq!(a.mode, Mode::Details);
        a.update(Msg::Resize(140, 40), Instant::now());
        assert_eq!(a.mode, Mode::Normal);
        assert!(a.details, "widening turns the modal into the panel");
        assert!(a.details_focus, "and keeps the keyboard on it");
        key(&mut a, KeyCode::Esc);
        assert!(
            a.details && !a.details_focus,
            "Esc returns focus to the list"
        );
        key(&mut a, KeyCode::Esc);
        assert!(!a.details);
        // I focuses (opening the panel); narrowing turns it into the modal.
        key(&mut a, KeyCode::Char('I'));
        assert!(a.details && a.details_focus);
        a.update(Msg::Resize(80, 24), Instant::now());
        assert_eq!(a.mode, Mode::Details);
        assert!(!a.details_focus);
    }

    #[test]
    fn help_and_confirm_modals_swallow_commands() {
        let mut a = app();
        key(&mut a, KeyCode::Char('?'));
        key(&mut a, KeyCode::Char('r'));
        key(&mut a, KeyCode::Char('m'));
        assert!(a.take_effects().is_empty(), "no rescan from help");
        assert_eq!(a.measure, Measure::Allocated);
        key(&mut a, KeyCode::Esc);
        key(&mut a, KeyCode::Char(' '));
        key(&mut a, KeyCode::Char('r'));
        assert!(matches!(a.mode, Mode::Confirm(Confirm::Rescan(_))));
        key(&mut a, KeyCode::Char('q'));
        assert!(a.exit.is_none(), "q answers the confirmation");
        assert!(
            a.take_effects()
                .iter()
                .all(|e| !matches!(e, Effect::Start { .. }))
        );
    }

    #[test]
    fn stale_answers_and_events_are_ignored() {
        let mut a = app();
        key(&mut a, KeyCode::Char('r'));
        assert_eq!(a.generation, 2);
        a.update(
            Msg::Driver(DriverEvent::Failed {
                generation: 1,
                message: "old".into(),
                interrupted: false,
            }),
            Instant::now(),
        );
        assert!(a.phase.scanning());
        a.update(
            Msg::Driver(DriverEvent::Failed {
                generation: 2,
                message: "boom".into(),
                interrupted: false,
            }),
            Instant::now(),
        );
        assert_eq!(a.phase, Phase::Browsing, "the previous result stays");
        assert!(a.message.as_deref().unwrap_or("").contains("boom"));
    }

    #[test]
    fn failure_without_a_result_is_a_failed_phase() {
        let mut a = App::new(app_config(), Instant::now());
        a.start();
        a.update(
            Msg::Driver(DriverEvent::Failed {
                generation: 1,
                message: "discovery interrupted".into(),
                interrupted: true,
            }),
            Instant::now(),
        );
        assert!(matches!(&a.phase, Phase::Failed(m) if m.contains("discovery interrupted")));
        key(&mut a, KeyCode::Char('r'));
        assert_eq!(a.generation, 2);
    }

    fn app_config() -> Config {
        Config {
            request: ScanRequest {
                scope: Scope::Defaults,
                exclude: Exclude::default(),
                exclude_raw: Vec::new(),
                cross_devices: false,
                probe: false,
            },
            measure: Measure::Logical,
            min_size: 0,
            home: "/home/u".into(),
            age: Default::default(),
            sort: Default::default(),
            theme: crate::tui::Theme::Terminal,
            platform: crate::platform::Platform::Darwin,
        }
    }

    #[test]
    fn size_tokens_in_search_input() {
        assert_eq!(split_size_token("foo").unwrap(), ("foo".into(), 0));
        assert_eq!(
            split_size_token("node_modules >100MB").unwrap(),
            ("node_modules".into(), 100_000_000)
        );
        assert_eq!(split_size_token(">1GiB").unwrap(), (String::new(), 1 << 30));
        assert!(split_size_token("x >lots").is_err());
        assert_eq!(split_size_token("a > b").unwrap().1, 0, "bare > is text");
    }
}
