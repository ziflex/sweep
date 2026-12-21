//! Builds a [`Classification`] from an immutable [`ScanResult`].
//!
//! The engine reads only the in-memory tree: it looks up exact child names
//! (binary search over the name-sorted children), never lists a directory,
//! never reads a file and never spawns a process. One preorder walk over the
//! *directories* of the scan discovers project structure; registered
//! locations are resolved by path lookups. Cancellation is checked every
//! 4096 directories.

use super::index::{BuildStats, Classification, Direct, Label, NO_ALT};
use super::model::{
    Confidence, Evid, Expect, Layer, Marker, Place, Provenance, Rule, RuleId, Scope,
};
use super::rules;
use crate::platform::Kind;
use crate::storage::locate::components;
use crate::storage::{EntryPoint, EntryPoints, NodeId, ScanResult};
use crate::targets::{Source, Target};
use std::collections::{HashMap, HashSet};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::time::Instant;

/// Directories examined between cancellation checks.
const CHECK_EVERY: u32 = 4096;

/// The resolved registered locations a classification may anchor at.
/// Plain data: building it touches no filesystem.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Locations {
    /// The platform whose conventions apply: platform rules
    /// ([`Rule::only`](crate::classify::model::Rule::only)) fire only in a
    /// context of their platform. `None` (bare locations) fires none of them.
    pub platform: Option<crate::platform::Platform>,
    /// The absolute home directory, or empty when the home anchor is unavailable.
    pub home: Vec<u8>,
    /// Registered targets: stable id, resolved absolute path, and how the path
    /// was resolved; then the platform's context locations (personal folders,
    /// `Source::Config`), whose path is empty when the configuration does not
    /// establish them. One entry per registry evidence trace, in its order.
    pub targets: Vec<(&'static str, Vec<u8>, Source)>,
}

/// Resolved classification inputs with their original dependency evidence.
/// Bare Locations remain useful for standalone classification but lack proof.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RegistryContext {
    pub(crate) locations: Locations,
    pub(crate) evidence: Option<crate::targets::Evidence>,
}
impl RegistryContext {
    /// The resolved locations, without their dependency evidence.
    pub fn locations(&self) -> &Locations {
        &self.locations
    }
}
impl From<&crate::targets::Resolution> for RegistryContext {
    fn from(r: &crate::targets::Resolution) -> Self {
        Self {
            locations: Locations::from_resolution(r),
            evidence: Some(r.evidence.clone()),
        }
    }
}
impl From<Locations> for RegistryContext {
    fn from(locations: Locations) -> Self {
        Self {
            locations,
            evidence: None,
        }
    }
}
impl Locations {
    pub fn from_targets(
        platform: crate::platform::Platform,
        home: &Path,
        targets: &[Target],
    ) -> Locations {
        Self::registered(platform, home.is_absolute().then_some(home), targets)
    }

    fn registered(
        platform: crate::platform::Platform,
        home: Option<&Path>,
        targets: &[Target],
    ) -> Self {
        Locations {
            platform: Some(platform),
            home: home
                .map(|p| p.as_os_str().as_bytes().to_vec())
                .unwrap_or_default(),
            targets: targets
                .iter()
                .map(|t| (t.id, t.path.as_os_str().as_bytes().to_vec(), t.source))
                .collect(),
        }
    }

    /// Targets, then context locations (an unresolved one has an empty path).
    fn from_resolution(r: &crate::targets::Resolution) -> Locations {
        let mut locations = Self::registered(r.platform, r.home.path(), &r.targets);
        locations.targets.extend(r.context.iter().map(|c| {
            let path = c.path.as_ref().map(|p| p.as_os_str().as_bytes().to_vec());
            (c.id, path.unwrap_or_default(), Source::Config)
        }));
        locations
    }

    fn location(&self, anchor: &str) -> Option<(&[u8], Option<Source>)> {
        if anchor == rules::HOME {
            return (!self.home.is_empty()).then_some((self.home.as_slice(), None));
        }
        self.targets
            .iter()
            .find(|(id, _, _)| *id == anchor)
            .filter(|(_, p, _)| !p.is_empty())
            .map(|(_, p, source)| (p.as_slice(), Some(*source)))
    }
}

struct Beside {
    rule: u16,
    /// Bits of `keys` (0 = any project marker).
    markers: u64,
    path: Vec<&'static [u8]>,
    corroborate: &'static [Evid],
}

struct Sig {
    rule: u16,
    mask: u64,
}

struct LocRule {
    rule: u16,
    required_source: Option<Source>,
    path: Vec<&'static [u8]>,
}

/// The rule table prepared for matching. Cheap to build (a few hundred
/// rules); built per classification so no global state is needed.
struct Compiled {
    /// Typed children whose presence is tested in every directory: the
    /// markers (index = `Marker as usize`) then the signature entries. A
    /// key is present only when a child of that name satisfies its
    /// [`Expect::evidences`] predicate.
    keys: Vec<(&'static [u8], Expect)>,
    marker_mask: u64,
    roots: [u16; Marker::ALL.len()],
    beside: Vec<Beside>,
    sigs: Vec<Sig>,
    /// Sorted by name.
    named: Vec<(&'static [u8], u16)>,
    loc: HashMap<&'static str, Vec<LocRule>>,
}

fn comps(path: &'static str) -> Vec<&'static [u8]> {
    path.split('/')
        .filter(|c| !c.is_empty())
        .map(str::as_bytes)
        .collect()
}

impl Compiled {
    fn new() -> Compiled {
        let all = rules::all();
        let mut keys: Vec<(&'static [u8], Expect)> = Marker::ALL
            .iter()
            .map(|m| (m.file().as_bytes(), m.expect()))
            .collect();
        let key = |e: &Evid, keys: &mut Vec<(&'static [u8], Expect)>| -> u64 {
            let k = (e.name.as_bytes(), e.expect);
            let i = keys.iter().position(|x| *x == k).unwrap_or_else(|| {
                keys.push(k);
                keys.len() - 1
            });
            1u64 << i
        };
        let mut c = Compiled {
            keys: Vec::new(),
            marker_mask: (1u64 << Marker::ALL.len()) - 1,
            roots: [u16::MAX; Marker::ALL.len()],
            beside: Vec::new(),
            sigs: Vec::new(),
            named: Vec::new(),
            loc: HashMap::new(),
        };
        for (i, r) in all.iter().enumerate() {
            let idx = u16::try_from(i).unwrap_or(u16::MAX);
            match r.place {
                Place::Target(a) => c.loc.entry(a).or_default().push(LocRule {
                    rule: idx,
                    required_source: None,
                    path: Vec::new(),
                }),
                Place::Under {
                    anchor,
                    path,
                    required_source,
                } => c.loc.entry(anchor).or_default().push(LocRule {
                    rule: idx,
                    required_source,
                    path: comps(path),
                }),
                Place::ProjectRoot(m) => c.roots[m as usize] = idx,
                Place::Beside {
                    markers,
                    path,
                    corroborate,
                } => c.beside.push(Beside {
                    rule: idx,
                    markers: markers.iter().fold(0, |a, m| a | (1u64 << (*m as u32))),
                    path: comps(path),
                    corroborate,
                }),
                Place::Signature { all: files } => {
                    let mask = files.iter().fold(0, |a, f| a | key(f, &mut keys));
                    debug_assert!(keys.len() <= 64, "key bitmask overflow");
                    c.sigs.push(Sig { rule: idx, mask });
                }
                Place::Named { names } => {
                    c.named.extend(names.iter().map(|n| (n.as_bytes(), idx)));
                }
            }
        }
        c.named.sort_by(|a, b| a.0.cmp(b.0).then(a.1.cmp(&b.1)));
        c.keys = keys;
        c
    }

    fn rule(&self, i: u16) -> &'static Rule {
        &rules::all()[usize::from(i)]
    }

    fn named_rule(&self, name: &[u8]) -> Option<u16> {
        let i = self.named.partition_point(|(n, _)| *n < name);
        self.named
            .get(i)
            .filter(|(n, _)| *n == name)
            .map(|(_, r)| *r)
    }

    /// Which of `keys` are children of `node` of the expected kind.
    fn present(&self, res: &ScanResult, node: NodeId) -> u64 {
        let n = res.node(node);
        let mut m = 0u64;
        for (i, (name, expect)) in self.keys.iter().enumerate() {
            if n.child(name).is_some_and(|c| expect.evidences(res.node(c))) {
                m |= 1 << i;
            }
        }
        m
    }
}

/// Descends `comps` from `start` by exact name; `*` fans out over every
/// child. Missing components (or unlisted directories) end the descent:
/// absence from the scan is not evidence of absence on disk.
fn resolve_path(res: &ScanResult, start: NodeId, parts: &[&[u8]]) -> Vec<NodeId> {
    let mut cur = vec![start];
    for p in parts {
        let mut next = Vec::new();
        for n in &cur {
            let node = res.node(*n);
            if *p == b"*" {
                next.extend(node.children());
            } else if let Some(c) = node.child(p) {
                next.push(c);
            }
        }
        cur = next;
        if cur.is_empty() {
            break;
        }
    }
    cur
}

/// The entry for an absolute path inside the scan, through the storage
/// layer's location contract ([`crate::storage::locate`]): every tree and
/// every matched requested root, most specific first, continuing after a
/// failed descent. Exact bytes; nothing is folded or normalized.
pub fn find_node(res: &ScanResult, path: &[u8]) -> Option<NodeId> {
    res.entry_points().find(path)
}

#[derive(Debug, Clone, Copy)]
struct Raw {
    node: u32,
    rule: u16,
    confidence: Confidence,
    prov: Provenance,
}

impl Raw {
    fn observed(node: u32, rule: u16, confidence: Confidence) -> Raw {
        Raw {
            node,
            rule,
            confidence,
            prov: Provenance::Observed,
        }
    }
}

/// Whether `actual` matches `pattern` component by component (`*` matches
/// any one component). Exact bytes.
fn matches(pattern: &[&[u8]], actual: &[&[u8]]) -> bool {
    pattern.len() == actual.len()
        && pattern
            .iter()
            .zip(actual)
            .all(|(p, a)| *p == b"*" || p == a)
}

/// Descends `parts` from `start` (`*` fans out over every child), pushing
/// each entry reached with its path as spelled from the entry point.
fn descend_pattern(
    res: &ScanResult,
    start: NodeId,
    spelled: &[u8],
    parts: &[&[u8]],
    out: &mut Vec<(NodeId, Vec<u8>)>,
) {
    let mut cur = vec![(start, spelled.to_vec())];
    for p in parts {
        let mut next = Vec::new();
        for (n, path) in &cur {
            let node = res.node(*n);
            let mut push = |c: NodeId, name: &[u8]| {
                let mut q = path.clone();
                if !q.ends_with(b"/") {
                    q.push(b'/');
                }
                q.extend_from_slice(name);
                next.push((c, q));
            };
            if *p == b"*" {
                for c in node.children() {
                    push(c, res.node(c).name_bytes());
                }
            } else if let Some(c) = node.child(p) {
                push(c, p);
            }
        }
        cur = next;
        if cur.is_empty() {
            return;
        }
    }
    out.extend(cur);
}

/// The registered-location labels of a scan (docs/classification.md,
/// *Registered locations and narrow scans*).
///
/// A rule's location is the pattern `anchor ++ path`. Every entry point of
/// the result (trees and matched requested roots, most specific first) is
/// compared with it component by component. Two responsibilities are kept
/// apart:
///
/// * **Identity: which entry is the location?** An entry point at or above
///   the location descends the rest of the pattern. A location spelled the
///   same way from several entry points is the entry reached by the most
///   specific one: an independently scanned nested tree, not the covering
///   tree's excluded placeholder for it. Later entry points that reach
///   another entry for that spelling are discarded; those that reach the
///   same entry (a covered root, a scanner-recorded alias) are not.
/// * **Evidence: how well was it observed?** For each authoritative entry
///   the strongest provenance among the entry points that reached it
///   applies ([`Provenance::strength`]): `Observed` when some entry point is
///   at or above the anchor (the anchor and the layout below it were
///   observed), `AnchorOutside` otherwise. A redundant requested root
///   therefore never weakens what another entry point observed. Nothing is
///   combined across rules or across entries.
///
/// A tree root strictly below the location gets the location as *context*
/// (`Outside`): only subtree rules, only the deepest such location per
/// root (as inheritance would choose), only if no location label lands on
/// the root itself, and for any root whose metadata establishes a regular
/// file or a directory ([`Expect::CONTEXT_ROOT`]): context is attribution
/// to a descendant, not recognition of the location, so the root need not
/// have the location's own kind.
///
/// Labels that were not fully observed are capped at `Inferred`.
fn locations(
    res: &ScanResult,
    eps: &EntryPoints<'_>,
    c: &Compiled,
    locs: &Locations,
    stats: &mut BuildStats,
    raw: &mut Vec<Raw>,
    cancelled: &dyn Fn() -> bool,
) -> Option<()> {
    let points: Vec<(Vec<&[u8]>, &EntryPoint<'_>)> = eps
        .iter()
        .map(|e| (components(e.path).collect(), e))
        .collect();
    let mut on_node: HashSet<u32> = HashSet::new();
    // (tree root, location depth, rule)
    let mut outside: Vec<(u32, usize, u16)> = Vec::new();
    // Per rule, reused: the entry each spelling of the location resolved to
    // (identity) and the strongest provenance per entry (evidence).
    let mut claimed: HashMap<Vec<u8>, u32> = HashMap::new();
    let mut best: HashMap<u32, Provenance> = HashMap::new();
    let mut found: Vec<(NodeId, Vec<u8>)> = Vec::new();
    let mut resolved: Vec<(u32, Provenance)> = Vec::new();
    let mut anchors: Vec<&'static str> = c.loc.keys().copied().collect();
    anchors.sort_unstable();
    for a in anchors {
        let Some((ap, source)) = locs.location(a) else {
            continue;
        };
        if ap.first() != Some(&b'/') {
            continue;
        }
        let acomps: Vec<&[u8]> = components(ap).collect();
        for lr in &c.loc[a] {
            if lr.required_source.is_some() && lr.required_source != source {
                continue;
            }
            let rule = c.rule(lr.rule);
            if rule.only.is_some() && rule.only != locs.platform {
                continue;
            }
            let pat: Vec<&[u8]> = acomps.iter().chain(lr.path.iter()).copied().collect();
            claimed.clear();
            best.clear();
            for (ec, e) in &points {
                let (en, top, epath) = (&e.node, &e.tree_root, e.path);
                let k = ec.len();
                if k <= pat.len() {
                    if !matches(&pat[..k], ec) {
                        continue;
                    }
                    let prov = if k <= acomps.len() {
                        Provenance::Observed
                    } else {
                        Provenance::AnchorOutside
                    };
                    found.clear();
                    descend_pattern(res, *en, epath, &pat[k..], &mut found);
                    for (n, spelled) in found.drain(..) {
                        // Identity: the first (most specific) entry point
                        // to resolve a spelling decides its entry, even when
                        // the entry is rejected below: a less specific entry
                        // point's view of the same spelling (a placeholder)
                        // must not stand in for it.
                        if *claimed.entry(spelled).or_insert(n.0) != n.0 {
                            continue;
                        }
                        // Evidence: the strongest provenance for the entry.
                        let slot = best.entry(n.0).or_insert(prov);
                        if prov.strength() > slot.strength() {
                            *slot = prov;
                        }
                    }
                } else if *top && rule.scope == Scope::Subtree && matches(&pat, &ec[..pat.len()]) {
                    outside.push((en.0, pat.len(), lr.rule));
                }
            }
            resolved.clear();
            resolved.extend(best.drain());
            resolved.sort_unstable_by_key(|r| r.0);
            for &(n, prov) in &resolved {
                // Direct recognition: the entry at the location is of the
                // kind the rule describes.
                if !rule.entry.describes(res.node(NodeId(n))) {
                    stats.rejected += 1;
                    continue;
                }
                let confidence = match prov {
                    Provenance::Observed => rule.confidence,
                    _ => rule.confidence.max(Confidence::Inferred),
                };
                on_node.insert(n);
                raw.push(Raw {
                    node: n,
                    rule: lr.rule,
                    confidence,
                    prov,
                });
            }
        }
        if cancelled() {
            return None;
        }
    }
    outside.sort_unstable();
    outside.dedup();
    let mut i = 0;
    while i < outside.len() {
        let root = outside[i].0;
        let mut j = i;
        while j < outside.len() && outside[j].0 == root {
            j += 1;
        }
        let deepest = outside[i..j].iter().map(|o| o.1).max().unwrap_or(0);
        // Contextual attribution: the root only has to be an established
        // file or directory, not the kind the location itself is.
        if !on_node.contains(&root) && Expect::CONTEXT_ROOT.describes(res.node(NodeId(root))) {
            for &(_, d, r) in &outside[i..j] {
                if d != deepest {
                    continue;
                }
                raw.push(Raw {
                    node: root,
                    rule: r,
                    confidence: c.rule(r).confidence.max(Confidence::Inferred),
                    prov: Provenance::Outside,
                });
            }
        }
        i = j;
    }
    // Opaque names in a tree root's own resolved path: a scan rooted inside
    // `…/node_modules/…` or `…/__pycache__/…` is inside an opaque store.
    // The name of every ancestor of a resolved root path is known (the
    // scanner resolved it), so the deepest such name gives context; the
    // root's own name is examined by the project walk. Like registered
    // locations, only subtree rules give context, to any established file
    // or directory root.
    for (ec, e) in &points {
        let (en, top) = (&e.node, e.tree_root);
        if !top || ec.len() < 2 || !Expect::CONTEXT_ROOT.describes(res.node(*en)) {
            continue;
        }
        let found = ec[..ec.len() - 1].iter().rev().find_map(|name| {
            c.named_rule(name)
                .filter(|r| c.rule(*r).opaque && c.rule(*r).scope == Scope::Subtree)
        });
        if let Some(r) = found {
            raw.push(Raw {
                node: en.0,
                rule: r,
                confidence: c.rule(r).confidence.max(Confidence::Inferred),
                prov: Provenance::Outside,
            });
        }
    }
    Some(())
}

/// Classifies `res`. The classification is bound to `res`'s
/// [`crate::storage::ScanIdentity`]; `generation` is the caller's tag (the
/// explorer's scan generation) and is only recorded. Returns `None`
/// when `cancelled` fires.
pub fn classify(
    res: &ScanResult,
    locs: &Locations,
    generation: u64,
    cancelled: &dyn Fn() -> bool,
) -> Option<Classification> {
    classify_registry(
        res,
        std::sync::Arc::new(locs.clone().into()),
        generation,
        cancelled,
    )
}

/// Retain the exact registry context used to build this classification.
pub fn classify_registry(
    res: &ScanResult,
    context: std::sync::Arc<RegistryContext>,
    generation: u64,
    cancelled: &dyn Fn() -> bool,
) -> Option<Classification> {
    let locs = &context.locations;
    let t0 = Instant::now();
    let c = Compiled::new();
    let mut raw: Vec<Raw> = Vec::new();
    let mut stats = BuildStats::default();

    // 1. Registered locations and the layouts below them.
    let eps = res.entry_points();
    locations(res, &eps, &c, locs, &mut stats, &mut raw, cancelled)?;
    // Entries below which project discovery stops (opaque labels found so
    // far: registered locations, and context from outside the scan).
    let mut loc_opaque: Vec<u32> = raw
        .iter()
        .filter(|r| {
            let rule = c.rule(r.rule);
            rule.opaque && rule.scope == Scope::Subtree
        })
        .map(|r| r.node)
        .collect();
    loc_opaque.sort_unstable();
    loc_opaque.dedup();
    let is_opaque = |n: u32| !loc_opaque.is_empty() && loc_opaque.binary_search(&n).is_ok();

    // 2. Project structure: one preorder walk over directories.
    let mut stack: Vec<u32> = res
        .trees()
        .iter()
        .rev()
        .map(|t| t.0)
        .filter(|t| !is_opaque(*t))
        .collect();
    let mut tick = 0u32;
    while let Some(n) = stack.pop() {
        tick = tick.wrapping_add(1);
        if tick.is_multiple_of(CHECK_EVERY) && cancelled() {
            return None;
        }
        let id = NodeId(n);
        let node = res.node(id);
        if node.kind() != Kind::Dir {
            continue;
        }
        stats.directories += 1;
        let mut blocked_kids: Vec<u32> = Vec::new();
        let mut descend = true;
        // Labels of this directory itself need its kind established by its
        // own metadata (a kind known only from a listing is not enough).
        let typed = Expect::DIR.describes(node);

        if typed
            && let Some(r) = c.named_rule(
                node.name_bytes()
                    .rsplit(|b| *b == b'/')
                    .next()
                    .unwrap_or(&[]),
            )
        {
            let rule = c.rule(r);
            raw.push(Raw::observed(n, r, rule.confidence));
            if rule.opaque {
                descend = false;
            }
        }
        if typed && descend && node.child_count() > 0 {
            let present = c.present(res, id);
            for s in &c.sigs {
                if present & s.mask == s.mask {
                    let rule = c.rule(s.rule);
                    raw.push(Raw::observed(n, s.rule, rule.confidence));
                    if rule.opaque {
                        descend = false;
                    }
                }
            }
            if descend {
                let markers = present & c.marker_mask;
                if markers != 0 {
                    let m = markers.trailing_zeros() as usize;
                    let r = c.roots[m];
                    raw.push(Raw::observed(n, r, c.rule(r).confidence));
                    for b in &c.beside {
                        let applies = if b.markers == 0 {
                            true
                        } else {
                            markers & b.markers != 0
                        };
                        if !applies {
                            continue;
                        }
                        let Some(&t) = resolve_path(res, id, &b.path).first() else {
                            continue;
                        };
                        let rule = c.rule(b.rule);
                        let tn = res.node(t);
                        if !rule.entry.describes(tn) {
                            stats.rejected += 1;
                            continue;
                        }
                        let corroborated = b.corroborate.iter().any(|e| {
                            tn.child(e.name.as_bytes())
                                .is_some_and(|k| e.expect.evidences(res.node(k)))
                        });
                        let confidence = if corroborated {
                            Confidence::Recognized
                        } else {
                            rule.confidence
                        };
                        raw.push(Raw::observed(t.0, b.rule, confidence));
                        if rule.opaque {
                            blocked_kids.push(t.0);
                        }
                    }
                }
            }
        }
        if descend {
            for k in node.children() {
                if res.node(k).kind() == Kind::Dir
                    && !blocked_kids.contains(&k.0)
                    && !is_opaque(k.0)
                {
                    stack.push(k.0);
                }
            }
        }
    }
    stats.matches = raw.len() as u64;
    if cancelled() {
        return None;
    }

    let (direct, alts) = resolve(raw);
    stats.elapsed = t0.elapsed();
    let mut classification = Classification::new(
        res.identity().clone(),
        generation,
        res.len(),
        direct,
        alts,
        stats,
    );
    classification.locations = context;
    Some(classification)
}

/// Chooses, per entry and layer, the most specific rule; equally specific
/// rules of different ecosystem or kind are conflicting evidence: all of
/// them become `Ambiguous` and the extra ones are kept as alternatives.
fn resolve(mut raw: Vec<Raw>) -> (Vec<Direct>, Vec<Label>) {
    let all = rules::all();
    let layer_of = |r: &Raw| all[usize::from(r.rule)].layer();
    raw.sort_by_key(|r| {
        let rule = &all[usize::from(r.rule)];
        (
            r.node,
            rule.layer() as u8,
            rule.basis() as u8,
            r.rule,
            r.confidence,
            // Several raws of one rule on one entry (it was reached from
            // several entry points): the best-observed one is first.
            u8::MAX - r.prov.strength(),
        )
    });
    let mut direct: Vec<Direct> = Vec::new();
    let mut alts: Vec<Label> = Vec::new();
    let mut i = 0;
    while i < raw.len() {
        let node = raw[i].node;
        let mut d = Direct {
            node,
            loc: Label::NONE,
            proj: Label::NONE,
            alt: NO_ALT,
        };
        let mut j = i;
        while j < raw.len() && raw[j].node == node {
            j += 1;
        }
        let mut k = i;
        while k < j {
            let layer = layer_of(&raw[k]);
            let mut m = k;
            while m < j && layer_of(&raw[m]) == layer {
                m += 1;
            }
            let group = &raw[k..m];
            let best = group[0];
            let brule = &all[usize::from(best.rule)];
            let mut label = Label::new(RuleId(best.rule), best.confidence, best.prov);
            let mut conflicts: Vec<Label> = Vec::new();
            for g in &group[1..] {
                let r = &all[usize::from(g.rule)];
                if r.basis() == brule.basis()
                    && (r.ecosystem, r.kind) != (brule.ecosystem, brule.kind)
                    && !conflicts
                        .iter()
                        .any(|l| l.rule_id() == Some(RuleId(g.rule)))
                {
                    conflicts.push(Label::new(RuleId(g.rule), Confidence::Ambiguous, g.prov));
                }
            }
            if !conflicts.is_empty() {
                label.confidence = Confidence::Ambiguous;
                if d.alt == NO_ALT {
                    d.alt = alts.len() as u32;
                }
                alts.extend(conflicts);
            }
            match layer {
                Layer::Location => d.loc = label,
                Layer::Project => d.proj = label,
            }
            k = m;
        }
        if d.alt != NO_ALT {
            alts.push(Label::NONE);
        }
        direct.push(d);
        i = j;
    }
    direct.shrink_to_fit();
    alts.shrink_to_fit();
    (direct, alts)
}
