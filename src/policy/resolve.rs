//! Policy resolution: from the classification evidence of one entry to an
//! [`Assessment`] of what removing it would cost, what one removable unit
//! is, what removing it touches, whether sweep has an understood approach
//! of its own, and what must be established first.
//!
//! * **On demand.** [`Assessor::new`] folds the policies of the *directly
//!   labelled* entries only (the sparse classification index) and the
//!   attachments of the result's trees, so memory is proportional to
//!   labelled entries and trees, never to the scan. Every other entry is
//!   assessed when asked.
//! * **Pure.** Reads the immutable `ScanResult`, `Classification` and
//!   `Registry`; no filesystem access, no process, no thread, no mutation.
//! * **Conservative.** Combination only ever raises restrictiveness and
//!   lowers capability: weak, ambiguous, contextual, inherited,
//!   version-unknown or incomplete evidence degrades an affirmative
//!   policy; protected content anywhere below, in this tree or in a nested
//!   one, wins; a descendant never stands for its enclosing unit; and
//!   nothing in an assessment is a permission (docs/policy.md,
//!   *Resolution*).

use super::evidence::{Requirement, Standing, standing};
use super::model::{
    Capability, Claim, Disposition, Effect, Effects, Impact, Impacts, Member, Policy, PolicyId,
    Precondition, Preconditions, UnitModel,
};
use super::registry::Registry;
use crate::classify::index::{BoundClassification, Direct};
use crate::classify::model::{Confidence, Provenance, RuleId, Scope};
use crate::classify::{Classification, Evidence, Via};
use crate::platform::Kind as FsKind;
use crate::storage::locate::{self, Anchor, Attachment};
use crate::storage::{NodeId, ScanIdentity, ScanResult, State};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

const NO: u32 = u32::MAX;
const NO_COVER: u16 = u16::MAX;
const CANCEL_EVERY: usize = 4096;

pub use super::evidence::{ToolContext, ToolRelease};

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AssessError {
    #[error("the classification belongs to another scan result")]
    Mismatch,
    #[error("cancelled")]
    Cancelled,
}

/// How a policy reached the assessed entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Through a label of the entry itself.
    Direct,
    /// Through a label inherited from the ancestor `from`.
    Inherited { from: NodeId },
    /// The entry is a companion file of the unit `of` (a SQLite `-wal`).
    Companion { of: NodeId },
}

/// A policy that applied to the assessed entry, and what it contributed
/// after qualification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Applied {
    pub policy: PolicyId,
    pub rule: RuleId,
    pub role: Role,
    pub contribution: Disposition,
    pub capability: Capability,
}

/// Why the unit of an entry is not established.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Boundary {
    /// No policy states what a unit is.
    NoPolicy,
    /// The policy does not establish unit boundaries.
    ModelUnresolved { policy: PolicyId },
    /// The entry lies inside the unit `unit`: it is not removable on its
    /// own, and selecting it never stands for the unit.
    WithinUnit { unit: NodeId },
    /// The entry is (or lies in) something inside the collection
    /// `collection` that is not one of its members (a symbolic link among
    /// log files, a bucket directory, a `.git` directory where a linked
    /// worktree has a `.git` file).
    NotAMember { collection: NodeId },
    /// The entry has the kind and position of a member of `collection`,
    /// but its name is not of the format the research states: structure
    /// does not establish that the tool wrote it.
    UnrecognizedMember { collection: NodeId },
    /// The research does not state what the members of `collection` are
    /// named, so no entry is established to be the tool's artifact.
    MembershipUnestablished { collection: NodeId },
    /// Policies with different unit models apply.
    ConflictingModels,
    /// A unit-defining artifact of another tree encloses the entry
    /// (independently scanned nested root).
    CrossTree { anchor: NodeId },
    /// The same location is observed twice with content (a nested tree and
    /// a non-placeholder entry of another tree).
    ConflictingRepresentation { other: NodeId },
    /// The relationships between independently scanned trees below the
    /// entry contradict each other (a tree lies inside itself).
    InconsistentAttachment { tree: NodeId },
    /// A companion file is not a regular file.
    IrregularCompanion { entry: NodeId },
    /// The observation needed to establish the unit is incomplete.
    Incomplete,
}

/// One independently removable unit, as far as the evidence establishes
/// it. Selecting a descendant never selects its enclosing unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CleanupUnit {
    /// A regular file that is one member of a collection.
    File,
    /// A directory that is one member of a collection.
    Subtree,
    /// The described artifact as a whole.
    Artifact,
    /// A file together with its companion files (counted).
    WithCompanions {
        companions: u32,
    },
    /// A collection whose every entry belongs to one of `members`
    /// qualified members. Not itself a single unit.
    Collection {
        members: u32,
    },
    Unresolved(Boundary),
}

impl CleanupUnit {
    pub fn is_resolved(self) -> bool {
        !matches!(self, CleanupUnit::Unresolved(_))
    }

    pub fn as_str(self) -> &'static str {
        match self {
            CleanupUnit::File => "file",
            CleanupUnit::Subtree => "subtree",
            CleanupUnit::Artifact => "artifact",
            CleanupUnit::WithCompanions { .. } => "with-companions",
            CleanupUnit::Collection { .. } => "collection",
            CleanupUnit::Unresolved(_) => "unresolved",
        }
    }
}

/// Why an assessment is what it is. Every degradation has a reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// No classification label: nothing is known about the entry.
    Unclassified,
    /// The entry's metadata could not be read.
    NoMetadata,
    /// The entry is a placeholder the scan did not enter (excluded, another
    /// filesystem, already visited).
    NotExamined { state: State },
    /// The label's rule has no qualified policy.
    NoPolicy { rule: RuleId },
    /// The label is ambiguous (or one of conflicting alternatives).
    Ambiguous { rule: RuleId },
    /// The label is inferred, not recognized.
    Inferred { rule: RuleId },
    /// The label is inherited from an ancestor; it says nothing about the
    /// entry itself.
    Inherited { rule: RuleId, from: NodeId },
    /// The label is context from a location outside the scan.
    Contextual {
        rule: RuleId,
        provenance: Provenance,
    },
    /// The policy's evidence for its disposition is a convention, an
    /// uncontrolled observation or unverified.
    WeakEvidence { policy: PolicyId },
    /// The tool version is not established.
    UnknownVersion { policy: PolicyId },
    /// The established tool release is not one the evidence applies to.
    VersionUnqualified { policy: PolicyId },
    /// Policies with different dispositions apply to the entry.
    Conflict { first: PolicyId, second: PolicyId },
    /// A label of this entry is covered by the enclosing policy `by`.
    Covered { rule: RuleId, by: PolicyId },
    /// Parts of the subtree were not examined.
    Incomplete,
    /// Labelled entries below are at least `strictest` (unknown, retain or
    /// protected); `example` is the first of them in path order.
    Descendants {
        strictest: Disposition,
        count: u32,
        example: NodeId,
    },
    /// The entry is a symbolic link: only the link is described.
    SymbolicLink,
    /// The entry is a mount point.
    MountPoint,
    /// Storage is shared with other paths (hard links): removing this path
    /// may free less than its allocated size.
    SharedAllocations,
    /// The entry is a unit of its own but lies inside the unit `unit`:
    /// removing it changes that unit too.
    EnclosingUnit { unit: NodeId },
    /// An independently scanned tree lies logically below the entry; its
    /// contents are part of this assessment (`tree` is the first in path
    /// order).
    NestedTree { tree: NodeId },
    /// The entry is a companion file of the unit `unit`.
    CompanionOf { unit: NodeId },
    /// A location below (or at) the entry is observed twice with content.
    DuplicateObservation { tree: NodeId },
    /// The policy's evidence was read in source at a revision that no
    /// release is established to correspond to: it says what that revision
    /// does, not what an installed binary does.
    NoReleaseCorrespondence { policy: PolicyId },
    /// The entry is a member of a collection by name, but the evidence that
    /// states the name format is not qualified for the established release
    /// (too weak, or not applicable): membership is not established for
    /// cleanup.
    MembershipUnqualified { policy: PolicyId },
    /// The scanner-established relationships between trees contradict
    /// each other: a tree lies (transitively) inside itself (`tree` is the
    /// first such tree in path order). Each tree's content is still
    /// counted once.
    InconsistentAttachment { tree: NodeId },
    /// `count` filesystem boundaries (mount points, device changes,
    /// `other-fs` placeholders, nested trees attached across one) lie
    /// below the entry: a cleanup unit never spans filesystems, so sweep's
    /// own removal is not supported. The disposition is unchanged.
    FilesystemBoundary { count: u32 },
}

impl Reason {
    /// Sort key independent of node-id assignment.
    fn key(&self) -> (u8, u16, u16) {
        match *self {
            Reason::Unclassified => (0, 0, 0),
            Reason::NoMetadata => (1, 0, 0),
            Reason::NotExamined { state } => (2, state as u16, 0),
            Reason::NoPolicy { rule } => (3, rule.0, 0),
            Reason::Ambiguous { rule } => (4, rule.0, 0),
            Reason::Inferred { rule } => (5, rule.0, 0),
            Reason::Inherited { rule, .. } => (6, rule.0, 0),
            Reason::Contextual { rule, .. } => (7, rule.0, 0),
            Reason::WeakEvidence { policy } => (8, policy.0, 0),
            Reason::UnknownVersion { policy } => (9, policy.0, 0),
            Reason::VersionUnqualified { policy } => (10, policy.0, 0),
            Reason::Conflict { first, second } => (11, first.0, second.0),
            Reason::Covered { rule, by } => (12, rule.0, by.0),
            Reason::Incomplete => (13, 0, 0),
            Reason::Descendants { .. } => (14, 0, 0),
            Reason::SymbolicLink => (15, 0, 0),
            Reason::MountPoint => (16, 0, 0),
            Reason::SharedAllocations => (17, 0, 0),
            Reason::EnclosingUnit { .. } => (18, 0, 0),
            Reason::NestedTree { .. } => (19, 0, 0),
            Reason::CompanionOf { .. } => (20, 0, 0),
            Reason::DuplicateObservation { .. } => (21, 0, 0),
            Reason::NoReleaseCorrespondence { policy } => (22, policy.0, 0),
            Reason::MembershipUnqualified { policy } => (23, policy.0, 0),
            Reason::InconsistentAttachment { .. } => (24, 0, 0),
            Reason::FilesystemBoundary { .. } => (25, 0, 0),
        }
    }
}

/// The policy assessment of one entry. An assessment, not an
/// authorization: there is no field that permits anything, nothing names
/// a tool's command, and every affirmative disposition carries
/// preconditions that only live qualification can establish against the
/// live system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assessment {
    pub node: NodeId,
    pub disposition: Disposition,
    /// Sweep's own approach to removing the unit (never a delegation).
    pub capability: Capability,
    pub unit: CleanupUnit,
    /// What removing the unit touches.
    pub effects: Effects,
    pub impacts: Impacts,
    pub preconditions: Preconditions,
    /// Policies of the entry's own (direct, inherited or companion)
    /// labels, in rule order. Descendants are summarized in
    /// [`Reason::Descendants`].
    pub applied: Vec<Applied>,
    /// Sorted, without duplicates.
    pub reasons: Vec<Reason>,
}

/// What a set of labelled entries contributes to an enclosing assessment.
#[derive(Debug, Clone, Copy)]
struct Facts {
    /// Labelled entries folded in.
    n: u32,
    strictest: Disposition,
    /// Least supported capability.
    capability: Capability,
    effects: Effects,
    impacts: Impacts,
    pre: Preconditions,
    /// Entries at least `unknown`.
    restrictive: u32,
    /// First entry in path order at `strictest` (or [`NO`]).
    example: u32,
}

impl Facts {
    const NONE: Facts = Facts {
        n: 0,
        strictest: Disposition::Regenerable,
        capability: Capability::Native,
        effects: Effects::EMPTY,
        impacts: Impacts::EMPTY,
        pre: Preconditions::EMPTY,
        restrictive: 0,
        example: NO,
    };
}

/// One qualified label.
struct Qualified {
    disposition: Disposition,
    capability: Capability,
    effects: Effects,
    impacts: Impacts,
    pre: Preconditions,
    policy: Option<(PolicyId, &'static Policy)>,
}

/// How an entry relates to the nearest unit-defining artifact above it.
#[derive(Debug, Clone, Copy)]
enum Enclosure {
    None,
    /// The entry is one member of the collection `coll`.
    Member {
        coll: NodeId,
        kind: Member,
    },
    /// The entry lies inside the unit `unit`.
    Within {
        unit: NodeId,
    },
    NotAMember {
        coll: NodeId,
        why: Boundary,
    },
    Unresolved(Boundary),
    CrossTree {
        anchor: NodeId,
        floor: Disposition,
    },
}

#[derive(Debug, Clone, Copy)]
enum ObservationConflict {
    DifferentObject,
    UnresolvedAuthority,
}

/// Compare a covering entry with a separately materialized tree at its
/// location. Only scanner placeholders defer to the independent scan.
fn observation_conflict(res: &ScanResult, a: &Attachment) -> Option<ObservationConflict> {
    let n = res.node(a.representation?);
    if n.state().skipped() {
        return None;
    }
    let root = res.node(a.tree);
    if n.state() != State::Scanned
        || root.state() != State::Scanned
        || !n.has_meta()
        || !root.has_meta()
    {
        return Some(ObservationConflict::UnresolvedAuthority);
    }
    let (Some(left), Some(right)) = (n.object_id(), root.object_id()) else {
        return Some(ObservationConflict::UnresolvedAuthority);
    };
    if n.kind() != root.kind() || left.dev != right.dev || left.ino != right.ino {
        return Some(ObservationConflict::DifferentObject);
    }
    if !left.weak() && !right.weak() && left.btime != right.btime {
        return Some(ObservationConflict::DifferentObject);
    }
    // Even matching identities do not prove that either materialized view
    // was unchanged between observations, including empty directories.
    Some(ObservationConflict::UnresolvedAuthority)
}

/// Assesses entries of one scan result against one registry.
#[derive(Debug)]
pub struct Assessor<'a> {
    res: &'a ScanResult,
    cls: BoundClassification<'a>,
    reg: &'a Registry,
    tools: &'a ToolContext,
    /// Per direct entry (aligned with `cls.directs()`): nearest labelled
    /// ancestor (index) or [`NO`].
    up: Vec<u32>,
    /// Policy covering the entry's labels, or [`NO_COVER`].
    cover: Vec<u16>,
    /// The collection whose policy covers the entry (or [`NO`]).
    cover_at: Vec<u32>,
    /// The entry's own contribution to enclosing assessments.
    contrib: Vec<Facts>,
    /// Fold of every labelled entry below (excluding itself).
    below: Vec<Facts>,
    /// Forest children: `kids[kid_start[k]..kid_start[k + 1]]` are the
    /// entries whose `up` is `k - 1` (`k = 0`: no labelled ancestor).
    kids: Vec<u32>,
    kid_start: Vec<u32>,
    /// Every attachment, grouped by tree in tree order: tree `t`'s are
    /// `attach[att_start[t]..att_start[t + 1]]` (`t` is the index in
    /// `res.trees()`). A tree may have several (aliases).
    attach: Vec<Attachment>,
    att_start: Vec<u32>,
    /// Fold of every labelled entry of each tree, itself only: nested
    /// trees are merged per assessment, each once.
    tree_own: Vec<Facts>,
    /// Trees directly inside each tree (an attachment of the inner tree
    /// anchored or represented in it): `inner[inner_start[t]..
    /// inner_start[t + 1]]`, sorted, without duplicates.
    inner: Vec<u32>,
    inner_start: Vec<u32>,
    /// Per tree: filesystem boundaries it brings into an enclosing
    /// assessment (those below its root, plus one if any of its
    /// attachments crosses into another filesystem or cannot be shown not
    /// to).
    tree_bounds: Vec<(u32, bool)>,
    /// Whether the root or any part of its local subtree was unobserved.
    tree_incomplete: Vec<bool>,
    /// Materialized regions affected by a conflict and the first conflicting
    /// tree in path order. Empty for ordinary scans.
    conflict_regions: Vec<(NodeId, NodeId)>,
    /// Per tree: it lies (transitively) inside itself. Scanner identity
    /// makes this impossible for consistent relationships, so it is
    /// reported, never resolved.
    cyclic: Vec<bool>,
    /// Per attachment: independent observation at the same location.
    tree_conflict: Vec<Option<ObservationConflict>>,
    /// Per attachment: the tree roots holding its anchor and
    /// representation (or [`NO`]): an assessment only checks attachments
    /// into its own tree.
    tree_anchor_in: Vec<(u32, u32)>,
    /// `(tree root, rank in path order)`, sorted by root id: trees are
    /// ordered by path, so entries of different trees compare by rank.
    tree_rank: Vec<(u32, u32)>,
    /// Companion suffixes of the registry's policies.
    suffixes: Vec<&'static str>,
    git_repository: Option<RuleId>,
}

impl<'a> Assessor<'a> {
    /// Prepares assessments for `res`. Cost and memory are proportional to
    /// the entries with a direct label and to the trees; `cancelled` is
    /// checked every 4096 labelled entries.
    pub fn new(
        res: &'a ScanResult,
        cls: &'a Classification,
        reg: &'a Registry,
        tools: &'a ToolContext,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Assessor<'a>, AssessError> {
        let cls = cls.bind(res).map_err(|_| AssessError::Mismatch)?;
        let directs = cls.index.directs();
        let len = directs.len();
        let mut suffixes: Vec<&'static str> = Vec::new();
        for p in reg.all() {
            if let UnitModel::WithCompanions(s) = p.unit {
                suffixes.extend_from_slice(s);
            }
        }
        suffixes.sort_unstable();
        suffixes.dedup();
        let mut a = Assessor {
            res,
            cls,
            reg,
            tools,
            up: Vec::with_capacity(len),
            cover: Vec::with_capacity(len),
            cover_at: Vec::with_capacity(len),
            contrib: Vec::with_capacity(len),
            below: vec![Facts::NONE; len],
            kids: Vec::new(),
            kid_start: Vec::new(),
            attach: Vec::new(),
            att_start: Vec::new(),
            tree_own: Vec::new(),
            inner: Vec::new(),
            inner_start: Vec::new(),
            cyclic: Vec::new(),
            tree_bounds: Vec::new(),
            tree_incomplete: Vec::new(),
            conflict_regions: Vec::new(),
            tree_conflict: Vec::new(),
            tree_anchor_in: Vec::new(),
            tree_rank: Vec::new(),
            suffixes,
            git_repository: crate::classify::rules::by_id("git.repository"),
        };
        let mut rank: Vec<(u32, u32)> = res
            .trees()
            .iter()
            .enumerate()
            .map(|(i, t)| (t.0, u32::try_from(i).unwrap_or(u32::MAX)))
            .collect();
        rank.sort_unstable();
        a.tree_rank = rank;
        // Nearest labelled ancestors. A parent's id is smaller than its
        // children's, and `directs` is sorted by id, so `up[i] < i`.
        for (i, d) in directs.iter().enumerate() {
            if i % CANCEL_EVERY == 0 && cancelled() {
                return Err(AssessError::Cancelled);
            }
            let up = a
                .labelled_ancestor(NodeId(d.node))
                .and_then(|j| u32::try_from(j).ok())
                .unwrap_or(NO);
            a.up.push(up);
        }
        // Coverage and own contributions, ancestors first.
        for (i, d) in directs.iter().enumerate() {
            if i % CANCEL_EVERY == 0 && cancelled() {
                return Err(AssessError::Cancelled);
            }
            let (cover, at) = a.coverer(i, d);
            a.cover.push(cover);
            a.cover_at.push(at);
            let f = if cover != NO_COVER {
                Facts::NONE
            } else {
                a.own_facts(d)
            };
            a.contrib.push(f);
        }
        // Fold descendants, deepest first.
        for i in (0..len).rev() {
            if i % CANCEL_EVERY == 0 && cancelled() {
                return Err(AssessError::Cancelled);
            }
            let u = a.up[i];
            if u != NO {
                let sub = a.merge(a.contrib[i], a.below[i]);
                let u = u as usize;
                a.below[u] = a.merge(a.below[u], sub);
            }
        }
        // Forest children (counting sort by `up`, stable in index order).
        let mut start = vec![0u32; len + 2];
        for &u in &a.up {
            start[slot(u) + 1] += 1;
        }
        for k in 1..start.len() {
            start[k] += start[k - 1];
        }
        let mut fill = start.clone();
        let mut kids = vec![0u32; len];
        for (i, &u) in a.up.iter().enumerate() {
            let s = &mut fill[slot(u)];
            kids[*s as usize] = u32::try_from(i).unwrap_or(NO);
            *s += 1;
        }
        a.kids = kids;
        a.kid_start = start;
        a.prepare_trees(cancelled)?;
        Ok(a)
    }

    /// The scan result this assessor (and everything it returns) is bound
    /// to.
    pub fn scan(&self) -> &ScanIdentity {
        self.res.identity()
    }

    /// Bytes held by the prepared state (proportional to labelled entries
    /// and trees).
    pub fn memory_usage(&self) -> usize {
        self.up.capacity() * 4
            + self.cover.capacity() * 2
            + self.cover_at.capacity() * 4
            + (self.contrib.capacity() + self.below.capacity() + self.tree_own.capacity())
                * std::mem::size_of::<Facts>()
            + (self.kids.capacity() + self.kid_start.capacity()) * 4
            + self.attach.capacity() * std::mem::size_of::<Attachment>()
            + (self.att_start.capacity() + self.inner.capacity() + self.inner_start.capacity()) * 4
            + self.cyclic.capacity()
            + self.tree_bounds.capacity() * size_of::<(u32, bool)>()
            + self.tree_incomplete.capacity() * size_of::<bool>()
            + self.conflict_regions.capacity() * size_of::<(NodeId, NodeId)>()
            + self.tree_conflict.capacity()
            + (self.tree_anchor_in.capacity() + self.tree_rank.capacity()) * 8
            + self.suffixes.capacity() * std::mem::size_of::<&str>()
    }

    /// Assesses `node`. Reads only the in-memory result, index and
    /// registry.
    pub fn assess(&self, node: NodeId) -> Assessment {
        match self.assess_with(node, &|| Ok::<_, std::convert::Infallible>(())) {
            Ok((assessment, _)) => assessment,
            Err(never) => match never {},
        }
    }

    /// Returns the assessment and whether a filesystem boundary was
    /// observed. An unresolved attachment can block planning without
    /// establishing a boundary.
    pub(crate) fn assess_stoppable(
        &self,
        node: NodeId,
        stop: &dyn Fn() -> bool,
    ) -> Result<(Assessment, bool), AssessError> {
        self.assess_with(node, &|| {
            if stop() {
                Err(AssessError::Cancelled)
            } else {
                Ok(())
            }
        })
    }

    fn assess_with<E>(
        &self,
        node: NodeId,
        check: &impl Fn() -> Result<(), E>,
    ) -> Result<(Assessment, bool), E> {
        check()?;
        let res = self.res;
        let n = res.node(node);
        let eff = self.cls.effective(node);
        let me = self.index_of(node);
        let mut reasons = Vec::new();
        let mut applied: Vec<Applied> = Vec::new();
        let mut disposition = Disposition::Regenerable;
        let mut capability = Capability::Native;
        let mut effects = Effects::EMPTY;
        let mut impacts = Impacts::EMPTY;
        let mut pre = Preconditions::EMPTY;

        let labels: Vec<&Evidence> = eff.primary.iter().chain(eff.also.iter()).collect();
        // Labels of this entry covered by an enclosing collection are
        // stated by that collection's policy (which reaches the entry as an
        // inherited label).
        let cover = me
            .map(|i| self.cover[i])
            .filter(|c| *c != NO_COVER)
            .map(PolicyId);
        let covered = |e: &Evidence| {
            cover.is_some_and(|c| e.is_direct() && self.reg.get(c).covers.contains(&e.rule().id))
        };
        let companion = if labels
            .iter()
            .any(|e| e.is_direct() && !covered(e) && self.bound(e.rule))
        {
            None
        } else {
            self.companion_of(node)
        };
        // An inherited structural label without a policy (inside a
        // project, a tool home) says where the entry is, not what it is: it
        // carries no consequences when something else describes the entry.
        // A structural label bound to a policy is never skipped.
        let structural =
            |e: &Evidence| !e.is_direct() && e.rule().kind.is_structural() && !self.bound(e.rule);
        let substantive = |e: &Evidence| !covered(e) && !structural(e);
        let skip = labels.iter().any(|e| substantive(e)) || companion.is_some();
        if labels.is_empty() && companion.is_none() {
            disposition = Disposition::Unknown;
            reasons.push(Reason::Unclassified);
        }

        // The unit: the entry's own, or its place in an enclosing one.
        let own = self.own_unit(
            node,
            labels
                .iter()
                .copied()
                .filter(|e| e.is_direct() && !covered(e)),
            check,
        )?;
        let enclosure = self.enclosure(node);
        let mut member_of = None;
        let unit = match (own, companion) {
            (Some(u), _) => {
                let outer = match enclosure {
                    Enclosure::None | Enclosure::Member { .. } => None,
                    Enclosure::Within { unit } => Some(unit),
                    Enclosure::NotAMember { coll, .. } => Some(coll),
                    Enclosure::Unresolved(_) => self.nearest_unit_ancestor(node),
                    Enclosure::CrossTree { anchor, .. } => Some(anchor),
                };
                if let Some(unit) = outer {
                    capability = capability.at_least(Capability::Coordinated);
                    reasons.push(Reason::EnclosingUnit { unit });
                }
                u
            }
            (None, Some((db, _))) => {
                reasons.push(Reason::CompanionOf { unit: db });
                CleanupUnit::Unresolved(Boundary::WithinUnit { unit: db })
            }
            (None, None) => match enclosure {
                Enclosure::None => CleanupUnit::Unresolved(Boundary::NoPolicy),
                Enclosure::Member { coll, kind } => {
                    member_of = Some(coll);
                    match kind {
                        Member::File(_) => CleanupUnit::File,
                        Member::Directory(_) | Member::LinkedWorktree => CleanupUnit::Subtree,
                    }
                }
                Enclosure::Within { unit } => {
                    CleanupUnit::Unresolved(Boundary::WithinUnit { unit })
                }
                Enclosure::NotAMember { why, .. } => CleanupUnit::Unresolved(why),
                Enclosure::Unresolved(b) => CleanupUnit::Unresolved(b),
                Enclosure::CrossTree { anchor, .. } => {
                    CleanupUnit::Unresolved(Boundary::CrossTree { anchor })
                }
            },
        };
        if let Enclosure::CrossTree { floor, .. } = enclosure {
            // The enclosing artifact's consequences reach across the tree
            // boundary: never weaker than if the trees were one.
            disposition = disposition.at_least(floor.at_least(Disposition::Conditional));
        }

        for e in labels {
            if skip && !substantive(e) {
                if let Some(by) = cover.filter(|_| covered(e)) {
                    reasons.push(Reason::Covered { rule: e.rule, by });
                }
                continue;
            }
            let from = match e.via {
                Via::Direct => None,
                Via::Inherited { from, .. } => Some(from),
            };
            let member = from.is_some() && from == member_of;
            let q = self.qualify(
                e.rule,
                e.confidence,
                e.provenance,
                from,
                member,
                Some(&mut reasons),
            );
            self.fold(
                &q,
                &mut disposition,
                &mut capability,
                &mut effects,
                &mut impacts,
                &mut pre,
            );
            if let Some((pid, _)) = q.policy {
                applied.push(Applied {
                    policy: pid,
                    rule: e.rule,
                    role: from.map_or(Role::Direct, |from| Role::Inherited { from }),
                    contribution: q.disposition,
                    capability: q.capability,
                });
            }
        }
        if let Some((db, l)) = companion {
            // A companion belongs to its database: it has the database's
            // consequences, and is never removable on its own.
            let q = self.qualify(l.0, l.1, l.2, None, false, Some(&mut reasons));
            self.fold(
                &q,
                &mut disposition,
                &mut capability,
                &mut effects,
                &mut impacts,
                &mut pre,
            );
            if let Some((pid, _)) = q.policy {
                applied.push(Applied {
                    policy: pid,
                    rule: l.0,
                    role: Role::Companion { of: db },
                    contribution: q.disposition,
                    capability: q.capability,
                });
            }
        }
        applied.sort_by_key(|a| (a.rule, a.policy));
        for (k, a) in applied.iter().enumerate() {
            let pa = self.reg.get(a.policy);
            if let Some(b) = applied[k + 1..]
                .iter()
                .find(|b| self.reg.get(b.policy).disposition != pa.disposition)
            {
                let (x, y) = if a.policy <= b.policy {
                    (a.policy, b.policy)
                } else {
                    (b.policy, a.policy)
                };
                reasons.push(Reason::Conflict {
                    first: x,
                    second: y,
                });
                break;
            }
        }

        // Labelled entries below, in this tree and in nested trees.
        let mut f = match me {
            Some(i) => self.below[i],
            None => self.below_unlabelled(node),
        };
        let mut nested = NO;
        let mut nested_incomplete = false;
        let mine = if self.tree_own.len() > 1 {
            locate::tree_of(res, node).0
        } else {
            NO
        };
        // Trees attached (by any spelling) at or below the entry.
        let mut direct: Vec<u32> = Vec::new();
        for (k, at) in self.attach.iter().enumerate() {
            check()?;
            let (anchor_in, rep_in) = self.tree_anchor_in[k];
            if anchor_in != mine && rep_in != mine {
                continue;
            }
            if self.attached_below(node, at)
                && let Some(t) = self.tree_index(at.tree).and_then(|t| u32::try_from(t).ok())
            {
                direct.push(t);
                nested = self.path_min(nested, at.tree.0);
            }
        }
        // Everything logically inside: each tree once, however many
        // relationships lead to it.
        let mut inconsistent = NO;
        // Filesystem boundaries a removal of the entry would cross, in its
        // tree and in every tree logically inside it.
        let mut bounds = n.fs_boundaries_below();
        let mut observed_filesystem_boundary = n.is_fs_boundary() || bounds > 0;
        if !direct.is_empty() {
            let mine = self.tree_index(NodeId(mine)).unwrap_or(usize::MAX);
            let inside = self.inside(&direct, check)?;
            // Relationships that place the entry's own tree inside itself
            // put all of it logically below the entry: fold the whole tree
            // (which holds the entry's subtree) instead, still once.
            if inside.contains(&mine) {
                f = Facts::NONE;
                bounds = 0;
            }
            for t in inside {
                if self.cyclic[t] {
                    inconsistent = self.path_min(inconsistent, res.trees()[t].0);
                }
                nested_incomplete |= self.tree_incomplete[t];
                f = self.merge(f, self.tree_own[t]);
                let (tree_bounds, observed) = self.tree_bounds[t];
                bounds = bounds.saturating_add(tree_bounds);
                observed_filesystem_boundary |= observed;
            }
        }
        let duplicate = if self.conflict_regions.is_empty() {
            NO
        } else {
            self.fold_competing_views(
                node,
                &mut f,
                &mut nested_incomplete,
                &mut observed_filesystem_boundary,
                check,
            )?
        };
        if bounds > 0 {
            // A cleanup unit never spans filesystems: what the entry *is*
            // (its disposition) is unchanged, sweep's own removal of it is
            // not supported.
            capability = Capability::Unsupported;
            reasons.push(Reason::FilesystemBoundary { count: bounds });
        }
        if nested != NO {
            reasons.push(Reason::NestedTree {
                tree: NodeId(nested),
            });
        }
        if inconsistent != NO {
            capability = Capability::Unsupported;
            reasons.push(Reason::InconsistentAttachment {
                tree: NodeId(inconsistent),
            });
        }
        if duplicate != NO {
            capability = Capability::Unsupported;
            reasons.push(Reason::DuplicateObservation {
                tree: NodeId(duplicate),
            });
        }
        let unit = match unit {
            CleanupUnit::Unresolved(_) => unit,
            _ if inconsistent != NO => CleanupUnit::Unresolved(Boundary::InconsistentAttachment {
                tree: NodeId(inconsistent),
            }),
            _ if duplicate != NO => {
                let other = if node.0 == duplicate {
                    self.attach
                        .iter()
                        .zip(&self.tree_conflict)
                        .filter(|(a, conflict)| a.tree == node && conflict.is_some())
                        .filter_map(|(a, _)| a.representation)
                        .fold(NO, |first, rep| self.path_min(first, rep.0))
                } else {
                    duplicate
                };
                CleanupUnit::Unresolved(Boundary::ConflictingRepresentation {
                    other: NodeId(other),
                })
            }
            u => u,
        };
        if f.n > 0 {
            impacts = impacts.union(f.impacts);
            pre = pre.union(f.pre);
            effects = effects.union(f.effects);
            capability = capability.at_least(f.capability);
            if !f.strictest.is_affirmative() {
                disposition = disposition.at_least(f.strictest);
                reasons.push(Reason::Descendants {
                    strictest: f.strictest,
                    count: f.restrictive,
                    example: NodeId(f.example),
                });
            }
        }

        // What the scan observed about the entry itself.
        let mut observed = true;
        if !n.has_meta() {
            disposition = disposition.at_least(Disposition::Unknown);
            reasons.push(Reason::NoMetadata);
            observed = false;
        }
        let st = n.stats();
        if n.state().skipped() {
            disposition = disposition.at_least(Disposition::Unknown);
            reasons.push(Reason::NotExamined { state: n.state() });
            observed = false;
        } else if nested_incomplete || !st.complete() || st.skipped > 0 || n.state().incomplete() {
            // Unobserved parts may hold anything, protected content
            // included.
            disposition = disposition.at_least(Disposition::Conditional);
            pre = pre
                .with(Precondition::ObservationComplete)
                .with(Precondition::NoProtectedDescendants);
            reasons.push(Reason::Incomplete);
            observed = false;
        }
        if n.kind() == FsKind::Symlink {
            reasons.push(Reason::SymbolicLink);
        }
        if n.mount_point() || n.is_fs_boundary() {
            disposition = disposition.at_least(Disposition::Conditional);
            pre = pre.with(Precondition::ObservationComplete);
            reasons.push(Reason::MountPoint);
            observed = false;
        }
        let shared = if n.kind() == FsKind::Dir {
            st.unique < st.allocated
        } else {
            n.link_group().is_some()
        };
        if shared {
            reasons.push(Reason::SharedAllocations);
        }

        // Derived requirements: never a bare affirmative assessment.
        if disposition.is_affirmative() {
            pre = pre.with(Precondition::IdentityRevalidated);
        }
        if impacts.has_loss() {
            pre = pre.with(Precondition::LossAcknowledged);
        }
        if disposition == Disposition::Unknown {
            impacts = impacts.with(Impact::UnknownConsequences);
        }
        if !unit.is_resolved() {
            effects = effects.with(Effect::Unbounded);
        }
        if effects.is_empty() {
            effects = effects.with(Effect::UnitContents);
        }
        // Capability: sweep's own approach exists only for a resolved unit
        // of an affirmative, fully observed artifact whose effects stay
        // inside the unit.
        if !effects.is_local() || disposition == Disposition::Retain {
            capability = capability.at_least(Capability::Coordinated);
        }
        if applied.is_empty()
            || !unit.is_resolved()
            || !observed
            || matches!(disposition, Disposition::Protected | Disposition::Unknown)
        {
            capability = Capability::Unsupported;
        }
        reasons.sort_by_key(Reason::key);
        reasons.dedup_by_key(|r| r.key());
        check()?;
        Ok((
            Assessment {
                node,
                disposition,
                capability,
                unit,
                effects,
                impacts,
                preconditions: pre,
                applied,
                reasons,
            },
            observed_filesystem_boundary,
        ))
    }

    fn fold(
        &self,
        q: &Qualified,
        disposition: &mut Disposition,
        capability: &mut Capability,
        effects: &mut Effects,
        impacts: &mut Impacts,
        pre: &mut Preconditions,
    ) {
        *disposition = disposition.at_least(q.disposition);
        *capability = capability.at_least(q.capability);
        *effects = effects.union(q.effects);
        *impacts = impacts.union(q.impacts);
        *pre = pre.union(q.pre);
    }

    // ---- units

    fn bound(&self, r: RuleId) -> bool {
        self.reg.policy_for(r).is_some()
    }

    /// The unit the entry's own (direct, uncovered, bound) labels define.
    fn own_unit<'e, E>(
        &self,
        node: NodeId,
        labels: impl Iterator<Item = &'e Evidence>,
        check: &impl Fn() -> Result<(), E>,
    ) -> Result<Option<CleanupUnit>, E> {
        let mut model: Option<(PolicyId, UnitModel)> = None;
        for e in labels {
            let Some((pid, p)) = self.reg.policy_for(e.rule) else {
                continue;
            };
            match model {
                None => model = Some((pid, p.unit)),
                Some((_, m)) if m != p.unit => {
                    return Ok(Some(CleanupUnit::Unresolved(Boundary::ConflictingModels)));
                }
                Some(_) => {}
            }
        }
        let Some((pid, model)) = model else {
            return Ok(None);
        };
        Ok(Some(match model {
            UnitModel::Whole => CleanupUnit::Artifact,
            UnitModel::Unresolved => {
                CleanupUnit::Unresolved(Boundary::ModelUnresolved { policy: pid })
            }
            UnitModel::Members(m) => self.collection(node, m, pid, check)?,
            UnitModel::WithCompanions(sfx) => self.with_companions(node, sfx),
        }))
    }

    /// Fully observed, with every entry inside one qualified member.
    fn collection<E>(
        &self,
        node: NodeId,
        m: Member,
        pid: PolicyId,
        check: &impl Fn() -> Result<(), E>,
    ) -> Result<CleanupUnit, E> {
        if !self.complete(node) {
            return Ok(CleanupUnit::Unresolved(Boundary::Incomplete));
        }
        let n = self.res.node(node);
        let mut members = 0u32;
        let directs = self.cls.index.directs();
        let mut direct = &directs[n.children().next().map_or(directs.len(), |first| {
            directs.partition_point(|d| d.node < first.0)
        })..];
        for c in n.children() {
            check()?;
            // Every entry must be a member: the collection never takes in
            // an entry nothing establishes to be the tool's artifact.
            match m {
                Member::File(_) | Member::Directory(_) => {
                    if let Err(b) = self.membership(node, c, m) {
                        return Ok(CleanupUnit::Unresolved(b));
                    }
                }
                Member::LinkedWorktree => match self.worktrees_in(c, check)? {
                    Some(k) => {
                        members = members.saturating_add(k);
                        continue;
                    }
                    None => {
                        return Ok(CleanupUnit::Unresolved(Boundary::NotAMember {
                            collection: node,
                        }));
                    }
                },
            }
            while direct.first().is_some_and(|d| d.node < c.0) {
                direct = &direct[1..];
            }
            if let Some(d) = direct.first().filter(|d| d.node == c.0)
                && self.direct_labels(d).any(|l| {
                    l.confidence == Confidence::Ambiguous
                        || l.provenance != Provenance::Observed
                        || l.rule_id().is_some_and(|r| {
                            !self.reg.get(pid).covers.contains(&r.rule().id)
                                && self.reg.policy_for(r).is_none_or(|(other, _)| other != pid)
                        })
                })
            {
                return Ok(CleanupUnit::Unresolved(Boundary::ConflictingModels));
            }
            members = members.saturating_add(1);
        }
        Ok(CleanupUnit::Collection { members })
    }

    /// Linked worktrees covering every entry of `d` (a worktree, or a
    /// directory of directories that are), or `None`.
    fn worktrees_in<E>(
        &self,
        d: NodeId,
        check: &impl Fn() -> Result<(), E>,
    ) -> Result<Option<u32>, E> {
        check()?;
        if self.is_worktree(d) {
            return Ok(Some(1));
        }
        let n = self.res.node(d);
        if n.kind() != FsKind::Dir || !n.has_meta() || n.child_count() == 0 {
            return Ok(None);
        }
        let mut k = 0u32;
        for c in n.children() {
            let Some(count) = self.worktrees_in(c, check)? else {
                return Ok(None);
            };
            k = k.saturating_add(count);
        }
        Ok(Some(k))
    }

    fn with_companions(&self, node: NodeId, sfx: &[&str]) -> CleanupUnit {
        let res = self.res;
        let Some(parent) = res.node(node).parent() else {
            return CleanupUnit::Unresolved(Boundary::Incomplete);
        };
        let p = res.node(parent);
        if p.state() != State::Scanned || !p.has_meta() {
            return CleanupUnit::Unresolved(Boundary::Incomplete);
        }
        let name = res.node(node).name_bytes();
        let mut companions = 0u32;
        let mut buf = Vec::with_capacity(name.len() + 8);
        for s in sfx {
            buf.clear();
            buf.extend_from_slice(name);
            buf.extend_from_slice(s.as_bytes());
            if let Some(c) = p.child(&buf) {
                let cn = res.node(c);
                if cn.kind() != FsKind::File || !cn.has_meta() {
                    return CleanupUnit::Unresolved(Boundary::IrregularCompanion { entry: c });
                }
                companions += 1;
            }
        }
        CleanupUnit::WithCompanions { companions }
    }

    /// The database whose companion file `node` is, with the database's
    /// label (rule, confidence, provenance).
    fn companion_of(&self, node: NodeId) -> Option<(NodeId, (RuleId, Confidence, Provenance))> {
        let res = self.res;
        let name = res.node(node).name_bytes();
        let parent = res.node(node).parent()?;
        for s in &self.suffixes {
            let Some(stem) = name.strip_suffix(s.as_bytes()) else {
                continue;
            };
            if stem.is_empty() {
                continue;
            }
            let Some(db) = res.node(parent).child(stem) else {
                continue;
            };
            let Some(i) = self.index_of(db) else { continue };
            if self.cover[i] != NO_COVER {
                continue;
            }
            for l in self.direct_labels(&self.cls.index.directs()[i]) {
                let Some(r) = l.rule_id() else { continue };
                if let Some((_, p)) = self.reg.policy_for(r)
                    && let UnitModel::WithCompanions(sfx) = p.unit
                    && sfx.contains(s)
                {
                    return Some((db, (r, l.confidence, l.provenance)));
                }
            }
        }
        None
    }

    /// The unit-defining policies of a direct entry: bound, subtree-scoped,
    /// uncovered labels. `None` when there is none.
    fn unit_defining(&self, i: usize) -> Option<Result<(PolicyId, &'static Policy), ()>> {
        if self.cover[i] != NO_COVER {
            return None;
        }
        let mut found: Option<(PolicyId, &'static Policy)> = None;
        for l in self.direct_labels(&self.cls.index.directs()[i]) {
            let Some(r) = l.rule_id() else { continue };
            if r.rule().scope != Scope::Subtree {
                continue;
            }
            let Some((pid, p)) = self.reg.policy_for(r) else {
                continue;
            };
            match found {
                None => found = Some((pid, p)),
                Some((_, q)) if q.unit != p.unit => return Some(Err(())),
                Some(_) => {}
            }
        }
        found.map(Ok)
    }

    /// The nearest unit-defining ancestor of `node` in its tree.
    fn nearest_unit_ancestor(&self, node: NodeId) -> Option<NodeId> {
        let mut cur = self.res.node(node).parent();
        while let Some(a) = cur {
            if self
                .index_of(a)
                .and_then(|i| self.unit_defining(i))
                .is_some()
            {
                return Some(a);
            }
            cur = self.res.node(a).parent();
        }
        None
    }

    /// How `node` relates to the nearest unit-defining artifact above it,
    /// across tree attachments.
    fn enclosure(&self, node: NodeId) -> Enclosure {
        let res = self.res;
        // In the entry's own tree.
        let mut cur = res.node(node).parent();
        while let Some(a) = cur {
            if let Some(i) = self.index_of(a)
                && let Some(def) = self.unit_defining(i)
            {
                let Ok((pid, p)) = def else {
                    return Enclosure::Unresolved(Boundary::ConflictingModels);
                };
                return match p.unit {
                    UnitModel::Whole | UnitModel::WithCompanions(_) => {
                        Enclosure::Within { unit: a }
                    }
                    UnitModel::Unresolved => {
                        Enclosure::Unresolved(Boundary::ModelUnresolved { policy: pid })
                    }
                    UnitModel::Members(m) => match self.member_for(a, m, node) {
                        Ok(x) if x == node => Enclosure::Member { coll: a, kind: m },
                        Ok(x) => Enclosure::Within { unit: x },
                        Err(why) => Enclosure::NotAMember { coll: a, why },
                    },
                };
            }
            cur = res.node(a).parent();
        }
        // Across attachments: the logical ancestors in other trees, by
        // every relationship (aliases included), each tree once. The most
        // restrictive enclosing artifact wins: protected content dominates
        // every unit that logically contains the entry.
        if self.tree_own.len() < 2 {
            return Enclosure::None;
        }
        let Some(first) = self.tree_index(locate::tree_of(res, node)) else {
            return Enclosure::None;
        };
        // Most trees are attached nowhere: no walk, no allocation.
        let (s, e) = (
            self.att_start[first] as usize,
            self.att_start[first + 1] as usize,
        );
        if self.attach[s..e]
            .iter()
            .all(|a| a.anchor == Anchor::Detached && a.representation.is_none())
        {
            return Enclosure::None;
        }
        let mut seen = vec![false; self.tree_own.len()];
        seen[first] = true;
        let mut queue = vec![first];
        let mut best: Option<(NodeId, Disposition)> = None;
        while let Some(t) = queue.pop() {
            let (s, e) = (self.att_start[t] as usize, self.att_start[t + 1] as usize);
            for at in &self.attach[s..e] {
                let anchor = match at.anchor {
                    Anchor::At(x) | Anchor::Below(x) => Some(x),
                    Anchor::Detached => None,
                };
                let rep_parent = at.representation.and_then(|r| res.node(r).parent());
                for start in [anchor, rep_parent].into_iter().flatten() {
                    match self.unit_above(start) {
                        Some((a, floor)) => {
                            let better = match best {
                                None => true,
                                Some((b, g)) => {
                                    match floor.restrictiveness().cmp(&g.restrictiveness()) {
                                        Ordering::Greater => true,
                                        Ordering::Less => false,
                                        Ordering::Equal => self.path_min(a.0, b.0) == a.0,
                                    }
                                }
                            };
                            if better {
                                best = Some((a, floor));
                            }
                        }
                        None => {
                            if let Some(u) = self.tree_index(locate::tree_of(res, start))
                                && !seen[u]
                            {
                                seen[u] = true;
                                queue.push(u);
                            }
                        }
                    }
                }
            }
        }
        if let Some((anchor, floor)) = best {
            return Enclosure::CrossTree { anchor, floor };
        }
        Enclosure::None
    }

    /// The member of collection `coll` (with members `m`) that is `x` or
    /// contains it, or why there is none.
    fn member_for(&self, coll: NodeId, m: Member, x: NodeId) -> Result<NodeId, Boundary> {
        let res = self.res;
        let not = Boundary::NotAMember { collection: coll };
        match m {
            Member::File(_) | Member::Directory(_) => {
                let mut c = x;
                loop {
                    let p = res.node(c).parent().ok_or(not)?;
                    if p == coll {
                        break;
                    }
                    c = p;
                }
                self.membership(coll, c, m).map(|()| c)
            }
            Member::LinkedWorktree => {
                // The outermost linked worktree between `x` and `coll`.
                let mut best = None;
                let mut c = x;
                while c != coll {
                    if self.is_worktree(c) {
                        best = Some(c);
                    }
                    c = res.node(c).parent().ok_or(not)?;
                }
                best.ok_or(not)
            }
        }
    }

    /// Whether `c`, directly inside `coll`, is a member: structurally (kind,
    /// metadata) and as the tool's artifact (a name of the researched
    /// format). Qualification of the format's evidence is checked when the
    /// member's label is qualified.
    fn membership(&self, coll: NodeId, c: NodeId, m: Member) -> Result<(), Boundary> {
        let n = self.res.node(c);
        let structural = n.has_meta()
            && match m {
                Member::File(_) => n.kind() == FsKind::File,
                Member::Directory(_) => n.kind() == FsKind::Dir,
                Member::LinkedWorktree => self.is_worktree(c),
            };
        if !structural {
            return Err(Boundary::NotAMember { collection: coll });
        }
        match m.names().map(|names| names.matches(n.name_bytes())) {
            None | Some(Some(true)) => Ok(()),
            Some(Some(false)) => Err(Boundary::UnrecognizedMember { collection: coll }),
            Some(None) => Err(Boundary::MembershipUnestablished { collection: coll }),
        }
    }

    /// A directory whose `.git` is a regular file carrying an observed,
    /// unambiguous `git.repository` label (a linked worktree's gitfile).
    fn is_worktree(&self, d: NodeId) -> bool {
        let res = self.res;
        let n = res.node(d);
        if n.kind() != FsKind::Dir || !n.has_meta() {
            return false;
        }
        let Some(g) = n.child(b".git") else {
            return false;
        };
        let gn = res.node(g);
        if gn.kind() != FsKind::File || !gn.has_meta() {
            return false;
        }
        let (Some(rid), Some(i)) = (self.git_repository, self.index_of(g)) else {
            return false;
        };
        self.direct_labels(&self.cls.index.directs()[i]).any(|l| {
            l.rule_id() == Some(rid)
                && l.confidence != Confidence::Ambiguous
                && l.provenance == Provenance::Observed
        })
    }

    fn complete(&self, node: NodeId) -> bool {
        let n = self.res.node(node);
        let st = n.stats();
        n.state() == State::Scanned && n.has_meta() && st.complete() && st.skipped == 0
    }

    // ---- preparation helpers

    fn index_of(&self, node: NodeId) -> Option<usize> {
        self.cls
            .index
            .directs()
            .binary_search_by_key(&node.0, |d| d.node)
            .ok()
    }

    fn labelled_ancestor(&self, node: NodeId) -> Option<usize> {
        let mut cur = self.res.node(node).parent();
        while let Some(p) = cur {
            if let Some(j) = self.index_of(p) {
                return Some(j);
            }
            cur = self.res.node(p).parent();
        }
        None
    }

    /// The nearest unit-defining entry at or above `start` in its tree,
    /// with the floor it sets for what it encloses.
    fn unit_above(&self, start: NodeId) -> Option<(NodeId, Disposition)> {
        let mut cur = Some(start);
        while let Some(a) = cur {
            if let Some(i) = self.index_of(a)
                && let Some(def) = self.unit_defining(i)
            {
                let floor = match def {
                    Ok((_, p)) if p.disposition.is_restrictive() => p.disposition,
                    Ok(_) => Disposition::Conditional,
                    Err(()) => Disposition::Unknown,
                };
                return Some((a, floor));
            }
            cur = self.res.node(a).parent();
        }
        None
    }

    /// Index of the tree rooted at `root` in `res.trees()`.
    fn tree_index(&self, root: NodeId) -> Option<usize> {
        let k = self.tree_rank.binary_search_by_key(&root.0, |r| r.0).ok()?;
        Some(self.tree_rank[k].1 as usize)
    }

    /// The trees reachable from `from` through "directly inside"
    /// relationships, `from` included, each once, in ascending index order.
    /// Terminates on cycles (visited set).
    fn inside<E>(&self, from: &[u32], check: &impl Fn() -> Result<(), E>) -> Result<Vec<usize>, E> {
        let mut seen = vec![false; self.tree_own.len()];
        let mut stack: Vec<usize> = Vec::with_capacity(from.len());
        for &t in from {
            let t = t as usize;
            if !seen[t] {
                seen[t] = true;
                stack.push(t);
            }
        }
        while let Some(t) = stack.pop() {
            check()?;
            let (s, e) = (
                self.inner_start[t] as usize,
                self.inner_start[t + 1] as usize,
            );
            for &u in &self.inner[s..e] {
                let u = u as usize;
                if !seen[u] {
                    seen[u] = true;
                    stack.push(u);
                }
            }
        }
        Ok(seen
            .iter()
            .enumerate()
            .filter_map(|(t, s)| s.then_some(t))
            .collect())
    }

    /// Every label stored on a direct entry, both layers and alternatives.
    fn direct_labels(&self, d: &'a Direct) -> impl Iterator<Item = crate::classify::Label> + 'a {
        self.cls.index.direct_labels(d)
    }

    /// The policy covering every label of direct entry `i` and the
    /// collection it covers from, or ([`NO_COVER`], [`NO`]). Coverage is
    /// hardened: the coverer is an observed, unambiguous collection label;
    /// every covered label is observed and unambiguous; the entry lies in a
    /// qualified member of the collection; and a restrictive covered label
    /// is accepted only as the member's own gitfile.
    fn coverer(&self, i: usize, d: &'a Direct) -> (u16, u32) {
        const NONE: (u16, u32) = (NO_COVER, NO);
        let u = self.up[i];
        if u == NO {
            return NONE;
        }
        let u = u as usize;
        let node = NodeId(d.node);
        let covers_all = |p: &Policy, member: NodeId| {
            let gitfile = self.res.node(node).parent() == Some(member)
                && self.res.node(node).name_bytes() == b".git"
                && self.res.node(node).kind() == FsKind::File;
            self.direct_labels(d).all(|l| {
                let Some(r) = l.rule_id() else { return false };
                let restrictive = self
                    .reg
                    .policy_for(r)
                    .is_some_and(|(_, q)| q.disposition.at_least(p.disposition) != p.disposition);
                p.covers.contains(&r.rule().id)
                    && l.confidence != Confidence::Ambiguous
                    && l.provenance == Provenance::Observed
                    && (!restrictive || gitfile)
            })
        };
        let qualified = |p: &Policy, coll: NodeId| match p.unit {
            UnitModel::Members(m) => self.member_for(coll, m, node).ok(),
            _ => None,
        };
        let parent = &self.cls.index.directs()[u];
        if self.cover[u] == NO_COVER {
            for l in self.direct_labels(parent) {
                let Some(r) = l.rule_id() else { continue };
                if r.rule().scope != Scope::Subtree
                    || l.confidence == Confidence::Ambiguous
                    || l.provenance != Provenance::Observed
                {
                    continue;
                }
                if let Some((pid, p)) = self.reg.policy_for(r)
                    && !p.covers.is_empty()
                    && let Some(member) = qualified(p, NodeId(parent.node))
                    && covers_all(p, member)
                {
                    return (pid.0, parent.node);
                }
            }
            return NONE;
        }
        let inherited = self.cover[u];
        let at = self.cover_at[u];
        let p = self.reg.get(PolicyId(inherited));
        if let Some(member) = qualified(p, NodeId(at))
            && covers_all(p, member)
        {
            return (inherited, at);
        }
        NONE
    }

    /// What a direct entry's own labels contribute to an enclosing
    /// assessment (every label, as direct evidence about that entry).
    fn own_facts(&self, d: &'a Direct) -> Facts {
        let mut f = Facts {
            n: 1,
            ..Facts::NONE
        };
        for l in self.direct_labels(d) {
            let Some(r) = l.rule_id() else { continue };
            let q = self.qualify(r, l.confidence, l.provenance, None, false, None);
            f.strictest = f.strictest.at_least(q.disposition);
            f.capability = f.capability.at_least(q.capability);
            f.effects = f.effects.union(q.effects);
            f.impacts = f.impacts.union(q.impacts);
            f.pre = f.pre.union(q.pre);
        }
        if f.strictest == Disposition::Unknown {
            f.impacts = f.impacts.with(Impact::UnknownConsequences);
        }
        if !f.strictest.is_affirmative() {
            f.restrictive = 1;
            f.example = d.node;
        }
        f
    }

    fn merge(&self, a: Facts, b: Facts) -> Facts {
        if b.n == 0 {
            return a;
        }
        if a.n == 0 {
            return b;
        }
        let ra = a.strictest.restrictiveness();
        let rb = b.strictest.restrictiveness();
        let example = match ra.cmp(&rb) {
            Ordering::Greater => a.example,
            Ordering::Less => b.example,
            Ordering::Equal => self.path_min(a.example, b.example),
        };
        Facts {
            n: a.n.saturating_add(b.n),
            strictest: a.strictest.at_least(b.strictest),
            capability: a.capability.at_least(b.capability),
            effects: a.effects.union(b.effects),
            impacts: a.impacts.union(b.impacts),
            pre: a.pre.union(b.pre),
            restrictive: a.restrictive.saturating_add(b.restrictive),
            example,
        }
    }

    /// Fold over the labelled entries at or below `node` in its tree.
    fn subtree_facts(&self, node: NodeId) -> Facts {
        match self.index_of(node) {
            Some(i) => self.merge(self.contrib[i], self.below[i]),
            None => self.below_unlabelled(node),
        }
    }

    /// Attachments (every relationship of every tree, aliases included),
    /// each tree's own fold, the "directly inside" graph between trees and
    /// the trees on a cycle of it. Folds are combined per assessment, each
    /// tree once, so no relationship counts a tree twice. Cost is linear in
    /// trees plus attachments.
    fn prepare_trees(&mut self, cancelled: &dyn Fn() -> bool) -> Result<(), AssessError> {
        let res = self.res;
        let trees = res.trees().len();
        let check = || {
            if cancelled() {
                Err(AssessError::Cancelled)
            } else {
                Ok(())
            }
        };
        self.attach = locate::attachments_with(res, &check)?;
        let mut own = Vec::with_capacity(trees);
        for &t in res.trees() {
            if cancelled() {
                return Err(AssessError::Cancelled);
            }
            own.push(self.subtree_facts(t));
        }
        let mut start = vec![0u32; trees + 1];
        let mut conflict = Vec::with_capacity(self.attach.len());
        let mut anchor_in = Vec::with_capacity(self.attach.len());
        let mut edges: Vec<(u32, u32)> = Vec::new();
        for a in &self.attach {
            check()?;
            let Some(j) = self.tree_index(a.tree) else {
                continue;
            };
            start[j + 1] += 1;
            conflict.push(observation_conflict(res, a));
            let anchor = match a.anchor {
                Anchor::At(x) | Anchor::Below(x) => locate::tree_of(res, x).0,
                Anchor::Detached => NO,
            };
            let rep = a.representation.map_or(NO, |r| locate::tree_of(res, r).0);
            anchor_in.push((anchor, rep));
            for outer in [anchor, rep] {
                if outer != NO
                    && let Some(i) = self.tree_index(NodeId(outer))
                    && i != j
                {
                    edges.push((
                        u32::try_from(i).unwrap_or(NO),
                        u32::try_from(j).unwrap_or(NO),
                    ));
                }
            }
        }
        for k in 1..start.len() {
            start[k] += start[k - 1];
        }
        edges.sort_unstable();
        edges.dedup();
        let mut inner_start = vec![0u32; trees + 1];
        for &(i, _) in &edges {
            inner_start[i as usize + 1] += 1;
        }
        for k in 1..inner_start.len() {
            inner_start[k] += inner_start[k - 1];
        }
        self.inner = edges.iter().map(|e| e.1).collect();
        self.inner_start = inner_start;
        self.att_start = start;
        self.tree_own = own;
        self.tree_conflict = conflict;
        self.tree_anchor_in = anchor_in;
        self.cyclic = self.cycles();
        self.tree_incomplete = res.trees().iter().map(|&t| !self.complete(t)).collect();
        // The first seed reaching a region is the deterministic witness.
        // Continue through competing views in both directions, but only
        // descend into other attached trees: siblings are independent.
        let mut regions = BTreeMap::new();
        let mut pending = Vec::new();
        for (a, conflict) in self.attach.iter().zip(&self.tree_conflict) {
            if conflict.is_none() {
                continue;
            }
            pending.push(a.tree);
            while let Some(root) = pending.pop() {
                let std::collections::btree_map::Entry::Vacant(entry) = regions.entry(root) else {
                    continue;
                };
                if cancelled() {
                    return Err(AssessError::Cancelled);
                }
                entry.insert(a.tree);
                self.observations_below(root, &mut pending);
            }
        }
        self.conflict_regions = regions.into_iter().collect();
        self.tree_bounds = res
            .trees()
            .iter()
            .enumerate()
            .map(|(t, &root)| {
                let (s, e) = (self.att_start[t] as usize, self.att_start[t + 1] as usize);
                let local = res.node(root).fs_boundaries_below();
                let crossing = self.attach[s..e]
                    .iter()
                    .filter_map(|a| self.crosses(a))
                    .max();
                (
                    local.saturating_add(u32::from(crossing.is_some())),
                    local > 0 || crossing == Some(true),
                )
            })
            .collect();
        Ok(())
    }

    fn contains(&self, root: NodeId, node: NodeId) -> bool {
        root == node || self.is_below(node, root)
    }

    fn attached_below(&self, root: NodeId, attachment: &Attachment) -> bool {
        attachment
            .representation
            .is_some_and(|rep| self.contains(root, rep))
            || match attachment.anchor {
                Anchor::At(n) | Anchor::Below(n) => self.contains(root, n),
                Anchor::Detached => false,
            }
    }

    /// The physical subtrees which also describe this region. Entire trees
    /// use the prepared forward edges; only competing materializations
    /// introduce a reverse edge, to the exact representation.
    fn observations_below(&self, root: NodeId, pending: &mut Vec<NodeId>) {
        if let Some(t) = self.tree_index(root) {
            let children = self.inner_start[t] as usize..self.inner_start[t + 1] as usize;
            pending.extend(
                self.inner[children]
                    .iter()
                    .map(|&i| self.res.trees()[i as usize]),
            );
            for k in self.att_start[t] as usize..self.att_start[t + 1] as usize {
                if self.tree_conflict[k].is_some()
                    && let Some(rep) = self.attach[k].representation
                {
                    pending.push(rep);
                }
            }
        } else {
            let mine = locate::tree_of(self.res, root).0;
            for (a, &(anchor, rep)) in self.attach.iter().zip(&self.tree_anchor_in) {
                if (anchor == mine || rep == mine) && self.attached_below(root, a) {
                    pending.push(a.tree);
                }
            }
        }
    }

    /// Include evidence from either materialization when assessing its root
    /// or an enclosing unit. A proper descendant inherits the conflict but
    /// never the contents of a sibling from the other view.
    fn fold_competing_views<E>(
        &self,
        node: NodeId,
        facts: &mut Facts,
        incomplete: &mut bool,
        observed_filesystem_boundary: &mut bool,
        check: &impl Fn() -> Result<(), E>,
    ) -> Result<u32, E> {
        let mut scopes = BTreeSet::new();
        let mut pending = vec![node];
        while let Some(root) = pending.pop() {
            check()?;
            if scopes.insert(root) {
                self.observations_below(root, &mut pending);
            }
        }
        let mut witness = NO;
        for &(region, tree) in &self.conflict_regions {
            check()?;
            if scopes
                .iter()
                .any(|&s| self.contains(s, region) || self.contains(region, s))
            {
                witness = self.path_min(witness, tree.0);
            }
        }
        if witness == NO {
            return Ok(NO);
        }

        // A root reached through several aliases is present once. Within
        // each arena tree, fold only maximal subtrees to avoid counting a
        // covering representation already included by one of its ancestors.
        *facts = Facts::NONE;
        for &root in &scopes {
            check()?;
            if scopes.iter().any(|&s| self.is_below(root, s)) {
                continue;
            }
            let contribution = if root == node {
                self.index_of(node)
                    .map_or_else(|| self.below_unlabelled(node), |i| self.below[i])
            } else {
                *incomplete |= !self.complete(root);
                let observed = self.res.node(root);
                *observed_filesystem_boundary |=
                    observed.is_fs_boundary() || observed.fs_boundaries_below() > 0;
                self.subtree_facts(root)
            };
            *facts = self.merge(*facts, contribution);
        }
        Ok(witness)
    }

    /// The attachment places its tree on another filesystem than the
    /// entry it is attached to, or cannot be shown not to, and no entry of
    /// another tree already stands for that boundary: the root is a mount
    /// point; the root and its anchor (both examined) are on different
    /// devices; or the directories between anchor and root were never
    /// recorded (`Below`). A representation that is itself a boundary (an
    /// `other-fs` placeholder, a mount point) is counted where it lies.
    /// Returns `Some(true)` for observed and `Some(false)` for unresolved.
    fn crosses(&self, a: &Attachment) -> Option<bool> {
        let res = self.res;
        if a.representation
            .is_some_and(|r| res.node(r).is_fs_boundary())
        {
            return None;
        }
        let root = res.node(a.tree);
        if root.mount_point() || root.state() == State::OtherFs {
            return Some(true);
        }
        match a.anchor {
            Anchor::At(x) | Anchor::Below(x) => {
                let x = res.node(x);
                let different_device =
                    x.has_meta() && root.has_meta() && x.file_id().dev != root.file_id().dev;
                if different_device {
                    Some(true)
                } else if matches!(a.anchor, Anchor::Below(_)) {
                    Some(false)
                } else {
                    None
                }
            }
            Anchor::Detached => None,
        }
    }

    /// Trees on a cycle of the "directly inside" graph (a strongly
    /// connected component with more than one tree; there are no self
    /// loops). Iterative Tarjan: linear in trees plus edges.
    fn cycles(&self) -> Vec<bool> {
        let n = self.tree_own.len();
        let mut index = vec![NO; n];
        let mut low = vec![0u32; n];
        let mut on = vec![false; n];
        let mut comp: Vec<usize> = Vec::new();
        let mut cyclic = vec![false; n];
        let mut next = 0u32;
        // (tree, next edge position)
        let mut call: Vec<(usize, usize)> = Vec::new();
        for root in 0..n {
            if index[root] != NO {
                continue;
            }
            call.push((root, self.inner_start[root] as usize));
            index[root] = next;
            low[root] = next;
            next += 1;
            comp.push(root);
            on[root] = true;
            while let Some(&mut (v, ref mut pos)) = call.last_mut() {
                let end = self.inner_start[v + 1] as usize;
                if *pos < end {
                    let w = self.inner[*pos] as usize;
                    *pos += 1;
                    if index[w] == NO {
                        index[w] = next;
                        low[w] = next;
                        next += 1;
                        comp.push(w);
                        on[w] = true;
                        call.push((w, self.inner_start[w] as usize));
                    } else if on[w] {
                        low[v] = low[v].min(index[w]);
                    }
                    continue;
                }
                call.pop();
                if let Some(&(u, _)) = call.last() {
                    low[u] = low[u].min(low[v]);
                }
                if low[v] == index[v] {
                    let mut size = 0usize;
                    let at = comp.iter().rposition(|x| *x == v).unwrap_or(0);
                    for &x in &comp[at..] {
                        on[x] = false;
                        size += 1;
                    }
                    if size > 1 {
                        for &x in &comp[at..] {
                            cyclic[x] = true;
                        }
                    }
                    comp.truncate(at);
                }
            }
        }
        cyclic
    }

    /// Fold over the labelled entries below an entry without a direct
    /// label: the forest children of its nearest labelled ancestor that lie
    /// below it.
    fn below_unlabelled(&self, node: NodeId) -> Facts {
        let anc = self
            .labelled_ancestor(node)
            .and_then(|j| u32::try_from(j).ok())
            .unwrap_or(NO);
        let k = slot(anc);
        let (lo, hi) = (self.kid_start[k] as usize, self.kid_start[k + 1] as usize);
        let directs = self.cls.index.directs();
        let mut f = Facts::NONE;
        for &c in &self.kids[lo..hi] {
            let c = c as usize;
            if self.is_below(NodeId(directs[c].node), node) {
                f = self.merge(f, self.merge(self.contrib[c], self.below[c]));
            }
        }
        f
    }

    /// `x` lies strictly below `anc`. Parents have smaller ids, so the walk
    /// stops as soon as it passes `anc`'s id.
    fn is_below(&self, x: NodeId, anc: NodeId) -> bool {
        let mut cur = self.res.node(x).parent();
        while let Some(p) = cur {
            if p == anc {
                return true;
            }
            if p.0 < anc.0 {
                return false;
            }
            cur = self.res.node(p).parent();
        }
        false
    }

    fn depth(&self, mut n: NodeId) -> u32 {
        let mut d = 0;
        while let Some(p) = self.res.node(n).parent() {
            n = p;
            d += 1;
        }
        d
    }

    /// The first of two entries in path order (the result's canonical
    /// preorder: tree roots by path, siblings by name), independent of id
    /// assignment.
    fn path_min(&self, a: u32, b: u32) -> u32 {
        if a == NO {
            return b;
        }
        if b == NO || a == b {
            return a;
        }
        if self.path_cmp(NodeId(a), NodeId(b)) == Ordering::Greater {
            b
        } else {
            a
        }
    }

    fn path_cmp(&self, a: NodeId, b: NodeId) -> Ordering {
        let res = self.res;
        let (da, db) = (self.depth(a), self.depth(b));
        let (mut x, mut y) = (a, b);
        for _ in db..da {
            x = res.node(x).parent().unwrap_or(x);
        }
        for _ in da..db {
            y = res.node(y).parent().unwrap_or(y);
        }
        if x == y {
            // One is an ancestor of the other: it comes first.
            return da.cmp(&db);
        }
        loop {
            match (res.node(x).parent(), res.node(y).parent()) {
                (Some(px), Some(py)) if px == py => return x.cmp(&y),
                (Some(px), Some(py)) => {
                    x = px;
                    y = py;
                }
                _ => {
                    // Different trees: their order by root path (the
                    // result's tree order).
                    let rank = |t: NodeId| {
                        self.tree_rank
                            .binary_search_by_key(&t.0, |r| r.0)
                            .map_or(u32::MAX, |i| self.tree_rank[i].1)
                    };
                    return rank(x).cmp(&rank(y)).then(x.cmp(&y));
                }
            }
        }
    }

    // ---- qualification

    /// The confidence of `rule` as stored on the direct entry `node`.
    fn stored_confidence(&self, node: NodeId, rule: RuleId) -> Option<Confidence> {
        let d = self.cls.index.find(node.0)?;
        self.direct_labels(d)
            .find(|l| l.rule_id() == Some(rule))
            .map(|l| l.confidence)
    }

    /// Qualifies one label: the policy's own consequences and capability,
    /// degraded by everything the evidence does not establish. `member`:
    /// the label is inherited from a collection the entry is a qualified
    /// member of.
    fn qualify(
        &self,
        rule: RuleId,
        confidence: Confidence,
        provenance: Provenance,
        inherited_from: Option<NodeId>,
        member: bool,
        mut why: Option<&mut Vec<Reason>>,
    ) -> Qualified {
        let mut note = |r: Reason| {
            if let Some(w) = why.as_deref_mut() {
                w.push(r);
            }
        };
        let Some((pid, p)) = self.reg.policy_for(rule) else {
            note(Reason::NoPolicy { rule });
            return Qualified {
                disposition: Disposition::Unknown,
                capability: Capability::Unsupported,
                effects: Effects::of(&[Effect::Unbounded]),
                impacts: Impacts::of(&[Impact::UnknownConsequences]),
                pre: Preconditions::EMPTY,
                policy: None,
            };
        };
        let mut q = Qualified {
            disposition: p.disposition,
            capability: p.capability,
            effects: p.effects,
            impacts: p.impacts,
            pre: p.preconditions,
            policy: Some((pid, p)),
        };
        // Restrictive policies apply whatever the strength of the evidence:
        // weak evidence may only make an assessment more conservative.
        if p.disposition.is_restrictive() {
            if p.disposition == Disposition::Protected {
                q.capability = Capability::Unsupported;
            } else {
                q.capability = q.capability.at_least(Capability::Coordinated);
            }
            return q;
        }
        if provenance != Provenance::Observed {
            // Context from outside the scan never qualifies an artifact.
            note(Reason::Contextual { rule, provenance });
            q.disposition = Disposition::Unknown;
            q.capability = Capability::Unsupported;
            return q;
        }
        if confidence == Confidence::Ambiguous {
            note(Reason::Ambiguous { rule });
            q.disposition = Disposition::Unknown;
            q.capability = Capability::Unsupported;
            return q;
        }
        if let Some(from) = inherited_from {
            note(Reason::Inherited { rule, from });
            q.disposition = q.disposition.at_least(Disposition::Conditional);
            if !member {
                // Not one of the provider's units: the label says where the
                // entry is, not that it is removable on its own.
                q.capability = Capability::Unsupported;
                if p.unit == UnitModel::Whole {
                    q.impacts = q.impacts.with(Impact::ApplicationInconsistency);
                }
            }
            if self.stored_confidence(from, rule) != Some(Confidence::Recognized) {
                note(Reason::Inferred { rule });
                q.pre = q.pre.with(Precondition::ClassificationConfirmed);
                q.capability = Capability::Unsupported;
            }
        } else if confidence == Confidence::Inferred {
            note(Reason::Inferred { rule });
            q.disposition = q.disposition.at_least(Disposition::Conditional);
            q.pre = q.pre.with(Precondition::ClassificationConfirmed);
            q.capability = Capability::Unsupported;
        }
        let r = rule.rule();
        // One item must establish the disposition's claim strongly enough
        // *and* apply to the established release (docs/policy.md,
        // *Evidence*): never the strength of one item and the
        // applicability of another.
        match standing(
            p,
            r,
            Requirement::qualified(p.disposition_claim()),
            self.tools,
        ) {
            Standing::Qualified => {}
            Standing::Missing | Standing::Weak => {
                note(Reason::WeakEvidence { policy: pid });
                q.disposition = q.disposition.at_least(Disposition::Conditional);
                q.pre = q.pre.with(Precondition::LayoutVerified);
                q.capability = Capability::Unsupported;
            }
            Standing::VersionUnknown => {
                note(Reason::UnknownVersion { policy: pid });
                q.disposition = q.disposition.at_least(Disposition::Conditional);
                q.pre = q.pre.with(Precondition::ToolVersionEstablished);
                q.capability = Capability::Unsupported;
            }
            Standing::NoCorrespondence => {
                note(Reason::NoReleaseCorrespondence { policy: pid });
                q.disposition = q.disposition.at_least(Disposition::Conditional);
                q.capability = Capability::Unsupported;
            }
            Standing::VersionUnqualified => {
                note(Reason::VersionUnqualified { policy: pid });
                q.disposition = Disposition::Unknown;
                q.capability = Capability::Unsupported;
            }
        }
        if (member || (inherited_from.is_none() && matches!(p.unit, UnitModel::Members(_))))
            && q.capability != Capability::Unsupported
            && let UnitModel::Members(m) = p.unit
            && let Some(basis) = m.names().and_then(|n| n.basis())
        {
            // The member's name format is the tool's only when the evidence
            // stating it is qualified for this release, on its own.
            let req = Requirement {
                source: Some(basis),
                ..Requirement::qualified(Claim::Layout)
            };
            if standing(p, r, req, self.tools) != Standing::Qualified {
                note(Reason::MembershipUnqualified { policy: pid });
                q.capability = Capability::Unsupported;
            }
        }
        if q.capability == Capability::Native {
            // A native approach rests on the removal scope, established by
            // one qualified item for this release.
            match standing(
                p,
                r,
                Requirement::qualified(Claim::RemovalScope),
                self.tools,
            ) {
                Standing::Qualified => {}
                Standing::Missing | Standing::Weak => {
                    note(Reason::WeakEvidence { policy: pid });
                    q.capability = Capability::Unsupported;
                }
                Standing::VersionUnknown => {
                    note(Reason::UnknownVersion { policy: pid });
                    q.pre = q.pre.with(Precondition::ToolVersionEstablished);
                    q.capability = Capability::Unsupported;
                }
                Standing::NoCorrespondence => {
                    note(Reason::NoReleaseCorrespondence { policy: pid });
                    q.capability = Capability::Unsupported;
                }
                Standing::VersionUnqualified => {
                    note(Reason::VersionUnqualified { policy: pid });
                    q.capability = Capability::Unsupported;
                }
            }
        }
        q
    }
}

/// Bucket of a forest parent (`NO` → 0).
fn slot(up: u32) -> usize {
    if up == NO { 0 } else { up as usize + 1 }
}
