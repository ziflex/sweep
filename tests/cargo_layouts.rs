//! Opt-in metadata replay of fixed, generated Cargo layouts. No project arguments.
//! The supervisor owns the disposable filesystem. This test only reads metadata.
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;
use sweep::{
    classify::{RegistryContext, classify_registry},
    plan::{Plan, QualificationState as Q, Requirement, Status},
    platform::{Kind, Meta},
    policy::Precondition,
    qualify::{
        Coverage, Directory, FileObserver, Index, MountKey, Mounts, Outcome, ProcessObserver,
        Reason, RegistryStatus, Request, ResourceUse, Source, process::Use,
    },
    storage::{AllocId, ChildSpec, NodeId, RootRecord, RootStatus, ScanBuilder, State},
    targets::{ConfigRead, resolve_observed},
};

fn metadata(path: &Path) -> Meta {
    fields(path.symlink_metadata().unwrap())
}

fn fields(m: fs::Metadata) -> Meta {
    assert!(m.is_file() || m.is_dir());
    let created = m.created().unwrap().duration_since(UNIX_EPOCH).unwrap();
    assert!(!created.is_zero());
    Meta {
        kind: if m.is_dir() { Kind::Dir } else { Kind::File },
        mode: (m.mode() & 0o7777) as u16,
        mode_missing: false,
        dev: m.dev(),
        ino: m.ino(),
        nlink: m.nlink().try_into().unwrap(),
        size: m.size(),
        allocated: m.blocks() * 512,
        mtime: m.mtime() * 1_000_000_000 + m.mtime_nsec(),
        ctime: m.ctime() * 1_000_000_000 + m.ctime_nsec(),
        atime: m.atime() * 1_000_000_000 + m.atime_nsec(),
        btime: created.as_nanos().try_into().unwrap(),
        epoch_birth: false,
        mount_point: false, // Injected single-volume context throughout this replay.
    }
}

fn key(m: Meta) -> AllocId {
    AllocId {
        dev: m.dev,
        ino: m.ino,
        btime: m.btime,
    }
}

// Resolve the same synthetic inputs afresh for each pass. No host settings
// or reviewed answers are available to the live observer.
fn registry(stop: &dyn Fn() -> bool) -> RegistryContext {
    let resolved = resolve_observed(
        sweep::platform::Platform::Darwin,
        "/lab/home".into(),
        &|_| None,
        &|_, _| Ok(ConfigRead::absent()),
        None,
        stop,
    );
    RegistryContext::from(&resolved)
}

#[derive(Clone, Default)]
struct Replay {
    dirs: BTreeMap<PathBuf, Directory>,
    missing_context: bool,
    usage: Option<(AllocId, Use)>,
    denied: bool,
}

impl Replay {
    fn capture(root: &Path) -> Self {
        let mut replay = Self::default();
        let mut stack = vec![root.to_owned()];
        while let Some(path) = stack.pop() {
            let mut children = BTreeMap::new();
            for entry in fs::read_dir(&path).unwrap() {
                let entry = entry.unwrap();
                let m = metadata(&entry.path());
                if m.kind == Kind::Dir {
                    stack.push(entry.path());
                }
                children.insert(entry.file_name().as_bytes().to_vec(), m);
            }
            replay.dirs.insert(
                path.clone(),
                Directory {
                    meta: metadata(&path),
                    children,
                    boundary: Some(false),
                    partial: None,
                },
            );
        }
        replay
    }

    fn plan(&self, root: &Path) -> Arc<Plan<'static>> {
        let mut b = ScanBuilder::new();
        let tree = b
            .add_tree(
                root.as_os_str().as_bytes(),
                &self.dirs[root].meta,
                State::Scanned,
            )
            .unwrap();
        let mut stack = vec![(root.to_owned(), tree)];
        while let Some((path, id)) = stack.pop() {
            let entries = &self.dirs[&path].children;
            let first = b
                .add_children(
                    id,
                    entries.iter().map(|(name, m)| ChildSpec {
                        name,
                        kind: m.kind,
                        meta: Some(m),
                        state: State::Scanned,
                    }),
                )
                .unwrap();
            for (i, (name, m)) in entries.iter().enumerate() {
                if m.kind == Kind::Dir {
                    stack.push((
                        path.join(std::ffi::OsStr::from_bytes(name)),
                        NodeId::from_index(first.index() + i),
                    ));
                }
            }
        }
        let scan = Arc::new(b.finish(
            vec![RootRecord {
                requested: root.to_owned(),
                path: Some(root.to_owned()),
                node: Some(tree),
                status: RootStatus::Scanned,
                issue: None,
            }],
            Default::default(),
        ));
        let labels = classify_registry(&scan, Arc::new(registry(&|| false)), 0, &|| false).unwrap();
        Arc::new(Plan::build_shared(scan, &labels, &|| false).unwrap())
    }
}

// Two captures allow genuine metadata comparison. Mounts, registry equivalence
// and process associations are controls, never observations of the host.
impl FileObserver for Replay {
    fn mounts(&self) -> Result<Mounts, i32> {
        Ok(Mounts::from([("/".into(), MountKey::fsid([1, 1]))]))
    }
    fn live_registry(&self, stop: &dyn Fn() -> bool) -> Option<RegistryContext> {
        (!self.missing_context).then(|| registry(stop))
    }
    fn directory(
        &self,
        path: &Path,
        anchors: &[(PathBuf, AllocId)],
        _: Option<usize>,
        _: bool,
        _: &dyn Fn() -> bool,
    ) -> Result<Directory, Reason> {
        for (p, id) in anchors {
            if key(self.dirs.get(p).ok_or(Reason::Missing)?.meta) != *id {
                return Err(Reason::Replaced);
            }
        }
        self.dirs.get(path).cloned().ok_or(Reason::Missing)
    }
}

impl ProcessObserver for Replay {
    fn observe(
        &self,
        index: &Index,
        _: &dyn Fn() -> bool,
        found: &mut dyn FnMut(usize, ResourceUse),
    ) -> Coverage {
        if let Some((object, usage)) = self.usage {
            found(
                index[&object][0],
                ResourceUse {
                    holder: sweep::qualify::process::Holder::Pinned {
                        pid: 42,
                        start: sweep::qualify::process::Start::Epoch { secs: 1, micros: 0 },
                    },
                    object: if usage == Use::WeakAssociation {
                        AllocId { btime: 0, ..object }
                    } else {
                        object
                    },
                    usage,
                },
            );
        }
        Coverage {
            listed: 2,
            identified: if self.denied { 1 } else { 2 },
            denied: usize::from(self.denied),
            ..Coverage::default()
        }
    }
}

fn controls(request: &Request, stable: &Replay, target: &Path) {
    let inspect = |r: &Replay| request.inspect(r, r, &|| false, &|_| {});
    let dir = target.join("debug");
    let name = b"liblab.d".as_slice();
    let file = stable.dirs[&dir].children[name];
    let mut partial = stable.clone();
    partial.denied = true;
    let report = inspect(&partial);
    assert!(report.coverage().partial());
    assert_eq!(report.units()[0].outcome, Outcome::Insufficient);
    for (usage, expected, writer_state) in [
        (Use::WritableDescriptor, Outcome::Blocked, Q::Unsatisfied),
        (Use::ReadDescriptor, Outcome::Blocked, Q::Indeterminate),
        (Use::WorkingDirectory, Outcome::Blocked, Q::Indeterminate),
        (Use::SharedWritableMapping, Outcome::Blocked, Q::Unsatisfied),
        (
            Use::WritableMappingUnresolved,
            Outcome::Blocked,
            Q::Indeterminate,
        ),
        (
            Use::WeakAssociation,
            Outcome::Insufficient,
            Q::Indeterminate,
        ),
    ] {
        // Keep a real fixture reader live for that row. Even here the process
        // report is injected, since no host process inventory runs in this lab.
        let reader =
            (usage == Use::ReadDescriptor).then(|| fs::File::open(dir.join("liblab.d")).unwrap());
        if let Some(fd) = &reader {
            assert_eq!(key(fields(fd.metadata().unwrap())), key(file));
        }
        let object = if usage == Use::WorkingDirectory {
            stable.dirs[&dir].meta
        } else {
            file
        };
        partial.usage = Some((key(object), usage));
        let report = inspect(&partial);
        let unit = &report.units()[0];
        assert_eq!(unit.outcome, expected);
        let writer = unit
            .checks
            .iter()
            .find(|c| c.requirement == Requirement::NoActiveWriter)
            .unwrap();
        assert_eq!(writer.state, writer_state);
    }
    let mut gap = stable.clone();
    gap.missing_context = true;
    let report = inspect(&gap);
    let unit = &report.units()[0];
    assert_eq!(unit.registry, RegistryStatus::Incomplete);
    assert!(
        unit.findings
            .iter()
            .any(|f| f.reason == Reason::UnobservedContext)
    );
    assert!(unit.checks.iter().any(|c| c.requirement
        == Requirement::Policy(Precondition::NoProtectedDescendants)
        && c.state == Q::Indeterminate));
    for reason in [
        Reason::Added,
        Reason::Missing,
        Reason::Replaced,
        Reason::LinksChanged,
        Reason::MetadataChanged,
    ] {
        let mut change = stable.clone();
        let members = &mut change.dirs.get_mut(&dir).unwrap().children;
        match reason {
            Reason::Added => {
                members.insert(b"new".to_vec(), file);
            }
            Reason::Missing => {
                members.remove(name);
            }
            Reason::Replaced => members.get_mut(name).unwrap().ino = u64::MAX,
            Reason::LinksChanged => members.get_mut(name).unwrap().nlink += 1,
            Reason::MetadataChanged => members.get_mut(name).unwrap().ctime += 1,
            _ => unreachable!(),
        }
        let report = inspect(&change);
        let unit = &report.units()[0];
        assert_eq!(unit.outcome, Outcome::Blocked);
        assert!(
            unit.findings.iter().any(|f| f.reason == reason),
            "{reason:?}"
        );
    }
    println!("injected process, registry and drift controls passed");
}

#[test]
#[ignore = "only via bash tests/cargo_layout_lab.sh in an isolated disposable container"]
fn cargo_layouts() {
    assert_eq!(std::env::var("SWEEP_LAYOUT_LAB").as_deref(), Ok("1"));
    assert_eq!(std::env::current_dir().unwrap(), Path::new("/lab"));
    for case in [
        "debug",
        "release",
        "both",
        "workspace",
        "alternate",
        "split",
        "notes",
        "modified",
        "external",
        "nested",
    ] {
        let root = Path::new("/lab/cases").join(case);
        let review = Replay::capture(&root);
        let plan = review.plan(&root);
        let mut selection = plan.selection();
        for c in plan
            .candidates()
            .iter()
            .filter(|c| c.status() == Status::Potential)
        {
            assert_eq!(c.path, root.join("target"));
            selection.select(&plan, c.id()).unwrap();
        }
        let totals = selection.totals(&plan, &|| false).unwrap();
        let output_root = root.join(if case == "alternate" {
            "other"
        } else {
            "target"
        });
        let top = &review.dirs[&output_root].children;
        // A deliberately narrow necessary shape for this comparison only.
        let shape = top.contains_key(b"CACHEDIR.TAG".as_slice())
            && top.contains_key(b".rustc_info.json".as_slice())
            && top.iter().all(|(name, m)| {
                matches!(
                    (name.as_slice(), m.kind),
                    (b"CACHEDIR.TAG" | b".rustc_info.json", Kind::File)
                        | (b"debug" | b"release", Kind::Dir)
                )
            });
        assert_eq!(shape, !matches!(case, "notes" | "nested" | "split"));
        println!(
            "{case} shape={shape} potential={} surviving={}",
            totals.units, totals.estimate.observed_surviving_allocations
        );
        let mut outside = vec![];
        for path in [
            Some(output_root),
            (case == "split").then(|| root.join("intermediate")),
        ]
        .into_iter()
        .flatten()
        {
            let output = path.file_name().unwrap().to_str().unwrap();
            let dir = &review.dirs[&path];
            let mut groups: HashMap<AllocId, Vec<u32>> = HashMap::new();
            for (_, d) in review.dirs.iter().filter(|(p, _)| p.starts_with(&path)) {
                for &m in d.children.values().filter(|m| m.kind == Kind::File) {
                    groups.entry(key(m)).or_default().push(m.nlink);
                }
            }
            let files = groups.values().map(Vec::len).sum::<usize>();
            let shared = groups.values().filter(|g| g.len() > 1).count();
            let mismatched: Vec<_> = groups
                .iter()
                .filter(|(id, counts)| {
                    let links = plan.scan().link_group(**id);
                    counts.iter().any(|&n| n as usize != counts.len())
                        || links.is_some_and(|g| {
                            g.paths as usize != counts.len() || g.nlink_min != g.nlink_max
                        })
                })
                .map(|(id, _)| *id)
                .collect();
            let gaps = mismatched.len();
            assert_eq!(gaps, usize::from(matches!(case, "split" | "external")));
            outside.extend(mismatched);
            if matches!(case, "debug" | "release" | "both" | "workspace") {
                assert!(shared > 0);
            }
            println!(
                "  {output} files={files} groups={} multi={shared} gaps={gaps} tag={} info={}",
                groups.len(),
                dir.children.contains_key(b"CACHEDIR.TAG".as_slice()),
                dir.children.contains_key(b".rustc_info.json".as_slice())
            );
        }
        if case == "split" {
            assert_eq!(outside[0], outside[1]);
        }
        assert_eq!(totals.units, usize::from(case != "alternate"));
        if totals.units == 0 {
            continue;
        }
        assert_eq!(
            totals.estimate.observed_surviving_allocations,
            u64::from(case == "external" || case == "split")
        );
        let request = Request::new(&plan, &selection, 1).unwrap();
        let fresh = Replay::capture(&root);
        let report = request.inspect(&fresh, &fresh, &|| false, &|_| {});
        let unit = &report.units()[0];
        assert_eq!(unit.outcome, Outcome::Insufficient);
        assert_eq!(unit.registry, RegistryStatus::Equivalent);
        assert_eq!(unit.checks.len(), 6);
        for c in &unit.checks {
            assert_eq!(
                c.state,
                if c.source == Source::ProcessInventory {
                    Q::Indeterminate
                } else {
                    Q::Satisfied
                }
            );
        }
        if case == "debug" {
            controls(&request, &fresh, &root.join("target"));
        }
    }
}
