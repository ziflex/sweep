//! The vocabulary of cleanup policy: what removing a classified artifact
//! would cost (impacts), what must be established first (preconditions),
//! how it is assessed overall (disposition), and on which evidence.
//!
//! None of these words is a permission. A disposition is an assessment of
//! consequences; nothing in this module, or anywhere in the crate, turns an
//! assessment into an authorization (docs/policy.md, *Invariants*).

use crate::classify::model::name_enum;

name_enum! {
    /// The overall assessment of removing an artifact. Never a permission.
    Disposition {
        /// Can be regenerated under documented conditions; the
        /// preconditions still apply.
        Regenerable => "regenerable",
        /// Removal needs additional validation (the preconditions).
        Conditional => "conditional",
        /// The tool has a supported mechanism of its own (a command, a
        /// setting, a built-in retention) that should be used instead.
        ToolManaged => "tool-managed",
        /// Not enough evidence to assess removal.
        Unknown => "unknown",
        /// Expected to be preserved during normal cleanup.
        Retain => "retain",
        /// Sensitive, authoritative or potentially irreplaceable.
        Protected => "protected",
    }
}

impl Disposition {
    /// How strongly the disposition argues against removal; larger is more
    /// restrictive. Explicit (declaration order is not a contract).
    pub const fn restrictiveness(self) -> u8 {
        match self {
            Disposition::Regenerable => 0,
            Disposition::Conditional => 1,
            Disposition::ToolManaged => 2,
            Disposition::Unknown => 3,
            Disposition::Retain => 4,
            Disposition::Protected => 5,
        }
    }

    /// The more restrictive of `self` and `floor`. Combination never lowers
    /// a disposition.
    pub const fn at_least(self, floor: Disposition) -> Disposition {
        if floor.restrictiveness() > self.restrictiveness() {
            floor
        } else {
            self
        }
    }

    /// Dispositions that describe *how* removal could be considered
    /// (regenerable, conditional, tool-managed), as opposed to those that
    /// argue against it or admit ignorance. Still not a permission: every
    /// affirmative assessment carries preconditions.
    pub const fn is_affirmative(self) -> bool {
        self.restrictiveness() < Disposition::Unknown.restrictiveness()
    }

    /// Protected or retain: weak evidence may make an assessment *more*
    /// restrictive, never less, so these apply whatever the confidence.
    pub const fn is_restrictive(self) -> bool {
        self.restrictiveness() > Disposition::Unknown.restrictiveness()
    }
}

name_enum! {
    /// A potential consequence of removal. Several can apply.
    Impact {
        PermanentInformationLoss => "permanent-information-loss",
        SessionHistoryLoss => "session-history-loss",
        RecoveryCheckpointLoss => "recovery-checkpoint-loss",
        UncommittedChangesLoss => "uncommitted-changes-loss",
        AuthReset => "authentication-reset",
        ConfigReset => "configuration-reset",
        NetworkDownload => "network-download",
        ExpensiveRecomputation => "expensive-recomputation",
        TemporaryPerformanceDegradation => "temporary-performance-degradation",
        ApplicationInconsistency => "application-inconsistency",
        UnknownConsequences => "unknown-consequences",
    }
}

impl Impact {
    /// Impacts that lose information which cannot be recreated; any of them
    /// requires [`Precondition::LossAcknowledged`].
    pub const fn is_loss(self) -> bool {
        matches!(
            self,
            Impact::PermanentInformationLoss
                | Impact::SessionHistoryLoss
                | Impact::RecoveryCheckpointLoss
                | Impact::UncommittedChangesLoss
        )
    }
}

name_enum! {
    /// Something a future planner must establish, against the live system,
    /// before it may even propose an operation. Distinct from evidence
    /// (what the classification rests on) and from the disposition.
    Precondition {
        AppStopped => "application-stopped",
        NoActiveSession => "no-active-session",
        WorktreeClean => "git-worktree-clean",
        OwnershipEstablished => "repository-ownership-established",
        NoProtectedDescendants => "no-protected-descendants",
        DataRecoverable => "required-data-recoverable",
        ToolVersionEstablished => "tool-version-established",
        IdentityRevalidated => "live-identity-revalidated",
        LossAcknowledged => "information-loss-acknowledged",
        /// Parts of the subtree were not examined (unreadable, not scanned,
        /// skipped); they must be observed before anything is concluded
        /// about them.
        ObservationComplete => "complete-observation",
        /// The classification is inferred, not recognized; it must be
        /// corroborated.
        ClassificationConfirmed => "classification-confirmed",
        /// The policy's own evidence is a convention, not a documented or
        /// observed layout.
        LayoutVerified => "layout-verified",
    }
}

name_enum! {
    /// How an item of evidence was established, strongest first.
    EvidenceStatus {
        SourceConfirmed => "source-confirmed",
        Documented => "documented",
        ExperimentallyObserved => "experimentally-observed",
        Conventional => "conventional",
        Unverified => "unverified",
    }
}

impl EvidenceStatus {
    /// Larger is stronger. Explicit (declaration order is not a contract).
    pub const fn strength(self) -> u8 {
        match self {
            EvidenceStatus::SourceConfirmed => 4,
            EvidenceStatus::Documented => 3,
            EvidenceStatus::ExperimentallyObserved => 2,
            EvidenceStatus::Conventional => 1,
            EvidenceStatus::Unverified => 0,
        }
    }
}

macro_rules! bitset {
    ($(#[$m:meta])* $set:ident, $item:ident) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
        pub struct $set(u16);

        const _: () = assert!($item::ALL.len() <= 16);

        impl $set {
            pub const EMPTY: $set = $set(0);

            pub const fn of(items: &[$item]) -> $set {
                let mut bits = 0u16;
                let mut i = 0;
                while i < items.len() {
                    bits |= 1 << items[i] as u8;
                    i += 1;
                }
                $set(bits)
            }

            pub const fn with(self, item: $item) -> $set {
                $set(self.0 | 1 << item as u8)
            }

            pub const fn union(self, other: $set) -> $set {
                $set(self.0 | other.0)
            }

            pub const fn contains(self, item: $item) -> bool {
                self.0 & (1 << item as u8) != 0
            }

            /// Every item of `other` is in `self`.
            pub const fn includes(self, other: $set) -> bool {
                self.0 & other.0 == other.0
            }

            pub const fn is_empty(self) -> bool {
                self.0 == 0
            }

            pub fn len(self) -> usize {
                self.0.count_ones() as usize
            }

            /// Items in declaration order (deterministic).
            pub fn iter(self) -> impl Iterator<Item = $item> {
                $item::ALL.iter().copied().filter(move |i| self.contains(*i))
            }
        }
    };
}

bitset!(
    /// A set of [`Impact`]s.
    Impacts,
    Impact
);
bitset!(
    /// A set of [`Precondition`]s.
    Preconditions,
    Precondition
);

impl Impacts {
    /// Any impact that loses information.
    pub fn has_loss(self) -> bool {
        self.iter().any(Impact::is_loss)
    }
}

/// One item of evidence behind a policy: a key in the research source
/// inventory (docs/research/sources.md) and how it was established.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EvidenceRef {
    pub status: EvidenceStatus,
    pub source: &'static str,
}

/// A release version (`major.minor.patch`; pre-release tags are not
/// ordered and are recorded in the research documents instead).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl Version {
    pub const fn new(major: u32, minor: u32, patch: u32) -> Version {
        Version {
            major,
            minor,
            patch,
        }
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// The releases a policy's evidence applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Versions {
    /// Nothing is stated: behaves as an unknown version.
    Unstated,
    /// The evidence describes behaviour that does not depend on a release
    /// (a documented, long-standing layout).
    Stable,
    /// Qualified for `tool` releases `from <= v < until` (`until: None`:
    /// no upper bound was established, which is never the case for
    /// undocumented layouts).
    Range {
        tool: &'static str,
        from: Version,
        until: Option<Version>,
    },
}

/// The tool's own supported way of dealing with an artifact. Documentation
/// only: sweep never executes it (AGENTS.md principle 10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mechanism {
    /// A command of the tool.
    Command(&'static str),
    /// A setting that controls the tool's own retention.
    Setting(&'static str),
    /// An action in the tool's user interface.
    AppInterface(&'static str),
    /// The tool removes the artifact by itself (built-in retention).
    Automatic(&'static str),
}

/// Whether parts of an artifact are independent units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Granularity {
    /// The artifact is one unit: removing a part of it can leave the tool
    /// inconsistent.
    Whole,
    /// Each child is an independent unit (one worktree, one cache entry).
    Entries,
}

/// A cleanup policy: the consequences and prerequisites of removing the
/// artifacts that the listed classification rules describe.
#[derive(Debug, Clone, Copy)]
pub struct Policy {
    /// Stable identifier (documented in docs/policy.md).
    pub id: &'static str,
    /// Classification rule ids this policy applies to. Policies bind to
    /// rules, never to a kind: a `cache` is not regenerable because of its
    /// kind.
    pub rules: &'static [&'static str],
    /// Never [`Disposition::Unknown`]: unknown is the absence of a policy.
    pub disposition: Disposition,
    pub impacts: Impacts,
    pub preconditions: Preconditions,
    pub evidence: &'static [EvidenceRef],
    pub versions: Versions,
    pub mechanism: Option<Mechanism>,
    pub granularity: Granularity,
    /// Rules of nested entries whose consequences this policy already
    /// states (a worktree's `.git` and project structure). Validated by the
    /// registry; a protected policy is never coverable.
    pub covers: &'static [&'static str],
    pub explanation: &'static str,
}

impl Policy {
    pub const fn new(
        id: &'static str,
        rules: &'static [&'static str],
        disposition: Disposition,
    ) -> Policy {
        Policy {
            id,
            rules,
            disposition,
            impacts: Impacts::EMPTY,
            preconditions: Preconditions::EMPTY,
            evidence: &[],
            versions: Versions::Unstated,
            mechanism: None,
            granularity: Granularity::Whole,
            covers: &[],
            explanation: "",
        }
    }

    pub const fn impacts(mut self, i: &[Impact]) -> Policy {
        self.impacts = Impacts::of(i);
        self
    }

    pub const fn requires(mut self, p: &[Precondition]) -> Policy {
        self.preconditions = Preconditions::of(p);
        self
    }

    pub const fn evidence(mut self, e: &'static [EvidenceRef]) -> Policy {
        self.evidence = e;
        self
    }

    pub const fn versions(mut self, v: Versions) -> Policy {
        self.versions = v;
        self
    }

    pub const fn mechanism(mut self, m: Mechanism) -> Policy {
        self.mechanism = Some(m);
        self
    }

    pub const fn entries(mut self) -> Policy {
        self.granularity = Granularity::Entries;
        self
    }

    pub const fn covers(mut self, rules: &'static [&'static str]) -> Policy {
        self.covers = rules;
        self
    }

    pub const fn explain(mut self, text: &'static str) -> Policy {
        self.explanation = text;
        self
    }

    /// The strongest evidence status (0 when there is none).
    pub fn strength(&self) -> u8 {
        self.evidence
            .iter()
            .map(|e| e.status.strength())
            .max()
            .unwrap_or(0)
    }
}

/// Index of a policy in its registry's table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PolicyId(pub u16);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip_and_order_is_explicit() {
        for d in Disposition::ALL {
            assert_eq!(Disposition::parse(d.as_str()), Some(*d));
        }
        for i in Impact::ALL {
            assert_eq!(Impact::parse(i.as_str()), Some(*i));
        }
        for p in Precondition::ALL {
            assert_eq!(Precondition::parse(p.as_str()), Some(*p));
        }
        let mut r: Vec<u8> = Disposition::ALL
            .iter()
            .map(|d| d.restrictiveness())
            .collect();
        r.dedup();
        assert_eq!(r.len(), Disposition::ALL.len());
        assert_eq!(
            Disposition::Regenerable.at_least(Disposition::Protected),
            Disposition::Protected
        );
        assert_eq!(
            Disposition::Retain.at_least(Disposition::Conditional),
            Disposition::Retain
        );
        assert!(!Disposition::Unknown.is_affirmative());
        assert!(!Disposition::Unknown.is_restrictive());
    }

    #[test]
    fn sets_are_bitsets_in_declaration_order() {
        let s = Preconditions::of(&[Precondition::LossAcknowledged, Precondition::AppStopped]);
        assert_eq!(
            s.iter().collect::<Vec<_>>(),
            vec![Precondition::AppStopped, Precondition::LossAcknowledged]
        );
        assert!(s.includes(Preconditions::of(&[Precondition::AppStopped])));
        assert!(!Impacts::of(&[Impact::NetworkDownload]).has_loss());
        assert!(Impacts::of(&[Impact::SessionHistoryLoss]).has_loss());
    }
}
