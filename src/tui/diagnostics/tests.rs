use super::*;
use crate::platform::{FsError, Kind, Meta};
use crate::storage::{ScanBuilder, ScanInfo, State};
use std::cell::Cell;

#[test]
fn raw_order_warning_flags_and_cancellation_preserve_distinct_sources() {
    let mut b = ScanBuilder::new();
    let dir = |ino| Meta {
        ino,
        kind: Kind::Dir,
        ..Meta::default()
    };
    let internal = b.add_tree(b"/\xff", &dir(1), State::Unreadable).unwrap();
    let changed = b.add_tree(b"/a", &dir(2), State::Unreadable).unwrap();
    let mut issue = Issue {
        op: IssueOp::Readdir,
        err: FsError::os(SysOp::Internal, 0),
        warning: false,
    };
    b.add_issue(internal, issue);
    issue.err = FsError::identity_changed();
    b.add_issue(changed, issue);
    issue.err = FsError::os(SysOp::Lstat, libc::ENOENT);
    issue.op = IssueOp::Lstat;
    issue.warning = true;
    b.add_issue(changed, issue);
    // Identical spelling alone must never turn a failed lookup into a jump.
    let failed = RootRecord {
        requested: "/a".into(),
        path: Some("/a".into()),
        issue: Some(Issue {
            op: IssueOp::Resolve,
            warning: false,
            ..issue
        }),
        status: RootStatus::Missing,
        node: None,
    };
    let scan = b.finish(vec![failed], ScanInfo::default());
    let build = |stop| {
        let polls = Cell::new(0);
        let result = Index::build(&scan, &[0], &Projection::default(), &|| {
            polls.set(polls.get() + 1);
            polls.get() == stop
        });
        (result, polls.get())
    };
    let (index, polls) = build(0);
    let index = index.unwrap();
    assert_eq!(index.scan, *scan.identity());
    assert_eq!(
        (index.all.unreadable, index.all.roots, index.all.warnings),
        (2, 1, 1)
    );
    assert_eq!(index.by_root[&Source::Root(0)].all, [0]);
    assert_eq!(index.records[0].cause(), Cause::Missing);
    assert_eq!(index.records[1].source, Source::Node(changed));
    assert_eq!(index.records[2].path, b"/\xff");
    assert_eq!(index.records[2].cause(), Cause::Internal);
    assert!(index.records[3].parent_only());
    assert_eq!(index.all.causes[&Cause::Changed], [1, 3]);
    for stop in 1..=polls {
        assert!(build(stop).0.is_none());
    }
}

/// Linux's `automount_not_triggered` is a cause of its own, grouped between
/// a symlink and other read failures, and never an unexpected failure.
#[test]
fn automount_refusal_is_its_own_cause() {
    let mut b = ScanBuilder::new();
    let dir = |ino| Meta {
        ino,
        kind: Kind::Dir,
        ..Meta::default()
    };
    let auto = b.add_tree(b"/auto", &dir(1), State::Unreadable).unwrap();
    let io = b.add_tree(b"/io", &dir(2), State::Unreadable).unwrap();
    let issue = |err| Issue {
        op: IssueOp::Readdir,
        err,
        warning: false,
    };
    b.add_issue(auto, issue(FsError::automount_not_triggered()));
    b.add_issue(io, issue(FsError::os(SysOp::Open, libc::EIO)));
    let scan = b.finish(Vec::new(), ScanInfo::default());
    let index = Index::build(&scan, &[], &Projection::default(), &|| false).unwrap();
    assert_eq!(index.records[0].source, Source::Node(auto));
    assert_eq!(index.records[0].cause(), Cause::Automount);
    assert_eq!(Cause::Automount.label(), "Automount not entered");
    assert_eq!(index.records[1].cause(), Cause::Other);
    assert!(Cause::Symlink < Cause::Automount && Cause::Automount < Cause::Other);
    assert_eq!(
        index.all.causes.iter().collect::<Vec<_>>(),
        [(&Cause::Automount, &vec![0]), (&Cause::Other, &vec![1])]
    );
    assert_eq!(index.all.unreadable, 2);
}
