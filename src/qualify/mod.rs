//! Interval-scoped observations about an exact planner selection.
#![forbid(unsafe_code)]

mod context;
mod evidence;
pub use context::{RootBinding, RootContext, RootContextStatus};
mod filesystem;
mod registry;
pub use registry::RegistryStatus;
pub mod process;
#[cfg(test)]
mod tests;

use crate::plan::{
    CandidateId, Plan, PlanIdentity, Profile, QualificationState as State, Requirement, Selection,
    Status,
};
use crate::policy::Precondition;
use crate::storage::{AllocId, ScanIdentity};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant, SystemTime};

pub use evidence::{Finding, Origin};
pub use filesystem::{Directory, FileObserver, MountKey, Mounts};
pub use process::{Coverage, ProcessObserver, ResourceUse};

#[derive(Debug, Clone)]
pub struct Binding {
    pub scan: ScanIdentity,
    pub plan: PlanIdentity,
    pub revision: u64,
    stamp: Arc<()>,
}
impl PartialEq for Binding {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.stamp, &other.stamp)
            && self.scan == other.scan
            && self.plan == other.plan
            && self.revision == other.revision
    }
}
impl Eq for Binding {}

#[derive(Debug, Clone)]
pub struct Request {
    binding: Binding,
    plan: Weak<Plan<'static>>,
    candidates: Vec<Reviewed>,
}
#[derive(Debug, Clone)]
struct Reviewed {
    id: CandidateId,
    path: PathBuf,
    requirements: Vec<Requirement>,
}
impl Request {
    pub fn new(
        plan: &Arc<Plan<'static>>,
        selection: &Selection,
        revision: u64,
    ) -> Result<Self, crate::plan::Error> {
        let candidates: Vec<_> = selection.ids(plan)?.cloned().collect();
        if candidates.is_empty() {
            return Err(crate::plan::Error::CannotSelect);
        }
        let mut reviewed = Vec::with_capacity(candidates.len());
        for id in &candidates {
            let c = plan.candidate(id)?;
            if c.status() != Status::Potential
                || c.profile() != Some(Profile::CargoBuildOutput)
                || c.single_observation().is_none()
            {
                return Err(crate::plan::Error::CannotSelect);
            }
            reviewed.push(Reviewed {
                id: id.clone(),
                path: c.path.clone(),
                requirements: c.qualifications.iter().map(|q| q.requirement).collect(),
            });
        }
        Ok(Self {
            binding: Binding {
                scan: plan.scan_identity().clone(),
                plan: plan.identity(),
                revision,
                stamp: Arc::new(()),
            },
            plan: Arc::downgrade(plan),
            candidates: reviewed,
        })
    }
    pub fn binding(&self) -> &Binding {
        &self.binding
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Established,
    Blocked,
    Insufficient,
    Cancelled,
    Failed,
    Superseded,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Namespace,
    PolicyContext,
    MountStatus,
    ProcessInventory,
}
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reason {
    Matched,
    NotExamined,
    Added,
    Missing,
    Replaced,
    KindChanged,
    MetadataChanged,
    MetadataUnavailable,
    LinksChanged,
    WeakIdentity,
    NamespaceUnconfirmed,
    IncompleteWalk,
    DirectoryChanged,
    Unreadable(i32),
    UnobservedContext,
    RootUnresolved,
    RootChanged,
    AttachmentIncomplete,
    CompetingObservation,
    UnsupportedTopology,
    ConfigInaccessible,
    ConfigRejected,
    ConfigBinding,
    ConfigChanged,
    Environment,
    ToolContext,
    PolicyChanged,
    ProtectedDescendant,
    SpecialEntry,
    Boundary,
    MountCoverage,
    MountChanged,
    Process(process::Use),
    NoUseObserved,
    PartialCoverage,
    CannotEstablishAbsence,
    UnimplementedRequirement,
    Cancelled,
    Superseded,
    InspectionFailed,
}
impl std::fmt::Display for Reason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Matched => "matched during inspection",
            Self::NotExamined => "not examined",
            Self::Added => "entry added",
            Self::Missing => "entry missing",
            Self::Replaced => "object replaced",
            Self::KindChanged => "entry kind changed",
            Self::MetadataChanged => "metadata changed",
            Self::MetadataUnavailable => "required metadata unavailable",
            Self::LinksChanged => "link count changed",
            Self::WeakIdentity => "allocation identity incomplete",
            Self::IncompleteWalk => "namespace walk incomplete",
            Self::NamespaceUnconfirmed => "entry spelling unconfirmed",
            Self::DirectoryChanged => "directory changed during inspection",
            Self::Unreadable(errno) => return write!(f, "read failed (errno {errno})"),
            Self::UnobservedContext => "project or registry context incomplete",
            Self::RootUnresolved => "root binding unresolved",
            Self::RootChanged => "root or alias binding changed",
            Self::AttachmentIncomplete => "attachment evidence incomplete",
            Self::CompetingObservation => "competing materialized observation",
            Self::UnsupportedTopology => "root relationship unsupported",
            Self::ConfigInaccessible => "applicable configuration inaccessible",
            Self::ConfigRejected => "configuration or location setting unsupported",
            Self::ConfigBinding => "configuration binding unresolved",
            Self::ConfigChanged => "configuration changed during observation",
            Self::Environment => "environment input unresolved",
            Self::ToolContext => "tool-derived location cannot be reproduced passively",
            Self::PolicyChanged => "reviewed policy evidence changed",
            Self::ProtectedDescendant => "protected content detected",
            Self::SpecialEntry => "special entry requires further review",
            Self::Boundary => "filesystem boundary detected",
            Self::MountCoverage => "mount coverage incomplete",
            Self::MountChanged => "mount table changed",
            Self::Process(usage) => usage.description(),
            Self::NoUseObserved => "no use observed in examined coverage",
            Self::PartialCoverage => "process coverage incomplete",
            Self::CannotEstablishAbsence => "application stop cannot be established",
            Self::UnimplementedRequirement => "requirement has no live observer",
            Self::Cancelled => "cancelled",
            Self::Superseded => "superseded",
            Self::InspectionFailed => "inspection failed",
        })
    }
}
#[derive(Debug, Clone)]
pub struct Check {
    pub requirement: Requirement,
    pub state: State,
    pub source: Source,
    pub reason: Reason,
    pub path: Option<PathBuf>,
    pub start: SystemTime,
    pub duration: Duration,
}
#[derive(Debug, Clone)]
pub struct Unit {
    pub id: CandidateId,
    pub path: PathBuf,
    pub outcome: Outcome,
    pub checks: Vec<Check>,
    pub findings: Vec<Finding>,
    pub entries: usize,
    pub examined: bool,
    pub registry: RegistryStatus,
    pub root_context: RootContext,
    pub needs_new_plan: bool,
    pub access_time_differences: usize,
    pub uses: Vec<ResourceUse>,
    pub omitted_uses: usize,
}
impl Unit {
    // Limit presentation memory without losing the strongest observed condition.
    fn record_use(&mut self, r: ResourceUse) {
        const LIMIT: usize = 64;
        if self.uses.contains(&r) {
            return;
        }
        if self.uses.len() < LIMIT {
            self.uses.push(r);
            return;
        }
        self.omitted_uses += 1;
        // Keep at least one representative of every usage. The number of
        // kinds is strictly below the limit, so a repeat can always give way.
        if !self.uses.iter().any(|s| s.usage == r.usage)
            && let Some(i) = self
                .uses
                .iter()
                .enumerate()
                .position(|(i, item)| self.uses[..i].iter().any(|s| s.usage == item.usage))
        {
            self.uses[i] = r;
        }
    }
}
#[derive(Debug, Clone)]
pub struct Report {
    pub(crate) binding: Binding,
    pub(crate) start: SystemTime,
    pub(crate) elapsed: Duration,
    pub(crate) filesystem_time: Duration,
    pub(crate) policy_time: Duration,
    pub(crate) topology_time: Duration,
    pub(crate) process_time: Duration,
    pub(crate) coverage: Coverage,
    pub(crate) units: Vec<Unit>,
}
impl Report {
    pub fn binding(&self) -> &Binding {
        &self.binding
    }
    pub fn units(&self) -> &[Unit] {
        &self.units
    }
    pub fn start(&self) -> SystemTime {
        self.start
    }
    pub fn elapsed(&self) -> Duration {
        self.elapsed
    }
    pub fn filesystem_time(&self) -> Duration {
        self.filesystem_time
    }
    /// Once per request, separate from per-candidate scope construction.
    pub fn topology_time(&self) -> Duration {
        self.topology_time
    }
    pub fn policy_time(&self) -> Duration {
        self.policy_time
    }
    pub fn process_time(&self) -> Duration {
        self.process_time
    }
    pub fn coverage(&self) -> &Coverage {
        &self.coverage
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Progress {
    Filesystem { unit: usize, total: usize },
    Processes,
    Finished,
}
pub type Index = HashMap<AllocId, Vec<usize>>;

impl Request {
    pub(crate) fn initial_report(
        &self,
        start: SystemTime,
        outcome: Outcome,
        reason: Reason,
    ) -> Report {
        let mut report = Report {
            binding: self.binding.clone(),
            start,
            elapsed: Duration::ZERO,
            filesystem_time: Duration::ZERO,
            policy_time: Duration::ZERO,
            topology_time: Duration::ZERO,
            process_time: Duration::ZERO,
            coverage: Coverage::default(),
            units: Vec::new(),
        };
        // Materialize all result slots before I/O, even if the request has already expired.
        for reviewed in &self.candidates {
            let checks = reviewed
                .requirements
                .iter()
                .map(|&requirement| Check {
                    requirement,
                    state: State::NotEvaluated,
                    source: source(requirement),
                    reason: reason.clone(),
                    path: None,
                    start: report.start,
                    duration: Duration::ZERO,
                })
                .collect();
            report.units.push(Unit {
                id: reviewed.id.clone(),
                path: reviewed.path.clone(),
                outcome,
                checks,
                findings: Vec::new(),
                entries: 0,
                examined: false,
                registry: RegistryStatus::Unobserved,
                root_context: RootContext::default(),
                needs_new_plan: false,
                access_time_differences: 0,
                uses: Vec::new(),
                omitted_uses: 0,
            });
        }
        report
    }
    fn index_unit(
        &self,
        unit: &Unit,
        owner: usize,
        index: &mut Index,
        directories: &mut std::collections::BTreeMap<
            crate::platform::FileId,
            crate::storage::NodeId,
        >,
        stop: &dyn Fn() -> bool,
    ) {
        // An open vnode can survive the disappearance of its reviewed name.
        let Some(plan) = self.plan.upgrade() else {
            return;
        };
        let Some(observation) = plan
            .candidate(&unit.id)
            .ok()
            .and_then(|c| c.single_observation())
        else {
            return;
        };
        let mut pending = vec![observation.assessment.node];
        while let Some(id) = pending.pop() {
            if stop() {
                return;
            }
            let node = plan.scan().node(id);
            if node.is_dir() {
                directories.insert(node.file_id(), id);
            }
            if let Some(key) = node.object_id() {
                let owners = index.entry(key).or_default();
                if owners.last() != Some(&owner) {
                    owners.push(owner)
                }
            }
            pending.extend(node.children());
        }
    }

    pub fn inspect(
        &self,
        files: &dyn FileObserver,
        processes: &dyn ProcessObserver,
        stop: &dyn Fn() -> bool,
        progress: &dyn Fn(Progress),
    ) -> Report {
        self.inspect_at(files, processes, stop, progress, SystemTime::now())
    }
    fn inspect_at(
        &self,
        files: &dyn FileObserver,
        processes: &dyn ProcessObserver,
        stop: &dyn Fn() -> bool,
        progress: &dyn Fn(Progress),
        start: SystemTime,
    ) -> Report {
        let now = Instant::now();
        let mut report = self.initial_report(start, Outcome::Insufficient, Reason::NotExamined);
        let mut index = Index::new();
        let stopped = || stop() || self.plan.strong_count() == 0;
        let topology_start = Instant::now();
        let topology = self
            .plan
            .upgrade()
            .and_then(|plan| context::Topology::new(plan.scan(), &stopped));
        report.topology_time = topology_start.elapsed();
        let mount_start = now.elapsed();
        let mounts = (!stopped()).then(|| files.mounts()).and_then(Result::ok);
        report.filesystem_time += now.elapsed().saturating_sub(mount_start);
        let mut observations = Vec::with_capacity(report.units.len());
        for (i, unit) in report.units.iter_mut().enumerate() {
            let Some(topology) = topology.as_ref().filter(|_| !stopped()) else {
                break;
            };
            progress(Progress::Filesystem {
                unit: i + 1,
                total: self.candidates.len(),
            });
            unit.examined = true;
            let time = Instant::now();
            let mut evidence = evidence::Evidence::default();
            evidence.sample(&unit.path, mounts.as_ref(), Origin::InitialMounts);
            let mut dirs = std::collections::BTreeMap::new();
            self.index_unit(unit, i, &mut index, &mut dirs, &stopped);
            let policy = filesystem::inspect(
                (&self.plan, topology, dirs),
                unit,
                files,
                mounts.as_ref(),
                &stopped,
                start + now.elapsed(),
                &mut evidence,
            );
            observations.push(evidence);
            report.policy_time += policy;
            report.filesystem_time += time.elapsed().saturating_sub(policy);
        }
        let final_phase = Instant::now();
        let after = (!stopped()).then(|| files.mounts()).and_then(Result::ok);
        let mount_elapsed = now.elapsed().saturating_sub(mount_start);
        for (unit, mut evidence) in report.units.iter_mut().zip(observations) {
            evidence.finish_mounts(&unit.path, mounts.as_ref(), after.as_ref());
            evidence.publish(unit, start + mount_start, mount_elapsed);
        }
        report.filesystem_time += final_phase.elapsed();
        if !stopped() {
            progress(Progress::Processes);
            let t = Instant::now();
            let start = start + now.elapsed();
            report.coverage = processes.observe(&index, &stopped, &mut |owner, resource| {
                if let Some(unit) = report.units.get_mut(owner) {
                    unit.record_use(resource)
                }
            });
            report.process_time = t.elapsed();
            for unit in &mut report.units {
                let writer = unit.uses.iter().any(|u| u.usage.writer());
                for c in &mut unit.checks {
                    if c.source != Source::ProcessInventory {
                        continue;
                    }
                    c.start = start;
                    c.duration = report.process_time;
                    c.state = if c.requirement == Requirement::NoActiveWriter && writer {
                        State::Unsatisfied
                    } else {
                        State::Indeterminate
                    };
                    c.reason = if c.state == State::Unsatisfied {
                        Reason::Process(
                            unit.uses
                                .iter()
                                .find(|u| u.usage.writer())
                                .map_or(process::Use::Unknown, |u| u.usage),
                        )
                    } else if c.requirement == Requirement::Policy(Precondition::AppStopped) {
                        Reason::CannotEstablishAbsence
                    } else if !unit.uses.is_empty() {
                        Reason::Process(unit.uses[0].usage)
                    } else if report.coverage.partial() {
                        Reason::PartialCoverage
                    } else {
                        Reason::NoUseObserved
                    };
                }
            }
        }
        for u in &mut report.units {
            u.outcome = if self.plan.strong_count() == 0
                || u.findings.iter().any(|f| f.reason == Reason::Superseded)
            {
                Outcome::Superseded
            } else if stop() || u.findings.iter().any(|f| f.reason == Reason::Cancelled) {
                Outcome::Cancelled
            } else if u.needs_new_plan
                || u.checks.iter().any(|c| c.state == State::Unsatisfied)
                || u.uses.iter().any(|r| r.usage.known_use())
            {
                Outcome::Blocked
            } else if u
                .findings
                .iter()
                .any(|f| f.reason == Reason::InspectionFailed)
            {
                Outcome::Failed
            } else if !u.checks.is_empty() && u.checks.iter().all(|c| c.state == State::Satisfied) {
                Outcome::Established
            } else {
                Outcome::Insufficient
            };
        }
        progress(Progress::Finished);
        report.elapsed = now.elapsed();
        report
    }
}
fn source(r: Requirement) -> Source {
    match r {
        Requirement::NoActiveWriter | Requirement::Policy(Precondition::AppStopped) => {
            Source::ProcessInventory
        }
        Requirement::FilesystemBoundaryAbsent => Source::MountStatus,
        Requirement::Policy(
            Precondition::NoProtectedDescendants | Precondition::ClassificationConfirmed,
        ) => Source::PolicyContext,
        _ => Source::Namespace,
    }
}
