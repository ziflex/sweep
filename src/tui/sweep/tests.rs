use super::*;
use crate::{
    platform::{Kind, Meta},
    scanner::{Engine, Exclude},
    storage::{ChildSpec, ScanBuilder, ScanInfo, State},
    testkit::MemFs,
    tui::{Config, DriverEnv, Harness, Msg, ScanRequest, Scope, state::Measure},
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::UNIX_EPOCH;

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
        now: UNIX_EPOCH,
        color: false,
    }
}

fn env() -> DriverEnv {
    DriverEnv {
        home: "/home/test".into(),
        getenv: Arc::new(|_| None),
        read_file: Arc::new(|_, _| Ok(crate::targets::ConfigRead::absent())),
        probe: Arc::new(|_, _| panic!("no probes")),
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
fn first_call_uncertainty_is_not_no_effect() {
    let mut b = ScanBuilder::new();
    let meta = Meta {
        kind: Kind::Dir,
        dev: 1,
        ino: 1,
        btime: 1,
        ..Default::default()
    };
    let dir = b.add_tree(b"/r", &meta, State::Scanned).unwrap();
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
        let request =
            engine::Request::prepare_with(r.clone(), selected, &CancelToken::new(), |_| {})
                .unwrap();
        let record = Record::new(engine::Report {
            request,
            attempts: vec![engine::Attempt {
                call: if failed { Err(5) } else { Ok(()) },
                observed: engine::Observation::Unknown,
                uncertainty: Some(engine::Error::Uncertain),
            }],
            removed: 0,
            stopped: Some((Some(id), engine::Error::Uncertain)),
            interrupted_step: None,
        });
        assert_eq!(record.outcome, "Uncertain effect");
        assert!(record.counts.contains("1 uncertain · 0 unattempted"));
        assert_eq!(record.counts.contains("1 failed calls"), failed);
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
    Fail(usize),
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
    fn inspect(
        &mut self,
        _: &ScanResult,
        _: crate::storage::Node<'_>,
        _: &CancelToken,
    ) -> Result<(), engine::Error> {
        if matches!(self.behavior, Behavior::Reject) {
            Err(engine::Error::Changed)
        } else {
            Ok(())
        }
    }
    fn apply(
        &mut self,
        step: engine::Step<'_>,
        _: &CancelToken,
    ) -> Result<engine::Attempt, engine::Error> {
        let index = self.calls.fetch_add(1, Ordering::SeqCst);
        if let Some((entered, release)) = self.gate.take() {
            entered.send(()).unwrap();
            release.recv_timeout(WAIT).unwrap();
        }
        let failed = matches!(self.behavior,Behavior::Fail(i) if i==index);
        if !failed {
            self.fs.remove(step.entry().1.path().to_str().unwrap());
        }
        if matches!(self.behavior, Behavior::Panic) {
            panic!("lost return")
        }
        let unknown = matches!(self.behavior, Behavior::Unknown);
        Ok(engine::Attempt {
            call: if failed { Err(libc::EACCES) } else { Ok(()) },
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
    let mut t = Harness::new(Engine::new(fs.clone(), 2), config(), env(), 100, 18);
    assert!(t.settle());
    let calls = Arc::new(AtomicUsize::new(0));
    let (tx, entered) = bounded(1);
    let (release, rx) = bounded(1);
    let network = fs.clone();
    let counter = calls.clone();
    let opens = AtomicUsize::new(0);
    t.rt.fixture_sweep(Arc::new(move || {
        let first = opens.fetch_add(1, Ordering::SeqCst) == 0;
        Ok(Box::new(Fake {
            fs: network.clone(),
            calls: counter.clone(),
            behavior: if first { Behavior::Remove } else { behavior },
            gate: block.then(|| (tx.clone(), rx.clone())),
        }))
    }));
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
    assert!(t.render().contains("[ Cancel ]"));
}
fn accept(t: &mut Harness) {
    t.key(KeyCode::Right);
    assert!(t.render().contains("[ Delete permanently ]"));
    t.key(KeyCode::Enter);
}
fn finished(t: &mut Harness) {
    assert!(t.pump_until(WAIT, |a| a.sweep.page == Page::Report
        && !a.sweep.refreshing));
    assert!(t.settle());
}

#[test]
fn cancelled_stale_and_unsupported_never_dispatch() {
    for change in 0..7 {
        let Case { mut t, calls, .. } = case(Behavior::Remove, false);
        if change == 0 {
            t.rt.app.sweep.available = false;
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
fn review_is_separate_and_protections_cannot_be_confirmed() {
    let Case { mut t, calls, .. } = case(Behavior::Remove, false);
    t.chars("7W");
    assert_eq!(t.app().sweep.page, Page::Closed);
    t.chars("2");
    t.rt.fixture_sweep(Arc::new(|| Err(engine::Error::Protected)));
    t.chars("W");
    assert!(t.pump_until(WAIT, |a| a.sweep.page == Page::Blocked));
    assert!(t.render().contains("Protected location"));
    t.key(KeyCode::Right);
    t.key(KeyCode::Enter);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn stop_before_or_after_confirmation_during_preflight() {
    for preparing in [true, false] {
        let Case {
            mut t, calls, fs, ..
        } = case(Behavior::Remove, false);
        let (tx, entered) = bounded(1);
        let (release, rx) = bounded(1);
        let counter = calls.clone();
        let opens = AtomicUsize::new(0);
        t.rt.fixture_sweep(Arc::new(move || {
            if (opens.fetch_add(1, Ordering::SeqCst) == 0) == preparing {
                tx.send(()).unwrap();
                rx.recv_timeout(WAIT).unwrap();
            }
            Ok(Box::new(Fake {
                fs: fs.clone(),
                calls: counter.clone(),
                behavior: Behavior::Remove,
                gate: None,
            }))
        }));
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
fn cancelled_refresh_never_reinstalls_old_measurements() {
    let Case { mut t, fs, .. } = case(Behavior::Remove, false);
    let mut gate = fs.gate_resolve("/r");
    prompt(&mut t);
    accept(&mut t);
    assert!(t.pump_until(WAIT, |a| a.sweep.refreshing));
    gate.entered.recv_timeout(WAIT).unwrap();
    t.chars("x");
    gate.release();
    assert!(t.pump_until(WAIT, |a| !a.sweep.refreshing));
    let screen = t.render();
    assert!(
        screen.contains("Refresh cancelled") && screen.contains("3 confirmed removed"),
        "{screen}"
    );
    t.key(KeyCode::Esc);
    assert_eq!(t.app().sweep.page, Page::Report);
    assert!(t.app().result().is_none());
    t.chars("r");
    finished(&mut t);
    assert_eq!(t.app().result().unwrap().totals().logical, 1);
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
    accept(&mut t);
    finished(&mut t);
    assert_eq!(calls.load(Ordering::SeqCst), 8);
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
    assert!(t.pump_until(WAIT, |a| a.sweep.progress == "Deleting permanently"));
    assert_eq!(t.rt.manual.progress.capacity(), Some(1));
    assert_eq!(t.rt.manual.done.capacity(), Some(1));
    t.chars("W rR7");
    t.key(KeyCode::Enter);
    assert_eq!(t.app().selection.set.len(), 1);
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
    capture("partial", &result);
    t.chars("q");
    assert_eq!(t.app().exit, Some(0));
}

#[test]
fn shutdown_retains_inflight_receipt_without_joining() {
    let Case {
        mut t,
        entered,
        release,
        ..
    } = case(Behavior::Remove, true);
    let slot = TuiSlot::new();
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
        assert!(t.app().selection.set.is_empty());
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
    assert!(t.pump_until(WAIT, |a| a.sweep.refreshing));
    gate.entered.recv_timeout(WAIT).unwrap();
    assert!(t.app().data.is_none());
    let g = t.app().generation;
    t.send(Msg::Driver(super::super::driver::DriverEvent::Failed {
        generation: g,
        message: "injected failure".into(),
        interrupted: false,
    }));
    assert!(t.render().contains("Measurements unavailable"));
    assert!(t.app().data.is_none());
    t.chars("W");
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    gate.release();
    t.chars("r");
    finished(&mut t);
    t.render();
    t.key(KeyCode::Enter);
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
    let Case { mut t, calls, .. } = case(Behavior::Remove, false);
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
    t.key(KeyCode::Esc);
    capture("refreshed", &t.render());
}

#[cfg(target_os = "macos")]
#[path = "../../../tests/support/manual_pty.rs"]
mod pty;
