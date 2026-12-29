use super::*;
use crate::platform::{Kind, Meta};

fn meta(kind: Kind, ino: u64, alloc: u64) -> Meta {
    Meta {
        kind,
        dev: 1,
        ino,
        nlink: 1,
        size: alloc / 2,
        allocated: alloc,
        btime: 7,
        ..Meta::default()
    }
}

fn child<'a>(name: &'a [u8], m: &'a Meta, state: State) -> ChildSpec<'a> {
    ChildSpec {
        name,
        meta: Some(m),
        kind: m.kind,
        state,
    }
}

#[test]
fn record_is_compact() {
    assert_eq!(std::mem::size_of::<builder::NodeRecord>(), 88);
    assert_eq!(std::mem::size_of::<Issue>(), 12);
}

#[test]
fn attached_roots_preserve_disagreement_across_arena_and_recorded_parents() {
    let outside = AllocId {
        dev: 1,
        ino: 99,
        btime: 7,
    };
    let parent = AllocId { ino: 1, ..outside };

    for drift in [None, Some(0), Some(1)] {
        let mut b = ScanBuilder::new();
        let dir = meta(Kind::Dir, 1, 0);
        let file = meta(Kind::File, 2, 2);
        let tree = b.add_tree(b"/r", &dir, State::Scanned).unwrap();
        b.root_parents.insert(tree, [outside].into());
        let item = b
            .add_children(tree, [child(b"f", &file, State::Scanned)])
            .unwrap();
        let resolved = crate::platform::Resolved {
            path: "/r/f".into(),
            meta: file,
            parent: Some(dir.id()),
            name: Some(b"f".to_vec()),
        };
        let mut chain = [parent, outside];

        if let Some(i) = drift {
            chain[i].btime += 1;
        }

        assert_eq!(
            b.attached_conflict(item, &resolved, chain.into_iter()),
            drift.map(|i| RootConflict::At(i + 1))
        );
        assert_eq!(
            b.attached_conflict(item, &resolved, [parent, outside].into_iter()),
            None
        );
        assert_eq!(
            b.attached_conflict(item, &resolved, [parent].into_iter()),
            Some(RootConflict::Incomplete)
        );
        let mut changed = resolved;
        changed.meta.btime += 1;
        assert_eq!(
            b.attached_conflict(item, &changed, [parent, outside].into_iter()),
            Some(RootConflict::At(0))
        );
        b.root_parents.remove(&tree);
        assert_eq!(
            b.attached_conflict(item, &changed, [parent, outside].into_iter()),
            Some(RootConflict::Incomplete)
        );
    }
}

#[test]
fn attribution_skips_and_paths() {
    let mut b = ScanBuilder::new();
    let root = b
        .add_tree(b"/r", &meta(Kind::Dir, 1, 0), State::Scanned)
        .unwrap();
    let a = meta(Kind::File, 10, 4096);
    let excl = meta(Kind::Dir, 11, 999);
    let sub = meta(Kind::Dir, 12, 0);
    let first = b
        .add_children(
            root,
            [
                child(b"a", &a, State::Scanned),
                child(b"excl", &excl, State::Excluded),
                child(b"sub", &sub, State::Scanned),
            ],
        )
        .unwrap();
    let sub_id = NodeId(first.0 + 2);
    b.add_children(sub_id, [child(b"b", &a, State::Scanned)])
        .unwrap(); // same identity as "a"
    let r = b.finish(Vec::new(), ScanInfo::default());
    let s = r.node(root).stats();
    assert_eq!((s.files, s.dirs, s.skipped), (2, 1, 1));
    assert_eq!(s.allocated, 8192);
    assert_eq!(s.unique, 4096);
    assert!(s.complete());
    assert!(r.node(first).counted());
    assert!(!r.node(NodeId(sub_id.0 + 1)).counted());
    assert_eq!(*r.totals(), s);
    assert_eq!(
        r.node(NodeId(sub_id.0 + 1)).path(),
        std::path::PathBuf::from("/r/sub/b")
    );
    let leaf = r.node(first).stats();
    assert_eq!((leaf.allocated, leaf.unique), (4096, 4096));
}

#[test]
fn inode_reuse_with_different_birth_time_is_not_merged() {
    let mut b = ScanBuilder::new();
    let root = b
        .add_tree(b"/r", &meta(Kind::Dir, 1, 0), State::Scanned)
        .unwrap();
    let x = meta(Kind::File, 10, 4096);
    let y = Meta { btime: 8, ..x }; // same (dev, ino), different file
    b.add_children(
        root,
        [
            child(b"x", &x, State::Scanned),
            child(b"y", &y, State::Scanned),
        ],
    )
    .unwrap();
    let r = b.finish(Vec::new(), ScanInfo::default());
    assert_eq!(r.totals().unique, 8192);
}

#[test]
fn incompleteness_and_issue_counters() {
    let mut b = ScanBuilder::new();
    let root = b
        .add_tree(b"/", &meta(Kind::Dir, 1, 0), State::Scanned)
        .unwrap();
    let d = meta(Kind::Dir, 2, 0);
    let f = meta(Kind::File, 3, 10);
    let first = b
        .add_children(
            root,
            [
                child(b"d", &d, State::Unreadable),
                child(b"f", &f, State::Scanned),
            ],
        )
        .unwrap();
    let err = crate::platform::FsError::os(crate::platform::SysOp::Open, libc::EPERM);
    b.add_issue(
        first,
        Issue {
            op: IssueOp::Readdir,
            err,
            warning: false,
        },
    );
    b.add_issue(
        NodeId(first.0 + 1),
        Issue {
            op: IssueOp::Lstat,
            err,
            warning: true,
        },
    );
    let r = b.finish(Vec::new(), ScanInfo::default());
    let s = r.node(root).stats();
    assert!(!s.complete());
    assert_eq!((s.unreadable, s.errors, s.warnings), (1, 1, 1));
    assert!(!r.complete());
    assert_eq!(r.issues_in_order().len(), 2);
    assert_eq!(
        r.node(NodeId(first.0 + 1)).path(),
        std::path::PathBuf::from("/f")
    );
}

#[test]
fn non_utf8_names_and_child_lookup() {
    let mut b = ScanBuilder::new();
    let root = b
        .add_tree(b"/r", &meta(Kind::Dir, 1, 0), State::Scanned)
        .unwrap();
    let f = meta(Kind::File, 3, 10);
    let g = meta(Kind::File, 4, 10);
    let first = b
        .add_children(
            root,
            [
                child(b"a\xff", &f, State::Scanned),
                child(b"\xfe", &g, State::Scanned),
            ],
        )
        .unwrap();
    let r = b.finish(Vec::new(), ScanInfo::default());
    assert_eq!(r.node(root).child(b"\xfe"), Some(NodeId(first.0 + 1)));
    let mut p = Vec::new();
    r.node(first).path_bytes(&mut p);
    assert_eq!(p, b"/r/a\xff");
    let idx = r.identity_index();
    assert_eq!(idx.len(), 3);
}

#[test]
fn not_scanned_directories_are_incomplete() {
    let mut b = ScanBuilder::new();
    let root = b
        .add_tree(b"/r", &meta(Kind::Dir, 1, 0), State::Scanned)
        .unwrap();
    let d = meta(Kind::Dir, 2, 0);
    b.add_children(root, [child(b"pending", &d, State::NotScanned)])
        .unwrap();
    let r = b.finish(Vec::new(), ScanInfo::default());
    assert_eq!(r.totals().not_scanned, 1);
    assert!(!r.totals().complete());
}

#[test]
fn child_lookup_is_exact_bytewise() {
    let mut b = ScanBuilder::new();
    let root = b
        .add_tree(b"/r", &meta(Kind::Dir, 1, 0), State::Scanned)
        .unwrap();
    let f = meta(Kind::File, 2, 0);
    let names: Vec<Vec<u8>> = (0..37u8)
        .map(|i| vec![b'a' + i % 26, b'0' + i / 26])
        .collect();
    let mut sorted = names.clone();
    sorted.sort();
    b.add_children(root, sorted.iter().map(|n| child(n, &f, State::Scanned)))
        .unwrap();
    let leaf = NodeId(1);
    let r = b.finish(Vec::new(), ScanInfo::default());
    let n = r.node(root);
    for name in &names {
        let id = n.child(name).expect("present");
        assert_eq!(r.node(id).name_bytes(), &name[..]);
    }
    assert_eq!(n.child(b"zz"), None);
    assert_eq!(n.child(b""), None);
    assert_eq!(n.child(b"A0"), None, "no case folding");
    assert_eq!(r.node(leaf).child(b"a0"), None, "no children");
}

#[test]
fn link_groups_record_every_path_of_a_possibly_shared_identity() {
    let mut b = ScanBuilder::new();
    let root = b
        .add_tree(b"/r", &meta(Kind::Dir, 1, 0), State::Scanned)
        .unwrap();
    let one = meta(Kind::File, 10, 4096); // seen once with nlink 1: no group
    let a1 = meta(Kind::File, 20, 4096); // first sighting: nlink 1
    let a2 = Meta { nlink: 2, ..a1 }; // second sighting: nlink 2
    let ext = Meta {
        nlink: 3,
        ..meta(Kind::File, 30, 4096)
    }; // links outside the scan
    let excl = Meta {
        nlink: 2,
        ..meta(Kind::File, 20, 4096)
    }; // skipped by policy: not an observed path
    b.add_children(
        root,
        [
            child(b"a1", &a1, State::Scanned),
            child(b"a2", &a2, State::Scanned),
            child(b"ext", &ext, State::Scanned),
            child(b"one", &one, State::Scanned),
            child(b"x", &excl, State::Excluded),
        ],
    )
    .unwrap();
    let r = b.finish(Vec::new(), ScanInfo::default());
    assert_eq!(r.link_groups(), 2);
    let id = |ino, btime| AllocId { dev: 1, ino, btime };
    assert_eq!(
        r.link_group(id(20, 7)),
        Some(LinkGroup {
            paths: 2,
            nlink_min: 1,
            nlink_max: 2
        })
    );
    assert_eq!(
        r.link_group(id(30, 7)),
        Some(LinkGroup {
            paths: 1,
            nlink_min: 3,
            nlink_max: 3
        })
    );
    assert_eq!(r.link_group(id(10, 7)), None);
    assert_eq!(
        r.link_group(id(20, 8)),
        None,
        "birth time is part of the key"
    );
    assert_eq!(
        r.link_group(AllocId {
            dev: 9,
            ino: 20,
            btime: 7
        }),
        None
    );
    // Node accessors agree with the result-level lookup.
    let a1n = r.node(r.node(root).child(b"a1").unwrap());
    assert_eq!(a1n.alloc_id(), Some(id(20, 7)));
    assert_eq!(a1n.link_group(), r.link_group(id(20, 7)));
    let xn = r.node(r.node(root).child(b"x").unwrap());
    assert_eq!(xn.alloc_id(), None, "skipped entries own no allocation");
    assert!(xn.object_id().is_some(), "but still name an object");
    assert_eq!(
        r.node(root).alloc_id(),
        None,
        "directories own no shared allocation"
    );
    // Unique attribution is unchanged: one owner per identity.
    assert_eq!(r.totals().unique, 3 * 4096);
}

#[test]
fn filesystem_boundaries_need_examined_entries_and_cost_nothing_when_absent() {
    // /r (dev 1) ├ m (dev 2, no flag) └ g  ├ n (no metadata) ├ s (dev 1, flag)
    let mut b = ScanBuilder::new();
    let root = b
        .add_tree(b"/r", &meta(Kind::Dir, 1, 0), State::Scanned)
        .unwrap();
    let mut m = meta(Kind::Dir, 2, 0);
    m.dev = 2;
    let mut s = meta(Kind::Dir, 3, 0);
    s.mount_point = true;
    let first = b
        .add_children(
            root,
            [
                child(b"m", &m, State::Scanned),
                ChildSpec {
                    name: b"n",
                    meta: None,
                    kind: Kind::Dir,
                    state: State::Unreadable,
                },
                child(b"s", &s, State::Scanned),
            ],
        )
        .unwrap();
    let mut g = meta(Kind::File, 5, 10);
    g.dev = 2;
    b.add_children(first, [child(b"g", &g, State::Scanned)])
        .unwrap();
    let r = b.finish(Vec::new(), ScanInfo::default());
    let at = |name: &[u8]| r.node(r.node(root).child(name).unwrap());
    assert!(at(b"m").is_fs_boundary(), "device change");
    assert!(at(b"s").is_fs_boundary(), "mount flag on the same device");
    assert!(
        !at(b"n").is_fs_boundary(),
        "unexamined: no device to compare"
    );
    let g = r.node(at(b"m").id()).children().next().unwrap();
    assert!(!r.node(g).is_fs_boundary(), "same device as its parent");
    assert_eq!(r.node(root).fs_boundaries_below(), 2);
    assert_eq!(at(b"m").fs_boundaries_below(), 0);
    assert!(
        !r.node(root).is_fs_boundary(),
        "a root only by flag or state"
    );

    // Without boundaries: no side table at all; with one, four bytes per
    // directory.
    let build = |flag: bool| {
        let mut b = ScanBuilder::new();
        let root = b
            .add_tree(b"/r", &meta(Kind::Dir, 1, 0), State::Scanned)
            .unwrap();
        let mut d = meta(Kind::Dir, 2, 0);
        d.mount_point = flag;
        b.add_children(root, [child(b"d", &d, State::Scanned)])
            .unwrap();
        (b.finish(Vec::new(), ScanInfo::default()), root)
    };
    let ((plain, root), (one, _)) = (build(false), build(true));
    assert_eq!(plain.node(root).fs_boundaries_below(), 0);
    assert_eq!(one.node(root).fs_boundaries_below(), 1);
    assert_eq!(
        one.memory_usage().dir_stats - plain.memory_usage().dir_stats,
        2 * 4
    );
}
