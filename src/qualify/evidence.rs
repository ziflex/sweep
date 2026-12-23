//! Bounded diagnostic summaries for the filesystem inspection interval.
use super::{Mounts, Reason, Source, Unit};
use crate::plan::{QualificationState as Q, Requirement};
use crate::policy::Precondition as P;
use crate::storage::NodeId;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Origin {
    Listing,
    Recheck,
    Registry,
    RootContext,
    Replay,
    InitialMounts,
    FinalMounts,
    DirectoryStatus,
    Device,
    MountComparison,
}

impl Origin {
    pub fn label(self) -> &'static str {
        match self {
            Self::Listing => "namespace",
            Self::Recheck => "directory recheck",
            Self::RootContext => "root context",
            Self::Registry => "registered locations",
            Self::Replay => "policy replay",
            Self::InitialMounts => "initial mount table",
            Self::FinalMounts => "final mount table",
            Self::DirectoryStatus => "directory mount status",
            Self::Device => "device transition",
            Self::MountComparison => "mount coverage",
        }
    }
    /// The corresponding check gives the inspection interval for this origin.
    pub fn source(self) -> Source {
        match self {
            Self::Listing | Self::Recheck => Source::Namespace,
            Self::Registry | Self::RootContext | Self::Replay => Source::PolicyContext,
            _ => Source::MountStatus,
        }
    }
}

/// One representative per condition and origin in the corresponding check interval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub origin: Origin,
    pub reason: Reason,
    pub path: PathBuf,
    pub count: usize,
}

impl Finding {
    pub fn contradicts(&self, requirement: Requirement) -> bool {
        match requirement {
            Requirement::Policy(P::IdentityRevalidated) => matches!(
                self.reason,
                Reason::Missing | Reason::Replaced | Reason::KindChanged
            ),
            Requirement::Policy(P::ObservationComplete) => matches!(
                self.reason,
                Reason::Added
                    | Reason::Missing
                    | Reason::Replaced
                    | Reason::KindChanged
                    | Reason::LinksChanged
                    | Reason::MetadataChanged
                    | Reason::DirectoryChanged
            ),
            Requirement::Policy(P::NoProtectedDescendants) => {
                self.reason == Reason::ProtectedDescendant
            }
            Requirement::Policy(P::ClassificationConfirmed) => self.reason == Reason::PolicyChanged,
            Requirement::FilesystemBoundaryAbsent => self.reason == Reason::Boundary,
            _ => false,
        }
    }
    fn drift(&self) -> bool {
        self.contradicts(Requirement::Policy(P::ObservationComplete))
            || matches!(
                self.reason,
                Reason::PolicyChanged
                    | Reason::ProtectedDescendant
                    | Reason::Boundary
                    | Reason::RootChanged
                    | Reason::CompetingObservation
            )
    }
}

/// Findings, the mount samples each alias still needs, and the sources
/// whose observation ran to its end.
#[derive(Default)]
pub(super) struct Evidence(
    Vec<Finding>,
    BTreeMap<(PathBuf, NodeId), [bool; 2]>,
    Vec<Source>,
);

impl Evidence {
    /// Records that the observation behind `source` ran to its end. A check
    /// of a source without this mark is never satisfied: finding nothing
    /// only counts when something looked.
    pub(super) fn completed(&mut self, source: Source) {
        if !self.2.contains(&source) {
            self.2.push(source);
        }
    }

    pub(super) fn record(&mut self, origin: Origin, reason: Reason, path: &Path) {
        // Errno values are details, not additional buckets. Keep the same
        // representative regardless of enumeration or worker order.
        if let Some(f) = self.0.iter_mut().find(|f| {
            f.origin == origin
                && std::mem::discriminant(&f.reason) == std::mem::discriminant(&reason)
        }) {
            f.count = f.count.saturating_add(1);
            if (path, &reason) < (f.path.as_path(), &f.reason) {
                f.path = path.to_owned();
                f.reason = reason;
            }
        } else {
            self.0.push(Finding {
                origin,
                reason,
                path: path.to_owned(),
                count: 1,
            });
        }
    }

    pub(super) fn has(&self, source: Source) -> bool {
        self.0.iter().any(|f| f.origin.source() == source)
    }

    pub(super) fn root_status(&self) -> super::RootContextStatus {
        use super::RootContextStatus as Status;
        let mut status = Status::Equivalent;
        for finding in &self.0 {
            if finding.origin == Origin::RootContext {
                if matches!(
                    finding.reason,
                    Reason::RootChanged | Reason::CompetingObservation
                ) {
                    return Status::Changed;
                }
                status = Status::Incomplete;
            }
        }
        status
    }

    pub(super) fn alias(&mut self, path: PathBuf, node: NodeId, round: usize) {
        self.1.entry((path, node)).or_default()[round] = true;
    }

    pub(super) fn sample(&mut self, root: &Path, table: Option<&Mounts>, phase: Origin) {
        let Some(table) = table.filter(|t| !t.is_empty()) else {
            self.record(phase, Reason::MountCoverage, root);
            return;
        };
        for path in table.keys().filter(|p| p.starts_with(root)) {
            self.record(phase, Reason::Boundary, path);
        }
    }

    pub(super) fn finish_mounts(
        &mut self,
        root: &Path,
        before: Option<&Mounts>,
        after: Option<&Mounts>,
    ) {
        for ((alias, _), applicable) in std::mem::take(&mut self.1) {
            if applicable[0] {
                self.sample(&alias, before, Origin::InitialMounts);
            }
            if applicable[1] {
                self.sample(&alias, after, Origin::FinalMounts);
            }
            if applicable == [true, true] {
                self.compare_enclosing_mounts(&alias, before, after);
            } else {
                self.record(Origin::MountComparison, Reason::MountCoverage, &alias);
            }
        }
        self.sample(root, after, Origin::FinalMounts);
        self.compare_enclosing_mounts(root, before, after);

        // Both tables were read. What they lacked is a finding above.
        if [before, after]
            .iter()
            .all(|table| table.is_some_and(|t| !t.is_empty()))
        {
            self.completed(Source::MountStatus);
        }
    }

    fn compare_enclosing_mounts(
        &mut self,
        root: &Path,
        before: Option<&Mounts>,
        after: Option<&Mounts>,
    ) {
        if let (Some(a), Some(b)) = (before, after)
            && !a.is_empty()
            && !b.is_empty()
        {
            for ancestor in root.ancestors().skip(1) {
                if a.get(ancestor) != b.get(ancestor) {
                    self.record(Origin::MountComparison, Reason::MountChanged, ancestor);
                }
            }
        }
    }

    pub(super) fn publish(mut self, unit: &mut Unit, start: SystemTime, elapsed: Duration) {
        self.0
            .sort_unstable_by(|a, b| (a.origin, &a.reason).cmp(&(b.origin, &b.reason)));
        unit.needs_new_plan = self.0.iter().any(Finding::drift);
        for c in &mut unit.checks {
            if c.source == Source::ProcessInventory {
                continue;
            }
            if c.source == Source::MountStatus {
                c.start = start;
                c.duration = elapsed;
            }
            if c.source == Source::Namespace
                && !matches!(
                    c.requirement,
                    Requirement::Policy(P::ObservationComplete | P::IdentityRevalidated)
                )
            {
                c.state = Q::Indeterminate;
                c.reason = Reason::UnimplementedRequirement;
                continue;
            }
            let mut applicable = self.0.iter().filter(|f| f.origin.source() == c.source);
            let contradiction = applicable.clone().find(|f| f.contradicts(c.requirement));
            let first = applicable.next();
            // An observation that did not finish and recorded no gap must
            // not read as a match.
            let observed = self.2.contains(&c.source);
            c.state = if contradiction.is_some() {
                Q::Unsatisfied
            } else if first.is_some() || !observed {
                Q::Indeterminate
            } else {
                Q::Satisfied
            };
            if let Some(f) = contradiction.or(first) {
                c.reason = f.reason.clone();
                c.path = Some(f.path.clone());
            } else if observed {
                c.reason = Reason::Matched;
            } else {
                c.reason = Reason::NotExamined;
            }
        }
        unit.findings = self.0;
    }
}
