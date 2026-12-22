//! Confirmed marks during the mandatory refresh. Only the backend is scripted.

use super::*;
use crate::tui::{driver::DriverEvent, reconcile::Reason};

fn workload() -> Arc<MemFs> {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/build/a", 1, 1)
        .file("/r/build/cache/locked/a", 2, 2)
        .file("/r/build/cache/locked/b", 4, 4)
        .file("/r/build/cache/ok", 8, 8)
        .file("/r/build/z", 16, 16)
        .file("/r/other/log", 32, 32);
    fs
}

fn reviewed(fs: &Arc<MemFs>, behavior: Behavior) -> (Harness, Arc<Log>) {
    let (mut t, log) = setup(fs.clone(), behavior);
    mark(&mut t, "/r/build");
    mark(&mut t, "/r/other");
    (t, log)
}

fn check_marks(t: &Harness, expected: &[&str]) {
    let ids = expected.iter().map(|path| node(t, path)).collect();
    assert_eq!(t.app().selection.set, ids);
    assert_eq!(t.app().selection.totals.selected, expected.len());
    assert_eq!(t.app().selection.rows.len(), expected.len());
}

#[test]
fn ten_entries_recover_the_unfinished_marks() {
    let fs = workload();
    let (mut t, log) = reviewed(&fs, Behavior::Fail(1));
    let generation = t.app().generation;
    let expected = ["/r/build/a", "/r/build/cache/locked/a"].map(|p| node(&t, p));
    let mut gate = refresh::blocked(&mut t, &fs);
    let report = t.render();
    assert!(report.contains("1 confirmed removed") && report.contains("1 failed calls"));
    assert!(report.contains("0 uncertain") && report.contains("8 unattempted"));
    assert!(report.contains("/r/build/cache/locked/a"));
    assert_eq!(*log.attempts.lock().unwrap(), expected);
    assert!(t.app().sweep.binding.is_none() && t.app().sweep.preview.is_none());
    check_marks(&t, &["/r/build", "/r/other"]);
    assert_eq!(t.app().selection.totals.logical, 62);
    gate.release();
    finished(&mut t);
    check_marks(&t, &["/r/build", "/r/other"]);
    assert_eq!(t.app().generation, generation + 1);
    t.render();
    t.key(KeyCode::Esc);
    assert!(t.render().contains("2 kept · 0 dropped"));
    t.chars("V");
    assert!(t.render().contains("8 unattempted"));
    assert_eq!(log.factories.load(Ordering::SeqCst), 1);
}

#[test]
fn unmark_clear_and_new_marks_win_through_retry_and_replay() {
    for clear in [false, true] {
        let fs = workload();
        fs.file("/r/new", 64, 64);
        let (mut t, log) = reviewed(&fs, Behavior::Fail(0));
        let mut gate = refresh::blocked(&mut t, &fs);
        let generation = t.app().generation;
        assert!(t.render().contains("0 confirmed removed"));
        check_marks(&t, &["/r/build", "/r/other"]);
        t.key(KeyCode::Esc);
        t.chars("4");
        assert!(t.render().contains("2 selected"));

        if clear {
            t.chars("Uy");
        } else {
            t.chars("-");
        }

        let wanted = if clear {
            vec!["/r/new"]
        } else {
            vec!["/r/new", "/r/other"]
        };

        t.chars("2");
        mark(&mut t, "/r/new");
        check_marks(&t, &wanted);
        t.chars("V");
        t.render();
        t.send(Msg::Driver(DriverEvent::Failed {
            generation,
            message: "injected".into(),
            interrupted: false,
        }));
        assert!(t.render().contains("Refresh incomplete"));
        t.key(KeyCode::Esc);
        t.chars("W");
        assert!(t.app().sweep.binding.is_none());
        let mut retry = fs.gate_resolve("/r");
        gate.release();
        t.render();
        t.chars("r");
        retry.entered.recv_timeout(WAIT).unwrap();
        t.send(Msg::Driver(DriverEvent::Failed {
            generation,
            message: "stale".into(),
            interrupted: false,
        }));
        assert!(t.app().refreshing());
        t.chars("V");
        t.render();
        check_marks(&t, &wanted);
        retry.release();
        finished(&mut t);
        t.render();
        t.key(KeyCode::Enter);
        check_marks(&t, &wanted);
        assert_eq!(t.app().generation, generation + 1);
        assert_eq!(log.attempts.lock().unwrap().len(), 1);
    }
}

#[test]
fn partial_folder_requires_new_review_and_replaced_marks_are_explained() {
    let fs = workload();
    let (mut t, log) = reviewed(&fs, Behavior::Fail(1));
    mark(&mut t, "/r/build/a");
    mark(&mut t, "/r/build/cache/locked/a");
    let mut gate = refresh::blocked(&mut t, &fs);
    check_marks(&t, &["/r/build", "/r/build/cache/locked/a", "/r/other"]);
    fs.file("/r/build/a", 1, 1).file("/r/build/new", 128, 128);
    fs.reuse_inode("/r/build/cache/locked/a", 2);
    gate.release();
    finished(&mut t);
    check_marks(&t, &["/r/build", "/r/other"]);
    let dropped = &t.app().selection.dropped;
    assert_eq!(dropped.len(), 1);
    assert_eq!(dropped[0].path, b"/r/build/cache/locked/a");
    assert_eq!(dropped[0].reason, Reason::Replaced);
    t.render();
    t.key(KeyCode::Esc);
    assert!(t.render().contains("2 kept · 1 dropped"));
    t.chars("4D");
    assert!(t.render().contains("different object"));
    t.key(KeyCode::Esc);
    prompt(&mut t);
    let p = t.app().sweep.preview.as_ref().unwrap();
    assert_eq!((p.total, p.stats.logical), (11, 191));
    t.key(KeyCode::End);
    let review = t.render();
    assert!(
        review.contains("Current contents") && review.contains("/r/build/new"),
        "{review}"
    );
    t.key(KeyCode::Enter);
    assert_eq!(log.factories.load(Ordering::SeqCst), 1);
}

#[test]
fn uncertainty_withholds_only_covering_marks() {
    for behavior in [Behavior::Unknown, Behavior::Panic] {
        let fs = workload();
        let (mut t, _) = reviewed(&fs, behavior);
        mark(&mut t, "/r/build/a");
        mark(&mut t, "/r/build/cache");
        let mut gate = refresh::blocked(&mut t, &fs);
        check_marks(&t, &["/r/build/cache", "/r/other"]);
        fs.file("/r/build/a", 1, 1);
        gate.release();
        finished(&mut t);
        check_marks(&t, &["/r/build/cache", "/r/other"]);
    }
}

#[test]
fn late_receipt_cannot_replace_a_new_confirmed_request() {
    let fs = workload();
    let (mut t, log) = reviewed(&fs, Behavior::Reject);
    prompt(&mut t);
    accept(&mut t);
    finished(&mut t);
    let old = t.app().sweep.record.clone().unwrap();
    t.render();
    t.key(KeyCode::Esc);
    mark(&mut t, "/r/build");
    check_marks(&t, &["/r/other"]);
    prompt(&mut t);
    accept(&mut t);
    let generation = t.app().generation;
    t.rt.sweep_reply(Ok(worker::Reply::Finished(old, Projection::default())));
    assert_eq!(t.app().sweep.page, Page::Running);
    assert_eq!(t.app().generation, generation);
    finished(&mut t);
    check_marks(&t, &["/r/other"]);
    assert_eq!(t.app().generation, generation + 1);
    assert_eq!(log.factories.load(Ordering::SeqCst), 2);
    assert!(log.attempts.lock().unwrap().is_empty());
}

#[test]
fn reduced_review_recovers_only_confirmed_sibling_marks() {
    let fs = workload();
    fs.set_mode("/r/build/cache/locked", 0o555);
    let (mut t, _) = reviewed(&fs, Behavior::Fail(1));
    mark(&mut t, "/r/build/cache/locked/b");
    prepare(&mut t, "W", Page::Blocked);
    prepare(&mut t, "s", Page::Confirm);
    check_marks(
        &t,
        &["/r/build/a", "/r/build/cache/ok", "/r/build/z", "/r/other"],
    );
    accept(&mut t);
    finished(&mut t);
    check_marks(&t, &["/r/build/cache/ok", "/r/build/z", "/r/other"]);
}
