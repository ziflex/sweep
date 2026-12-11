use super::*;
use crate::plan::QualificationState as Q;
use crate::{
    classify::{Locations, classify},
    platform::{Kind, Meta},
    storage::{ChildSpec, NodeId, RootRecord, RootStatus, ScanBuilder, State as NodeState},
};
use std::collections::BTreeMap;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Fixture {
    dirs: BTreeMap<PathBuf, Directory>,
    mounts: Mounts,
    next_mounts: Option<Mounts>,
    mount_calls: AtomicUsize,
    failed: Option<Reason>,
    changing: bool,
    locations: Option<Locations>,
}
impl Fixture {
    fn new() -> Self {
        let mut f = Self {
            dirs: BTreeMap::new(),
            mounts: Default::default(),
            next_mounts: None,
            mount_calls: AtomicUsize::new(0),
            failed: None,
            changing: false,
            locations: None,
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
        let c = classify(&scan, locs, 0, &|| false).unwrap();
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
    fn live_locations(&self, expected: &Locations, _: &dyn Fn() -> bool) -> Option<Locations> {
        Some(self.locations.clone().unwrap_or_else(|| expected.clone()))
    }
    fn mounts(&self) -> Result<Mounts, i32> {
        if self.mount_calls.fetch_add(1, Ordering::Relaxed) > 0
            && let Some(table) = &self.next_mounts
        {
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
                    pid: 42,
                    start: (20, 1),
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
            f.mounts.insert("/project/target/debug".into(), [1, 2]);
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
        ("/elsewhere", Q::Indeterminate, Reason::MountChanged),
        ("/project/target/debug", Q::Unsatisfied, Reason::Boundary),
    ] {
        let mut fixture = Fixture::new();
        let plan = fixture.plan(&Locations::default());
        fixture.next_mounts = Some(Mounts::from([(PathBuf::from(path), [1, 1])]));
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
