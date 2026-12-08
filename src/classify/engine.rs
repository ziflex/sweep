//! Builds a [`Classification`] from an immutable [`ScanResult`].
//!
//! The engine reads only the in-memory tree: it looks up exact child names
//! (binary search over the name-sorted children), never lists a directory,
//! never reads a file and never spawns a process. One preorder walk over the
//! *directories* of the scan discovers project structure; registered
//! locations are resolved by path lookups. Cancellation is checked every
//! 4096 directories.

use super::index::{BuildStats, Classification, Direct, Label, NO_ALT};
use super::model::{Confidence, Layer, Marker, Place, Rule, RuleId, Scope};
use super::rules;
use crate::platform::Kind;
use crate::storage::{NodeId, ScanResult};
use crate::targets::Target;
use std::collections::HashMap;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::time::Instant;

/// Directories examined between cancellation checks.
const CHECK_EVERY: u32 = 4096;

/// The resolved registered locations a classification may anchor at.
/// Plain data: building it touches no filesystem.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Locations {
    /// The user's home directory (pseudo-location `home`), absolute.
    pub home: Vec<u8>,
    /// Registered targets: stable id and resolved absolute path.
    pub targets: Vec<(&'static str, Vec<u8>)>,
}

impl Locations {
    pub fn from_targets(home: &Path, targets: &[Target]) -> Locations {
        Locations {
            home: home.as_os_str().as_bytes().to_vec(),
            targets: targets
                .iter()
                .map(|t| (t.id, t.path.as_os_str().as_bytes().to_vec()))
                .collect(),
        }
    }

    fn path_of(&self, anchor: &str) -> Option<&[u8]> {
        if anchor == rules::HOME {
            return (!self.home.is_empty()).then_some(self.home.as_slice());
        }
        self.targets
            .iter()
            .find(|(id, _)| *id == anchor)
            .map(|(_, p)| p.as_slice())
    }
}

struct Beside {
    rule: u16,
    /// Bits of `keys` (0 = any project marker).
    markers: u64,
    path: Vec<&'static [u8]>,
    corroborate: Vec<&'static [u8]>,
}

struct Sig {
    rule: u16,
    mask: u64,
}

struct LocRule {
    rule: u16,
    path: Vec<&'static [u8]>,
}

/// The rule table prepared for matching. Cheap to build (a few hundred
/// rules); built per classification so no global state is needed.
struct Compiled {
    /// Child names whose presence is tested in every directory: the
    /// markers (index = `Marker as usize`) then the signature files.
    keys: Vec<&'static [u8]>,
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
        let mut keys: Vec<&'static [u8]> =
            Marker::ALL.iter().map(|m| m.file().as_bytes()).collect();
        let key = |name: &'static str, keys: &mut Vec<&'static [u8]>| -> u64 {
            let b = name.as_bytes();
            let i = keys.iter().position(|k| *k == b).unwrap_or_else(|| {
                keys.push(b);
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
                    path: Vec::new(),
                }),
                Place::Under { anchor, path } => c.loc.entry(anchor).or_default().push(LocRule {
                    rule: idx,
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
                    corroborate: corroborate.iter().map(|s| s.as_bytes()).collect(),
                }),
                Place::Signature { all: files } => {
                    let mask = files.iter().fold(0, |a, f| a | key(f, &mut keys));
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

    /// Which of `keys` are children of `node`.
    fn present(&self, res: &ScanResult, node: NodeId) -> u64 {
        let n = res.node(node);
        let mut m = 0u64;
        for (i, k) in self.keys.iter().enumerate() {
            if n.child(k).is_some() {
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

/// The entry for an absolute path inside the scan: a requested root with
/// that exact spelling, else a descent through the tree whose root is a
/// component-wise prefix. Exact bytes; nothing is folded or normalized.
pub fn find_node(res: &ScanResult, path: &[u8]) -> Option<NodeId> {
    if path.first() != Some(&b'/') {
        return None;
    }
    for r in res.roots() {
        let spelled = r.requested.as_os_str().as_bytes() == path
            || r.path
                .as_ref()
                .is_some_and(|p| p.as_os_str().as_bytes() == path);
        if spelled && let Some(n) = r.node {
            return Some(n);
        }
    }
    let parts: Vec<&[u8]> = path
        .split(|b| *b == b'/')
        .filter(|c| !c.is_empty())
        .collect();
    for &t in res.trees() {
        let name = res.node(t).name_bytes();
        let tparts: Vec<&[u8]> = name
            .split(|b| *b == b'/')
            .filter(|c| !c.is_empty())
            .collect();
        if parts.len() >= tparts.len() && parts[..tparts.len()] == tparts[..] {
            let mut cur = t;
            for p in &parts[tparts.len()..] {
                cur = res.node(cur).child(p)?;
            }
            return Some(cur);
        }
    }
    None
}

#[derive(Debug, Clone, Copy)]
struct Raw {
    node: u32,
    rule: u16,
    confidence: Confidence,
}

/// Classifies `res`. `generation` is the caller's identity of the result
/// (the explorer's scan generation); it is only recorded. Returns `None`
/// when `cancelled` fires.
pub fn classify(
    res: &ScanResult,
    locs: &Locations,
    generation: u64,
    cancelled: &dyn Fn() -> bool,
) -> Option<Classification> {
    let t0 = Instant::now();
    let c = Compiled::new();
    let mut raw: Vec<Raw> = Vec::new();
    let mut stats = BuildStats::default();

    // 1. Registered locations and the layouts below them.
    let mut anchors: Vec<&'static str> = c.loc.keys().copied().collect();
    anchors.sort_unstable();
    for a in anchors {
        let Some(p) = locs.path_of(a) else { continue };
        let Some(anchor) = find_node(res, p) else {
            continue;
        };
        for lr in &c.loc[a] {
            let rule = c.rule(lr.rule);
            for n in resolve_path(res, anchor, &lr.path) {
                raw.push(Raw {
                    node: n.0,
                    rule: lr.rule,
                    confidence: rule.confidence,
                });
            }
        }
        if cancelled() {
            return None;
        }
    }
    // Entries below which project discovery stops (opaque location labels).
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

        if let Some(r) = c.named_rule(
            node.name_bytes()
                .rsplit(|b| *b == b'/')
                .next()
                .unwrap_or(&[]),
        ) {
            let rule = c.rule(r);
            raw.push(Raw {
                node: n,
                rule: r,
                confidence: rule.confidence,
            });
            if rule.opaque {
                descend = false;
            }
        }
        if descend && node.child_count() > 0 {
            let present = c.present(res, id);
            for s in &c.sigs {
                if present & s.mask == s.mask {
                    let rule = c.rule(s.rule);
                    raw.push(Raw {
                        node: n,
                        rule: s.rule,
                        confidence: rule.confidence,
                    });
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
                    raw.push(Raw {
                        node: n,
                        rule: r,
                        confidence: c.rule(r).confidence,
                    });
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
                        if tn.kind() != Kind::Dir && rule.kind != super::model::Kind::Repository {
                            continue;
                        }
                        let corroborated = b.corroborate.iter().any(|k| tn.child(k).is_some());
                        raw.push(Raw {
                            node: t.0,
                            rule: b.rule,
                            confidence: if corroborated {
                                Confidence::Recognized
                            } else {
                                rule.confidence
                            },
                        });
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
    Some(Classification::new(
        generation,
        res.len(),
        direct,
        alts,
        stats,
    ))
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
            let mut label = Label::new(RuleId(best.rule), best.confidence);
            let mut conflicts: Vec<Label> = Vec::new();
            for g in &group[1..] {
                let r = &all[usize::from(g.rule)];
                if r.basis() == brule.basis()
                    && (r.ecosystem, r.kind) != (brule.ecosystem, brule.kind)
                    && !conflicts
                        .iter()
                        .any(|l| l.rule_id() == Some(RuleId(g.rule)))
                {
                    conflicts.push(Label::new(RuleId(g.rule), Confidence::Ambiguous));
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
