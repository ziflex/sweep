use super::{Reason, Source, Unit};
use crate::classify::classify;
use crate::plan::{Plan, QualificationState as Q, Requirement, UnitAssessment};
use crate::platform::{Kind, Meta};
use crate::policy::Precondition as P;
use crate::storage::{
    AllocId, ChildSpec, Node, NodeId, RootRecord, RootStatus, ScanBuilder, State,
};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Weak;
use std::time::{Duration, Instant, SystemTime};

/// Kernel mount locations with filesystem ids, using the kernel's path bytes.
pub type Mounts = BTreeMap<PathBuf, [i32; 2]>;
#[derive(Debug, Clone)]
pub struct Directory {
    pub meta: Meta,
    pub children: BTreeMap<Vec<u8>, Meta>,
    pub boundary: Option<bool>,
}
/// Each call walks from the resolved root, verifies the supplied observed
/// anchors, and releases all descriptors before returning. A listing must
/// bracket enumeration with directory/change and path binding checks.
pub trait FileObserver: Send + Sync {
    fn mounts(&self) -> Result<Mounts, i32>;
    /// Original registered locations can only support affirmative policy replay when independently reproduced.
    fn live_locations(
        &self,
        _expected: &crate::classify::Locations,
        _stop: &dyn Fn() -> bool,
    ) -> Option<crate::classify::Locations> {
        None
    }
    fn directory(
        &self,
        path: &Path,
        anchors: &[(PathBuf, AllocId)],
        list: Option<usize>,
        unit: bool,
        stop: &dyn Fn() -> bool,
    ) -> Result<Directory, Reason>;
}
#[cfg(test)]
pub(crate) fn object(m: &Meta) -> AllocId {
    AllocId {
        dev: m.dev,
        ino: m.ino,
        btime: m.btime,
    }
}
type Failure = (Reason, PathBuf);
fn compare(n: Node<'_>, m: &Meta) -> Result<(), Reason> {
    if n.kind() != m.kind {
        return Err(Reason::KindChanged);
    }
    let old = n.object_id().ok_or(Reason::WeakIdentity)?;
    if old.dev != m.dev || old.ino != m.ino {
        return Err(Reason::Replaced);
    }
    if old.weak() || m.btime == 0 {
        return Err(Reason::WeakIdentity);
    }
    if old.btime != m.btime {
        return Err(Reason::Replaced);
    }
    if n.ctime_ns() == 0
        || n.mtime_ns() == 0
        || n.mode() == 0
        || m.mode == 0
        || m.ctime == 0
        || m.mtime == 0
    {
        return Err(Reason::MetadataUnavailable);
    }
    if !n.is_dir() && (n.nlink() == 0 || m.nlink == 0) {
        return Err(Reason::WeakIdentity);
    }
    if !n.is_dir() && n.nlink() != m.nlink {
        return Err(Reason::LinksChanged);
    }
    if n.mode() != m.mode
        || n.mtime_ns() != m.mtime
        || n.ctime_ns() != m.ctime
        || n.logical() != m.size
        || n.allocated() != m.allocated
    {
        return Err(Reason::MetadataChanged);
    }
    // Access time can be changed by this inspection itself. A mismatch is
    // descriptive only. An absent optional bulk timestamp cannot prove stability.
    Ok(())
}
fn changed(r: &Reason) -> bool {
    matches!(
        r,
        Reason::Added
            | Reason::Missing
            | Reason::KindChanged
            | Reason::Replaced
            | Reason::DirectoryChanged
            | Reason::LinksChanged
            | Reason::MetadataChanged
            | Reason::ProtectedDescendant
            | Reason::PolicyChanged
            | Reason::Boundary
    )
}
fn remember_failure(existing: &mut Option<Failure>, reason: Reason, path: PathBuf) {
    // A later coverage gap cannot erase a known contradiction.
    if existing.as_ref().is_none_or(|(earlier, _)| {
        !changed(earlier) || changed(&reason) && *earlier == Reason::MetadataChanged
    }) {
        *existing = Some((reason, path))
    }
}
// A contradiction of one requirement may only prevent observing another.
// Keep the unit-level drift even when its cause cannot disprove a particular check.
fn contradicts(requirement: Requirement, reason: &Reason) -> bool {
    match requirement {
        Requirement::Policy(P::IdentityRevalidated) => matches!(
            reason,
            Reason::Missing | Reason::Replaced | Reason::KindChanged
        ),
        Requirement::Policy(P::ObservationComplete) => matches!(
            reason,
            Reason::Added
                | Reason::Missing
                | Reason::Replaced
                | Reason::KindChanged
                | Reason::LinksChanged
                | Reason::MetadataChanged
                | Reason::DirectoryChanged
        ),
        Requirement::Policy(P::NoProtectedDescendants) => *reason == Reason::ProtectedDescendant,
        Requirement::Policy(P::ClassificationConfirmed) => *reason == Reason::PolicyChanged,
        Requirement::FilesystemBoundaryAbsent => *reason == Reason::Boundary,
        _ => false,
    }
}
fn set(
    unit: &mut Unit,
    source: Source,
    result: Result<(), Failure>,
    start: SystemTime,
    duration: Duration,
) {
    for c in unit.checks.iter_mut().filter(|c| c.source == source) {
        c.start = start;
        c.duration = duration;
        match &result {
            Ok(()) => {
                c.state = Q::Satisfied;
                c.reason = Reason::Matched
            }
            Err((r, path)) => {
                c.state = if contradicts(c.requirement, r) {
                    Q::Unsatisfied
                } else {
                    Q::Indeterminate
                };
                c.reason = r.clone();
                c.path = Some(path.clone());
                unit.needs_new_plan |= changed(r);
            }
        }
    }
}

pub(super) fn inspect(
    weak: &Weak<Plan<'static>>,
    unit: &mut Unit,
    fs: &dyn FileObserver,
    mounts: Option<&Mounts>,
    stop: &dyn Fn() -> bool,
    start: SystemTime,
) -> Duration {
    let time = Instant::now();
    let mut policy_time = Duration::ZERO;
    let mut boundary = if mounts.is_some() {
        Ok(())
    } else {
        Err((Reason::MountCoverage, unit.path.clone()))
    };
    let mut context = Err((Reason::UnobservedContext, unit.path.clone()));
    let mut membership: Option<Failure> = None;
    let result = (|| -> Result<(), Failure> {
        let expired = || (Reason::Superseded, unit.path.clone());
        let plan = weak.upgrade().ok_or_else(expired)?;
        let scan = plan.scan();
        let c = plan.candidate(&unit.id).map_err(|_| expired())?;
        let obs = c.single_observation().ok_or_else(expired)?;
        let root = obs.assessment.node;
        let project = scan
            .node(root)
            .parent()
            .ok_or((Reason::UnobservedContext, unit.path.clone()))?;
        let tree = crate::storage::locate::tree_of(scan, project);
        let tree_path = scan.node(tree).path();
        let mut lineage = std::collections::BTreeSet::new();
        let locs = plan.locations.clone();
        let mut ancestor = Some(project);
        while let Some(n) = ancestor {
            lineage.insert(n);
            ancestor = scan.node(n).parent();
        }
        // Attachments and ancestor classification may depend on context not in this projection.
        let single_scope = scan.roots().len() == 1;
        let expected_assessment = c.assessment();
        let expected_rules: Vec<_> = obs
            .evidence
            .iter()
            .map(|e| {
                (
                    e.rule,
                    e.confidence,
                    e.provenance,
                    matches!(e.via, crate::classify::Via::Direct),
                )
            })
            .collect();
        drop(plan);
        let fresh = fs.live_locations(&locs, stop);
        let complete_context = single_scope && fresh.as_ref() == Some(locs.as_ref());
        let registry_changed = fresh.as_ref().is_some_and(|l| l != locs.as_ref());
        let replay_locations = fresh.as_ref().unwrap_or(&locs);
        // Recreate every observed ancestor binding for each walk. A moved
        // directory must never validate its path through a replacement parent.
        let bindings_for = |id| {
            let plan = weak.upgrade().ok_or_else(expired)?;
            let mut bindings = Vec::new();
            let mut ancestor = Some(id);
            while let Some(n) = ancestor {
                let node = plan.scan().node(n);
                let path = node.path();
                let key = node
                    .object_id()
                    .ok_or_else(|| (Reason::WeakIdentity, path.clone()))?;
                bindings.push((path, key));
                ancestor = node.parent();
            }
            bindings.reverse();
            Ok::<_, Failure>(bindings)
        };
        let mut live = ScanBuilder::new();
        let mut stack = vec![(tree, tree_path.clone(), None)];
        let mut touched = Vec::new();
        let mut special = false;
        while let Some((old, path, slot)) = stack.pop() {
            if stop() {
                return Err((Reason::Cancelled, path));
            }
            let inside = !lineage.contains(&old);
            let bindings = bindings_for(old)?;
            if inside && mounts.is_some_and(|m| m.contains_key(&path)) {
                boundary = Err((Reason::Boundary, path.clone()));
                return Err((Reason::Boundary, path));
            }
            let limit = weak
                .upgrade()
                .ok_or_else(expired)?
                .scan()
                .node(old)
                .child_count()
                .saturating_add(1);
            let dir = fs
                .directory(&path, &bindings, Some(limit), inside, stop)
                .map_err(|r| (r, path.clone()))?;
            if inside {
                match dir.boundary {
                    Some(true) => {
                        boundary = Err((Reason::Boundary, path.clone()));
                        return Err((Reason::Boundary, path));
                    }
                    None => boundary = Err((Reason::MountCoverage, path.clone())),
                    _ => {}
                }
            }
            let plan = weak.upgrade().ok_or_else(expired)?;
            let scan = plan.scan();
            let node = scan.node(old);
            if let Err(r) = compare(node, &dir.meta) {
                if r != Reason::MetadataChanged {
                    return Err((r, path));
                }
                membership.get_or_insert((r, path.clone()));
            }
            touched.push((path.clone(), old, dir.meta.mtime, dir.meta.ctime, inside));
            let live_id = match slot {
                Some(id) => id,
                None => live
                    .add_tree(path.as_os_str().as_bytes(), &dir.meta, State::Scanned)
                    .map_err(|_| (Reason::InspectionFailed, path.clone()))?,
            };
            live.set_state(live_id, State::Scanned);
            let first = live
                .add_children(
                    live_id,
                    dir.children.iter().map(|(name, m)| ChildSpec {
                        name,
                        meta: Some(m),
                        kind: m.kind,
                        state: if m.kind == Kind::Dir {
                            State::NotScanned
                        } else {
                            State::Scanned
                        },
                    }),
                )
                .map_err(|_| (Reason::InspectionFailed, path.clone()))?;
            for (i, (name, m)) in dir.children.iter().enumerate() {
                if stop() {
                    return Err((Reason::Cancelled, path));
                }
                let child_path = path.join(OsStr::from_bytes(name));
                let Some(child) = node.child(name) else {
                    remember_failure(&mut membership, Reason::Added, child_path);
                    continue;
                };
                let selected = inside || child == root;
                if selected && (m.mount_point || m.dev != dir.meta.dev) {
                    boundary = Err((Reason::Boundary, child_path.clone()));
                    return Err((Reason::Boundary, child_path));
                }
                if selected && scan.node(child).atime_ns() != m.atime {
                    unit.access_time_differences += 1;
                }
                // Project-level markers and corroborating metadata are part of the review context.
                if let Err(reason) = compare(scan.node(child), m) {
                    let can_descend = reason == Reason::MetadataChanged;
                    remember_failure(&mut membership, reason, child_path.clone());
                    if !can_descend {
                        continue;
                    }
                }
                if lineage.contains(&child) {
                    stack.push((
                        child,
                        child_path,
                        Some(NodeId::from_index(first.index() + i)),
                    ));
                    continue;
                }
                if selected {
                    unit.entries += 1;
                    if m.kind == Kind::Dir {
                        stack.push((
                            child,
                            child_path,
                            Some(NodeId::from_index(first.index() + i)),
                        ))
                    } else if m.kind != Kind::File {
                        special = true
                    }
                }
            }
            if let Some(n) = node
                .children()
                .find(|&n| !dir.children.contains_key(scan.node(n).name_bytes()))
            {
                remember_failure(&mut membership, Reason::Missing, scan.node(n).path());
            }
        }
        for (path, old, mtime, ctime, inside) in touched {
            if stop() {
                return Err((Reason::Cancelled, path));
            }
            let bindings = bindings_for(old)?;
            let d = fs
                .directory(&path, &bindings, None, inside, stop)
                .map_err(|r| (r, path.clone()))?;
            if d.meta.mtime != mtime || d.meta.ctime != ctime {
                return Err((Reason::DirectoryChanged, path));
            }
            if inside
                && d.boundary != Some(false)
                && !matches!(&boundary, Err((Reason::Boundary, _)))
            {
                boundary = Err((
                    if d.boundary == Some(true) {
                        Reason::Boundary
                    } else {
                        Reason::MountCoverage
                    },
                    path,
                ));
            }
        }
        let t = Instant::now();
        let roots = vec![RootRecord {
            requested: tree_path.clone(),
            path: Some(tree_path),
            status: RootStatus::Scanned,
            node: Some(NodeId::from_index(0)),
            issue: None,
        }];
        let scoped = live.finish(roots, Default::default());
        let labels = classify(&scoped, replay_locations, 0, stop)
            .ok_or_else(|| (Reason::Cancelled, unit.path.clone()))?;
        let live_root = crate::storage::locate::find(&scoped, unit.path.as_os_str().as_bytes())
            .ok_or((Reason::Missing, unit.path.clone()))?;
        let registry = crate::policy::Registry::builtin()
            .map_err(|_| (Reason::InspectionFailed, unit.path.clone()))?;
        let tools = crate::policy::ToolContext::default();
        let assessor = crate::policy::Assessor::new(&scoped, &labels, &registry, &tools, stop)
            .map_err(|_| (Reason::InspectionFailed, unit.path.clone()))?;
        let assessment = assessor.assess(live_root);
        let observed = labels
            .effective(&scoped, live_root)
            .map_err(|_| (Reason::InspectionFailed, unit.path.clone()))?;
        let same_rules = observed
            .primary
            .into_iter()
            .chain(observed.also)
            .map(|e| {
                (
                    e.rule,
                    e.confidence,
                    e.provenance,
                    matches!(e.via, crate::classify::Via::Direct),
                )
            })
            .eq(expected_rules);
        let equivalent = same_rules && UnitAssessment::from(&assessment) == expected_assessment;
        if assessment.disposition == crate::policy::Disposition::Protected {
            context = Err((Reason::ProtectedDescendant, unit.path.clone()))
        } else if registry_changed || (!equivalent && complete_context) {
            context = Err((Reason::PolicyChanged, unit.path.clone()))
        } else if equivalent && complete_context && !special && membership.is_none() {
            context = Ok(())
        } else if special {
            context = Err((Reason::SpecialEntry, unit.path.clone()))
        }
        policy_time = t.elapsed();
        Ok(())
    })();
    if let Some((_, path)) = &membership
        && boundary.is_ok()
    {
        boundary = Err((Reason::MountCoverage, path.clone()))
    }
    if let Err((r, path)) = &result {
        if r == &Reason::Boundary {
            boundary = Err((r.clone(), path.clone()))
        } else if boundary.is_ok() {
            boundary = Err((Reason::MountCoverage, path.clone()))
        }
        if changed(r) && context.is_ok() {
            context = Err((Reason::UnobservedContext, path.clone()))
        }
    }
    if let Err((r, p)) = result {
        remember_failure(&mut membership, r, p)
    }
    let namespace = membership.map_or(Ok(()), Err);
    set(unit, Source::Namespace, namespace, start, time.elapsed());
    set(unit, Source::PolicyContext, context, start, time.elapsed());
    set(unit, Source::MountStatus, boundary, start, time.elapsed());
    for c in &mut unit.checks {
        if c.source == Source::Namespace
            && !matches!(
                c.requirement,
                Requirement::Policy(P::ObservationComplete | P::IdentityRevalidated)
            )
        {
            c.state = Q::Indeterminate;
            c.reason = Reason::UnimplementedRequirement;
        }
    }
    policy_time
}
