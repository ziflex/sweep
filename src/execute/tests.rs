use super::*;
use crate::platform::Meta;
use crate::storage::{ChildSpec, ScanBuilder, ScanInfo};

mod continuation;
mod temporary;

const TOP: AllocId = AllocId {
    dev: 1,
    ino: 99,
    btime: 1,
};

fn tree(kind: Kind, state: State, mount: bool) -> Arc<ScanResult> {
    let mut b = ScanBuilder::new();
    let dir = Meta {
        dev: 1,
        ino: 1,
        btime: 1,
        kind: Kind::Dir,
        mode: 0o755,
        ..Meta::default()
    };
    let file = Meta {
        ino: 3,
        kind: Kind::File,
        nlink: 2,
        ..dir
    };
    let extra = Meta {
        ino: 4,
        kind,
        mount_point: mount,
        ..dir
    };
    let root = b.add_tree(b"/fixture", &dir, State::Scanned).unwrap();
    b.root_parents.insert(root, [TOP].into());
    let sub = b
        .add_children(
            root,
            [
                ChildSpec {
                    name: b"dir",
                    kind: Kind::Dir,
                    meta: Some(&Meta { ino: 2, ..dir }),
                    state: State::Scanned,
                },
                ChildSpec {
                    name: b"z",
                    kind: Kind::File,
                    meta: Some(&file),
                    state: State::Scanned,
                },
            ],
        )
        .unwrap();
    b.add_children(
        sub,
        [
            ChildSpec {
                name: b"a",
                kind: Kind::File,
                meta: Some(&file),
                state: State::Scanned,
            },
            ChildSpec {
                name: b"b",
                kind,
                meta: Some(&extra),
                state,
            },
        ],
    )
    .unwrap();
    Arc::new(b.finish(vec![], ScanInfo::default()))
}

fn selection(scan: &ScanResult) -> Selection {
    Selection::capture(scan, 1, &[NodeId(1), NodeId(2), NodeId(3)].into())
}
fn ready() -> Request {
    let s = tree(Kind::Symlink, State::Scanned, false);
    Request::prepare(
        s.clone(),
        selection(&s),
        Protection::Darwin,
        &CancelToken::new(),
    )
    .unwrap()
}

#[test]
fn read_only_subtrees_preserve_home_checks_on_both_platforms() {
    check_split_protections(0o555, SpecialEvidence::None);
}

#[test]
fn socket_parents_preserve_home_checks_on_both_platforms() {
    check_split_protections(0o755, SpecialEvidence::Socket);
}

fn check_split_protections(mode: u16, evidence: SpecialEvidence) {
    fn child<'a>(name: &'a [u8], meta: &'a Meta) -> ChildSpec<'a> {
        ChildSpec {
            name,
            kind: meta.kind,
            meta: Some(meta),
            state: State::Scanned,
        }
    }

    let mut b = ScanBuilder::new();
    let dir = Meta {
        dev: 1,
        ino: 1,
        btime: 1,
        kind: Kind::Dir,
        mode: 0o755,
        ..Meta::default()
    };
    let root = b.add_tree(b"/build", &dir, State::Scanned).unwrap();
    b.root_parents.insert(root, [TOP].into());
    let parent = Meta {
        ino: 2,
        mode,
        ..dir
    };
    let empty = Meta {
        ino: 3,
        mode: 0o555,
        ..dir
    };
    let file = Meta {
        ino: 4,
        kind: Kind::File,
        mode: 0o444,
        nlink: 1,
        ..dir
    };
    let missing = Meta {
        ino: 5,
        mode: 0,
        mode_missing: true,
        ..dir
    };
    let archive = b
        .add_children(
            root,
            [
                child(b"archive", &parent),
                child(b"empty", &empty),
                child(b"file", &file),
                child(b"unknown", &missing),
            ],
        )
        .unwrap();
    let mut leaf = Meta { ino: 6, ..file };

    if evidence == SpecialEvidence::Socket {
        leaf.kind = Kind::Other;
    }

    let kept = b.add_children(archive, [child(b"kept", &leaf)]).unwrap();
    b.record_special(kept, evidence);
    let other = b
        .add_children(NodeId(4), [child(b"other", &Meta { ino: 7, ..file })])
        .unwrap();
    let scan = Arc::new(b.finish(vec![], ScanInfo::default()));
    let cancel = CancelToken::new();

    for protection in [Protection::Darwin, Protection::Linux] {
        let marks = Selection::capture(&scan, 1, &[root, kept].into());
        let Preparation::Blocked(blocked) =
            Request::prepare_with(scan.clone(), marks, protection, &cancel, |_| {}).unwrap()
        else {
            panic!("retained subtree approved")
        };
        assert_eq!(blocked.groups.len(), 1);
        assert!(blocked.groups[0].split);
        let group = &blocked.groups[0];
        let cause = &group.findings[0];

        if evidence == SpecialEvidence::Socket {
            assert_eq!((cause.node, cause.error), (kept, Error::Socket));
            assert_eq!(group.socket_parents, [archive]);
        } else {
            assert_eq!(
                (cause.node, cause.error),
                (archive, Error::ReadOnlyDirectory)
            );
            assert!(group.socket_parents.is_empty());
        }

        assert_eq!(blocked.remaining, [NodeId(2), NodeId(3), NodeId(4)].into());
        assert_eq!(blocked.remaining_roots, 3);

        let split = split_roots(&blocked.groups).collect();
        let marks = Selection::reduced(&scan, 2, &blocked.remaining, &split);
        let req = Request::prepare(scan.clone(), marks.clone(), protection, &cancel).unwrap();
        assert_eq!(req.order, [NodeId(2), NodeId(3), other, NodeId(4)]);
        assert_eq!(req.roots, [NodeId(2), NodeId(3), NodeId(4)]);
        assert_eq!(req.selected.split_roots, [root]);
        assert_eq!(
            req.protect_home(Path::new("/build/user"), TOP, &cancel),
            Err(Error::Protected)
        );
        let alias = scan.node(archive).object_id().unwrap();
        assert_eq!(
            req.protect_home(Path::new("/elsewhere"), alias, &cancel),
            Err(Error::Protected)
        );
        assert_eq!(
            req.protect_home(Path::new("/elsewhere"), TOP, &cancel),
            Ok(())
        );

        // The same ids without the split mark are another selection.
        let bare = Selection::capture(&scan, 2, &blocked.remaining);
        let mut fake = Fake::default();
        let r = run(
            AuthorizedRequest::fixture(req),
            &bare,
            &mut fake,
            &cancel,
            |_| {},
        );
        assert_eq!(r.stopped, Some((None, Error::Stale.into())));
        assert!(r.attempts().is_empty() && fake.trace.is_empty() && fake.roots.is_empty());

        // With the exact split selection, the original root is checked
        // before any sibling can acquire a step.
        let mut fake = Fake {
            reject_root: Some((root, Error::ProtectedAlias.into())),
            ..Fake::default()
        };
        let req = Request::prepare(scan.clone(), marks.clone(), protection, &cancel).unwrap();
        let r = run(
            AuthorizedRequest::fixture(req),
            &marks,
            &mut fake,
            &cancel,
            |_| {},
        );
        assert_eq!(r.stopped, Some((Some(root), Error::ProtectedAlias.into())));
        assert_eq!(fake.roots, [(root, 1)]);
        assert!(r.attempts().is_empty());

        let mut foreign = marks;
        foreign.split_roots.push(NodeId(scan.len() as u32));
        assert_eq!(
            Request::prepare(scan.clone(), foreign, protection, &cancel).unwrap_err(),
            Error::Stale
        );
    }
}

#[test]
fn exact_namespace_and_postorder() {
    let req = ready();
    assert_eq!(req.roots, [NodeId(1), NodeId(2)]);
    assert_eq!(req.selected.ids.len(), 3);
    assert_eq!(req.enter, [(0, NodeId(1))]);
    assert_eq!(req.order, [NodeId(3), NodeId(4), NodeId(1), NodeId(2)]);
    assert_eq!(
        req.scan.node(NodeId(2)).alloc_id(),
        req.scan.node(NodeId(3)).alloc_id()
    );
    assert_eq!(req.scan.node(NodeId(4)).kind(), Kind::Symlink);
}

#[test]
fn refuse_unreviewed_descendants_and_mounts() {
    for (kind, state, mount, reason) in [
        (Kind::Other, State::Scanned, false, Error::Unsupported),
        (Kind::Dir, State::Excluded, false, Error::Incomplete),
        (Kind::Dir, State::AlreadyVisited, false, Error::Incomplete),
        (Kind::Dir, State::NotScanned, false, Error::Incomplete),
        (Kind::Dir, State::Unreadable, false, Error::Incomplete),
        (Kind::Dir, State::OtherFs, false, Error::Boundary),
        (Kind::Dir, State::Scanned, true, Error::Boundary),
    ] {
        let s = tree(kind, state, mount);
        let result = Request::prepare_with(
            s.clone(),
            selection(&s),
            Protection::Darwin,
            &CancelToken::new(),
            |_| {},
        )
        .unwrap();
        let Preparation::Blocked(blocked) = result else {
            panic!("unreviewed descendant approved: {reason:?}")
        };
        // The folder is skipped with the hard link marked inside it.
        assert_eq!(blocked.groups.len(), 1, "{reason:?}");
        let group = &blocked.groups[0];
        assert_eq!(group.root, NodeId(1));
        let found: Vec<_> = group
            .findings
            .iter()
            .map(|f| (f.node, f.error, f.source))
            .collect();
        assert_eq!(found, [(NodeId(4), reason, CheckSource::Entry)]);
        assert_eq!(blocked.remaining, [NodeId(2)].into());
        assert_eq!(blocked.remaining_roots, 1);
    }
}

fn protected_tree(panic: bool) -> Arc<ScanResult> {
    let mut b = ScanBuilder::new();
    let dir = Meta {
        kind: Kind::Dir,
        mode: 0o755,
        dev: 1,
        ino: 1,
        btime: 1,
        ..Meta::default()
    };
    let root = b.add_tree(b"/private", &dir, State::Scanned).unwrap();
    b.root_parents.insert(root, [TOP].into());
    let var = b
        .add_children(
            root,
            [
                ChildSpec {
                    name: b"var",
                    kind: Kind::Dir,
                    meta: Some(&Meta { ino: 2, ..dir }),
                    state: State::Scanned,
                },
                ChildSpec {
                    name: b"x",
                    kind: Kind::Dir,
                    meta: Some(&Meta { ino: 3, ..dir }),
                    state: State::Scanned,
                },
            ],
        )
        .unwrap();
    let locked = b
        .add_children(
            var,
            [
                ChildSpec {
                    name: b"cache",
                    kind: Kind::Dir,
                    meta: Some(&Meta { ino: 4, ..dir }),
                    state: State::Scanned,
                },
                ChildSpec {
                    name: b"locked",
                    kind: Kind::Dir,
                    meta: Some(&Meta { ino: 5, ..dir }),
                    state: State::Unreadable,
                },
            ],
        )
        .unwrap();
    let locked = NodeId(locked.0 + 1);
    b.add_children(
        NodeId(var.0 + 1),
        [ChildSpec {
            name: b"file",
            kind: Kind::File,
            meta: Some(&Meta {
                kind: Kind::File,
                ino: 6,
                ..dir
            }),
            state: State::Scanned,
        }],
    )
    .unwrap();
    if panic {
        b.add_issue(
            locked,
            crate::storage::Issue {
                op: crate::storage::IssueOp::Readdir,
                err: crate::platform::FsError {
                    sys: SysOp::Internal,
                    class: ErrClass::Other,
                    errno: 0,
                },
                warning: false,
            },
        );
    }
    Arc::new(b.finish(vec![], ScanInfo::default()))
}

#[test]
fn protected_root_blocks_only_its_group_without_live_checks() {
    let scan = protected_tree(false);
    let path = |id: NodeId| scan.node(id).path();
    let [var, cache, locked, file] = [1, 3, 4, 5].map(NodeId);
    assert_eq!(path(var), Path::new("/private/var"));
    assert_eq!(path(cache), Path::new("/private/var/cache"));
    assert_eq!(path(locked), Path::new("/private/var/locked"));
    assert_eq!(path(file), Path::new("/private/x/file"));
    let marks = Selection::capture(&scan, 1, &[var, cache, file].into());
    let result = Request::prepare_with(
        scan.clone(),
        marks,
        Protection::Darwin,
        &CancelToken::new(),
        |_| {},
    )
    .unwrap();
    let Preparation::Blocked(blocked) = result else {
        panic!("protected folder approved")
    };
    // Only the protected root is reported. The unreadable folder inside it
    // and the nested mark need no separate entry and get no live check.
    assert_eq!(blocked.groups.len(), 1);
    assert_eq!(blocked.groups[0].root, var);
    let found: Vec<_> = blocked.groups[0]
        .findings
        .iter()
        .map(|f| (f.node, f.error, f.source, f.unchecked_contents))
        .collect();
    assert_eq!(found, [(var, Error::Protected, CheckSource::Entry, true)]);
    assert_eq!(blocked.remaining, [file].into());
    assert_eq!(blocked.remaining_roots, 1);

    // A provider panic below the protected root still refuses everything.
    let scan = protected_tree(true);
    let marks = Selection::capture(&scan, 1, &[var, cache, file].into());
    let result =
        Request::prepare_with(scan, marks, Protection::Darwin, &CancelToken::new(), |_| {});
    assert_eq!(result.unwrap_err(), Error::Internal.into());
}

#[test]
fn unknown_parent_identity_refuses_the_whole_request() {
    let build = |chain: bool| {
        let mut b = ScanBuilder::new();
        let dir = Meta {
            kind: Kind::Dir,
            mode: 0o755,
            dev: 1,
            ino: 1,
            btime: 1,
            ..Meta::default()
        };
        let root = b.add_tree(b"/fixture", &dir, State::Scanned).unwrap();
        b.root_parents.insert(root, [TOP].into());
        let file = b
            .add_children(
                root,
                [ChildSpec {
                    name: b"a",
                    kind: Kind::File,
                    meta: Some(&Meta {
                        kind: Kind::File,
                        ino: 2,
                        ..dir
                    }),
                    state: State::Scanned,
                }],
            )
            .unwrap();
        let other = b
            .add_tree(b"/other", &Meta { ino: 3, ..dir }, State::Scanned)
            .unwrap();
        if chain {
            let top = AllocId {
                dev: 1,
                ino: 9,
                btime: 1,
            };
            b.root_parents.insert(other, [top].into());
        }
        let scan = Arc::new(b.finish(vec![], ScanInfo::default()));
        let marks = Selection::capture(&scan, 1, &[file, other].into());
        Request::prepare_with(scan, marks, Protection::Darwin, &CancelToken::new(), |_| {})
    };
    // Without the directory above a marked tree root, no second spelling
    // of it can be recognized. Nothing may be split off.
    assert_eq!(
        build(false).unwrap_err(),
        InspectionFailure {
            source: CheckSource::Enclosing(None),
            error: Error::Incomplete,
        }
    );
    assert!(matches!(build(true), Ok(Preparation::Ready(_))));
}

#[test]
fn component_and_protection_boundaries() {
    for p in [
        "/",
        "/System/Volumes/Data",
        "/bin/sh",
        "/usr/bin",
        "/Users",
        "/Volumes",
        "/Library",
        "/usr/local",
        "/private/etc/x",
        "/private/var/db",
        "/Applications",
        "/tmp",
    ] {
        assert!(Protection::Darwin.protected(Path::new(p)), "{p}");
    }
    for p in [
        "/Users/u/Documents/f",
        "/Users/u/Downloads",
        "/Users/u/Desktop",
        "/Systematic",
        "/Library/Developer",
        "/usr/local/bin",
        "/Applications/example",
        "/private/tmp/x",
    ] {
        assert!(!Protection::Darwin.protected(Path::new(p)), "{p}");
    }
    for x in [b"".as_slice(), b".", b"..", b"a/b", b"/x", b"a\0b"] {
        assert!(!component(x));
    }
    assert!(component(b".\xff"));
}

#[test]
fn linux_protection_matrix() {
    for p in [
        // Containers: the entry itself.
        "/",
        "/home",
        "/media",
        "/mnt",
        "/opt",
        "/srv",
        "/tmp",
        "/usr/local",
        "/var/tmp",
        // Subtrees: the entry and every descendant.
        "/bin",
        "/bin/sh",
        "/boot/vmlinuz",
        "/dev/null",
        "/efi/EFI",
        "/etc",
        "/etc/passwd",
        "/etc/ssh/sshd_config",
        "/gnu/store/x",
        "/lib",
        "/lib/modules/6.1",
        "/lib32/x",
        "/lib64/ld-linux-x86-64.so.2",
        "/libx32/x",
        "/lost+found",
        "/lost+found/#12",
        "/nix/store/x-hello",
        "/proc/1",
        "/root",
        "/root/.cache/x",
        "/run/user/1000",
        "/sbin/init",
        "/snap/core/1",
        "/sys/kernel",
        // `/usr` and `/var` except one branch each, and their aliases.
        "/usr",
        "/usr/bin",
        "/usr/lib/x",
        "/usr/share/doc",
        "/usr/localx",
        "/var",
        "/var/lib/dpkg",
        "/var/log/syslog",
        "/var/run",
        "/var/lock",
        "/var/cache/apt",
        "/var/tmpx",
        // An ostree-style home below `/var` is protected (docs/execution.md).
        "/var/home/u/f",
    ] {
        assert!(Protection::Linux.protected(Path::new(p)), "{p}");
    }
    for p in [
        "/home/u",
        "/home/u/Downloads/f",
        "/media/u/disk/x",
        "/mnt/data",
        "/mnt/data/x",
        "/opt/tool",
        "/srv/www",
        "/tmp/x",
        "/tmp/a/b",
        "/usr/local/bin",
        "/usr/local/share/x",
        "/var/tmp/x",
        "/var/tmp/cache/y",
        "/data/x",
        // Component comparison, byte for byte: no prefix or case matches.
        "/etcetera",
        "/binary",
        "/libfoo",
        "/variable",
        "/usr2",
        "/ETC/passwd",
        "/Users/u/Library",
    ] {
        assert!(!Protection::Linux.protected(Path::new(p)), "{p}");
    }
}

/// D1: the macOS table was applied on Linux. It protects `/private/etc`
/// but only the `/etc` link itself, so it missed Linux system files.
#[test]
fn darwin_rules_never_judge_linux_paths() {
    for p in [
        "/etc/passwd",
        "/boot/vmlinuz",
        "/root/.ssh",
        "/var/lib/x",
        "/lib/x",
    ] {
        assert!(!Protection::Darwin.protected(Path::new(p)), "{p}");
        assert!(Protection::Linux.protected(Path::new(p)), "{p}");
    }
    for p in ["/private/etc/hosts", "/System/Library", "/Volumes"] {
        assert!(Protection::Darwin.protected(Path::new(p)), "{p}");
    }
    assert!(!Protection::Linux.protected(Path::new("/Volumes")));
}

/// A request keeps the policy it was prepared with, and that policy alone
/// decides the hard protections of its roots.
#[test]
fn requests_carry_the_policy_that_prepared_them() {
    let mut b = ScanBuilder::new();
    let dir = Meta {
        kind: Kind::Dir,
        mode: 0o755,
        dev: 1,
        ino: 1,
        btime: 1,
        ..Meta::default()
    };
    let root = b.add_tree(b"/etc", &dir, State::Scanned).unwrap();
    b.root_parents.insert(root, [TOP].into());
    let passwd = b
        .add_children(
            root,
            [ChildSpec {
                name: b"passwd",
                kind: Kind::File,
                meta: Some(&Meta {
                    kind: Kind::File,
                    ino: 2,
                    ..dir
                }),
                state: State::Scanned,
            }],
        )
        .unwrap();
    let scan = Arc::new(b.finish(vec![], ScanInfo::default()));
    let marks = Selection::capture(&scan, 1, &[passwd].into());
    let token = CancelToken::new();
    let darwin = Request::prepare(scan.clone(), marks.clone(), Protection::Darwin, &token).unwrap();
    assert_eq!(darwin.protection(), Protection::Darwin);
    let linux = Request::prepare_with(
        scan.clone(),
        marks.clone(),
        Protection::Linux,
        &token,
        |_| {},
    )
    .unwrap();
    let Preparation::Blocked(blocked) = linux else {
        panic!("/etc/passwd approved under the Linux policy")
    };
    assert_eq!(blocked.groups.len(), 1);
    assert_eq!(blocked.groups[0].findings[0].error, Error::Protected);
    // An eligible entry keeps the Linux policy in its request.
    let mut b = ScanBuilder::new();
    let root = b.add_tree(b"/srv", &dir, State::Scanned).unwrap();
    b.root_parents.insert(root, [TOP].into());
    let file = b
        .add_children(
            root,
            [ChildSpec {
                name: b"site",
                kind: Kind::File,
                meta: Some(&Meta {
                    kind: Kind::File,
                    ino: 2,
                    ..dir
                }),
                state: State::Scanned,
            }],
        )
        .unwrap();
    let scan = Arc::new(b.finish(vec![], ScanInfo::default()));
    let marks = Selection::capture(&scan, 1, &[file].into());
    let req = Request::prepare(scan, marks, Protection::Linux, &token).unwrap();
    assert_eq!(req.protection(), Protection::Linux);
}

#[derive(Debug, PartialEq, Eq)]
enum Visit {
    Begin,
    Enter(NodeId),
    Keep(NodeId),
    Verify(NodeId),
    Remove(NodeId),
}

#[derive(Default)]
struct Fake {
    trace: Vec<Visit>,
    reject: Option<(NodeId, InspectionFailure)>,
    reject_check: Option<(NodeId, BindingCheck, Error)>,
    scripted: HashMap<NodeId, Attempt>,
    panic_on: Option<NodeId>,
    inspected: usize,
    calls: usize,
    fail: Option<Observation>,
    last: Option<NodeId>,
    veto: Option<Error>,
    // Each checked root with the trace length when it was checked.
    roots: Vec<(NodeId, usize)>,
    reject_root: Option<(NodeId, InspectionFailure)>,
}
impl Backend for Fake {
    fn begin(&mut self, _: &Request, _: &CancelToken) -> Result<(), Error> {
        self.trace.push(Visit::Begin);
        if self.veto == Some(Error::Protected) {
            return Err(Error::Protected);
        }
        Ok(())
    }

    fn check_root(
        &mut self,
        _: &ScanResult,
        root: Node<'_>,
        _: &CancelToken,
    ) -> Result<(), InspectionFailure> {
        self.roots.push((root.id(), self.trace.len()));
        match self.reject_root {
            Some((target, failure)) if target == root.id() => Err(failure),
            _ => Ok(()),
        }
    }

    fn inspect_directory(
        &mut self,
        _: &ScanResult,
        n: Node<'_>,
        purpose: BindingCheck,
        _: &CancelToken,
    ) -> Result<(), InspectionFailure> {
        assert!(n.is_dir());
        self.trace.push(match purpose {
            BindingCheck::Enter => Visit::Enter(n.id()),
            BindingCheck::Verify => Visit::Keep(n.id()),
            BindingCheck::Remove => panic!("inspection cannot request removal"),
        });

        if let Some((id, check, e)) = self.reject_check
            && id == n.id()
            && purpose == check
        {
            return Err(e.into());
        }

        self.inspected += 1;
        if let Some(reason) = self.veto {
            return Err(reason.into());
        }
        Ok(())
    }
    fn apply(&mut self, step: Step<'_>, _: &CancelToken) -> Result<Attempt, InspectionFailure> {
        let id = step.entry().1.id();
        self.trace.push(Visit::Verify(id));
        if let Some((target, failure)) = self.reject
            && id == target
        {
            return Err(failure);
        }
        self.last = Some(id);
        self.trace.push(Visit::Remove(id));
        self.calls += 1;

        if self.panic_on == Some(id) {
            panic!("in-flight call lost its return");
        }

        if let Some(&attempt) = self.scripted.get(&id) {
            return Ok(attempt);
        }

        let observed = if self.calls == 2 {
            self.fail.unwrap_or(Observation::Absent)
        } else {
            Observation::Absent
        };
        Ok(Attempt {
            call: if observed == Observation::Remains {
                Err(13)
            } else {
                Ok(())
            },
            observed,
            uncertainty: None,
        })
    }
}

#[test]
fn foreign_empty_stale_and_revised_selections() {
    let req = ready();
    let token = CancelToken::new();
    let other = ready();
    assert_eq!(
        Request::prepare(req.scan.clone(), other.selected, Protection::Darwin, &token).unwrap_err(),
        Error::Stale
    );
    let mut current = selection(&req.scan);
    current.ids.clear();
    assert_eq!(
        Request::prepare(req.scan.clone(), current, Protection::Darwin, &token).unwrap_err(),
        Error::Empty
    );
    let mut current = selection(&req.scan);
    current.revision += 1;
    let mut fake = Fake::default();
    let r = run(
        AuthorizedRequest::fixture(req),
        &current,
        &mut fake,
        &token,
        |_| {},
    );
    assert_eq!(r.stopped, Some((None, Error::Stale.into())));
    assert_eq!(fake.inspected, 0);
    assert_eq!(r.unattempted().len(), 4);
}

#[test]
fn every_root_is_checked_before_the_first_step() {
    let req = ready();
    let current = selection(&req.scan);
    let mut fake = Fake::default();
    let r = run(
        AuthorizedRequest::fixture(req),
        &current,
        &mut fake,
        &CancelToken::new(),
        |_| {},
    );
    assert_eq!(r.stopped, None);
    // Both roots, after `begin` and before the first entry or step.
    assert_eq!(fake.roots, [(NodeId(1), 1), (NodeId(2), 1)]);

    // A refusal names its root, even one that sorts after an ordinary
    // tree, and leaves every step unattempted.
    let failure = InspectionFailure {
        source: CheckSource::Entry,
        error: Error::Protected,
    };
    for target in [NodeId(1), NodeId(2)] {
        let req = ready();
        let current = selection(&req.scan);
        let mut fake = Fake {
            reject_root: Some((target, failure)),
            ..Fake::default()
        };
        let r = run(
            AuthorizedRequest::fixture(req),
            &current,
            &mut fake,
            &CancelToken::new(),
            |_| {},
        );
        assert_eq!(r.stopped, Some((Some(target), failure)));
        assert_eq!(fake.trace, [Visit::Begin]);
        assert_eq!((fake.calls, fake.inspected), (0, 0));
        assert!(r.attempts().is_empty() && !r.partial());
        assert_eq!(r.unattempted().len(), 4);
    }
}

#[test]
fn whole_request_veto_and_cooperative_stop() {
    for stop in 0..=6 {
        let req = ready();
        let current = selection(&req.scan);
        let token = CancelToken::new();
        let mut fake = Fake {
            veto: match stop {
                5 => Some(Error::Protected),
                6 => Some(Error::Unexpected),
                _ => None,
            },
            ..Fake::default()
        };
        if stop == 0 {
            token.cancel();
        }
        let mut finished = 0;
        let r = run(
            AuthorizedRequest::fixture(req),
            &current,
            &mut fake,
            &token,
            |p| {
                assert_eq!(p.total, 4);

                if p.phase == Phase::Removing && p.counts.removed == stop {
                    token.cancel();
                }
                if p.phase == Phase::Finished {
                    finished += 1;
                }
            },
        );
        assert_eq!(finished, 1);
        assert_eq!(fake.calls, if stop >= 5 { 0 } else { stop });
        assert_eq!(r.counts().removed + r.unattempted().len(), 4);
        assert_eq!(
            r.stopped.map(|x| x.1.error),
            match stop {
                4 => None,
                5 => Some(Error::Protected),
                6 => Some(Error::Unexpected),
                _ => Some(Error::Cancelled),
            }
        );
    }
}

#[test]
fn distinguish_failure_and_uncertain_success() {
    for observed in [
        Observation::Remains,
        Observation::Changed,
        Observation::Unknown,
    ] {
        let req = ready();
        let current = selection(&req.scan);
        let mut fake = Fake {
            fail: Some(observed),
            ..Fake::default()
        };
        let r = run(
            AuthorizedRequest::fixture(req),
            &current,
            &mut fake,
            &CancelToken::new(),
            |_| {},
        );
        assert!(r.partial());
        assert_eq!(r.attempts().len(), 2);
        assert_eq!(r.attempts()[1].observed, observed);
        assert_eq!(r.unattempted(), [NodeId(1), NodeId(2)]);
        assert_eq!(
            r.stopped,
            Some((
                fake.last,
                if observed == Observation::Remains {
                    Error::Io(13)
                } else {
                    Error::Uncertain
                }
                .into()
            ))
        );
    }
}

#[test]
fn branch_checks_interleave_with_removal_and_preserve_the_untouched_suffix() {
    use Visit::*;
    let mut b = ScanBuilder::new();
    let dir = Meta {
        dev: 1,
        ino: 1,
        btime: 1,
        kind: Kind::Dir,
        mode: 0o755,
        ..Meta::default()
    };
    let mut ids = vec![];
    for (path, ino) in [(b"/first".as_slice(), 1), (b"/later", 3)] {
        let root = b
            .add_tree(path, &Meta { ino, ..dir }, State::Scanned)
            .unwrap();
        b.root_parents.insert(root, [TOP].into());
        let child = b
            .add_children(
                root,
                [ChildSpec {
                    name: b"file",
                    kind: Kind::File,
                    meta: Some(&Meta {
                        kind: Kind::File,
                        ino: ino + 1,
                        nlink: 1,
                        ..dir
                    }),
                    state: State::Scanned,
                }],
            )
            .unwrap();
        ids.push((root, child));
    }
    let scan = Arc::new(b.finish(vec![], ScanInfo::default()));
    let [(first, a), (later, b)] = ids[..] else {
        unreachable!()
    };
    let selected = Selection::capture(&scan, 1, &[first, a, later].into());
    for failed in [a, b] {
        let token = CancelToken::new();
        let req =
            Request::prepare(scan.clone(), selected.clone(), Protection::Darwin, &token).unwrap();
        assert_eq!(req.enter, [(0, first), (2, later)]);
        let mut fake = Fake {
            reject: Some((failed, Error::Changed.into())),
            ..Fake::default()
        };
        let r = run(
            AuthorizedRequest::fixture(req),
            &selected,
            &mut fake,
            &token,
            |_| {},
        );
        assert_eq!(r.stopped, Some((Some(failed), Error::Changed.into())));
        if failed == a {
            assert_eq!(fake.trace, [Begin, Enter(first), Verify(a)]);
            assert_eq!(r.counts().removed, 0);
            assert_eq!(r.unattempted(), [a, first, b, later]);
        } else {
            assert_eq!(
                fake.trace,
                [
                    Begin,
                    Enter(first),
                    Verify(a),
                    Remove(a),
                    Verify(first),
                    Remove(first),
                    Enter(later),
                    Verify(b)
                ]
            );
            assert!(r.partial());
            assert_eq!(r.counts().removed, 2);
            assert_eq!(r.unattempted(), [b, later]);
        }

        assert_eq!(r.attempts().len(), r.counts().removed);
    }
}

#[test]
fn preparation_cancellation_discards_any_partition() {
    let scan = tree(Kind::Other, State::Scanned, false);
    let token = CancelToken::new();
    let result = Request::prepare_with(
        scan.clone(),
        selection(&scan),
        Protection::Darwin,
        &token,
        |id| {
            if id == NodeId(2) {
                token.cancel();
            }
        },
    );
    assert_eq!(result.unwrap_err(), Error::Cancelled.into());
}

#[test]
fn enclosing_failure_identifies_the_directory_above_a_mark() {
    let scan = tree(Kind::File, State::Scanned, false);
    let marks = Selection::capture(&scan, 1, &[NodeId(2), NodeId(3)].into());
    let token = CancelToken::new();
    let req = Request::prepare(scan, marks.clone(), Protection::Darwin, &token).unwrap();
    let failure = InspectionFailure {
        source: CheckSource::Enclosing(Some(NodeId(1))),
        error: Error::Io(libc::EACCES),
    };
    let mut fake = Fake {
        reject: Some((NodeId(3), failure)),
        ..Fake::default()
    };
    let r = run(
        AuthorizedRequest::fixture(req),
        &marks,
        &mut fake,
        &token,
        |_| {},
    );
    assert_eq!(r.stopped, Some((Some(NodeId(3)), failure)));
    assert_eq!(r.unattempted(), [NodeId(3), NodeId(2)]);
}

#[test]
fn unverifiable_ancestry_blocks_only_its_group() {
    let dir = Meta {
        dev: 1,
        ino: 1,
        btime: 1,
        kind: Kind::Dir,
        mode: 0o755,
        ..Meta::default()
    };
    let file = |ino| Meta {
        ino,
        kind: Kind::File,
        nlink: 1,
        ..dir
    };
    fn child<'a>(name: &'a [u8], kind: Kind, meta: &'a Meta) -> ChildSpec<'a> {
        ChildSpec {
            name,
            kind,
            meta: Some(meta),
            state: State::Scanned,
        }
    }
    // `/fixture/ok` beside `/fixture/weak/mid/f`.
    let build = |weak: i64, chain: Option<&[AllocId]>| {
        let mut b = ScanBuilder::new();
        let root = b.add_tree(b"/fixture", &dir, State::Scanned).unwrap();
        if let Some(chain) = chain {
            b.root_parents.insert(root, chain.into());
        }
        let weak_dir = Meta {
            ino: 3,
            btime: weak,
            ..dir
        };
        let ok = b
            .add_children(
                root,
                [
                    child(b"ok", Kind::File, &file(2)),
                    child(b"weak", Kind::Dir, &weak_dir),
                ],
            )
            .unwrap();
        let folder = NodeId(ok.0 + 1);
        let mid = b
            .add_children(folder, [child(b"mid", Kind::Dir, &Meta { ino: 4, ..dir })])
            .unwrap();
        let f = b
            .add_children(mid, [child(b"f", Kind::File, &file(5))])
            .unwrap();
        let scan = Arc::new(b.finish(vec![], ScanInfo::default()));
        assert_eq!(scan.node(folder).name_bytes(), b"weak");
        (scan, ok, folder, mid, f)
    };
    let review = |scan: &Arc<ScanResult>, marks: &[NodeId]| {
        let marks = Selection::capture(scan, 1, &marks.iter().copied().collect());
        Request::prepare_with(
            scan.clone(),
            marks,
            Protection::Darwin,
            &CancelToken::new(),
            |_| {},
        )
    };
    let found = |b: &Blockers| -> Vec<_> {
        b.groups
            .iter()
            .flat_map(|g| {
                g.findings
                    .iter()
                    .map(move |f| (g.root, f.node, f.error, f.source))
            })
            .collect()
    };

    // A weak directory above the parent blocks only the mark below it.
    let (scan, ok, folder, mid, f) = build(0, Some(&[TOP]));
    let Ok(Preparation::Blocked(blocked)) = review(&scan, &[ok, f]) else {
        panic!("mark below a weak directory approved")
    };
    assert_eq!(
        found(&blocked),
        [(
            f,
            f,
            Error::UnverifiedEpoch,
            CheckSource::Enclosing(Some(folder))
        )]
    );
    assert!(!blocked.groups[0].findings[0].unchecked_contents);
    assert_eq!(blocked.remaining, [ok].into());
    assert_eq!(blocked.remaining_roots, 1);
    // A weak immediate parent leaves no namespace key. Nothing is split off.
    assert_eq!(
        review(&scan, &[ok, mid]).unwrap_err(),
        InspectionFailure {
            source: CheckSource::Enclosing(Some(folder)),
            error: Error::UnverifiedEpoch,
        }
    );
    let (scan, ok, _, _, f) = build(1, Some(&[TOP]));
    assert!(matches!(review(&scan, &[ok, f]), Ok(Preparation::Ready(_))));

    // A missing or weak chain above the tree names no directory.
    let weak_chain = [
        TOP,
        AllocId {
            dev: 1,
            ino: 98,
            btime: 0,
        },
    ];
    for chain in [None, Some(&weak_chain[..])] {
        let (scan, ok, _, _, f) = build(1, chain);
        let Ok(Preparation::Blocked(blocked)) = review(&scan, &[ok, f]) else {
            panic!("mark below an unverifiable chain approved: {chain:?}")
        };
        let above = CheckSource::Enclosing(None);
        assert_eq!(
            found(&blocked),
            [
                (ok, ok, Error::Incomplete, above),
                (f, f, Error::Incomplete, above)
            ]
        );
        assert!(blocked.remaining.is_empty());
        assert_eq!(blocked.remaining_roots, 0);
    }
}

/// A zero creation time above a tree identifies a directory only with
/// the scan's own record that the provider reported it. The record is
/// positional: it never covers another entry of the chain.
#[test]
fn a_reported_epoch_above_a_tree_needs_the_scan_record() {
    let dir = Meta {
        dev: 1,
        ino: 1,
        btime: 1,
        kind: Kind::Dir,
        mode: 0o755,
        ..Meta::default()
    };
    let file = Meta {
        ino: 2,
        kind: Kind::File,
        nlink: 1,
        ..dir
    };
    let weak = AllocId {
        dev: 1,
        ino: 98,
        btime: 0,
    };

    let review = |chain: &[AllocId], epochs: Option<&[bool]>| {
        let mut b = ScanBuilder::new();
        let root = b.add_tree(b"/fixture", &dir, State::Scanned).unwrap();
        b.root_parents.insert(root, chain.into());

        if let Some(epochs) = epochs {
            b.root_parent_epochs.insert(root, epochs.into());
        }

        let f = b
            .add_children(
                root,
                [ChildSpec {
                    name: b"f",
                    kind: Kind::File,
                    meta: Some(&file),
                    state: State::Scanned,
                }],
            )
            .unwrap();
        let scan = Arc::new(b.finish(vec![], ScanInfo::default()));
        let recorded: Vec<bool> = (0..chain.len() + 1)
            .map(|depth| scan.root_parent_epoch(root, depth))
            .collect();
        let marks = Selection::capture(&scan, 1, &[f].into());
        let prepared = Request::prepare_with(
            scan.clone(),
            marks,
            Protection::Linux,
            &CancelToken::new(),
            |_| {},
        );
        let parent = parent_id(&scan, scan.node(root));

        (prepared, parent, recorded)
    };

    let above = |prepared: Result<Preparation, InspectionFailure>| {
        let Ok(Preparation::Blocked(blocked)) = prepared else {
            panic!("an unrecorded epoch above the tree was approved")
        };
        let finding = &blocked.groups[0].findings[0];

        assert_eq!(
            (finding.error, finding.source),
            (Error::Incomplete, CheckSource::Enclosing(None))
        );
    };

    // The second directory up reported the epoch.
    let (prepared, parent, recorded) = review(&[TOP, weak], Some(&[false, true]));
    assert!(matches!(prepared, Ok(Preparation::Ready(_))));
    assert_eq!(parent, Ok(TOP));
    assert_eq!(recorded, [false, true, false]);

    // No record, a record for another position, and a record cut short.
    for epochs in [None, Some(&[true, false][..]), Some(&[false][..])] {
        let (prepared, parent, recorded) = review(&[TOP, weak], epochs);
        above(prepared);
        assert_eq!(parent, Ok(TOP), "the strong parent still names the tree");
        assert_eq!(recorded, [false; 3], "{epochs:?}");
    }

    // A record never turns a strong identity into an epoch claim.
    let (prepared, _, recorded) = review(&[TOP, TOP], Some(&[true, true]));
    assert!(matches!(prepared, Ok(Preparation::Ready(_))));
    assert_eq!(recorded, [false; 3]);

    // The immediate parent: with the record it names the tree, without it
    // the tree has no namespace key.
    let (prepared, parent, recorded) = review(&[weak, TOP], Some(&[true, false]));
    assert!(matches!(prepared, Ok(Preparation::Ready(_))));
    assert_eq!(parent, Ok(weak));
    assert_eq!(recorded, [true, false, false]);

    let (prepared, parent, _) = review(&[weak, TOP], None);
    assert_eq!(parent, Err(Error::Incomplete));
    above(prepared);
}

#[test]
fn home_protection_matches_identity_or_enclosing_path() {
    let dir = Meta {
        dev: 1,
        ino: 1,
        btime: 1,
        kind: Kind::Dir,
        mode: 0o755,
        ..Meta::default()
    };
    let mut b = ScanBuilder::new();
    let root = b.add_tree(b"/fixture", &dir, State::Scanned).unwrap();
    b.root_parents.insert(root, [TOP].into());
    let folders = [Meta { ino: 5, ..dir }, Meta { ino: 7, ..dir }];
    let home = b
        .add_children(
            root,
            [(b"home".as_slice(), &folders[0]), (b"other", &folders[1])].map(|(name, meta)| {
                ChildSpec {
                    name,
                    kind: Kind::Dir,
                    meta: Some(meta),
                    state: State::Scanned,
                }
            }),
        )
        .unwrap();
    let other = NodeId(home.0 + 1);
    for (parent, ino) in [(home, 6), (other, 8)] {
        let file = Meta {
            ino,
            kind: Kind::File,
            nlink: 1,
            ..dir
        };
        b.add_children(
            parent,
            [ChildSpec {
                name: b"f",
                kind: Kind::File,
                meta: Some(&file),
                state: State::Scanned,
            }],
        )
        .unwrap();
    }
    let scan = Arc::new(b.finish(vec![], ScanInfo::default()));
    assert_eq!(scan.node(other).name_bytes(), b"other");
    let token = CancelToken::new();
    let marking = |id| {
        Request::prepare(
            scan.clone(),
            Selection::capture(&scan, 1, &[id].into()),
            Protection::Darwin,
            &token,
        )
        .unwrap()
    };
    let (marked_home, marked_other) = (marking(home), marking(other));
    let account = |dev, ino| AllocId {
        dev,
        ino,
        btime: 42,
    };
    let check = |req: &Request, home: &str, id| req.protect_home(Path::new(home), id, &token);

    // The selected directory is the home under another spelling. Birth
    // time is not compared.
    assert_eq!(
        check(&marked_home, "/elsewhere/u", account(1, 5)),
        Err(Error::Protected)
    );
    // A selected root encloses the home path, whatever its identity.
    assert_eq!(
        check(&marked_other, "/fixture/other/u", account(1, 99)),
        Err(Error::Protected)
    );
    // Paths compare by component and identities by device and inode.
    assert_eq!(
        check(&marked_other, "/fixture/otherwise", account(1, 99)),
        Ok(())
    );
    assert_eq!(check(&marked_home, "/elsewhere/u", account(2, 5)), Ok(()));
    assert_eq!(check(&marked_home, "/elsewhere/u", account(1, 99)), Ok(()));
}

#[test]
fn epoch_directory_review_partitions_only_unverified_groups() {
    use crate::platform::attrbuf::{self, ATTR_CMN_CRTIME, synth};

    // The same 127 independent marks, with all, none or one of the 56
    // creation attributes missing. Only the returned masks vary.
    for missing in [56, 0, 1] {
        let mut b = ScanBuilder::new();
        let dir = Meta {
            kind: Kind::Dir,
            dev: 7,
            ino: 1,
            btime: 1,
            mode: 0o755,
            ..Meta::default()
        };
        let root = b.add_tree(b"/fixture", &dir, State::Scanned).unwrap();
        b.root_parents.insert(root, [TOP].into());
        let add = |b: &mut ScanBuilder, parent, entries: &[(String, Meta)]| {
            b.add_children(
                parent,
                entries.iter().map(|(name, m)| ChildSpec {
                    name: name.as_bytes(),
                    kind: m.kind,
                    meta: Some(m),
                    state: State::Scanned,
                }),
            )
            .unwrap();
        };
        let groups: Vec<_> = (0..127)
            .map(|i| (format!("tree-{i:03}"), Meta { ino: 2 + i, ..dir }))
            .collect();
        add(&mut b, root, &groups);
        let mut index = 0;
        for (i, count) in [28, 14, 14].into_iter().enumerate() {
            let children: Vec<_> = (0..count)
                .map(|j| {
                    let name = format!("child-{j:02}");
                    let mut spec = synth::Spec::dir(name.as_bytes(), 200 + index);
                    spec.mode = 0o40755;
                    spec.times[0] = (0, 0);
                    if index < 52 {
                        spec.times[1] = (0, 0);
                    }
                    if index < missing {
                        spec.cmn &= !ATTR_CMN_CRTIME;
                    }
                    index += 1;
                    let bytes = synth::encode(&spec);
                    let (row, _, _) = attrbuf::parse_first(&bytes).unwrap();
                    (name, row.meta)
                })
                .collect();
            add(&mut b, NodeId(1 + i as u32), &children);
        }
        let scan = Arc::new(b.finish(vec![], ScanInfo::default()));
        let ids = scan.node(root).children().collect();
        let marks = Selection::capture(&scan, 1, &ids);
        let mut visited = 0;
        let review = Request::prepare_with(
            scan.clone(),
            marks,
            Protection::Darwin,
            &CancelToken::new(),
            |_| {
                visited += 1;
            },
        )
        .unwrap();
        assert_eq!(visited, 127 + 56);
        match review {
            Preparation::Blocked(blocked) => {
                let counts: Vec<_> = blocked
                    .groups
                    .iter()
                    .map(|g| {
                        assert!(g.findings.iter().all(|f| f.error == Error::UnverifiedEpoch));
                        g.findings.len()
                    })
                    .collect();
                eprintln!(
                    "missing={missing} blocked={counts:?} remaining={}",
                    blocked.remaining_roots
                );
                let expected = match missing {
                    56 => vec![28, 14, 14],
                    1 => vec![1],
                    _ => panic!("verified directories blocked"),
                };
                assert_eq!(counts, expected);
                assert_eq!(blocked.remaining_roots, 127 - expected.len());
                assert_eq!(
                    blocked.remaining,
                    ids.into_iter().skip(expected.len()).collect()
                );
            }
            Preparation::Ready(req) => {
                eprintln!(
                    "missing={missing} blocked=[] reviewable={} entries={}",
                    req.roots.len(),
                    req.order.len()
                );
                assert_eq!(missing, 0);
                assert_eq!(req.roots.len(), 127);
                assert_eq!(req.order.len(), 183);
                let epoch = req
                    .order
                    .iter()
                    .map(|&id| scan.node(id))
                    .filter(|n| n.epoch_birth());
                assert_eq!(epoch.clone().count(), 56);
                assert_eq!(epoch.filter(|n| n.mtime_ns() == 0).count(), 52);
            }
        }
    }
}

// A link carries the evidence only from a provider that reports its
// creation time in the same record (Linux). macOS providers never do.
#[test]
fn only_attested_epoch_entries_are_reviewable() {
    let dir = Meta {
        dev: 1,
        ino: 1,
        kind: Kind::Dir,
        mode: 0o755,
        btime: 1,
        ..Meta::default()
    };
    for kind in [Kind::File, Kind::Dir, Kind::Symlink, Kind::Other] {
        for epoch_birth in [false, true] {
            let mut b = ScanBuilder::new();
            let meta = Meta {
                ino: 7,
                kind,
                btime: 0,
                mtime: 0,
                ctime: 12,
                nlink: 1,
                epoch_birth,
                ..dir
            };
            let root = b.add_tree(b"/epoch", &meta, State::Scanned).unwrap();
            b.root_parents.insert(root, [TOP].into());
            let scan = Arc::new(b.finish(vec![], ScanInfo::default()));
            assert!(scan.node(root).object_id().unwrap().weak());
            let marks = Selection::capture(&scan, 1, &[root].into());
            let result =
                Request::prepare_with(scan, marks, Protection::Darwin, &CancelToken::new(), |_| {})
                    .unwrap();

            if epoch_birth && matches!(kind, Kind::File | Kind::Dir | Kind::Symlink) {
                assert!(matches!(result, Preparation::Ready(_)), "{kind:?}");
                continue;
            }
            let Preparation::Blocked(blocked) = result else {
                panic!("unattested {kind:?} approved")
            };
            let errors: Vec<_> = blocked.groups[0].findings.iter().map(|f| f.error).collect();
            // One reason for every zero creation time, but an unsupported
            // object is still reported as unsupported.
            let expected = if kind == Kind::Other {
                Error::Unsupported
            } else {
                Error::UnverifiedEpoch
            };
            assert_eq!(errors, [expected], "{kind:?}");
        }
    }
}

#[test]
fn fifo_review_needs_strong_complete_unprotected_evidence() {
    use SpecialEvidence::{Fifo, Socket, Unverified};

    let pipe = Meta {
        dev: 1,
        ino: 7,
        kind: Kind::Other,
        nlink: 1,
        btime: 11,
        mode: 0,
        ..Meta::default()
    };

    for (policy, protected) in [
        (Protection::Darwin, &b"/private/var/pipe"[..]),
        (Protection::Linux, b"/etc/pipe"),
    ] {
        let review = |path: &[u8], meta: Meta, evidence| {
            let mut b = ScanBuilder::new();
            let id = b.add_tree(path, &meta, State::Scanned).unwrap();
            b.record_special(id, evidence);
            b.root_parents.insert(id, [TOP].into());
            let scan = Arc::new(b.finish(vec![], ScanInfo::default()));
            let marks = Selection::capture(&scan, 1, &[id].into());

            match Request::prepare_with(scan, marks, policy, &CancelToken::new(), |_| {}).unwrap() {
                Preparation::Ready(r) => {
                    assert_eq!(r.order(), [id]);
                    None
                }
                Preparation::Blocked(b) => {
                    assert!(b.remaining.is_empty());
                    Some(b.groups[0].findings[0].error)
                }
            }
        };

        assert_eq!(review(b"/input.c", pipe, Fifo), None);
        assert_eq!(review(b"/input.c", pipe, Socket), Some(Error::Socket));
        assert_eq!(review(protected, pipe, Fifo), Some(Error::Protected));
        assert_eq!(review(protected, pipe, Socket), Some(Error::Protected));
        assert_eq!(
            review(b"/fifo", pipe, SpecialEvidence::None),
            Some(Error::Unsupported)
        );
        assert_eq!(
            review(
                b"/fifo",
                Meta {
                    kind: Kind::Unknown,
                    ..pipe
                },
                SpecialEvidence::None
            ),
            Some(Error::Unsupported)
        );
        assert_eq!(review(b"/fifo", pipe, Unverified), Some(Error::Incomplete));
        let boundary = Meta {
            mount_point: true,
            ..pipe
        };
        assert_eq!(review(b"/fifo", boundary, Fifo), Some(Error::Boundary));
        assert_eq!(review(b"/fifo", boundary, Socket), Some(Error::Boundary));

        for epoch_birth in [false, true] {
            let epoch = Meta {
                btime: 0,
                epoch_birth,
                ..pipe
            };
            assert_eq!(review(b"/fifo", epoch, Fifo), Some(Error::UnverifiedEpoch));
            assert_eq!(
                review(b"/fifo", epoch, Socket),
                Some(Error::UnverifiedEpoch)
            );
        }

        for incomplete in [
            Meta {
                mode_missing: true,
                ..pipe
            },
            Meta { dev: 0, ..pipe },
            Meta { ino: 0, ..pipe },
            Meta { nlink: 0, ..pipe },
            Meta {
                kind: Kind::File,
                ..pipe
            },
        ] {
            assert_eq!(review(b"/fifo", incomplete, Fifo), Some(Error::Incomplete));
            assert_eq!(
                review(b"/fifo", incomplete, Socket),
                Some(Error::Incomplete)
            );
        }
    }
}

#[test]
fn fifo_peers_must_agree_without_changing_allocation_totals() {
    use SpecialEvidence::{Fifo, Unverified};
    let pipe = Meta {
        dev: 1,
        ino: 7,
        btime: 5,
        kind: Kind::Other,
        nlink: 2,
        allocated: 512,
        ..Meta::default()
    };

    // Conflicting observations discarded by a provider do not become
    // phantom paths. A later reuse with a distinct birth remains distinct.
    for birth in [0, pipe.btime, pipe.btime + 1] {
        let mut b = ScanBuilder::new();
        let survivor = Meta { nlink: 1, ..pipe };
        let independent = Meta { ino: 8, ..survivor };
        let q = b.add_tree(b"/q", &survivor, State::Scanned).unwrap();
        let z = b.add_tree(b"/z", &independent, State::Scanned).unwrap();

        for id in [q, z] {
            b.root_parents.insert(id, [TOP].into());
            b.record_special(id, Fifo);
        }

        b.displaced.insert((pipe.id(), birth));
        let scan = Arc::new(b.finish(vec![], ScanInfo::default()));
        assert_eq!(scan.totals().allocated, 2 * pipe.allocated);
        assert!(scan.node(q).link_group().is_none());
        check_pipe_review(&scan, q, birth > pipe.btime);
        check_pipe_review(&scan, z, true);
    }

    for (peer, evidence) in [
        (pipe, Fifo),
        (pipe, SpecialEvidence::Socket),
        (pipe, SpecialEvidence::None),
        (pipe, Unverified),
        (
            Meta {
                kind: Kind::File,
                ..pipe
            },
            SpecialEvidence::None,
        ),
        (Meta { nlink: 1, ..pipe }, Fifo),
        (
            Meta {
                mode_missing: true,
                ..pipe
            },
            Fifo,
        ),
        (
            Meta {
                mode: 0o600,
                ..pipe
            },
            Fifo,
        ),
        (Meta { ctime: 12, ..pipe }, Fifo),
        (Meta { mtime: 12, ..pipe }, Fifo),
        (Meta { size: 4, ..pipe }, Fifo),
        (
            Meta {
                allocated: 0,
                ..pipe
            },
            Fifo,
        ),
        (Meta { btime: 0, ..pipe }, Fifo),
    ] {
        let mut b = ScanBuilder::new();
        let a = b.add_tree(b"/a", &pipe, State::Scanned).unwrap();
        let z = b.add_tree(b"/z", &peer, State::Scanned).unwrap();
        b.record_special(a, Fifo);
        b.record_special(z, evidence);
        let scan = b.finish(vec![], ScanInfo::default());
        let same_key = peer.btime == pipe.btime;
        assert_eq!(scan.totals().allocated, pipe.allocated + peer.allocated);
        assert_eq!(scan.totals().unique, if same_key { 512 } else { 1024 });
        assert_eq!(
            scan.node(a).link_group().unwrap().paths,
            if same_key { 2 } else { 1 }
        );

        for id in [a, z] {
            assert_eq!(
                validate(scan.node(id)).is_ok(),
                peer == pipe && evidence == Fifo
            );
        }

        for skipped in [State::Excluded, State::OtherFs] {
            let mut b = ScanBuilder::new();
            let a = b.add_tree(b"/a", &pipe, State::Scanned).unwrap();
            let z = b.add_tree(b"/z", &peer, skipped).unwrap();
            b.record_special(a, Fifo);
            b.record_special(z, evidence);
            let scan = b.finish(vec![], ScanInfo::default());

            assert_eq!(scan.totals().allocated, pipe.allocated);
            assert_eq!(scan.totals().unique, pipe.allocated);
            assert_eq!(scan.node(a).link_group().unwrap().paths, 1);
            assert_eq!(
                validate(scan.node(a)).is_ok(),
                peer == pipe && evidence == Fifo,
                "{skipped:?} {peer:?} {evidence:?}"
            );
        }
    }
}

#[test]
fn epoch_links_must_agree_even_when_only_one_is_marked() {
    let file = Meta {
        dev: 1,
        ino: 7,
        kind: Kind::File,
        nlink: 2,
        ctime: 11,
        epoch_birth: true,
        ..Meta::default()
    };
    for peer in [
        file,
        Meta {
            epoch_birth: false,
            ..file
        },
        Meta { btime: 2, ..file },
        Meta { nlink: 1, ..file },
        Meta { ctime: 12, ..file },
        Meta { size: 4, ..file },
    ] {
        let mut b = ScanBuilder::new();
        let root = b
            .add_tree(
                b"/r",
                &Meta {
                    kind: Kind::Dir,
                    mode: 0o755,
                    ino: 2,
                    btime: 1,
                    ..file
                },
                State::Scanned,
            )
            .unwrap();
        b.root_parents.insert(root, [TOP].into());
        let first = b
            .add_children(
                root,
                [(b"a", &file), (b"b", &peer)].map(|(name, m)| ChildSpec {
                    name,
                    kind: Kind::File,
                    meta: Some(m),
                    state: State::Scanned,
                }),
            )
            .unwrap();
        let scan = Arc::new(b.finish(vec![], ScanInfo::default()));
        let marks = Selection::capture(&scan, 1, &[first].into());
        let prepared =
            Request::prepare_with(scan, marks, Protection::Darwin, &CancelToken::new(), |_| {})
                .unwrap();
        assert_eq!(matches!(prepared, Preparation::Ready(_)), peer == file);
    }
}

#[test]
fn attachment_inside_blocked_scope_forbids_any_partition() {
    let mut b = ScanBuilder::new();
    let dir = Meta {
        kind: Kind::Dir,
        mode: 0o755,
        dev: 1,
        ino: 1,
        btime: 1,
        ..Meta::default()
    };
    let root = b.add_tree(b"/fixture", &dir, State::Scanned).unwrap();
    b.root_parents.insert(root, [TOP].into());
    let folder = b
        .add_children(
            root,
            [
                ChildSpec {
                    name: b"gap",
                    kind: Kind::Dir,
                    meta: Some(&Meta { ino: 2, ..dir }),
                    state: State::Excluded,
                },
                ChildSpec {
                    name: b"other",
                    kind: Kind::Dir,
                    meta: Some(&Meta { ino: 3, ..dir }),
                    state: State::Scanned,
                },
            ],
        )
        .unwrap();
    let nested = b
        .add_tree(
            b"/fixture/gap/independent",
            &Meta { ino: 4, ..dir },
            State::Scanned,
        )
        .unwrap();
    // The resolved chain above the nested root: gap, fixture and `/`.
    let chain = [2, 1, 9].map(|ino| AllocId {
        dev: 1,
        ino,
        btime: 1,
    });
    b.root_parents.insert(nested, chain.into());
    let scan = Arc::new(b.finish(vec![], ScanInfo::default()));
    let marks = Selection::capture(&scan, 1, &[folder, NodeId(2), nested].into());
    let result = Request::prepare_with(
        scan.clone(),
        marks,
        Protection::Darwin,
        &CancelToken::new(),
        |_| {},
    );
    assert_eq!(result.unwrap_err(), Error::Overlap.into());
    // Unmarked, the nested tree is still attached inside the blocked scope.
    let marks = Selection::capture(&scan, 1, &[folder, NodeId(2)].into());
    let result =
        Request::prepare_with(scan, marks, Protection::Darwin, &CancelToken::new(), |_| {});
    assert_eq!(result.unwrap_err(), Error::Overlap.into());

    // An already-visited alias and a marked file under the directory's
    // other spelling are not independent, even in one arena tree.
    let mut b = ScanBuilder::new();
    let root = b.add_tree(b"/fixture", &dir, State::Scanned).unwrap();
    b.root_parents.insert(root, [TOP].into());
    let same = Meta { ino: 2, ..dir };
    let alias = b
        .add_children(
            root,
            [
                ChildSpec {
                    name: b"alias",
                    kind: Kind::Dir,
                    meta: Some(&same),
                    state: State::AlreadyVisited,
                },
                ChildSpec {
                    name: b"original",
                    kind: Kind::Dir,
                    meta: Some(&same),
                    state: State::Scanned,
                },
            ],
        )
        .unwrap();
    let child = b
        .add_children(
            NodeId(2),
            [ChildSpec {
                name: b"child",
                kind: Kind::File,
                meta: Some(&Meta {
                    kind: Kind::File,
                    ino: 3,
                    ..dir
                }),
                state: State::Scanned,
            }],
        )
        .unwrap();
    let scan = Arc::new(b.finish(vec![], ScanInfo::default()));
    let marks = Selection::capture(&scan, 1, &[alias, child].into());
    let result =
        Request::prepare_with(scan, marks, Protection::Darwin, &CancelToken::new(), |_| {});
    assert_eq!(result.unwrap_err(), Error::Overlap.into());
}

// Resolution of all requested roots completes before the first directory
// read. Change only the nested name while the parent listing is gated.
fn gated_pipe_scan(
    fs: &Arc<crate::testkit::MemFs>,
    workers: usize,
    excluded: bool,
    change: impl FnOnce(),
) -> Arc<ScanResult> {
    use crate::scanner::{Engine, Exclude, ScanOptions};

    let mut gate = fs.gate("/r");
    let engine = Engine::new(fs.clone(), workers);
    let scan = std::thread::spawn(move || {
        let mut opts = ScanOptions::new(vec!["/r".into(), "/r/pipe".into()]);

        if excluded {
            opts.exclude = Exclude::new(&["/r/pipe"]).unwrap();
        }

        engine.scan(&opts, &CancelToken::new(), None).unwrap()
    });
    gate.entered
        .recv_timeout(std::time::Duration::from_secs(10))
        .unwrap();
    change();
    gate.release();
    let result = Arc::new(scan.join().unwrap());

    assert_eq!(
        fs.stats
            .pipe_opens
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    assert_eq!(
        fs.stats
            .socket_opens
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    result
}

fn check_pipe_review(scan: &Arc<ScanResult>, id: NodeId, eligible: bool) {
    let marks = Selection::capture(scan, 1, &[id].into());
    let review = Request::prepare_with(
        scan.clone(),
        marks,
        Protection::Darwin,
        &CancelToken::new(),
        |_| {},
    )
    .unwrap();

    if eligible {
        let Preparation::Ready(r) = review else {
            panic!("consistent name was blocked")
        };
        assert_eq!(r.order(), [id]);
        assert_eq!(scan.node(id).special(), SpecialEvidence::Fifo);
    } else {
        let Preparation::Blocked(b) = review else {
            panic!("contradictory name was reviewable")
        };
        assert!(b.remaining.is_empty());
        assert_eq!(b.groups.len(), 1);
        assert_eq!(b.groups[0].findings[0].node, id);
        assert_eq!(b.groups[0].findings[0].error, Error::Incomplete);
        assert_eq!(scan.node(id).special(), SpecialEvidence::Unverified);
    }
}

#[test]
fn a_nested_root_cannot_borrow_fifo_evidence_across_replacement() {
    use crate::storage::RootStatus;
    use crate::testkit::MemFs;

    let path = "/r/pipe";

    for workers in [1, 4] {
        for excluded in [false, true] {
            for (before, after) in [
                ("pipe", "same"),
                ("socket", "same"),
                ("socket", "pipe"),
                ("pipe", "socket"),
                ("special", "socket"),
                ("socket", "special"),
                ("socket", "dir"),
                ("dir", "socket"),
                ("socket", "file"),
                ("file", "socket"),
                ("socket", "changed mode"),
                ("pipe", "special"),
                ("special", "pipe"),
                ("pipe", "dir"),
                ("dir", "pipe"),
                ("pipe", "new pipe"),
                ("pipe", "changed mode"),
            ] {
                let fs = Arc::new(MemFs::new());
                fs.mkdir_all("/r");

                let change = |kind| match kind {
                    "socket" => {
                        fs.socket(path);
                    }
                    "file" => {
                        fs.file(path, 0, 0);
                    }
                    "pipe" | "new pipe" => {
                        fs.fifo(path);
                    }
                    "special" => {
                        fs.other(path);
                    }
                    "dir" => fs.replace_dir(path),
                    "changed mode" => {
                        fs.set_mode(path, 0o600);
                    }
                    "same" => {}
                    _ => unreachable!(),
                };
                change(before);
                let scan = gated_pipe_scan(&fs, workers, excluded, || change(after));
                let parent = scan.node(scan.roots()[0].node.unwrap());
                let listed = parent.child(b"pipe").unwrap();
                let root = &scan.roots()[1];
                let direct = root.node.unwrap();
                let covered = !excluded && before != "dir" && after != "dir";
                assert_eq!(root.status == RootStatus::Covered, covered);
                assert_eq!(direct == listed, covered);
                assert_eq!(scan.node(listed).state() == State::Excluded, excluded);

                let id = if before == "dir" { listed } else { direct };
                let marks = Selection::capture(&scan, 1, &[id].into());
                let review = Request::prepare_with(
                    scan.clone(),
                    marks,
                    Protection::Darwin,
                    &CancelToken::new(),
                    |_| {},
                );
                let scenario = format!("{before} -> {after}, excluded={excluded}");

                if before == "socket" && after == "same" {
                    let Preparation::Blocked(b) = review.unwrap() else {
                        panic!("socket approved")
                    };
                    assert!(b.remaining.is_empty());
                    assert_eq!(b.groups[0].findings[0].error, Error::Socket);
                    assert_eq!(scan.node(id).special(), SpecialEvidence::Socket);
                } else if after == "same" {
                    let Preparation::Ready(r) = review.unwrap() else {
                        panic!("matching {scenario} was blocked")
                    };
                    assert_eq!(r.order(), [id]);
                    assert!(scan.node(id).link_group().is_none());
                    assert_eq!(scan.node(id).special(), SpecialEvidence::Fifo);
                } else {
                    assert!(!matches!(review, Ok(Preparation::Ready(_))), "{scenario}");
                    assert_eq!(
                        scan.node(id).special(),
                        SpecialEvidence::Unverified,
                        "{scenario}"
                    );
                }
            }
        }
    }
}

#[test]
fn failed_root_observation_only_blocks_its_surviving_pipe() {
    use crate::platform::{FileId, FsError, Provider, Resolved, RootEvidence};
    use crate::scanner::{Engine, ScanOptions};
    use crate::storage::RootStatus;
    use crate::testkit::MemFs;

    // The first lookup succeeds. A subsequent check fails before the
    // provider can publish the root. Only the original identity survives.
    struct FailedFollowup(MemFs);

    impl Provider for FailedFollowup {
        type Dir = <MemFs as Provider>::Dir;

        fn resolve_root(&self, path: &Path) -> Result<Resolved, FsError> {
            self.0.resolve_root(path)
        }

        fn resolve_root_for_scan(
            &self,
            path: &Path,
            stale: &dyn Fn() -> bool,
            evidence: &mut RootEvidence,
        ) -> Result<Resolved, FsError> {
            let mut root = self.0.resolve_root_for_scan(path, stale, evidence)?;

            if path == Path::new("/r/p") {
                assert_eq!(root.meta.nlink, 2);
                evidence.displaced.push((root.meta.id(), root.meta.btime));
                return Err(FsError::identity_changed());
            }

            if path == Path::new("/r/q") {
                // The remaining name now reports a single link.
                root.meta.nlink = 1;
            }

            Ok(root)
        }

        fn lstat(&self, path: &Path) -> Result<Meta, FsError> {
            self.0.lstat(path)
        }

        fn open_dir(&self, path: &Path, expect: FileId) -> Result<Self::Dir, FsError> {
            self.0.open_dir(path, expect)
        }
    }

    for workers in [1, 4] {
        let fs = MemFs::new();
        fs.mkdir_all("/r")
            .fifo("/r/p")
            .link("/r/p", "/r/q")
            .fifo("/r/z");
        let opts = ScanOptions::new(vec!["/r/p".into(), "/r/q".into(), "/r/z".into()]);
        let scan = Arc::new(
            Engine::new(FailedFollowup(fs), workers)
                .scan(&opts, &CancelToken::new(), None)
                .unwrap(),
        );
        let roots = scan.roots();
        assert_eq!(roots[0].status, RootStatus::Inaccessible);
        assert_eq!(
            roots[0].issue.as_ref().unwrap().err,
            FsError::identity_changed()
        );
        assert!(roots[0].node.is_none());
        assert_eq!(scan.totals().entries(), 0);

        for root in &roots[1..] {
            assert_eq!(root.status, RootStatus::Scanned);
            assert_eq!(scan.node(root.node.unwrap()).kind(), Kind::Other);
        }

        let q = roots[1].node.unwrap();
        assert_eq!(scan.node(q).nlink(), 1);
        assert!(scan.node(q).link_group().is_none());
        check_pipe_review(&scan, q, false);
        check_pipe_review(&scan, roots[2].node.unwrap(), true);
    }
}

#[test]
fn a_replaced_fifo_root_cannot_clear_its_surviving_link() {
    use crate::storage::RootStatus;
    use crate::testkit::MemFs;

    for workers in [1, 4] {
        for excluded in [true, false] {
            for replace in [false, true] {
                let fs = Arc::new(MemFs::new());
                fs.mkdir_all("/r")
                    .fifo("/r/pipe")
                    .link("/r/pipe", "/r/peer");

                let scan = gated_pipe_scan(&fs, workers, excluded, || {
                    if replace {
                        fs.other("/r/pipe").set_nlink("/r/peer", 1);
                    }
                });
                let root = &scan.roots()[1];
                assert_eq!(root.status == RootStatus::Covered, !excluded);
                let parent = scan.node(scan.roots()[0].node.unwrap());
                let peer = parent.child(b"peer").unwrap();
                let retained = scan.node(peer);
                let paths = retained.link_group().map_or(1, |g| g.paths);

                // A covered original is evidence only. An excluded name
                // still has its own tree, charged exactly once.
                assert_eq!(paths, if replace && !excluded { 1 } else { 2 });
                assert_eq!(retained.nlink(), if replace { 1 } else { 2 });
                check_pipe_review(&scan, peer, !replace);
            }
        }
    }
}

#[test]
fn an_excluded_fifo_name_still_requires_a_link() {
    use crate::scanner::{Engine, Exclude, ScanOptions};
    use crate::testkit::MemFs;

    for nlink in [2, 1] {
        let fs = Arc::new(MemFs::new());
        fs.mkdir_all("/r")
            .fifo("/r/pipe")
            .link("/r/pipe", "/r/peer")
            .set_nlink("/r/peer", nlink);
        let mut opts = ScanOptions::new(vec!["/r".into()]);
        opts.exclude = Exclude::new(&["/r/pipe"]).unwrap();
        let scan = Arc::new(
            Engine::new(fs, 2)
                .scan(&opts, &CancelToken::new(), None)
                .unwrap(),
        );
        let parent = scan.node(scan.roots()[0].node.unwrap());
        let peer = parent.child(b"peer").unwrap();
        assert_eq!(
            scan.node(parent.child(b"pipe").unwrap()).state(),
            State::Excluded
        );
        assert_eq!(scan.node(peer).link_group().map_or(1, |g| g.paths), 1);
        assert_eq!(scan.totals().others, 1);
        check_pipe_review(&scan, peer, nlink == 2);
    }
}

#[test]
fn a_missing_fifo_root_stays_in_the_report_but_blocks_review() {
    use crate::scanner::{Engine, ScanOptions};
    use crate::storage::RootStatus;
    use crate::testkit::MemFs;

    for workers in [1, 4] {
        let fs = Arc::new(MemFs::new());
        fs.mkdir_all("/r").fifo("/r/pipe");
        let opts = ScanOptions::new(vec!["/r/pipe".into()]);
        let direct = Arc::new(
            Engine::new(fs.clone(), workers)
                .scan(&opts, &CancelToken::new(), None)
                .unwrap(),
        );
        check_pipe_review(&direct, direct.roots()[0].node.unwrap(), true);

        let scan = gated_pipe_scan(&fs, workers, false, || fs.remove("/r/pipe"));
        let root = &scan.roots()[1];
        assert_eq!(root.status, RootStatus::Scanned);
        let id = root.node.unwrap();
        assert_eq!(scan.node(id).kind(), Kind::Other);
        assert_eq!(
            scan.node(id).file_id(),
            direct.node(direct.roots()[0].node.unwrap()).file_id()
        );
        check_pipe_review(&scan, id, false);
    }
}
