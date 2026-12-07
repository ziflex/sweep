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
