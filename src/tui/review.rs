//! Read-only review state and queries. Selection authority stays in `plan`.
use super::app::{App, Cursor, Mode, View};
use super::query::{AnalysisHandle, Output, Query, QueryFailure, QueryKind, Spec};
use super::state::{Measure, contains_folded, fold};
use crate::plan::{
    CandidateId, DiagnosticSummary, Plan, PlanIdentity, Qualification, Selection, Status, Totals,
};
use crate::policy::{Effects, Impacts};
use crate::storage::{NodeId, ScanIdentity};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::sync::Arc;

/// Shown for `L` where the platform has no live observers.
pub(super) const NO_LIVE_INSPECTION: &str = "Live inspection is not available on this platform";

#[derive(Debug, Clone)]
pub struct PlanHandle(pub Arc<Plan<'static>>);
impl PartialEq for PlanHandle {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for PlanHandle {}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Preparation {
    #[default]
    NotPrepared,
    Preparing(Option<u64>),
    Available,
    Cancelled,
    Failed(String),
    Stale,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Category {
    #[default]
    Potential,
    Selected,
    Blocked,
    Other,
    All,
}
impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Self::Potential => "Potential",
            Self::Selected => "Selected",
            Self::Blocked => "Blocked",
            Self::Other => "Unsupported / Excluded",
            Self::All => "All observations",
        }
    }
    fn next(self) -> Self {
        match self {
            Self::Potential => Self::Selected,
            Self::Selected => Self::Blocked,
            Self::Blocked => Self::Other,
            Self::Other => Self::All,
            Self::All => Self::Potential,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReviewSort {
    #[default]
    Priority,
    Size,
    Path,
    Status,
}
impl ReviewSort {
    fn next(self) -> Self {
        match self {
            Self::Priority => Self::Size,
            Self::Size => Self::Path,
            Self::Path => Self::Status,
            Self::Status => Self::Priority,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Priority => "priority",
            Self::Size => "size",
            Self::Path => "path",
            Self::Status => "status",
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ListSpec {
    pub category: Category,
    pub measure: Measure,
    pub sort: ReviewSort,
    pub reverse: bool,
    pub text: String,
    pub min_size: u64,
    pub diagnostic: Option<DiagnosticSummary>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowsRequest {
    pub plan: PlanHandle,
    pub selection: Selection,
    pub revision: u64,
    pub spec: ListSpec,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountingRequest {
    pub plan: PlanHandle,
    pub selection: Selection,
    pub revision: u64,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewRows {
    pub plan: PlanIdentity,
    pub scan: ScanIdentity,
    pub revision: u64,
    pub rows: Vec<CandidateId>,
    pub spec: ListSpec,
    pub hidden_selected: usize,
}
/// The only candidate list readers use. A refresh owns its compatible
/// cached rows, and failure drops them with the request.
#[derive(Debug, Default)]
enum RowState {
    #[default]
    Unavailable,
    Refreshing {
        request: u64,
        cached: Option<ReviewRows>,
    },
    Available(ReviewRows),
    Failed(String),
}

impl RowState {
    fn presented(&self) -> Option<&ReviewRows> {
        match self {
            Self::Available(rows)
            | Self::Refreshing {
                cached: Some(rows), ..
            } => Some(rows),
            _ => None,
        }
    }

    fn into_presented(self) -> Option<ReviewRows> {
        match self {
            Self::Available(rows)
            | Self::Refreshing {
                cached: Some(rows), ..
            } => Some(rows),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewAccounting {
    pub plan: PlanIdentity,
    pub scan: ScanIdentity,
    pub revision: u64,
    pub totals: Totals,
    pub units: Vec<CandidateId>,
    pub effects: Effects,
    pub impacts: Impacts,
    pub qualifications: Vec<Qualification>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Candidates,
    Diagnostics,
    Summary,
}
#[derive(Debug, Clone)]
pub enum Input {
    Path,
    Minimum(String),
}
#[derive(Debug, Default)]
pub struct Review {
    pub preparation: Preparation,
    pub plan: Option<PlanHandle>,
    pub selection: Option<Selection>,
    pub revision: u64,
    pub active_live: Option<crate::qualify::Binding>,
    pub live_report: Option<Arc<crate::qualify::Report>>,
    pub live_status: Option<String>,
    pub historical: bool,
    pub cancelling_live: bool,
    pub spec: ListSpec,
    rows: RowState,
    pub accounting: Option<ReviewAccounting>,
    pub accounting_pending: Option<u64>,
    pub accounting_error: Option<String>,
    pub cursor: Cursor,
    pub page: Page,
    pub inspect: bool,
    pub focused: bool,
    pub scroll: usize,
    pub summary_scroll: usize,
    pub observation: usize,
    pub input: Option<Input>,
    pub clear_confirm: bool,
    pub detail_cache: Vec<String>,
    pub detail_key: Option<(CandidateId, usize, u16)>,
    pub summary_cache: Vec<String>,
    pub summary_key: Option<(u64, u16)>,
    /// Originating view and whether its narrow details modal was open.
    pub(super) origin: Option<(View, bool)>,
    pub contextual: Option<NodeId>,
}
impl Review {
    /// Retained presentation capacity, excluding plan, selection tree nodes,
    /// allocator overhead and transient background work.
    pub fn presentation_bytes(&self) -> usize {
        fn strings(v: &Vec<String>) -> usize {
            v.capacity() * std::mem::size_of::<String>()
                + v.iter().map(String::capacity).sum::<usize>()
        }
        strings(&self.detail_cache)
            + strings(&self.summary_cache)
            + self.spec.text.capacity()
            + self.presented_rows().map_or(0, |r| {
                r.rows.capacity() * std::mem::size_of::<CandidateId>() + r.spec.text.capacity()
            })
    }
    pub fn selected(&self) -> usize {
        self.selection.as_ref().map_or(0, Selection::len)
    }
    pub fn presented_rows(&self) -> Option<&ReviewRows> {
        self.rows.presented()
    }

    pub fn rows_pending(&self) -> Option<u64> {
        match self.rows {
            RowState::Refreshing { request, .. } => Some(request),
            _ => None,
        }
    }

    pub(super) fn rows_failure(&self) -> Option<&str> {
        match &self.rows {
            RowState::Failed(error) => Some(error),
            _ => None,
        }
    }

    pub(super) fn hidden_selected(&self) -> Option<usize> {
        self.presented_rows()
            .filter(|rows| rows.revision == self.revision)
            .map(|rows| rows.hidden_selected)
    }

    pub fn candidate(&self) -> Option<&crate::plan::Candidate> {
        if self.page != Page::Candidates {
            return None;
        }
        let id = self.presented_rows()?.rows.get(self.cursor.index)?;
        self.plan.as_ref()?.0.candidate(id).ok()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn len(&self) -> usize {
        match self.page {
            Page::Candidates => self.presented_rows().map_or(0, |r| r.rows.len()),
            Page::Diagnostics => self
                .plan
                .as_ref()
                .map_or(0, |p| p.0.diagnostic_summaries().len()),
            Page::Summary => 0,
        }
    }
    pub fn invalidate(&mut self) {
        let origin = self.origin.take();
        *self = Self {
            preparation: Preparation::Stale,
            origin,
            ..Self::default()
        };
    }
}

pub fn execute(q: &Query, stop: &dyn Fn() -> bool) -> Option<Output> {
    let failed = |e: crate::plan::Error| {
        if stop() {
            None
        } else {
            Some(Output::Failed(QueryFailure {
                kind: q.spec.kind(),
                message: e.to_string(),
            }))
        }
    };
    match &q.spec {
        Spec::PreparePlan(analysis) => {
            match Plan::build_shared(q.result.clone(), &analysis.0.classification, stop) {
                Ok(p) => Some(Output::Prepared(PlanHandle(Arc::new(p)))),
                Err(e) => failed(e),
            }
        }
        Spec::ReviewRows(request) => {
            let p = &request.plan.0;
            if p.scan_identity() != q.result.identity() {
                return failed(crate::plan::Error::ForeignClassification);
            }
            let spec = &request.spec;
            let needle = fold(&spec.text);
            let mut rows = Vec::new();
            for c in p.candidates() {
                if stop() {
                    return None;
                }
                let status = match spec.category {
                    Category::Potential => c.status() == Status::Potential,
                    Category::Selected => request.selection.contains(c.id()),
                    Category::Blocked => c.status() == Status::Blocked,
                    Category::Other => matches!(c.status(), Status::Unsupported | Status::Excluded),
                    Category::All => true,
                };
                let diagnostic = if let Some(d) = spec.diagnostic {
                    c.status() == d.status
                        && c.profile() == d.profile
                        && match c.diagnostic_reasons(stop) {
                            Ok(rs) => rs.iter().any(|(r, _)| *r == d.reason),
                            Err(e) => return failed(e),
                        }
                } else {
                    true
                };
                if status
                    && diagnostic
                    && contains_folded(c.path.as_os_str().as_encoded_bytes(), &needle)
                    && !(c.has_size_for_filter()
                        && c.single_observation()
                            .is_some_and(|v| spec.measure.of(&v.measured) < spec.min_size))
                {
                    rows.push(c);
                }
            }
            rows.sort_by(|a, b| {
                let order = match spec.sort {
                    ReviewSort::Priority => crate::report::plan::presentation_order(a, b),
                    ReviewSort::Size => b
                        .single_observation()
                        .map(|v| spec.measure.of(&v.measured))
                        .cmp(&a.single_observation().map(|v| spec.measure.of(&v.measured))),
                    ReviewSort::Path => a
                        .path
                        .as_os_str()
                        .as_encoded_bytes()
                        .cmp(b.path.as_os_str().as_encoded_bytes()),
                    ReviewSort::Status => a.status().cmp(&b.status()),
                }
                .then_with(|| a.id().number().cmp(&b.id().number()));
                if spec.reverse { order.reverse() } else { order }
            });
            if stop() {
                return None;
            }
            let hidden_selected = request.selection.len()
                - rows
                    .iter()
                    .filter(|c| request.selection.contains(c.id()))
                    .count();
            Some(Output::ReviewRows(Box::new(ReviewRows {
                plan: p.identity(),
                scan: p.scan_identity().clone(),
                revision: request.revision,
                rows: rows.into_iter().map(|c| c.id().clone()).collect(),
                hidden_selected,
                spec: spec.clone(),
            })))
        }
        Spec::ReviewAccounting(request) => {
            let p = &request.plan.0;
            if p.scan_identity() != q.result.identity() {
                return failed(crate::plan::Error::ForeignClassification);
            }
            let totals = match request.selection.totals(p, stop) {
                Ok(t) => t,
                Err(e) => return failed(e),
            };
            let mut units = Vec::with_capacity(totals.units);
            let mut effects = Effects::default();
            let mut impacts = Impacts::default();
            let mut qualifications = Vec::new();
            let ids = match request.selection.ids(p) {
                Ok(i) => i,
                Err(e) => return failed(e),
            };
            for id in ids {
                if stop() {
                    return None;
                }
                let c = match p.candidate(id) {
                    Ok(c) => c,
                    Err(e) => return failed(e),
                };
                units.push(id.clone());
                effects = effects.union(c.assessment().effects);
                impacts = impacts.union(c.assessment().impacts);
                qualifications.extend_from_slice(&c.qualifications);
            }
            qualifications.sort_by_key(|q| (q.requirement, q.state.as_str()));
            qualifications.dedup();
            Some(Output::ReviewAccounting(Box::new(ReviewAccounting {
                plan: p.identity(),
                scan: p.scan_identity().clone(),
                revision: request.revision,
                totals,
                units,
                effects,
                impacts,
                qualifications,
            })))
        }
        _ => None,
    }
}

impl App {
    pub(super) fn sync_review_details(&mut self) {
        use super::views::review::{build_details, build_summary, layout_for_app};

        let layout = layout_for_app(self);
        self.review
            .cursor
            .clamp(self.review.len(), layout.rows.height as usize);
        if self.review.candidate().is_none() {
            self.review.inspect = false;
            self.review.focused = false;
            self.review.detail_key = None;
            self.review.detail_cache.clear();
            self.review.observation = 0;
            self.review.scroll = 0;
        }
        if let Some(detail) = layout.details
            && let Some(candidate) = self.review.candidate()
        {
            let id = candidate.id().clone();
            if self.review.detail_key.as_ref().map(|k| &k.0) != Some(&id) {
                self.review.observation = 0;
                self.review.scroll = 0;
            }
            let key = Some((id, self.review.observation, detail.inner.width));
            if key != self.review.detail_key {
                self.review.detail_cache = build_details(self, detail.inner.width as usize);
                self.review.detail_key = key;
            }
            self.review.scroll = self.review.scroll.min(
                self.review
                    .detail_cache
                    .len()
                    .saturating_sub(detail.inner.height as usize),
            );
        }
        if self.review.page == Page::Summary && !layout.rows.is_empty() {
            let key = self
                .review
                .accounting
                .as_ref()
                .map(|a| (a.revision, layout.rows.width));
            if self.review.summary_key != key {
                self.review.summary_cache = build_summary(self, layout.rows.width as usize);
                self.review.summary_key = key;
            }
            self.review.summary_scroll = self.review.summary_scroll.min(
                self.review
                    .summary_cache
                    .len()
                    .saturating_sub(layout.rows.height as usize),
            );
        }
    }

    fn review_highlight_visible(&self) -> bool {
        let rows = super::views::review::layout_for_app(self).rows;
        let cursor = self.review.cursor;
        !rows.is_empty()
            && cursor.index < self.review.len()
            && cursor.index.saturating_sub(cursor.offset) < rows.height as usize
            && cursor.index >= cursor.offset
    }

    pub(super) fn enter_review(&mut self, contextual: bool) {
        if self.switching.is_some() {
            return;
        }

        if self.provisional() {
            self.message = Some("Review needs a fresh scan".into());
            return;
        }
        if self.data.is_none() {
            return;
        }
        if self.view != View::Review {
            self.review.origin = Some((self.view, self.mode == Mode::Details));
            if contextual {
                self.review.contextual = self.highlighted();
                self.review.page = Page::Candidates;
            }
            self.mode = Mode::Normal;
            self.view = View::Review;
        }
        self.prepare_review();
        self.focus_review_context();
    }
    pub(super) fn prepare_review(&mut self) {
        if matches!(
            self.review.preparation,
            Preparation::Available | Preparation::Preparing(Some(_))
        ) {
            return;
        }
        if self.phase.scanning() {
            self.message = Some("Finish or cancel the rescan before preparing review".into());
            return;
        }
        if let Some(analysis) = self.analysis().cloned() {
            let id = self.query(Spec::PreparePlan(AnalysisHandle(analysis)));
            self.review.preparation = match id {
                Some(id) => Preparation::Preparing(Some(id)),
                None => Preparation::Failed("Background queries unavailable".into()),
            };
        } else {
            self.review.preparation = Preparation::Preparing(None);
            if self
                .data
                .as_ref()
                .is_some_and(|d| matches!(d.analysis, super::app::AnalysisState::Failed(_)))
            {
                self.start_analysis();
            }
            if self.queries_lost {
                self.review.preparation = Preparation::Failed("Classification unavailable".into());
            }
        }
    }
    pub(super) fn review_analysis_changed(&mut self) {
        if self.review.preparation != Preparation::Preparing(None) {
            return;
        }
        if let Some(super::app::AnalysisState::Failed(e)) = self.data.as_ref().map(|d| &d.analysis)
        {
            self.review.preparation = Preparation::Failed(e.clone());
        } else {
            self.prepare_review();
        }
    }
    fn focus_review_context(&mut self) {
        if self.view != View::Review || self.review.page != Page::Candidates {
            return;
        }
        let (Some(node), Some(plan)) = (self.review.contextual, self.review.plan.as_ref()) else {
            return;
        };
        let id = plan
            .0
            .candidates()
            .iter()
            .find(|c| c.observations().any(|o| o.assessment.node == node))
            .map(|c| c.id().clone());
        if let Some(id) = id {
            if let Some(rows) = self.review.presented_rows()
                && let Some(i) = rows.rows.iter().position(|row| row == &id)
            {
                let (len, height) = (rows.rows.len(), self.list_height());
                self.review.cursor.set(i, len, height);
                self.review.contextual = None;
                self.review.inspect = true;
                self.review.focused = true;
            } else if self.review.spec
                != (ListSpec {
                    category: Category::All,
                    ..ListSpec::default()
                })
            {
                self.review.spec = ListSpec {
                    category: Category::All,
                    ..ListSpec::default()
                };
                self.run_review_rows();
            }
        } else {
            self.review.contextual = None;
            self.message = Some(
                "This entry has no independent planner candidate; no enclosing unit was selected"
                    .into(),
            );
        }
    }
    pub(super) fn run_review_rows(&mut self) {
        let (Some(plan), Some(selection)) =
            (self.review.plan.clone(), self.review.selection.clone())
        else {
            return;
        };
        let cached = std::mem::take(&mut self.review.rows).into_presented().filter(|rows| {
            rows.plan == plan.0.identity()
                && &rows.scan == plan.0.scan_identity()
                && rows.spec == self.review.spec
                // Only this category's membership changes with the selection.
                && (rows.spec.category != Category::Selected || rows.revision == self.review.revision)
        });
        self.review.rows = match self.query(Spec::ReviewRows(RowsRequest {
            plan,
            selection,
            revision: self.review.revision,
            spec: self.review.spec.clone(),
        })) {
            Some(request) => RowState::Refreshing { request, cached },
            None => RowState::Failed("Background queries unavailable".into()),
        };
    }

    pub(super) fn invalidate_live(&mut self) {
        if self.review.active_live.take().is_some() {
            self.effects.push(super::app::Effect::CancelInspection)
        }
        self.review.cancelling_live = false;
        self.review.historical = self.review.live_report.is_some();
        self.review.live_status = None;
        self.review.summary_key = None;
    }
    pub(super) fn live_event(&mut self, event: super::live::Event) {
        if self.review.active_live.as_ref() != Some(&event.binding) {
            return;
        }
        use super::live::Update;
        match event.update {
            Update::Progress(_) if self.review.cancelling_live => return,
            Update::Progress(p) => {
                self.review.live_status = Some(match p {
                    crate::qualify::Progress::Filesystem { unit, total } => {
                        format!("Inspecting filesystem · unit {unit} of {total}")
                    }
                    crate::qualify::Progress::Processes => "Inspecting process resources".into(),
                    crate::qualify::Progress::Finished => "Finishing inspection".into(),
                })
            }
            Update::Complete(report) | Update::Failure(report, _)
                if report.binding != event.binding =>
            {
                return;
            }
            Update::Complete(report) => self.finish_live(report, None),
            Update::Failure(report, e) => self.finish_live(report, Some(e)),
        }
        self.review.summary_key = None;
    }
    fn finish_live(&mut self, mut report: Arc<crate::qualify::Report>, error: Option<String>) {
        self.review.active_live = None;
        self.review.live_status = if self.review.cancelling_live {
            for u in &mut Arc::make_mut(&mut report).units {
                u.outcome = crate::qualify::Outcome::Cancelled;
            }
            Some("Live inspection cancelled".into())
        } else {
            error.map(|e| format!("Live inspection failed · {e}"))
        };
        self.review.historical = false;
        self.review.cancelling_live = false;
        self.review.live_report = Some(report);
    }
    fn inspect_live(&mut self) {
        if !self.platform.live_inspection() {
            self.message = Some(NO_LIVE_INSPECTION.into());
            return;
        }
        if self.phase.scanning() {
            self.message = Some("Finish the rescan before inspecting live units".into());
            return;
        }
        if let (Some(p), Some(s)) = (&self.review.plan, &self.review.selection) {
            match crate::qualify::Request::new(&p.0, s, self.review.revision) {
                Ok(req) => {
                    self.invalidate_live();
                    self.review.active_live = Some(req.binding().clone());
                    self.review.live_status = Some("Live inspection queued".into());
                    self.review.summary_scroll = 0;
                    self.effects.push(super::app::Effect::Inspect(req));
                }
                Err(e) => self.message = Some(e.to_string()),
            }
        }
    }
    fn review_selection_changed(&mut self) {
        self.invalidate_live();
        self.review.revision += 1;
        self.review.summary_cache.clear();
        self.review.summary_key = None;
        self.review.accounting = None;
        self.review.accounting_error = None;
        let (Some(plan), Some(selection)) =
            (self.review.plan.clone(), self.review.selection.clone())
        else {
            return;
        };
        self.review.accounting_pending = self.query(Spec::ReviewAccounting(AccountingRequest {
            plan,
            selection,
            revision: self.review.revision,
        }));
        if self.review.accounting_pending.is_none() {
            self.review.accounting_error = Some("Background queries unavailable".into());
        }
        self.run_review_rows();
    }
    pub(super) fn review_answer(&mut self, id: u64, output: &Output) {
        match output {
            Output::Prepared(plan)
                if self.review.preparation == Preparation::Preparing(Some(id)) =>
            {
                if self
                    .result()
                    .is_none_or(|r| r.identity() != plan.0.scan_identity())
                {
                    return;
                }
                self.review.selection = Some(plan.0.selection());
                self.review.plan = Some(plan.clone());
                self.review.preparation = Preparation::Available;
                self.review_selection_changed();
            }
            Output::ReviewRows(rows)
                if self.review.rows_pending() == Some(id)
                    && self.review_matches(&rows.plan, &rows.scan, rows.revision)
                    && rows.spec == self.review.spec =>
            {
                self.review.rows = RowState::Available((**rows).clone());
                self.focus_review_context();
            }
            Output::ReviewAccounting(a)
                if self.review.accounting_pending == Some(id)
                    && self.review_matches(&a.plan, &a.scan, a.revision) =>
            {
                self.review.accounting_pending = None;
                self.review.accounting = Some((**a).clone());
            }
            Output::Failed(f) => match f.kind {
                QueryKind::PreparePlan
                    if self.review.preparation == Preparation::Preparing(Some(id)) =>
                {
                    self.review.preparation = Preparation::Failed(f.message.clone())
                }
                QueryKind::ReviewRows if self.review.rows_pending() == Some(id) => {
                    self.review.rows = RowState::Failed(f.message.clone());
                }
                QueryKind::ReviewAccounting if self.review.accounting_pending == Some(id) => {
                    self.review.accounting_pending = None;
                    self.review.accounting = None;
                    self.review.accounting_error = Some(f.message.clone());
                }
                _ => {}
            },
            _ => {}
        }
    }
    fn review_matches(&self, plan: &PlanIdentity, scan: &ScanIdentity, revision: u64) -> bool {
        self.review.revision == revision
            && self
                .review
                .plan
                .as_ref()
                .is_some_and(|p| p.0.identity() == *plan && p.0.scan_identity() == scan)
            && self.result().is_some_and(|r| r.identity() == scan)
    }
    pub(super) fn cancel_review_preparation(&mut self) {
        if matches!(self.review.preparation, Preparation::Preparing(_)) {
            self.effects
                .push(super::app::Effect::CancelQuery(QueryKind::PreparePlan));
            self.review.preparation = Preparation::Cancelled;
        }
    }
    pub(super) fn invalidate_review(&mut self) {
        if self.review.preparation == Preparation::NotPrepared {
            self.review.contextual = None;
            return;
        }
        for kind in [
            QueryKind::PreparePlan,
            QueryKind::ReviewRows,
            QueryKind::ReviewAccounting,
        ] {
            self.effects.push(super::app::Effect::CancelQuery(kind));
        }
        self.review.invalidate();
    }
    pub(super) fn review_lost(&mut self, message: &str) {
        if matches!(self.review.preparation, Preparation::Preparing(_)) {
            self.review.preparation = Preparation::Failed(message.into());
        }
        if self.review.rows_pending().is_some() {
            self.review.rows = RowState::Failed(message.into());
        }
        if self.review.accounting_pending.take().is_some() {
            self.review.accounting = None;
            self.review.accounting_error = Some(message.into());
        }
    }
    /// Consumes review-specific keys; global view/help/rescan/quit keys fall through.
    pub(super) fn review_key(&mut self, k: KeyEvent) -> bool {
        if let Some(input) = self.review.input.clone() {
            match k.code {
                KeyCode::Esc => {
                    if matches!(input, Input::Path) {
                        self.review.spec.text.clear();
                        self.run_review_rows();
                    }
                    self.review.input = None;
                }
                KeyCode::Enter => {
                    if let Input::Minimum(s) = input {
                        match crate::report::parse_size(&s) {
                            Ok(n) => {
                                self.review.spec.min_size = n;
                                self.run_review_rows();
                            }
                            Err(e) => {
                                self.message = Some(e.to_string());
                                return true;
                            }
                        }
                    }
                    self.review.input = None;
                }
                KeyCode::Backspace => match input {
                    Input::Path => {
                        self.review.spec.text.pop();
                        self.run_review_rows();
                    }
                    Input::Minimum(mut s) => {
                        s.pop();
                        self.review.input = Some(Input::Minimum(s));
                    }
                },
                KeyCode::Char(c)
                    if !k.modifiers.contains(KeyModifiers::CONTROL) && !c.is_control() =>
                {
                    match input {
                        Input::Path => {
                            if self.review.spec.text.chars().count() < 256 {
                                self.review.spec.text.push(c);
                                self.run_review_rows();
                            }
                        }
                        Input::Minimum(mut s) => {
                            s.push(c);
                            self.review.input = Some(Input::Minimum(s));
                        }
                    }
                }
                _ => {}
            }
            return true;
        }
        if self.review.clear_confirm {
            match k.code {
                KeyCode::Enter | KeyCode::Char('y' | 'Y') => {
                    self.review.clear_confirm = false;
                    if let Some(s) = self.review.selection.as_mut() {
                        s.clear();
                        self.review_selection_changed();
                    }
                }
                KeyCode::Esc | KeyCode::Char('n' | 'N' | 'q') => self.review.clear_confirm = false,
                _ => {}
            }
            return true;
        }
        let layout = super::views::review::layout_for_app(self);
        if self.review.page == Page::Summary
            && let Some(offset) = super::app::scroll_key(
                &k,
                self.review.summary_scroll,
                layout.rows.height as usize,
                self.review
                    .summary_cache
                    .len()
                    .saturating_sub(layout.rows.height as usize),
            )
        {
            self.review.summary_scroll = offset;
            return true;
        }
        if let Some(detail) = &layout.details
            && (detail.modal || self.review.focused)
        {
            let height = detail.inner.height as usize;
            let max = self.review.detail_cache.len().saturating_sub(height);
            if let Some(scroll) = super::app::scroll_key(&k, self.review.scroll, height, max) {
                self.review.scroll = scroll;
                return true;
            }
            match k.code {
                KeyCode::Esc => {
                    self.review.focused = false;
                    if detail.modal {
                        self.review.inspect = false;
                    }
                    return true;
                }
                KeyCode::Char('[' | ']') => {
                    let n = self
                        .review
                        .candidate()
                        .map_or(0, |c| c.observations().count());
                    if n > 0 {
                        self.review.observation = if k.code == KeyCode::Char(']') {
                            (self.review.observation + 1) % n
                        } else {
                            (self.review.observation + n - 1) % n
                        };
                        self.review.scroll = 0;
                    }
                    return true;
                }
                _ => {}
            }
        }
        if layout.details.is_some_and(|detail| detail.modal)
            && matches!(k.code, KeyCode::Char(' ' | '-' | 'A'))
        {
            return true;
        }
        match k.code {
            KeyCode::Char('p') => {
                if self.review.preparation == Preparation::Available {
                    if matches!(
                        self.review.rows,
                        RowState::Failed(_) | RowState::Unavailable
                    ) {
                        self.run_review_rows();
                    }
                } else {
                    self.prepare_review();
                }
            }
            KeyCode::Char('L') if self.review.page == Page::Summary => self.inspect_live(),
            KeyCode::Char('x') if self.review.active_live.is_some() => {
                self.effects.push(super::app::Effect::InterruptInspection);
                self.review.cancelling_live = true;
                self.review.summary_key = None;
                self.review.live_status = Some("Cancelling live inspection".into());
            }
            KeyCode::Char('x') => self.cancel_review_preparation(),
            KeyCode::Char('v') => {
                self.review.contextual = None;
                self.review.page = Page::Candidates;
                self.review.spec.category = self.review.spec.category.next();
                self.review.spec.diagnostic = None;
                self.review.cursor = Cursor::default();
                self.run_review_rows();
            }
            KeyCode::Char('D') => {
                self.review.contextual = None;
                self.review.page = Page::Diagnostics;
                self.review.inspect = false;
                self.review.cursor = Cursor::default();
            }
            KeyCode::Char('V') => {
                self.review.contextual = None;
                self.review.page = Page::Summary;
                self.review.inspect = false;
                self.review.summary_scroll = 0;
                self.review.cursor = Cursor::default();
            }
            KeyCode::Enter if self.review.page == Page::Diagnostics => {
                if self.review_highlight_visible()
                    && let Some(d) = self
                        .review
                        .plan
                        .as_ref()
                        .and_then(|p| p.0.diagnostic_summaries().get(self.review.cursor.index))
                        .copied()
                {
                    self.review.page = Page::Candidates;
                    self.review.spec = ListSpec {
                        category: Category::All,
                        diagnostic: Some(d),
                        ..ListSpec::default()
                    };
                    self.review.cursor = Cursor::default();
                    self.run_review_rows();
                }
            }
            KeyCode::Enter | KeyCode::Char('i' | 'I') => {
                if self.review_highlight_visible() && self.review.candidate().is_some() {
                    self.review.inspect = if k.code == KeyCode::Char('i') {
                        !self.review.inspect
                    } else {
                        true
                    };
                    self.review.focused = self.review.inspect
                        && (k.code != KeyCode::Char('i') || !self.details_as_panel());
                    self.review.scroll = 0;
                }
            }
            KeyCode::Char('o') => {
                if self.review_highlight_visible()
                    && let Some(id) = self
                        .review
                        .candidate()
                        .and_then(|c| c.observations().nth(self.review.observation))
                        .map(|o| o.assessment.node)
                {
                    self.switch_view(View::Explorer);
                    self.mode = Mode::Normal;
                    self.details_focus = false;
                    self.goto(id);
                }
            }
            KeyCode::Char(' ' | '-' | 'A') => self.review_select(k.code),
            KeyCode::Char('U') => {
                if self.review.selected() > 0 {
                    self.review.clear_confirm = true;
                }
            }
            KeyCode::Char('/') => {
                self.review.contextual = None;
                self.review.input = Some(Input::Path);
            }
            KeyCode::Char('f') => {
                self.review.contextual = None;
                self.review.input = Some(Input::Minimum(self.review.spec.min_size.to_string()))
            }
            KeyCode::Char('c') => {
                self.review.contextual = None;
                self.review.spec.text.clear();
                self.review.spec.min_size = 0;
                self.review.spec.diagnostic = None;
                self.run_review_rows();
            }
            KeyCode::Char('m') => {
                self.review.contextual = None;
                self.review.spec.measure = self.review.spec.measure.next();
                self.run_review_rows();
            }
            KeyCode::Char('s') => {
                self.review.contextual = None;
                self.review.spec.sort = self.review.spec.sort.next();
                self.run_review_rows();
            }
            KeyCode::Char('S') => {
                self.review.contextual = None;
                self.review.spec.reverse = !self.review.spec.reverse;
                self.run_review_rows();
            }
            KeyCode::Esc => {
                if self.review.inspect {
                    self.review.inspect = false;
                } else if self.review.page != Page::Candidates {
                    self.review.page = Page::Candidates;
                    self.review.cursor = Cursor::default();
                } else if let Some((view, _)) = self.review.origin {
                    self.switch_view(view);
                }
            }
            _ => return false,
        }
        true
    }
    fn review_select(&mut self, key: KeyCode) {
        if self.review.page != Page::Candidates || self.review.presented_rows().is_none() {
            return;
        }
        let bulk = key == KeyCode::Char('A');
        if bulk && self.review.rows_pending().is_some() {
            self.message =
                Some("Wait for the current filtered list before adding all matching units".into());
            return;
        }
        if !self.review_highlight_visible() {
            return;
        }
        let id = self.review.candidate().map(|c| c.id().clone());
        let (Some(plan), Some(selection)) =
            (self.review.plan.as_ref(), self.review.selection.as_mut())
        else {
            return;
        };
        let before = selection.len();
        let result = if bulk {
            let ids = self
                .review
                .rows
                .presented()
                .into_iter()
                .flat_map(|r| &r.rows)
                .filter(|id| {
                    plan.0
                        .candidate(id)
                        .is_ok_and(|c| c.status() == Status::Potential)
                });
            selection.extend(&plan.0, ids).map(|_| ())
        } else if let Some(id) = id {
            if key == KeyCode::Char('-') || selection.contains(&id) {
                selection.deselect(&plan.0, &id).map(|_| ())
            } else {
                selection.select(&plan.0, &id).map(|_| ())
            }
        } else {
            return;
        };
        match result {
            Err(e) => self.message = Some(e.to_string()),
            Ok(()) => {
                if selection.len() != before {
                    self.review_selection_changed();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
