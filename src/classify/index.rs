//! The classification index: a sparse, sorted list of the entries that
//! carry a *direct* label, plus the rules for turning it into the label of
//! any entry (direct, inherited, or none).
//!
//! * Sparse: only entries with a direct match are stored (16 bytes each);
//!   everything else is resolved by walking to the nearest labelled
//!   ancestors. Absolute paths and names are never copied.
//! * Independent of the storage model: it refers to entries by [`NodeId`]
//!   and is valid for exactly the scan result it was built from: it records
//!   that result's [`ScanIdentity`] ([`Classification::belongs_to`]).
//! * Two layers (location and project) can each give an entry one label;
//!   they complement each other. The primary label is chosen by one total
//!   order ([`Ordering key`](Cand::key)) used everywhere.

use super::model::{Basis, Confidence, Layer, Provenance, Rule, RuleId, Scope};
use crate::storage::{NodeId, ScanIdentity, ScanResult};

use super::ComputeError;

/// A checked pairing for consumers making many lookups on one result.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BoundClassification<'a> {
    pub(crate) index: &'a Classification,
    res: &'a ScanResult,
}

impl BoundClassification<'_> {
    pub(crate) fn effective(self, node: NodeId) -> Effective {
        let mut cands = Vec::new();
        self.index
            .collect(self.res, Some(node), 0, [true, true], &mut cands);
        Effective::from_candidates(cands)
    }
}

const NO_RULE: u16 = u16::MAX;
pub(crate) const NO_ALT: u32 = u32::MAX;

/// A rule match on one entry, with the confidence the evidence supports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Label {
    rule: u16,
    pub confidence: Confidence,
    /// Where the observations behind the label come from (occupies what
    /// would otherwise be padding: a label stays 4 bytes).
    pub provenance: Provenance,
}

impl Label {
    pub(crate) const NONE: Label = Label {
        rule: NO_RULE,
        confidence: Confidence::Ambiguous,
        provenance: Provenance::Observed,
    };

    pub(crate) fn new(rule: RuleId, confidence: Confidence, provenance: Provenance) -> Label {
        Label {
            rule: rule.0,
            confidence,
            provenance,
        }
    }

    pub(crate) fn is_none(self) -> bool {
        self.rule == NO_RULE
    }

    pub fn rule_id(self) -> Option<RuleId> {
        (!self.is_none()).then_some(RuleId(self.rule))
    }
}

/// An entry that carries at least one direct label.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Direct {
    pub node: u32,
    pub loc: Label,
    pub proj: Label,
    /// Start of this entry's conflicting alternatives in `alts` (terminated
    /// by a `NONE` label), or [`NO_ALT`].
    pub alt: u32,
}

// The persistent index costs 16 bytes per labelled entry.
const _: () = assert!(std::mem::size_of::<Direct>() == 16);

impl Direct {
    pub(crate) fn label(&self, l: Layer) -> Label {
        match l {
            Layer::Location => self.loc,
            Layer::Project => self.proj,
        }
    }
}

/// How an entry came by a label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    /// A rule matched this entry itself.
    Direct,
    /// The nearest labelled ancestor with subtree scope; `distance` levels
    /// above. An inherited label is never stronger than `Inferred`.
    Inherited { from: NodeId, distance: u32 },
}

/// Why an entry is described the way it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Evidence {
    pub rule: RuleId,
    pub confidence: Confidence,
    pub via: Via,
    /// Where the provider's observations come from; inherited evidence
    /// keeps its provider's provenance.
    pub provenance: Provenance,
}

impl Evidence {
    pub fn rule(&self) -> &'static Rule {
        self.rule.rule()
    }

    pub fn basis(&self) -> Basis {
        self.rule().basis()
    }

    pub fn layer(&self) -> Layer {
        self.rule().layer()
    }

    /// The entry whose rule produced this evidence.
    pub fn provider(&self, entry: NodeId) -> NodeId {
        match self.via {
            Via::Direct => entry,
            Via::Inherited { from, .. } => from,
        }
    }

    pub fn is_direct(&self) -> bool {
        self.via == Via::Direct
    }

    /// Total order used for choosing the primary label: nearer evidence
    /// first (direct before inherited, then fewer levels), then the more
    /// specific basis, then rule order.
    pub(crate) fn key(&self) -> (u32, u8, u16) {
        let steps = match self.via {
            Via::Direct => 0,
            Via::Inherited { distance, .. } => distance,
        };
        (steps, self.rule().basis() as u8, self.rule.0)
    }

    pub(crate) fn make(label: Label, via: Via) -> Evidence {
        let confidence = match via {
            Via::Direct => label.confidence,
            // Inheritance is not evidence about this entry itself.
            Via::Inherited { .. } => label.confidence.max(Confidence::Inferred),
        };
        Evidence {
            rule: RuleId(label.rule),
            confidence,
            via,
            provenance: label.provenance,
        }
    }
}

/// The labels of one entry: the deterministic primary one used for grouped
/// reporting, and every complementary or conflicting one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Effective {
    pub primary: Option<Evidence>,
    pub also: Vec<Evidence>,
}

impl Effective {
    pub(crate) fn from_candidates(mut c: Vec<Evidence>) -> Effective {
        c.sort_by_key(Evidence::key);
        let mut it = c.into_iter();
        Effective {
            primary: it.next(),
            also: it.collect(),
        }
    }

    pub fn is_unclassified(&self) -> bool {
        self.primary.is_none()
    }
}

/// The primary label of an entry in a compact form (for lists).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tag {
    pub rule: RuleId,
    pub confidence: Confidence,
    /// A rule matched this very entry (not inherited).
    pub direct: bool,
    /// Number of further labels (complementary or conflicting).
    pub also: u8,
}

impl Tag {
    pub(crate) fn of(e: &Effective) -> Option<Tag> {
        e.primary.map(|p| Tag {
            rule: p.rule,
            confidence: p.confidence,
            direct: p.is_direct(),
            also: u8::try_from(e.also.len()).unwrap_or(u8::MAX),
        })
    }

    pub fn rule(&self) -> &'static Rule {
        self.rule.rule()
    }
}

/// Memory held by an index, by component.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IndexMemory {
    pub direct: usize,
    pub alternatives: usize,
}

impl IndexMemory {
    pub fn total(&self) -> usize {
        self.direct + self.alternatives
    }
}

/// What classification did (for diagnostics and benchmarks).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BuildStats {
    /// Directories examined for project structure.
    pub directories: u64,
    /// Rule matches before conflict resolution.
    pub matches: u64,
    /// Candidate labels rejected because the entry at the documented path
    /// or name is not of the kind the rule describes (a file where a
    /// directory is documented, a symbolic link, unknown metadata).
    pub rejected: u64,
    pub elapsed: std::time::Duration,
}

/// The classification of one scan result. Cloning it keeps it bound to the
/// same result.
#[derive(Debug, Clone)]
pub struct Classification {
    pub(crate) locations: std::sync::Arc<super::RegistryContext>,
    /// The result it was built from (the only identity that counts).
    scan: ScanIdentity,
    generation: u64,
    entries: usize,
    /// Sorted by node.
    direct: Vec<Direct>,
    alts: Vec<Label>,
    stats: BuildStats,
}

impl Classification {
    /// The platform whose conventions labelled the result (its location
    /// context's; `None`: only platform-neutral rules fired).
    pub fn platform(&self) -> Option<crate::platform::Platform> {
        self.locations.locations.platform
    }

    pub(crate) fn new(
        scan: ScanIdentity,
        generation: u64,
        entries: usize,
        direct: Vec<Direct>,
        alts: Vec<Label>,
        stats: BuildStats,
    ) -> Classification {
        debug_assert!(direct.windows(2).all(|w| w[0].node < w[1].node));
        Classification {
            locations: Default::default(),
            scan,
            generation,
            entries,
            direct,
            alts,
            stats,
        }
    }

    /// The caller's generation tag (as given to [`super::classify`]).
    /// Recorded only: it is not an identity (callers can reuse numbers).
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Entries of the result it was built from (informational; not an
    /// identity: unrelated results can have the same number of entries).
    pub fn entries(&self) -> usize {
        self.entries
    }

    /// The identity of the result this index was built from.
    pub fn scan(&self) -> &ScanIdentity {
        &self.scan
    }

    /// Whether this index was built from exactly `res` (the same
    /// [`ScanIdentity`]). Applying it to any other result is refused by
    /// every consumer that takes both.
    pub fn belongs_to(&self, res: &ScanResult) -> bool {
        self.scan == *res.identity()
    }

    pub(crate) fn bind<'a>(
        &'a self,
        res: &'a ScanResult,
    ) -> Result<BoundClassification<'a>, ComputeError> {
        if self.belongs_to(res) {
            Ok(BoundClassification { index: self, res })
        } else {
            Err(ComputeError::Mismatch)
        }
    }

    /// Entries with a direct label.
    pub fn direct_len(&self) -> usize {
        self.direct.len()
    }

    pub fn build_stats(&self) -> BuildStats {
        self.stats
    }

    pub fn memory_usage(&self) -> IndexMemory {
        IndexMemory {
            direct: self.direct.capacity() * std::mem::size_of::<Direct>(),
            alternatives: self.alts.capacity() * std::mem::size_of::<Label>(),
        }
    }

    pub(crate) fn directs(&self) -> &[Direct] {
        &self.direct
    }

    /// Every label stored at the entry, including conflicting alternatives.
    pub(crate) fn direct_labels<'a>(&'a self, d: &'a Direct) -> impl Iterator<Item = Label> + 'a {
        [Layer::Location, Layer::Project]
            .into_iter()
            .flat_map(move |layer| {
                let own = d.label(layer);
                own.rule_id()
                    .map(|_| own)
                    .into_iter()
                    .chain(self.alternatives(d, layer))
            })
    }

    pub(crate) fn find(&self, node: u32) -> Option<&Direct> {
        self.direct
            .binary_search_by_key(&node, |d| d.node)
            .ok()
            .map(|i| &self.direct[i])
    }

    /// Direct entries among the ids `lo..hi` (a directory's children).
    pub(crate) fn range(&self, lo: u32, hi: u32) -> &[Direct] {
        let a = self.direct.partition_point(|d| d.node < lo);
        let b = self.direct.partition_point(|d| d.node < hi);
        &self.direct[a..b]
    }

    /// Conflicting alternatives of `d` in `layer`.
    pub(crate) fn alternatives(
        &self,
        d: &Direct,
        layer: Layer,
    ) -> impl Iterator<Item = Label> + '_ {
        let start = if d.alt == NO_ALT {
            None
        } else {
            Some(d.alt as usize)
        };
        start
            .into_iter()
            .flat_map(move |s| self.alts[s..].iter().copied().take_while(|l| !l.is_none()))
            .filter(move |l| l.rule_id().is_some_and(|r| r.rule().layer() == layer))
    }

    /// Applies the direct labels of `d` (the entry at `node`, `steps` levels
    /// below the start of the walk) for the layers still needed.
    fn apply(
        &self,
        d: &Direct,
        node: NodeId,
        steps: u32,
        need: &mut [bool; 2],
        cands: &mut Vec<Evidence>,
    ) {
        for (i, layer) in [Layer::Location, Layer::Project].into_iter().enumerate() {
            let l = d.label(layer);
            if !need[i] || l.is_none() {
                continue;
            }
            let Some(rid) = l.rule_id() else { continue };
            // An entry-scope label describes only its own entry.
            if steps > 0 && rid.rule().scope == Scope::Entry {
                continue;
            }
            let via = if steps == 0 {
                Via::Direct
            } else {
                Via::Inherited {
                    from: node,
                    distance: steps,
                }
            };
            cands.push(Evidence::make(l, via));
            cands.extend(self.alternatives(d, layer).map(|a| Evidence::make(a, via)));
            need[i] = false;
        }
    }

    /// Walks from `start` upwards (`steps` is the distance of `start` from
    /// the entry being described) collecting the nearest label of every
    /// layer still needed.
    fn collect(
        &self,
        res: &ScanResult,
        start: Option<NodeId>,
        mut steps: u32,
        mut need: [bool; 2],
        cands: &mut Vec<Evidence>,
    ) {
        let mut cur = start;
        while let Some(n) = cur {
            if !need[0] && !need[1] {
                break;
            }
            if let Some(d) = self.find(n.0) {
                self.apply(d, n, steps, &mut need, cands);
            }
            cur = res.node(n).parent();
            steps += 1;
        }
    }

    /// Labels of `node`, direct or inherited from the nearest ancestors,
    /// and the complementary ones. Reads only the index and the tree.
    pub fn effective(&self, res: &ScanResult, node: NodeId) -> Result<Effective, ComputeError> {
        Ok(self.bind(res)?.effective(node))
    }

    /// The compact form of [`Classification::effective`] for list rows.
    pub fn tag(&self, res: &ScanResult, node: NodeId) -> Result<Option<Tag>, ComputeError> {
        Ok(Tag::of(&self.effective(res, node)?))
    }

    /// Tags of every child of `dir` in id order. Children without a direct
    /// label share what they inherit, which is resolved once, so a
    /// directory of a million entries costs one lookup per labelled child.
    pub fn child_tags(
        &self,
        res: &ScanResult,
        dir: NodeId,
        mut f: impl FnMut(NodeId, Option<Tag>),
    ) -> Result<(), ComputeError> {
        self.bind(res)?;
        let node = res.node(dir);
        let (Some(first), Some(last)) = (node.children().next(), node.children().next_back())
        else {
            return Ok(());
        };
        let mut base = Vec::new();
        self.collect(res, Some(dir), 1, [true, true], &mut base);
        let inherited = Tag::of(&Effective::from_candidates(base));
        let direct = self.range(first.0, last.0 + 1);
        let mut p = 0;
        for c in node.children() {
            if p < direct.len() && direct[p].node == c.0 {
                let d = &direct[p];
                p += 1;
                let mut need = [true, true];
                let mut cands = Vec::new();
                self.apply(d, c, 0, &mut need, &mut cands);
                self.collect(res, Some(dir), 1, need, &mut cands);
                f(c, Tag::of(&Effective::from_candidates(cands)));
            } else {
                f(c, inherited);
            }
        }
        Ok(())
    }

    /// The primary label of `node`, if any.
    pub fn primary(
        &self,
        res: &ScanResult,
        node: NodeId,
    ) -> Result<Option<Evidence>, ComputeError> {
        Ok(self.effective(res, node)?.primary)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_none_is_not_a_rule() {
        assert!(Label::NONE.is_none());
        assert_eq!(Label::NONE.rule_id(), None);
        assert_eq!(std::mem::size_of::<Label>(), 4);
    }
}
