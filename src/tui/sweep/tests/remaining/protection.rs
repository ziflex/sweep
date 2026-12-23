//! A reduced review marks siblings in place of a folder. Those marks keep
//! the folder's home protection until they are cleared.

use super::*;
use crate::tui::{driver::DriverEvent, reconcile::Reason};

const SIBLINGS: [&str; 2] = ["/r/home/documents", "/r/home/notes"];

fn account() -> Arc<MemFs> {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/home/locked/user/item", 1, 1)
        .set_mode("/r/home/locked", 0o555)
        .file("/r/home/documents/thesis", 1, 1)
        .file("/r/home/notes", 1, 1)
        .file("/r/app/cache/item", 1, 1)
        .set_mode("/r/app/cache", 0o555)
        .file("/r/app/log", 1, 1);
    fs
}

/// Mark the home and stop at the confirmation of its siblings.
fn split(t: &mut Harness) {
    mark(t, "/r/home");
    prepare(t, "W", Page::Blocked);
    let reduced = prepare(t, "s", Page::Confirm);
    assert!(reduced.contains("Kept parent · /r/home"), "{reduced}");
}

fn check_marks(t: &Harness, expected: &[&str]) {
    let ids = expected.iter().map(|p| node(t, p)).collect();
    assert_eq!(t.app().selection.set, ids);
}

/// Confirm the open review. The home check must refuse all of it.
fn refused(t: &mut Harness, log: &Log) {
    accept(t);
    finished(t);
    check_refusal(t, log);
    t.key(KeyCode::Esc);
}

fn check_refusal(t: &mut Harness, log: &Log) {
    let report = t.render();
    assert!(
        report.contains("Rejected before mutation")
            && report.contains("Protected location, home directory")
            && report.contains("0 confirmed removed"),
        "{report}"
    );
    assert!(log.attempts.lock().unwrap().is_empty());

    for path in ["/r/home/documents/thesis", "/r/home/notes"] {
        node(t, path);
    }
}

#[test]
fn split_marks_cannot_bypass_home_protection() {
    // The home is the mark itself, the folder that stays in place, or
    // inside that folder.
    for home in ["/r/home", "/r/home/locked", "/r/home/locked/user"] {
        let (mut t, log) = setup_home(account(), Behavior::Remove, Some(home));
        split(&mut t);
        refused(&mut t, &log);

        // The refused marks survive. So does the reason for refusing them.
        for _ in 0..2 {
            check_marks(&t, &SIBLINGS);
            prepare(&mut t, "W", Page::Confirm);
            refused(&mut t, &log);
        }

        assert_eq!(log.factories.load(Ordering::SeqCst), 3);

        // An item marked by hand inside the home is an ordinary mark.
        t.chars("4Uy2");
        check_marks(&t, &[]);
        let notes = mark(&mut t, "/r/home/notes");
        prepare(&mut t, "W", Page::Confirm);
        accept(&mut t);
        finished(&mut t);
        assert_eq!(*log.attempts.lock().unwrap(), [notes], "{home}");
    }
}

#[test]
fn cancellation_before_the_home_check_keeps_protection() {
    let (tx, entered) = bounded(1);
    let (release, rx) = bounded(1);

    let gate = move |index| {
        if index == 0 {
            tx.send(()).unwrap();
            rx.recv_timeout(WAIT).unwrap();
        }
    };

    let (mut t, log) = setup_with(account(), Behavior::Remove, Some("/r/home"), gate);
    split(&mut t);
    accept(&mut t);
    entered.recv_timeout(WAIT).unwrap();
    t.chars("x");
    assert!(t.app().sweep.cancelling);
    release.send(()).unwrap();
    finished(&mut t);
    let report = t.app().sweep.record.clone().unwrap();
    let stopped = report.report.as_ref().unwrap().stopped.unwrap();
    assert_eq!(stopped, (None, engine::Error::Cancelled.into()));
    t.render();
    t.key(KeyCode::Esc);
    check_marks(&t, &SIBLINGS);
    prepare(&mut t, "W", Page::Confirm);
    refused(&mut t, &log);
}

#[test]
fn edits_and_restored_reviews_keep_split_protection() {
    let (mut t, log) = setup_home(account(), Behavior::Remove, Some("/r/home"));
    split(&mut t);
    refused(&mut t, &log);

    // Marking the folder again and changing one's mind releases nothing.
    mark(&mut t, "/r/home");
    mark(&mut t, "/r/home");
    check_marks(&t, &SIBLINGS);
    prepare(&mut t, "W", Page::Confirm);
    t.key(KeyCode::Enter);

    // A second reduction adds its folder. Cancelling it restores the
    // marks together with the protection they had.
    mark(&mut t, "/r/app");
    let marks = [SIBLINGS[0], SIBLINGS[1], "/r/app"];

    for cancel in [true, false] {
        prepare(&mut t, "W", Page::Blocked);
        prepare(&mut t, "s", Page::Confirm);
        check_marks(&t, &[SIBLINGS[0], SIBLINGS[1], "/r/app/log"]);

        if cancel {
            t.key(KeyCode::Enter);
            check_marks(&t, &marks);
        }
    }

    refused(&mut t, &log);
    mark(&mut t, "/r/app/log");
    mark(&mut t, "/r/home/notes");
    check_marks(&t, &SIBLINGS[..1]);
    prepare(&mut t, "W", Page::Confirm);
    refused(&mut t, &log);

    // Unmarking the last sibling is the same as clearing them all.
    mark(&mut t, "/r/home/documents");
    let notes = mark(&mut t, "/r/home/notes");
    prepare(&mut t, "W", Page::Confirm);
    accept(&mut t);
    finished(&mut t);
    assert_eq!(*log.attempts.lock().unwrap(), [notes]);
}

#[test]
fn split_protection_survives_a_failed_refresh_and_a_rescan() {
    let fs = account();
    let (mut t, log) = setup_home(fs.clone(), Behavior::Remove, Some("/r/home"));
    split(&mut t);
    let mut gate = fs.gate_resolve("/r");
    accept(&mut t);
    assert!(t.pump_until(WAIT, |a| a.sweep.page == Page::Report && a.refreshing()));
    gate.entered.recv_timeout(WAIT).unwrap();
    let generation = t.app().generation;
    t.send(Msg::Driver(DriverEvent::Failed {
        generation,
        message: "injected".into(),
        interrupted: false,
    }));
    assert!(t.render().contains("Refresh incomplete"));
    gate.release();
    t.chars("r");
    finished(&mut t);
    check_refusal(&mut t, &log);
    t.key(KeyCode::Esc);
    prepare(&mut t, "W", Page::Confirm);
    refused(&mut t, &log);

    t.render();
    t.chars("ry");
    assert!(t.settle());
    t.render();
    check_marks(&t, &SIBLINGS);
    prepare(&mut t, "W", Page::Confirm);
    refused(&mut t, &log);
}

#[test]
fn a_replaced_split_folder_drops_the_marks_it_protected() {
    let fs = account();
    let (mut t, log) = setup_home(fs.clone(), Behavior::Remove, Some("/r/home"));
    mark(&mut t, "/r/app/log");
    split(&mut t);
    let mut gate = fs.gate_resolve("/r");
    accept(&mut t);
    assert!(t.pump_until(WAIT, |a| a.sweep.page == Page::Report && a.refreshing()));
    gate.entered.recv_timeout(WAIT).unwrap();

    // Another folder now has the same path and inode. Its contents still
    // match on their own.
    fs.set_btime("/r/home", 9);
    gate.release();
    finished(&mut t);
    check_marks(&t, &["/r/app/log"]);
    let dropped = &t.app().selection.dropped;
    let dropped: Vec<_> = dropped
        .iter()
        .map(|d| (d.path.as_slice(), d.reason))
        .collect();
    let expected = SIBLINGS.map(|p| (p.as_bytes(), Reason::SplitUnverified));
    assert_eq!(dropped, expected);
    assert!(log.attempts.lock().unwrap().is_empty());
    t.render();
    t.key(KeyCode::Esc);
    assert!(t.render().contains("1 kept · 2 dropped"));
    t.chars("4D");
    let reasons = t.render();
    assert!(
        reasons.contains("the folder kept around it could not be verified"),
        "{reasons}"
    );
}
