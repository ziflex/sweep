//! The vocabulary of cleanup policy: what removing a classified artifact
//! would cost (impacts), what must be established first (preconditions),
//! how the artifact family is assessed (disposition), whether sweep has an
//! understood way to remove it itself (capability), what one removable unit
//! is (unit model) and what removing it touches (effects), all on evidence
//! whose claims and version applicability are stated.
//!
//! None of these words is a permission. A disposition is an assessment of
//! consequences and a capability is an assessment of sweep's own approach;
//! nothing in this module, or anywhere in the crate, turns either into an
//! authorization (docs/policy.md, *Invariants*). Sweep never delegates
//! cleanup to a tool: what a tool does itself is recorded as
//! [`Lifecycle`] *evidence* and has no execution surface (AGENTS.md
//! principle 19).

use crate::classify::model::{Ecosystem, Rule, name_enum};

name_enum! {
    /// The assessment of an artifact family: what kind of data it is with
    /// respect to removal. Never a permission, and independent of
    /// [`Capability`] (a regenerable artifact may have no supported
    /// approach; a native-capable one still has preconditions).
    Disposition {
        /// Reproducible under established conditions; the preconditions
        /// still apply.
        Regenerable => "regenerable",
        /// Removal depends on additional qualification (the preconditions).
        Conditional => "conditional",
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
            Disposition::Unknown => 2,
            Disposition::Retain => 3,
            Disposition::Protected => 4,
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
    /// (regenerable, conditional), as opposed to those that argue against
    /// it or admit ignorance. Still not a permission: every affirmative
    /// assessment carries preconditions.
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
    /// Whether sweep has a sufficiently understood approach of its *own*
    /// to remove one unit of the artifact. Sweep never delegates cleanup to
    /// an external tool, command or application (AGENTS.md principle 19).
    /// Not a permission and not an implementation: no cleanup operation
    /// exists in this version.
    Capability {
        /// Removal can be expressed as sweep-controlled filesystem
        /// operations on a qualified, independently removable unit whose
        /// effects stay inside the unit (and its companion files).
        Native => "native",
        /// Removal also requires coordinating application- or
        /// repository-specific state outside the unit (an index, a
        /// configuration entry, repository metadata, a live session).
        Coordinated => "coordinated",
        /// No sufficiently qualified approach exists.
        Unsupported => "unsupported",
    }
}

impl Capability {
    /// Larger is less supported. Explicit.
    pub const fn restrictiveness(self) -> u8 {
        match self {
            Capability::Native => 0,
            Capability::Coordinated => 1,
            Capability::Unsupported => 2,
        }
    }

    /// The less supported of `self` and `floor`; combination never raises
    /// a capability.
    pub const fn at_least(self, floor: Capability) -> Capability {
        if floor.restrictiveness() > self.restrictiveness() {
            floor
        } else {
            self
        }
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
    /// What removing one unit touches. A [`Capability::Native`] unit has
    /// only local effects ([`Effects::is_local`]).
    Effect {
        /// The resources inside the unit itself.
        UnitContents => "unit-contents",
        /// Sibling resources that belong to the unit (a SQLite database's
        /// `-wal`, `-shm` and `-journal` files).
        CompanionFiles => "companion-files",
        /// Metadata in another repository (a linked worktree's entry in
        /// `<repo>/.git/worktrees/<id>`).
        RepositoryMetadata => "repository-metadata",
        /// An application's index or records that refer to the unit (a
        /// database row, a transcript reference, a checkpoint list).
        ApplicationIndex => "application-index",
        /// Entries in a configuration file shared with other artifacts.
        SharedConfiguration => "shared-configuration",
        /// Lines of a history shared with other artifacts.
        SharedHistory => "shared-history",
        /// The effects were not established.
        Unbounded => "unbounded",
    }
}

name_enum! {
    /// What an item of evidence establishes. A layout (where something is)
    /// is not a consequence (what removing it costs), and neither is a
    /// regeneration path or a removal scope.
    Claim {
        /// Where the artifact lives and what it looks like.
        Layout => "layout",
        /// What removing it would cost (the policy's impacts).
        Consequences => "consequences",
        /// How and when it is recreated.
        Regeneration => "regeneration",
        /// That removing one unit affects only the stated effects.
        RemovalScope => "removal-scope",
        /// What the tool itself does with it ([`Lifecycle`]).
        Lifecycle => "lifecycle",
    }
}

name_enum! {
    /// How an item of evidence was established, strongest first.
    EvidenceStatus {
        SourceConfirmed => "source-confirmed",
        Documented => "documented",
        ExperimentallyObserved => "experimentally-observed",
        /// Observed in an experiment whose isolation (network, credential
        /// stores, write boundaries, supervision) was not established.
        /// Weaker than a controlled observation; never enough to qualify a
        /// regenerable disposition or a native capability.
        UncontrolledObservation => "uncontrolled-observation",
        Conventional => "conventional",
        Unverified => "unverified",
    }
}

impl EvidenceStatus {
    /// Larger is stronger. Explicit (declaration order is not a contract).
    pub const fn strength(self) -> u8 {
        match self {
            EvidenceStatus::SourceConfirmed => 5,
            EvidenceStatus::Documented => 4,
            EvidenceStatus::ExperimentallyObserved => 3,
            EvidenceStatus::UncontrolledObservation => 2,
            EvidenceStatus::Conventional => 1,
            EvidenceStatus::Unverified => 0,
        }
    }

    /// At least a controlled observation: strong enough to qualify an
    /// affirmative claim.
    pub const fn qualifies(self) -> bool {
        self.strength() >= EvidenceStatus::ExperimentallyObserved.strength()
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
bitset!(
    /// A set of [`Effect`]s.
    Effects,
    Effect
);
bitset!(
    /// A set of [`Claim`]s.
    Claims,
    Claim
);

impl Impacts {
    /// Any impact that loses information.
    pub fn has_loss(self) -> bool {
        self.iter().any(Impact::is_loss)
    }
}

impl Effects {
    /// The effects a native unit may have: its own contents and its
    /// companion files.
    pub const LOCAL: Effects = Effects::of(&[Effect::UnitContents, Effect::CompanionFiles]);

    /// Nothing outside the unit and its companion files is affected.
    pub const fn is_local(self) -> bool {
        Effects::LOCAL.includes(self)
    }
}

/// A release version (`major.minor.patch`).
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

/// One identified release of a tool, pre-release tag included
/// (`0.174.0-alpha.17` is not `0.174.0` and not `0.174.0-alpha.18`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Release {
    pub version: Version,
    pub pre: Option<&'static str>,
}

impl Release {
    pub const fn new(version: Version) -> Release {
        Release { version, pre: None }
    }

    pub const fn pre(version: Version, tag: &'static str) -> Release {
        Release {
            version,
            pre: Some(tag),
        }
    }
}

impl std::fmt::Display for Release {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.pre {
            Some(t) => write!(f, "{}-{t}", self.version),
            None => write!(f, "{}", self.version),
        }
    }
}

/// The releases an item of evidence applies to. Evidence never stretches
/// beyond what was read or observed: an observation of one pre-release
/// applies to that pre-release only, and a range needs its own basis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applicability {
    /// Nothing is stated or established.
    Unknown,
    /// The behaviour does not depend on the tool's release; `basis` is the
    /// evidence key that establishes this (a long-standing documented
    /// contract).
    Independent { basis: &'static str },
    /// Read or observed for exactly these releases.
    Exact {
        tool: &'static str,
        releases: &'static [Release],
    },
    /// Source read at a pinned revision. What the source says applies to a
    /// release only through an established [`Correspondence`] between that
    /// revision and the release; similar file names or layouts never
    /// establish one.
    Pinned {
        tool: &'static str,
        revision: &'static str,
        correspondence: Correspondence,
    },
    /// Documented for the releases `from <= v < until` (final releases
    /// only: a pre-release is never inside a range); `basis` is the
    /// evidence key that documents the range.
    Range {
        tool: &'static str,
        from: Version,
        until: Version,
        basis: &'static str,
    },
}

/// Whether the source revision behind [`Applicability::Pinned`] evidence is
/// established to be what a release was built from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Correspondence {
    /// Not established: the evidence describes the revision, not any
    /// installed binary. It never qualifies a release.
    Unestablished,
    /// An authoritative upstream record (a release tag pointing at the
    /// revision, a release manifest, build provenance) establishes that
    /// these releases were built from the revision; `basis` is the evidence
    /// key that documents the record.
    Established {
        releases: &'static [Release],
        basis: &'static str,
    },
}

impl Applicability {
    /// The tool whose version decides applicability, if any.
    pub const fn tool(&self) -> Option<&'static str> {
        match *self {
            Applicability::Unknown | Applicability::Independent { .. } => None,
            Applicability::Exact { tool, .. }
            | Applicability::Pinned { tool, .. }
            | Applicability::Range { tool, .. } => Some(tool),
        }
    }
}

/// One item of evidence behind a policy: a key in the research source
/// inventory (docs/research/sources.md), how it was established, what it
/// establishes, for which tool family and for which releases.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EvidenceRef {
    pub status: EvidenceStatus,
    pub source: &'static str,
    pub supports: Claims,
    /// The rules this evidence applies to, by their ecosystem (`None`: every
    /// rule of the policy). A policy that combines tool families keeps each
    /// family's evidence apart.
    pub family: Option<Ecosystem>,
    pub applies: Applicability,
}

impl EvidenceRef {
    /// Evidence of `status` from `source` establishing `claims` for every
    /// rule of the policy, with unknown applicability.
    pub const fn new(
        status: EvidenceStatus,
        source: &'static str,
        claims: &[Claim],
    ) -> EvidenceRef {
        EvidenceRef {
            status,
            source,
            supports: Claims::of(claims),
            family: None,
            applies: Applicability::Unknown,
        }
    }

    pub const fn family(mut self, e: Ecosystem) -> EvidenceRef {
        self.family = Some(e);
        self
    }

    pub const fn applies(mut self, a: Applicability) -> EvidenceRef {
        self.applies = a;
        self
    }

    /// Whether this evidence speaks about `rule` (its family).
    pub fn applies_to(&self, rule: &Rule) -> bool {
        self.family.is_none_or(|f| f == rule.ecosystem)
    }
}

name_enum! {
    /// How a tool deals with an artifact by itself.
    LifecycleKind {
        /// A command of the tool.
        Command => "command",
        /// A setting that controls the tool's own retention.
        Setting => "setting",
        /// An action in the tool's user interface.
        ApplicationAction => "application-action",
        /// The tool removes the artifact by itself.
        AutomaticRetention => "automatic-retention",
        /// The tool recreates the artifact by itself.
        Regeneration => "regeneration",
    }
}

/// What a tool does with an artifact by itself. **Research evidence about
/// the artifact's lifecycle, never an operation**: sweep does not execute
/// commands, change settings or drive applications (AGENTS.md principle
/// 19). There is deliberately no method on this type, and assessments do
/// not carry it; a future planner must not turn it into an operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lifecycle {
    pub kind: LifecycleKind,
    /// What the tool does, in words.
    pub describes: &'static str,
    /// What the tool's own mechanism touches, which can exceed the
    /// artifact (a command that also edits shared configuration).
    pub effects: Effects,
    /// The evidence key it is documented by (one of the policy's own).
    pub source: &'static str,
}

impl Lifecycle {
    pub const fn new(
        kind: LifecycleKind,
        describes: &'static str,
        effects: &[Effect],
        source: &'static str,
    ) -> Lifecycle {
        Lifecycle {
            kind,
            describes,
            effects: Effects::of(effects),
            source,
        }
    }
}

/// One token of a declarative member-name format. Matching works on the
/// stored name bytes only (never file contents), left to right, without
/// case folding or normalization.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token {
    /// Exactly these bytes.
    Lit(&'static str),
    /// A hyphenated UUID in lowercase hexadecimal (8-4-4-4-12).
    Uuid,
    /// One or more ASCII digits (greedy).
    Digits,
    /// Exactly one of these literals.
    OneOf(&'static [&'static str]),
}

/// Which entries of a collection belong to the tool's artifact family, by
/// name. A file kind or a position in a directory is *structure*; what the
/// tool writes there is established only by research that states the
/// names (docs/policy.md, *Units*).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Names {
    /// The research does not state the members' names: no entry is
    /// established to be the tool's artifact, whatever its kind.
    Unestablished,
    /// Names of one of these formats. `basis` is the evidence key that
    /// states the format (a `layout` claim of the policy's own evidence);
    /// membership is qualified only when that evidence is.
    Format {
        patterns: &'static [&'static [Token]],
        basis: &'static str,
    },
}

impl Names {
    /// Whether `name` has one of the formats (`None`: not established).
    pub fn matches(&self, name: &[u8]) -> Option<bool> {
        match *self {
            Names::Unestablished => None,
            Names::Format { patterns, .. } => Some(patterns.iter().any(|p| match_tokens(p, name))),
        }
    }

    /// The evidence key stating the format, if any.
    pub fn basis(&self) -> Option<&'static str> {
        match *self {
            Names::Unestablished => None,
            Names::Format { basis, .. } => Some(basis),
        }
    }
}

fn match_tokens(tokens: &[Token], name: &[u8]) -> bool {
    let Some((first, rest)) = tokens.split_first() else {
        return name.is_empty();
    };
    match *first {
        Token::Lit(l) => name
            .strip_prefix(l.as_bytes())
            .is_some_and(|tail| match_tokens(rest, tail)),
        Token::Uuid => name.len() >= 36 && is_uuid(&name[..36]) && match_tokens(rest, &name[36..]),
        Token::Digits => {
            let n = name.iter().take_while(|b| b.is_ascii_digit()).count();
            n > 0 && match_tokens(rest, &name[n..])
        }
        Token::OneOf(alts) => alts.iter().any(|a| {
            name.strip_prefix(a.as_bytes())
                .is_some_and(|tail| match_tokens(rest, tail))
        }),
    }
}

fn is_uuid(b: &[u8]) -> bool {
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_digit() || (b'a'..=b'f').contains(c),
        })
}

/// What one independently removable member of a collection is. A member
/// must be one *structurally* (kind, position, metadata), belong to the
/// tool's *artifact family* (its name has a researched format, or for
/// worktrees the typed gitfile evidence), and its membership must be
/// *qualified* (the format's evidence is, for the release).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Member {
    /// A regular file directly inside the collection with a name of
    /// `Names` (a symbolic link, a directory or anything else directly
    /// inside is *not* a member).
    File(Names),
    /// A directory directly inside the collection with a name of `Names`.
    Directory(Names),
    /// Each linked Git worktree anywhere inside the collection: a directory
    /// whose `.git` is a regular file carrying the `git.repository` label.
    /// Intermediate directories (Codex's hash buckets) are not members.
    LinkedWorktree,
}

impl Member {
    pub fn as_str(self) -> &'static str {
        match self {
            Member::File(_) => "regular-file",
            Member::Directory(_) => "directory",
            Member::LinkedWorktree => "linked-worktree",
        }
    }

    /// The name format, for file and directory members.
    pub fn names(self) -> Option<Names> {
        match self {
            Member::File(n) | Member::Directory(n) => Some(n),
            Member::LinkedWorktree => None,
        }
    }
}

/// How an artifact decomposes into independently removable units. Never
/// assumed: a policy states it, and `Unresolved` is the honest answer when
/// the research does not establish the boundaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnitModel {
    /// The described entry is one unit; nothing inside it is independently
    /// removable.
    Whole,
    /// The described entry is a collection of independently removable
    /// members; the collection itself is not a unit.
    Members(Member),
    /// The described file together with sibling files named by appending
    /// these suffixes is one unit (SQLite `-wal`, `-shm`, `-journal`).
    WithCompanions(&'static [&'static str]),
    /// The unit boundaries were not established.
    Unresolved,
}

impl UnitModel {
    pub fn as_str(self) -> &'static str {
        match self {
            UnitModel::Whole => "whole",
            UnitModel::Members(_) => "members",
            UnitModel::WithCompanions(_) => "with-companions",
            UnitModel::Unresolved => "unresolved",
        }
    }
}

/// SQLite companion files (WAL journaling, rollback journal).
pub const SQLITE_COMPANIONS: &[&str] = &["-wal", "-shm", "-journal"];

/// A cleanup policy: the consequences, prerequisites, unit boundaries and
/// effects of removing the artifacts that the listed classification rules
/// describe, and whether sweep has an understood approach of its own.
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
    /// Sweep's own approach to removing one unit (validated: native needs
    /// an affirmative disposition, resolved units, local effects and
    /// removal-scope evidence for every rule).
    pub capability: Capability,
    pub unit: UnitModel,
    /// What removing one unit touches.
    pub effects: Effects,
    pub impacts: Impacts,
    pub preconditions: Preconditions,
    pub evidence: &'static [EvidenceRef],
    /// What the tools themselves do (research evidence only).
    pub lifecycle: &'static [Lifecycle],
    /// Rules of nested entries whose consequences this policy already
    /// states (a worktree's `.git` and project structure). Validated by the
    /// registry; a protected policy is never coverable, and only a
    /// collection of qualified members covers.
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
            capability: Capability::Unsupported,
            unit: UnitModel::Whole,
            effects: Effects::of(&[Effect::UnitContents]),
            impacts: Impacts::EMPTY,
            preconditions: Preconditions::EMPTY,
            evidence: &[],
            lifecycle: &[],
            covers: &[],
            explanation: "",
        }
    }

    pub const fn capability(mut self, c: Capability) -> Policy {
        self.capability = c;
        self
    }

    pub const fn unit(mut self, u: UnitModel) -> Policy {
        self.unit = u;
        self
    }

    /// The complete effect set of removing one unit.
    pub const fn effects(mut self, e: &[Effect]) -> Policy {
        self.effects = Effects::of(e);
        self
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

    pub const fn lifecycle(mut self, l: &'static [Lifecycle]) -> Policy {
        self.lifecycle = l;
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

    /// Evidence that speaks about `rule` and establishes `claim`.
    pub fn evidence_for<'a>(
        &'a self,
        rule: &'a Rule,
        claim: Claim,
    ) -> impl Iterator<Item = &'a EvidenceRef> + 'a {
        self.evidence
            .iter()
            .filter(move |e| e.supports.contains(claim) && e.applies_to(rule))
    }

    /// The claim an affirmative disposition rests on: regeneration for a
    /// regenerable policy, consequences otherwise.
    pub const fn disposition_claim(&self) -> Claim {
        match self.disposition {
            Disposition::Regenerable => Claim::Regeneration,
            _ => Claim::Consequences,
        }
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
        for c in Capability::ALL {
            assert_eq!(Capability::parse(c.as_str()), Some(*c));
        }
        for i in Impact::ALL {
            assert_eq!(Impact::parse(i.as_str()), Some(*i));
        }
        for p in Precondition::ALL {
            assert_eq!(Precondition::parse(p.as_str()), Some(*p));
        }
        for e in Effect::ALL {
            assert_eq!(Effect::parse(e.as_str()), Some(*e));
        }
        for s in EvidenceStatus::ALL {
            assert_eq!(EvidenceStatus::parse(s.as_str()), Some(*s));
        }
        let mut r: Vec<u8> = Disposition::ALL
            .iter()
            .map(|d| d.restrictiveness())
            .collect();
        r.dedup();
        assert_eq!(r.len(), Disposition::ALL.len());
        let mut s: Vec<u8> = EvidenceStatus::ALL.iter().map(|s| s.strength()).collect();
        s.dedup();
        assert_eq!(s.len(), EvidenceStatus::ALL.len());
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
        assert_eq!(
            Capability::Native.at_least(Capability::Coordinated),
            Capability::Coordinated
        );
        assert_eq!(
            Capability::Unsupported.at_least(Capability::Native),
            Capability::Unsupported
        );
        assert!(!EvidenceStatus::UncontrolledObservation.qualifies());
        assert!(EvidenceStatus::ExperimentallyObserved.qualifies());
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
        assert!(Effects::of(&[Effect::UnitContents, Effect::CompanionFiles]).is_local());
        assert!(!Effects::of(&[Effect::UnitContents, Effect::SharedHistory]).is_local());
        assert!(!Effects::of(&[Effect::Unbounded]).is_local());
    }

    #[test]
    fn member_name_formats_match_bytes_exactly() {
        const SNAP: Names = Names::Format {
            patterns: &[
                &[
                    Token::Uuid,
                    Token::Lit("."),
                    Token::Digits,
                    Token::Lit("."),
                    Token::OneOf(&["sh", "ps1"]),
                ],
                &[Token::Uuid, Token::Lit("."), Token::OneOf(&["sh", "ps1"])],
            ],
            basis: "x",
        };
        let u = "019b0c4e-1a2b-7c3d-8e4f-0123456789ab";
        for ok in [
            format!("{u}.1765000000000000000.sh"),
            format!("{u}.7.ps1"),
            format!("{u}.sh"),
        ] {
            assert_eq!(SNAP.matches(ok.as_bytes()), Some(true), "{ok}");
        }
        for bad in [
            format!("{u}.sh.bak"),
            format!("{u}.tmp-17"),
            format!("{u}..sh"),
            format!("{u}.x.sh"),
            format!("{}.sh", u.to_uppercase()),
            format!("{}.sh", &u[1..]),
            format!("{}.sh", u.replace('-', "_")),
            "notes.sh".to_owned(),
            ".sh".to_owned(),
            String::new(),
        ] {
            assert_eq!(SNAP.matches(bad.as_bytes()), Some(false), "{bad}");
        }
        assert_eq!(SNAP.matches(&[0xff, b'.', b's', b'h']), Some(false));
        assert_eq!(Names::Unestablished.matches(b"anything"), None);
        assert_eq!(SNAP.basis(), Some("x"));
    }

    #[test]
    fn releases_keep_their_pre_release_identity() {
        let a = Release::pre(Version::new(0, 174, 0), "alpha.17");
        assert_ne!(a, Release::new(Version::new(0, 174, 0)));
        assert_ne!(a, Release::pre(Version::new(0, 174, 0), "alpha.18"));
        assert_eq!(a.to_string(), "0.174.0-alpha.17");
    }
}
