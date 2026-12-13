//! Reviewed indices describe what to check. No scan reference survives a native call.
use super::{FileObserver, Mounts, Origin, Reason, Unit, evidence::Evidence, filesystem::object};
use crate::{
    classify::{Effective, Via},
    plan::{Observation, UnitAssessment},
    platform::{FileId, Kind, Meta},
    policy::{Assessment, Reason as PolicyReason, Role},
    storage::{
        AllocId, NodeId, RootRecord, RootStatus, ScanResult, State,
        locate::{self, Anchor, Attachment},
    },
};
use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum RootContextStatus {
    #[default]
    Unobserved,
    Equivalent,
    Incomplete,
    Changed,
}

/// Counts of request records, including duplicate spellings. No names of
/// independent roots or copies of the topology survive in the report.
#[derive(Debug, Default, Clone, Copy)]
pub struct RootContext {
    pub status: RootContextStatus,
    pub relevant: usize,
    pub separate: usize,
    pub absent: usize,
    pub attachments: usize,
    pub projected_entries: usize,
    /// Part of filesystem time, excluding native calls.
    pub construction_time: Duration,
    /// Finalization and attachment verification, part of policy time.
    pub projection_time: Duration,
}

/// Component-relative observation of a resolved root spelling. Parents
/// start at / and end at the containing directory, in order.
#[derive(Debug, Clone)]
pub struct RootBinding {
    pub parents: Vec<AllocId>,
    pub entry: Meta,
}

impl RootBinding {
    fn strong_parents(&self, path: &Path) -> bool {
        self.parents.len() == path.ancestors().skip(1).count()
            && self.parents.iter().all(|p| !p.weak())
    }

    fn parent_ids(&self) -> impl Iterator<Item = FileId> + '_ {
        self.parents.iter().map(|p| FileId {
            dev: p.dev,
            ino: p.ino,
        })
    }
}

pub(super) struct Topology {
    incoming: BTreeMap<NodeId, Vec<Attachment>>,
}

impl Topology {
    pub(super) fn new(scan: &ScanResult, stop: &dyn Fn() -> bool) -> Option<Self> {
        let mut incoming = BTreeMap::<_, Vec<_>>::new();
        if stop() {
            return None;
        }
        if scan.trees().len() > 1 {
            for a in
                locate::attachments_with(scan, &|| if stop() { Err(()) } else { Ok(()) }).ok()?
            {
                if a.anchor != Anchor::Detached || a.representation.is_some() {
                    incoming.entry(a.tree).or_default().push(a);
                }
            }
        }
        Some(Self { incoming })
    }
}

struct Probe {
    path: PathBuf,
    /// None means we must prove separation, even if the root has changed.
    expected: Option<(AllocId, Kind, Option<AllocId>)>,
    records: Vec<usize>,
    matched: bool,
    absent: bool,
    verified_parents: Option<Vec<AllocId>>,
    // An observed new spelling may supply protection, never affirmative evidence.
    rebound: Option<(NodeId, AllocId)>,
}

impl Probe {
    fn new(path: PathBuf, expected: Option<(AllocId, Kind, Option<AllocId>)>) -> Self {
        Self {
            path,
            expected,
            records: Vec::new(),
            matched: true,
            absent: false,
            verified_parents: None,
            rebound: None,
        }
    }
}

#[derive(Default)]
pub(super) struct Scope {
    pub lineage: BTreeSet<NodeId>,
    pub trees: BTreeSet<NodeId>,
    pub mapped: BTreeMap<NodeId, NodeId>,
    needed: BTreeSet<NodeId>,
    records: Vec<(usize, RootRecord)>,
    probes: Vec<Probe>,
    edges: Vec<Attachment>,
    // Traversal identity detects potential competition even on inode reuse.
    selected: BTreeMap<FileId, NodeId>,
    ancestors: BTreeMap<FileId, NodeId>,
    aliases: BTreeSet<PathBuf>,
    changed: BTreeSet<NodeId>,
}

fn contains(scan: &ScanResult, root: NodeId, id: NodeId) -> bool {
    root == id || locate::is_below(scan, id, root)
}

fn bound(scan: &ScanResult, a: NodeId, b: NodeId) -> bool {
    let (x, y) = (scan.node(a), scan.node(b));
    x.kind() == y.kind()
        && x.object_id()
            .is_some_and(|k| !k.weak() && Some(k) == y.object_id())
}

impl Scope {
    pub(super) fn new(
        scan: &ScanResult,
        topology: &Topology,
        root: NodeId,
        selected: BTreeMap<FileId, NodeId>,
        unit: &mut Unit,
        evidence: &mut Evidence,
        stop: &dyn Fn() -> bool,
    ) -> Option<Self> {
        let mut scope = Self {
            selected,
            ..Self::default()
        };
        scope.collect_ancestors(scan, topology, root, evidence, stop)?;
        let mut gap = |why, id| evidence.record(Origin::RootContext, why, &scan.node(id).path());
        unit.root_context.attachments = scope.edges.len();
        scope.ancestors = scope
            .lineage
            .iter()
            .map(|&n| (scan.node(n).file_id(), n))
            .collect();
        let mut watched = BTreeSet::from([unit.path.clone()]);
        for &id in &scope.needed {
            if stop() {
                return None;
            }
            watched.insert(scan.node(id).path());
        }
        let points = scan.entry_points();
        for e in points.iter() {
            if stop() {
                return None;
            }
            let path = PathBuf::from(std::ffi::OsStr::from_bytes(e.path));
            if scope.lineage.contains(&e.node) || contains(scan, root, e.node) {
                watched.insert(path.clone());
                let original = scan.node(e.node).path();
                if original == path {
                    continue;
                }
                // Project the suffix only when it descends from this exact
                // scanner-established entry point in the owning tree.
                if contains(scan, e.node, root) {
                    if let Ok(rest) = unit.path.strip_prefix(original) {
                        let alternate = path.join(rest);
                        watched.insert(alternate.clone());
                        scope.aliases.insert(alternate);
                    }
                } else if contains(scan, root, e.node) {
                    scope.aliases.insert(path);
                }
            }
        }
        let mut probes = BTreeMap::<PathBuf, Probe>::new();
        let mut represented = BTreeSet::new();
        for (i, r) in scan.roots().iter().enumerate() {
            if stop() {
                return None;
            }
            let Some(path) = r.path.as_ref().filter(|p| p.is_absolute()) else {
                gap(Reason::RootUnresolved, root);
                continue;
            };
            let mut expected = None;
            let mut unresolved = false;
            if let Some(n) = r.node.filter(|&id| {
                scope.needed.contains(&id)
                    || contains(scan, root, id)
                    || scan
                        .node(id)
                        .parent()
                        .is_some_and(|p| scope.lineage.contains(&p))
            }) {
                scope.needed.insert(n);
                represented.insert(n);
                scope.records.push((i, r.clone()));
                unit.root_context.relevant += 1;
                let node = scan.node(n);
                if !matches!(
                    r.status,
                    RootStatus::Scanned | RootStatus::Covered | RootStatus::Duplicate
                ) || points.find(path.as_os_str().as_encoded_bytes()) != Some(n)
                {
                    gap(Reason::CompetingObservation, n);
                }
                // Exact duplicates and covered entries use the same
                // bracketed listing and strong binding, never a second tree.
                if path.as_os_str() == node.path().as_os_str() {
                    continue;
                }
                let Some(key) = node.object_id().filter(|k| !k.weak()) else {
                    gap(Reason::RootUnresolved, n);
                    continue;
                };
                let parent = if node.is_dir() {
                    None
                } else {
                    if path.file_name() != Some(node.name()) {
                        gap(Reason::RootUnresolved, n);
                        None
                    } else {
                        node.parent().and_then(|p| scan.node(p).object_id())
                    }
                };
                expected = Some((key, node.kind(), parent));
            } else {
                // Any spelling which could claim an entry on a dependency
                // path, or introduce a logical descendant, stays restrictive.
                let overlap = watched.iter().any(|p| p.starts_with(path))
                    || path.starts_with(&unit.path)
                    || scope.aliases.iter().any(|p| path.starts_with(p));
                let collision = r.node.is_some_and(|id| {
                    let n = scan.node(id);
                    n.is_dir()
                        && (scope.selected.contains_key(&n.file_id())
                            || scope.ancestors.contains_key(&n.file_id()))
                });
                if overlap || collision {
                    unresolved = true;
                    unit.root_context.relevant += 1;
                    gap(
                        if collision {
                            Reason::CompetingObservation
                        } else {
                            Reason::RootUnresolved
                        },
                        root,
                    );
                }
            }
            let probe = probes
                .entry(path.clone())
                .or_insert_with(|| Probe::new(path.clone(), expected));
            if probe.expected != expected {
                gap(Reason::CompetingObservation, root);
            }
            probe.matched &= !unresolved;
            probe.records.push(i);
        }
        for tree in &scope.trees {
            if !represented.contains(tree) {
                gap(Reason::RootUnresolved, *tree);
            }
        }
        // Compare separate endpoints against the walk to each reviewed
        // tree. Current parents can disprove separation, never fill gaps.
        if probes.values().any(|p| p.expected.is_none()) {
            for &tree in &scope.trees {
                let node = scan.node(tree);
                if node.path().parent().is_some()
                    && let Some(key) = node.object_id()
                {
                    let path = node.path();
                    probes
                        .entry(path.clone())
                        .or_insert_with(|| Probe::new(path, Some((key, Kind::Dir, None))));
                }
            }
        }
        scope.probes = probes.into_values().collect();
        // Collect parents of every verified alternate spelling before
        // ruling out a separate root that could actually enclose one.
        scope.probes.sort_unstable_by_key(|p| p.expected.is_none());
        Some(scope)
    }

    fn collect_ancestors(
        &mut self,
        scan: &ScanResult,
        topology: &Topology,
        root: NodeId,
        evidence: &mut Evidence,
        stop: &dyn Fn() -> bool,
    ) -> Option<()> {
        let mut gap = |why, id| evidence.record(Origin::RootContext, why, &scan.node(id).path());
        self.needed.insert(root);
        let mut pending = vec![scan.node(root).parent()?];
        while let Some(start) = pending.pop() {
            let mut next = Some(start);
            while let Some(id) = next {
                if stop() {
                    return None;
                }
                let node = scan.node(id);
                self.needed.insert(id);
                if !node.is_dir() || node.state() != State::Scanned || !node.has_meta() {
                    gap(Reason::AttachmentIncomplete, id);
                    // Retain the deepest recorded placeholder. Never open
                    // omitted components to fill a hole in the original scan.
                    if node.state().skipped() || node.child_count() == 0 {
                        next = node.parent();
                        continue;
                    }
                }
                if !self.lineage.insert(id) {
                    break;
                }
                next = node.parent();
                if next.is_some() || !self.trees.insert(id) {
                    continue;
                }
                let incoming = topology.incoming.get(&id).map_or(&[][..], Vec::as_slice);
                if incoming.len() > 1 {
                    gap(Reason::UnsupportedTopology, id);
                }
                for &a in incoming {
                    if stop() {
                        return None;
                    }
                    self.edges.push(a);
                    if let Some(rep) = a.representation {
                        self.needed.insert(rep);
                        pending.extend(scan.node(rep).parent());
                        if !scan.node(rep).state().skipped() {
                            gap(Reason::CompetingObservation, rep);
                        }
                    }
                    match a.anchor {
                        Anchor::At(parent) => {
                            pending.push(parent);
                            if !a.representation.is_some_and(|rep| {
                                scan.node(rep).parent() == Some(parent)
                                    && scan.node(rep).state() == State::Excluded
                                    && !scan.node(rep).is_fs_boundary()
                                    && !node.is_fs_boundary()
                                    && bound(scan, id, rep)
                            }) {
                                gap(Reason::AttachmentIncomplete, id);
                            }
                        }
                        Anchor::Below(n) => {
                            gap(Reason::AttachmentIncomplete, n);
                            pending.push(n);
                        }
                        Anchor::Detached => gap(Reason::UnsupportedTopology, id),
                    }
                }
            }
        }
        // The planner rejects independent observations in the unit. Check
        // both ends of every attachment, including those made only by aliases.
        for a in topology.incoming.values().flatten() {
            if stop() {
                return None;
            }
            let below = |n| contains(scan, root, n);
            if a.representation.is_some_and(below)
                || matches!(a.anchor,Anchor::At(n)|Anchor::Below(n) if below(n))
            {
                gap(Reason::CompetingObservation, a.tree);
            }
        }
        Some(())
    }

    pub(super) fn binding_error(
        &mut self,
        id: NodeId,
        reason: &Reason,
        path: &Path,
        evidence: &mut Evidence,
    ) {
        if !self.needed.contains(&id) {
            return;
        }
        if matches!(
            reason,
            Reason::Replaced | Reason::KindChanged | Reason::Missing
        ) {
            self.changed.insert(id);
            evidence.record(Origin::RootContext, Reason::RootChanged, path);
        }
        if self.edges.iter().any(|a| a.representation == Some(id)) {
            evidence.record(Origin::RootContext, Reason::AttachmentIncomplete, path);
        }
    }

    pub(super) fn map(&mut self, old: NodeId, new: NodeId, dir: bool) {
        if self.needed.contains(&old) || dir {
            self.mapped.insert(old, new);
        }
    }

    pub(super) fn observe(
        &mut self,
        fs: &dyn FileObserver,
        unit: &mut Unit,
        evidence: &mut Evidence,
        mounts: Option<&Mounts>,
        final_pass: bool,
        stop: &dyn Fn() -> bool,
    ) {
        if !final_pass {
            for path in &self.aliases {
                evidence.alias(path.clone(), mounts);
            }
        }
        let mut outside = BTreeSet::new();
        for probe in &mut self.probes {
            if stop() {
                return;
            }
            let path = &probe.path;
            let result = fs.root_binding(path, stop);
            if let Ok(binding) = &result {
                let id = binding.entry.id();
                if binding.entry.kind == Kind::Dir
                    && let Some(&old) = self.selected.get(&id).or_else(|| self.ancestors.get(&id))
                {
                    let key = object(&binding.entry);
                    if !key.weak() && probe.expected.is_none_or(|e| e.0 != key) {
                        probe.rebound = Some((old, key));
                        if probe.expected.is_some() {
                            evidence.record(
                                Origin::RootContext,
                                Reason::CompetingObservation,
                                path,
                            );
                        }
                    }
                    if binding.entry.mount_point {
                        if self.selected.contains_key(&id) {
                            evidence.record(Origin::DirectoryStatus, Reason::Boundary, path);
                        } else if self.edges.iter().any(|a| a.tree == old) {
                            evidence.record(
                                Origin::RootContext,
                                Reason::AttachmentIncomplete,
                                path,
                            );
                        }
                    }
                }
            }
            let mut fail = |reason| {
                probe.matched = false;
                evidence.record(Origin::RootContext, reason, path);
            };
            match (result, probe.expected) {
                (Ok(binding), Some((old, kind, parent))) => {
                    let current = object(&binding.entry);
                    if kind != binding.entry.kind
                        || current.dev != old.dev
                        || current.ino != old.ino
                        || (!current.weak() && old != current)
                        || parent.is_some_and(|k| {
                            binding.parents.last().is_some_and(|p| !p.weak() && *p != k)
                        })
                    {
                        fail(Reason::RootChanged);
                    } else if current.weak()
                        || !binding.strong_parents(path)
                        || (kind != Kind::Dir && (parent.is_none() || binding.parents.is_empty()))
                    {
                        fail(Reason::RootUnresolved);
                    } else if probe
                        .verified_parents
                        .as_ref()
                        .is_some_and(|ids| *ids != binding.parents)
                    {
                        fail(Reason::RootChanged);
                    } else {
                        outside.extend(binding.parent_ids());
                        probe.verified_parents = Some(binding.parents);
                    }
                }
                (Ok(binding), None) => {
                    probe.absent = false;
                    let inside = binding
                        .parent_ids()
                        .any(|id| self.selected.contains_key(&id));
                    if inside
                        || probe.rebound.is_some()
                        || (binding.entry.kind == Kind::Dir
                            && outside.contains(&binding.entry.id()))
                    {
                        fail(Reason::CompetingObservation);
                    } else if binding.entry.btime == 0 || !binding.strong_parents(path) {
                        fail(Reason::RootUnresolved);
                    }
                }
                (Err(Reason::Missing), None) => probe.absent = true,
                (Err(Reason::Missing | Reason::Replaced | Reason::KindChanged), Some(_)) => {
                    fail(Reason::RootChanged)
                }
                (Err(_), _) => fail(Reason::RootUnresolved),
            }
            if final_pass && probe.expected.is_none() && probe.matched {
                if probe.absent {
                    unit.root_context.absent += probe.records.len();
                } else {
                    unit.root_context.separate += probe.records.len();
                }
            }
        }
    }

    pub(super) fn records(
        &mut self,
        scan: &ScanResult,
        evidence: &mut Evidence,
        path: &Path,
        stop: &dyn Fn() -> bool,
    ) -> Option<Vec<RootRecord>> {
        let mut invalid = BTreeSet::new();
        let mut out = Vec::new();
        for p in &self.probes {
            if stop() {
                return None;
            }
            // One confirmed sample can still expose protection after drift.
            // The failure in the other sample independently bars a match.
            if p.expected.is_some() && p.verified_parents.is_none() {
                invalid.extend(p.records.iter().copied());
            }
            if let Some((old, key)) = p.rebound
                && scan.node(old).object_id() == Some(key)
                && let Some(&id) = self.mapped.get(&old)
            {
                let Some(mut record) = p
                    .records
                    .first()
                    .and_then(|&i| scan.roots().get(i))
                    .cloned()
                else {
                    continue;
                };
                record.status = if self.trees.contains(&old) {
                    RootStatus::Duplicate
                } else {
                    RootStatus::Covered
                };
                record.node = Some(id);
                record.issue = None;
                out.push(record);
            }
        }
        for (i, mut record) in self.records.drain(..) {
            if stop() {
                return None;
            }
            let node = record.node.and_then(|id| self.mapped.get(&id).copied());
            if node.is_none() || invalid.contains(&i) {
                if record.node.is_none_or(|n| !self.changed.contains(&n)) && !invalid.contains(&i) {
                    evidence.record(
                        Origin::RootContext,
                        Reason::RootUnresolved,
                        record.path.as_deref().unwrap_or(path),
                    );
                }
                record.status = RootStatus::NotScanned;
                record.node = None;
            } else {
                record.node = node;
            }
            record.issue = None;
            out.push(record);
        }
        Some(out)
    }

    pub(super) fn corresponds(&self, live: &ScanResult, stop: &dyn Fn() -> bool) -> bool {
        if self.edges.is_empty() && live.trees().len() <= 1 {
            return self.trees.len() == 1;
        }
        if !self.needed.iter().all(|n| self.mapped.contains_key(n))
            || self.trees.len() != live.trees().len()
        {
            return false;
        }
        let Ok(edges) = locate::attachments_with(live, &|| if stop() { Err(()) } else { Ok(()) })
        else {
            return false;
        };
        let mut actual = edges
            .iter()
            .filter(|a| a.anchor != Anchor::Detached || a.representation.is_some());
        if actual.clone().count() != self.edges.len() {
            return false;
        }
        let remap = |old: &Attachment| -> Option<Attachment> {
            let get = |id| self.mapped.get(&id).copied();
            Some(Attachment {
                tree: get(old.tree)?,
                alias: old.alias,
                anchor: match old.anchor {
                    Anchor::Detached => Anchor::Detached,
                    Anchor::At(n) => Anchor::At(get(n)?),
                    Anchor::Below(n) => Anchor::Below(get(n)?),
                },
                representation: Some(get(old.representation?)?),
            })
        };
        actual.all(|a| {
            !stop()
                && self.edges.iter().any(|old| remap(old) == Some(*a))
                && a.representation.is_some_and(|n| {
                    live.node(n).state() == State::Excluded
                        && !live.node(n).is_fs_boundary()
                        && !live.node(a.tree).is_fs_boundary()
                        && bound(live, n, a.tree)
                })
        })
    }
}

// Eligible Cargo observations have a resolved whole artifact and no
// nested, competing, boundary, companion or enclosing-unit reasons.
pub(super) fn equivalent(
    old: &Observation,
    effective: &Effective,
    current: &Assessment,
    mapped: &BTreeMap<NodeId, NodeId>,
) -> bool {
    let via = |a, b| match (a, b) {
        (Via::Direct, Via::Direct) => true,
        (
            Via::Inherited {
                from: x,
                distance: d,
            },
            Via::Inherited {
                from: y,
                distance: e,
            },
        ) => d == e && mapped.get(&x) == Some(&y),
        _ => false,
    };
    let mut rules = effective.primary.iter().chain(&effective.also);
    let mut applied = current.applied.iter();
    let mut reasons = current
        .reasons
        .iter()
        .filter(|r| **r != PolicyReason::SharedAllocations);
    mapped.get(&old.assessment.node) == Some(&current.node)
        && UnitAssessment::from(&old.assessment) == UnitAssessment::from(current)
        && old.evidence.iter().all(|a| {
            rules.next().is_some_and(|b| {
                a.rule == b.rule
                    && a.provenance == b.provenance
                    && a.confidence == b.confidence
                    && via(a.via, b.via)
            })
        })
        && rules.next().is_none()
        && old.assessment.applied.iter().all(|a| {
            applied.next().is_some_and(|b| {
                a.rule == b.rule
                    && a.policy == b.policy
                    && a.capability == b.capability
                    && a.contribution == b.contribution
                    && match (a.role, b.role) {
                        (Role::Direct, Role::Direct) => true,
                        (Role::Inherited { from: x }, Role::Inherited { from: y }) => {
                            mapped.get(&x) == Some(&y)
                        }
                        _ => false,
                    }
            })
        })
        && applied.next().is_none()
        && old
            .assessment
            .reasons
            .iter()
            .filter(|r| **r != PolicyReason::SharedAllocations)
            .all(|a| {
                reasons.next().is_some_and(|b| match (*a, *b) {
                    (
                        PolicyReason::Inherited { rule: r, from: x },
                        PolicyReason::Inherited { rule: s, from: y },
                    ) => r == s && mapped.get(&x) == Some(&y),
                    _ => a == b,
                })
            })
        && reasons.next().is_none()
}
