//! Sweep events through `App::update` alone. No runtime, worker thread or
//! wall clock: every reply is built here and every time is chosen here.

use super::*;
use crate::tui::driver::DriverEvent;

const MS: Duration = Duration::from_millis(1);

/// A scan of `/r` holding one regular file.
fn snapshot() -> (Arc<ScanResult>, NodeId) {
    let mut b = ScanBuilder::new();
    let meta = Meta {
        kind: Kind::Dir,
        mode: 0o755,
        dev: 1,
        ino: 1,
        btime: 1,
        ..Default::default()
    };
    let dir = b.add_tree(b"/r", &meta, State::Scanned).unwrap();
    b.root_parents.insert(
        dir,
        [crate::storage::AllocId {
            dev: 1,
            ino: 9,
            btime: 1,
        }]
        .into(),
    );
    let file = Meta {
        kind: Kind::File,
        ino: 2,
        ..meta
    };
    let id = b
        .add_children(
            dir,
            [ChildSpec {
                name: b"item",
                kind: Kind::File,
                meta: Some(&file),
                state: State::Scanned,
            }],
        )
        .unwrap();

    (Arc::new(b.finish(vec![], ScanInfo::default())), id)
}

fn send(a: &mut App, signal: Signal, at: Instant) {
    a.update(Msg::Sweep(Event(signal)), at);
}

fn press(a: &mut App, code: KeyCode, at: Instant) {
    a.update(Msg::Key(KeyEvent::new(code, KeyModifiers::NONE)), at);
}

/// An application with one marked file, and the time of its last event.
fn marked() -> (App, Instant) {
    let at = Instant::now();
    let (scan, id) = snapshot();
    let mut a = App::new(config(), at);
    a.update(Msg::Resize(80, 24), at);
    a.start();
    a.update(
        Msg::Driver(DriverEvent::Finished {
            generation: 1,
            result: scan,
            labels: Arc::new(Vec::new()),
            locations: Default::default(),
        }),
        at,
    );
    send(&mut a, Signal::Bound(engine::Protection::Darwin), at);
    a.selection.set.insert(id);
    a.selection_changed();

    (a, at)
}

fn reviewing() -> (App, Instant) {
    let (mut a, at) = marked();
    review(&mut a, at);

    (a, at)
}

fn review(a: &mut App, at: Instant) {
    press(a, KeyCode::Char('W'), at);
    assert_eq!(a.sweep.page, Page::Preparing, "{:?}", a.message);
    assert!(matches!(a.take_sweep_action(), Some(Action::Prepare(_))));
}

/// What the worker sends for the review `a` waits for.
fn ready(a: &App) -> Reply {
    let key = a.sweep.binding.clone().unwrap();
    let cancel = CancelToken::new();
    let request = engine::Request::prepare(
        a.result().unwrap().clone(),
        (*key).clone(),
        engine::Protection::Darwin,
        &cancel,
    )
    .unwrap();
    let display = preview(&request, None, false, &cancel).unwrap();
    let lines = crate::tui::views::preview_lines(&display, a.size.0);

    Reply::Ready(key, request, Arc::new(display), a.size.0, lines)
}

/// Focuses Delete and confirms it, each key after the frame that shows
/// what it acts on. Returns the dispatch the controller would receive.
fn confirm(a: &mut App, at: Instant) -> Box<Dispatch> {
    send(a, Signal::Drawn((80, 24)), at + MS);
    press(a, KeyCode::Right, at + 2 * MS);
    send(a, Signal::Drawn((80, 24)), at + 3 * MS);
    press(a, KeyCode::Enter, at + 4 * MS);
    assert!(a.sweep_running());

    match a.take_sweep_action() {
        Some(Action::Commit(_, dispatch)) => dispatch,
        other => panic!("expected a confirmed dispatch, got {other:?}"),
    }
}

fn receipt(request: engine::Request) -> Arc<Record> {
    Arc::new(Record::new(engine::Report::fixture(
        request,
        engine::Attempt {
            call: Ok(()),
            observed: engine::Observation::Unknown,
            uncertainty: Some(engine::Error::Uncertain),
        },
        engine::Error::Uncertain,
    )))
}

#[test]
fn a_reply_for_another_review_changes_nothing() {
    let (mut a, at) = reviewing();
    let older = ready(&a);
    // New marks end the first review. The second one binds a new selection.
    a.selection_changed();
    assert_eq!(a.sweep.page, Page::Closed);
    review(&mut a, at);
    assert!(!a.sweep_awaits(Some(&older)));
    send(&mut a, Signal::Reply(Some(Box::new(older))), at + MS);
    assert_eq!(a.sweep.page, Page::Preparing);
    assert!(a.sweep.prepared.is_none() && a.sweep.preview.is_none());

    let current = ready(&a);
    assert!(a.sweep_awaits(Some(&current)));
    send(&mut a, Signal::Reply(Some(Box::new(current))), at + MS);
    assert!(a.confirming_sweep() && a.sweep.prepared.is_some());

    // The answer arrived. A second one for the same review is late.
    let late = Reply::Blocked(a.sweep.binding.clone().unwrap(), "late".into(), None);
    assert!(!a.sweep_awaits(Some(&late)));
    send(&mut a, Signal::Reply(Some(Box::new(late))), at + MS);
    assert!(a.confirming_sweep() && a.sweep.prepared.is_some());
    assert!(a.sweep.blocked.is_empty());
}

#[test]
fn a_reply_after_cancelling_prepares_nothing() {
    let (mut a, at) = reviewing();
    let reply = ready(&a);
    press(&mut a, KeyCode::Esc, at);
    assert!(a.sweep.cancelling);
    assert!(matches!(a.take_sweep_action(), Some(Action::Cancel)));
    assert!(a.sweep_awaits(Some(&reply)));
    send(&mut a, Signal::Reply(Some(Box::new(reply))), at + MS);
    assert_eq!(a.sweep.page, Page::Closed);
    assert!(a.sweep.prepared.is_none() && a.sweep.preview.is_none());
    assert_eq!(
        a.message.as_deref(),
        Some("Sweep cancelled · no deletion requested")
    );
    assert!(matches!(a.take_sweep_action(), Some(Action::Discard)));
}

#[test]
fn a_preview_wrapped_for_another_width_is_wrapped_again() {
    let (mut a, at) = reviewing();
    let Reply::Ready(key, request, display, width, _) = ready(&a) else {
        unreachable!()
    };
    let expected = crate::tui::views::preview_lines(&display, width);
    let stale = Reply::Ready(key, request, display, width - 1, vec!["stale".into()]);
    send(&mut a, Signal::Reply(Some(Box::new(stale))), at + MS);
    assert!(a.confirming_sweep());
    assert_eq!(a.sweep.lines, expected);
    assert!(!a.sweep.delete && !a.sweep.drawn);
}

#[test]
fn a_lost_worker_blocks_a_review_and_reports_a_dispatch_as_unknown() {
    let (mut a, at) = reviewing();
    assert!(a.sweep_awaits(None));
    send(&mut a, Signal::Reply(None), at + MS);
    assert!(a.sweep_blocked());
    assert_eq!(a.sweep.blocked[0], "Preparation worker failed");
    assert!(a.sweep.prepared.is_none());

    let (mut a, at) = reviewing();
    let reply = ready(&a);
    send(&mut a, Signal::Reply(Some(Box::new(reply))), at);
    drop(confirm(&mut a, at));
    a.take_effects();
    let lost = at + 9 * MS;
    send(&mut a, Signal::Reply(None), lost);
    assert!(a.sweep_reported());
    let record = a.sweep.record.as_ref().unwrap();
    assert!(record.report.is_none());
    assert_eq!(record.outcome, Outcome::Uncertain);
    // The refresh starts with the outcome, at the time the event carried.
    assert_eq!(a.scan_started, lost);
    let effects = a.take_effects();
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, crate::tui::app::Effect::Start { .. })),
        "{effects:?}"
    );
}

#[test]
fn a_receipt_for_another_request_does_not_end_the_running_one() {
    let (mut a, at) = reviewing();
    let reply = ready(&a);
    send(&mut a, Signal::Reply(Some(Box::new(reply))), at);
    let dispatch = confirm(&mut a, at);
    assert!(a.sweep.prepared.is_none());

    let (other, id) = snapshot();
    let foreign = engine::Request::prepare(
        other.clone(),
        engine::Selection::capture(&other, 1, &[id].into()),
        engine::Protection::Darwin,
        &CancelToken::new(),
    )
    .unwrap();
    let foreign = Reply::Finished(receipt(foreign), Projection::default());
    assert!(!a.sweep_awaits(Some(&foreign)));
    send(&mut a, Signal::Reply(Some(Box::new(foreign))), at + 5 * MS);
    assert!(a.sweep_running() && a.sweep.record.is_none());

    let own = Reply::Finished(receipt(dispatch.request), Projection::default());
    assert!(a.sweep_awaits(Some(&own)));
    send(&mut a, Signal::Reply(Some(Box::new(own))), at + 6 * MS);
    assert!(a.sweep_reported());
    assert!(a.sweep.record.as_ref().unwrap().report.is_some());
}

#[test]
fn scope_confirmation_cannot_reuse_a_manual_preview() {
    let (mut a, at) = reviewing();
    let reply = ready(&a);
    press(&mut a, KeyCode::Char('O'), at);
    assert_eq!(a.sweep.page, Page::Preparing);
    send(&mut a, Signal::Reply(Some(Box::new(reply))), at);
    send(&mut a, Signal::Drawn((80, 24)), at + MS);
    press(&mut a, KeyCode::Right, at + 2 * MS);
    send(&mut a, Signal::Drawn((80, 24)), at + 3 * MS);
    press(&mut a, KeyCode::Char('O'), at + 4 * MS);
    assert!(a.confirming_sweep());
    assert_eq!(a.mode, Mode::Normal);
    press(&mut a, KeyCode::Esc, at + 5 * MS);
    assert!(matches!(a.take_sweep_action(), Some(Action::Discard)));
    a.take_effects();

    for key in [KeyCode::Char('O'), KeyCode::Char('j'), KeyCode::Enter] {
        press(&mut a, key, at + 6 * MS);
    }

    let enter = Msg::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(!a.accept_sweep_input(at + 6 * MS, &enter));
    send(&mut a, Signal::Drawn((80, 24)), at + 7 * MS);
    assert!(!a.accept_sweep_input(at + 6 * MS, &enter));
    assert!(a.accept_sweep_input(at + 8 * MS, &enter));
    press(&mut a, KeyCode::Right, at + 8 * MS);
    press(&mut a, KeyCode::Enter, at + 9 * MS);
    assert!(matches!(
        a.take_effects().as_slice(),
        [crate::tui::app::Effect::Start { .. }]
    ));
    assert!(a.switching.is_some());
    assert!(a.sweep.binding.is_none() && a.sweep.prepared.is_none());
    assert!(a.take_sweep_action().is_none());
}

#[test]
fn scope_input_must_follow_the_first_matching_frame() {
    let (mut a, at) = marked();
    let key = |c| Msg::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    let interrupt = Msg::Key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));

    for code in [KeyCode::Char('O'), KeyCode::Char('j'), KeyCode::Enter] {
        press(&mut a, code, at);
    }

    send(&mut a, Signal::Drawn((80, 24)), at + MS);
    press(&mut a, KeyCode::Right, at + 2 * MS);
    press(&mut a, KeyCode::Enter, at + 3 * MS);
    assert!(a.switching.is_some());
    assert!(a.accept_sweep_input(at + 4 * MS, &interrupt));
    press(&mut a, KeyCode::Esc, at + 4 * MS);
    assert!(a.switching.is_none());

    // A key read while cancellation was available must not quit, even
    // if it arrives behind a resize or a later redraw.
    let queued = at + 4 * MS;
    assert!(!a.accept_sweep_input(queued, &interrupt));
    let resize = Msg::Resize(39, 9);
    assert!(a.accept_sweep_input(queued, &resize));
    a.update(resize, queued);
    send(&mut a, Signal::Drawn((80, 24)), at + 5 * MS);
    assert!(!a.accept_sweep_input(at + 6 * MS, &key('q')));
    send(&mut a, Signal::Drawn((39, 9)), at + 7 * MS);
    assert!(!a.accept_sweep_input(queued, &interrupt));
    assert!(a.accept_sweep_input(at + 8 * MS, &key('q')));
    assert!(!a.accept_sweep_input(at + 8 * MS, &key(' ')));

    a.update(Msg::Resize(80, 24), at + 9 * MS);
    send(&mut a, Signal::Drawn((80, 24)), at + 10 * MS);
    send(&mut a, Signal::Drawn((80, 24)), at + 12 * MS);

    for msg in [
        key('q'),
        key(' '),
        key('O'),
        key('W'),
        interrupt,
        Msg::Paste("sql".into()),
    ] {
        assert!(!a.accept_sweep_input(at + 9 * MS, &msg));
        assert!(a.accept_sweep_input(at + 11 * MS, &msg));
    }
}

#[test]
fn a_changed_selection_cannot_dispatch_the_prepared_request() {
    let (mut a, at) = reviewing();
    let reply = ready(&a);
    send(&mut a, Signal::Reply(Some(Box::new(reply))), at);
    send(&mut a, Signal::Drawn((80, 24)), at + MS);
    press(&mut a, KeyCode::Right, at + 2 * MS);
    send(&mut a, Signal::Drawn((80, 24)), at + 3 * MS);
    // The marks change under the drawn prompt without passing through
    // the transition that discards it.
    a.sweep.revision += 1;
    press(&mut a, KeyCode::Enter, at + 4 * MS);
    assert!(a.sweep_blocked());
    assert!(a.sweep.prepared.is_none());
    // No confirmation exists: the controller has nothing to dispatch.
    assert!(a.take_sweep_action().is_none());
}

#[test]
fn a_drawn_frame_does_not_move_the_display_clock() {
    let (mut a, at) = reviewing();
    let reply = ready(&a);
    send(&mut a, Signal::Reply(Some(Box::new(reply))), at + MS);
    assert_eq!(a.clock, at + MS);
    send(&mut a, Signal::Drawn((80, 24)), at + 7 * MS);
    assert_eq!(a.clock, at + MS);
    assert_eq!(a.sweep.visible_since, Some(at + 7 * MS));
    // A key stamped before that frame cannot act on what it shows.
    let enter = Msg::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(!a.accept_sweep_input(at + 6 * MS, &enter));
    assert!(a.accept_sweep_input(at + 7 * MS, &enter));
}

#[test]
fn progress_of_a_superseded_review_is_dropped() {
    let (mut a, at) = reviewing();
    let update = |phase| Snapshot {
        phase,
        id: None,
        counts: "1 visited".into(),
    };
    send(&mut a, Signal::Progress(update("Reviewing snapshot")), at);
    assert_eq!(a.sweep.progress, "Reviewing snapshot");
    assert_eq!(a.sweep.counts, "1 visited");
    a.sweep.revision += 1;
    send(
        &mut a,
        Signal::Progress(update("Preparing confirmation")),
        at,
    );
    assert_eq!(a.sweep.progress, "Reviewing snapshot");
}
