use super::*;
use crate::{
    platform::{Kind, Meta},
    scanner::{Engine, Exclude},
    storage::{ChildSpec, ScanBuilder, ScanInfo, State},
    testkit::MemFs,
    tui::{Config, DriverEnv, Harness, Msg, ScanRequest, Scope, state::Measure},
};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[path = "../../../tests/support/diagnostic_fixture.rs"]
mod diagnostic_fixture;
#[path = "../../../tests/support/theme_frames.rs"]
mod themes;

mod events;
mod refresh;

const WAIT: Duration = Duration::from_secs(10);

fn config() -> Config {
    Config {
        request: ScanRequest {
            scope: Scope::Paths(vec!["/r".into()]),
            exclude: Exclude::default(),
            exclude_raw: vec![],
            cross_devices: false,
            probe: false,
        },
        measure: Measure::Allocated,
        min_size: 0,
        home: "/home/test".into(),
        age: Default::default(),
        sort: Default::default(),
        theme: crate::tui::Theme::Mono,
        platform: crate::platform::Platform::Darwin,
    }
}

fn env() -> DriverEnv {
    DriverEnv {
        platform: crate::platform::Platform::Darwin,
        home: "/home/test".into(),
        getenv: Arc::new(|_| None),
        read_file: Arc::new(|_, _| Ok(crate::targets::ConfigRead::absent())),
        probe: Arc::new(|_, _, _| panic!("no probes")),
        important_capacity: None,
        volume_of: Arc::new(|_| {
            Err(crate::platform::FsError::os(
                crate::platform::SysOp::Lstat,
                libc::ENOENT,
            ))
        }),
    }
}

#[test]
fn confirmation_needs_two_rendered_states() {
    let mut a = App::new(config(), Instant::now());
    let key = |a: &mut App, k| {
        a.sweep_key(KeyEvent::new(k, KeyModifiers::NONE));
    };
    a.sweep.page = Page::Confirm;
    key(&mut a, KeyCode::Right);
    assert!(!a.sweep.delete);
    a.sweep_drawn((80, 24), a.clock + Duration::from_millis(1));
    key(&mut a, KeyCode::Right);
    key(&mut a, KeyCode::Enter);
    assert!(a.sweep.action.is_none());
    let earlier = a.clock;
    a.sweep_drawn((80, 24), a.clock + Duration::from_millis(1));
    assert!(!a.accept_sweep_input(
        earlier,
        &Msg::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
    ));
    let mut repeat = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    repeat.kind = KeyEventKind::Repeat;
    a.sweep_key(repeat);
    assert!(a.sweep.action.is_none());
    a.sweep_resize();
    a.sweep_drawn((39, 9), a.clock);
    key(&mut a, KeyCode::Right);
    key(&mut a, KeyCode::Enter);
    assert!(!a.sweep.delete && a.sweep.action.is_none());
    a.sweep_drawn((80, 24), a.clock + Duration::from_millis(1));
    key(&mut a, KeyCode::Enter);
    assert!(matches!(a.sweep.action, Some(Action::Discard)));
}

#[test]
fn early_focus_keys_disarm_delete() {
    let press = |code| Msg::Key(KeyEvent::new(code, KeyModifiers::NONE));
    for back in [
        &[KeyCode::Left][..],
        &[KeyCode::Tab, KeyCode::Tab],
        &[KeyCode::BackTab],
    ] {
        let mut a = App::new(config(), Instant::now());
        a.sweep.page = Page::Confirm;
        a.sweep_drawn((80, 24), a.clock);
        let armed_at = a.clock + Duration::from_millis(1);
        a.sweep_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
        assert!(a.sweep.delete && !a.sweep.drawn);
        // Typed before the frame showing Delete focused: never dropped.
        for &code in back {
            assert!(a.accept_sweep_input(a.clock, &press(code)));
            a.sweep_key(KeyEvent::new(code, KeyModifiers::NONE));
        }
        assert!(!a.sweep.delete, "{back:?}");
        a.sweep_drawn((80, 24), armed_at);
        let enter = press(KeyCode::Enter);
        assert!(a.accept_sweep_input(armed_at + Duration::from_millis(1), &enter));
        a.sweep_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(matches!(a.sweep.action, Some(Action::Discard)), "{back:?}");
    }
    // An early move towards Delete stays ignored.
    let mut a = App::new(config(), Instant::now());
    a.sweep.page = Page::Confirm;
    assert!(!a.accept_sweep_input(a.clock, &press(KeyCode::Right)));
    a.sweep_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    assert!(!a.sweep.delete);
}

#[test]
fn a_waiting_resize_resets_the_choice_before_a_key_confirms_it() {
    use crate::tui::deliver;

    let key = |code| Msg::Key(KeyEvent::new(code, KeyModifiers::NONE));

    // No notification yet, a round trip through an undersized terminal,
    // or a SIGWINCH with unchanged rows and columns.
    for (sizes, notified) in [
        (&[(80, 24)][..], false),
        (&[(39, 9), (100, 18)], true),
        (&[], true),
    ] {
        let Case { mut t, calls, .. } = case(Behavior::Remove, false);
        prompt(&mut t);
        t.key(KeyCode::Right);
        assert!(t.render().contains("Cancel    [ Delete ]"));

        // Leave the crossterm resize event unread until after Enter.
        let pending = AtomicBool::new(notified);

        for &(w, h) in sizes {
            t.terminal.backend_mut().resize(w, h);
        }

        let repaint = deliver(&mut t.rt, &t.terminal, &pending, key(KeyCode::Enter)).unwrap();
        assert!(repaint, "the terminal can have dropped cells");
        assert_eq!(t.app().size, sizes.last().copied().unwrap_or((100, 18)));
        assert!(!pending.load(Ordering::SeqCst));
        assert_eq!(t.app().sweep.page, Page::Confirm);
        assert!(!t.app().sweep.delete && !t.app().sweep.drawn);

        for code in [
            KeyCode::Right,
            KeyCode::Tab,
            KeyCode::BackTab,
            KeyCode::Enter,
        ] {
            assert!(!deliver(&mut t.rt, &t.terminal, &pending, key(code)).unwrap());
        }

        assert!(t.render().contains("[ Cancel ]    Delete"));
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }
}

#[test]
fn a_delivered_resize_allows_a_fresh_choice() {
    use crate::tui::deliver;

    for resized in [false, true] {
        let Case { mut t, calls, .. } = case(Behavior::Remove, false);
        let pending = AtomicBool::new(false);
        prompt(&mut t);

        if resized {
            t.key(KeyCode::Right);
            assert!(t.render().contains("Cancel    [ Delete ]"));
            pending.store(true, Ordering::SeqCst);
            assert!(deliver(&mut t.rt, &t.terminal, &pending, Msg::Resize(100, 18)).unwrap());
            assert!(t.render().contains("[ Cancel ]    Delete"));
        }

        let key = |code| Msg::Key(KeyEvent::new(code, KeyModifiers::NONE));
        deliver(&mut t.rt, &t.terminal, &pending, key(KeyCode::Right)).unwrap();
        assert!(t.render().contains("Cancel    [ Delete ]"));
        deliver(&mut t.rt, &t.terminal, &pending, key(KeyCode::Enter)).unwrap();
        finished(&mut t);
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }
}

#[test]
fn first_call_uncertainty_is_not_no_effect() {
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
    let r = Arc::new(b.finish(vec![], ScanInfo::default()));
    for failed in [false, true] {
        let selected = engine::Selection::capture(&r, 1, &[id].into());
        let request = engine::Request::prepare(
            r.clone(),
            selected,
            engine::Protection::Darwin,
            &CancelToken::new(),
        )
        .unwrap();
        let record = Record::new(engine::Report::fixture(
            request,
            engine::Attempt {
                call: if failed { Err(5) } else { Ok(()) },
                observed: engine::Observation::Unknown,
                uncertainty: Some(engine::Error::Uncertain),
            },
            engine::Error::Uncertain,
        ));
        let projection = Projection::build(&r, &record);
        assert!(projection.unknown(Some(id)) && projection.unknown(Some(dir)));
        assert!(projection.unknown(None));
        assert!(!projection.unfinished(id));
        assert!(!projection.unfinished(dir));
        assert!(!projection.hidden(id));
        assert!(projection.status(id).unwrap().contains("uncertain"));
        let other = ScanBuilder::new().finish(vec![], ScanInfo::default());
        assert!(!projection.belongs_to(&other));
        let foreign = Projection::build(&other, &record);
        assert!(foreign.unknown(None) && !foreign.hidden(id));
        let lost = Projection::build(&r, &Record::lost());
        assert!(lost.unknown(Some(id)) && !lost.hidden(id));
        assert_eq!(record.outcome, Outcome::Uncertain);
        assert!(record.counts.contains("1 uncertain · 0 unattempted"));
        assert_eq!(record.counts.contains("1 failed call"), failed);
        assert_eq!(
            record.detail.contains("deletion may have occurred"),
            !failed
        );
    }
}

#[derive(Clone, Copy)]
enum Behavior {
    Remove,
    Reject,
    RejectEnclosing(usize, engine::Error),
    Fail(usize),
    Calls(&'static [(usize, engine::Attempt)]),
    Unknown,
    Panic,
}

struct Fake {
    fs: Arc<MemFs>,
    calls: Arc<AtomicUsize>,
    behavior: Behavior,
    gate: Option<(Sender<()>, Receiver<()>)>,
}
impl engine::Backend for Fake {
    fn begin(&mut self, _: &engine::Request, _: &CancelToken) -> Result<(), engine::Error> {
        Ok(())
    }

    fn inspect_directory(
        &mut self,
        _: &ScanResult,
        _: crate::storage::Node<'_>,
        _: engine::BindingCheck,
        _: &CancelToken,
    ) -> Result<(), engine::InspectionFailure> {
        if matches!(self.behavior, Behavior::Reject) {
            Err(engine::Error::Changed.into())
        } else {
            Ok(())
        }
    }
    fn apply(
        &mut self,
        step: engine::Step<'_>,
        _: &CancelToken,
    ) -> Result<engine::Attempt, engine::InspectionFailure> {
        if matches!(self.behavior, Behavior::Reject) {
            return Err(engine::Error::Changed.into());
        }
        if let Behavior::RejectEnclosing(index, error) = self.behavior
            && self.calls.load(Ordering::SeqCst) == index
        {
            return Err(engine::InspectionFailure {
                source: engine::CheckSource::Enclosing(step.entry().1.parent()),
                error,
            });
        }
        let index = self.calls.fetch_add(1, Ordering::SeqCst);
        if let Some((entered, release)) = self.gate.take() {
            entered.send(()).unwrap();
            release.recv_timeout(WAIT).unwrap();
        }

        if let Behavior::Calls(calls) = self.behavior
            && let Some((_, attempt)) = calls.iter().find(|(at, _)| *at == index)
        {
            return Ok(*attempt);
        }

        let failed = matches!(self.behavior, Behavior::Fail(i) if i == index);

        if !failed {
            self.fs.remove(step.entry().1.path().to_str().unwrap());
        }
        if matches!(self.behavior, Behavior::Panic) {
            panic!("lost return")
        }
        let unknown = matches!(self.behavior, Behavior::Unknown);
        Ok(engine::Attempt {
            call: if failed { Err(libc::EIO) } else { Ok(()) },
            observed: if failed {
                engine::Observation::Remains
            } else if unknown {
                engine::Observation::Unknown
            } else {
                engine::Observation::Absent
            },
            uncertainty: unknown.then_some(engine::Error::Uncertain),
        })
    }
}

struct Case {
    t: Harness,
    fs: Arc<MemFs>,
    calls: Arc<AtomicUsize>,
    entered: Receiver<()>,
    release: Sender<()>,
}
fn case(behavior: Behavior, block: bool) -> Case {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/build/.hidden", 20, 4096)
        .file("/r/build/output", 4096, 8192)
        .file("/r/keep", 1, 1);
    fixture_case(fs, behavior, block)
}

fn fixture_case(fs: Arc<MemFs>, behavior: Behavior, block: bool) -> Case {
    configured_case(fs, behavior, block, config())
}

fn configured_case(fs: Arc<MemFs>, behavior: Behavior, block: bool, cfg: Config) -> Case {
    let driver = DriverEnv {
        home: cfg.home.clone(),
        ..env()
    };
    let mut t = Harness::new(Engine::new(fs.clone(), 2), cfg, driver, 100, 18);
    assert!(t.settle());
    let calls = Arc::new(AtomicUsize::new(0));
    let (tx, entered) = bounded(1);
    let (release, rx) = bounded(1);
    let network = fs.clone();
    let counter = calls.clone();
    t.rt.fixture_sweep(engine::Native::fixture(
        engine::Protection::Darwin,
        move || {
            Ok(Box::new(Fake {
                fs: network.clone(),
                calls: counter.clone(),
                behavior,
                gate: block.then(|| (tx.clone(), rx.clone())),
            }))
        },
    ));
    t.chars(" ");
    Case {
        t,
        fs,
        calls,
        entered,
        release,
    }
}
fn prompt(t: &mut Harness) {
    t.chars("W");
    assert!(
        t.pump_until(WAIT, |a| a.sweep.page == Page::Confirm),
        "{:?}",
        t.app().sweep
    );
    assert!(t.render().contains("[ Cancel ]    Delete"));
}
fn accept(t: &mut Harness) {
    t.key(KeyCode::Right);
    assert!(t.render().contains("Cancel    [ Delete ]"));
    t.key(KeyCode::Enter);
}
fn finished(t: &mut Harness) {
    assert!(t.pump_until(WAIT, |a| a.sweep.page == Page::Report && !a.refreshing()));
    assert!(t.settle());
}

#[test]
fn confirmation_footer_owns_the_last_two_rows() {
    for (w, h) in [
        (40, 10),
        (41, 10),
        (49, 14),
        (50, 14),
        (51, 14),
        (74, 10),
        (75, 10),
        (80, 24),
        (120, 40),
    ] {
        let Case { mut t, calls, .. } = case(Behavior::Remove, false);
        t.resize(w, h);
        prompt(&mut t);
        let len = t.app().sweep.lines.len();
        let mut right = None;
        for delete in [false, true] {
            if delete {
                t.key(KeyCode::Right);
            }
            let frame = t.render();
            let rows: Vec<_> = frame.lines().collect();
            let (buttons, keys) = (rows[h as usize - 2], rows[h as usize - 1]);
            for hint in ["↑↓ scroll", "←→ choose", "Enter", "Esc cancel"] {
                assert!(keys.contains(hint), "{hint} missing on last row\n{frame}");
                assert!(!rows[..rows.len() - 1].iter().any(|l| l.contains(hint)));
            }
            if w >= 50 {
                assert_eq!(
                    keys.trim(),
                    "↑↓ scroll · ←→ choose · Enter select · Esc cancel"
                );
            }
            assert!(buttons.contains(if delete { "[ Delete ]" } else { "[ Cancel ]" }));
            assert!(buttons.contains("Cancel") && buttons.contains("Delete"));
            let counter = format!("1 / {len}");
            assert!(buttons.ends_with(&counter), "{buttons}");
            assert_eq!(text::width(buttons), w as usize);
            let col = buttons.find(&counter);
            if delete {
                assert_eq!(col, right);
            }
            right = col;
            assert!(!rows[1].contains("warning"), "{frame}");
            assert!(
                rows[2].contains("Pause builds and file syncing first."),
                "{frame}"
            );
            assert!(
                frame.contains("Sweep may skip changed folders or"),
                "{frame}"
            );
            assert!(
                frame.contains("denied items and delete other entries."),
                "{frame}"
            );
            let end = if w < 75 { 3 } else { 2 };
            assert!(
                rows[end].contains("A stop won't undo earlier deletions."),
                "{frame}"
            );
        }
        t.resize(w, h + 1);
        assert!(t.render().contains("[ Cancel ]"));
        t.key(KeyCode::Enter);
        assert_eq!(t.app().sweep.page, Page::Closed);
        prompt(&mut t);
        t.key(KeyCode::Enter);
        assert_eq!(t.app().sweep.page, Page::Closed);
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }
}

#[test]
fn preview_pages_and_large_counters_preserve_both_choices() {
    let Case { mut t, calls, .. } = case(Behavior::Remove, false);
    t.resize(40, 10);
    prompt(&mut t);
    t.key(KeyCode::End);
    let last = t.render();
    assert!(last.contains("Pause builds and file syncing first."));
    assert!(last.contains("A stop won't undo earlier deletions."));
    assert!(last.contains("denied items and delete other entries."));
    assert!(last.lines().nth(8).unwrap().ends_with("4 / 5"));
    t.resize(80, 24);
    assert!(t.render().lines().nth(22).unwrap().ends_with("1 / 4"));
    t.resize(39, 9);
    t.resize(40, 10);
    assert_eq!(t.render(), last);
    for len in [70, 700, 70000] {
        // Synthetic display lines exercise counter widths without preparing
        // thousands of filesystem operations.
        t.rt.app.sweep.lines = (1..=len).map(|i| format!("line {i}")).collect();
        t.key(KeyCode::Home);
        t.key(KeyCode::PageDown);
        assert_eq!(t.render().lines().nth(6), Some(" line 3"));
        t.key(KeyCode::PageUp);
        assert_eq!(t.render().lines().nth(6), Some(" line 1"));
        t.key(KeyCode::End);
        t.key(KeyCode::Down);
        // Both buttons have the same width, so even five-digit counters
        // share their row in either focus state.
        let counter = format!("{} / {len}", len - 1);
        for choice in [KeyCode::Right, KeyCode::Left] {
            t.key(choice);
            let screen = t.render();
            let rows: Vec<_> = screen.lines().collect();
            assert_eq!(rows[7].trim(), format!("line {len}"));
            assert!(rows[0].contains("NO UNDO"));
            assert!(rows[8].ends_with(&counter), "{screen}");
            assert_eq!(text::width(rows[8]), 40);
            assert!(rows[8].contains(if choice == KeyCode::Right {
                "[ Delete ]"
            } else {
                "[ Cancel ]"
            }));
            assert!(rows[9].contains("Esc cancel"));
        }
    }
    t.key(KeyCode::Esc);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn cancelled_stale_and_unsupported_never_dispatch() {
    for change in 0..7 {
        let Case { mut t, calls, .. } = case(Behavior::Remove, false);
        if change == 0 {
            t.rt.app.sweep.native = None;
            t.chars("W");
            assert!(t.render().contains("Sweep unavailable"));
        } else {
            prompt(&mut t);
            t.send(Msg::Paste("yW\t\r".into()));
            match change {
                1 => t.key(KeyCode::Enter),
                2 => t.key(KeyCode::Esc),
                3 => t.rt.app.sweep.revision += 1,
                4 => t.rt.app.selection.set.clear(),
                5 => {
                    t.rt.app.data.as_mut().unwrap().result =
                        Arc::new(ScanBuilder::new().finish(vec![], ScanInfo::default()))
                }
                _ => {
                    t.key(KeyCode::Right);
                    t.resize(20, 8);
                    t.key(KeyCode::Enter);
                    t.key(KeyCode::Esc);
                }
            }
            if (3..=5).contains(&change) {
                accept(&mut t);
                assert_eq!(t.app().sweep.page, Page::Blocked);
            } else {
                assert_eq!(t.app().sweep.page, Page::Closed);
            }
        }
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }
}

#[test]
fn blocked_descendant_keeps_marks_and_locates_the_selected_folder() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/cache/data", 8192, 8192)
        .file("/r/cache/sub/metadata.json", 1, 1)
        .fail_lstat("/r/cache/sub/metadata.json", libc::EACCES);
    for i in 0..26 {
        fs.file(&format!("/r/a-{i}"), 1, 1);
    }
    let Case { mut t, calls, .. } = fixture_case(fs, Behavior::Remove, false);
    t.chars(&" ".repeat(26));
    let marks = t.app().selection.set.clone();
    assert_eq!(marks.len(), 27);
    t.chars("W");
    assert!(t.pump_until(WAIT, |a| a.sweep.page == Page::Blocked));
    let screen = t.render();
    for label in [
        "27 selected · 1 blocked · 26 remaining",
        "permission denied",
        "Selected folder · /r/cache",
        "Blocked entry · /r/cache/sub/metadata.json",
        "4 Selection",
        "r rescan",
    ] {
        assert!(screen.contains(label), "{label}\n{screen}");
    }
    assert!(!screen.contains("[ Delete ]") && !screen.contains("[ Cancel ]"));
    t.resize(40, 10);
    let narrow = t.render();
    assert!(narrow.contains("27 selected · 1 blocked · 26 remaining"));
    // Lower-priority shortcuts give way to Review remaining and the way out.
    let keys = narrow.lines().last().unwrap();
    for action in ["↑↓ scroll", "s review", "Enter/Esc back"] {
        assert!(keys.contains(action), "{narrow}");
    }
    assert!(!narrow.contains("Delete"));
    t.key(KeyCode::End);
    assert!(t.render().contains("metadata.json"));
    t.chars("4");
    assert_eq!(t.app().view, View::Selection);
    assert_eq!(t.app().selection.set, marks);
    let folder = t.app().highlighted().unwrap();
    assert_eq!(path(t.app().result().unwrap(), folder), "/r/cache");
    t.chars("-");
    assert!(!t.app().is_selected(folder));
    t.resize(100, 18);
    prompt(&mut t);
    assert_eq!(t.app().sweep.preview.as_ref().unwrap().total, 26);
    t.key(KeyCode::Esc);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn blocked_identity_rescan_requires_confirmation_and_reconciles_marks() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/unknown", 32, 32)
        .set_btime("/r/unknown", 0)
        .file("/r/other", 1, 1);
    let Case { mut t, calls, .. } = fixture_case(fs, Behavior::Remove, false);
    t.chars(" W");
    assert!(t.pump_until(WAIT, |a| a.sweep.page == Page::Blocked));
    let screen = t.render();
    assert!(
        screen.contains("Creation time missing or epoch unverified"),
        "{screen}"
    );
    assert!(screen.contains("Blocked entry · /r/unknown"));
    assert!(!screen.contains("Selected folder"));
    t.chars("r");
    assert_eq!(t.app().sweep.page, Page::Closed);
    assert!(matches!(t.app().mode, Mode::Confirm(_)));
    assert_eq!(t.app().selection.set.len(), 2);
    t.chars("y");
    assert!(t.settle());
    assert_eq!(t.app().selection.set.len(), 1);
    assert_eq!(t.app().selection.dropped[0].path, b"/r/unknown");
    assert_eq!(t.app().sweep.page, Page::Closed);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn cargo_review_is_separate_and_account_rejection_precedes_removal() {
    let Case { mut t, calls, .. } = case(Behavior::Remove, false);
    t.chars("7W");
    assert_eq!(t.app().sweep.page, Page::Closed);
    t.chars("2");
    t.rt.fixture_sweep(engine::Native::fixture(engine::Protection::Darwin, || {
        Err(engine::Error::Protected)
    }));
    prompt(&mut t);
    accept(&mut t);
    finished(&mut t);
    let screen = t.render();
    assert!(screen.contains("Protected location") && screen.contains("3 unattempted"));
    assert!(!screen.contains("Review remaining"));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

/// LINUX.4: a Linux session bound to the Linux backend offers the same
/// workflow, and explains refusals in terms of its own filesystem.
#[test]
fn linux_session_sweeps_and_explains_its_own_boundary() {
    for (behavior, reason) in [
        (Behavior::Remove, ""),
        (
            Behavior::RejectEnclosing(0, engine::Error::Boundary),
            "Requires writable local ext4 without case folding or mount",
        ),
        (
            Behavior::RejectEnclosing(0, engine::Error::ProtectedAlias),
            "also appears in a protected location",
        ),
        (
            Behavior::RejectEnclosing(0, engine::Error::MountMapping),
            "Cannot verify all backing paths",
        ),
        (
            Behavior::RejectEnclosing(0, engine::Error::MountChanged),
            "mount changed. Rescan before retrying",
        ),
        #[cfg(target_os = "linux")]
        (
            Behavior::RejectEnclosing(0, engine::Error::MountTable),
            "Cannot read the mount table reliably",
        ),
    ] {
        let fs = Arc::new(MemFs::new());
        fs.file("/r/build/.hidden", 20, 4096)
            .file("/r/build/output", 4096, 8192)
            .file("/r/keep", 1, 1);
        let linux = crate::platform::Platform::Linux;
        let cfg = Config {
            platform: linux,
            ..config()
        };
        let env = DriverEnv {
            platform: linux,
            ..env()
        };
        let mut t = Harness::new(Engine::new(fs.clone(), 2), cfg, env, 100, 18);
        assert!(t.settle());
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = calls.clone();
        let network = fs.clone();
        t.rt.fixture_sweep(engine::Native::fixture(
            engine::Protection::Linux,
            move || {
                Ok(Box::new(Fake {
                    fs: network.clone(),
                    calls: counter.clone(),
                    behavior,
                    gate: None,
                }))
            },
        ));
        assert_eq!(t.app().sweep.native, Some(engine::Protection::Linux));
        t.chars(" ");
        assert!(t.render().contains("W Sweep"));
        t.chars("4");
        assert!(
            t.render()
                .contains("Selected entries · Sweep permanently deletes after confirmation")
        );
        t.chars("2");
        prompt(&mut t);
        accept(&mut t);
        finished(&mut t);
        let screen = t.render();
        if matches!(behavior, Behavior::Remove) {
            assert!(calls.load(Ordering::SeqCst) > 0, "{screen}");
            assert!(!screen.contains("APFS"), "{screen}");
        } else {
            assert!(screen.contains(reason), "{screen}");
            assert_eq!(calls.load(Ordering::SeqCst), 0);
        }
    }
}

/// D1: a reviewed request is never paired with another policy's backend.
/// A session whose binding changed after review gets no backend at all.
#[test]
fn policy_mismatch_refuses_before_any_backend_exists() {
    let Case { mut t, calls, .. } = case(Behavior::Remove, false);
    prompt(&mut t);
    let built = Arc::new(AtomicUsize::new(0));
    let counter = built.clone();
    t.rt.fixture_sweep(engine::Native::fixture(
        engine::Protection::Linux,
        move || {
            counter.fetch_add(1, Ordering::SeqCst);
            Err(engine::Error::Protected)
        },
    ));
    accept(&mut t);
    finished(&mut t);
    let screen = t.render();
    assert!(screen.contains("Internal worker error"), "{screen}");
    assert_eq!(built.load(Ordering::SeqCst), 0);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

fn gated_review_or_account_check(preparing: bool) -> Case {
    let mut c = case(Behavior::Remove, false);
    let (tx, entered) = bounded(1);
    let (release, rx) = bounded(1);
    c.entered = entered;
    c.release = release;
    if preparing {
        c.t.rt.manual.prepare_gate = Some((tx, rx));
        return c;
    }
    let fs = c.fs.clone();
    let calls = c.calls.clone();
    c.t.rt.fixture_sweep(engine::Native::fixture(
        engine::Protection::Darwin,
        move || {
            tx.send(()).unwrap();
            rx.recv_timeout(WAIT).unwrap();
            Ok(Box::new(Fake {
                fs: fs.clone(),
                calls: calls.clone(),
                behavior: Behavior::Remove,
                gate: None,
            }))
        },
    ));
    c
}

#[test]
fn rapid_prepare_cancel_keeps_one_outstanding_job() {
    let Case {
        mut t,
        entered,
        release,
        calls,
        ..
    } = gated_review_or_account_check(true);
    let marks = t.app().selection.set.clone();
    let revision = t.app().sweep.revision;
    t.chars("W");
    entered.recv_timeout(WAIT).unwrap();
    let worker = t.rt.manual.exited.clone();
    let job = t.rt.manual.done.clone();
    for key in [
        KeyCode::Esc,
        KeyCode::Char('W'),
        KeyCode::Esc,
        KeyCode::Char('W'),
    ] {
        t.key(key);
        assert_eq!(t.app().sweep.page, Page::Preparing);
        assert!(t.app().sweep.cancelling);
        assert!(t.rt.manual.done.same_channel(&job));
        assert!(t.app().sweep.preview.is_none());
        assert!(t.app().exit.is_none());
    }
    assert!(t.render().contains("Cancellation requested"));
    release.send(()).unwrap();
    assert!(t.pump_until(WAIT, |a| a.sweep.page == Page::Closed));
    assert!(t.render().contains("Sweep cancelled"));
    assert_eq!(t.app().selection.set, marks);
    assert_eq!(t.app().sweep.revision, revision);
    assert!(t.app().sweep.record.is_none());
    prompt(&mut t);
    assert!(t.rt.manual.exited.same_channel(&worker));
    t.key(KeyCode::Esc);
    assert_eq!(t.app().sweep.page, Page::Closed);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn stop_during_snapshot_review_or_account_check() {
    for preparing in [true, false] {
        let Case {
            mut t,
            entered,
            release,
            calls,
            ..
        } = gated_review_or_account_check(preparing);
        if preparing {
            t.chars("W");
        } else {
            prompt(&mut t);
            accept(&mut t);
        }
        entered.recv_timeout(WAIT).unwrap();
        t.chars("x");
        assert!(t.render().contains("Cancellation requested"));
        release.send(()).unwrap();
        if preparing {
            assert!(t.pump_until(WAIT, |a| a.sweep.page == Page::Closed));
            assert_eq!(t.app().selection.set.len(), 1);
            assert!(t.app().sweep.record.is_none());
        } else {
            finished(&mut t);
            let report = t.render();
            assert!(report.contains("Cancelled") && report.contains("3 unattempted"));
        }
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }
}

#[test]
fn report_navigation_requires_a_rendered_frame() {
    let fs = Arc::new(MemFs::new());
    for i in 0..60 {
        fs.file(&format!("/r/build/{i:03}.o"), 10, 10);
    }
    fs.file("/r/src/keep", 7, 16);
    let Case { mut t, calls, .. } = fixture_case(fs.clone(), Behavior::Remove, false);
    let before = t.app().result().unwrap().identity().clone();
    let mut gate = fs.gate("/r");
    prompt(&mut t);
    accept(&mut t);
    assert!(t.pump_until(WAIT, |a| a.refreshing()));
    gate.entered.recv_timeout(WAIT).unwrap();
    assert!(t.pump_until(WAIT, |a| a.phase
        == Phase::Scanning(crate::scanner::Phase::Traversing)));
    t.resize(40, 10);
    assert!(t.render().contains("61 confirmed removed"));
    t.key(KeyCode::End);
    t.rt.app.clock = t.app().scan_started + Duration::from_secs(17);
    let waiting = t.render();
    assert!(waiting.contains("Removal complete"), "{waiting}");
    assert!(waiting.contains("Refreshing · scanning · 17s"));
    assert!(waiting.contains("Enter Overview · Esc back"));
    assert!(waiting.contains("1 Overview") && waiting.contains("x stop"));
    assert!(waiting.contains("059.o"));
    capture("waiting-40x10", &waiting);
    let top = t.app().sweep.report_top;
    for (w, h) in [(120, 40), (39, 9), (80, 24)] {
        t.resize(w, h);
        t.render();
    }
    t.resize(40, 10);
    t.rt.app.clock = t.app().scan_started + Duration::from_secs(17);
    assert_eq!(t.render(), waiting);
    let early = Instant::now();
    t.resize(40, 10);
    let navigate = [KeyCode::Char('1'), KeyCode::Enter, KeyCode::Esc];
    for code in navigate {
        t.key(code);
        assert_eq!(t.app().sweep.page, Page::Report);
        assert!(t.app().provisional());
        assert_eq!(t.app().result().unwrap().identity(), &before);
    }
    t.rt.app.clock = t.app().scan_started + Duration::from_secs(17);
    assert_eq!(t.render(), waiting);
    for code in navigate {
        assert!(
            !t.app()
                .accept_sweep_input(early, &Msg::Key(KeyEvent::new(code, KeyModifiers::NONE)))
        );
    }
    gate.release();
    finished(&mut t);
    for code in navigate {
        t.key(code);
        assert_eq!(t.app().sweep.page, Page::Report);
    }
    let ready = t.render();
    capture("ready-40x10", &ready);
    let keys = ready.lines().last().unwrap();
    for key in ["1 Overview", "Esc back", "q quit"] {
        assert!(keys.contains(key), "{key}\n{ready}");
    }
    assert_eq!(t.app().sweep.report_top, top);
    for code in navigate {
        let mut key = KeyEvent::new(code, KeyModifiers::NONE);
        assert!(!t.app().accept_sweep_input(early, &Msg::Key(key)));
        key.kind = KeyEventKind::Repeat;
        t.send(Msg::Key(key));
        assert_eq!(t.app().sweep.page, Page::Report);
    }
    let generation = t.app().generation;
    let opens = fs.opened();
    let before_resize = Instant::now();
    t.resize(80, 24);
    t.chars("1");
    assert_eq!(t.app().sweep.page, Page::Report);
    assert!(t.render().contains("059.o"));
    assert!(!t.app().accept_sweep_input(
        before_resize,
        &Msg::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
    ));
    t.chars("1");
    assert_eq!(t.app().sweep.page, Page::Closed);
    assert_eq!(t.app().view, View::Overview);
    assert_ne!(t.app().result().unwrap().identity(), &before);
    assert!(t.app().selection.set.is_empty());
    assert_eq!(t.app().result().unwrap().totals().logical, 7);
    t.key(KeyCode::Enter);
    t.key(KeyCode::Enter);
    t.chars(" ");
    assert!(t.settle());
    let totals = t.app().selection.totals;
    assert_eq!(
        (totals.selected, totals.logical, totals.allocated),
        (1, 7, 16)
    );
    let marks = t.app().selection.set.clone();
    for code in [KeyCode::Esc, KeyCode::Enter, KeyCode::Char('1')] {
        t.chars("V");
        t.key(code);
        assert_eq!(t.app().sweep.page, Page::Report);
        assert!(t.render().contains("61 confirmed removed"));
        t.key(KeyCode::End);
        t.key(code);
        assert_eq!(t.app().sweep.page, Page::Closed);
        assert_eq!(
            t.app().view,
            if code == KeyCode::Char('1') {
                View::Overview
            } else {
                View::Explorer
            }
        );
        assert_eq!(t.app().selection.set, marks);
        assert_eq!(t.app().selection.totals, totals);
    }
    assert_eq!(t.app().generation, generation);
    assert_eq!(fs.opened(), opens);
    assert_eq!(calls.load(Ordering::SeqCst), 61);
}

#[test]
fn cancelled_refresh_never_reinstalls_old_measurements() {
    let Case { mut t, fs, .. } = case(Behavior::Remove, false);
    let mut gate = fs.gate_resolve("/r");
    prompt(&mut t);
    accept(&mut t);
    assert!(t.pump_until(WAIT, |a| a.refreshing()));
    gate.entered.recv_timeout(WAIT).unwrap();
    t.resize(40, 10);
    let waiting = t.render();
    assert!(waiting.lines().nth(8).unwrap().contains("Refresh"));
    let keys = waiting.lines().last().unwrap();
    assert!(keys.contains("x stop") && keys.contains("q quit") && keys.contains("1 Overview"));
    t.chars("x");
    let stopping = t.render();
    let keys = stopping.lines().last().unwrap();
    assert!(
        keys.contains("Ctrl+C quit") && !keys.contains("stop"),
        "{stopping}"
    );
    assert!(stopping.contains("Stopping refresh") && stopping.contains("1 Overview"));
    t.key(KeyCode::Enter);
    assert_eq!(t.app().view, View::Overview);
    assert_eq!(t.app().sweep.page, Page::Closed);
    assert!(!t.app().sizes_visible());
    gate.release();
    assert!(t.pump_until(WAIT, |a| !a.refreshing()));
    let screen = t.render();
    assert!(
        screen.contains("Refresh incomplete") && screen.contains("Refresh cancelled"),
        "{screen}"
    );
    assert!(screen.lines().last().unwrap().contains("r retry"));
    t.key(KeyCode::Enter);
    t.chars(" W");
    assert_eq!(t.app().selection.set.len(), 1);
    assert!(t.render().contains("Selection kept. Press r to retry."));
    t.chars("V");
    let report = t.render();
    assert!(report.contains("3 confirmed removed") && report.contains("Refresh incomplete"));
    t.chars("r");
    finished(&mut t);
    assert_eq!(t.app().result().unwrap().totals().logical, 1);
    assert_eq!(t.app().selection.totals.logical, 1);
}

#[test]
fn report_scanner_loss_and_quit() {
    for undersized in [false, true] {
        let Case { mut t, fs, .. } = case(Behavior::Remove, false);
        let mut gate = fs.gate_resolve("/r");
        prompt(&mut t);
        accept(&mut t);
        assert!(t.pump_until(WAIT, |a| a.refreshing()));
        gate.entered.recv_timeout(WAIT).unwrap();
        t.resize(40, 10);
        t.render();
        t.send(Msg::Lost(crate::tui::Component::Driver));
        let frame = t.render();
        assert!(
            frame.contains("Removal complete") && frame.contains("Refresh incomplete"),
            "{frame}"
        );
        assert!(frame.contains("Restart Sweep") && !frame.contains("r retry"));
        let generation = t.app().generation;
        t.chars("r1");
        assert_eq!(t.app().view, View::Overview);
        t.key(KeyCode::Enter);
        t.chars(" WrRW");
        assert!(t.render().contains("Selection kept. Restart Sweep."));
        assert_eq!(t.app().generation, generation);
        assert!(t.app().provisional());
        assert_eq!(t.app().sweep.page, Page::Closed);
        t.chars("V");
        assert!(t.render().contains("Restart Sweep"));
        if undersized {
            t.resize(39, 9);
            assert!(t.render().contains("q quits"));
        }
        t.chars("q");
        assert_eq!(t.app().exit, Some(0));
        gate.release();
    }
}

#[test]
fn report_missing_folder_on_incomplete_refresh() {
    for code in [KeyCode::Esc, KeyCode::Enter, KeyCode::Char('1')] {
        let Case { mut t, fs, .. } = case(Behavior::Remove, false);
        let mut gate = fs.gate_resolve("/r");
        prompt(&mut t);
        accept(&mut t);
        assert!(t.pump_until(WAIT, |a| a.refreshing()));
        gate.entered.recv_timeout(WAIT).unwrap();
        fs.remove("/r");
        gate.release();
        finished(&mut t);
        t.resize(40, 10);
        let frame = t.render();
        assert!(frame.contains("incomplete measurements") && frame.contains("lower bounds"));
        let keys = frame.lines().last().unwrap();
        for key in ["1 Overview", "Esc back", "q quit"] {
            assert!(keys.contains(key), "{key}\n{frame}");
        }
        t.key(code);
        assert_eq!(t.app().sweep.page, Page::Closed);
        assert_eq!(t.app().view, View::Overview);
        assert!(t.render().contains("INCOMPLETE"));
    }
}

#[test]
fn second_ctrl_c_during_refresh_quits() {
    let Case { mut t, fs, .. } = case(Behavior::Remove, false);
    let mut gate = fs.gate_resolve("/r");
    prompt(&mut t);
    accept(&mut t);
    assert!(t.pump_until(WAIT, |a| a.refreshing()));
    gate.entered.recv_timeout(WAIT).unwrap();
    t.key_mod(KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert_eq!(t.app().phase, Phase::Cancelling);
    assert!(t.app().exit.is_none());
    // `x` again only repeats the stop request.
    t.chars("x");
    assert!(t.app().exit.is_none());
    t.key_mod(KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert_eq!(t.app().exit, Some(crate::tui::EXIT_INTERRUPTED));
    gate.release();
}

#[test]
fn too_small_terminal_names_the_way_out() {
    let Case { mut t, calls, .. } = case(Behavior::Remove, false);
    t.resize(36, 9);
    assert!(t.render().contains("40×10"));
    assert!(t.render().contains("q quits"));
    t.resize(100, 18);
    prompt(&mut t);
    t.resize(36, 9);
    assert!(t.render().contains("40×10"));
    let screen = t.render();
    assert!(
        screen.contains("Esc returns") && !screen.contains("q quits"),
        "{screen}"
    );
    t.key(KeyCode::Esc);
    assert_eq!(t.app().sweep.page, Page::Closed);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn nested_classification_is_advisory_and_paths_are_escaped() {
    let Case {
        mut t, fs, calls, ..
    } = case(Behavior::Remove, false);
    fs.file("/r/build/Cargo.toml", 1, 1)
        .file("/r/build/target/debug/app", 2, 2)
        .file("/r/escape\x1bname", 1, 1);
    t.chars("ry");
    assert!(t.settle());
    let id = t
        .app()
        .result()
        .unwrap()
        .entry_points()
        .find(b"/r/escape\x1bname")
        .unwrap();
    t.rt.app.goto(id);
    t.chars(" ");
    prompt(&mut t);
    let screen = t.render();
    assert!(
        screen.contains("Classification · advisory") && screen.contains("/r/build/target"),
        "{screen}"
    );
    assert!(screen.contains("escape") && !screen.contains('\x1b'));
    assert!(screen.lines().nth(1).unwrap().contains("label warning"));
    accept(&mut t);
    finished(&mut t);
    assert_eq!(calls.load(Ordering::SeqCst), 8);

    let Case { mut t, calls, .. } = case(Behavior::Remove, false);
    t.rt.app.data.as_mut().unwrap().analysis =
        crate::tui::app::AnalysisState::Failed("fixture".into());
    prompt(&mut t);
    assert!(t.render().contains("Classification unavailable."));
    t.resize(40, 10);
    // The notice is not counted as a label warning, even when narrow.
    let header = t.render().lines().nth(1).unwrap().to_owned();
    assert!(header.contains("classification unavailable"), "{header}");
    assert!(!header.contains("label warning"), "{header}");
    // Stress the compact header independently of the classifier.
    let original = t.app().sweep.preview.as_ref().unwrap().clone();
    for n in [2, 100] {
        t.rt.app.sweep.preview = Some(Arc::new(Preview {
            stats: original.stats,
            total: 123456789,
            pipes: 0,
            roots: original.roots.clone(),
            warnings: vec![String::new(); n],
            includes_temp: original.includes_temp,
            classified: true,
            contents: None,
        }));
        t.key(KeyCode::End);
        let frame = t.render();
        assert!(
            frame
                .lines()
                .nth(1)
                .unwrap()
                .contains(&format!("{n} label warnings")),
            "{frame}"
        );
        assert!(frame.contains("Pause builds and file syncing first."));
        assert!(frame.contains("A stop won't undo earlier deletions."));
    }

    let long = Preview {
        stats: original.stats,
        total: 123456789,
        pipes: 12345678,
        includes_temp: true,
        roots: original.roots.clone(),
        warnings: vec![String::new(); 100],
        classified: true,
        contents: None,
    };
    let lines = crate::tui::views::preview_lines(&long, 40);
    assert!(
        lines
            .iter()
            .any(|line| line == "Temporary files may still be in use.")
    );
    assert!(lines.iter().any(|line| line == "123456789 entries"));
    assert!(lines.iter().any(|line| line == "100 label warnings"));
    t.rt.app.sweep.preview = Some(Arc::new(long));
    t.rt.app.sweep.lines = lines;
    t.key(KeyCode::End);
    let narrow = t.render();
    assert!(
        narrow
            .lines()
            .nth(1)
            .unwrap()
            .contains("12345678 named pipes")
    );
    assert!(narrow.contains("Removing pipe names can disrupt jobs."));
    assert!(narrow.contains("[ Cancel ]    Delete"));
    t.key(KeyCode::Esc);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn gated_call_retains_result_and_blocks_conflicts() {
    let Case {
        mut t,
        calls,
        entered,
        release,
        ..
    } = case(Behavior::Remove, true);
    prompt(&mut t);
    accept(&mut t);
    entered.recv_timeout(WAIT).unwrap();
    assert!(t.pump_until(WAIT, |a| a.sweep.progress == "Verifying and deleting"));
    assert_eq!(t.rt.manual.progress.capacity(), Some(1));
    assert_eq!(t.rt.manual.done.capacity(), Some(1));
    t.chars("W rR7");
    t.key(KeyCode::Enter);
    assert_eq!(t.app().selection.set.len(), 1);
    assert!(t.app().sweep.preview.is_none());
    assert_eq!(t.app().generation, 1);
    capture("progress", &t.render());
    t.chars("qq");
    assert!(t.app().exit.is_none());
    assert!(t.render().contains("Cancellation requested"));
    release.send(()).unwrap();
    finished(&mut t);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let result = t.render();
    assert!(result.contains("Partially completed · cancelled"));
    assert!(result.contains("2 unattempted"));
    assert_eq!(t.app().selection.set.len(), 1);
    assert_eq!(t.app().selection.totals.logical, 4096);
    capture("partial", &result);
    t.chars("q");
    assert_eq!(t.app().exit, Some(0));
}

#[test]
fn ctrl_c_escalates_only_on_press_while_cancelling() {
    for preparing in [false, true] {
        for cancel_with_x in [false, true] {
            let Case {
                mut t,
                entered,
                release,
                calls,
                ..
            } = if preparing {
                gated_review_or_account_check(true)
            } else {
                case(Behavior::Remove, true)
            };
            let slot = TuiSlot::with_sweep_wait(Duration::ZERO);
            t.rt.manual.slot = Some(slot.clone());
            if preparing {
                t.chars("W");
            } else {
                prompt(&mut t);
                accept(&mut t);
            }
            entered.recv_timeout(WAIT).unwrap();
            let exited = t.rt.manual.exited.clone();
            let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
            t.resize(36, 9);
            assert!(t.render().contains("40×10"));
            assert!(t.render().contains("Ctrl+C cancels"));
            t.resize(40, 10);
            assert!(
                t.render()
                    .lines()
                    .last()
                    .unwrap()
                    .contains("x/Esc/q/n/Ctrl+C cancel")
            );
            let repeat = KeyEvent {
                kind: KeyEventKind::Repeat,
                ..ctrl_c
            };
            if cancel_with_x {
                t.send(Msg::Key(repeat));
                assert!(!t.app().sweep.cancelling);
                t.chars("x");
            } else {
                t.send(Msg::Key(ctrl_c));
            }
            assert!(t.app().sweep.cancelling);
            let cancelling = t.render();
            assert!(cancelling.contains("Cancellation requested"));
            assert_eq!(cancelling.lines().last().unwrap().trim(), "Ctrl+C quits");
            t.resize(36, 9);
            assert!(t.render().contains("40×10"));
            assert!(t.render().contains("Ctrl+C quits"));
            t.chars("xxqn");
            t.key(KeyCode::Esc);
            t.send(Msg::Key(repeat));
            t.send(Msg::Key(KeyEvent {
                kind: KeyEventKind::Release,
                ..ctrl_c
            }));
            assert!(t.app().exit.is_none());
            t.send(Msg::Key(ctrl_c));
            assert_eq!(t.app().exit, Some(crate::tui::EXIT_INTERRUPTED));
            drop(t);
            assert_eq!(
                exited.try_recv(),
                Err(crossbeam_channel::TryRecvError::Empty)
            );
            if !preparing {
                assert_unknown(&slot.finish_sweep().unwrap());
            }
            assert!(slot.finish_sweep().is_none());
            release.send(()).unwrap();
            assert_eq!(
                exited.recv_timeout(WAIT),
                Err(crossbeam_channel::RecvTimeoutError::Disconnected)
            );
            assert_eq!(calls.load(Ordering::SeqCst), usize::from(!preparing));
        }
    }
}

#[test]
fn shutdown_retains_inflight_receipt_without_joining() {
    let Case {
        mut t,
        entered,
        release,
        ..
    } = case(Behavior::Remove, true);
    // Longer than the product bound: the report arrives because the gate
    // is released, never because a deadline happened to be generous.
    let slot = TuiSlot::with_sweep_wait(WAIT);
    t.rt.manual.slot = Some(slot.clone());
    prompt(&mut t);
    accept(&mut t);
    entered.recv_timeout(WAIT).unwrap();
    let exited = t.rt.manual.exited.clone();
    t.send(Msg::Signal);
    assert!(slot.interrupt_sweep() && slot.interrupt_sweep());
    t.rt.shutdown();
    drop(t);
    release.send(()).unwrap();
    assert!(slot.finish_sweep().unwrap().contains("1 confirmed removed"));
    assert!(slot.finish_sweep().is_none());
    assert!(
        exited
            .recv_timeout(WAIT)
            .is_err_and(|e| e == crossbeam_channel::RecvTimeoutError::Disconnected)
    );
}

struct Held {
    slot: Arc<TuiSlot>,
    release: Sender<()>,
    exited: Receiver<()>,
    calls: Arc<AtomicUsize>,
}

/// A confirmed Sweep inside its first native call while the explorer has
/// already shut down: the situation the shutdown wait is about.
fn held_after_shutdown(wait: Duration) -> Held {
    let Case {
        mut t,
        entered,
        release,
        calls,
        ..
    } = case(Behavior::Remove, true);
    let slot = TuiSlot::with_sweep_wait(wait);
    t.rt.manual.slot = Some(slot.clone());
    prompt(&mut t);
    accept(&mut t);
    entered.recv_timeout(WAIT).unwrap();
    let exited = t.rt.manual.exited.clone();
    t.send(Msg::Signal);
    t.rt.shutdown();
    drop(t);
    Held {
        slot,
        release,
        exited,
        calls,
    }
}

impl Held {
    /// The held call returns; cancellation dispatches nothing after it and
    /// the worker ends on its own.
    fn release(self) {
        self.release.send(()).unwrap();
        assert!(
            self.exited
                .recv_timeout(WAIT)
                .is_err_and(|e| e == crossbeam_channel::RecvTimeoutError::Disconnected)
        );
        assert_eq!(self.calls.load(Ordering::SeqCst), 1);
    }
}

fn assert_unknown(summary: &str) {
    assert!(summary.starts_with("Sweep · Outcome unknown"), "{summary}");
    assert!(
        summary.contains("may still complete") && summary.contains("Deletion may have occurred"),
        "{summary}"
    );
    for claim in [
        "Cancelled",
        "confirmed removed",
        "no deletion",
        "No deletion",
        "not deleted",
        "Rejected",
    ] {
        assert!(!summary.contains(claim), "{claim}: {summary}");
    }
}

#[test]
fn shutdown_wait_times_out_as_unknown() {
    let held = held_after_shutdown(Duration::ZERO);
    assert_unknown(&held.slot.finish_sweep().unwrap());
    // Not joined: the worker is still inside the native call.
    assert_eq!(
        held.exited.try_recv(),
        Err(crossbeam_channel::TryRecvError::Empty)
    );
    assert!(held.slot.finish_sweep().is_none());
    held.release();
}

#[test]
fn repeated_interrupt_forces_exit_once() {
    use crate::tui::terminal::{Forced, Signal};
    let held = held_after_shutdown(Duration::from_secs(3600));
    // The first signal only cancels: the session ends on its own.
    assert_eq!(held.slot.on_signal(false), Signal::Continue);
    let Signal::Exit(Forced {
        summary: Some(summary),
        ..
    }) = held.slot.on_signal(true)
    else {
        panic!("a repeated signal must force exit with the summary")
    };
    assert_unknown(&summary);
    // Nobody prints it a second time.
    assert!(held.slot.finish_sweep().is_none());
    assert_eq!(held.slot.on_signal(true), Signal::Exit(Forced::default()));
    held.release();
}

#[test]
fn signal_during_shutdown_wait_forces_exit() {
    use crate::tui::terminal::{Forced, Signal};
    let held = held_after_shutdown(Duration::from_secs(3600));
    let receipt = held.slot.begin_shutdown().unwrap();
    let (tx, waited) = bounded(1);
    let slot = held.slot.clone();
    std::thread::spawn(move || tx.send(slot.await_sweep(&receipt)));
    let Signal::Exit(Forced {
        summary: Some(summary),
        ..
    }) = held.slot.on_signal(false)
    else {
        panic!("a signal during the shutdown wait must force exit")
    };
    assert_unknown(&summary);
    // The bounded wait wakes at once and leaves printing to the handler.
    assert_eq!(waited.recv_timeout(WAIT).unwrap(), None);
    held.release();
}

#[test]
fn forced_exit_prefers_an_arrived_report() {
    use crate::tui::terminal::{Forced, Signal};
    let Case {
        mut t,
        entered,
        release,
        ..
    } = case(Behavior::Remove, true);
    let slot = TuiSlot::with_sweep_wait(Duration::from_secs(3600));
    t.rt.manual.slot = Some(slot.clone());
    prompt(&mut t);
    accept(&mut t);
    entered.recv_timeout(WAIT).unwrap();
    release.send(()).unwrap();
    finished(&mut t);
    let Signal::Exit(Forced {
        summary: Some(summary),
        ..
    }) = slot.on_signal(true)
    else {
        panic!("the arrived report must be printed")
    };
    assert!(
        summary.starts_with("Sweep · Removal complete · 3 confirmed removed"),
        "{summary}"
    );
}

#[test]
fn validation_failure_partial_uncertain_and_worker_panic() {
    for (behavior, label, untouched) in [
        (Behavior::Reject, "Rejected before mutation", 3),
        (Behavior::Fail(0), "Failed", 2),
        (Behavior::Fail(1), "Partially completed", 1),
        (Behavior::Unknown, "Uncertain effect", 2),
        (Behavior::Panic, "Uncertain effect", 2),
    ] {
        let Case { mut t, .. } = case(behavior, false);
        prompt(&mut t);
        accept(&mut t);
        finished(&mut t);
        let screen = t.render();
        assert!(screen.contains(label), "{screen}");
        assert!(screen.contains(&format!("{untouched} unattempted")));
        assert_eq!(
            t.app().selection.set.is_empty(),
            matches!(behavior, Behavior::Unknown | Behavior::Panic)
        );
        assert!(screen.contains("1 Overview · Esc back · q quit"));
        t.chars("1");
        assert_eq!(t.app().view, View::Overview);
        assert_eq!(t.app().sweep.page, Page::Closed);
    }
}

#[test]
fn refresh_failure_retry_and_surviving_ancestor() {
    let Case {
        mut t, fs, calls, ..
    } = case(Behavior::Remove, false);
    t.key(KeyCode::Up);
    t.key(KeyCode::Enter);
    t.chars(" ");
    let mut gate = fs.gate_resolve("/r");
    prompt(&mut t);
    assert_eq!(t.app().sweep.preview.as_ref().unwrap().total, 3);
    assert_eq!(t.app().sweep.preview.as_ref().unwrap().roots.len(), 1);
    accept(&mut t);
    assert!(t.pump_until(WAIT, |a| a.refreshing()));
    gate.entered.recv_timeout(WAIT).unwrap();
    assert!(t.app().provisional());
    let g = t.app().generation;
    t.send(Msg::Driver(super::super::driver::DriverEvent::Failed {
        generation: g,
        message: "injected failure".into(),
        interrupted: false,
    }));
    let failure = t.render();
    assert!(failure.contains("Refresh failed · injected failure"));
    assert!(failure.contains("Refresh incomplete") && failure.contains("r retry refresh · q quit"));
    t.resize(40, 10);
    let failure = t.render();
    assert!(
        failure
            .lines()
            .nth(8)
            .unwrap()
            .contains("Refresh incomplete")
    );
    let keys = failure.lines().last().unwrap();
    assert!(
        keys.contains("r retry") && keys.contains("1 Overview"),
        "{failure}"
    );
    t.key(KeyCode::Esc);
    assert_eq!(t.app().sweep.page, Page::Closed);
    assert_eq!(t.app().view, View::Explorer);
    assert!(
        t.app()
            .result()
            .unwrap()
            .node(t.app().explorer.dir.unwrap())
            .path()
            .ends_with("r")
    );
    t.resize(100, 18);
    t.chars(" W");
    let frame = t.render();
    assert!(frame.contains("Selection kept") && frame.contains("r retry"));
    assert!(!frame.contains("1 B") && !frame.contains("W Sweep"));
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    gate.release();
    t.chars("r");
    assert_eq!(t.app().generation, g + 1);
    assert!(t.settle());
    assert!(!t.app().provisional());
    assert_eq!(t.app().selection.totals.logical, 1);
    assert_eq!(t.app().view, View::Explorer);
    assert_eq!(
        t.app()
            .result()
            .unwrap()
            .node(t.app().explorer.dir.unwrap())
            .path()
            .to_str(),
        Some("/r")
    );
    t.chars("V");
    assert!(t.render().contains("3 confirmed removed"));
    assert!(
        t.render()
            .lines()
            .last()
            .unwrap()
            .contains("Enter/Esc back")
    );
}

#[test]
fn lost_scanner_keeps_restart_guidance_on_the_report() {
    let Case { mut t, fs, .. } = case(Behavior::Remove, false);
    let mut gate = fs.gate_resolve("/r");
    prompt(&mut t);
    accept(&mut t);
    assert!(t.pump_until(WAIT, |a| a.refreshing()));
    gate.entered.recv_timeout(WAIT).unwrap();
    t.send(Msg::Lost(crate::tui::Component::Driver));
    gate.release();
    for (w, h) in [(40, 10), (120, 40)] {
        t.resize(w, h);
        let frame = t.render();
        assert!(
            frame
                .lines()
                .nth_back(1)
                .unwrap()
                .to_lowercase()
                .contains("restart sweep")
        );
        let keys = frame.lines().last().unwrap();
        assert!(keys.contains("q quit") && !keys.contains("retry") && !keys.contains("Enter"));
    }
}

fn capture(name: &str, screen: &str) {
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        println!("BEGIN-{name}\n{screen}END-{name}");
        return;
    }
    let expected = std::fs::read_to_string(format!("tests/golden/tui-sweep-{name}.txt")).unwrap();
    assert_eq!(screen, expected);
}

#[test]
fn successful_refresh_and_screens() {
    let Case {
        mut t, calls, fs, ..
    } = case(Behavior::Remove, false);
    let before = t.app().result().unwrap().identity().clone();
    prompt(&mut t);
    capture("confirm", &t.render());
    t.resize(40, 10);
    capture("narrow", &t.render());
    t.resize(100, 18);
    t.render();
    accept(&mut t);
    finished(&mut t);
    assert_ne!(t.app().result().unwrap().identity(), &before);
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    assert_eq!(t.app().result().unwrap().totals().logical, 1);
    capture("report", &t.render());
    t.resize(40, 10);
    capture("report-40x10", &t.render());
    t.resize(100, 18);
    t.render();
    t.key(KeyCode::Esc);
    capture("refreshed", &t.render());

    // The report, search editor and Help compete for space during a rescan.
    // The stop and quit controls must survive even at minimum width.
    t.resize(40, 10);
    let mut gate = fs.gate_resolve("/r");
    t.chars("5r");
    gate.entered.recv_timeout(WAIT).unwrap();
    let frame = t.render();
    gate.release();
    let keys = frame.lines().nth(9).unwrap();
    assert!(
        keys.contains("Ctrl+C") && keys.ends_with("q quit"),
        "{frame}"
    );
}

#[cfg(target_os = "macos")]
#[path = "../../../tests/support/manual_pty.rs"]
mod pty;

#[cfg(any(all(target_os = "macos", target_arch = "aarch64"), target_os = "linux"))]
#[path = "../../../tests/support/resize_pty.rs"]
mod resize_pty;

#[test]
fn narrow_report_exposes_every_continuation() {
    let Case { mut t, fs, .. } = case(Behavior::Reject, false);
    let long = format!(
        "/r/build/{}tail\x1b\u{202e}",
        "very-long-深い-name/".repeat(20)
    );
    fs.file(&long, 10, 10);
    t.chars("ry");
    assert!(t.settle());
    prompt(&mut t);
    accept(&mut t);
    finished(&mut t);
    t.resize(40, 10);
    let s = &t.app().sweep;
    let record = s.record.as_ref().unwrap();
    let expected: Vec<_> = s
        .lines
        .iter()
        .cloned()
        .chain((0..record.len()).map(|i| record.entry(i).unwrap()))
        .flat_map(|text| crate::tui::views::details::wrap(&text, 38))
        .collect();
    assert!(expected.len() > 20);
    assert!(expected.concat().contains("tail\\x1b\\u202e"));
    let continuation = expected
        .iter()
        .position(|row| row.contains("tail"))
        .unwrap();
    // Five report rows remain above the guidance row at 40×10.
    assert!(continuation > 0 && continuation + 5 <= expected.len());
    for start in 0..=expected.len() - 5 {
        let frame = t.render();
        assert!(!frame.contains('\x1b') && !frame.contains('\u{202e}'));
        for (line, value) in frame.lines().skip(2).take(5).zip(&expected[start..]) {
            assert_eq!(line.trim_end(), format!(" {value}").trim_end());
        }
        if start == continuation {
            for (w, h) in [(80, 14), (39, 9), (53, 12)] {
                t.resize(120, 100);
                assert!(t.render().contains("0 confirmed removed"));
                t.resize(w, h);
                t.render();
                t.resize(40, 10);
                assert_eq!(t.render(), frame);
            }
            // A new continuation in the same item must replace the byte
            // anchor even though the logical item number hasn't changed.
            t.key(KeyCode::Up);
            let previous = t.render();
            assert_ne!(previous, frame);
            t.resize(120, 100);
            t.resize(40, 10);
            assert_eq!(t.render(), previous);
            t.key(KeyCode::Down);
            assert_eq!(t.render(), frame);
        }
        t.key(KeyCode::Down);
    }
    let last = t.render();
    t.chars("G");
    assert_eq!(t.render(), last);
    t.key(KeyCode::Home);
    t.key(KeyCode::PageDown);
    let anchor = t.render();
    t.resize(36, 9);
    assert!(t.render().contains("40×10"));
    assert!(t.render().contains("too small"));
    t.resize(80, 14);
    t.render();
    t.resize(40, 10);
    assert_eq!(t.render(), anchor);
    t.key(KeyCode::PageUp);
    let first = t.render();
    t.chars("kg");
    assert_eq!(t.render(), first);
    t.key(KeyCode::End);
    assert_eq!(t.render(), last);
    t.key(KeyCode::Enter);
    t.chars("V");
    let replay = t.render();
    assert_eq!(
        replay.lines().take(7).collect::<Vec<_>>(),
        first.lines().take(7).collect::<Vec<_>>()
    );
    assert!(replay.contains("Enter/Esc back"));
}

#[test]
fn report_resize_preserves_the_last_page_until_navigation() {
    let Case { mut t, fs, .. } = case(Behavior::Fail(0), false);
    for i in 0..12 {
        fs.file(&format!("/r/build/{i:03}.txt"), 10, 10);
    }
    t.chars("ry");
    assert!(t.settle());
    prompt(&mut t);
    accept(&mut t);
    finished(&mut t);
    t.resize(40, 10);
    let first = t.render();
    t.key(KeyCode::End);
    let last = t.render();
    assert!(last.lines().nth_back(1).unwrap().ends_with("14 / 18"));
    for (w, h) in [(120, 30), (40, 30), (80, 35)] {
        t.resize(w, h);
        assert!(t.render().lines().nth_back(1).unwrap().ends_with("1 / 18"));
        t.chars("z"); // Unrelated input must not adopt the temporary top.
        t.resize(40, 10);
        assert_eq!(t.render(), last);
    }

    // Move from the visible top of the enlarged last page.
    t.resize(40, 14);
    assert!(t.render().lines().nth_back(1).unwrap().ends_with("10 / 18"));
    t.key(KeyCode::Up);
    assert!(t.render().lines().nth_back(1).unwrap().ends_with("9 / 18"));
    t.resize(40, 10);
    assert!(t.render().lines().nth_back(1).unwrap().ends_with("9 / 18"));
    t.resize(120, 30);
    t.key(KeyCode::Home);
    t.resize(40, 10);
    assert_eq!(t.render(), first);

    // The first call failed, so the same tree can produce a fresh report.
    t.key(KeyCode::End);
    assert_eq!(t.render(), last);
    t.key(KeyCode::Esc);
    assert_eq!(t.app().selection.set.len(), 1);
    t.render();
    prompt(&mut t);
    accept(&mut t);
    finished(&mut t);
    assert!(t.render().contains("15 confirmed removed"));
}

#[test]
fn repeated_reports_release_previous_arenas_and_reuse_worker() {
    let Case { mut t, fs, .. } = case(Behavior::Remove, false);
    for i in 0..20 {
        fs.file(&format!("/r/unit{i:02}"), 2, 2);
    }
    t.chars("ry");
    assert!(t.settle());
    let mut retired = Vec::new();
    let mut reports = Vec::new();
    let mut worker: Option<Receiver<()>> = None;
    for i in 0..=20 {
        if i != 0 {
            let id = t
                .app()
                .result()
                .unwrap()
                .entry_points()
                .find(format!("/r/unit{:02}", i - 1).as_bytes())
                .unwrap();
            t.rt.app.goto(id);
            t.chars(" ");
        }
        let scan = Arc::downgrade(t.app().result().unwrap());
        prompt(&mut t);
        let exited = t.rt.manual.exited.clone();
        assert!(
            worker
                .get_or_insert_with(|| exited.clone())
                .same_channel(&exited)
        );
        accept(&mut t);
        finished(&mut t);
        assert!(scan.upgrade().is_some());
        assert!(
            retired
                .iter()
                .all(|old: &std::sync::Weak<ScanResult>| old.upgrade().is_none())
        );
        assert!(
            reports
                .iter()
                .all(|old: &std::sync::Weak<Record>| old.upgrade().is_none())
        );
        retired.push(scan);
        reports.push(Arc::downgrade(t.app().sweep.record.as_ref().unwrap()));
        assert!(t.app().selection.set.is_empty());
        t.render();
        t.key(KeyCode::Enter);
    }
    assert_eq!(t.app().result().unwrap().totals().logical, 1);
    drop(t);
    assert_eq!(
        worker.unwrap().recv_timeout(WAIT),
        Err(crossbeam_channel::RecvTimeoutError::Disconnected)
    );
    assert!(reports.iter().all(|old| old.upgrade().is_none()));
    assert!(retired.iter().all(|old| old.upgrade().is_none()));
}

#[test]
fn queued_tab_cannot_arm_a_newly_drawn_prompt() {
    for code in [KeyCode::Tab, KeyCode::BackTab] {
        for focused in [false, true] {
            let mut a = App::new(config(), Instant::now());
            let before = a.clock;
            a.sweep.page = Page::Confirm;
            a.sweep.delete = focused;
            let drawn = before + Duration::from_millis(1);
            a.sweep_drawn((80, 24), drawn);
            let key = KeyEvent::new(code, KeyModifiers::NONE);
            // The input thread read this before the frame, but the UI
            // dequeues it only after the frame was committed.
            if a.accept_sweep_input(before, &Msg::Key(key)) {
                a.sweep_key(key);
            }
            assert!(!a.sweep.delete, "{code:?}, previously focused={focused}");
            a.sweep_drawn((80, 24), drawn);
            a.sweep_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            assert!(matches!(a.sweep.action, Some(Action::Discard)));
        }
    }
}
mod remaining;
