use super::context::{self, RootContextStatus, Scope, Topology};
use super::{Origin, Reason, Source, Unit, evidence::Evidence};
use crate::classify::classify;
use crate::plan::Plan;
use crate::platform::{Kind, Meta};
use crate::policy::Disposition;
use crate::storage::{AllocId, ChildSpec, Node, NodeId, ScanBuilder, State};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Weak;
use std::time::{Duration, Instant, SystemTime};

/// Kernel mount locations, using the kernel's path bytes, each with an
/// opaque key. Evidence only compares keys for equality and presence.
pub type Mounts = BTreeMap<PathBuf, MountKey>;

/// What the kernel reports at one mount location, comparable between two
/// samples of the mount table. Darwin wraps the `fsid_t` of the single
/// mount at a path. Linux keeps the ordered stack of mount IDs that
/// mountinfo lists at that path: a stacked mount is normal there, and its
/// `statfs` `f_fsid` is filesystem-defined, so it is never used.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MountKey(Repr);
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Repr {
    Fsid([i32; 2]),
    Stack(Vec<u64>),
}
impl MountKey {
    /// A Darwin filesystem id.
    pub fn fsid(id: [i32; 2]) -> Self {
        Self(Repr::Fsid(id))
    }
    /// Linux mount IDs at one mount point, in mount-table order (the last
    /// is the visible one).
    pub fn stack(ids: Vec<u64>) -> Self {
        Self(Repr::Stack(ids))
    }
}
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
    /// Metadata only, no enumeration or link traversal. Missing means a
    /// confirmed absence. Inability to verify a binding is a distinct gap.
    fn root_binding(
        &self,
        _path: &Path,
        _stop: &dyn Fn() -> bool,
    ) -> Result<super::RootBinding, Reason> {
        Err(Reason::RootUnresolved)
    }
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
fn compare(n: Node<'_>, m: &Meta, path: &Path, observed: &mut Evidence) -> Result<(), Reason> {
    let mut record = |r| observed.record(Origin::Listing, r, path);
    if n.kind() != m.kind {
        return Err(Reason::KindChanged);
    }
    let Some(old) = n.object_id() else {
        return Err(Reason::WeakIdentity);
    };
    if old.dev != m.dev || old.ino != m.ino || (!old.weak() && m.btime != 0 && old.btime != m.btime)
    {
        return Err(Reason::Replaced);
    }
    if old.weak() || m.btime == 0 {
        return Err(Reason::WeakIdentity);
    }
    if !n.is_dir() {
        if n.nlink() == 0 || m.nlink == 0 {
            record(Reason::WeakIdentity);
        } else if n.nlink() != m.nlink {
            record(Reason::LinksChanged);
        }
    }
    // Access time can change due to this inspection itself.
    let mode_known = n.has_mode() && !m.mode_missing;
    let mut changed =
        n.logical() != m.size || n.allocated() != m.allocated || (mode_known && n.mode() != m.mode);
    let mut unavailable = !mode_known;
    for (old, new) in [(n.ctime_ns(), m.ctime), (n.mtime_ns(), m.mtime)] {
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
    Ok(())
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
    (weak, topology, dirs): (
        &Weak<Plan<'static>>,
        &Topology,
        BTreeMap<crate::platform::FileId, NodeId>,
    ),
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
    // The namespace walk reached its end with every directory compared.
    let mut walked = false;
    let result = (|| -> Result<(), Failure> {
        let subject = unit.path.clone();
        let expired = || (Reason::Superseded, subject.clone());
        let plan = weak.upgrade().ok_or_else(expired)?;
        let scan = plan.scan();
        let c = plan.candidate(&unit.id).map_err(|_| expired())?;
        let obs = c.single_observation().ok_or_else(expired)?;
        let root = obs.assessment.node;
        let locs = plan.locations.clone();
        let excluded = crate::scanner::Exclude::for_scan(scan)
            .map_err(|_| (Reason::InspectionFailed, subject.clone()))?;
        let mut scope =
            Scope::new(scan, topology, root, dirs, unit, observed, stop).ok_or_else(|| {
                (
                    if stop() {
                        Reason::Cancelled
                    } else {
                        Reason::UnobservedContext
                    },
                    subject.clone(),
                )
            })?;
        let mut stack: Vec<_> = scope
            .trees
            .iter()
            .map(|&t| (t, scan.node(t).path(), None))
            .collect();
        drop(plan);
        unit.root_context.construction_time = time.elapsed();
        // Legacy classifications carry no original observation contract.
        // Never resolve the host registry for those synthetic or missing inputs.
        let fresh = locs.evidence.as_ref().and_then(|_| fs.live_registry(stop));
        let replay_locations = super::registry::compare(&locs, fresh, unit, observed);
        scope.observe(fs, unit, observed, (weak, root), false, stop);
        // Recreate every observed ancestor binding for each walk. A moved
        // directory must never validate its path through a replacement parent.
        let bindings_for = |id| {
            let plan = weak.upgrade().ok_or_else(expired)?;
            let mut bindings = Vec::new();
            let mut ancestor = Some(id);
            while let Some(n) = ancestor {
                if stop() {
                    return Err((Reason::Cancelled, subject.clone()));
                }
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
        let mut touched = Vec::new();
        let mut incomplete = false;
        while let Some((old, path, slot)) = stack.pop() {
            if stop() {
                return Err((Reason::Cancelled, path));
            }
            let inside = !scope.lineage.contains(&old);
            let bindings = match bindings_for(old) {
                Ok(b) => b,
                Err((r, p)) if !stop() => {
                    directory_error(observed, Origin::Listing, r, &p);
                    incomplete = true;
                    continue;
                }
                Err(e) => return Err(e),
            };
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
                    if stop() {
                        return Err((reason, path));
                    }
                    scope.binding_error(old, &reason, &path, observed);
                    directory_error(observed, Origin::Listing, reason, &path);
                    incomplete = true;
                    continue;
                }
            };
            if let Some((reason, subject)) = &dir.partial {
                observed.record(Origin::Listing, reason.clone(), subject);
                incomplete = true;
            }
            if !inside && scope.trees.len() > 1 && dir.boundary != Some(false) {
                observed.record(Origin::RootContext, Reason::AttachmentIncomplete, &path);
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
            if let Err(reason) = compare(node, &dir.meta, &path, observed) {
                scope.binding_error(old, &reason, &path, observed);
                observed.record(Origin::Listing, reason, &path);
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
            scope.map(old, live_id, true);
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
                        state: if !inside
                            && !excluded.is_empty()
                            && excluded.is_excluded(
                                name,
                                Some(path.join(OsStr::from_bytes(name)).as_os_str().as_bytes()),
                            ) {
                            State::Excluded
                        } else if m.kind == Kind::Dir {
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
                if let Err(reason) = compare(scan.node(child), m, &child_path, observed) {
                    scope.binding_error(child, &reason, &child_path, observed);
                    observed.record(Origin::Listing, reason, &child_path);
                    incomplete |= m.kind == Kind::Dir || scan.node(child).is_dir();
                    continue;
                }
                let projected = NodeId::from_index(first.index() + i);
                scope.map(child, projected, selected && m.kind == Kind::Dir);
                if !inside
                    && scan.node(child).state().skipped()
                    && live.state(projected) != scan.node(child).state()
                {
                    // An independently entered or skipped representation is
                    // never made into an ordinary complete observation.
                    live.set_state(projected, State::NotScanned);
                }
                if boundary {
                    incomplete = true;
                    observed.record(Origin::Listing, Reason::IncompleteWalk, &child_path);
                    continue;
                }
                if scope.lineage.contains(&child) {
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
                        let missing = scan.node(n).path();
                        scope.binding_error(n, &Reason::Missing, &missing, observed);
                        observed.record(Origin::Listing, Reason::Missing, &missing);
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
                    scope.binding_error(old, &reason, &path, observed);
                    directory_error(observed, Origin::Recheck, reason, &path);
                    incomplete = true;
                    continue;
                }
            };
            if let Some((reason, subject)) = &d.partial {
                observed.record(Origin::Recheck, reason.clone(), subject);
                incomplete = true;
            }
            if !inside && scope.trees.len() > 1 && d.boundary != Some(false) {
                observed.record(Origin::RootContext, Reason::AttachmentIncomplete, &path);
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
        scope.observe(fs, unit, observed, (weak, root), true, stop);
        if stop() {
            return Err((Reason::Cancelled, subject.clone()));
        }
        let t = Instant::now();
        let (roots, alternatives) = scope
            .records(observed, &subject, stop)
            .ok_or_else(|| (Reason::Cancelled, subject.clone()))?;
        let mut scoped = live.finish(roots, Default::default());
        unit.root_context.projected_entries = scoped.len();
        if !scope.corresponds(&scoped, stop) {
            observed.record(Origin::RootContext, Reason::AttachmentIncomplete, &subject);
        }
        unit.root_context.projection_time = t.elapsed();
        let Some(&live_root) = scope.mapped.get(&root) else {
            policy_time = t.elapsed();
            return Ok(());
        };
        walked = !incomplete;

        if scoped.entry_points().find(subject.as_os_str().as_bytes()) != Some(live_root) {
            observed.record(Origin::RootContext, Reason::CompetingObservation, &subject);
        }
        let compare = observed.root_status() == RootContextStatus::Equivalent
            && unit.registry == super::RegistryStatus::Equivalent
            && !incomplete;
        let registry = crate::policy::Registry::builtin()
            .map_err(|_| (Reason::InspectionFailed, unit.path.clone()))?;
        let tools = crate::policy::ToolContext::default();
        // The confirmed live subset may omit a previously registered location.
        // Also retain restrictive results under the reviewed context in that
        // case. Only complete live evidence can confirm correspondence.
        let reviewed = &locs.locations;
        let lost_home = !reviewed.home.is_empty() && replay_locations.home.is_empty();
        let lost_target = reviewed.targets.iter().any(|(id, path, _)| {
            !path.is_empty()
                && !replay_locations
                    .targets
                    .iter()
                    .any(|(current, p, _)| current == id && !p.is_empty())
        });
        let fallback = (lost_home || lost_target).then_some(reviewed);

        let mut replay = |scoped: &crate::storage::ScanResult, compare| -> Result<(), Failure> {
            for locations in std::iter::once(&replay_locations).chain(fallback) {
                let labels = classify(scoped, locations, 0, stop)
                    .ok_or_else(|| (Reason::Cancelled, unit.path.clone()))?;
                let assessor =
                    crate::policy::Assessor::new(scoped, &labels, &registry, &tools, stop)
                        .map_err(|_| (Reason::InspectionFailed, unit.path.clone()))?;
                let (assessment, _) = assessor.assess_stoppable(live_root, stop).map_err(|_| {
                    (
                        if stop() {
                            Reason::Cancelled
                        } else {
                            Reason::InspectionFailed
                        },
                        subject.clone(),
                    )
                })?;
                for r in &assessment.reasons {
                    use crate::policy::Reason as R;
                    if let R::DuplicateObservation { tree }
                    | R::NestedTree { tree }
                    | R::InconsistentAttachment { tree } = r
                    {
                        observed.record(
                            Origin::RootContext,
                            Reason::CompetingObservation,
                            &scoped.node(*tree).path(),
                        );
                    }
                }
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
                if compare {
                    let effective = labels
                        .effective(scoped, live_root)
                        .map_err(|_| (Reason::InspectionFailed, unit.path.clone()))?;
                    let plan = weak.upgrade().ok_or_else(expired)?;
                    let reviewed = plan
                        .candidate(&unit.id)
                        .ok()
                        .and_then(|c| c.single_observation())
                        .ok_or_else(expired)?;
                    let equivalent =
                        context::equivalent(reviewed, &effective, &assessment, &scope.mapped);
                    #[cfg(test)]
                    if equivalent {
                        super::tests::check_replay(
                            plan.scan(),
                            reviewed,
                            scoped,
                            &effective,
                            &assessment,
                        );
                    }
                    if !equivalent {
                        observed.record(Origin::Replay, Reason::PolicyChanged, &unit.path);
                    }
                }
            }
            Ok(())
        };
        replay(&scoped, compare)?;
        if !alternatives.is_empty() {
            let reviewed = scoped.roots().to_vec();
            for record in alternatives {
                if stop() {
                    return Err((Reason::Cancelled, subject.clone()));
                }
                let Some(path) = &record.path else {
                    continue;
                };
                // Replay one binding at a time. Another spelling with
                // overlapping reach may describe an incompatible namespace.
                let mut roots: Vec<_> = reviewed
                    .iter()
                    .filter(|r| {
                        r.node.zip(r.path.as_ref()).is_some_and(|(id, other)| {
                            other != path
                                && (other == &scoped.node(id).path()
                                    || (!other.starts_with(path) && !path.starts_with(other)))
                        })
                    })
                    .cloned()
                    .collect();
                roots.push(record);
                scoped = scoped.with_qualification_roots(roots);
                replay(&scoped, false)?;
            }
        }
        replayed = true;
        policy_time = t.elapsed();
        Ok(())
    })();

    if let Err((reason, path)) = result {
        directory_error(observed, Origin::Listing, reason, &path);
    }

    // Finding nothing counts only for an observation that ran to its end.
    // A walk cut short or a replay never reached leaves its checks open
    // even when no gap was recorded on the way.
    if walked {
        observed.completed(Source::Namespace);
    }

    if replayed {
        observed.completed(Source::PolicyContext);
    }

    if observed.has(Source::Namespace) {
        observed.record(Origin::MountComparison, Reason::MountCoverage, &unit.path);
    }
    if !replayed || observed.has(Source::Namespace) {
        observed.record(Origin::Replay, Reason::UnobservedContext, &unit.path);
    }
    unit.root_context.status = match observed.root_status() {
        RootContextStatus::Equivalent if !replayed || observed.has(Source::Namespace) || stop() => {
            RootContextStatus::Incomplete
        }
        status => status,
    };
    let duration = time.elapsed();
    for c in &mut unit.checks {
        if matches!(c.source, Source::Namespace | Source::PolicyContext) {
            c.start = start;
            c.duration = duration;
        }
    }
    policy_time
}
