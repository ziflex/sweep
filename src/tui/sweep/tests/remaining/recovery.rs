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
    assert!(report.contains("1 confirmed removed") && report.contains("1 failed call"));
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
    let (mut t, log) = reviewed(&fs, Behavior::Fail(1));
    mark(&mut t, "/r/build/cache/locked/b");
    prepare(&mut t, "W", Page::Blocked);
    prepare(&mut t, "s", Page::Confirm);
    check_marks(
        &t,
        &["/r/build/a", "/r/build/cache/ok", "/r/build/z", "/r/other"],
    );
    accept(&mut t);
    finished(&mut t);
    let kept = ["/r/build/cache/ok", "/r/build/z", "/r/other"];
    check_marks(&t, &kept);

    // A new review of the kept marks repeats the checks of the folder that
    // was split. It adds no removal and no blocked group.
    let mut expected = vec![(node(&t, "/r/build"), 0)];
    expected.extend(kept.map(|p| (node(&t, p), 0)));
    log.roots.lock().unwrap().clear();
    log.attempts.lock().unwrap().clear();
    t.render();
    t.key(KeyCode::Esc);
    let review = prepare(&mut t, "W", Page::Confirm);
    assert!(review.contains("4 entries · 3 roots"), "{review}");
    accept(&mut t);
    finished(&mut t);
    assert_eq!(*log.roots.lock().unwrap(), expected);
    assert_eq!(log.attempts.lock().unwrap().len(), 2);
    check_marks(&t, &["/r/build/z", "/r/other"]);
}

const DENIED: engine::Attempt = engine::Attempt {
    call: Err(libc::EACCES),
    observed: engine::Observation::VerifiedRemains,
    uncertainty: None,
};

#[test]
fn verified_denial_keeps_one_branch_and_finishes_the_other_five_removals() {
    let fs = workload();
    let (mut t, log) = reviewed(&fs, Behavior::Calls(&[(1, DENIED)]));
    t.resize(110, 32);
    let generation = t.app().generation;
    let paths = [
        "/r/build/a",
        "/r/build/cache/locked/a",
        "/r/build/cache/locked/b",
        "/r/build/cache/locked",
        "/r/build/cache/ok",
        "/r/build/cache",
        "/r/build/z",
        "/r/build",
        "/r/other/log",
        "/r/other",
    ];
    let order = paths.map(|p| node(&t, p));
    let calls = [0, 1, 4, 6, 8, 9].map(|i| order[i]);
    let mut gate = refresh::blocked(&mut t, &fs);
    assert_eq!(*log.attempts.lock().unwrap(), calls);
    let record = t.app().sweep.record.clone().unwrap();
    assert_eq!(record.report.as_ref().unwrap().request.order(), order);
    let data = t.app().data.as_ref().unwrap();
    let prior = data.result.clone();
    let projection = data.projection.clone();
    let states = [
        "removed", "failed", "skipped", "kept", "removed", "kept", "removed", "kept", "removed",
        "removed",
    ];

    for (id, state) in order.into_iter().zip(states) {
        assert_eq!(projection.status(id), Some(state));
        assert_eq!(projection.hidden(id), state == "removed");
    }

    assert!(!projection.unknown(None));
    assert_eq!(projection.totals(&prior).logical, 6);
    check_marks(&t, &["/r/build"]);
    assert_eq!(t.app().selection.totals.logical, 6);
    let summary = record.summary();

    for text in [
        "Partially completed",
        "5 confirmed removed",
        "1 failed call",
        "1 skipped",
        "3 kept",
        "0 uncertain",
        "0 unattempted",
        "Permission denied",
        paths[1],
    ] {
        assert!(summary.contains(text), "{text}\n{summary}");
    }

    let screen = t.render();

    for (path, state) in paths.iter().zip(states) {
        assert!(screen.contains(&format!("{state}  {path}")), "{screen}");
    }

    gate.release();
    finished(&mut t);
    let fresh = t.app().result().unwrap();
    assert_eq!(projection.totals(&prior), fresh.totals());

    for (i, path) in paths.iter().enumerate() {
        let live = fresh.entry_points().find(path.as_bytes());
        assert_eq!(live.is_none(), projection.hidden(order[i]));
        if let Some(id) = live {
            let old = prior.node(order[i]);
            assert_eq!(fresh.node(id).object_id(), old.object_id());
            assert_eq!(fresh.node(id).stats(), projection.stats(&old));
        }
    }

    check_marks(&t, &["/r/build"]);
    capture("continued", &t.render());
    t.resize(40, 10);
    capture("continued-40x10", &t.render());
    t.key(KeyCode::End);
    assert!(t.render().contains("removed  /r/other"));
    t.resize(110, 32);
    t.render();
    t.key(KeyCode::Esc);
    assert!(t.render().contains("1 kept · 0 dropped"));
    t.chars("V");
    let replay = t.render();
    assert_eq!(t.app().sweep.record.as_ref().unwrap().summary(), summary);
    assert_eq!(
        screen.lines().take(17).collect::<Vec<_>>(),
        replay.lines().take(17).collect::<Vec<_>>()
    );
    assert_eq!(t.app().generation, generation + 1);
    assert_eq!(*log.attempts.lock().unwrap(), calls);
    assert_eq!(log.factories.load(Ordering::SeqCst), 1);
}

#[test]
fn repeated_denials_group_examples_without_entering_skipped_trees() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/build/left/a", 1, 2)
        .file("/r/build/left/z/sub/leaf", 2, 4)
        .file("/r/build/middle/a", 4, 8)
        .file("/r/build/middle/b", 8, 16)
        .file("/r/build/z", 16, 32)
        .file("/r/other/log", 32, 64);
    let (mut t, log) = reviewed(&fs, Behavior::Calls(&[(0, DENIED), (1, DENIED)]));
    mark(&mut t, "/r/build/left/a");
    mark(&mut t, "/r/build/middle/b");
    mark(&mut t, "/r/build/z");
    let mut gate = refresh::blocked(&mut t, &fs);
    let calls = [
        "/r/build/left/a",
        "/r/build/middle/a",
        "/r/build/z",
        "/r/other/log",
        "/r/other",
    ]
    .map(|p| node(&t, p));
    assert_eq!(*log.attempts.lock().unwrap(), calls);

    for path in [
        "/r/build/left/z",
        "/r/build/left/z/sub",
        "/r/build/left/z/sub/leaf",
        "/r/build/middle/b",
    ] {
        assert!(!log.checked.lock().unwrap().contains(&node(&t, path)));
    }

    let record = t.app().sweep.record.as_ref().unwrap();
    assert_eq!(record.outcome, Outcome::Partial);
    assert!(
        record
            .counts
            .contains("2 failed calls · 4 skipped · 3 kept")
    );
    assert!(
        record
            .detail
            .contains("2 × Permission denied (EACCES) · example /r/build/left/a")
    );
    assert!(!record.detail.contains("/r/build/middle/a"));
    assert!((0..record.len()).any(|i| {
        record
            .entry(i)
            .unwrap()
            .contains("failed  /r/build/middle/a · Permission denied (EACCES)")
    }));
    let wanted = ["/r/build", "/r/build/left/a", "/r/build/middle/b"];
    check_marks(&t, &wanted);
    assert_eq!(t.app().selection.totals.logical, 15);
    let d = t.app().data.as_ref().unwrap();
    let estimate = *d.projection.totals(&d.result);
    gate.release();
    finished(&mut t);
    check_marks(&t, &wanted);
    assert_eq!(&estimate, t.app().result().unwrap().totals());
    t.render();
    t.key(KeyCode::Esc);
    t.resize(40, 10);
    prompt(&mut t);
    assert!(
        t.render()
            .contains("denied items and delete other entries.")
    );
    t.key(KeyCode::End);
    assert!(t.render().contains("/r/build"));
    t.key(KeyCode::Enter);
    assert_eq!(log.factories.load(Ordering::SeqCst), 1);
}

#[test]
fn every_denied_root_stays_selected_and_snapshot_exclusions_stay_out() {
    let (mut t, log) = two_blocked(Behavior::Calls(&[(0, DENIED), (1, DENIED), (2, DENIED)]));
    prepare(&mut t, "W", Page::Blocked);
    prepare(&mut t, "s", Page::Confirm);
    let expected = ["/r/c", "/r/d", "/r/e"];
    let roots = expected.map(|p| node(&t, p));
    accept(&mut t);
    finished(&mut t);
    assert_eq!(*log.attempts.lock().unwrap(), roots);
    check_marks(&t, &expected);
    let record = t.app().sweep.record.as_ref().unwrap();
    assert_eq!(record.outcome, Outcome::Failed);
    assert!(record.counts.contains(
        "0 confirmed removed · 3 failed calls · 0 uncertain · 0 unattempted · 2 excluded at review"
    ));
    assert!(record.detail.contains("3 × Permission denied"));
    assert!(!t.render().contains("Removal complete"));

    let fs = workload();
    fs.set_mode("/r/build/cache/locked", 0o555);
    let (mut t, log) = reviewed(&fs, Behavior::Calls(&[(1, DENIED)]));
    prepare(&mut t, "W", Page::Blocked);
    prepare(&mut t, "s", Page::Confirm);
    let calls = [
        "/r/build/a",
        "/r/build/cache/ok",
        "/r/build/z",
        "/r/other/log",
        "/r/other",
    ]
    .map(|p| node(&t, p));
    accept(&mut t);
    finished(&mut t);
    assert_eq!(*log.attempts.lock().unwrap(), calls);
    check_marks(&t, &["/r/build/cache/ok"]);
    let r = t.app().sweep.record.as_ref().unwrap();
    assert!(r.summary().contains("1 excluded at review"));
    assert!(r.summary().contains("4 confirmed removed · 1 failed call"));
}

#[test]
fn later_uncertainty_keeps_prior_outcomes_and_withholds_covering_marks() {
    const LOST: engine::Attempt = engine::Attempt {
        call: Err(libc::EPERM),
        observed: engine::Observation::Unknown,
        uncertainty: Some(engine::Error::MountChanged),
    };
    let fs = workload();
    let (mut t, log) = reviewed(&fs, Behavior::Calls(&[(1, DENIED), (2, LOST)]));

    for p in ["/r/build/cache/locked", "/r/build/cache/ok", "/r/build/z"] {
        mark(&mut t, p);
    }

    let mut gate = refresh::blocked(&mut t, &fs);
    let attempts =
        ["/r/build/a", "/r/build/cache/locked/a", "/r/build/cache/ok"].map(|p| node(&t, p));
    assert_eq!(*log.attempts.lock().unwrap(), attempts);
    let record = t.app().sweep.record.as_ref().unwrap();
    assert_eq!(record.outcome, Outcome::PartiallyUncertain);
    let summary = record.summary();

    for part in [
        "1 confirmed removed · 2 failed calls · 1 skipped · 1 kept · 1 uncertain · 5 unattempted",
        "Permission denied (EACCES)",
        "Operation not permitted (EPERM)",
        "mount changed",
        "/r/build/cache/ok",
        "effect unknown",
    ] {
        assert!(summary.contains(part), "{part}\n{summary}");
    }

    let projection = &t.app().data.as_ref().unwrap().projection;
    assert!(projection.hidden(attempts[0]));
    assert_eq!(projection.status(attempts[2]), Some("failed, uncertain"));
    assert!(!projection.hidden(attempts[2]));

    for p in ["/r/build", "/r/build/cache", "/r/build/cache/ok"] {
        assert!(projection.unknown(Some(node(&t, p))));
    }

    let wanted = ["/r/build/cache/locked", "/r/build/z", "/r/other"];
    check_marks(&t, &wanted);

    for p in wanted {
        assert!(!projection.unknown(Some(node(&t, p))));
    }

    gate.release();
    finished(&mut t);
    check_marks(&t, &wanted);
    assert_eq!(log.factories.load(Ordering::SeqCst), 1);
}

#[test]
fn hard_link_names_survive_without_inheriting_marks_or_unique_estimates() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/build/a", 10, 32)
        .link("/r/build/a", "/r/build/locked/name")
        .link("/r/build/a", "/r/build/z")
        .link("/r/build/a", "/r/outside")
        .file("/r/other/log", 12, 64);
    let (mut t, log) = reviewed(&fs, Behavior::Calls(&[(1, DENIED)]));
    mark(&mut t, "/r/build/a");
    mark(&mut t, "/r/build/locked/name");
    let mut gate = refresh::blocked(&mut t, &fs);
    let d = t.app().data.as_ref().unwrap();
    let p = &d.projection;
    let old = *p.totals(&d.result);
    assert!(p.unique_pending());
    assert_eq!((old.logical, old.allocated), (20, 64));

    for path in ["/r/build/a", "/r/build/z"] {
        assert!(p.hidden(node(&t, path)));
    }

    for path in ["/r/build/locked/name", "/r/outside"] {
        assert!(!p.hidden(node(&t, path)));
    }

    let wanted = ["/r/build", "/r/build/locked/name"];
    check_marks(&t, &wanted);
    fs.set_nlink("/r/outside", 2);
    gate.release();
    finished(&mut t);
    check_marks(&t, &wanted);
    let fresh = t.app().result().unwrap().totals();
    assert_eq!(
        (old.logical, old.allocated),
        (fresh.logical, fresh.allocated)
    );
    assert_eq!(fresh.unique, 32);
    assert_eq!(log.attempts.lock().unwrap().len(), 5);
}
