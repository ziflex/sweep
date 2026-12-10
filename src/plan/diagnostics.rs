use super::{Candidate, Error, Finding, Observation, Profile, Status, check};
use crate::policy::{Boundary, Capability, CleanupUnit, Disposition, Effect, Reason};
use std::collections::BTreeMap;

macro_rules! diagnostic_reasons {
    ($($name:ident => ($code:literal, $label:literal)),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        pub enum DiagnosticReason { $($name),+ }

        impl DiagnosticReason {
            const ALL: &'static [Self] = &[$(Self::$name),+];

            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$name => $code),+ }
            }

            pub const fn label(self) -> &'static str {
                match self { $(Self::$name => $label),+ }
            }
        }
    };
}

diagnostic_reasons! {
    InsufficientEvidence => ("insufficient-classification-evidence", "Insufficient classification evidence"),
    IncompleteObservation => ("incomplete-observation", "Incomplete observation"),
    ChangedDuringScan => ("changed-during-scan", "Changed during scan"),
    CompetingObservation => ("competing-observation", "Competing observations"),
    IndependentTree => ("independent-tree", "Independent nested observation"),
    InconsistentAttachment => ("inconsistent-attachment", "Inconsistent tree attachment"),
    FilesystemBoundary => ("filesystem-boundary", "Filesystem boundary"),
    Protected => ("protected", "Protected content"),
    Retain => ("retain", "Retained content"),
    UnsupportedCapability => ("unsupported-capability", "Unsupported capability"),
    CoordinationRequired => ("coordination-required", "Coordination required"),
    WeakEvidence => ("weak-evidence", "Unqualified policy evidence"),
    UnknownVersion => ("unknown-version", "Unknown tool release"),
    VersionUnqualified => ("version-unqualified", "Unqualified tool release"),
    NoReleaseCorrespondence => ("no-release-correspondence", "Missing release correspondence"),
    MembershipUnqualified => ("membership-unqualified", "Unqualified membership evidence"),
    UnresolvedUnit => ("unresolved-unit", "Unresolved cleanup unit"),
    EnclosingUnit => ("enclosing-unit", "Enclosed cleanup unit"),
    UnsupportedProfile => ("unsupported-profile", "Outside the planning profile"),
    PolicyConflict => ("policy-conflict", "Conflicting policies"),
    PolicyRestriction => ("policy-restriction", "Policy restriction"),
}

use DiagnosticReason as D;

const REASON_COUNT: usize = D::ALL.len();
const _: () = assert!(REASON_COUNT <= u32::BITS as usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiagnosticSummary {
    pub profile: Option<Profile>,
    pub status: Status,
    pub reason: DiagnosticReason,
    pub candidate_count: usize,
    pub observation_count: usize,
}

#[derive(Default)]
struct Reasons(u32);

#[derive(Clone, Copy, Default)]
struct Count {
    candidates: usize,
    observations: usize,
}

impl Reasons {
    fn insert(&mut self, reason: D) {
        self.0 |= 1 << reason as u32;
    }

    fn iter(&self) -> impl Iterator<Item = D> {
        let mut bits = self.0;
        std::iter::from_fn(move || {
            if bits == 0 {
                return None;
            }
            let index = bits.trailing_zeros() as usize;
            bits &= bits - 1;
            Some(D::ALL[index])
        })
    }
}

pub(super) fn summarize(
    candidates: &[Candidate],
    stop: &dyn Fn() -> bool,
) -> Result<Vec<DiagnosticSummary>, Error> {
    let mut counts = BTreeMap::<_, [Count; REASON_COUNT]>::new();
    for candidate in candidates {
        check(stop)?;
        if candidate.status == Status::Potential {
            continue;
        }
        let (row_reasons, observations) = contributions(candidate, stop)?;
        let group = counts
            .entry((candidate.profile, candidate.status))
            .or_default();
        for reason in row_reasons.iter() {
            let slot = reason as usize;
            group[slot].candidates += 1;
            group[slot].observations += observations[slot];
        }
    }
    let mut summaries = Vec::new();
    for ((profile, status), group) in counts {
        for (&reason, count) in D::ALL.iter().zip(group) {
            if count.candidates > 0 {
                summaries.push(DiagnosticSummary {
                    profile,
                    status,
                    reason,
                    candidate_count: count.candidates,
                    observation_count: count.observations,
                });
            }
        }
    }
    summaries
        .sort_unstable_by_key(|s| (s.profile.is_none(), s.profile, s.status, s.reason.as_str()));
    Ok(summaries)
}

fn contributions(
    candidate: &Candidate,
    stop: &dyn Fn() -> bool,
) -> Result<(Reasons, [usize; REASON_COUNT]), Error> {
    let mut row_reasons = Reasons::default();
    let mut observations = [0; REASON_COUNT];
    let mut view_count = 0;
    for view in candidate.observations() {
        check(stop)?;
        view_count += 1;
        let reasons = observation_reasons(view);
        row_reasons.0 |= reasons.0;
        for reason in reasons.iter() {
            observations[reason as usize] += 1;
        }
    }
    for reason in candidate
        .findings()
        .iter()
        .copied()
        .filter_map(finding_reason)
    {
        row_reasons.insert(reason);
    }
    if candidate.assessment().capability == Capability::Unsupported {
        row_reasons.insert(D::UnsupportedCapability);
    }
    if candidate.single_observation().is_none() {
        row_reasons.insert(D::UnresolvedUnit);
        observations[D::CompetingObservation as usize] = view_count;
    }
    Ok((row_reasons, observations))
}

impl Candidate {
    /// The same contributions used by the full-plan summaries. A reason
    /// imposed only on the consolidated unit has zero contributing views.
    pub fn diagnostic_reasons(
        &self,
        stop: &dyn Fn() -> bool,
    ) -> Result<Vec<(DiagnosticReason, usize)>, Error> {
        let (reasons, counts) = contributions(self, stop)?;
        Ok(reasons.iter().map(|r| (r, counts[r as usize])).collect())
    }
}

fn finding_reason(finding: Finding) -> Option<D> {
    Some(match finding {
        Finding::InsufficientCargoEvidence => D::InsufficientEvidence,
        Finding::IncompleteObservation => D::IncompleteObservation,
        Finding::ChangedDuringScan => D::ChangedDuringScan,
        Finding::FilesystemBoundary => D::FilesystemBoundary,
        Finding::IndependentTree { .. } => D::IndependentTree,
        Finding::CompetingObservation { .. } => D::CompetingObservation,
        Finding::Enclosed { .. } => D::EnclosingUnit,
        Finding::UnsupportedProfile => D::UnsupportedProfile,
        Finding::PolicyRestriction => return None,
    })
}

fn observation_reasons(view: &Observation) -> Reasons {
    let a = &view.assessment;
    let mut reasons = Reasons::default();
    for reason in view.findings.iter().copied().filter_map(finding_reason) {
        reasons.insert(reason);
    }
    for reason in &a.reasons {
        if let Some(reason) = policy_reason(*reason) {
            reasons.insert(reason);
        }
    }
    if let Some(reason) = restrictive(a.disposition) {
        reasons.insert(reason);
    }
    if let CleanupUnit::Unresolved(boundary) = a.unit {
        reasons.insert(match boundary {
            Boundary::WithinUnit { .. } | Boundary::CrossTree { .. } => D::EnclosingUnit,
            _ => D::UnresolvedUnit,
        });
    }
    if a.capability == Capability::Unsupported {
        reasons.insert(D::UnsupportedCapability);
    }
    if a.capability == Capability::Coordinated
        || a.effects.iter().any(|effect| {
            matches!(
                effect,
                Effect::RepositoryMetadata
                    | Effect::ApplicationIndex
                    | Effect::SharedConfiguration
                    | Effect::SharedHistory
            )
        })
    {
        reasons.insert(D::CoordinationRequired);
    }
    if reasons.0 == 0 && view.findings.contains(&Finding::PolicyRestriction) {
        reasons.insert(D::PolicyRestriction);
    }
    reasons
}

fn restrictive(disposition: Disposition) -> Option<D> {
    match disposition {
        Disposition::Protected => Some(D::Protected),
        Disposition::Retain => Some(D::Retain),
        _ => None,
    }
}

fn policy_reason(reason: Reason) -> Option<D> {
    Some(match reason {
        Reason::Unclassified
        | Reason::Ambiguous { .. }
        | Reason::Inferred { .. }
        | Reason::Inherited { .. }
        | Reason::Contextual { .. } => D::InsufficientEvidence,
        Reason::NoMetadata | Reason::NotExamined { .. } | Reason::Incomplete => {
            D::IncompleteObservation
        }
        Reason::WeakEvidence { .. } => D::WeakEvidence,
        Reason::UnknownVersion { .. } => D::UnknownVersion,
        Reason::VersionUnqualified { .. } => D::VersionUnqualified,
        Reason::NoReleaseCorrespondence { .. } => D::NoReleaseCorrespondence,
        Reason::MembershipUnqualified { .. } => D::MembershipUnqualified,
        Reason::Conflict { .. } => D::PolicyConflict,
        Reason::Descendants { strictest, .. } => return restrictive(strictest),
        Reason::MountPoint | Reason::FilesystemBoundary { .. } => D::FilesystemBoundary,
        Reason::EnclosingUnit { .. } | Reason::CompanionOf { .. } => D::EnclosingUnit,
        Reason::NestedTree { .. } => D::IndependentTree,
        Reason::InconsistentAttachment { .. } => D::InconsistentAttachment,
        Reason::DuplicateObservation { .. } => D::CompetingObservation,
        Reason::NoPolicy { .. }
        | Reason::Covered { .. }
        | Reason::SymbolicLink
        | Reason::SharedAllocations => return None,
    })
}
