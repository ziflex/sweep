//! Grouped storage accounting over a classified scan.
//!
//! # Definitions (docs/classification.md, *Grouped storage accounting*)
//!
//! * **Exclusive attribution.** Every examined entry's *own* bytes belong to
//!   exactly one group: the group of its primary label, or *unclassified*.
//!   The groups of any one partition (ecosystem, kind, location or
//!   confidence) therefore add up to the scan totals, whatever the nesting
//!   of artifacts; nothing is counted twice.
//! * **Inclusive** figures are the subtree stats of an artifact root. A
//!   group's inclusive figure sums the roots that *participate* in the
//!   report (accepted by the selector; structural ones only when their kind
//!   is asked for) and have no participating ancestor root in the same
//!   group, so a nested root is never counted twice and a root whose
//!   ancestor was filtered out is still counted. It can include entries
//!   attributed to other groups. Inclusive figures of different groups
//!   overlap and are not summed.
//! * **Contributions** say which labelled entries (*providers*) an
//!   exclusive group figure comes from: a provider's attributed bytes are
//!   split by the *effective* confidence of the entries it labels (itself
//!   at its own confidence, inheritors at most `inferred`), so a confidence
//!   group lists every provider of its bytes, even one whose own
//!   confidence differs ([`Summary::contributors`]).
//! * **Unique** uses the scan's own attribution (`Node::counted`): a file
//!   with hard links in two groups counts its *allocated* bytes in both
//!   (per path, as `du` does) but its *unique* bytes only in the group of
//!   the first sighting in path order. This is not recomputed.
//! * **Incomplete** storage stays visible: unreadable and not-scanned
//!   entries are counted in the group they belong to and make that group a
//!   lower bound; policy-skipped entries contribute no size and are counted
//!   as skipped. Nothing becomes zero.

use super::index::{Classification, Direct, Evidence, Label, Via};
use super::model::{Confidence, Ecosystem, Kind, Layer, Provenance, RuleId, Scope};
use crate::storage::{NodeId, ScanIdentity, ScanResult, Stats};
use std::collections::HashMap;

/// Why a computation over a classified scan produced nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ComputeError {
    #[error("cancelled")]
    Cancelled,
    /// The classification (or summary) was built from another scan result
    /// (docs/architecture.md, *Scan identity*).
    #[error("the classification belongs to another scan result")]
    Mismatch,
}

/// Entries visited between cancellation checks.
const CHECK_EVERY: u32 = 4096;

/// Exclusive figures of a set of entries (their own bytes only).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Acc {
    pub logical: u64,
    pub allocated: u64,
    /// Allocated bytes of entries that own their allocation scan-wide.
    pub unique: u64,
    pub entries: u64,
    /// Unreadable or not-scanned entries: the figures are lower bounds.
    pub incomplete: u64,
    /// Policy-skipped entries (no size).
    pub skipped: u64,
}

impl Acc {
    fn add(&mut self, o: &Acc) {
        self.logical = self.logical.saturating_add(o.logical);
        self.allocated = self.allocated.saturating_add(o.allocated);
        self.unique = self.unique.saturating_add(o.unique);
        self.entries += o.entries;
        self.incomplete += o.incomplete;
        self.skipped += o.skipped;
    }

    /// The figures are minimums.
    pub fn lower_bound(&self) -> bool {
        self.incomplete > 0
    }
}

/// Restricts reports to some ecosystems and kinds (both empty = everything).
/// A rule is accepted when it matches every non-empty list.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Selector {
    pub ecosystems: Vec<Ecosystem>,
    pub kinds: Vec<Kind>,
}

impl Selector {
    pub fn is_empty(&self) -> bool {
        self.ecosystems.is_empty() && self.kinds.is_empty()
    }

    pub fn accepts(&self, r: &super::model::Rule) -> bool {
        (self.ecosystems.is_empty() || self.ecosystems.contains(&r.ecosystem))
            && (self.kinds.is_empty() || self.kinds.contains(&r.kind))
    }

    /// Whether an artifact root takes part in a report with this selector:
    /// its label is the entry's primary label, the selector accepts it, and
    /// a structural label (project, tool home, source) only when its kind
    /// was asked for explicitly.
    pub fn participates(&self, r: &ArtifactRoot) -> bool {
        r.primary && self.participates_rule(r.rule)
    }

    /// The rule part of [`Selector::participates`].
    fn participates_rule(&self, rule: RuleId) -> bool {
        let rule = rule.rule();
        self.accepts(rule) && (!rule.kind.is_structural() || self.kinds.contains(&rule.kind))
    }
}

/// The identity of one group of a partition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum GroupKey {
    Ecosystem(Ecosystem),
    Kind(Kind),
    /// A location rule ([`GroupBy::Location`]).
    Rule(RuleId),
    Confidence(Confidence),
}

impl GroupKey {
    /// The group of `by` that entries labelled by `rule` at `conf` belong to.
    pub fn of(by: GroupBy, rule: RuleId, conf: Confidence) -> GroupKey {
        let r = rule.rule();
        match by {
            GroupBy::Ecosystem => GroupKey::Ecosystem(r.ecosystem),
            GroupBy::Kind => GroupKey::Kind(r.kind),
            GroupBy::Location => GroupKey::Rule(rule),
            GroupBy::Confidence => GroupKey::Confidence(conf),
        }
    }

    /// Dense index of the key within its dimension (`< slots(by)`).
    fn slot(self) -> usize {
        match self {
            GroupKey::Ecosystem(e) => e as usize,
            GroupKey::Kind(k) => k as usize,
            GroupKey::Rule(r) => usize::from(r.0),
            GroupKey::Confidence(c) => c as usize,
        }
    }

    /// Number of distinct keys of dimension `by`.
    fn slots(by: GroupBy) -> usize {
        match by {
            GroupBy::Ecosystem => Ecosystem::ALL.len(),
            GroupBy::Kind => Kind::ALL.len(),
            GroupBy::Location => super::rules::all().len(),
            GroupBy::Confidence => Confidence::ALL.len(),
        }
    }

    pub fn group_by(self) -> GroupBy {
        match self {
            GroupKey::Ecosystem(_) => GroupBy::Ecosystem,
            GroupKey::Kind(_) => GroupBy::Kind,
            GroupKey::Rule(_) => GroupBy::Location,
            GroupKey::Confidence(_) => GroupBy::Confidence,
        }
    }

    /// Machine key (JSON).
    pub fn as_string(self) -> String {
        match self {
            GroupKey::Ecosystem(e) => e.as_str().to_owned(),
            GroupKey::Kind(k) => k.as_str().to_owned(),
            GroupKey::Rule(r) => r.rule().id.to_owned(),
            GroupKey::Confidence(c) => c.as_str().to_owned(),
        }
    }

    /// Human label.
    pub fn label(self) -> String {
        match self {
            GroupKey::Ecosystem(e) => e.label().to_owned(),
            GroupKey::Kind(k) => k.label().to_owned(),
            GroupKey::Rule(r) => r.rule().label.to_owned(),
            GroupKey::Confidence(c) => c.as_str().to_owned(),
        }
    }
}

/// What one provider contributes to one group's exclusive figure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Contribution {
    /// Index into [`Summary::artifacts`].
    pub root: u32,
    /// The entries this provider labels that belong to the group.
    pub attributed: Acc,
}

/// Partitions a summary can be folded into.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GroupBy {
    #[default]
    Ecosystem,
    Kind,
    /// The recognized artifact location (rule).
    Location,
    Confidence,
}

impl GroupBy {
    pub const ALL: [GroupBy; 4] = [
        GroupBy::Ecosystem,
        GroupBy::Kind,
        GroupBy::Location,
        GroupBy::Confidence,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            GroupBy::Ecosystem => "ecosystem",
            GroupBy::Kind => "kind",
            GroupBy::Location => "location",
            GroupBy::Confidence => "confidence",
        }
    }

    pub fn parse(s: &str) -> Option<GroupBy> {
        GroupBy::ALL.into_iter().find(|g| g.as_str() == s)
    }
}

/// One group of a partition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub id: GroupKey,
    /// Machine key (an ecosystem, kind, rule id or confidence name).
    pub key: String,
    pub label: String,
    pub ecosystem: Option<Ecosystem>,
    pub kind: Option<Kind>,
    pub confidence: Option<Confidence>,
    pub exclusive: Acc,
    /// Sum of the subtree allocation of the group's participating artifact
    /// roots that have no participating ancestor root in the same group
    /// (root-oriented; see the module documentation).
    pub inclusive_allocated: u64,
    /// Participating artifact roots of this group (by the root's own label
    /// and confidence).
    pub artifacts: u64,
    /// Providers with a nonzero contribution to `exclusive`
    /// ([`Summary::contributors`]): entry-oriented, so a confidence group
    /// counts every provider of its bytes.
    pub contributors: u64,
}

/// A labelled entry and what is attributed to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactRoot {
    pub node: NodeId,
    pub rule: RuleId,
    pub confidence: Confidence,
    /// Where the observations behind the label come from.
    pub provenance: Provenance,
    pub layer: Layer,
    /// The label is the entry's primary label (counted as an artifact).
    pub primary: bool,
    /// Whole subtree, nested artifacts included.
    pub inclusive: Stats,
    /// What is attributed to this label: the entries whose primary label
    /// it provides (itself and the descendants that inherit it).
    pub exclusive: Acc,
    /// `exclusive` split by the effective confidence of those entries
    /// (indexed by `Confidence as usize`): the root itself at its own
    /// confidence, inheritors at most `inferred`.
    pub by_confidence: [Acc; 3],
    /// The nearest enclosing artifact root whose label is primary there
    /// (index into [`Summary::artifacts`]), of any kind.
    pub enclosing: Option<u32>,
}

impl ArtifactRoot {
    /// What this provider contributes to group `key` (zero entries when
    /// nothing).
    pub fn attributed_to(&self, key: GroupKey) -> Acc {
        match key {
            GroupKey::Confidence(c) => self.by_confidence[c as usize],
            k if GroupKey::of(k.group_by(), self.rule, self.confidence) == k => self.exclusive,
            _ => Acc::default(),
        }
    }
}

/// Grouped accounting of one classified scan, bound to that scan result.
#[derive(Debug, Clone)]
pub struct Summary {
    /// The result it was computed from ([`Summary::belongs_to`]).
    scan: ScanIdentity,
    excl: HashMap<(u16, Confidence), Acc>,
    unclassified: Acc,
    artifacts: Vec<ArtifactRoot>,
    /// What [`Summary::groups_where`] reads of each artifact root, compact
    /// (index-aligned with `artifacts`): grouping runs per report and per
    /// explorer regroup, and the full rows are ten times larger.
    roots: Vec<RootFig>,
    /// Per rule: providers with attributed entries; and per rule and
    /// effective confidence: providers with entries attributed at it.
    contrib: Vec<(u64, [u64; 3])>,
    totals: Stats,
    /// The scan was interrupted or has unread parts.
    incomplete: bool,
}

/// The grouping-relevant part of an [`ArtifactRoot`].
#[derive(Debug, Clone, Copy)]
struct RootFig {
    inclusive: u64,
    /// Index of the enclosing primary root, `u32::MAX` for none.
    enclosing: u32,
    rule: RuleId,
    confidence: Confidence,
    primary: bool,
}

/// An inherited or direct label provider while walking.
#[derive(Debug, Clone, Copy)]
struct Prov {
    art: u32,
    dir: u32,
    from: NodeId,
    depth: u32,
}

#[derive(Debug, Clone, Copy)]
struct Frame {
    node: u32,
    depth: u32,
    loc: Option<Prov>,
    proj: Option<Prov>,
    /// Index of the entry's `Direct` record, when it has one.
    dir: Option<u32>,
}

/// What the walker reports for one entry.
pub(crate) struct Visit {
    pub node: NodeId,
    pub depth: u32,
    pub primary: Option<Evidence>,
    /// Artifact slot providing the primary label.
    pub art: Option<u32>,
    /// Whether the entry has children (a directory that was listed).
    pub has_children: bool,
}

/// A direct label found while walking.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ArtSlot {
    pub node: NodeId,
    pub layer: Layer,
    pub label: Label,
}

/// Preorder walk over every tree that resolves each entry's primary label
/// exactly like [`Classification::effective`] (a test checks the equality
/// on every entry of a fixture). Policy-skipped entries are visited but
/// not entered. Returns the direct-label slots; refuses a classification
/// of another result and stops when cancelled.
pub(crate) fn walk(
    res: &ScanResult,
    cls: &Classification,
    cancelled: &dyn Fn() -> bool,
    mut f: impl FnMut(&Visit, &[ArtSlot]) -> bool,
) -> Result<Vec<ArtSlot>, ComputeError> {
    if !cls.belongs_to(res) {
        return Err(ComputeError::Mismatch);
    }
    let mut arts: Vec<ArtSlot> = Vec::new();
    let mut stack: Vec<Frame> = Vec::new();
    for t in res.trees().iter().rev() {
        let dir = cls
            .directs()
            .binary_search_by_key(&t.0, |d| d.node)
            .ok()
            .map(|i| i as u32);
        stack.push(Frame {
            node: t.0,
            depth: 0,
            loc: None,
            proj: None,
            dir,
        });
    }
    let mut tick = 0u32;
    // Each visit may be a leaf processed inline; directories go on the stack.
    let process = |fr: Frame,
                   arts: &mut Vec<ArtSlot>,
                   f: &mut dyn FnMut(&Visit, &[ArtSlot]) -> bool|
     -> (Option<Prov>, Option<Prov>, bool) {
        let id = NodeId(fr.node);
        let d: Option<&Direct> = fr.dir.map(|i| &cls.directs()[i as usize]);
        let mut cands: Vec<(Evidence, Option<u32>)> = Vec::new();
        let mut next = [fr.loc, fr.proj];
        for (slot, layer) in [Layer::Location, Layer::Project].into_iter().enumerate() {
            let own = d.map(|d| d.label(layer)).filter(|l| !l.is_none());
            if let Some(l) = own {
                let art = arts.len() as u32;
                arts.push(ArtSlot {
                    node: id,
                    layer,
                    label: l,
                });
                cands.push((Evidence::make(l, Via::Direct), Some(art)));
                if let Some(d) = d {
                    for a in cls.alternatives(d, layer) {
                        cands.push((Evidence::make(a, Via::Direct), None));
                    }
                }
                if l.rule_id()
                    .is_some_and(|r| r.rule().scope == Scope::Subtree)
                {
                    next[slot] = Some(Prov {
                        art,
                        dir: fr.dir.unwrap_or(0),
                        from: id,
                        depth: fr.depth,
                    });
                }
            } else if let Some(p) = next[slot] {
                let pd = &cls.directs()[p.dir as usize];
                let l = pd.label(layer);
                let via = Via::Inherited {
                    from: p.from,
                    distance: fr.depth - p.depth,
                };
                cands.push((Evidence::make(l, via), Some(p.art)));
                for a in cls.alternatives(pd, layer) {
                    cands.push((Evidence::make(a, via), None));
                }
            }
        }
        let best = cands.iter().min_by_key(|(e, _)| e.key()).copied();
        let node = res.node(id);
        let visit = Visit {
            node: id,
            depth: fr.depth,
            primary: best.map(|b| b.0),
            art: best.and_then(|b| b.1),
            has_children: node.child_count() > 0,
        };
        let enter = f(&visit, arts);
        (next[0], next[1], enter && !node.state().skipped())
    };
    while let Some(fr) = stack.pop() {
        let (loc, proj, enter) = process(fr, &mut arts, &mut f);
        tick = tick.wrapping_add(1);
        if tick.is_multiple_of(CHECK_EVERY) && cancelled() {
            return Err(ComputeError::Cancelled);
        }
        if !enter {
            continue;
        }
        let node = res.node(NodeId(fr.node));
        if node.child_count() == 0 {
            continue;
        }
        let kids: Vec<NodeId> = node.children().collect();
        let (lo, hi) = (kids[0].0, kids[kids.len() - 1].0 + 1);
        let range = cls.range(lo, hi);
        let first = cls.directs().partition_point(|d| d.node < lo);
        let mut ri = 0usize;
        let mut pending: Vec<Frame> = Vec::new();
        for k in kids {
            let dir = if ri < range.len() && range[ri].node == k.0 {
                ri += 1;
                Some((first + ri - 1) as u32)
            } else {
                None
            };
            let child = Frame {
                node: k.0,
                depth: fr.depth + 1,
                loc,
                proj,
                dir,
            };
            let kn = res.node(k);
            if kn.child_count() == 0 {
                let (_, _, _) = process(child, &mut arts, &mut f);
                tick = tick.wrapping_add(1);
            } else {
                pending.push(child);
            }
        }
        stack.extend(pending.into_iter().rev());
        if tick.is_multiple_of(CHECK_EVERY) && cancelled() {
            return Err(ComputeError::Cancelled);
        }
    }
    Ok(arts)
}

/// Per-artifact accumulation while walking.
#[derive(Default, Clone, Copy)]
struct ArtAcc {
    exclusive: Acc,
    by_confidence: [Acc; 3],
    primary: bool,
    /// Slot of the nearest enclosing primary root.
    enclosing: Option<u32>,
}

fn node_acc(n: crate::storage::Node<'_>) -> Acc {
    let st = n.state();

    if !n.contributes() {
        return Acc {
            skipped: u64::from(st.skipped()),
            incomplete: u64::from(st.incomplete()),
            entries: 1,
            ..Acc::default()
        };
    }
    Acc {
        logical: n.logical(),
        allocated: n.allocated(),
        unique: if n.counted() { n.allocated() } else { 0 },
        entries: 1,
        incomplete: u64::from(st.incomplete()),
        skipped: 0,
    }
}

impl Summary {
    /// Walks the classified scan once. Refuses a classification of another
    /// result ([`ComputeError::Mismatch`]).
    pub fn compute(
        res: &ScanResult,
        cls: &Classification,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Summary, ComputeError> {
        let mut excl: HashMap<(u16, Confidence), Acc> = HashMap::new();
        let mut unclassified = Acc::default();
        let mut acc: Vec<ArtAcc> = Vec::new();
        // Open primary artifact roots (depth, slot) on the path to the entry.
        let mut open: Vec<(u32, u32)> = Vec::new();
        let slots = walk(res, cls, cancelled, |v, _arts| {
            while open.last().is_some_and(|o| o.0 >= v.depth) {
                open.pop();
            }
            let a = node_acc(res.node(v.node));
            match v.primary {
                None => unclassified.add(&a),
                Some(e) => {
                    excl.entry((e.rule.0, e.confidence)).or_default().add(&a);
                    if let Some(i) = v.art {
                        let i = i as usize;
                        if acc.len() <= i {
                            acc.resize(i + 1, ArtAcc::default());
                        }
                        acc[i].exclusive.add(&a);
                        acc[i].by_confidence[e.confidence as usize].add(&a);
                        if e.is_direct() {
                            acc[i].primary = true;
                            acc[i].enclosing = open.last().map(|o| o.1);
                            if v.has_children {
                                open.push((v.depth, i as u32));
                            }
                        }
                    }
                }
            }
            true
        })?;
        let mut artifacts = Vec::new();
        // Slot → index into `artifacts` (slots of providers without entries
        // are dropped; a primary root always has at least itself).
        let mut index: Vec<Option<u32>> = vec![None; slots.len()];
        for (i, s) in slots.iter().enumerate() {
            let a = acc.get(i).copied().unwrap_or_default();
            if a.exclusive.entries == 0 {
                continue;
            }
            let Some(rule) = s.label.rule_id() else {
                continue;
            };
            index[i] = Some(artifacts.len() as u32);
            artifacts.push(ArtifactRoot {
                node: s.node,
                rule,
                confidence: s.label.confidence,
                provenance: s.label.provenance,
                layer: s.layer,
                primary: a.primary,
                inclusive: res.node(s.node).stats(),
                exclusive: a.exclusive,
                by_confidence: a.by_confidence,
                enclosing: a.enclosing.and_then(|e| index[e as usize]),
            });
        }
        let mut contrib = vec![(0u64, [0u64; 3]); super::rules::all().len()];
        let roots = artifacts
            .iter()
            .map(|r| {
                let c = &mut contrib[usize::from(r.rule.0)];
                c.0 += 1;
                for (n, a) in c.1.iter_mut().zip(&r.by_confidence) {
                    *n += u64::from(a.entries > 0);
                }
                RootFig {
                    inclusive: r.inclusive.allocated,
                    enclosing: r.enclosing.unwrap_or(u32::MAX),
                    rule: r.rule,
                    confidence: r.confidence,
                    primary: r.primary,
                }
            })
            .collect();
        Ok(Summary {
            scan: res.identity().clone(),
            excl,
            unclassified,
            artifacts,
            roots,
            contrib,
            totals: *res.totals(),
            incomplete: !res.totals().complete() || res.info().interrupted,
        })
    }

    /// Whether this summary was computed from exactly `res`.
    pub fn belongs_to(&self, res: &ScanResult) -> bool {
        self.scan == *res.identity()
    }

    /// Storage no label describes (never forced into a category).
    pub fn unclassified(&self) -> &Acc {
        &self.unclassified
    }

    /// Scan-wide totals the groups reconcile with.
    pub fn totals(&self) -> &Stats {
        &self.totals
    }

    /// The scan was interrupted or has unreadable or unscanned parts.
    pub fn incomplete(&self) -> bool {
        self.incomplete
    }

    /// Labelled entries with attributed storage, in walk order (sort before
    /// presenting).
    pub fn artifacts(&self) -> &[ArtifactRoot] {
        &self.artifacts
    }

    /// Sum of every group and the unclassified storage: equals the scan
    /// totals (allocated, logical, unique).
    pub fn attributed(&self) -> Acc {
        let mut t = self.unclassified;
        for a in self.excl.values() {
            t.add(a);
        }
        t
    }

    /// Folds the exclusive attribution into a partition, largest first.
    pub fn groups(&self, by: GroupBy) -> Vec<Group> {
        self.groups_where(by, &Selector::default())
    }

    /// [`Summary::groups`] restricted to the labels `sel` accepts. The
    /// result is a part of the partition, not a partition: it does not add
    /// up to the scan totals unless the selector is empty.
    ///
    /// Inclusive figures are computed over the roots that participate in
    /// this report ([`Selector::participates`]): a root whose ancestor in
    /// the same group was filtered out is counted, one whose participating
    /// ancestor in the same group already includes it is not.
    pub fn groups_where(&self, by: GroupBy, sel: &Selector) -> Vec<Group> {
        // Dense slots instead of a hash map: this runs per report and per
        // explorer regroup, over every artifact root.
        let mut m: Vec<Option<Group>> = vec![None; GroupKey::slots(by)];
        let new_group = |id: GroupKey, rule: RuleId| -> Group {
            let r = rule.rule();
            Group {
                id,
                key: id.as_string(),
                label: id.label(),
                ecosystem: matches!(by, GroupBy::Ecosystem | GroupBy::Location)
                    .then_some(r.ecosystem),
                kind: matches!(by, GroupBy::Kind | GroupBy::Location).then_some(r.kind),
                confidence: match id {
                    GroupKey::Confidence(c) => Some(c),
                    _ => None,
                },
                exclusive: Acc::default(),
                inclusive_allocated: 0,
                artifacts: 0,
                contributors: 0,
            }
        };
        for (&(rule, conf), a) in &self.excl {
            let rule = RuleId(rule);
            if !sel.accepts(rule.rule()) {
                continue;
            }
            let id = GroupKey::of(by, rule, conf);
            m[id.slot()]
                .get_or_insert_with(|| new_group(id, rule))
                .exclusive
                .add(a);
        }
        // Contributors: every artifact row has attributed entries; with
        // confidence grouping, count the rows per confidence they provide.
        for (rule, &(n, by_conf)) in self.contrib.iter().enumerate() {
            let rule = RuleId(rule as u16);
            if n == 0 || !sel.accepts(rule.rule()) {
                continue;
            }
            if by == GroupBy::Confidence {
                for (&c, &n) in Confidence::ALL.iter().zip(&by_conf) {
                    if n > 0 {
                        let id = GroupKey::Confidence(c);
                        m[id.slot()]
                            .get_or_insert_with(|| new_group(id, rule))
                            .contributors += n;
                    }
                }
            } else {
                let id = GroupKey::of(by, rule, Confidence::Recognized);
                m[id.slot()]
                    .get_or_insert_with(|| new_group(id, rule))
                    .contributors += n;
            }
        }
        // Inclusive figures and artifact counts, for this selector.
        let part: Vec<bool> = self
            .roots
            .iter()
            .map(|r| r.primary && sel.participates_rule(r.rule))
            .collect();
        let key_of = |r: &RootFig| GroupKey::of(by, r.rule, r.confidence);
        for (i, r) in self.roots.iter().enumerate() {
            if !part[i] {
                continue;
            }
            let k = key_of(r);
            let mut covered = false;
            let mut up = r.enclosing;
            while let Some(a) = self.roots.get(up as usize) {
                if part[up as usize] && key_of(a) == k {
                    covered = true;
                    break;
                }
                up = a.enclosing;
            }
            let g = m[k.slot()].get_or_insert_with(|| new_group(k, r.rule));
            g.artifacts += 1;
            if !covered {
                g.inclusive_allocated = g.inclusive_allocated.saturating_add(r.inclusive);
            }
        }
        let mut v: Vec<Group> = m.into_iter().flatten().collect();
        v.sort_by(|a, b| {
            b.exclusive
                .allocated
                .cmp(&a.exclusive.allocated)
                .then_with(|| a.key.cmp(&b.key))
        });
        v
    }

    /// The providers of group `key`'s exclusive figure under `sel`: every
    /// labelled entry with a nonzero contribution (structural providers and
    /// providers whose label is not primary on their own entry included),
    /// in walk order. Their `attributed` figures add up to the group's
    /// `exclusive` exactly.
    pub fn contributors(&self, key: GroupKey, sel: &Selector) -> Vec<Contribution> {
        self.artifacts
            .iter()
            .enumerate()
            .filter(|(_, r)| sel.accepts(r.rule.rule()))
            .filter_map(|(i, r)| {
                let attributed = r.attributed_to(key);
                (attributed.entries > 0).then_some(Contribution {
                    root: u32::try_from(i).unwrap_or(u32::MAX),
                    attributed,
                })
            })
            .collect()
    }
}

/// A location whose unclassified storage is worth a look.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnclassifiedDir {
    pub node: NodeId,
    /// Allocated bytes of the entries below (and including) this one that
    /// no label describes. Rows can nest: this is a discovery aid, not a
    /// partition (use [`Summary::unclassified`] for the total).
    pub unclassified_allocated: u64,
    pub inclusive: Stats,
}

/// Where the unclassified storage sits: entries whose unclassified subtree
/// is at least `min_size`, except those where a single child holds 90% or
/// more of it (the row is that child, or deeper). Largest first, ties by
/// path. Refuses a classification of another result.
///
/// Rows holding less than 1/4096 of all unclassified storage are never
/// listed, whatever `min_size` is: on a machine with millions of entries a
/// row per file would be a list nobody reads and the dominant cost of the
/// analysis. The unclassified total is reported separately and in full.
pub fn unclassified_locations(
    res: &ScanResult,
    cls: &Classification,
    min_size: u64,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<UnclassifiedDir>, ComputeError> {
    let mut sub: Vec<u64> = vec![0; res.len()];
    walk(res, cls, cancelled, |v, _| {
        let n = res.node(v.node);

        if v.primary.is_none() && n.contributes() {
            sub[v.node.index()] = n.allocated();
        }
        true
    })?;
    // Children always have larger ids than their parent.
    for i in (0..res.len()).rev() {
        if let Some(p) = res.node(NodeId::from_index(i)).parent() {
            debug_assert!(p.index() < i);
            let v = sub[i];
            sub[p.index()] = sub[p.index()].saturating_add(v);
        }
    }
    // Tree tops are the entries without a parent; their sums cover all.
    let total: u64 = (0..res.len())
        .filter(|&i| res.node(NodeId::from_index(i)).parent().is_none())
        .map(|i| sub[i])
        .fold(0, u64::saturating_add);
    let min_size = min_size.max(total / 4096);
    let mut rows = Vec::new();
    for i in 0..res.len() {
        if sub[i] == 0 || sub[i] < min_size {
            continue;
        }
        let id = NodeId::from_index(i);
        let n = res.node(id);
        let dominated = n.children().any(|c| {
            sub[c.index()] >= min_size && u128::from(sub[c.index()]) * 10 >= u128::from(sub[i]) * 9
        });
        if !dominated {
            rows.push(UnclassifiedDir {
                node: id,
                unclassified_allocated: sub[i],
                inclusive: n.stats(),
            });
        }
        if i % CHECK_EVERY as usize == 0 && cancelled() {
            return Err(ComputeError::Cancelled);
        }
    }
    // The path is the tie-break: build it once per row, not per comparison.
    rows.sort_by_cached_key(|r| {
        let mut p = Vec::new();
        res.node(r.node).path_bytes(&mut p);
        (std::cmp::Reverse(r.unclassified_allocated), p)
    });
    Ok(rows)
}
