use super::{Origin, Reason, Source, Unit, evidence::Evidence};
use crate::classify::classify;
use crate::plan::{Plan, UnitAssessment};
use crate::platform::{Kind, Meta};
use crate::policy::Disposition;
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
    /// A failed or truncated enumeration still carries positive observations.
    pub partial: Option<(Reason, PathBuf)>,
}
/// Each call walks from the resolved root, verifies the supplied observed
/// anchors, and releases all descriptors before returning. A listing must
/// bracket enumeration with directory/change and path binding checks.
pub trait FileObserver: Send + Sync {
    fn mounts(&self) -> Result<Mounts, i32>;
    /// Original registered locations can only support affirmative policy replay when independently reproduced.
    fn live_registry(&self, _stop: &dyn Fn() -> bool) -> Option<crate::classify::RegistryContext> {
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
// Only a strong correspondence permits a directory walk. Missing change
// fields limit coverage independently of any differences in the other fields.
fn compare(n: Node<'_>, m: &Meta, path: &Path, observed: &mut Evidence) -> bool {
    let mut record = |r| observed.record(Origin::Listing, r, path);
    if n.kind() != m.kind {
        record(Reason::KindChanged);
        return false;
    }
    let Some(old) = n.object_id() else {
        record(Reason::WeakIdentity);
        return false;
    };
    if old.dev != m.dev || old.ino != m.ino || (!old.weak() && m.btime != 0 && old.btime != m.btime)
    {
        record(Reason::Replaced);
        return false;
    }
    if old.weak() || m.btime == 0 {
        record(Reason::WeakIdentity);
        return false;
    }
    if !n.is_dir() {
        if n.nlink() == 0 || m.nlink == 0 {
            record(Reason::WeakIdentity);
        } else if n.nlink() != m.nlink {
            record(Reason::LinksChanged);
        }
    }
    // Access time can change due to this inspection itself.
    let mut changed = n.logical() != m.size || n.allocated() != m.allocated;
    let mut unavailable = false;
    for (old, new) in [
        (n.ctime_ns(), m.ctime),
        (n.mtime_ns(), m.mtime),
        (i64::from(n.mode()), i64::from(m.mode)),
    ] {
        if old == 0 || new == 0 {
            unavailable = true;
        } else {
            changed |= old != new;
        }
    }
    if unavailable {
        record(Reason::MetadataUnavailable);
    }
    if changed {
        record(Reason::MetadataChanged);
    }
    true
}
fn directory_error(observed: &mut Evidence, origin: Origin, reason: Reason, path: &Path) {
    if reason == Reason::Boundary {
        observed.record(Origin::DirectoryStatus, reason, path);
        observed.record(origin, Reason::IncompleteWalk, path);
    } else {
        observed.record(origin, reason, path);
    }
}

pub(super) fn inspect(
    weak: &Weak<Plan<'static>>,
    unit: &mut Unit,
    fs: &dyn FileObserver,
    mounts: Option<&Mounts>,
    stop: &dyn Fn() -> bool,
    start: SystemTime,
    observed: &mut Evidence,
) -> Duration {
    let time = Instant::now();
    let mut policy_time = Duration::ZERO;
    let mut replayed = false;
    let result = (|| -> Result<(), Failure> {
        let subject = unit.path.clone();
        let expired = || (Reason::Superseded, subject.clone());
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
        // Legacy classifications carry no original observation contract.
        // Never resolve the host registry for those synthetic or missing inputs.
        let fresh = locs.evidence.as_ref().and_then(|_| fs.live_registry(stop));
        let replay_locations = super::registry::compare(&locs, fresh, unit, observed);
        let complete_context = single_scope && unit.registry == super::RegistryStatus::Equivalent;
        if !single_scope {
            observed.record(Origin::Registry, Reason::UnobservedContext, &unit.path);
        }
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
        let mut incomplete = false;
        while let Some((old, path, slot)) = stack.pop() {
            if stop() {
                return Err((Reason::Cancelled, path));
            }
            let inside = !lineage.contains(&old);
            let bindings = bindings_for(old)?;
            if inside && mounts.is_some_and(|m| m.contains_key(&path)) {
                observed.record(Origin::Listing, Reason::IncompleteWalk, &path);
                incomplete = true;
                continue;
            }
            let limit = weak
                .upgrade()
                .ok_or_else(expired)?
                .scan()
                .node(old)
                .child_count()
                .saturating_add(1);
            let dir = match fs.directory(&path, &bindings, Some(limit), inside, stop) {
                Ok(d) => d,
                Err(reason) => {
                    if slot.is_none() || stop() {
                        return Err((reason, path));
                    }
                    directory_error(observed, Origin::Listing, reason, &path);
                    incomplete = true;
                    continue;
                }
            };
            if let Some((reason, subject)) = &dir.partial {
                observed.record(Origin::Listing, reason.clone(), subject);
                incomplete = true;
            }
            if inside {
                match dir.boundary {
                    Some(true) => {
                        directory_error(observed, Origin::Listing, Reason::Boundary, &path);
                        incomplete = true;
                        continue;
                    }
                    None => observed.record(Origin::DirectoryStatus, Reason::MountCoverage, &path),
                    _ => {}
                }
            }
            let plan = weak.upgrade().ok_or_else(expired)?;
            let scan = plan.scan();
            let node = scan.node(old);
            if !compare(node, &dir.meta, &path, observed) {
                if slot.is_none() {
                    return Err((Reason::IncompleteWalk, path));
                }
                incomplete = true;
                continue;
            }
            touched.push((path.clone(), old, dir.meta.mtime, dir.meta.ctime, inside));
            let live_id = match slot {
                Some(id) => id,
                None => live
                    .add_tree(path.as_os_str().as_bytes(), &dir.meta, State::Scanned)
                    .map_err(|_| (Reason::InspectionFailed, path.clone()))?,
            };
            live.set_state(
                live_id,
                if dir.partial.is_some() {
                    State::Unreadable
                } else {
                    State::Scanned
                },
            );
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
                let child = node.child(name);
                let selected = inside || child == Some(root);
                let boundary = selected && (m.mount_point || m.dev != dir.meta.dev);
                if selected && m.mount_point {
                    observed.record(Origin::DirectoryStatus, Reason::Boundary, &child_path);
                }
                if selected && m.dev != dir.meta.dev {
                    observed.record(Origin::Device, Reason::Boundary, &child_path);
                }
                let Some(child) = child else {
                    observed.record(Origin::Listing, Reason::Added, &child_path);
                    incomplete |= m.kind == Kind::Dir;
                    continue;
                };
                if selected && scan.node(child).atime_ns() != m.atime {
                    unit.access_time_differences += 1;
                }
                // Project-level markers and corroborating metadata are part of the review context.
                if !compare(scan.node(child), m, &child_path, observed) {
                    incomplete |= m.kind == Kind::Dir || scan.node(child).is_dir();
                    continue;
                }
                if boundary {
                    incomplete = true;
                    observed.record(Origin::Listing, Reason::IncompleteWalk, &child_path);
                    continue;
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
                        observed.record(Origin::Replay, Reason::SpecialEntry, &child_path)
                    }
                }
            }
            if dir.partial.is_none() {
                for n in node.children() {
                    if stop() {
                        return Err((Reason::Cancelled, path));
                    }
                    if !dir.children.contains_key(scan.node(n).name_bytes()) {
                        observed.record(Origin::Listing, Reason::Missing, &scan.node(n).path());
                    }
                }
            }
        }
        for (path, old, mtime, ctime, inside) in touched {
            if stop() {
                return Err((Reason::Cancelled, path));
            }
            let bindings = bindings_for(old)?;
            let d = match fs.directory(&path, &bindings, None, inside, stop) {
                Ok(d) => d,
                Err(reason) => {
                    directory_error(observed, Origin::Recheck, reason, &path);
                    incomplete = true;
                    continue;
                }
            };
            if let Some((reason, subject)) = &d.partial {
                observed.record(Origin::Recheck, reason.clone(), subject);
                incomplete = true;
            }
            if inside && d.boundary != Some(false) {
                let reason = if d.boundary == Some(true) {
                    Reason::Boundary
                } else {
                    Reason::MountCoverage
                };
                observed.record(Origin::DirectoryStatus, reason, &path);
            }
            let times = [(d.meta.mtime, mtime), (d.meta.ctime, ctime)];
            if times.iter().any(|&(a, b)| a == 0 || b == 0) {
                observed.record(Origin::Recheck, Reason::MetadataUnavailable, &path);
                incomplete = true;
            }
            if times.iter().any(|&(a, b)| a != 0 && b != 0 && a != b) {
                observed.record(Origin::Recheck, Reason::DirectoryChanged, &path);
                incomplete = true;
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
        let Some(live_root) =
            crate::storage::locate::find(&scoped, unit.path.as_os_str().as_bytes())
        else {
            policy_time = t.elapsed();
            return Ok(());
        };
        let registry = crate::policy::Registry::builtin()
            .map_err(|_| (Reason::InspectionFailed, unit.path.clone()))?;
        let tools = crate::policy::ToolContext::default();
        // The confirmed live subset may omit a previously registered location.
        // Also retain restrictive results under the reviewed context in that
        // case. Only complete live evidence can confirm correspondence.
        let fallback = (replay_locations.targets.len() < locs.locations.targets.len())
            .then_some(&locs.locations);
        for locations in std::iter::once(&replay_locations).chain(fallback) {
            let labels = classify(&scoped, locations, 0, stop)
                .ok_or_else(|| (Reason::Cancelled, unit.path.clone()))?;
            let assessor = crate::policy::Assessor::new(&scoped, &labels, &registry, &tools, stop)
                .map_err(|_| (Reason::InspectionFailed, unit.path.clone()))?;
            let assessment = assessor.assess(live_root);
            let effective = labels
                .effective(&scoped, live_root)
                .map_err(|_| (Reason::InspectionFailed, unit.path.clone()))?;
            let same_rules = effective
                .primary
                .into_iter()
                .chain(effective.also)
                .map(|e| {
                    (
                        e.rule,
                        e.confidence,
                        e.provenance,
                        matches!(e.via, crate::classify::Via::Direct),
                    )
                })
                .eq(expected_rules.iter().copied());
            let equivalent = same_rules && UnitAssessment::from(&assessment) == expected_assessment;
            if assessment.disposition == Disposition::Protected {
                let example = assessment.reasons.iter().find_map(|reason| match reason {
                    crate::policy::Reason::Descendants {
                        strictest: Disposition::Protected,
                        example,
                        ..
                    } => Some(scoped.node(*example).path()),
                    _ => None,
                });
                observed.record(
                    Origin::Replay,
                    Reason::ProtectedDescendant,
                    example.as_deref().unwrap_or(&unit.path),
                );
            }
            if !equivalent && complete_context && !incomplete {
                observed.record(Origin::Replay, Reason::PolicyChanged, &unit.path);
            }
        }
        replayed = true;
        policy_time = t.elapsed();
        Ok(())
    })();
    if let Err((reason, path)) = result {
        directory_error(observed, Origin::Listing, reason, &path);
    }
    if observed.has(Source::Namespace) {
        observed.record(Origin::MountComparison, Reason::MountCoverage, &unit.path);
    }
    if !replayed || observed.has(Source::Namespace) {
        observed.record(Origin::Replay, Reason::UnobservedContext, &unit.path);
    }
    let duration = time.elapsed();
    for c in &mut unit.checks {
        if matches!(c.source, Source::Namespace | Source::PolicyContext) {
            c.start = start;
            c.duration = duration;
        }
    }
    policy_time
}
