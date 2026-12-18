//! Events on either side of the first frame of a refreshed view.
use super::*;
use crate::tui::Next;
use ratatui::crossterm::event::Event;

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn needs_frame(t: &mut Harness, queued: Instant, keys: &[KeyCode]) {
    for &code in keys {
        assert!(
            !t.app().accept_sweep_input(queued, &Msg::Key(key(code))),
            "{code:?}"
        );
    }
    t.render();
    for &code in keys {
        let msg = Msg::Key(key(code));
        assert!(!t.app().accept_sweep_input(queued, &msg), "{code:?}");
        assert!(t.app().accept_sweep_input(Instant::now(), &msg), "{code:?}");
    }
}

#[test]
fn queued_space_cannot_mark_a_replacement() {
    for marked in [true, false] {
        let Case { mut t, fs, .. } = case(Behavior::Remove, false);
        let mut gate = blocked(&mut t, &fs);
        t.render();
        t.key(KeyCode::Esc);
        if marked {
            t.chars(" ");
        }
        t.render();
        let (tx, rx) = bounded(1);
        let queued = Instant::now();
        tx.send((queued, Event::Key(key(KeyCode::Char(' ')))))
            .unwrap();
        fs.replace_file("/r/keep", 8000);
        gate.release();
        assert!(t.settle());
        assert!(t.app().selection.set.is_empty());
        if marked {
            assert_eq!(t.app().selection.dropped[0].reason, Reason::Replaced);
        }
        let replacement = node(&t, "/r/keep");
        assert_eq!(t.app().highlighted(), Some(replacement));
        // Deliver through the timestamped runtime queue before the first draw.
        let deadline = Instant::now() + WAIT;
        while !rx.is_empty() {
            assert!(Instant::now() < deadline);
            if let Next::Msg(m) =
                t.rt.next_input(&rx, &never(), Some(WAIT), std::convert::identity)
            {
                t.rt.handle(m);
            }
        }
        assert!(t.app().selection.set.is_empty());
        needs_frame(&mut t, queued, &[KeyCode::Char(' ')]);
        t.chars(" ");
        assert!(t.app().is_selected(replacement));
        assert_eq!(t.app().selection.totals.allocated, 8000);
    }
}

#[test]
fn selection_edits_need_the_reconciled_frame() {
    for confirming in [false, true] {
        let Case { mut t, fs, .. } = case(Behavior::Remove, false);
        let mut gate = blocked(&mut t, &fs);
        t.render();
        t.key(KeyCode::Esc);
        t.chars(" 4");
        if confirming {
            t.chars("U");
        }
        t.render();
        let queued = Instant::now();
        gate.release();
        assert!(t.settle());
        assert!(t.app().is_selected(node(&t, "/r/keep")));
        if confirming {
            needs_frame(
                &mut t,
                queued,
                &[KeyCode::Enter, KeyCode::Char('y'), KeyCode::Char('Y')],
            );
            t.key(KeyCode::Enter);
        } else {
            needs_frame(
                &mut t,
                queued,
                &[KeyCode::Char(' '), KeyCode::Char('-'), KeyCode::Char('U')],
            );
            t.chars("-");
        }
        assert!(t.app().selection.set.is_empty());
    }
}

#[test]
fn file_root_cannot_follow_a_link_into_a_replaced_parent() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/gone", 100, 100)
        .file("/p/item", 5, 5)
        .link("/p/item", "/peer");
    let mut cfg = config();
    cfg.request.scope = Scope::Paths(vec!["/r".into(), "/p/item".into()]);
    let Case { mut t, .. } = configured_case(fs.clone(), Behavior::Remove, false, cfg);
    let mut gate = blocked_at(&mut t, &fs, "/p/item");
    t.render();
    t.key(KeyCode::Enter);
    let id = node(&t, "/p/item");
    assert_eq!(t.app().highlighted(), Some(id));
    t.chars(" ");
    let old = t.app().result().unwrap().clone();
    fs.replace_dir("/p");
    fs.link("/peer", "/p/item");
    gate.release();
    assert!(t.settle());
    let new = t.app().result().unwrap();
    let fresh = node(&t, "/p/item");
    assert_eq!(old.node(id).object_id(), new.node(fresh).object_id());
    assert_ne!(
        old.root_parents(id).unwrap()[0].ino,
        new.root_parents(fresh).unwrap()[0].ino
    );
    assert!(t.app().selection.set.is_empty());
    assert_eq!(t.app().selection.dropped[0].reason, Reason::Replaced);
    t.render();
    t.chars("W");
    assert_eq!(t.app().sweep.page, Page::Closed);
}

#[test]
fn excluded_mark_cannot_expand_to_a_measured_tree() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/skip/large", 123, 123)
        .file("/r/delete", 999, 999);
    let mut cfg = config();
    cfg.request.scope = Scope::Paths(vec!["/r".into(), "/r/skip".into()]);
    cfg.request.exclude = Exclude::new(&["/r/skip"]).unwrap();
    let Case { mut t, .. } = configured_case(fs.clone(), Behavior::Remove, false, cfg);
    let old = t.app().result().unwrap().clone();
    t.chars(" ");
    mark(&mut t, "/r/delete");
    let placeholder = old.node(old.trees()[0]).child(b"skip").unwrap();
    assert_eq!(old.node(placeholder).state(), State::Excluded);
    let mut gate = blocked(&mut t, &fs);
    t.render();
    t.key(KeyCode::Esc);
    assert_eq!(t.app().highlighted(), Some(placeholder));
    t.chars(" 4");
    assert!(t.app().is_selected(placeholder));
    assert!(t.render().contains("sizes unavailable"));
    gate.release();
    assert!(t.settle());
    assert!(!t.app().is_selected(node(&t, "/r/skip")));
    assert!(t.app().selection.set.is_empty());
    assert_eq!(t.app().selection.dropped[0].reason, Reason::CoverageChanged);
    t.chars("D");
    assert!(t.render().contains(Reason::CoverageChanged.label()));
    t.key(KeyCode::Esc);
    t.render();
    t.chars("W");
    assert_eq!(t.app().sweep.page, Page::Closed);
}

#[test]
fn removal_hides_an_exclusion_under_an_aliased_root() {
    let fs = Arc::new(MemFs::new().case_insensitive());
    fs.file("/r/skip/large", 123, 123).file("/r/small", 2, 2);
    let mut cfg = config();
    cfg.request.scope = Scope::Paths(vec!["/R".into(), "/r/skip".into()]);
    cfg.request.exclude = Exclude::new(&["/R/skip"]).unwrap();
    let Case { mut t, .. } = configured_case(fs.clone(), Behavior::Remove, false, cfg);
    let placeholder = node(&t, "/R/skip");
    let root = node(&t, "/r/skip");
    let old = t.app().result().unwrap().clone();
    assert_eq!(old.node(placeholder).state(), State::Excluded);
    assert_eq!(
        old.node(placeholder).object_id(),
        old.node(root).object_id()
    );
    let mut gate = blocked_at(&mut t, &fs, "/R");
    assert!(t.render().contains("2 confirmed removed"));
    t.chars("1");
    t.key(KeyCode::Enter);
    let projection = &t.app().data.as_ref().unwrap().projection;
    assert!(projection.hidden(placeholder));
    assert_eq!(projection.totals(&old).skipped, 0);
    assert_eq!(projection.totals(&old).allocated, 2);
    assert_eq!(t.app().list_len(), 1);
    t.chars("Fskip");
    t.key(KeyCode::Enter);
    assert!(t.pump_until(WAIT, |a| a.search.list.pending.is_none()));
    assert_eq!(t.app().list_len(), 0);
    gate.release();
    assert!(t.settle());
}

#[test]
fn aliased_file_removal_preserves_other_excluded_links() {
    let fs = Arc::new(MemFs::new().case_insensitive());
    fs.file("/r/item", 123, 123)
        .link("/r/item", "/r/peer")
        .link("/r/item", "/r/sub/item")
        .file("/r/small", 2, 2);
    let mut cfg = config();
    cfg.request.scope = Scope::Paths(vec!["/R".into(), "/r/item".into()]);
    cfg.request.exclude = Exclude::new(&["item", "peer"]).unwrap();
    let Case { mut t, .. } = configured_case(fs.clone(), Behavior::Remove, false, cfg);
    let old = t.app().result().unwrap().clone();
    let placeholder = node(&t, "/R/item");
    let peers = [node(&t, "/R/peer"), node(&t, "/R/sub/item")];
    assert_eq!(old.totals().skipped, 3);
    let mut gate = blocked_at(&mut t, &fs, "/R");
    let projection = &t.app().data.as_ref().unwrap().projection;
    assert!(projection.hidden(placeholder));
    for peer in peers {
        assert_eq!(
            old.node(peer).object_id(),
            old.node(placeholder).object_id()
        );
        assert!(!projection.hidden(peer));
    }
    let totals = *projection.totals(&old);
    assert_eq!((totals.skipped, totals.allocated), (2, 2));
    gate.release();
    assert!(t.settle());
    assert_eq!(t.app().result().unwrap().totals(), &totals);
}

#[test]
fn retry_requires_a_new_stop_key() {
    let Case { mut t, fs, .. } = case(Behavior::Remove, false);
    let mut gate = blocked(&mut t, &fs);
    t.render();
    t.key(KeyCode::Esc);
    t.render();
    t.chars("x");
    gate.release();
    assert!(t.pump_until(WAIT, |a| a.report_state() == ReportState::Retry));
    t.render();
    let mut retry = fs.gate_resolve("/r");
    let queued = Instant::now();
    t.chars("r");
    retry.entered.recv_timeout(WAIT).unwrap();
    assert_eq!(t.app().report_state(), ReportState::Refreshing);
    let interrupt = Msg::Key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert!(!t.app().accept_sweep_input(queued, &interrupt));
    needs_frame(&mut t, queued, &[KeyCode::Char('x')]);
    assert!(!t.app().accept_sweep_input(queued, &interrupt));
    assert!(t.app().accept_sweep_input(Instant::now(), &interrupt));
    t.chars("x");
    assert_eq!(t.app().report_state(), ReportState::Stopping);
    retry.release();
    assert!(t.pump_until(WAIT, |a| a.report_state() == ReportState::Retry));
}

#[test]
fn details_cannot_enter_review_from_the_provisional_frame() {
    let Case { mut t, fs, .. } = case(Behavior::Remove, false);
    let mut gate = blocked(&mut t, &fs);
    t.render();
    t.key(KeyCode::Esc);
    t.chars("i");
    t.render();
    let queued = Instant::now();
    gate.release();
    assert!(t.settle());
    assert_eq!(t.app().mode, Mode::Details);
    needs_frame(
        &mut t,
        queued,
        &[
            KeyCode::Char('p'),
            KeyCode::Char('7'),
            KeyCode::Tab,
            KeyCode::BackTab,
        ],
    );
    assert!(t.app().review.plan.is_none());
    t.chars("p");
    assert_eq!(t.app().view, View::Review);
}

#[test]
fn restored_label_filter_cannot_transfer_explorer_details() {
    for width in [100, 130] {
        let fs = Arc::new(MemFs::new());
        fs.file("/r/delete", 1000, 1000)
            .file("/r/app/Cargo.toml", 1, 1)
            .file("/r/app/target/CACHEDIR.TAG", 0, 0)
            .file("/r/app/target/code", 100, 100)
            .file("/r/notes", 5, 5);
        let Case { mut t, .. } = fixture_case(fs.clone(), Behavior::Remove, false);
        let mut gate = blocked(&mut t, &fs);
        t.resize(width, 18);
        t.render();
        t.key(KeyCode::Esc);
        t.key(KeyCode::Home);
        t.chars("f");
        for _ in 0..6 {
            t.key(KeyCode::Down);
        }
        t.chars(" ");
        t.key(KeyCode::Esc);
        assert!(t.app().filter.unclassified);
        assert_eq!(t.app().highlighted(), Some(node(&t, "/r/app")));
        t.chars("I");
        assert!(t.app().mode == Mode::Details || t.app().details_focus);
        gate.release();
        assert!(t.pump_until(WAIT, |a| !a.provisional()));
        assert_eq!(t.app().inspected(), Some(node(&t, "/r/app")));
        t.render();
        let queued = Instant::now();
        assert!(t.settle());
        assert_eq!(t.app().highlighted(), Some(node(&t, "/r/notes")));
        assert_eq!(t.app().mode, Mode::Normal);
        assert!(!t.app().details && !t.app().details_focus);
        needs_frame(&mut t, queued, &[KeyCode::Char(' ')]);
    }
}

#[test]
fn missing_explorer_root_closes_its_editors() {
    for command in ["/kee", "f"] {
        let Case { mut t, fs, .. } = case(Behavior::Remove, false);
        let mut gate = blocked(&mut t, &fs);
        t.render();
        t.key(KeyCode::Esc);
        t.chars(command);
        assert_ne!(t.app().mode, Mode::Normal);
        fs.remove("/r");
        gate.release();
        assert!(t.settle());
        assert_eq!(t.app().view, View::Overview);
        assert_eq!(t.app().mode, Mode::Normal);
        assert!(t.app().query.is_empty());
        t.chars("q");
        assert_eq!(t.app().exit, Some(0));
    }
}
