//! Policy resolution: from the classification evidence of one entry to an
//! [`Assessment`] of what removing it would cost and what must be
//! established first.
//!
//! * **On demand.** [`Assessor::new`] folds the policies of the *directly
//!   labelled* entries only (the sparse classification index), so memory is
//!   proportional to labelled entries, never to the scan. Every other entry
//!   is assessed when asked.
//! * **Pure.** Reads the immutable `ScanResult`, `Classification` and
//!   `Registry`; no filesystem access, no process, no thread, no mutation.
//! * **Conservative.** Combination only ever raises restrictiveness: weak,
//!   ambiguous, contextual, inherited, version-unknown or incomplete
//!   evidence degrades an affirmative policy, protected content anywhere
//!   below wins, and nothing in an assessment is a permission
//!   (docs/policy.md, *Resolution*).

use super::model::{
    Disposition, EvidenceStatus, Granularity, Impact, Impacts, Mechanism, Policy, PolicyId,
    Precondition, Preconditions, Version, Versions,
};
use super::registry::Registry;
use crate::classify::index::Direct;
use crate::classify::model::{Confidence, Layer, Provenance, RuleId, Scope};
use crate::classify::{Classification, Evidence, Via};
use crate::platform::Kind as FsKind;
use crate::storage::{NodeId, ScanResult, State};
use std::cmp::Ordering;

const NO: u32 = u32::MAX;
const CANCEL_EVERY: usize = 4096;

/// Tool versions known to the caller (from a future version probe). Policy
/// evaluation never determines a version itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolContext {
    versions: Vec<(&'static str, Version)>,
}

impl ToolContext {
    /// Nothing is known: every version-specific policy requires the version
    /// to be established.
    pub fn unknown() -> ToolContext {
        ToolContext::default()
    }

    pub fn with_version(mut self, tool: &'static str, v: Version) -> ToolContext {
        self.versions.retain(|(t, _)| *t != tool);
        self.versions.push((tool, v));
        self.versions.sort_unstable();
        self
    }

    pub fn version(&self, tool: &str) -> Option<Version> {
        self.versions
            .iter()
            .find(|(t, _)| *t == tool)
            .map(|(_, v)| *v)
    }
}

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
}

/// A policy that applied to the assessed entry, and what it contributed
/// after qualification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Applied {
    pub policy: PolicyId,
    pub rule: RuleId,
    pub role: Role,
    pub contribution: Disposition,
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
    /// The policy's evidence is a convention or unverified.
    WeakEvidence { policy: PolicyId },
    /// The tool version is not established.
    UnknownVersion { policy: PolicyId },
    /// The established tool version is outside the qualified range.
    VersionOutOfRange { policy: PolicyId },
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
            Reason::VersionOutOfRange { policy } => (10, policy.0, 0),
            Reason::Conflict { first, second } => (11, first.0, second.0),
            Reason::Covered { rule, by } => (12, rule.0, by.0),
            Reason::Incomplete => (13, 0, 0),
            Reason::Descendants { .. } => (14, 0, 0),
            Reason::SymbolicLink => (15, 0, 0),
            Reason::MountPoint => (16, 0, 0),
            Reason::SharedAllocations => (17, 0, 0),
        }
    }
}

/// The policy assessment of one entry. An assessment, not an
/// authorization: there is no field that permits anything, and every
/// affirmative disposition carries preconditions that only a future
/// planner can establish against the live system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assessment {
    pub node: NodeId,
    pub disposition: Disposition,
    pub impacts: Impacts,
    pub preconditions: Preconditions,
    /// The tool's mechanism, when the disposition is affirmative and every
    /// policy of the entry's own labels names the same one.
    pub mechanism: Option<Mechanism>,
    /// Policies of the entry's own (direct or inherited) labels, in rule
    /// order. Descendants are summarized in [`Reason::Descendants`].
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
        impacts: Impacts::EMPTY,
        pre: Preconditions::EMPTY,
        restrictive: 0,
        example: NO,
    };
}

/// One qualified label.
struct Qualified {
    disposition: Disposition,
    impacts: Impacts,
    pre: Preconditions,
    policy: Option<(PolicyId, &'static Policy)>,
}

/// Assesses entries of one scan result against one registry.
#[derive(Debug)]
pub struct Assessor<'a> {
    res: &'a ScanResult,
    cls: &'a Classification,
    reg: &'a Registry,
    tools: &'a ToolContext,
    /// Per direct entry (aligned with `cls.directs()`): nearest labelled
    /// ancestor (index) or [`NO`].
    up: Vec<u32>,
    /// Policy covering the entry's labels, or `u16::MAX`.
    cover: Vec<u16>,
    /// The entry's own contribution to enclosing assessments.
    contrib: Vec<Facts>,
    /// Fold of every labelled entry below (excluding itself).
    below: Vec<Facts>,
    /// Forest children: `kids[kid_start[k]..kid_start[k + 1]]` are the
    /// entries whose `up` is `k - 1` (`k = 0`: no labelled ancestor).
    kids: Vec<u32>,
    kid_start: Vec<u32>,
}

impl<'a> Assessor<'a> {
    /// Prepares assessments for `res`. Cost and memory are proportional to
    /// the entries with a direct label; `cancelled` is checked every 4096 of
    /// them.
    pub fn new(
        res: &'a ScanResult,
        cls: &'a Classification,
        reg: &'a Registry,
        tools: &'a ToolContext,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Assessor<'a>, AssessError> {
        if !cls.belongs_to(res) {
            return Err(AssessError::Mismatch);
        }
        let directs = cls.directs();
        let len = directs.len();
        let mut a = Assessor {
            res,
            cls,
            reg,
            tools,
            up: Vec::with_capacity(len),
            cover: Vec::with_capacity(len),
            contrib: Vec::with_capacity(len),
            below: vec![Facts::NONE; len],
            kids: Vec::new(),
            kid_start: Vec::new(),
        };
        // Nearest labelled ancestors. A parent's id is smaller than its
        // children's, and `directs` is sorted by id, so `up[i] < i`.
        for (i, d) in directs.iter().enumerate() {
            if i % CANCEL_EVERY == 0 && cancelled() {
                return Err(AssessError::Cancelled);
            }
            let mut cur = res.node(NodeId(d.node)).parent();
            let mut up = NO;
            while let Some(p) = cur {
                if let Some(j) = a.index_of(p) {
                    up = u32::try_from(j).unwrap_or(NO);
                    break;
                }
                cur = res.node(p).parent();
            }
            a.up.push(up);
        }
        // Coverage and own contributions, ancestors first.
        for (i, d) in directs.iter().enumerate() {
            if i % CANCEL_EVERY == 0 && cancelled() {
                return Err(AssessError::Cancelled);
            }
            let cover = a.coverer(i, d);
            a.cover.push(cover);
            let f = if cover != u16::MAX {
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
        Ok(a)
    }

    /// Bytes held by the prepared state (proportional to labelled entries).
    pub fn memory_usage(&self) -> usize {
        self.up.capacity() * 4
            + self.cover.capacity() * 2
            + (self.contrib.capacity() + self.below.capacity()) * std::mem::size_of::<Facts>()
            + (self.kids.capacity() + self.kid_start.capacity()) * 4
    }

    /// Assesses `node`. Reads only the in-memory result, index and
    /// registry.
    pub fn assess(&self, node: NodeId) -> Assessment {
        let res = self.res;
        let n = res.node(node);
        let eff = self.cls.effective(res, node);
        let mut reasons = Vec::new();
        let mut applied: Vec<Applied> = Vec::new();
        let mut disposition = Disposition::Regenerable;
        let mut impacts = Impacts::EMPTY;
        let mut pre = Preconditions::EMPTY;
        let me = self.index_of(node);

        let labels: Vec<&Evidence> = eff.primary.iter().chain(eff.also.iter()).collect();
        if labels.is_empty() {
            disposition = Disposition::Unknown;
            reasons.push(Reason::Unclassified);
        }
        // Labels of this entry covered by an enclosing policy are stated by
        // that policy (which reaches the entry as an inherited label).
        let cover = me
            .map(|i| self.cover[i])
            .filter(|c| *c != u16::MAX)
            .map(PolicyId);
        let covered = |e: &Evidence| {
            cover.is_some_and(|c| e.is_direct() && self.reg.get(c).covers.contains(&e.rule().id))
        };
        // An inherited structural label (inside a project, a tool home)
        // says where the entry is, not what it is: it carries no
        // consequences when another label describes the entry.
        let structural = |e: &Evidence| !e.is_direct() && e.rule().kind.is_structural();
        let substantive = |e: &Evidence| !covered(e) && !structural(e);
        let skip_covered = labels.iter().any(|e| substantive(e));
        let mut mech: Option<Option<Mechanism>> = None;
        let mut mech_agree = true;
        for e in labels {
            if skip_covered && !substantive(e) {
                if let Some(by) = cover.filter(|_| covered(e)) {
                    reasons.push(Reason::Covered { rule: e.rule, by });
                }
                continue;
            }
            let from = match e.via {
                Via::Direct => None,
                Via::Inherited { from, .. } => Some(from),
            };
            let q = self.qualify(e.rule, e.confidence, e.provenance, from, Some(&mut reasons));
            disposition = disposition.at_least(q.disposition);
            impacts = impacts.union(q.impacts);
            pre = pre.union(q.pre);
            if let Some((pid, p)) = q.policy {
                applied.push(Applied {
                    policy: pid,
                    rule: e.rule,
                    role: from.map_or(Role::Direct, |from| Role::Inherited { from }),
                    contribution: q.disposition,
                });
                match mech {
                    None => mech = Some(p.mechanism),
                    Some(m) if m != p.mechanism => mech_agree = false,
                    Some(_) => {}
                }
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

        // Labelled entries below.
        let f = match me {
            Some(i) => self.below[i],
            None => self.below_unlabelled(node),
        };
        if f.n > 0 {
            impacts = impacts.union(f.impacts);
            pre = pre.union(f.pre);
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
        if !n.has_meta() {
            disposition = disposition.at_least(Disposition::Unknown);
            reasons.push(Reason::NoMetadata);
        }
        let st = n.stats();
        if n.state().skipped() {
            disposition = disposition.at_least(Disposition::Unknown);
            reasons.push(Reason::NotExamined { state: n.state() });
        } else if !st.complete() || st.skipped > 0 {
            // Unobserved parts may hold anything, protected content
            // included.
            disposition = disposition.at_least(Disposition::Conditional);
            pre = pre
                .with(Precondition::ObservationComplete)
                .with(Precondition::NoProtectedDescendants);
            reasons.push(Reason::Incomplete);
        }
        if n.kind() == FsKind::Symlink {
            reasons.push(Reason::SymbolicLink);
        }
        if n.mount_point() {
            disposition = disposition.at_least(Disposition::Conditional);
            pre = pre.with(Precondition::ObservationComplete);
            reasons.push(Reason::MountPoint);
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
        let mechanism = match mech {
            Some(m) if mech_agree && disposition.is_affirmative() => m,
            _ => None,
        };
        reasons.sort_by_key(Reason::key);
        reasons.dedup_by_key(|r| r.key());
        Assessment {
            node,
            disposition,
            impacts,
            preconditions: pre,
            mechanism,
            applied,
            reasons,
        }
    }

    // ---- preparation helpers

    fn index_of(&self, node: NodeId) -> Option<usize> {
        self.cls
            .directs()
            .binary_search_by_key(&node.0, |d| d.node)
            .ok()
    }

    /// Every label stored on a direct entry, both layers and alternatives.
    fn direct_labels(&self, d: &'a Direct) -> impl Iterator<Item = crate::classify::Label> + 'a {
        let cls = self.cls;
        [Layer::Location, Layer::Project]
            .into_iter()
            .flat_map(move |layer| {
                let own = d.label(layer);
                own.rule_id()
                    .map(|_| own)
                    .into_iter()
                    .chain(cls.alternatives(d, layer))
            })
    }

    /// The policy covering every label of direct entry `i`, or `u16::MAX`.
    fn coverer(&self, i: usize, d: &'a Direct) -> u16 {
        let u = self.up[i];
        if u == NO {
            return u16::MAX;
        }
        let u = u as usize;
        let covers_all = |p: &Policy| {
            self.direct_labels(d)
                .all(|l| l.rule_id().is_some_and(|r| p.covers.contains(&r.rule().id)))
        };
        let parent = &self.cls.directs()[u];
        for l in self.direct_labels(parent) {
            let Some(r) = l.rule_id() else { continue };
            if r.rule().scope != Scope::Subtree {
                continue;
            }
            if let Some((pid, p)) = self.reg.policy_for(r)
                && !p.covers.is_empty()
                && covers_all(p)
            {
                return pid.0;
            }
        }
        let inherited = self.cover[u];
        if inherited != u16::MAX && covers_all(self.reg.get(PolicyId(inherited))) {
            return inherited;
        }
        u16::MAX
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
            let q = self.qualify(r, l.confidence, l.provenance, None, None);
            f.strictest = f.strictest.at_least(q.disposition);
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
            impacts: a.impacts.union(b.impacts),
            pre: a.pre.union(b.pre),
            restrictive: a.restrictive.saturating_add(b.restrictive),
            example,
        }
    }

    /// Fold over the labelled entries below an entry without a direct
    /// label: the forest children of its nearest labelled ancestor that lie
    /// below it.
    fn below_unlabelled(&self, node: NodeId) -> Facts {
        let res = self.res;
        let mut cur = res.node(node).parent();
        let mut anc = NO;
        while let Some(p) = cur {
            if let Some(j) = self.index_of(p) {
                anc = u32::try_from(j).unwrap_or(NO);
                break;
            }
            cur = res.node(p).parent();
        }
        let k = slot(anc);
        let (lo, hi) = (self.kid_start[k] as usize, self.kid_start[k + 1] as usize);
        let directs = self.cls.directs();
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
                    // Different trees: compare their root paths.
                    let (mut pa, mut pb) = (Vec::new(), Vec::new());
                    res.node(x).path_bytes(&mut pa);
                    res.node(y).path_bytes(&mut pb);
                    return pa.cmp(&pb).then(x.cmp(&y));
                }
            }
        }
    }

    // ---- qualification

    /// The confidence of `rule` as stored on the direct entry `node`.
    fn stored_confidence(&self, node: NodeId, rule: RuleId) -> Option<Confidence> {
        let d = self.cls.find(node.0)?;
        self.direct_labels(d)
            .find(|l| l.rule_id() == Some(rule))
            .map(|l| l.confidence)
    }

    /// Qualifies one label: the policy's own consequences, degraded by
    /// everything the evidence does not establish.
    fn qualify(
        &self,
        rule: RuleId,
        confidence: Confidence,
        provenance: Provenance,
        inherited_from: Option<NodeId>,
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
                impacts: Impacts::of(&[Impact::UnknownConsequences]),
                pre: Preconditions::EMPTY,
                policy: None,
            };
        };
        let mut q = Qualified {
            disposition: p.disposition,
            impacts: p.impacts,
            pre: p.preconditions,
            policy: Some((pid, p)),
        };
        // Restrictive policies apply whatever the strength of the evidence:
        // weak evidence may only make an assessment more conservative.
        if p.disposition.is_restrictive() {
            return q;
        }
        if provenance != Provenance::Observed {
            // Context from outside the scan never qualifies an artifact.
            note(Reason::Contextual { rule, provenance });
            q.disposition = Disposition::Unknown;
            return q;
        }
        if confidence == Confidence::Ambiguous {
            note(Reason::Ambiguous { rule });
            q.disposition = Disposition::Unknown;
            return q;
        }
        if let Some(from) = inherited_from {
            note(Reason::Inherited { rule, from });
            q.disposition = q.disposition.at_least(Disposition::Conditional);
            if p.granularity == Granularity::Whole {
                q.impacts = q.impacts.with(Impact::ApplicationInconsistency);
            }
            if self.stored_confidence(from, rule) != Some(Confidence::Recognized) {
                note(Reason::Inferred { rule });
                q.pre = q.pre.with(Precondition::ClassificationConfirmed);
            }
        } else if confidence == Confidence::Inferred {
            note(Reason::Inferred { rule });
            q.disposition = q.disposition.at_least(Disposition::Conditional);
            q.pre = q.pre.with(Precondition::ClassificationConfirmed);
        }
        if p.strength() < EvidenceStatus::ExperimentallyObserved.strength() {
            note(Reason::WeakEvidence { policy: pid });
            q.disposition = q.disposition.at_least(Disposition::Conditional);
            q.pre = q.pre.with(Precondition::LayoutVerified);
        }
        let unknown_version = |q: &mut Qualified, note: &mut dyn FnMut(Reason)| {
            note(Reason::UnknownVersion { policy: pid });
            q.disposition = q.disposition.at_least(Disposition::Conditional);
            q.pre = q.pre.with(Precondition::ToolVersionEstablished);
        };
        match p.versions {
            Versions::Stable => {}
            Versions::Unstated => unknown_version(&mut q, &mut note),
            Versions::Range { tool, from, until } => match self.tools.version(tool) {
                None => unknown_version(&mut q, &mut note),
                Some(v) if v >= from && until.is_none_or(|u| v < u) => {}
                Some(_) => {
                    note(Reason::VersionOutOfRange { policy: pid });
                    q.disposition = Disposition::Unknown;
                }
            },
        }
        q
    }
}

/// Bucket of a forest parent (`NO` → 0).
fn slot(up: u32) -> usize {
    if up == NO { 0 } else { up as usize + 1 }
}
