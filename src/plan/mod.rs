//! Read-only cleanup planning over one immutable scan and its evidence.

#![forbid(unsafe_code)]

mod accounting;

pub use accounting::{Estimate, Totals};

use crate::classify::{Classification, Confidence, Evidence, Provenance};
use crate::policy::{
    AssessError, Assessment, Assessor, Boundary, Capability, CleanupUnit, Disposition, Policy,
    PolicyId, Precondition, Reason, Registry, RegistryError, Role, ToolContext,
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
    pub path: PathBuf,
    pub object: Option<AllocId>,
    pub evidence: Vec<Evidence>,
    pub assessment: Assessment,
    pub measured: Stats,
    pub complete: bool,
    pub findings: Vec<Finding>,
    pub qualifications: Vec<Qualification>,
    pub estimate: Option<Estimate>,
    /// Separately materialized views of the same directory identity. The
    /// row is blocked, and its display path gives no view priority.
    pub competing: Vec<Observation>,
    accounting: Option<UnitAccounting>,
}

#[derive(Debug)]
pub struct Observation {
    pub assessment: Assessment,
    pub evidence: Vec<Evidence>,
}

impl Candidate {
    pub fn id(&self) -> &CandidateId {
        &self.id
    }

    pub fn status(&self) -> Status {
        self.status
    }

    pub fn node(&self) -> NodeId {
        self.assessment.node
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
    pub initial_accounting: Duration,
}

#[derive(Debug)]
pub struct Plan<'a> {
    scan: &'a ScanResult,
    stamp: Arc<PlanStamp>,
    registry: Registry,
    items: Vec<Candidate>,
    counts: Counts,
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
            let assessment = assessor.assess_stoppable(node.id(), stop)?;
            let (status, findings) = profile(node, &evidence, &assessment, &registry);
            items.push(Candidate {
                id: CandidateId {
                    stamp: stamp.clone(),
                    index: 0,
                },
                status,
                path: node.path(),
                object: node.object_id(),
                evidence,
                assessment,
                measured: node.stats(),
                complete: complete(node),
                findings,
                qualifications: Vec::new(),
                estimate: None,
                competing: Vec::new(),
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
            item.qualifications = qualifications(item, scan.node(item.node()));
            if item.findings.iter().any(|f| {
                matches!(
                    f,
                    Finding::IncompleteObservation
                        | Finding::ChangedDuringScan
                        | Finding::IndependentTree { .. }
                        | Finding::CompetingObservation { .. }
                )
            }) {
                item.complete = false;
            }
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
        let enumeration = enumeration_start.elapsed();
        let accounting_start = Instant::now();
        for item in items.iter_mut().filter(|i| i.status == Status::Potential) {
            check(stop)?;
            let accounting = UnitAccounting::collect(scan, item.node(), stop)?;
            item.estimate = Some(aggregate([(item.measured, &accounting)], stop)?.estimate);
            item.accounting = Some(accounting);
        }
        let all_potential = aggregate(items.iter().filter_map(unit_figures), stop)?;
        let initial_accounting = accounting_start.elapsed();
        Ok(Self {
            scan,
            stamp,
            registry,
            items,
            counts,
            all_potential,
            assessments,
            assessor_bytes,
            timings: BuildTimings {
                enumeration,
                initial_accounting,
            },
        })
    }

    pub fn scan(&self) -> &'a ScanResult {
        self.scan
    }

    pub fn scan_identity(&self) -> &ScanIdentity {
        self.scan.identity()
    }

    pub fn candidates(&self) -> &[Candidate] {
        &self.items
    }

    pub fn counts(&self) -> Counts {
        self.counts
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
            + self
                .items
                .iter()
                .map(|c| {
                    c.path.capacity()
                        + c.evidence.capacity() * size_of::<Evidence>()
                        + c.assessment.applied.capacity() * size_of::<crate::policy::Applied>()
                        + c.assessment.reasons.capacity() * size_of::<Reason>()
                        + c.findings.capacity() * size_of::<Finding>()
                        + c.qualifications.capacity() * size_of::<Qualification>()
                        + c.competing.capacity() * size_of::<Observation>()
                        + c.competing
                            .iter()
                            .map(|view| {
                                view.evidence.capacity() * size_of::<Evidence>()
                                    + view.assessment.applied.capacity()
                                        * size_of::<crate::policy::Applied>()
                                    + view.assessment.reasons.capacity() * size_of::<Reason>()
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

/// Review interest for exactly one plan. Rebuilding for the same scan creates
/// a different plan and requires a new selection.
#[derive(Debug, Clone)]
pub struct Selection {
    stamp: Arc<PlanStamp>,
    selected: BTreeSet<usize>,
}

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
    (item.path.as_os_str().as_encoded_bytes(), item.object)
}

fn observation_order(a: &Candidate, b: &Candidate) -> std::cmp::Ordering {
    let measures = |c: &Candidate| {
        (
            c.measured.allocated,
            c.measured.logical,
            c.measured.unique,
            c.measured.entries(),
            c.measured.unreadable,
            c.measured.skipped,
        )
    };
    path_key(a)
        .cmp(&path_key(b))
        .then_with(|| a.status.cmp(&b.status))
        .then_with(|| measures(a).cmp(&measures(b)))
        .then_with(|| {
            a.evidence
                .iter()
                .map(|e| (e.rule, e.confidence))
                .cmp(b.evidence.iter().map(|e| (e.rule, e.confidence)))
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
            && let Some(id) = item.object
        {
            let index = *dirs.entry((id.dev, id.ino)).or_insert(unique.len());
            if let Some(first) = unique.get_mut(index) {
                first.status = Status::Blocked;
                first.complete = false;
                first
                    .findings
                    .push(Finding::CompetingObservation { other: item.node() });
                first.competing.push(Observation {
                    assessment: item.assessment,
                    evidence: item.evidence,
                });
                continue;
            }
        }
        unique.push(item);
    }
    Ok(unique)
}

fn unit_figures(item: &Candidate) -> Option<(Stats, &UnitAccounting)> {
    item.accounting.as_ref().map(|a| (item.measured, a))
}

fn complete(node: Node<'_>) -> bool {
    let stats = node.stats();
    node.has_meta() && node.state() == State::Scanned && stats.complete() && stats.skipped == 0
}

fn profile(
    node: Node<'_>,
    evidence: &[Evidence],
    assessment: &Assessment,
    registry: &Registry,
) -> (Status, Vec<Finding>) {
    let cargo = evidence
        .iter()
        .find(|e| e.is_direct() && e.rule().id == CARGO_TARGET);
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

fn qualifications(item: &Candidate, node: Node<'_>) -> Vec<Qualification> {
    use Precondition as P;
    use QualificationState as Q;
    let mut all: Vec<_> = item
        .assessment
        .preconditions
        .iter()
        .map(Requirement::Policy)
        .collect();
    if item
        .evidence
        .iter()
        .any(|e| e.is_direct() && e.rule().id == CARGO_TARGET)
    {
        all.extend([
            Requirement::Policy(P::ObservationComplete),
            Requirement::Policy(P::NoProtectedDescendants),
            Requirement::NoActiveWriter,
            Requirement::FilesystemBoundaryAbsent,
        ]);
    }
    all.sort_unstable();
    all.dedup();
    let uncertain = item.findings.iter().any(|f| {
        matches!(
            f,
            Finding::CompetingObservation { .. }
                | Finding::IndependentTree { .. }
                | Finding::ChangedDuringScan
        )
    });
    let complete =
        item.complete && !uncertain && !item.findings.contains(&Finding::IncompleteObservation);
    all.into_iter()
        .map(|requirement| {
            let state = match requirement {
                Requirement::Policy(P::ObservationComplete) if complete => Q::Observed,
                Requirement::Policy(P::ObservationComplete) if uncertain => Q::Indeterminate,
                Requirement::Policy(P::ObservationComplete) => Q::Unsatisfied,
                Requirement::Policy(P::NoProtectedDescendants)
                    if item.assessment.disposition == Disposition::Protected =>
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
                Requirement::FilesystemBoundaryAbsent
                    if node.is_fs_boundary() || node.fs_boundaries_below() > 0 =>
                {
                    Q::Unsatisfied
                }
                Requirement::FilesystemBoundaryAbsent
                    if complete && !item.findings.contains(&Finding::FilesystemBoundary) =>
                {
                    Q::Observed
                }
                Requirement::FilesystemBoundaryAbsent => Q::Indeterminate,
                _ => Q::NotEvaluated,
            };
            Qualification { requirement, state }
        })
        .collect()
}

#[cfg(test)]
mod tests;
