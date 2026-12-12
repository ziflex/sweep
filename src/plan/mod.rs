//! Read-only cleanup planning over one immutable scan and its evidence.

#![forbid(unsafe_code)]

mod accounting;
mod diagnostics;

pub use accounting::{Estimate, Totals};
pub use diagnostics::{DiagnosticReason, DiagnosticSummary};

use crate::classify::{Classification, Confidence, Evidence, Provenance};
use crate::policy::{
    AssessError, Assessment, Assessor, Boundary, Capability, CleanupUnit, Disposition, Effect,
    Effects, Impacts, Policy, PolicyId, Precondition, Preconditions, Reason, Registry,
    RegistryError, Role, ToolContext,
};
use crate::storage::{AllocId, Node, NodeId, ScanIdentity, ScanResult, State, Stats};
use accounting::{UnitAccounting, aggregate};
use std::collections::{BTreeMap, BTreeSet};
use std::mem::size_of;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const PLANNING_VERSION: u32 = 1;
const CARGO_TARGET: &str = "rust.target";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the classification belongs to another scan result")]
    ForeignClassification,
    #[error("the candidate or selection belongs to another plan")]
    ForeignSelection,
    #[error("only potential cleanup candidates can be selected for review")]
    CannotSelect,
    #[error("scan interrupted")]
    InterruptedScan,
    #[error("planning interrupted")]
    Cancelled,
    #[error(transparent)]
    Registry(#[from] RegistryError),
}

fn check(stop: &dyn Fn() -> bool) -> Result<(), Error> {
    if stop() {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}

impl From<AssessError> for Error {
    fn from(error: AssessError) -> Self {
        match error {
            AssessError::Mismatch => Self::ForeignClassification,
            AssessError::Cancelled => Self::Cancelled,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Potential,
    Blocked,
    Unsupported,
    Excluded,
}

impl Status {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Potential => "potential",
            Self::Blocked => "blocked",
            Self::Unsupported => "unsupported",
            Self::Excluded => "excluded",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Profile {
    CargoBuildOutput,
}

impl Profile {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CargoBuildOutput => "cargo-build-output",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Finding {
    InsufficientCargoEvidence,
    IncompleteObservation,
    ChangedDuringScan,
    PolicyRestriction,
    FilesystemBoundary,
    IndependentTree { tree: NodeId },
    CompetingObservation { other: NodeId },
    Enclosed { unit: NodeId },
    UnsupportedProfile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Requirement {
    Policy(Precondition),
    NoActiveWriter,
    FilesystemBoundaryAbsent,
}

impl Requirement {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Policy(p) => p.as_str(),
            Self::NoActiveWriter => "no-active-writer",
            Self::FilesystemBoundaryAbsent => "no-filesystem-boundary",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QualificationState {
    NotEvaluated,
    Observed,
    Satisfied,
    Unsatisfied,
    Indeterminate,
}

impl QualificationState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotEvaluated => "not-evaluated",
            Self::Observed => "observed",
            Self::Satisfied => "satisfied",
            Self::Unsatisfied => "unsatisfied",
            Self::Indeterminate => "indeterminate",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Qualification {
    pub requirement: Requirement,
    pub state: QualificationState,
}

#[derive(Debug)]
struct PlanStamp;

/// Identity of one prepared plan; keeping it does not retain the scan.
#[derive(Debug, Clone)]
pub struct PlanIdentity(Arc<PlanStamp>);
impl PartialEq for PlanIdentity {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for PlanIdentity {}

#[derive(Debug)]
enum ScanOwner<'a> {
    Borrowed(&'a ScanResult),
    Shared(Arc<ScanResult>),
}
impl ScanOwner<'_> {
    fn get(&self) -> &ScanResult {
        match self {
            Self::Borrowed(scan) => scan,
            Self::Shared(scan) => scan,
        }
    }
}

/// Opaque review handle. Its ordinal can be displayed within one report,
/// but only the original handle can be used by the selection API.
#[derive(Debug, Clone)]
pub struct CandidateId {
    stamp: Arc<PlanStamp>,
    index: usize,
}

impl PartialEq for CandidateId {
    fn eq(&self, other: &Self) -> bool {
        self.index == other.index && Arc::ptr_eq(&self.stamp, &other.stamp)
    }
}

impl Eq for CandidateId {}

impl CandidateId {
    pub fn number(&self) -> usize {
        self.index + 1
    }
}

#[derive(Debug)]
pub struct Candidate {
    id: CandidateId,
    status: Status,
    profile: Option<Profile>,
    pub path: PathBuf,
    display: Observation,
    competition: Option<Box<Competition>>,
    findings: Vec<Finding>,
    pub qualifications: Vec<Qualification>,
    pub estimate: Option<Estimate>,
    accounting: Option<UnitAccounting>,
}

#[derive(Debug)]
pub struct Observation {
    pub assessment: Assessment,
    pub evidence: Vec<Evidence>,
    pub object: Option<AllocId>,
    pub measured: Stats,
    pub complete: bool,
    pub findings: Vec<Finding>,
    observed_filesystem_boundary: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnitScope {
    Observed(CleanupUnit),
    CompetingObservations,
}

/// Effective evidence for one candidate. Only an individual observation
/// has an entry-level policy assessment and a measurement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnitAssessment {
    pub scope: UnitScope,
    pub disposition: Disposition,
    pub capability: Capability,
    pub effects: Effects,
    pub impacts: Impacts,
    pub preconditions: Preconditions,
}

impl From<&Assessment> for UnitAssessment {
    fn from(a: &Assessment) -> Self {
        Self {
            scope: UnitScope::Observed(a.unit),
            disposition: a.disposition,
            capability: a.capability,
            effects: a.effects,
            impacts: a.impacts,
            preconditions: a.preconditions,
        }
    }
}

#[derive(Debug)]
struct Competition {
    assessment: UnitAssessment,
    additional: Vec<Observation>,
    max_allocated: u64,
}

impl Candidate {
    pub fn id(&self) -> &CandidateId {
        &self.id
    }

    pub fn status(&self) -> Status {
        self.status
    }

    pub fn profile(&self) -> Option<Profile> {
        self.profile
    }

    pub fn assessment(&self) -> UnitAssessment {
        self.competition.as_ref().map_or_else(
            || (&self.display.assessment).into(),
            |group| group.assessment,
        )
    }

    pub fn single_observation(&self) -> Option<&Observation> {
        self.competition.is_none().then_some(&self.display)
    }

    pub fn observations(&self) -> impl Iterator<Item = &Observation> {
        let additional = self.competition.as_ref().map_or(&[][..], |g| &g.additional);
        std::iter::once(&self.display).chain(additional)
    }

    pub fn findings(&self) -> &[Finding] {
        &self.findings
    }

    pub(crate) fn ranking_bytes(&self) -> u64 {
        self.competition
            .as_ref()
            .map_or(self.display.measured.allocated, |g| g.max_allocated)
    }

    pub(crate) fn has_size_for_filter(&self) -> bool {
        self.single_observation().is_some_and(|view| {
            view.complete
                && !view.findings.iter().any(|&finding| {
                    uncertain_observation(finding) || finding == Finding::IncompleteObservation
                })
        })
    }

    fn node(&self) -> NodeId {
        self.display.assessment.node
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub potential: usize,
    pub blocked: usize,
    pub unsupported: usize,
    pub excluded: usize,
}

#[derive(Debug, Clone, Copy)]
pub struct BuildTimings {
    pub enumeration: Duration,
    pub diagnostics: Duration,
    pub initial_accounting: Duration,
}

#[derive(Debug)]
pub struct Plan<'a> {
    pub(crate) locations: Arc<crate::classify::RegistryContext>,
    scan: ScanOwner<'a>,
    stamp: Arc<PlanStamp>,
    registry: Registry,
    items: Vec<Candidate>,
    counts: Counts,
    diagnostics: Vec<DiagnosticSummary>,
    all_potential: Totals,
    assessments: usize,
    assessor_bytes: usize,
    timings: BuildTimings,
}

impl<'a> Plan<'a> {
    pub fn build(
        scan: &'a ScanResult,
        classification: &Classification,
        stop: &dyn Fn() -> bool,
    ) -> Result<Self, Error> {
        Self::build_with(ScanOwner::Borrowed(scan), classification, stop)
    }

    fn build_with(
        owner: ScanOwner<'a>,
        classification: &Classification,
        stop: &dyn Fn() -> bool,
    ) -> Result<Self, Error> {
        let scan = owner.get();
        if !classification.belongs_to(scan) {
            return Err(Error::ForeignClassification);
        }
        if scan.info().interrupted {
            return Err(Error::InterruptedScan);
        }
        check(stop)?;
        let enumeration_start = Instant::now();
        let registry = Registry::builtin()?;
        let tools = ToolContext::default();
        let stamp = Arc::new(PlanStamp);
        let mut assessor = None;
        let mut items = Vec::new();
        for direct in classification.directs() {
            check(stop)?;
            if !classification
                .direct_labels(direct)
                .filter_map(|label| label.rule_id())
                .any(|rule| registry.policy_for(rule).is_some())
            {
                continue;
            }
            let assessor = match &assessor {
                Some(value) => value,
                None => assessor.insert(Assessor::new(
                    scan,
                    classification,
                    &registry,
                    &tools,
                    stop,
                )?),
            };
            let node = scan.node(NodeId(direct.node));
            let effective = classification
                .effective(scan, node.id())
                .map_err(|_| Error::ForeignClassification)?;
            let evidence: Vec<_> = effective
                .primary
                .into_iter()
                .chain(effective.also)
                .collect();
            let (assessment, observed_filesystem_boundary) =
                assessor.assess_stoppable(node.id(), stop)?;
            let cargo = evidence
                .iter()
                .find(|e| e.is_direct() && e.rule().id == CARGO_TARGET);
            let profile = cargo.map(|_| Profile::CargoBuildOutput);
            let (status, findings) = evaluate(
                node,
                cargo,
                &assessment,
                observed_filesystem_boundary,
                &registry,
            );
            items.push(Candidate {
                id: CandidateId {
                    stamp: stamp.clone(),
                    index: 0,
                },
                status,
                profile,
                path: node.path(),
                display: Observation {
                    object: node.object_id(),
                    evidence,
                    assessment,
                    measured: node.stats(),
                    complete: complete(node),
                    findings,
                    observed_filesystem_boundary,
                },
                findings: Vec::new(),
                qualifications: Vec::new(),
                estimate: None,
                competition: None,
                accounting: None,
            });
        }
        let assessor_bytes = assessor.as_ref().map_or(0, Assessor::memory_usage);
        let assessments = items.len();
        drop(assessor);

        items.sort_by(observation_order);
        let mut items = merge_observations(scan, items, stop)?;
        let potential: BTreeSet<_> = items
            .iter()
            .filter(|i| i.status == Status::Potential)
            .map(Candidate::node)
            .collect();
        for item in &mut items {
            check(stop)?;
            if item.status == Status::Potential {
                let mut parent = scan.node(item.node()).parent();
                while let Some(p) = parent {
                    check(stop)?;
                    if potential.contains(&p) {
                        item.status = Status::Excluded;
                        item.findings.push(Finding::Enclosed { unit: p });
                        break;
                    }
                    parent = scan.node(p).parent();
                }
            }
            item.qualifications = qualifications(item, stop)?;
        }

        let mut counts = Counts::default();
        for (index, item) in items.iter_mut().enumerate() {
            check(stop)?;
            item.id.index = index;
            *match item.status {
                Status::Potential => &mut counts.potential,
                Status::Blocked => &mut counts.blocked,
                Status::Unsupported => &mut counts.unsupported,
                Status::Excluded => &mut counts.excluded,
            } += 1;
        }
        let diagnostics_start = Instant::now();
        let diagnostics = diagnostics::summarize(&items, stop)?;
        let diagnostics_time = diagnostics_start.elapsed();
        let enumeration = enumeration_start.elapsed();
        let accounting_start = Instant::now();
        for item in items.iter_mut().filter(|i| i.status == Status::Potential) {
            check(stop)?;
            let accounting = UnitAccounting::collect(scan, item.node(), stop)?;
            item.estimate = Some(aggregate([(item.display.measured, &accounting)], stop)?.estimate);
            item.accounting = Some(accounting);
        }
        let all_potential = aggregate(items.iter().filter_map(unit_figures), stop)?;
        let initial_accounting = accounting_start.elapsed();
        Ok(Self {
            locations: classification.locations.clone(),
            scan: owner,
            stamp,
            registry,
            items,
            counts,
            diagnostics,
            all_potential,
            assessments,
            assessor_bytes,
            timings: BuildTimings {
                enumeration,
                diagnostics: diagnostics_time,
                initial_accounting,
            },
        })
    }

    pub fn scan(&self) -> &ScanResult {
        self.scan.get()
    }

    pub fn scan_identity(&self) -> &ScanIdentity {
        self.scan().identity()
    }

    pub fn identity(&self) -> PlanIdentity {
        PlanIdentity(self.stamp.clone())
    }

    pub fn candidate(&self, id: &CandidateId) -> Result<&Candidate, Error> {
        if !Arc::ptr_eq(&self.stamp, &id.stamp) {
            return Err(Error::ForeignSelection);
        }
        self.items.get(id.index).ok_or(Error::CannotSelect)
    }

    pub fn candidates(&self) -> &[Candidate] {
        &self.items
    }

    pub fn counts(&self) -> Counts {
        self.counts
    }

    pub fn diagnostic_summaries(&self) -> &[DiagnosticSummary] {
        &self.diagnostics
    }

    pub fn all_potential(&self) -> Totals {
        self.all_potential
    }

    pub fn assessments_performed(&self) -> usize {
        self.assessments
    }

    pub fn assessor_bytes(&self) -> usize {
        self.assessor_bytes
    }

    pub fn timings(&self) -> BuildTimings {
        self.timings
    }

    /// Capacity-based estimate of heap retained by the planner, excluding
    /// the borrowed scan, static policy table and allocator overhead.
    pub fn memory_usage(&self) -> usize {
        self.registry.memory_usage()
            + self.items.capacity() * size_of::<Candidate>()
            + self.diagnostics.capacity() * size_of::<DiagnosticSummary>()
            + self
                .items
                .iter()
                .map(|c| {
                    c.path.capacity()
                        + c.findings.capacity() * size_of::<Finding>()
                        + c.qualifications.capacity() * size_of::<Qualification>()
                        + c.competition.as_ref().map_or(0, |g| {
                            size_of::<Competition>()
                                + g.additional.capacity() * size_of::<Observation>()
                        })
                        + c.observations()
                            .map(|view| {
                                view.evidence.capacity() * size_of::<Evidence>()
                                    + view.assessment.applied.capacity()
                                        * size_of::<crate::policy::Applied>()
                                    + view.assessment.reasons.capacity() * size_of::<Reason>()
                                    + view.findings.capacity() * size_of::<Finding>()
                            })
                            .sum::<usize>()
                        + c.accounting
                            .as_ref()
                            .map_or(0, UnitAccounting::memory_usage)
                })
                .sum::<usize>()
    }

    pub(crate) fn policy(&self, id: PolicyId) -> &'static Policy {
        self.registry.get(id)
    }

    pub fn selection(&self) -> Selection {
        Selection {
            stamp: self.stamp.clone(),
            selected: BTreeSet::new(),
        }
    }

    fn selected_index(&self, id: &CandidateId) -> Result<usize, Error> {
        if !Arc::ptr_eq(&self.stamp, &id.stamp) {
            return Err(Error::ForeignSelection);
        }
        match self.items.get(id.index) {
            Some(item) if item.status == Status::Potential => Ok(id.index),
            _ => Err(Error::CannotSelect),
        }
    }
}

impl Plan<'static> {
    /// Shares the immutable scan arena; all semantic construction is identical
    /// to the CLI's borrowed builder.
    pub fn build_shared(
        scan: Arc<ScanResult>,
        classification: &Classification,
        stop: &dyn Fn() -> bool,
    ) -> Result<Self, Error> {
        Self::build_with(ScanOwner::Shared(scan), classification, stop)
    }
}

/// Review interest for exactly one plan. Rebuilding for the same scan creates
/// a different plan and requires a new selection.
#[derive(Debug, Clone)]
pub struct Selection {
    stamp: Arc<PlanStamp>,
    selected: BTreeSet<usize>,
}

impl PartialEq for Selection {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.stamp, &other.stamp) && self.selected == other.selected
    }
}
impl Eq for Selection {}
impl Selection {
    fn validate(&self, plan: &Plan<'_>) -> Result<(), Error> {
        if Arc::ptr_eq(&self.stamp, &plan.stamp) {
            Ok(())
        } else {
            Err(Error::ForeignSelection)
        }
    }

    pub fn select(&mut self, plan: &Plan<'_>, id: &CandidateId) -> Result<bool, Error> {
        self.validate(plan)?;
        Ok(self.selected.insert(plan.selected_index(id)?))
    }

    pub fn deselect(&mut self, plan: &Plan<'_>, id: &CandidateId) -> Result<bool, Error> {
        self.validate(plan)?;
        Ok(self.selected.remove(&plan.selected_index(id)?))
    }

    pub fn replace<'a>(
        &mut self,
        plan: &Plan<'_>,
        ids: impl IntoIterator<Item = &'a CandidateId>,
    ) -> Result<(), Error> {
        self.validate(plan)?;
        let selected = ids
            .into_iter()
            .map(|id| plan.selected_index(id))
            .collect::<Result<_, _>>()?;
        self.selected = selected;
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.selected.len()
    }
    pub fn is_empty(&self) -> bool {
        self.selected.is_empty()
    }

    pub fn ids<'p>(
        &'p self,
        plan: &'p Plan<'_>,
    ) -> Result<impl Iterator<Item = &'p CandidateId>, Error> {
        self.validate(plan)?;
        Ok(self.selected.iter().map(|&i| plan.items[i].id()))
    }

    /// Adds all supplied handles or changes nothing if any is invalid.
    pub fn extend<'p>(
        &mut self,
        plan: &Plan<'_>,
        ids: impl IntoIterator<Item = &'p CandidateId>,
    ) -> Result<(), Error> {
        self.validate(plan)?;
        let indices = ids
            .into_iter()
            .map(|id| plan.selected_index(id))
            .collect::<Result<Vec<_>, _>>()?;
        self.selected.extend(indices);
        Ok(())
    }

    pub fn clear(&mut self) {
        self.selected.clear();
    }

    pub fn contains(&self, id: &CandidateId) -> bool {
        Arc::ptr_eq(&self.stamp, &id.stamp) && self.selected.contains(&id.index)
    }

    pub fn totals(&self, plan: &Plan<'_>, stop: &dyn Fn() -> bool) -> Result<Totals, Error> {
        self.validate(plan)?;
        aggregate(
            self.selected
                .iter()
                .filter_map(|&i| unit_figures(&plan.items[i])),
            stop,
        )
    }
}

fn path_key(item: &Candidate) -> (&[u8], Option<AllocId>) {
    (
        item.path.as_os_str().as_encoded_bytes(),
        item.display.object,
    )
}

fn observation_order(a: &Candidate, b: &Candidate) -> std::cmp::Ordering {
    let measures = |c: &Candidate| {
        let m = c.display.measured;
        (
            m.allocated,
            m.logical,
            m.unique,
            m.entries(),
            m.unreadable,
            m.skipped,
        )
    };
    path_key(a)
        .cmp(&path_key(b))
        .then_with(|| a.status.cmp(&b.status))
        .then_with(|| measures(a).cmp(&measures(b)))
        .then_with(|| {
            a.display
                .evidence
                .iter()
                .map(|e| (e.rule, e.confidence))
                .cmp(b.display.evidence.iter().map(|e| (e.rule, e.confidence)))
        })
}

fn merge_observations(
    scan: &ScanResult,
    items: Vec<Candidate>,
    stop: &dyn Fn() -> bool,
) -> Result<Vec<Candidate>, Error> {
    // Directory deduplication uses traversal identity. Conflicts preserve
    // every view. The sorted first path is only a report label.
    let mut unique = Vec::<Candidate>::with_capacity(items.len());
    let mut dirs = BTreeMap::<(u64, u64), usize>::new();
    for item in items {
        check(stop)?;
        if scan.node(item.node()).is_dir()
            && let Some(id) = item.display.object
        {
            let index = *dirs.entry((id.dev, id.ino)).or_insert(unique.len());
            if let Some(first) = unique.get_mut(index) {
                first.status = Status::Blocked;
                first.profile = first.profile.or(item.profile);
                if first.competition.is_none() {
                    first.findings.reserve_exact(1);
                }
                first
                    .findings
                    .push(Finding::CompetingObservation { other: item.node() });
                let group = first.competition.get_or_insert_with(|| {
                    let mut assessment = UnitAssessment::from(&first.display.assessment);
                    assessment.scope = UnitScope::CompetingObservations;
                    assessment.capability = Capability::Unsupported;
                    assessment.effects = assessment.effects.with(Effect::Unbounded);
                    Box::new(Competition {
                        assessment,
                        additional: Vec::with_capacity(1),
                        max_allocated: first.display.measured.allocated,
                    })
                });
                let a = &item.display.assessment;
                group.assessment.disposition = group.assessment.disposition.at_least(a.disposition);
                group.assessment.effects = group.assessment.effects.union(a.effects);
                group.assessment.impacts = group.assessment.impacts.union(a.impacts);
                group.assessment.preconditions =
                    group.assessment.preconditions.union(a.preconditions);
                group.max_allocated = group.max_allocated.max(item.display.measured.allocated);
                group.additional.push(item.display);
                continue;
            }
        }
        unique.push(item);
    }
    unique.shrink_to_fit();
    Ok(unique)
}

fn unit_figures(item: &Candidate) -> Option<(Stats, &UnitAccounting)> {
    item.accounting.as_ref().map(|a| (item.display.measured, a))
}

fn complete(node: Node<'_>) -> bool {
    let stats = node.stats();
    node.has_meta() && node.state() == State::Scanned && stats.complete() && stats.skipped == 0
}

fn evaluate(
    node: Node<'_>,
    cargo: Option<&Evidence>,
    assessment: &Assessment,
    observed_filesystem_boundary: bool,
    registry: &Registry,
) -> (Status, Vec<Finding>) {
    let mut findings = Vec::new();
    let mut blocked = false;
    let mut enclosure = None;
    for reason in &assessment.reasons {
        let finding = match *reason {
            Reason::NoMetadata | Reason::NotExamined { .. } | Reason::Incomplete => {
                Finding::IncompleteObservation
            }
            Reason::FilesystemBoundary { .. } | Reason::MountPoint => Finding::FilesystemBoundary,
            Reason::DuplicateObservation { tree } => Finding::CompetingObservation { other: tree },
            Reason::InconsistentAttachment { tree } | Reason::NestedTree { tree } => {
                Finding::IndependentTree { tree }
            }
            Reason::EnclosingUnit { unit } if cargo.is_some() => {
                enclosure = Some(unit);
                continue;
            }
            Reason::Ambiguous { .. } | Reason::Conflict { .. } => Finding::PolicyRestriction,
            _ => continue,
        };
        if !findings.contains(&finding) {
            findings.push(finding);
        }
        blocked = true;
    }
    if observed_filesystem_boundary && !findings.contains(&Finding::FilesystemBoundary) {
        findings.push(Finding::FilesystemBoundary);
        blocked = true;
    }
    if assessment.disposition.is_restrictive() {
        if !findings.contains(&Finding::PolicyRestriction) {
            findings.push(Finding::PolicyRestriction);
        }
        blocked = true;
    }
    // Within a Cargo directory the scanner's warnings mean a name vanished
    // or traversal encountered a previously visited identity.
    if cargo.is_some() && node.stats().warnings > 0 {
        findings.push(Finding::ChangedDuringScan);
        blocked = true;
    }
    if blocked {
        return (Status::Blocked, findings);
    }
    if let CleanupUnit::Unresolved(
        Boundary::WithinUnit { unit } | Boundary::CrossTree { anchor: unit },
    ) = assessment.unit
    {
        enclosure = Some(unit);
    }
    if let Some(unit) = enclosure {
        return (Status::Excluded, vec![Finding::Enclosed { unit }]);
    }
    let Some(cargo) = cargo else {
        return (Status::Unsupported, vec![Finding::UnsupportedProfile]);
    };
    if cargo.confidence != Confidence::Recognized
        || cargo.provenance != Provenance::Observed
        || !node.is_dir()
    {
        return (Status::Blocked, vec![Finding::InsufficientCargoEvidence]);
    }
    if !complete(node) {
        return (Status::Blocked, vec![Finding::IncompleteObservation]);
    }
    let bound = assessment.applied.iter().any(|a| {
        a.rule == cargo.rule && a.role == Role::Direct && registry.get(a.policy).id == CARGO_TARGET
    });
    if !bound
        || !assessment.disposition.is_affirmative()
        || assessment.capability != Capability::Native
        || assessment.unit != CleanupUnit::Artifact
        || !assessment.effects.is_local()
        || node.is_fs_boundary()
        || node.fs_boundaries_below() > 0
    {
        return (Status::Blocked, vec![Finding::PolicyRestriction]);
    }
    (Status::Potential, findings)
}

fn uncertain_observation(finding: Finding) -> bool {
    matches!(
        finding,
        Finding::CompetingObservation { .. }
            | Finding::IndependentTree { .. }
            | Finding::ChangedDuringScan
    )
}

fn qualifications(item: &Candidate, stop: &dyn Fn() -> bool) -> Result<Vec<Qualification>, Error> {
    use Precondition as P;
    use QualificationState as Q;
    let effective = item.assessment();
    let mut all: Vec<_> = effective
        .preconditions
        .iter()
        .map(Requirement::Policy)
        .collect();
    if item.profile.is_some() || item.competition.is_some() {
        all.extend([
            Requirement::Policy(P::ObservationComplete),
            Requirement::Policy(P::NoProtectedDescendants),
            Requirement::FilesystemBoundaryAbsent,
        ]);
    }
    if item.profile.is_some() {
        all.push(Requirement::NoActiveWriter);
    }
    all.sort_unstable();
    all.dedup();
    let complete = item.has_size_for_filter();
    let mut uncertain = item.competition.is_some();
    let mut boundary_observed = false;
    let mut boundary_unresolved = false;
    for observation in item.observations() {
        check(stop)?;
        boundary_observed |= observation.observed_filesystem_boundary;
        uncertain |= observation
            .findings
            .iter()
            .copied()
            .any(uncertain_observation);
        boundary_unresolved |= observation.findings.contains(&Finding::FilesystemBoundary);
    }
    Ok(all
        .into_iter()
        .map(|requirement| {
            let state = match requirement {
                Requirement::Policy(P::ObservationComplete) if complete => Q::Observed,
                Requirement::Policy(P::ObservationComplete) if uncertain => Q::Indeterminate,
                Requirement::Policy(P::ObservationComplete) => Q::Unsatisfied,
                Requirement::Policy(P::NoProtectedDescendants)
                    if effective.disposition == Disposition::Protected =>
                {
                    Q::Unsatisfied
                }
                Requirement::Policy(P::NoProtectedDescendants)
                    if item.status == Status::Potential =>
                {
                    Q::Observed
                }
                Requirement::Policy(
                    P::NoProtectedDescendants
                    | P::ClassificationConfirmed
                    | P::ToolVersionEstablished
                    | P::LayoutVerified,
                ) => Q::Indeterminate,
                Requirement::FilesystemBoundaryAbsent if boundary_observed => Q::Unsatisfied,
                Requirement::FilesystemBoundaryAbsent if complete && !boundary_unresolved => {
                    Q::Observed
                }
                Requirement::FilesystemBoundaryAbsent => Q::Indeterminate,
                _ => Q::NotEvaluated,
            };
            Qualification { requirement, state }
        })
        .collect())
}

#[cfg(test)]
mod tests;
