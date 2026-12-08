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
//!   group's inclusive figure sums only its *outermost* roots (no ancestor
//!   root in the same group), so it never counts a nested root of the same
//!   group twice; it can include entries attributed to other groups.
//!   Inclusive figures of different groups overlap and are not summed.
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
use crate::storage::{NodeId, ScanResult, Stats};
use std::collections::HashMap;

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
        self.logical += o.logical;
        self.allocated += o.allocated;
        self.unique += o.unique;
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

    fn index(self) -> usize {
        self as usize
    }
}

/// One group of a partition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// Machine key (an ecosystem, kind, rule id or confidence name).
    pub key: String,
    pub label: String,
    pub ecosystem: Option<Ecosystem>,
    pub kind: Option<Kind>,
    pub confidence: Option<Confidence>,
    pub exclusive: Acc,
    /// Sum of the subtree allocation of the group's outermost artifact
    /// roots.
    pub inclusive_allocated: u64,
    /// Entries whose primary label matched directly (artifact roots).
    pub artifacts: u64,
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
    /// No ancestor root of the same group, per [`GroupBy`] index.
    outermost: [bool; 4],
}

/// Grouped accounting of one classified scan.
#[derive(Debug, Clone)]
pub struct Summary {
    excl: HashMap<(u16, Confidence), Acc>,
    unclassified: Acc,
    artifacts: Vec<ArtifactRoot>,
    totals: Stats,
    /// The scan was interrupted or has unread parts.
    incomplete: bool,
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
/// not entered. Returns the direct-label slots, or `None` if cancelled.
pub(crate) fn walk(
    res: &ScanResult,
    cls: &Classification,
    cancelled: &dyn Fn() -> bool,
    mut f: impl FnMut(&Visit, &[ArtSlot]) -> bool,
) -> Option<Vec<ArtSlot>> {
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
            return None;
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
            return None;
        }
    }
    Some(arts)
}

/// Per-artifact accumulation while walking.
#[derive(Default, Clone, Copy)]
struct ArtAcc {
    exclusive: Acc,
    primary: bool,
    outermost: [bool; 4],
}

fn node_acc(n: crate::storage::Node<'_>) -> Acc {
    let st = n.state();
    if st.skipped() {
        return Acc {
            skipped: 1,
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

fn group_keys(rule: RuleId, conf: Confidence) -> [u32; 4] {
    let r = rule.rule();
    [
        r.ecosystem as u32,
        r.kind as u32,
        u32::from(rule.0),
        conf as u32,
    ]
}

impl Summary {
    /// Walks the classified scan once. `None` if cancelled.
    pub fn compute(
        res: &ScanResult,
        cls: &Classification,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<Summary> {
        let mut excl: HashMap<(u16, Confidence), Acc> = HashMap::new();
        let mut unclassified = Acc::default();
        let mut acc: Vec<ArtAcc> = Vec::new();
        // Open artifact roots (depth, group keys) on the path to the entry.
        let mut open: Vec<(u32, [u32; 4])> = Vec::new();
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
                        if e.is_direct() {
                            let keys = group_keys(e.rule, e.confidence);
                            for g in GroupBy::ALL {
                                acc[i].outermost[g.index()] =
                                    !open.iter().any(|o| o.1[g.index()] == keys[g.index()]);
                            }
                            acc[i].primary = true;
                            // Structural roots (a project, the home directory)
                            // are not counted as artifacts, so they must not
                            // hide the artifacts below them from the group's
                            // inclusive figure either.
                            if v.has_children && !e.rule.rule().kind.is_structural() {
                                open.push((v.depth, keys));
                            }
                        }
                    }
                }
            }
            true
        })?;
        let mut artifacts = Vec::new();
        for (i, s) in slots.iter().enumerate() {
            let a = acc.get(i).copied().unwrap_or_default();
            if a.exclusive.entries == 0 {
                continue;
            }
            let Some(rule) = s.label.rule_id() else {
                continue;
            };
            artifacts.push(ArtifactRoot {
                node: s.node,
                rule,
                confidence: s.label.confidence,
                provenance: s.label.provenance,
                layer: s.layer,
                primary: a.primary,
                inclusive: res.node(s.node).stats(),
                exclusive: a.exclusive,
                outermost: a.outermost,
            });
        }
        Some(Summary {
            excl,
            unclassified,
            artifacts,
            totals: *res.totals(),
            incomplete: !res.totals().complete() || res.info().interrupted,
        })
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
    pub fn groups_where(&self, by: GroupBy, sel: &Selector) -> Vec<Group> {
        let mut m: HashMap<String, Group> = HashMap::new();
        let describe = |rule: RuleId, conf: Confidence| -> (String, String, Group) {
            let r = rule.rule();
            let (key, label) = match by {
                GroupBy::Ecosystem => (
                    r.ecosystem.as_str().to_owned(),
                    r.ecosystem.label().to_owned(),
                ),
                GroupBy::Kind => (r.kind.as_str().to_owned(), r.kind.label().to_owned()),
                GroupBy::Location => (r.id.to_owned(), r.label.to_owned()),
                GroupBy::Confidence => (conf.as_str().to_owned(), conf.as_str().to_owned()),
            };
            let g = Group {
                key: key.clone(),
                label: label.clone(),
                ecosystem: matches!(by, GroupBy::Ecosystem | GroupBy::Location)
                    .then_some(r.ecosystem),
                kind: matches!(by, GroupBy::Kind | GroupBy::Location).then_some(r.kind),
                confidence: matches!(by, GroupBy::Confidence).then_some(conf),
                exclusive: Acc::default(),
                inclusive_allocated: 0,
                artifacts: 0,
            };
            (key, label, g)
        };
        for (&(rule, conf), a) in &self.excl {
            if !sel.accepts(RuleId(rule).rule()) {
                continue;
            }
            let (key, _, g) = describe(RuleId(rule), conf);
            m.entry(key).or_insert(g).exclusive.add(a);
        }
        for r in self.artifacts.iter().filter(|r| r.primary) {
            let kind = r.rule.rule().kind;
            if !sel.accepts(r.rule.rule()) || (kind.is_structural() && !sel.kinds.contains(&kind)) {
                continue;
            }
            let (key, _, g) = describe(r.rule, r.confidence);
            let e = m.entry(key).or_insert(g);
            e.artifacts += 1;
            if r.outermost[by.index()] {
                e.inclusive_allocated += r.inclusive.allocated;
            }
        }
        let mut v: Vec<Group> = m.into_values().collect();
        v.sort_by(|a, b| {
            b.exclusive
                .allocated
                .cmp(&a.exclusive.allocated)
                .then_with(|| a.key.cmp(&b.key))
        });
        v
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
/// path. `None` if cancelled.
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
) -> Option<Vec<UnclassifiedDir>> {
    let mut sub: Vec<u64> = vec![0; res.len()];
    walk(res, cls, cancelled, |v, _| {
        let n = res.node(v.node);
        if v.primary.is_none() && !n.state().skipped() {
            sub[v.node.index()] = n.allocated();
        }
        true
    })?;
    // Children always have larger ids than their parent.
    for i in (0..res.len()).rev() {
        if let Some(p) = res.node(NodeId::from_index(i)).parent() {
            debug_assert!(p.index() < i);
            let v = sub[i];
            sub[p.index()] += v;
        }
    }
    // Tree tops are the entries without a parent; their sums cover all.
    let total: u64 = (0..res.len())
        .filter(|&i| res.node(NodeId::from_index(i)).parent().is_none())
        .map(|i| sub[i])
        .sum();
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
            return None;
        }
    }
    // The path is the tie-break: build it once per row, not per comparison.
    rows.sort_by_cached_key(|r| {
        let mut p = Vec::new();
        res.node(r.node).path_bytes(&mut p);
        (std::cmp::Reverse(r.unclassified_allocated), p)
    });
    Some(rows)
}
