use super::*;
use crate::plan::QualificationState as Q;
use crate::{
    classify::{Locations, RegistryContext, classify_registry},
    platform::{Kind, Meta},
    storage::{ChildSpec, NodeId, RootRecord, RootStatus, ScanBuilder, State as NodeState},
};
use std::collections::BTreeMap;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

fn synthetic(mut locations: Locations) -> RegistryContext {
    if locations.home.is_empty() {
        locations.home = b"/fixture".to_vec();
    }
    let traces = vec![crate::targets::Trace::default(); locations.targets.len()];
    RegistryContext {
        locations,
        evidence: Some(crate::targets::Evidence {
            traces,
            fallbacks: Vec::new(),
            cancelled: false,
        }),
    }
}
struct Fixture {
    dirs: BTreeMap<PathBuf, Directory>,
    mounts: Mounts,
    next_mounts: Option<Mounts>,
    mount_calls: AtomicUsize,
    failed: Option<Reason>,
    changing: bool,
    denied: Option<PathBuf>,
    recheck_boundary: bool,
    final_unavailable: bool,
    alias_bindings: [Result<&'static str, Reason>; 2],
    alias_calls: AtomicUsize,
    locations: Option<Locations>,
    registry: Option<RegistryContext>,
    registry_calls: AtomicUsize,
    next_registry: Option<RegistryContext>,
}
impl Fixture {
    fn new() -> Self {
        let mut f = Self {
            dirs: BTreeMap::new(),
            mounts: Mounts::from([("/".into(), MountKey::fsid([1, 1]))]),
            next_mounts: None,
            mount_calls: AtomicUsize::new(0),
            failed: None,
            changing: false,
            denied: None,
            recheck_boundary: false,
            final_unavailable: false,
            alias_bindings: [Ok(ALIAS), Ok(ALIAS)],
            alias_calls: AtomicUsize::new(0),
            locations: None,
            registry: None,
            registry_calls: AtomicUsize::new(0),
            next_registry: None,
        };
        let m = |ino, kind| Meta {
            kind,
            dev: 1,
            ino,
            btime: 20,
            mtime: 30,
            ctime: 30,
            mode: 0o755,
            nlink: 1,
            ..Default::default()
        };
        for (i, p) in ["/project", "/project/target", "/project/target/debug"]
            .iter()
            .enumerate()
        {
            let meta = m(i as u64 + 1, Kind::Dir);
            let path = Path::new(p);
            if let Some(parent) = path.parent().and_then(|p| f.dirs.get_mut(p)) {
                parent
                    .children
                    .insert(path.file_name().unwrap().as_bytes().into(), meta);
            }
            f.dirs.insert(
                path.into(),
                Directory {
                    meta,
                    children: Default::default(),
                    boundary: Some(false),
                    partial: None,
                },
            );
        }
        for (i, name) in ["Cargo.toml", "target/CACHEDIR.TAG", "target/debug/output"]
            .iter()
            .enumerate()
        {
            let p = Path::new("/project").join(name);
            f.dirs
                .get_mut(p.parent().unwrap())
                .unwrap()
                .children
                .insert(
                    p.file_name().unwrap().as_bytes().into(),
                    m(10 + i as u64, Kind::File),
                );
        }
        f
    }
    fn plan(&self, locs: &Locations) -> Arc<Plan<'static>> {
        self.plan_context(synthetic(locs.clone()))
    }
    fn plan_context(&self, context: RegistryContext) -> Arc<Plan<'static>> {
        let mut b = ScanBuilder::new();
        let p = Path::new("/project");
        let root = b
            .add_tree(b"/project", &self.dirs[p].meta, NodeState::Scanned)
            .unwrap();
        let mut stack = vec![(p.to_owned(), root)];
        while let Some((path, node)) = stack.pop() {
            let children = &self.dirs[&path].children;
            let first = b
                .add_children(
                    node,
                    children.iter().map(|(name, m)| ChildSpec {
                        name,
                        meta: Some(m),
                        kind: m.kind,
                        state: NodeState::Scanned,
                    }),
                )
                .unwrap();
            for (i, (name, m)) in children.iter().enumerate() {
                if m.kind == Kind::Dir {
                    stack.push((
                        path.join(std::ffi::OsStr::from_bytes(name)),
                        NodeId::from_index(first.index() + i),
                    ))
                }
            }
        }
        let scan = Arc::new(b.finish(
            vec![RootRecord {
                requested: p.into(),
                path: Some(p.into()),
                node: Some(root),
                status: RootStatus::Scanned,
                issue: None,
            }],
            Default::default(),
        ));
        let c = classify_registry(&scan, Arc::new(context), 0, &|| false).unwrap();
        Arc::new(Plan::build_shared(scan, &c, &|| false).unwrap())
    }
    fn file(&mut self) -> &mut Meta {
        self.dirs
            .get_mut(Path::new("/project/target/debug"))
            .unwrap()
            .children
            .get_mut(b"output".as_slice())
            .unwrap()
    }
}
impl FileObserver for Fixture {
    fn root_binding(&self, path: &Path, _: &dyn Fn() -> bool) -> Result<RootBinding, Reason> {
        let endpoint = if path == Path::new(ALIAS) {
            let round = self.alias_calls.fetch_add(1, Ordering::Relaxed);
            Path::new(self.alias_bindings[round].clone()?)
        } else {
            path
        };
        let entry = self.dirs.get(endpoint).ok_or(Reason::Missing)?.meta;
        let parents = path
            .ancestors()
            .skip(1)
            .map(|p| {
                self.dirs
                    .get(p)
                    .map(|d| filesystem::object(&d.meta))
                    .unwrap_or(AllocId {
                        dev: 1,
                        ino: 999,
                        btime: 20,
                    })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        Ok(RootBinding { entry, parents })
    }
    fn live_registry(&self, _: &dyn Fn() -> bool) -> Option<RegistryContext> {
        if self.registry_calls.fetch_add(1, Ordering::Relaxed) > 0
            && let Some(next) = &self.next_registry
        {
            return Some(next.clone());
        }

        self.registry
            .clone()
            .or_else(|| Some(synthetic(self.locations.clone().unwrap_or_default())))
    }
    fn mounts(&self) -> Result<Mounts, i32> {
        if self.mount_calls.fetch_add(1, Ordering::Relaxed) > 0
            && let Some(table) = &self.next_mounts
        {
            if self.final_unavailable {
                return Err(5);
            }
            return Ok(table.clone());
        }
        Ok(self.mounts.clone())
    }
    fn directory(
        &self,
        path: &Path,
        anchors: &[(PathBuf, AllocId)],
        list: Option<usize>,
        _: bool,
        _: &dyn Fn() -> bool,
    ) -> Result<Directory, Reason> {
        if self.denied.as_deref() == Some(path) {
            return Err(Reason::Unreadable(13));
        }
        if let Some(r) = &self.failed {
            return Err(r.clone());
        }
        for (p, id) in anchors {
            let m = self.dirs.get(p).ok_or(Reason::Missing)?.meta;
            if filesystem::object(&m) != *id {
                return Err(Reason::Replaced);
            }
        }
        let mut d = self.dirs.get(path).unwrap().clone();
        if self.recheck_boundary && list.is_none() {
            d.boundary = Some(true);
        }
        if self.changing && list.is_none() {
            d.meta.ctime += 1
        }
        Ok(d)
    }
}
struct Inventory {
    usage: Option<process::Use>,
    partial: bool,
    calls: AtomicUsize,
}
impl Default for Inventory {
    fn default() -> Self {
        Self {
            usage: None,
            partial: false,
            calls: AtomicUsize::new(0),
        }
    }
}
impl ProcessObserver for Inventory {
    fn observe(
        &self,
        index: &Index,
        _: &dyn Fn() -> bool,
        found: &mut dyn FnMut(usize, ResourceUse),
    ) -> Coverage {
        self.calls.fetch_add(1, Ordering::Relaxed);
        if let Some(usage) = self.usage
            && let Some((&object, owners)) = index.iter().next()
        {
            found(
                owners[0],
                ResourceUse {
                    holder: process::Holder::Pinned {
                        pid: 42,
                        start: process::Start::Epoch {
                            secs: 20,
                            micros: 1,
                        },
                    },
                    object,
                    usage,
                },
            )
        }
        Coverage {
            listed: 4,
            identified: 3,
            denied: usize::from(self.partial),
            ..Default::default()
        }
    }
}
fn selection(p: &Plan<'_>) -> Selection {
    let mut s = p.selection();
    for c in p
        .candidates()
        .iter()
        .filter(|c| c.status() == Status::Potential)
    {
        s.select(p, c.id()).unwrap();
    }
    s
}
fn request(p: &Arc<Plan<'static>>) -> Request {
    Request::new(p, &selection(p), 4).unwrap()
}
fn run(r: &Request, f: &Fixture, inv: &Inventory) -> Unit {
    r.inspect_at(f, inv, &|| false, &|_| {}, SystemTime::UNIX_EPOCH)
        .units
        .remove(0)
}
#[test]
fn q01_to_03_28_32_34_35_bindings_and_expiry() {
    let f = Fixture::new();
    let p = f.plan(&Default::default());
    let q = f.plan(&Default::default());
    let original = selection(&p);
    assert!(Request::new(&q, &original, 4).is_err());
    assert!(Request::new(&p, &p.selection(), 4).is_err());
    let r = request(&p);
    assert_ne!(r.binding(), request(&p).binding());
    let before = original.totals(&p, &|| false).unwrap();
    let inv = Inventory::default();
    let u = run(&r, &f, &inv);
    assert_eq!(u.outcome, Outcome::Insufficient);
    assert_eq!(before, original.totals(&p, &|| false).unwrap());
    assert_eq!(
        r.inspect_at(&f, &inv, &|| true, &|_| {}, SystemTime::UNIX_EPOCH)
            .units[0]
            .outcome,
        Outcome::Cancelled
    );
    drop(p);
    let expired = run(&r, &f, &inv);
    assert_eq!(expired.outcome, Outcome::Superseded);
    assert!(!expired.examined);
    assert!(!expired.checks.is_empty());
    assert_eq!(inv.calls.load(Ordering::Relaxed), 1);
}
#[test]
fn q04_to_20_changes_coverage_and_context() {
    type Change = fn(&mut Fixture);
    for (reason, edit) in [
        (
            Reason::Replaced,
            (|f: &mut Fixture| f.file().btime += 1) as Change,
        ),
        (Reason::WeakIdentity, |f| f.file().btime = 0),
        (Reason::KindChanged, |f| f.file().kind = Kind::Symlink),
        (Reason::MetadataChanged, |f| f.file().allocated += 1),
        (Reason::LinksChanged, |f| f.file().nlink += 1),
        (Reason::Missing, |f| {
            f.dirs
                .get_mut(Path::new("/project/target/debug"))
                .unwrap()
                .children
                .clear();
        }),
        (Reason::Added, |f| {
            let m = *f.file();
            f.dirs
                .get_mut(Path::new("/project/target"))
                .unwrap()
                .children
                .insert(b"extra".into(), m);
        }),
        (Reason::Unreadable(13), |f| {
            f.failed = Some(Reason::Unreadable(13))
        }),
        (Reason::MountCoverage, |f| {
            f.dirs
                .get_mut(Path::new("/project/target"))
                .unwrap()
                .boundary = None
        }),
        (Reason::Boundary, |f| {
            f.mounts
                .insert("/project/target/debug".into(), MountKey::fsid([1, 2]));
        }),
        (Reason::Boundary, |f| {
            f.dirs
                .get_mut(Path::new("/project/target"))
                .unwrap()
                .boundary = Some(true)
        }),
        (Reason::DirectoryChanged, |f| f.changing = true),
        (Reason::Missing, |f| {
            f.dirs
                .get_mut(Path::new("/project"))
                .unwrap()
                .children
                .remove(b"Cargo.toml".as_slice());
        }),
        (Reason::InspectionFailed, |f| {
            f.failed = Some(Reason::InspectionFailed)
        }),
    ] {
        let mut f = Fixture::new();
        let p = f.plan(&Default::default());
        let r = request(&p);
        edit(&mut f);
        let u = run(&r, &f, &Inventory::default());
        assert!(
            u.checks.iter().any(|c| c.reason == reason),
            "{reason:?}: {u:?}"
        );
        assert_ne!(u.outcome, Outcome::Established);
        if reason == Reason::InspectionFailed {
            assert_eq!(u.outcome, Outcome::Failed)
        }
    }
}
#[test]
fn q21_to_27_writer_and_coverage_are_independent() {
    let f = Fixture::new();
    let p = f.plan(&Default::default());
    let r = request(&p);
    for usage in [
        None,
        Some(process::Use::WritableDescriptor),
        Some(process::Use::SharedWritableMapping),
        Some(process::Use::ReadDescriptor),
        Some(process::Use::WorkingDirectory),
        Some(process::Use::WritableMappingUnresolved),
        Some(process::Use::WeakAssociation),
    ] {
        let inv = Inventory {
            usage,
            partial: true,
            ..Default::default()
        };
        let u = run(&r, &f, &inv);
        let writer = u
            .checks
            .iter()
            .find(|c| c.requirement == Requirement::NoActiveWriter)
            .unwrap();
        assert_eq!(
            writer.state,
            if usage.is_some_and(process::Use::writer) {
                Q::Unsatisfied
            } else {
                Q::Indeterminate
            }
        );
        assert_eq!(
            u.outcome,
            if usage.is_some_and(process::Use::known_use) {
                Outcome::Blocked
            } else {
                Outcome::Insufficient
            }
        );
    }
}

#[test]
fn q16_new_protected_registered_content_is_reported() {
    let mut f = Fixture::new();
    let locs = Locations {
        platform: Some(crate::platform::Platform::Darwin),
        home: b"/home/synthetic".to_vec(),
        targets: vec![(
            "ai.codex.home",
            b"/project/target/debug".into(),
            crate::targets::Source::Env,
        )],
    };
    let p = f.plan(&Locations::default());
    f.locations = Some(locs);
    let r = request(&p);
    let m = *f.file();
    f.dirs
        .get_mut(Path::new("/project/target/debug"))
        .unwrap()
        .children
        .insert(b"auth.json".into(), m);
    let u = run(&r, &f, &Inventory::default());
    assert_eq!(u.outcome, Outcome::Blocked);
    assert!(
        u.checks
            .iter()
            .any(|c| c.source == Source::PolicyContext && c.reason == Reason::ProtectedDescendant),
        "{u:?}"
    );
}

#[test]
fn mount_table_changes_preserve_restrictive_evidence() {
    for (path, state, reason) in [
        ("/elsewhere", Q::Satisfied, Reason::Matched),
        ("/project/target/debug", Q::Unsatisfied, Reason::Boundary),
    ] {
        let mut fixture = Fixture::new();
        let plan = fixture.plan(&Locations::default());
        let mut after = fixture.mounts.clone();
        after.insert(path.into(), MountKey::fsid([1, 1]));
        fixture.next_mounts = Some(after);
        let unit = run(&request(&plan), &fixture, &Inventory::default());
        let check = unit
            .checks
            .iter()
            .find(|c| c.source == Source::MountStatus)
            .unwrap();
        assert_eq!((&check.state, &check.reason), (&state, &reason));
    }
}

#[test]
fn mount_evidence_and_policy_drift_only_contradict_their_own_checks() {
    let mut f = Fixture::new();
    let plan = f.plan(&Locations::default());
    let req = request(&plan);
    f.failed = Some(Reason::Boundary);
    let u = run(&req, &f, &Inventory::default());
    assert_eq!(u.outcome, Outcome::Blocked);
    assert!(
        u.checks
            .iter()
            .filter(|c| c.source == Source::Namespace)
            .all(|c| c.state == Q::Indeterminate)
    );
    f.failed = None;
    f.locations = Some(Locations {
        platform: Some(crate::platform::Platform::Darwin),
        home: b"/changed".to_vec(),
        targets: vec![],
    });
    let u = run(&req, &f, &Inventory::default());
    let c = u
        .checks
        .iter()
        .find(|c| c.requirement == Requirement::Policy(Precondition::NoProtectedDescendants))
        .unwrap();
    assert_eq!(
        (&c.reason, c.state),
        (&Reason::PolicyChanged, Q::Indeterminate)
    );
    assert!(u.needs_new_plan);
    assert_eq!(u.outcome, Outcome::Blocked);
}

fn check(unit: &Unit, requirement: Requirement) -> &Check {
    unit.checks
        .iter()
        .find(|c| c.requirement == requirement)
        .unwrap()
}

/// A source that never finished its observation and recorded no gap is
/// not a match. Each check is satisfied only once its own source reports
/// that it looked.
#[test]
fn a_check_is_satisfied_only_after_its_source_completed() {
    let f = Fixture::new();
    let p = f.plan(&Default::default());
    let r = request(&p);

    let observed = |sources: &[Source]| {
        let mut unit = r
            .initial_report(
                SystemTime::UNIX_EPOCH,
                Outcome::Insufficient,
                Reason::NotExamined,
            )
            .units
            .remove(0);
        let mut evidence = evidence::Evidence::default();

        for &source in sources {
            evidence.completed(source);
        }

        evidence.publish(&mut unit, SystemTime::UNIX_EPOCH, Duration::ZERO);
        unit
    };

    // Checks a live observer exists for. The others stay indeterminate
    // whatever was observed, and process checks are decided elsewhere.
    let live = |c: &&Check| match c.source {
        Source::ProcessInventory => false,
        Source::Namespace => matches!(
            c.requirement,
            Requirement::Policy(
                Precondition::ObservationComplete | Precondition::IdentityRevalidated
            )
        ),
        Source::PolicyContext | Source::MountStatus => true,
    };

    let silent = observed(&[]);
    let checks: Vec<_> = silent.checks.iter().filter(live).collect();
    assert!(checks.iter().any(|c| c.source == Source::Namespace));
    assert!(checks.iter().any(|c| c.source == Source::MountStatus));
    assert!(silent.findings.is_empty());

    for c in checks {
        assert_eq!(c.state, Q::Indeterminate, "{:?}", c.requirement);
        assert_eq!(c.reason, Reason::NotExamined, "{:?}", c.requirement);
    }

    // One source completing says nothing about another.
    let partial = observed(&[Source::MountStatus]);

    for c in partial.checks.iter().filter(live) {
        let expected = if c.source == Source::MountStatus {
            (Q::Satisfied, Reason::Matched)
        } else {
            (Q::Indeterminate, Reason::NotExamined)
        };

        assert_eq!((c.state, c.reason.clone()), expected, "{:?}", c.requirement);
    }

    let complete = observed(&[
        Source::Namespace,
        Source::PolicyContext,
        Source::MountStatus,
    ]);

    for c in complete.checks.iter().filter(live) {
        assert_eq!(c.state, Q::Satisfied, "{:?}", c.requirement);
        assert_eq!(c.reason, Reason::Matched, "{:?}", c.requirement);
    }

    // The real observers set those marks: an undisturbed inspection matches.
    let u = run(&r, &f, &Inventory::default());
    assert!(u.findings.is_empty(), "{:?}", u.findings);

    for c in u.checks.iter().filter(live) {
        assert_eq!(c.state, Q::Satisfied, "{:?}", c.requirement);
    }
}

#[test]
fn q7a_01_02_mount_before_early_failure() {
    let mut f = Fixture::new();
    let plan = f.plan(&Locations::default());
    let path = Path::new("/project/target/debug");
    f.mounts.insert(path.into(), MountKey::fsid([1, 1]));
    f.failed = Some(Reason::Unreadable(13));
    let unit = run(&request(&plan), &f, &Inventory::default());
    let boundary = check(&unit, Requirement::FilesystemBoundaryAbsent);
    assert_eq!(boundary.state, Q::Unsatisfied, "{boundary:?}");
    assert_eq!(boundary.path.as_deref(), Some(path));
    assert_eq!(unit.outcome, Outcome::Blocked);
    assert!(unit.needs_new_plan);
}

#[test]
fn q7a_08_09_added_and_replaced_in_either_order() {
    for extra in [b"z".as_slice(), b"a"] {
        let mut f = Fixture::new();
        let plan = f.plan(&Locations::default());
        f.file().ino += 100;
        let added = *f.file();
        f.dirs
            .get_mut(Path::new("/project/target/debug"))
            .unwrap()
            .children
            .insert(extra.into(), added);
        let unit = run(&request(&plan), &f, &Inventory::default());
        let identity = check(
            &unit,
            Requirement::Policy(Precondition::IdentityRevalidated),
        );
        assert_eq!(identity.state, Q::Unsatisfied, "{extra:?}: {identity:?}");
        assert_eq!(identity.reason, Reason::Replaced);
        let complete = check(
            &unit,
            Requirement::Policy(Precondition::ObservationComplete),
        );
        assert_eq!(complete.state, Q::Unsatisfied);
        assert_eq!(
            unit.findings
                .iter()
                .filter(|f| f.contradicts(complete.requirement))
                .count(),
            2
        );
        assert_eq!(
            unit.findings
                .iter()
                .filter(|f| f.contradicts(identity.requirement))
                .count(),
            1
        );
    }
}

#[test]
fn q7a_03_to_07_applicable_mount_samples() {
    let raw = Path::new(std::ffi::OsStr::from_bytes(b"/project/target/raw\xff"));
    let root = Path::new("/project/target");
    let other = Path::new("/project/target-copy");
    let parent = Path::new("/project");
    for (before, after, expected) in [
        (Some(root), None, Q::Unsatisfied),
        (Some(raw), None, Q::Unsatisfied),
        (None, Some(raw), Q::Unsatisfied),
        (Some(other), None, Q::Satisfied),
        (None, Some(other), Q::Satisfied),
        (Some(parent), Some(parent), Q::Satisfied),
        (Some(parent), None, Q::Indeterminate),
        (None, Some(parent), Q::Indeterminate),
    ] {
        let mut f = Fixture::new();
        let p = f.plan(&Locations::default());
        let mut end = f.mounts.clone();
        if let Some(path) = before {
            f.mounts.insert(path.into(), MountKey::fsid([1, 1]));
        }
        if let Some(path) = after {
            end.insert(path.into(), MountKey::fsid([1, 1]));
        }
        f.next_mounts = Some(end);
        let u = run(&request(&p), &f, &Inventory::default());
        let c = check(&u, Requirement::FilesystemBoundaryAbsent);
        assert_eq!(c.state, expected, "{before:?} {after:?}");
        assert_eq!(u.needs_new_plan, expected == Q::Unsatisfied);
        if expected == Q::Unsatisfied {
            assert_eq!(c.path.as_deref(), before.or(after));
            assert_eq!(u.outcome, Outcome::Blocked);
        }
    }
    for positive in [false, true] {
        for unavailable in [false, true] {
            let mut f = Fixture::new();
            let p = f.plan(&Locations::default());
            if positive {
                f.mounts.insert(raw.into(), MountKey::fsid([1, 1]));
            }
            f.next_mounts = Some(Mounts::new());
            f.final_unavailable = unavailable;
            let u = run(&request(&p), &f, &Inventory::default());
            assert_eq!(
                check(&u, Requirement::FilesystemBoundaryAbsent).state,
                if positive {
                    Q::Unsatisfied
                } else {
                    Q::Indeterminate
                }
            );
            assert!(
                u.findings
                    .iter()
                    .any(|f| f.origin == Origin::FinalMounts && f.reason == Reason::MountCoverage)
            );
        }
    }
    let mut f = Fixture::new();
    let p = f.plan(&Locations::default());
    f.next_mounts = Some(f.mounts.clone());
    f.mounts.clear();
    let u = run(&request(&p), &f, &Inventory::default());
    assert_eq!(
        check(&u, Requirement::FilesystemBoundaryAbsent).state,
        Q::Indeterminate
    );
}

#[test]
fn q7a_07_10_12_partial_listing_and_recheck_keep_contradictions() {
    let mut f = Fixture::new();
    let p = f.plan(&Locations::default());
    let path = Path::new("/project/target/debug");
    f.file().ino += 10;
    let mut added = *f.file();
    added.dev += 1;
    let d = f.dirs.get_mut(path).unwrap();
    d.children.insert(b"new".into(), added);
    d.partial = Some((Reason::MetadataUnavailable, path.join("unknown")));
    f.changing = true;
    f.recheck_boundary = true;
    let u = run(&request(&p), &f, &Inventory::default());
    for r in [
        Reason::DirectoryChanged,
        Reason::MetadataUnavailable,
        Reason::Added,
        Reason::Replaced,
    ] {
        assert!(u.findings.iter().any(|f| f.reason == r));
    }
    for origin in [Origin::Device, Origin::DirectoryStatus] {
        assert!(
            u.findings
                .iter()
                .any(|f| f.origin == origin && f.reason == Reason::Boundary)
        );
    }
    assert_eq!(
        check(&u, Requirement::FilesystemBoundaryAbsent).state,
        Q::Unsatisfied
    );
    assert_eq!(
        check(&u, Requirement::Policy(Precondition::IdentityRevalidated)).state,
        Q::Unsatisfied
    );
    assert_eq!(
        check(
            &u,
            Requirement::Policy(Precondition::NoProtectedDescendants)
        )
        .state,
        Q::Indeterminate
    );
    assert!(!u.findings.iter().any(|f| f.reason == Reason::Missing));
}

#[test]
fn reported_zero_mode_is_a_value_in_both_observations() {
    let observations = [(0, 0), (0o644, 0), (0, 0o644)].map(|(old, new)| {
        let mut f = Fixture::new();
        f.file().mode = old;
        let plan = f.plan(&Locations::default());
        f.file().mode = new;
        let unit = run(&request(&plan), &f, &Inventory::default());
        assert!(
            !unit
                .findings
                .iter()
                .any(|f| matches!(f.reason, Reason::MetadataUnavailable | Reason::WeakIdentity))
        );
        let complete = check(
            &unit,
            Requirement::Policy(Precondition::ObservationComplete),
        );
        (complete.state, complete.reason.clone(), unit.needs_new_plan)
    });
    assert_eq!(
        observations,
        [
            (Q::Satisfied, Reason::Matched, false),
            (Q::Unsatisfied, Reason::MetadataChanged, true),
            (Q::Unsatisfied, Reason::MetadataChanged, true),
        ]
    );
}

#[test]
fn missing_fields_remain_unknown_with_zero_mode() {
    for missing_at_scan in [true, false] {
        let mut f = Fixture::new();
        f.file().mode = 0;
        f.file().mode_missing = missing_at_scan;
        let plan = f.plan(&Locations::default());
        f.file().mode_missing = !missing_at_scan;
        let unit = run(&request(&plan), &f, &Inventory::default());
        let complete = check(
            &unit,
            Requirement::Policy(Precondition::ObservationComplete),
        );
        assert_eq!(complete.state, Q::Indeterminate);
        assert_eq!(complete.reason, Reason::MetadataUnavailable);
        assert!(!unit.needs_new_plan);
    }

    let mut f = Fixture::new();
    f.file().mode = 0;
    let plan = f.plan(&Locations::default());
    f.file().ctime = 0;
    let unit = run(&request(&plan), &f, &Inventory::default());
    assert!(
        unit.findings
            .iter()
            .any(|f| f.reason == Reason::MetadataUnavailable)
    );
    f.file().btime = 0;
    let weak = run(&request(&plan), &f, &Inventory::default());
    assert!(
        weak.findings
            .iter()
            .any(|f| f.reason == Reason::WeakIdentity)
    );
}

#[test]
fn q7a_10_metadata_gap_and_changed_links_are_independent() {
    let mut f = Fixture::new();
    let p = f.plan(&Locations::default());
    f.file().mtime = 0;
    f.file().nlink += 1;
    let u = run(&request(&p), &f, &Inventory::default());
    assert_eq!(
        check(&u, Requirement::Policy(Precondition::IdentityRevalidated)).state,
        Q::Indeterminate
    );
    assert_eq!(
        check(&u, Requirement::Policy(Precondition::ObservationComplete)).state,
        Q::Unsatisfied
    );
    assert!(
        u.findings
            .iter()
            .any(|f| f.reason == Reason::MetadataUnavailable)
    );
    assert!(u.findings.iter().any(|f| f.reason == Reason::LinksChanged));
}

#[test]
fn q7a_11_sibling_failure_keeps_protected_evidence() {
    let mut f = Fixture::new();
    let target = Path::new("/project/target");
    let mut sibling = f.dirs[&target.join("debug")].clone();
    sibling.meta.ino += 100;
    sibling.children.clear();
    f.dirs
        .get_mut(target)
        .unwrap()
        .children
        .insert(b"zzz".into(), sibling.meta);
    f.dirs.insert(target.join("zzz"), sibling);
    let p = f.plan(&Locations::default());
    f.denied = Some(target.join("zzz"));
    f.locations = Some(Locations {
        platform: Some(crate::platform::Platform::Darwin),
        home: b"/home/synthetic".to_vec(),
        targets: vec![(
            "ai.codex.home",
            b"/project/target/debug".to_vec(),
            crate::targets::Source::Env,
        )],
    });
    let m = *f.file();
    f.dirs
        .get_mut(&target.join("debug"))
        .unwrap()
        .children
        .insert(b"auth.json".into(), m);
    let u = run(&request(&p), &f, &Inventory::default());
    assert_eq!(
        check(
            &u,
            Requirement::Policy(Precondition::NoProtectedDescendants)
        )
        .state,
        Q::Unsatisfied
    );
    assert!(
        u.findings
            .iter()
            .any(|f| f.reason == Reason::Unreadable(13))
    );
    assert!(u.findings.iter().any(|f| f.reason == Reason::PolicyChanged));
    assert!(
        u.findings
            .iter()
            .any(|f| f.reason == Reason::ProtectedDescendant && f.path.ends_with("auth.json"))
    );
}

#[test]
fn q7a_13_summary_is_bounded_and_order_independent() {
    let f = Fixture::new();
    let p = f.plan(&Locations::default());
    let mut prior = None;
    for reverse in [false, true] {
        let mut evidence = evidence::Evidence::default();
        for i in 0..128 {
            let n = if reverse { 127 - i } else { i };
            let path = PathBuf::from(format!("/project/target/{n:03}"));
            evidence.record(Origin::Listing, Reason::Added, &path);
            evidence.record(Origin::Recheck, Reason::Unreadable(n), &path);
            if n == 77 {
                evidence.record(Origin::Listing, Reason::Replaced, &path);
            }
        }
        let mut u = request(&p)
            .initial_report(
                SystemTime::UNIX_EPOCH,
                Outcome::Insufficient,
                Reason::NotExamined,
            )
            .units
            .remove(0);
        evidence.publish(&mut u, SystemTime::UNIX_EPOCH, Duration::ZERO);
        assert_eq!(u.findings.len(), 3);
        assert_eq!(u.findings.iter().filter(|f| f.count == 128).count(), 2);
        assert_eq!(
            check(&u, Requirement::Policy(Precondition::IdentityRevalidated)).state,
            Q::Unsatisfied
        );
        if let Some(previous) = prior {
            assert_eq!(u.findings, previous);
        }
        prior = Some(u.findings);
    }
}

#[test]
fn q7a_14_15_25_candidates_and_cancellation_keep_their_own_evidence() {
    let mut f = Fixture::new();
    for (path, mut dir) in Fixture::new().dirs {
        dir.meta.ino += 100;
        for m in dir.children.values_mut() {
            m.ino += 100;
        }
        let nested = Path::new("/project/other").join(path.strip_prefix("/project").unwrap());
        if path == Path::new("/project") {
            f.dirs
                .get_mut(path.as_path())
                .unwrap()
                .children
                .insert(b"other".into(), dir.meta);
        }
        f.dirs.insert(nested, dir);
    }
    let p = f.plan(&Locations::default());
    let s = selection(&p);
    assert_eq!(s.len(), 2);
    let before = s.totals(&p, &|| false).unwrap();
    let r = Request::new(&p, &s, 2).unwrap();
    f.mounts
        .insert("/project/other/target/debug".into(), MountKey::fsid([1, 1]));
    f.file().ino += 1000;
    let inv = Inventory::default();
    let report = r.inspect_at(&f, &inv, &|| false, &|_| {}, SystemTime::UNIX_EPOCH);
    assert_eq!(inv.calls.load(Ordering::Relaxed), 1);
    for u in report.units() {
        let mounted = u.path.starts_with("/project/other");
        assert_eq!(
            check(u, Requirement::FilesystemBoundaryAbsent).state == Q::Unsatisfied,
            mounted
        );
        assert_eq!(
            check(u, Requirement::Policy(Precondition::IdentityRevalidated)).state
                == Q::Unsatisfied,
            !mounted
        );
    }
    let cancel = std::cell::Cell::new(false);
    let partial = r.inspect_at(
        &f,
        &inv,
        &|| cancel.get(),
        &|p| {
            if matches!(p, Progress::Filesystem { unit: 2, .. }) {
                cancel.set(true);
            }
        },
        SystemTime::UNIX_EPOCH,
    );
    assert!(
        partial
            .units()
            .iter()
            .all(|u| u.outcome == Outcome::Cancelled
                && check(u, Requirement::NoActiveWriter).state == Q::NotEvaluated)
    );
    assert_eq!(s.totals(&p, &|| false).unwrap(), before);
    assert_eq!(inv.calls.load(Ordering::Relaxed), 1);
}

#[test]
fn q7a_13_usage_limit_preserves_each_material_kind() {
    use process::Use;
    let f = Fixture::new();
    let p = f.plan(&Locations::default());
    let mut u = run(&request(&p), &f, &Inventory::default());
    let start = process::Start::Epoch { secs: 2, micros: 3 };
    let mut resource = ResourceUse {
        holder: process::Holder::Pinned { pid: 1, start },
        object: filesystem::object(&f.dirs[Path::new("/project/target")].meta),
        usage: Use::ReadDescriptor,
    };
    for pid in 1..=80 {
        resource.holder = process::Holder::Pinned { pid, start };
        u.record_use(resource.clone());
    }
    for usage in [
        Use::WritableDescriptor,
        Use::WritableMappingUnresolved,
        Use::WorkingDirectory,
    ] {
        resource.usage = usage;
        u.record_use(resource.clone());
    }
    assert_eq!(u.uses.len(), 64);
    assert_eq!(u.omitted_uses, 19);
    for usage in [
        Use::ReadDescriptor,
        Use::WritableDescriptor,
        Use::WritableMappingUnresolved,
        Use::WorkingDirectory,
    ] {
        assert!(u.uses.iter().any(|r| r.usage == usage));
    }
}

#[test]
fn q7a_07_12_mount_and_failed_binding_in_one_sample() {
    let mut f = Fixture::new();
    let p = f.plan(&Locations::default());
    let path = Path::new("/project/target/debug");
    let d = f.dirs.get_mut(path).unwrap();
    d.boundary = Some(true);
    d.partial = Some((Reason::Replaced, path.into()));
    let u = run(&request(&p), &f, &Inventory::default());
    for requirement in [
        Requirement::FilesystemBoundaryAbsent,
        Requirement::Policy(Precondition::IdentityRevalidated),
        Requirement::Policy(Precondition::ObservationComplete),
    ] {
        assert_eq!(check(&u, requirement).state, Q::Unsatisfied);
    }
}

fn context(
    vars: &[(&str, &str)],
    npm: Result<Option<&str>, crate::targets::ConfigError>,
) -> RegistryContext {
    use crate::targets::*;
    let r = resolve_observed(
        crate::platform::Platform::Darwin,
        "/home/fixture".into(),
        &|k| vars.iter().find(|v| v.0 == k).map(|v| v.1.into()),
        &|p, _| {
            if p.ends_with(".npmrc") {
                npm.map(|v| v.map_or_else(ConfigRead::absent, |s| ConfigRead::present(s.into())))
            } else {
                Ok(ConfigRead::absent())
            }
        },
        None,
        &|| false,
    );
    RegistryContext::from(&r)
}

#[test]
fn registry_provenance_and_historical_fallback() {
    use crate::targets::{ConfigError as E, Source as S};
    let mut f = Fixture::new();
    let original = context(&[], Ok(None));
    let mut tool = original.clone();
    tool.locations
        .targets
        .iter_mut()
        .find(|t| t.0 == "pkg.npm")
        .unwrap()
        .2 = S::Tool;
    let test = |f: &mut Fixture, old, new| {
        let p = f.plan_context(old);
        f.registry = Some(new);
        run(&request(&p), f, &Inventory::default())
    };
    let secret = "SYNTHETIC_SENTINEL_7AR1";
    let other = context(
        &[],
        Ok(Some(&format!("//fixture/:_authToken={secret}\ncolor=true"))),
    );
    assert!(!format!("{other:?}").contains(secret));
    let u = test(&mut f, original.clone(), other);
    assert_eq!(u.registry, RegistryStatus::Equivalent);
    assert!(!format!("{u:?}").contains(secret));
    for (old, new) in [
        (original.clone(), context(&[], Ok(Some("cache=~/.npm")))),
        (
            context(&[("NPM_CONFIG_CACHE", "/same")], Ok(None)),
            context(&[("npm_config_cache", "/same")], Ok(None)),
        ),
        (original.clone(), context(&[("GOENV", "off")], Ok(None))),
        (
            original.clone(),
            context(
                &[("npm_config_userconfig", "/home/fixture/.npmrc")],
                Ok(None),
            ),
        ),
    ] {
        let u = test(&mut f, old, new);
        assert_eq!(u.registry, RegistryStatus::Changed);
        assert!(u.needs_new_plan);
        assert_eq!(u.outcome, Outcome::Blocked);
    }
    for (old, why) in [
        (tool, Reason::ToolContext),
        (
            context(&[], Err(E::Inaccessible)),
            Reason::ConfigInaccessible,
        ),
        (context(&[], Err(E::Changed)), Reason::ConfigChanged),
        (context(&[], Err(E::Dangling)), Reason::ConfigBinding),
        (context(&[], Err(E::InvalidUtf8)), Reason::ConfigRejected),
        (context(&[], Err(E::TooLarge)), Reason::ConfigRejected),
        (
            context(&[], Ok(Some("cache=${HOME}/cache"))),
            Reason::ConfigRejected,
        ),
        (
            context(&[], Ok(Some("store-dir=relative"))),
            Reason::ConfigRejected,
        ),
        (context(&[], Ok(Some("cache"))), Reason::ConfigRejected),
    ] {
        let u = test(&mut f, old, original.clone());
        assert_eq!(u.registry, RegistryStatus::Incomplete);
        assert_eq!(u.outcome, Outcome::Insufficient);
        assert!(u.findings.iter().any(|v| v.reason == why));
    }
}

#[test]
fn registry_gap_keeps_drift_protection_and_mount_evidence() {
    let mut f = Fixture::new();
    let p = f.plan_context(context(&[], Ok(None)));
    f.registry = Some(context(
        &[
            ("CODEX_HOME", "/project/target/debug"),
            ("GOCACHE", "/other"),
        ],
        Err(crate::targets::ConfigError::Inaccessible),
    ));
    let m = *f.file();
    f.dirs
        .get_mut(Path::new("/project/target/debug"))
        .unwrap()
        .children
        .insert(b"auth.json".to_vec(), m);
    f.mounts
        .insert("/project/target/mount".into(), MountKey::fsid([1, 2]));
    let u = run(&request(&p), &f, &Inventory::default());
    assert_eq!(u.registry, RegistryStatus::Changed);
    assert_eq!(u.outcome, Outcome::Blocked);
    for reason in [
        Reason::ConfigInaccessible,
        Reason::PolicyChanged,
        Reason::ProtectedDescendant,
        Reason::Boundary,
        Reason::Added,
    ] {
        assert!(
            u.findings.iter().any(|v| v.reason == reason),
            "{reason:?} {:?}",
            u.findings
        );
    }
}

// The reference builder materializes the entire fixture, including branches
// never read by qualification. Change tree insertion order to renumber nodes.
impl Fixture {
    fn forest(
        &self,
        trees: &[&str],
        requests: &[(&str, RootStatus, &str)],
        excluded: &[&str],
    ) -> Arc<Plan<'static>> {
        let mut b = ScanBuilder::new();
        let mut ids = BTreeMap::new();
        for tree in trees {
            let p = PathBuf::from(tree);
            let id = b
                .add_tree(tree.as_bytes(), &self.dirs[&p].meta, NodeState::Scanned)
                .unwrap();
            ids.insert(p.clone(), id);
            let mut stack = vec![(p, id)];
            while let Some((p, parent)) = stack.pop() {
                let children = &self.dirs[&p].children;
                let path = |name: &[u8]| p.join(std::ffi::OsStr::from_bytes(name));
                let first = b
                    .add_children(
                        parent,
                        children.iter().map(|(name, m)| ChildSpec {
                            name,
                            meta: Some(m),
                            kind: m.kind,
                            state: if excluded.iter().any(|x| path(name) == Path::new(x)) {
                                NodeState::Excluded
                            } else {
                                NodeState::Scanned
                            },
                        }),
                    )
                    .unwrap();
                for (i, (name, m)) in children.iter().enumerate() {
                    let id = NodeId::from_index(first.index() + i);
                    if b.state(id) != NodeState::Excluded {
                        ids.insert(path(name), id);
                        if m.kind == Kind::Dir {
                            stack.push((path(name), id));
                        }
                    }
                }
            }
        }
        let roots = requests
            .iter()
            .map(|&(path, status, entry)| RootRecord {
                requested: path.into(),
                path: Some(path.into()),
                status,
                node: ids.get(Path::new(entry)).copied(),
                issue: None,
            })
            .collect();
        let scan = Arc::new(b.finish(
            roots,
            crate::storage::ScanInfo {
                exclude: excluded.iter().map(|s| s.to_string()).collect(),
                ..Default::default()
            },
        ));
        let labels = classify_registry(
            &scan,
            Arc::new(synthetic(self.locations.clone().unwrap_or_default())),
            0,
            &|| false,
        )
        .unwrap();
        Arc::new(Plan::build_shared(scan, &labels, &|| false).unwrap())
    }

    fn outer(&mut self, gap: bool) -> &'static str {
        let project = &self.dirs[Path::new("/project")];
        let mut outer = project.clone();
        outer.meta.ino = 70;
        outer.children.clear();
        let mut rep = project.meta;
        if gap {
            rep.ino = 71;
        }
        outer.children.insert(b"slot".to_vec(), rep);
        self.dirs.insert("/outer".into(), outer);
        let alias = if gap {
            "/outer/slot/gap/project"
        } else {
            "/outer/slot"
        };
        self.dirs
            .insert(alias.into(), self.dirs[Path::new("/project")].clone());
        alias
    }
}

// Independent differential oracle. Resolve providers by absolute stored
// bytes and strong allocation identity in the *full* forest. Compare the
// complete typed values after translating from the smaller arena.
pub(super) fn check_replay(
    full: &crate::storage::ScanResult,
    reviewed: &crate::plan::Observation,
    live: &crate::storage::ScanResult,
    effective: &crate::classify::Effective,
    assessment: &crate::policy::Assessment,
) {
    use crate::{
        classify::Via,
        policy::{Reason as R, Role},
    };
    let translate = |id| {
        let n = live.node(id);
        let old = full
            .entry_points()
            .find(n.path().as_os_str().as_bytes())
            .unwrap();
        assert_eq!(full.node(old).kind(), n.kind());
        assert_eq!(full.node(old).object_id(), n.object_id());
        assert!(!n.object_id().unwrap().weak());
        old
    };
    let rules: Vec<_> = effective
        .primary
        .iter()
        .chain(&effective.also)
        .copied()
        .map(|mut item| {
            if let Via::Inherited { from, .. } = &mut item.via {
                *from = translate(*from);
            }
            item
        })
        .collect();
    assert_eq!(reviewed.evidence, rules);
    let mut old = reviewed.assessment.clone();
    let mut new = assessment.clone();
    new.node = translate(new.node);
    for applied in &mut new.applied {
        if let Role::Inherited { from } = &mut applied.role {
            *from = translate(*from);
        }
    }
    for reason in &mut new.reasons {
        if let R::Inherited { from, .. } = reason {
            *from = translate(*from);
        }
    }
    for a in [&mut old, &mut new] {
        a.reasons.retain(|r| *r != R::SharedAllocations);
    }
    assert_eq!(old, new);
}

fn protection(u: &Unit) -> Q {
    check(u, Requirement::Policy(Precondition::NoProtectedDescendants)).state
}

const ALIAS: &str = "/alternate";
const UNIT: &str = "/project/target";
const DEBUG: &str = "/project/target/debug";

fn rebound_fixture() -> Fixture {
    let mut f = Fixture::new();
    let mut separate = f.dirs[Path::new("/project")].clone();
    separate.meta.ino = 120;
    separate.children.clear();
    f.dirs.insert(ALIAS.into(), separate);
    f
}

fn rebound_plan(f: &Fixture) -> Arc<Plan<'static>> {
    f.forest(
        &["/project", ALIAS],
        &[
            ("/project", RootStatus::Scanned, "/project"),
            (ALIAS, RootStatus::Scanned, ALIAS),
        ],
        &[],
    )
}

fn finding(unit: &Unit, origin: Origin, reason: Reason) -> &Finding {
    unit.findings
        .iter()
        .find(|f| f.origin == origin && f.reason == reason)
        .unwrap_or_else(|| panic!("missing {origin:?} / {reason:?}: {:?}", unit.findings))
}

fn competing(unit: &Unit) {
    finding(unit, Origin::RootContext, Reason::CompetingObservation);
    assert_eq!(unit.root_context.status, RootContextStatus::Changed);
    assert_ne!(protection(unit), Q::Satisfied);
    assert!(unit.needs_new_plan);
}

#[test]
fn r2a_protection_survives_rebinding() {
    for (bindings, registry_and_namespace_gap) in [
        ([Ok(UNIT), Ok(DEBUG)], false),
        ([Ok(DEBUG), Ok(UNIT)], false),
        ([Ok(UNIT), Ok(UNIT)], false),
        ([Ok(UNIT), Err(Reason::RootUnresolved)], false),
        ([Ok(UNIT), Ok(DEBUG)], true),
    ] {
        let mut f = rebound_fixture();
        f.locations = Some(Locations {
            platform: Some(crate::platform::Platform::Darwin),
            home: b"/fixture".to_vec(),
            targets: vec![(
                "ai.codex.home",
                b"/alternate/debug".to_vec(),
                crate::targets::Source::Env,
            )],
        });
        let meta = *f.file();
        f.dirs
            .get_mut(Path::new(DEBUG))
            .unwrap()
            .children
            .insert(b"auth.json".to_vec(), meta);
        let plan = rebound_plan(&f);
        f.alias_bindings = bindings.clone();
        if registry_and_namespace_gap {
            f.registry = Some(RegistryContext::from(Locations::default()));
            f.dirs.get_mut(Path::new(DEBUG)).unwrap().partial =
                Some((Reason::IncompleteWalk, DEBUG.into()));
            f.mounts
                .insert("/alternate/new-mount".into(), MountKey::fsid([1, 1]));
        }
        let u = run(&request(&plan), &f, &Inventory::default());
        assert_eq!(f.alias_calls.load(Ordering::Relaxed), 2);
        competing(&u);
        let protected = check(
            &u,
            Requirement::Policy(Precondition::NoProtectedDescendants),
        );
        assert_eq!(protected.state, Q::Unsatisfied, "{bindings:?}: {u:?}");
        assert_eq!(protected.reason, Reason::ProtectedDescendant);
        assert_eq!(
            finding(&u, Origin::Replay, Reason::ProtectedDescendant).count,
            1,
            "{bindings:?}"
        );
        if bindings[1].is_err() {
            finding(&u, Origin::RootContext, Reason::RootUnresolved);
        }
        if registry_and_namespace_gap {
            assert_eq!(u.registry, RegistryStatus::Incomplete);
            finding(&u, Origin::Registry, Reason::UnobservedContext);
            finding(&u, Origin::Listing, Reason::IncompleteWalk);
            finding(&u, Origin::InitialMounts, Reason::Boundary);
            assert_eq!(
                check(&u, Requirement::Policy(Precondition::ObservationComplete)).state,
                Q::Indeterminate
            );
            assert_eq!(
                check(&u, Requirement::FilesystemBoundaryAbsent).state,
                Q::Unsatisfied
            );
        }
    }
}

#[test]
fn r2a_mount_samples_follow_confirmed_scope() {
    for (bindings, first, last, expected) in [
        (
            [Ok(UNIT), Ok(UNIT)],
            "/alternate",
            "",
            Some(Origin::InitialMounts),
        ),
        (
            [Ok(DEBUG), Ok(DEBUG)],
            "",
            "/alternate/nested",
            Some(Origin::FinalMounts),
        ),
        (
            [Ok(UNIT), Ok(DEBUG)],
            "/alternate/only",
            "",
            Some(Origin::InitialMounts),
        ),
        (
            [Ok(UNIT), Err(Reason::RootUnresolved)],
            "/alternate/only",
            "",
            Some(Origin::InitialMounts),
        ),
        ([Ok(ALIAS), Ok(UNIT)], "/alternate/historical", "", None),
        ([Ok(UNIT), Ok(ALIAS)], "", "/alternate/later", None),
        (
            [Err(Reason::RootUnresolved), Ok(UNIT)],
            "",
            "/alternate/final",
            Some(Origin::FinalMounts),
        ),
        ([Ok(UNIT), Ok(UNIT)], "/alternate-sibling/mount", "", None),
        (
            [Ok("/project"), Ok("/project")],
            "/alternate/sibling/mount",
            "",
            None,
        ),
        (
            [Ok("/project"), Ok("/project")],
            "",
            "/alternate/target/child",
            Some(Origin::FinalMounts),
        ),
    ] {
        let mut f = rebound_fixture();
        let plan = rebound_plan(&f);
        f.alias_bindings = bindings.clone();
        let mut end = f.mounts.clone();
        if !first.is_empty() {
            f.mounts.insert(first.into(), MountKey::fsid([1, 1]));
        }
        if !last.is_empty() {
            end.insert(last.into(), MountKey::fsid([1, 1]));
        }
        f.next_mounts = Some(end);
        let u = run(&request(&plan), &f, &Inventory::default());
        assert_eq!(f.alias_calls.load(Ordering::Relaxed), 2);
        assert_eq!(f.mount_calls.load(Ordering::Relaxed), 2);
        competing(&u);
        let boundary = check(&u, Requirement::FilesystemBoundaryAbsent);
        if let Some(origin) = expected {
            assert_eq!(boundary.state, Q::Unsatisfied, "{bindings:?}: {u:?}");
            assert_eq!(boundary.reason, Reason::Boundary);
            let expected_path = if origin == Origin::InitialMounts {
                first
            } else {
                last
            };
            assert_eq!(
                finding(&u, origin, Reason::Boundary).path,
                Path::new(expected_path)
            );
        } else {
            assert!(
                !u.findings.iter().any(|f| f.reason == Reason::Boundary),
                "{u:?}"
            );
            let one_sided = bindings.contains(&Ok(ALIAS));
            assert_eq!(
                boundary.state,
                if one_sided {
                    Q::Indeterminate
                } else {
                    Q::Satisfied
                },
                "{u:?}"
            );
        }
    }
}

#[test]
fn r2a_enclosing_mount_changes_and_missing_samples() {
    for unavailable in [false, true] {
        let mut f = rebound_fixture();
        let plan = rebound_plan(&f);
        f.alias_bindings = [Ok("/project"), Ok("/project")];
        f.mounts.insert(ALIAS.into(), MountKey::fsid([1, 1]));
        let mut end = f.mounts.clone();
        end.insert(ALIAS.into(), MountKey::fsid([1, 2]));
        f.next_mounts = Some(end);
        if unavailable {
            f.final_unavailable = true;
            f.mounts
                .insert("/alternate/target/debug".into(), MountKey::fsid([1, 1]));
        }
        let u = run(&request(&plan), &f, &Inventory::default());
        competing(&u);
        let boundary = check(&u, Requirement::FilesystemBoundaryAbsent);
        if unavailable {
            finding(&u, Origin::FinalMounts, Reason::MountCoverage);
            finding(&u, Origin::InitialMounts, Reason::Boundary);
            assert_eq!(boundary.state, Q::Unsatisfied);
        } else {
            let change = finding(&u, Origin::MountComparison, Reason::MountChanged);
            assert_eq!(change.path, Path::new(ALIAS));
            assert_eq!(boundary.state, Q::Indeterminate);
            assert_eq!(boundary.reason, Reason::MountChanged);
            assert!(!u.findings.iter().any(|f| f.reason == Reason::Boundary));
        }
    }
}

#[test]
fn r2_forest_and_projection_agree() {
    use RootStatus::*;
    for reverse in [false, true] {
        let mut f = Fixture::new();
        let mut other = f.dirs[Path::new("/project")].clone();
        other.meta.ino = 99;
        other.children.clear();
        f.file().nlink = 2;
        f.file().allocated = 4096;
        other.children.insert(b"other".to_vec(), *f.file());
        f.dirs.insert("/other".into(), other);
        let mut records = [
            ("/other", Scanned, "/other"),
            ("/project", Scanned, "/project"),
            ("/project", Duplicate, "/project"),
            ("/project/target", Covered, "/project/target"),
            (
                "/project/target/debug/output",
                Covered,
                "/project/target/debug/output",
            ),
            ("/project/target", Duplicate, "/project/target"),
        ];
        let mut trees = ["/other", "/project"];
        if reverse {
            trees.reverse();
            records.reverse();
        }
        f.locations = Some(Locations {
            platform: Some(crate::platform::Platform::Darwin),
            home: b"/fixture".to_vec(),
            targets: vec![(
                "rust.cargo",
                b"/project".to_vec(),
                crate::targets::Source::Env,
            )],
        });
        let p = f.forest(&trees, &records, &[]);
        let reviewed = p
            .candidates()
            .iter()
            .find(|c| c.status() == Status::Potential)
            .unwrap()
            .single_observation()
            .unwrap();
        let labels =
            crate::classify::classify(p.scan(), f.locations.as_ref().unwrap(), 0, &|| false)
                .unwrap();
        let mut evidence = labels
            .effective(p.scan(), reviewed.assessment.node)
            .unwrap();
        let mut mapped = BTreeMap::from([(reviewed.assessment.node, reviewed.assessment.node)]);
        let from = reviewed
            .evidence
            .iter()
            .find_map(|e| match e.via {
                crate::classify::Via::Inherited { from, .. } => Some(from),
                _ => None,
            })
            .unwrap();
        mapped.insert(from, from);
        assert!(context::equivalent(
            reviewed,
            &evidence,
            &reviewed.assessment,
            &mapped
        ));
        for item in evidence.primary.iter_mut().chain(&mut evidence.also) {
            if let crate::classify::Via::Inherited { distance, .. } = &mut item.via {
                *distance += 1;
            }
        }
        assert!(!context::equivalent(
            reviewed,
            &evidence,
            &reviewed.assessment,
            &mapped
        ));
        let req = request(&p);
        let inv = Inventory::default();
        let before = p.all_potential();
        // A different tree owns the allocation's first attribution. The
        // advisory sharing reason may change without changing the unit.
        f.denied = Some("/other".into());
        for n in 0..3 {
            if n == 1 {
                f.dirs
                    .get_mut(Path::new("/other"))
                    .unwrap()
                    .children
                    .clear();
            }
            if n == 2 {
                f.dirs.remove(Path::new("/other"));
            }
            let u = run(&req, &f, &inv);
            assert_eq!(
                u.root_context.status,
                RootContextStatus::Equivalent,
                "{u:?}"
            );
            assert_eq!(u.root_context.relevant, 5);
            assert_eq!(u.root_context.absent, usize::from(n == 2));
            assert_eq!(u.root_context.projected_entries, 6);
            assert_eq!(protection(&u), Q::Satisfied);
            assert_eq!(u.outcome, Outcome::Insufficient);
        }
        assert_eq!(p.all_potential(), before);
    }
}

#[test]
fn r2_exact_and_unobserved_attachments() {
    use RootStatus::*;
    for gap in [false, true] {
        let mut f = Fixture::new();
        let alias = f.outer(gap);
        let p = f.forest(
            &["/project", "/outer"],
            &[
                ("/project", Scanned, "/project"),
                ("/outer", Scanned, "/outer"),
                (alias, Duplicate, "/project"),
            ],
            &["/outer/slot"],
        );
        let req = request(&p);
        let inv = Inventory::default();
        let u = run(&req, &f, &inv);
        assert_eq!(u.root_context.attachments, 1);
        assert_eq!(
            protection(&u),
            if gap { Q::Indeterminate } else { Q::Satisfied },
            "{u:?}"
        );
        assert_eq!(
            u.findings
                .iter()
                .any(|f| f.reason == Reason::AttachmentIncomplete),
            gap
        );
        // Changing the observed enclosing placeholder must invalidate the
        // attachment without suppressing protection through the bound alias.
        f.dirs
            .get_mut(Path::new("/outer"))
            .unwrap()
            .children
            .get_mut(b"slot".as_slice())
            .unwrap()
            .btime += 10;
        let changed = run(&req, &f, &inv);
        assert_ne!(protection(&changed), Q::Satisfied);
        assert!(
            changed
                .findings
                .iter()
                .any(|f| f.reason == Reason::Replaced)
        );
        // The live registry assigns a protected rule through only the alias.
        // No directory in the unrecorded gap is available to this observer.
        f.locations = Some(Locations {
            platform: Some(crate::platform::Platform::Darwin),
            home: b"/fixture".to_vec(),
            targets: vec![(
                "ai.codex.home",
                format!("{alias}/target/debug").into_bytes(),
                crate::targets::Source::Env,
            )],
        });
        let m = *f.file();
        f.dirs
            .get_mut(Path::new("/project/target/debug"))
            .unwrap()
            .children
            .insert(b"auth.json".to_vec(), m);
        let u = run(&req, &f, &inv);
        assert!(u.findings.iter().any(|f| f.reason == Reason::Replaced));
        assert_eq!(protection(&u), Q::Unsatisfied, "{u:?}");
        assert!(
            u.findings
                .iter()
                .any(|f| f.reason == Reason::ProtectedDescendant)
        );
    }
}

#[test]
fn r2_alias_drift_and_independent_gaps() {
    use RootStatus::*;
    let mut f = Fixture::new();
    let alias = Path::new("/cargo/registry/alias");
    f.dirs
        .insert(alias.into(), f.dirs[Path::new("/project")].clone());
    let p = f.forest(
        &["/project"],
        &[
            ("/project", Scanned, "/project"),
            (alias.to_str().unwrap(), Duplicate, "/project"),
        ],
        &[],
    );
    let req = request(&p);
    let inv = Inventory::default();
    f.next_mounts = Some(Mounts::from([
        ("/".into(), MountKey::fsid([1, 1])),
        (alias.join("target/debug"), MountKey::fsid([1, 2])),
    ]));
    let u = run(&req, &f, &inv);
    assert_eq!(
        check(&u, Requirement::FilesystemBoundaryAbsent).state,
        Q::Unsatisfied
    );
    f.next_mounts = None;
    f.locations = Some(Locations {
        platform: Some(crate::platform::Platform::Darwin),
        home: b"/fixture".to_vec(),
        targets: vec![(
            "rust.cargo",
            b"/cargo".to_vec(),
            crate::targets::Source::Env,
        )],
    });
    let opaque = f.forest(
        &["/project"],
        &[
            ("/project", Scanned, "/project"),
            (alias.to_str().unwrap(), Duplicate, "/project"),
        ],
        &[],
    );
    assert!(
        !opaque
            .candidates()
            .iter()
            .any(|c| c.status() == Status::Potential)
    );
    let u = run(&req, &f, &inv);
    assert!(u.needs_new_plan);
    assert_ne!(protection(&u), Q::Satisfied);
    f.dirs.get_mut(alias).unwrap().meta.btime = 0;
    f.locations = Some(Locations {
        platform: Some(crate::platform::Platform::Darwin),
        home: b"/different".to_vec(),
        targets: vec![],
    });
    let u = run(&req, &f, &inv);
    assert_eq!(u.registry, RegistryStatus::Changed);
    assert_eq!(u.root_context.status, RootContextStatus::Incomplete);
    assert!(u.needs_new_plan);
    f.dirs.get_mut(alias).unwrap().meta.btime = 400;
    f.registry = Some(RegistryContext::from(Locations::default()));
    let u = run(&req, &f, &inv);
    assert_eq!(u.registry, RegistryStatus::Incomplete);
    assert_eq!(u.root_context.status, RootContextStatus::Changed);
    assert_eq!(u.outcome, Outcome::Blocked);
    assert!(u.findings.iter().any(|f| f.reason == Reason::RootChanged));
    assert_eq!(protection(&u), Q::Indeterminate);
}

#[test]
fn r2_cancellation_and_competing_view() {
    use RootStatus::*;
    let mut f = Fixture::new();
    let mut other = f.dirs[Path::new("/project/target/debug")].clone();
    other.meta.ino = 100;
    f.dirs.insert("/other".into(), other);
    let mut parent = f.dirs[Path::new("/project")].clone();
    parent.meta.ino = 87;
    f.dirs.insert("/z".into(), parent);
    f.dirs
        .insert("/z/project".into(), f.dirs[Path::new("/project")].clone());
    let p = f.forest(
        &["/project", "/other"],
        &[
            ("/project", Scanned, "/project"),
            ("/other", Scanned, "/other"),
            ("/z/project", Duplicate, "/project"),
        ],
        &[],
    );
    let req = request(&p);
    let inv = Inventory::default();
    let polls = std::cell::Cell::new(0);
    let report = req.inspect_at(
        &f,
        &inv,
        &|| {
            polls.set(polls.get() + 1);
            polls.get() >= 4
        },
        &|_| {},
        SystemTime::UNIX_EPOCH,
    );
    assert_eq!(report.units()[0].outcome, Outcome::Cancelled);
    assert_eq!(inv.calls.load(Ordering::Relaxed), 0);
    // A change can enclose only an alternate spelling. Its parent is
    // outside the reviewed forest and cannot supply historical evidence.
    assert_eq!(protection(&run(&req, &f, &inv)), Q::Satisfied);
    f.dirs.get_mut(Path::new("/other")).unwrap().meta.ino = 87;
    let parent_conflict = run(&req, &f, &inv);
    assert!(
        parent_conflict
            .findings
            .iter()
            .any(|f| f.reason == Reason::CompetingObservation)
    );
    f.dirs.get_mut(Path::new("/other")).unwrap().meta.ino = 2;
    let u = run(&req, &f, &inv);
    assert!(
        u.findings
            .iter()
            .any(|f| f.reason == Reason::CompetingObservation)
    );
    assert_eq!(u.outcome, Outcome::Blocked);
    assert_eq!(protection(&u), Q::Indeterminate);
    // The unrelated spelling now reaches the reviewed unit. Replay under
    // that fresh binding can reveal positive evidence even during conflict.
    f.locations = Some(Locations {
        platform: Some(crate::platform::Platform::Darwin),
        home: b"/fixture".to_vec(),
        targets: vec![(
            "ai.codex.home",
            b"/other/debug".to_vec(),
            crate::targets::Source::Env,
        )],
    });
    let m = *f.file();
    f.dirs
        .get_mut(Path::new("/project/target/debug"))
        .unwrap()
        .children
        .insert(b"auth.json".to_vec(), m);
    let u = run(&req, &f, &inv);
    assert!(
        u.findings
            .iter()
            .any(|f| f.reason == Reason::CompetingObservation)
    );
    assert_eq!(protection(&u), Q::Unsatisfied, "{u:?}");
}

/// LINUX.3a: keys are opaque and compare by kind and value. A Linux stack
/// equal to another stack is the same key; no stack ever equals an fsid.
#[test]
fn mount_keys_compare_by_kind_and_value() {
    let a = MountKey::stack(vec![26, 40]);
    assert_eq!(a, MountKey::stack(vec![26, 40]));
    assert_ne!(a, MountKey::stack(vec![26]));
    assert_ne!(
        a,
        MountKey::stack(vec![40, 26]),
        "order is the stacking order"
    );
    assert_ne!(MountKey::stack(vec![1]), MountKey::fsid([1, 0]));
    assert_eq!(MountKey::fsid([1, 2]), MountKey::fsid([1, 2]));
    let mut keys = [
        MountKey::stack(vec![2]),
        MountKey::fsid([9, 9]),
        MountKey::stack(vec![1]),
    ];
    keys.sort();
    assert_eq!(keys[0], MountKey::fsid([9, 9]));
}

/// LINUX.3a: a stacked mount on an ancestor is an ordinary location (no
/// error, no boundary); a change of its stack between samples is a mount
/// change, and an empty table never stands for "no mounts".
#[test]
fn linux_mount_stacks_on_ancestors() {
    let stacked = || {
        Mounts::from([
            ("/".into(), MountKey::stack(vec![22])),
            ("/project".into(), MountKey::stack(vec![26, 40])),
        ])
    };
    let mut f = Fixture::new();
    let p = f.plan(&Locations::default());
    f.mounts = stacked();
    f.next_mounts = Some(stacked());
    let u = run(&request(&p), &f, &Inventory::default());
    assert_eq!(
        check(&u, Requirement::FilesystemBoundaryAbsent).state,
        Q::Satisfied,
        "{:?}",
        u.findings
    );
    assert!(!u.needs_new_plan);

    // Another mount stacked on the ancestor during inspection.
    let mut f = Fixture::new();
    let p = f.plan(&Locations::default());
    f.mounts = stacked();
    let mut changed = stacked();
    changed.insert("/project".into(), MountKey::stack(vec![26, 40, 41]));
    f.next_mounts = Some(changed);
    let u = run(&request(&p), &f, &Inventory::default());
    let c = check(&u, Requirement::FilesystemBoundaryAbsent);
    assert_ne!(c.state, Q::Satisfied);
    finding(&u, Origin::MountComparison, Reason::MountChanged);

    // An empty table is missing coverage.
    let mut f = Fixture::new();
    let p = f.plan(&Locations::default());
    f.mounts = Mounts::new();
    f.next_mounts = Some(stacked());
    let u = run(&request(&p), &f, &Inventory::default());
    assert_eq!(
        check(&u, Requirement::FilesystemBoundaryAbsent).state,
        Q::Indeterminate
    );
    finding(&u, Origin::InitialMounts, Reason::MountCoverage);
}

#[test]
fn independent_home_observations_preserve_gaps_and_confirmed_changes() {
    use crate::platform::Platform;
    use crate::targets::{ConfigRead, resolve_with_home};
    use RegistryStatus::{Changed, Equivalent, Incomplete};

    for platform in [Platform::Darwin, Platform::Linux] {
        let observe = |value: Option<&str>, npm: &str, desktop: &str| {
            let home = crate::Home::new(value.map(Into::into));
            let r = resolve_with_home(
                platform,
                home,
                &|key| match key {
                    "XDG_CACHE_HOME" => Some("/cache".into()),
                    "XDG_CONFIG_HOME" => Some("/cfg".into()),
                    "HOMEBREW_CACHE" => Some("/brew".into()),
                    "GOENV" => Some("off".into()),
                    key if key == npm => Some("/shared".into()),
                    _ => None,
                },
                &|path, _| {
                    assert!(path.is_absolute());

                    if path == Path::new("/cfg/user-dirs.dirs") {
                        // This absolute entry is disabled when HOME is known.
                        // Losing HOME alone cannot prove a settings change.
                        return Ok(ConfigRead::present(format!(
                            "XDG_DESKTOP_DIR=\"{desktop}\""
                        )));
                    }

                    assert!(value.is_some_and(|v| v.starts_with('/')));
                    Ok(ConfigRead::absent())
                },
                None,
                &|| false,
            );
            RegistryContext::from(&r)
        };

        let mut f = Fixture::new();

        let mut check = |before, after, expected, gap| {
            let plan = f.plan_context(before);
            f.registry = Some(after);
            let u = run(&request(&plan), &f, &Inventory::default());
            assert_eq!(u.registry, expected, "{platform:?} {:?}", u.findings);
            assert_eq!(
                u.findings.iter().any(|v| v.reason == Reason::Environment),
                gap
            );
            assert_eq!(
                u.findings.iter().any(|v| v.reason == Reason::PolicyChanged),
                expected == Changed
            );
            if expected == Changed {
                assert!(u.needs_new_plan);
            }
        };

        let valid = observe(Some("/home/a"), "NPM_CONFIG_CACHE", "/home/a");

        if platform == Platform::Linux {
            check(
                valid.clone(),
                observe(None, "NPM_CONFIG_CACHE", "/other"),
                Changed,
                true,
            );
        }

        check(valid.clone(), valid.clone(), Equivalent, false);
        check(
            valid.clone(),
            observe(Some("/home/b"), "NPM_CONFIG_CACHE", "/home/a"),
            Changed,
            false,
        );
        for value in [None, Some(""), Some("relative")] {
            let absent = observe(value, "NPM_CONFIG_CACHE", "/home/a");
            check(absent.clone(), valid.clone(), Incomplete, true);
            check(valid.clone(), absent.clone(), Incomplete, true);
            check(absent.clone(), absent, Incomplete, true);
            // Even a different variable winning at the same path is a
            // confirmed contradiction, independent of missing HOME.
            check(
                valid.clone(),
                observe(value, "npm_config_cache", "/home/a"),
                Changed,
                true,
            );
        }
    }
}

#[test]
fn each_candidate_gets_its_own_home_observation() {
    let mut f = Fixture::new();

    for (p, mut directory) in f.dirs.clone() {
        directory.meta.ino += 100;

        for meta in directory.children.values_mut() {
            meta.ino += 100;
        }

        f.dirs.insert(
            Path::new("/other").join(p.strip_prefix("/project").unwrap()),
            directory,
        );
    }

    let roots = ["/project", "/other"];
    let plan = f.forest(&roots, &roots.map(|p| (p, RootStatus::Scanned, p)), &[]);
    let mut second = synthetic(Locations::default());
    second.locations.home.clear();
    f.next_registry = Some(second);
    let report = request(&plan).inspect_at(
        &f,
        &Inventory::default(),
        &|| false,
        &|_| {},
        SystemTime::UNIX_EPOCH,
    );
    assert_eq!(f.registry_calls.load(Ordering::Relaxed), 2);
    assert_eq!(report.units[0].registry, RegistryStatus::Equivalent);
    assert_eq!(report.units[1].registry, RegistryStatus::Incomplete);
}

#[test]
fn missing_home_does_not_hide_a_lost_protected_location() {
    let mut f = Fixture::new();
    let plan = f.plan(&Locations {
        home: b"/project/target/debug".to_vec(),
        ..Default::default()
    });
    let mut current = synthetic(Locations::default());
    current.locations.home.clear();
    f.registry = Some(current);
    // The file appears after selection. Both registries have zero targets,
    // but only the original HOME identifies it as protected configuration.
    let mut added = *f.file();
    added.ino = 31;
    f.dirs
        .get_mut(Path::new("/project/target/debug"))
        .unwrap()
        .children
        .insert(b".claude.json".to_vec(), added);
    let u = run(&request(&plan), &f, &Inventory::default());
    assert_eq!(u.registry, RegistryStatus::Incomplete);
    assert!(
        u.findings
            .iter()
            .any(|v| v.reason == Reason::ProtectedDescendant),
        "{:?}",
        u.findings
    );
}
