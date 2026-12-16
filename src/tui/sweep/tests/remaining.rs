use super::*;
use std::sync::Mutex;

#[derive(Default)]
struct Log {
    passes: AtomicUsize,
    checked: Mutex<Vec<(usize, NodeId)>>,
    attempts: Mutex<Vec<NodeId>>,
}
type Check = dyn Fn(usize, crate::storage::Node<'_>) -> Result<(), engine::Error> + Send + Sync;
struct Script {
    log: Arc<Log>,
    pass: usize,
    check: Arc<Check>,
    fake: Fake,
}
impl engine::Backend for Script {
    fn inspect(
        &mut self,
        _: &ScanResult,
        n: crate::storage::Node<'_>,
        _: &CancelToken,
    ) -> Result<(), engine::InspectionFailure> {
        self.log.checked.lock().unwrap().push((self.pass, n.id()));
        (self.check)(self.pass, n).map_err(Into::into)
    }
    fn apply(
        &mut self,
        step: engine::Step<'_>,
        cancel: &CancelToken,
    ) -> Result<engine::Attempt, engine::Error> {
        self.log.attempts.lock().unwrap().push(step.entry().1.id());
        self.fake.apply(step, cancel)
    }
}
fn setup(
    fs: Arc<MemFs>,
    behavior: Behavior,
    check: impl Fn(usize, crate::storage::Node<'_>) -> Result<(), engine::Error> + Send + Sync + 'static,
) -> (Harness, Arc<Log>) {
    let mut t = Harness::new(Engine::new(fs.clone(), 2), config(), env(), 80, 24);
    assert!(t.settle());
    let log = Arc::new(Log::default());
    let shared = log.clone();
    let check = Arc::new(check);
    t.rt.fixture_sweep(Arc::new(move || {
        Ok(Box::new(Script {
            pass: shared.passes.fetch_add(1, Ordering::SeqCst),
            log: shared.clone(),
            check: check.clone(),
            fake: Fake {
                fs: fs.clone(),
                calls: Arc::default(),
                behavior,
                gate: None,
            },
        }))
    }));
    (t, log)
}
fn node(t: &Harness, p: &str) -> NodeId {
    locate::find(t.app().result().unwrap(), p.as_bytes()).unwrap()
}
fn mark(t: &mut Harness, p: &str) -> NodeId {
    let id = node(t, p);
    t.rt.app.goto(id);
    assert_eq!(t.app().highlighted(), Some(id));
    t.chars(" ");
    id
}
fn prepare(t: &mut Harness, key: &str, page: Page) -> String {
    t.chars(key);
    assert!(t.pump_until(WAIT, |a| a.sweep.page != Page::Preparing));
    let screen = t.render();
    assert_eq!(t.app().sweep.page, page, "{screen}");
    screen
}

#[test]
fn seventeen_marks_changed_descendant() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/app/git-shadow/index", 15, 4096);
    for i in 0..16 {
        fs.file(&format!("/r/app/item-{i:02}/.data"), 10, 4096);
    }
    let (mut t, log) = setup(fs, Behavior::Remove, |_, n| {
        if n.name_bytes() == b"index" {
            Err(engine::Error::Changed)
        } else {
            Ok(())
        }
    });
    let folder = mark(&mut t, "/r/app/git-shadow");
    let mut order = vec![];
    for i in 0..16 {
        let p = format!("/r/app/item-{i:02}");
        order.push(node(&t, &format!("{p}/.data")));
        order.push(mark(&mut t, &p));
    }
    let original = t.app().selection.set.clone();
    let mut remaining = original.clone();
    remaining.remove(&folder);
    for cancel in [true, false] {
        let blocked = prepare(&mut t, "W", Page::Blocked);
        assert!(
            blocked.contains("17 selected · 1 blocked · 16 remaining"),
            "{blocked}"
        );
        assert!(blocked.contains("s Review remaining"));
        assert!(blocked.contains("Selected folder · /r/app/git-shadow"));
        if cancel {
            capture("blocked", &blocked);
        }
        assert_eq!(t.app().selection.set, original);
        assert!(log.attempts.lock().unwrap().is_empty());
        let reduced = prepare(&mut t, "s", Page::Confirm);
        assert!(reduced.contains("[ Cancel ]    Delete"));
        // The skipped folder is no longer selected on the deletion prompt.
        assert!(
            reduced.contains("Skipped folder · /r/app/git-shadow")
                && !reduced.contains("Selected folder"),
            "{reduced}"
        );
        if cancel {
            capture("remaining", &reduced);
        }
        assert_eq!(t.app().selection.set, remaining);
        assert_eq!(t.app().sweep.preview.as_ref().unwrap().total, order.len());
        assert!(log.attempts.lock().unwrap().is_empty());
        if cancel {
            t.key(KeyCode::Enter);
            assert_eq!(t.app().selection.set, original);
            assert!(log.attempts.lock().unwrap().is_empty());
        }
    }
    accept(&mut t);
    finished(&mut t);
    assert_eq!(*log.attempts.lock().unwrap(), order);
    assert_eq!(log.passes.load(Ordering::SeqCst), 5);
    node(&t, "/r/app/git-shadow/index");
}

#[test]
fn mixed_failures_skip_whole_groups_and_restore_marks() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/a/.nested", 42, 4096)
        .file("/r/a/bad", 2, 2)
        .fail_lstat("/r/a/bad", libc::EACCES)
        .file("/r/a/deep/child", 4, 4)
        .file("/r/a/unmarked", 3, 3)
        .file("/r/z", 3, 3)
        .link("/r/a/.nested", "/r/a-copy")
        .symlink("/r/link", "/r/a");
    let (mut t, log) = setup(fs, Behavior::Remove, |_, n| match n.name_bytes() {
        b".nested" | b"z" => Err(engine::Error::Changed),
        b"deep" => Err(engine::Error::Unexpected),
        _ => Ok(()),
    });
    let a = mark(&mut t, "/r/a");
    let nested = mark(&mut t, "/r/a/.nested");
    let child = mark(&mut t, "/r/a/deep/child");
    let sibling = mark(&mut t, "/r/a-copy");
    let link = mark(&mut t, "/r/link");
    mark(&mut t, "/r/z");
    let r = node(&t, "/r");
    let unmarked = node(&t, "/r/a/unmarked");
    let original = t.app().selection.clone();
    let revision = t.app().sweep.revision;
    t.chars("/a-copy");
    t.key(KeyCode::Enter);
    t.resize(165, 30);
    let blocked = prepare(&mut t, "W", Page::Blocked);
    assert!(
        blocked.contains("6 marks · 4 top-level items")
            && blocked.contains("2 blocked · 2 remaining"),
        "{blocked}"
    );
    assert!(
        blocked.contains("permission denied")
            && blocked.contains("Entry changed")
            && blocked.contains("Contents not fully checked"),
        "{blocked}"
    );
    let positions =
        ["/r/a/.nested", "/r/a/bad", "/r/a/deep", "/r/z"].map(|p| blocked.find(p).unwrap());
    assert!(positions.windows(2).all(|p| p[0] < p[1]));
    assert!(!blocked.contains("deep/child"));
    assert!(!log.checked.lock().unwrap().contains(&(0, child)));
    assert!(log.checked.lock().unwrap().contains(&(0, sibling)));
    let reduced = prepare(&mut t, "s", Page::Confirm);
    assert!(reduced.contains("2 entries · 2 roots") && reduced.contains("Skipped groups · 2"));
    assert_eq!(t.app().selection.set, [sibling, link].into());
    assert_eq!(t.app().partial_selection(r), Some(2));
    let p = t.app().sweep.preview.as_ref().unwrap();
    assert_eq!(
        (p.stats.logical, p.stats.allocated),
        (
            t.app().selection.totals.logical,
            t.app().selection.totals.allocated
        )
    );
    t.key(KeyCode::Esc);
    assert!(t.settle());
    assert_eq!(t.app().selection.set, original.set);
    assert_eq!(t.app().selection.totals, original.totals);
    assert_eq!(t.app().sweep.revision, revision + 2);
    assert_eq!(t.app().partial_selection(r), Some(6));
    assert_eq!(t.app().selected_ancestor(unmarked), Some(a));
    prepare(&mut t, "W", Page::Blocked);
    prepare(&mut t, "s", Page::Confirm);
    accept(&mut t);
    finished(&mut t);
    assert_eq!(*log.attempts.lock().unwrap(), [sibling, link]);
    assert!(
        !log.checked
            .lock()
            .unwrap()
            .iter()
            .any(|&(pass, id)| matches!(pass, 1 | 3 | 4)
                && [a, child, nested, unmarked].contains(&id))
    );
}

fn drift(behavior: Behavior) -> (Harness, Arc<Log>) {
    let fs = Arc::new(MemFs::new());
    for p in ["a", "b", "c", "d", "e"] {
        fs.file(&format!("/r/{p}"), 5, 4096);
    }
    let (mut t, log) = setup(fs, behavior, |pass, n| match (pass, n.name_bytes()) {
        (0, b"b") | (1, b"a") => Err(engine::Error::Changed),
        _ => Ok(()),
    });
    for p in ["a", "b", "c", "d", "e"] {
        mark(&mut t, &format!("/r/{p}"));
    }
    (t, log)
}

#[test]
fn successive_exclusions_require_new_input_and_report_separately() {
    for exit in ['4', 'r', 's'] {
        let (mut t, log) = drift(Behavior::Fail(1));
        let original = t.app().selection.set.clone();
        prepare(&mut t, "W", Page::Blocked);
        t.send(Msg::Paste("s\t\r".into()));
        let mut repeat = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE);
        repeat.kind = KeyEventKind::Repeat;
        t.send(Msg::Key(repeat));
        assert_eq!(t.app().sweep.page, Page::Blocked);
        t.chars("ss");
        assert!(t.pump_until(WAIT, |a| a.sweep.page == Page::Blocked));
        t.chars("s");
        assert_eq!(t.app().sweep.page, Page::Blocked);
        assert!(!t.app().accept_sweep_input(
            t.app().clock - Duration::from_secs(1),
            &Msg::Key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE))
        ));
        let screen = t.render();
        assert!(
            screen.contains("/r/a")
                && screen.contains("/r/b")
                && screen.contains("1 blocked · 3 remaining"),
            "{screen}"
        );
        assert_eq!(log.passes.load(Ordering::SeqCst), 2);
        assert!(log.attempts.lock().unwrap().is_empty());
        if exit != 's' {
            t.key(KeyCode::Char(exit));
            assert_eq!(t.app().selection.set, original);
            if exit == '4' {
                assert_eq!(t.app().highlighted(), Some(node(&t, "/r/a")));
            } else {
                assert!(matches!(t.app().mode, Mode::Confirm(_)));
            }
            continue;
        }
        let preview = prepare(&mut t, "s", Page::Confirm);
        assert!(
            preview.contains("Skipped groups · 2") && preview.find("/r/a") < preview.find("/r/b")
        );
        let order = ["/r/c", "/r/d"].map(|p| node(&t, p));
        accept(&mut t);
        finished(&mut t);
        assert_eq!(*log.attempts.lock().unwrap(), order);
        assert!(t.app().selection.set.is_empty());
        for _ in 0..2 {
            let screen = t.render();
            for text in [
                "1 confirmed removed",
                "1 failed calls",
                "1 unattempted",
                "Skipped groups · 2",
                "unattempted  /r/e",
                "Skipped entry · /r/a",
                "Skipped entry · /r/b",
            ] {
                assert!(screen.contains(text), "{text}\n{screen}");
            }
            t.key(KeyCode::Esc);
            t.chars("V");
        }
    }
}

#[test]
fn scanner_panic_cannot_offer_a_subset() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/a/unread/child", 5, 5)
        .panic_on_open("/r/a/unread")
        .file("/r/z", 1, 1);
    let (mut t, log) = setup(fs, Behavior::Remove, |_, _| Ok(()));
    mark(&mut t, "/r/a");
    mark(&mut t, "/r/z");
    let marks = t.app().selection.set.clone();
    let screen = prepare(&mut t, "W", Page::Blocked);
    assert!(
        screen.contains("Entire request blocked") && !screen.contains("s Review"),
        "{screen}"
    );
    t.chars("s");
    assert_eq!(t.app().sweep.page, Page::Blocked);
    assert_eq!(t.app().selection.set, marks);
    assert!(log.attempts.lock().unwrap().is_empty());
}

#[test]
fn global_failures_and_all_blocked_cannot_reduce() {
    for mode in 0..5 {
        let (mut t, log) = drift(Behavior::Remove);
        match mode {
            0 => {
                t.rt.fixture_sweep(Arc::new(|| Err(engine::Error::Protected)))
            }
            1 => t.rt.fixture_sweep(Arc::new(|| panic!("lost preparation"))),
            2 => {
                t.rt.fixture_sweep(Arc::new(|| Err(engine::Error::Io(libc::EACCES))))
            }
            3 => t.rt.fixture_sweep(Arc::new(|| {
                Ok(Box::new(Fake {
                    fs: Arc::new(MemFs::new()),
                    calls: Arc::default(),
                    behavior: Behavior::Reject,
                    gate: None,
                }))
            })),
            _ => {
                t.chars("W");
                t.rt.app.selection.set.clear();
            }
        }
        let screen = prepare(&mut t, if mode == 4 { "" } else { "W" }, Page::Blocked);
        assert!(
            screen.contains("Nothing deleted")
                && !screen.contains("s Review")
                && !screen.contains("[ Cancel ]"),
            "{screen}"
        );
        if mode == 3 {
            assert!(screen.contains("5 blocked · 0 remaining"));
        }
        t.chars("s");
        assert_eq!(t.app().sweep.page, Page::Blocked);
        assert!(log.attempts.lock().unwrap().is_empty());
    }
}

#[test]
fn reduced_review_rejects_stale_membership_and_replies() {
    for mode in 0..4 {
        let (mut t, log) = drift(Behavior::Remove);
        let original = t.app().selection.set.clone();
        prepare(&mut t, "W", Page::Blocked);
        let old = t.app().sweep.binding.clone().unwrap();
        t.chars("s");
        t.rt.sweep_reply(Ok(worker::Reply::Blocked(old, "late".into(), None)));
        assert_eq!(t.app().sweep.page, Page::Preparing);
        if mode == 0 {
            t.key(KeyCode::Esc);
            assert!(t.pump_until(WAIT, |a| a.sweep.page == Page::Closed));
            assert_eq!(t.app().selection.set, original);
        } else {
            prepare(&mut t, "", Page::Blocked);
            prepare(&mut t, "s", Page::Confirm);
            match mode {
                1 => t.rt.app.selection.set.clear(),
                2 => t.rt.app.sweep.revision += 1,
                _ => {
                    t.rt.app.data.as_mut().unwrap().result =
                        Arc::new(ScanBuilder::new().finish(vec![], ScanInfo::default()))
                }
            }
            accept(&mut t);
            assert_eq!(t.app().sweep.page, Page::Blocked);
            t.key(KeyCode::Esc);
            assert_ne!(t.app().selection.set, original);
        }
        assert!(log.attempts.lock().unwrap().is_empty());
    }
}

#[test]
fn wrapped_exclusions_and_focus_survive_all_layouts() {
    use crate::tui::Theme;
    for theme in [Theme::Midnight, Theme::Paper, Theme::Terminal, Theme::Mono] {
        let fs = Arc::new(MemFs::new());
        let path = format!("/r/folder/{}\tend", "日本語".repeat(18));
        fs.file(&path, 42, 4096)
            .file("/r/Cargo.toml", 1, 4096)
            .file("/r/target/debug/output", 15, 4096);
        let (mut t, log) = setup(fs, Behavior::Remove, |_, n| {
            if n.name_bytes().ends_with(b"end") {
                Err(engine::Error::Io(libc::EACCES))
            } else {
                Ok(())
            }
        });
        t.rt.app.theme = theme;
        mark(&mut t, "/r/folder");
        mark(&mut t, "/r/target");
        for (w, h) in [(40, 10), (80, 24), (140, 32)] {
            t.resize(w, h);
            let blocked = prepare(&mut t, "W", Page::Blocked);
            themes::inspect(theme, t.render_buffer());
            assert!(blocked.contains("Nothing deleted"), "{blocked}");
            // Narrow keys keep Review remaining and the way out; 4 and r
            // give way first and stay listed in Help.
            let keys = blocked.lines().last().unwrap();
            let expected: &[&str] = if w >= 80 {
                &[
                    "s Review remaining",
                    "4 Selection",
                    "r rescan",
                    "Enter/Esc return",
                ]
            } else {
                &["s review", "Enter/Esc back"]
            };
            for text in expected {
                assert!(keys.contains(text), "{text} {blocked}");
            }
            assert!(!blocked.contains("[ Delete ]") && !blocked.contains("[ Cancel ]"));
            t.key(KeyCode::End);
            let end = t.render();
            assert!(end.contains("end") && end.contains("Permission"), "{end}");
            let preview = prepare(&mut t, "s", Page::Confirm);
            themes::inspect(theme, t.render_buffer());
            for text in [
                "PERMANENT DELETION · NO UNDO",
                "Skipped groups · 1",
                "/r/folder",
                "[ Cancel ]    Delete",
            ] {
                assert!(preview.contains(text), "{text} {preview}");
            }
            let mut rows = String::new();
            for _ in 0..80 {
                let frame = t.render();
                assert!(frame.contains("1 skipped"), "{frame}");
                rows.push_str(
                    &frame
                        .lines()
                        .skip(2)
                        .take(usize::from(h) - 5)
                        .map(|s| s.trim())
                        .collect::<String>(),
                );
                let old = t.app().sweep.report_top;
                t.key(KeyCode::Down);
                if old == t.app().sweep.report_top {
                    break;
                }
            }
            for text in [
                "logical",
                "allocated",
                "/r/target",
                "Classification",
                "\\tend",
            ] {
                assert!(rows.contains(text), "{text} {rows}");
            }
            t.key(KeyCode::Right);
            assert!(t.render().contains("Cancel    [ Delete ]"));
            themes::inspect(theme, t.render_buffer());
            t.resize(w + 1, h);
            assert!(t.render().contains("[ Cancel ]    Delete"));
            t.key(KeyCode::Enter);
            assert_eq!(t.app().selection.set.len(), 2);
            assert!(log.attempts.lock().unwrap().is_empty());
        }
    }
}

#[test]
fn post_confirmation_drift_never_reduces_again() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/a", 5, 5).file("/r/b", 5, 5).file("/r/c", 5, 5);
    let (mut t, log) = setup(fs, Behavior::Remove, |pass, n| {
        match (pass, n.name_bytes()) {
            (0, b"a") | (2, b"b") => Err(engine::Error::Changed),
            _ => Ok(()),
        }
    });
    for p in ["/r/a", "/r/b", "/r/c"] {
        mark(&mut t, p);
    }
    prepare(&mut t, "W", Page::Blocked);
    prepare(&mut t, "s", Page::Confirm);
    accept(&mut t);
    finished(&mut t);
    let screen = t.render();
    assert!(
        screen.contains("Rejected before mutation")
            && screen.contains("2 unattempted")
            && screen.contains("Skipped groups · 1"),
        "{screen}"
    );
    assert!(log.attempts.lock().unwrap().is_empty());
    assert_eq!(log.passes.load(Ordering::SeqCst), 3);
}
