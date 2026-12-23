use super::*;
use std::sync::Mutex;

mod recovery;

#[derive(Default)]
struct Log {
    factories: AtomicUsize,
    // Each checked root with the number of attempts made before it.
    roots: Mutex<Vec<(NodeId, usize)>>,
    checked: Mutex<Vec<NodeId>>,
    attempts: Mutex<Vec<NodeId>>,
}
struct Script {
    log: Arc<Log>,
    fake: Fake,
    // Enforced as the native adapters do, by path and by identity.
    home: Option<&'static str>,
}
impl engine::Backend for Script {
    fn begin(&mut self, req: &engine::Request, cancel: &CancelToken) -> Result<(), engine::Error> {
        if let Some(home) = self.home {
            let id = locate::find(req.scan(), home.as_bytes()).unwrap();
            let id = req.scan().node(id).object_id().unwrap();
            req.protect_home(std::path::Path::new(home), id, cancel)?;
        }

        self.fake.begin(req, cancel)
    }

    fn check_root(
        &mut self,
        _: &ScanResult,
        root: crate::storage::Node<'_>,
        _: &CancelToken,
    ) -> Result<(), engine::InspectionFailure> {
        let attempts = self.log.attempts.lock().unwrap().len();
        self.log.roots.lock().unwrap().push((root.id(), attempts));
        Ok(())
    }

    fn inspect_directory(
        &mut self,
        scan: &ScanResult,
        n: crate::storage::Node<'_>,
        purpose: engine::BindingCheck,
        cancel: &CancelToken,
    ) -> Result<(), engine::InspectionFailure> {
        self.log.checked.lock().unwrap().push(n.id());
        self.fake.inspect_directory(scan, n, purpose, cancel)
    }
    fn apply(
        &mut self,
        step: engine::Step<'_>,
        cancel: &CancelToken,
    ) -> Result<engine::Attempt, engine::InspectionFailure> {
        let id = step.entry().1.id();
        self.log.checked.lock().unwrap().push(id);
        let attempt = self.fake.apply(step, cancel)?;
        self.log.attempts.lock().unwrap().push(id);
        Ok(attempt)
    }
}
fn setup(fs: Arc<MemFs>, behavior: Behavior) -> (Harness, Arc<Log>) {
    setup_home(fs, behavior, None)
}

fn setup_home(
    fs: Arc<MemFs>,
    behavior: Behavior,
    home: Option<&'static str>,
) -> (Harness, Arc<Log>) {
    let mut t = Harness::new(Engine::new(fs.clone(), 2), config(), env(), 80, 24);
    assert!(t.settle());
    let log = Arc::new(Log::default());
    let shared = log.clone();
    t.rt.fixture_sweep(engine::Native::fixture(
        engine::Protection::Darwin,
        move || {
            shared.factories.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(Script {
                log: shared.clone(),
                fake: Fake {
                    fs: fs.clone(),
                    calls: Arc::default(),
                    behavior,
                    gate: None,
                },
                home,
            }))
        },
    ));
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
fn read_only_folders_keep_ancestors_and_review_only_siblings() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/build/cache/locked/nested/file", 256, 512)
        .set_mode("/r/build/cache/locked", 0o555)
        .set_mode("/r/build/cache/locked/nested", 0o555)
        .file("/r/build/cache/preserved/item", 512, 1024)
        .set_mode("/r/build/cache/preserved", 0o555)
        .file("/r/build/cache/other", 16, 32)
        .set_mode("/r/build/cache/other", 0o444)
        .file("/r/build/fresh/log", 2, 4);
    let (mut t, log) = setup(fs.clone(), Behavior::Remove);
    let reads = fs.stats.reads.load(Ordering::SeqCst);
    let root = mark(&mut t, "/r/build");
    let hidden = mark(&mut t, "/r/build/cache/locked/nested/file");
    let other = node(&t, "/r/build/cache/other");
    let fresh = node(&t, "/r/build/fresh");
    let file = node(&t, "/r/build/fresh/log");

    for cancel in [true, false] {
        let blocked = prepare(&mut t, "W", Page::Blocked);
        assert!(
            blocked.contains("2 × Read-only folder") && blocked.contains("/r/build/cache/locked"),
            "{blocked}"
        );
        assert!(blocked.contains("s Review remaining") && !blocked.contains("Delete"));
        let reduced = prepare(&mut t, "s", Page::Confirm);
        assert!(
            reduced.contains("Kept parent") && reduced.contains("[ Cancel ]    Delete"),
            "{reduced}"
        );
        assert_eq!(t.app().selection.set, [other, fresh].into());
        let preview = t.app().sweep.preview.as_ref().unwrap();
        assert_eq!((preview.total, preview.stats.logical), (3, 18));
        assert_eq!(fs.stats.reads.load(Ordering::SeqCst), reads);
        assert_eq!(log.factories.load(Ordering::SeqCst), 0);

        if cancel {
            t.key(KeyCode::Enter);
            assert_eq!(t.app().selection.set, [root, hidden].into());
        }
    }

    accept(&mut t);
    finished(&mut t);
    assert_eq!(*log.attempts.lock().unwrap(), [other, file, fresh]);
    // The kept parent is still judged, before any effect on its contents.
    assert_eq!(
        *log.roots.lock().unwrap(),
        [(root, 0), (other, 0), (fresh, 0)]
    );

    for _ in 0..2 {
        let report = t.render();
        assert!(
            report.contains("3 confirmed removed") && report.contains("Read-only folder"),
            "{report}"
        );
        assert!(!report.contains("removed  /r/build/cache/locked"));
        t.key(KeyCode::Esc);
        t.chars("V");
    }
}

#[test]
fn split_marks_cannot_bypass_home_protection() {
    // The home is the mark itself, the folder that stays in place, or
    // inside that folder.
    for home in ["/r/home", "/r/home/locked", "/r/home/locked/user"] {
        let fs = Arc::new(MemFs::new());
        fs.file("/r/home/locked/user/item", 1, 1)
            .set_mode("/r/home/locked", 0o555)
            .file("/r/home/documents/thesis", 1, 1)
            .file("/r/home/notes", 1, 1);
        let (mut t, log) = setup_home(fs, Behavior::Remove, Some(home));
        mark(&mut t, "/r/home");
        prepare(&mut t, "W", Page::Blocked);
        let reduced = prepare(&mut t, "s", Page::Confirm);
        assert!(reduced.contains("3 entries · 2 roots"), "{reduced}");
        accept(&mut t);
        finished(&mut t);
        let report = t.render();
        assert!(
            report.contains("Rejected before mutation")
                && report.contains("Protected location, home directory")
                && report.contains("3 unattempted"),
            "{home}\n{report}"
        );
        assert_eq!(log.factories.load(Ordering::SeqCst), 1);
        assert!(log.attempts.lock().unwrap().is_empty());

        for kept in ["/r/home/documents/thesis", "/r/home/notes"] {
            node(&t, kept);
        }
    }
}

#[test]
fn direct_root_uses_its_recorded_parent_mode() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/item", 1, 1).set_mode("/r", 0o555);
    let mut cfg = config();
    cfg.request.scope = Scope::Paths(vec!["/r/item".into()]);
    let mut t = Harness::new(Engine::new(fs.clone(), 2), cfg, env(), 100, 24);
    assert!(t.settle());
    t.rt.fixture_sweep(engine::Native::fixture(engine::Protection::Darwin, || {
        panic!("review must not construct a backend")
    }));
    t.chars("1 ");
    assert_eq!(t.app().selection.set, [node(&t, "/r/item")].into());
    fs.set_mode("/r", 0o755);
    let blocked = prepare(&mut t, "W", Page::Blocked);
    assert!(
        blocked.contains("Read-only parent folder · /r") && !blocked.contains("Review remaining"),
        "{blocked}"
    );
}

#[test]
fn read_only_parents_block_direct_marks_and_cannot_hide_other_blockers() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/tree/locked/item", 1, 1)
        .set_mode("/r/tree/locked", 0o555)
        .file("/r/tree/writable", 1, 1)
        .other("/r/tree/unsupported");
    let (mut t, log) = setup(fs, Behavior::Remove);
    mark(&mut t, "/r/tree/locked/item");
    let blocked = prepare(&mut t, "W", Page::Blocked);
    assert!(
        blocked.contains("Read-only folder") && !blocked.contains("Review remaining"),
        "{blocked}"
    );
    t.key(KeyCode::Esc);
    mark(&mut t, "/r/tree");
    let blocked = prepare(&mut t, "W", Page::Blocked);
    assert!(
        blocked.contains("/r/tree/unsupported") && !blocked.contains("Review remaining"),
        "{blocked}"
    );
    assert_eq!(log.factories.load(Ordering::SeqCst), 0);
}

#[test]
fn mixed_split_and_whole_blockers_explain_both() {
    let whole = "Other blocked items are skipped whole";
    let fs = Arc::new(MemFs::new());
    fs.file("/r/split/locked/item", 1, 1)
        .set_mode("/r/split/locked", 0o555)
        .file("/r/split/log", 1, 1)
        .file("/r/whole/file", 1, 1)
        .other("/r/whole/socket")
        .file("/r/plain", 1, 1);
    let (mut t, _) = setup(fs, Behavior::Remove);
    mark(&mut t, "/r/split");
    let split = prepare(&mut t, "W", Page::Blocked);
    assert!(
        split.contains("Review includes siblings") && !split.contains(whole),
        "{split}"
    );
    t.key(KeyCode::Esc);
    mark(&mut t, "/r/whole");
    mark(&mut t, "/r/plain");
    let mixed = prepare(&mut t, "W", Page::Blocked);
    assert!(
        mixed.contains("Review includes siblings") && mixed.contains(whole),
        "{mixed}"
    );
    let reduced = prepare(&mut t, "s", Page::Confirm);
    assert!(
        reduced.contains("Kept parent · /r/split")
            && reduced.contains("Skipped folder · /r/whole")
            && reduced.contains("2 entries · 2 roots"),
        "{reduced}"
    );
    let kept = ["/r/split/log", "/r/plain"].map(|p| node(&t, p));
    assert_eq!(t.app().selection.set, kept.into());
}

#[test]
fn both_reviews_use_only_the_snapshot() {
    let fs = Arc::new(MemFs::new());
    for i in 0..4 {
        let path = format!("/r/app/git-shadow/index-{i}");
        fs.file(&path, 15, 4096).set_btime(&path, 0);
    }
    for i in 0..16 {
        fs.file(&format!("/r/app/item-{i:02}/.data"), 10, 4096);
    }
    let (mut t, log) = setup(fs.clone(), Behavior::Remove);
    let initial = fs.stats.reads.load(Ordering::SeqCst);
    let assert_no_reads = || {
        assert_eq!(fs.stats.reads.load(Ordering::SeqCst), initial);
        assert_eq!(log.factories.load(Ordering::SeqCst), 0);
        assert!(log.checked.lock().unwrap().is_empty());
        assert!(log.attempts.lock().unwrap().is_empty());
    };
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
        assert_no_reads();
        assert!(
            blocked.contains("4 × Creation time missing")
                && blocked.contains("example ")
                && blocked.contains("Details ·")
                && blocked.contains("index-3"),
            "{blocked}"
        );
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
        assert_no_reads();
        assert!(reduced.contains("4 × Creation time missing") && reduced.contains("Snapshot ·"));
        if cancel {
            capture("remaining", &reduced);
        }
        t.key(KeyCode::End);
        let tail = t.render();
        assert!(tail.contains("Pause builds and file syncing first."));
        assert!(tail.contains("index-3") && tail.contains("A stop won't undo earlier deletions."));
        // The exclusions are still known if the executor loses its receipt.
        let lost = Record::lost().with_skipped(t.app().sweep.skipped.clone());
        let entries: Vec<_> = (0..lost.len()).map(|i| lost.entry(i).unwrap()).collect();
        assert!(entries.last().unwrap().contains("index-3"));
        assert!(!entries.iter().any(|s| s.contains("Operation order")));
        assert_no_reads();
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
    assert_eq!(log.factories.load(Ordering::SeqCst), 1);
    assert_eq!(log.checked.lock().unwrap().len(), 16 + 32);
    for replay in [false, true] {
        t.key(KeyCode::Home);
        let summary = t.render();
        assert!(
            summary.contains("Skipped groups · 1")
                && summary.contains("4 × Creation time missing")
                && summary.find("Skipped groups") < summary.find("Operation order")
                && !summary.contains("index-3"),
            "{summary}"
        );
        t.key(KeyCode::End);
        let screen = t.render();
        assert!(screen.contains("Details ·"), "{screen}");
        if !replay {
            capture("details", &screen);
        }
        for i in 0..4 {
            let path = format!("/r/app/git-shadow/index-{i}");
            assert!(screen.contains(&path), "{screen}");
            node(&t, &path);
        }
        t.key(KeyCode::Esc);
        t.chars("V");
    }
}

#[test]
fn epoch_directory_reviews_use_only_the_bound_scan() {
    for missing in [false, true] {
        let fs = Arc::new(MemFs::new());
        fs.file("/r/group/epoch/f", 5, 5)
            .reported_epoch("/r/group/epoch")
            .file("/r/outer/inner/leaf", 6, 6)
            .reported_epoch("/r/outer")
            .reported_epoch("/r/outer/inner");
        if missing {
            fs.set_btime("/r/group/epoch", 0);
        }
        let (mut t, log) = setup(fs.clone(), Behavior::Remove);
        let reads = fs.stats.reads.load(Ordering::SeqCst);
        let group = mark(&mut t, "/r/group");
        let leaf = mark(&mut t, "/r/outer/inner/leaf");
        // Changing the provider cannot repair or invalidate this snapshot.
        if missing {
            fs.reported_epoch("/r/group/epoch");
            let blocked = prepare(&mut t, "W", Page::Blocked);
            assert!(blocked.contains("1 blocked · 1 remaining"), "{blocked}");
            assert!(blocked.contains("Creation time missing or epoch unverified"));
            prepare(&mut t, "s", Page::Confirm);
            assert_eq!(t.app().selection.set, [leaf].into());
        } else {
            fs.set_btime("/r/outer/inner", 0);
            prepare(&mut t, "W", Page::Confirm);
            assert_eq!(t.app().sweep.preview.as_ref().unwrap().total, 4);
        }
        t.key(KeyCode::Enter);
        assert_eq!(t.app().selection.set, [group, leaf].into());
        assert_eq!(fs.stats.reads.load(Ordering::SeqCst), reads);
        assert_eq!(log.factories.load(Ordering::SeqCst), 0);
        assert!(log.checked.lock().unwrap().is_empty());
        assert!(log.attempts.lock().unwrap().is_empty());
    }
}

#[test]
fn live_epoch_parent_failures_preserve_the_prefix_and_explain_the_stop() {
    use engine::Error::{Boundary, Changed, UnverifiedEpoch};
    for (error, reason) in [
        (
            UnverifiedEpoch,
            "Could not verify the reported epoch creation time again",
        ),
        (Changed, "The entry, parent or spelling changed"),
        (
            Boundary,
            "Requires writable local APFS without mount boundaries",
        ),
    ] {
        let fs = Arc::new(MemFs::new());
        fs.file("/r/a", 5, 5)
            .file("/r/b/f", 5, 5)
            .reported_epoch("/r/b")
            .file("/r/z", 5, 5);
        let (mut t, log) = setup(fs, Behavior::RejectEnclosing(1, error));
        t.resize(150, 32);
        let first = mark(&mut t, "/r/a");
        let next = mark(&mut t, "/r/b/f");
        mark(&mut t, "/r/z");
        prepare(&mut t, "W", Page::Confirm);
        accept(&mut t);
        finished(&mut t);
        let screen = t.render();
        for text in [
            "Partially completed · stopped",
            "1 confirmed removed · 0 failed calls · 0 uncertain · 2 unattempted",
            reason,
            "Directory check · /r/b",
            "/r/b/f",
        ] {
            assert!(screen.contains(text), "{text}: {screen}");
        }
        assert_eq!(*log.checked.lock().unwrap(), [first, next]);
        assert_eq!(*log.attempts.lock().unwrap(), [first]);
    }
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
    fs.fail_lstat("/r/a/.nested", libc::EIO)
        .set_btime("/r/a/deep", 0)
        .set_btime("/r/z", 0);
    let (mut t, log) = setup(fs, Behavior::Remove);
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
            && blocked.contains("input/output error")
            && blocked.contains("Contents not fully checked"),
        "{blocked}"
    );
    // A zero creation time reads the same for a directory and a file.
    assert!(!blocked.contains("Could not verify identity"), "{blocked}");
    assert_eq!(
        blocked
            .matches("Creation time missing or epoch unverified")
            .count(),
        2,
        "{blocked}"
    );
    let positions =
        ["/r/a/.nested", "/r/a/bad", "/r/a/deep", "/r/z"].map(|p| blocked.find(p).unwrap());
    assert!(positions.windows(2).all(|p| p[0] < p[1]));
    assert!(!blocked.contains("deep/child"));
    assert!(log.checked.lock().unwrap().is_empty());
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
            .any(|id| [a, child, nested, unmarked].contains(id))
    );
}

fn two_blocked(behavior: Behavior) -> (Harness, Arc<Log>) {
    let fs = Arc::new(MemFs::new());
    for p in ["a", "b", "c", "d", "e"] {
        fs.file(&format!("/r/{p}"), 5, 4096);
    }
    fs.set_btime("/r/a", 0).set_btime("/r/b", 0);
    let (mut t, log) = setup(fs, behavior);
    for p in ["a", "b", "c", "d", "e"] {
        mark(&mut t, &format!("/r/{p}"));
    }
    (t, log)
}

#[test]
fn exclusions_require_fresh_input_and_report_separately() {
    for exit in ['4', 'r', 's'] {
        let (mut t, log) = two_blocked(Behavior::Fail(1));
        let original = t.app().selection.set.clone();
        prepare(&mut t, "W", Page::Blocked);
        t.send(Msg::Paste("s\t\r".into()));
        let mut repeat = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE);
        repeat.kind = KeyEventKind::Repeat;
        t.send(Msg::Key(repeat));
        assert_eq!(t.app().sweep.page, Page::Blocked);
        assert!(!t.app().accept_sweep_input(
            t.app().clock - Duration::from_secs(1),
            &Msg::Key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE))
        ));
        let screen = t.render();
        assert!(
            screen.contains("/r/a")
                && screen.contains("/r/b")
                && screen.contains("2 blocked · 3 remaining"),
            "{screen}"
        );
        assert_eq!(log.factories.load(Ordering::SeqCst), 0);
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
        assert_eq!(
            t.app().selection.set,
            ["/r/d", "/r/e"].map(|p| node(&t, p)).into()
        );
        for _ in 0..2 {
            let screen = t.render();
            for text in [
                "1 confirmed removed",
                "1 failed call",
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
    let (mut t, log) = setup(fs, Behavior::Remove);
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
    for mode in 0..3 {
        let (mut t, log) = two_blocked(Behavior::Remove);
        match mode {
            0 => {
                t.rt.fixture_sweep(engine::Native::fixture(engine::Protection::Darwin, || {
                    Err(engine::Error::Protected)
                }))
            }
            1 => {
                t.rt.fixture_sweep(engine::Native::fixture(engine::Protection::Darwin, || {
                    panic!("failed account lookup")
                }))
            }
            _ => {
                t.rt.fixture_sweep(engine::Native::fixture(engine::Protection::Darwin, || {
                    Err(engine::Error::Io(libc::EACCES))
                }))
            }
        }
        prepare(&mut t, "W", Page::Blocked);
        prepare(&mut t, "s", Page::Confirm);
        accept(&mut t);
        finished(&mut t);
        let screen = t.render();
        assert!(
            screen.contains("0 confirmed removed")
                && screen.contains("3 unattempted")
                && screen.contains("Skipped groups · 2 · outside this request")
                && t.app()
                    .sweep
                    .record
                    .as_ref()
                    .unwrap()
                    .counts
                    .contains("2 excluded at review")
                && !screen.contains("s Review"),
            "{screen}"
        );
        assert!(log.attempts.lock().unwrap().is_empty());
    }
    let fs = Arc::new(MemFs::new());
    fs.mkdir_all("/r").other("/r/a").other("/r/b");
    let (mut t, log) = setup(fs, Behavior::Remove);
    mark(&mut t, "/r/a");
    mark(&mut t, "/r/b");
    let screen = prepare(&mut t, "W", Page::Blocked);
    assert!(screen.contains("2 blocked · 0 remaining") && !screen.contains("s Review"));
    t.chars("s");
    assert_eq!(t.app().sweep.page, Page::Blocked);
    assert_eq!(log.factories.load(Ordering::SeqCst), 0);
    t.key(KeyCode::Esc);
    t.chars("W");
    t.rt.app.selection.set.clear();
    let screen = prepare(&mut t, "", Page::Blocked);
    assert!(screen.contains("Entire request blocked") && !screen.contains("s Review"));
}

#[test]
fn reduced_review_rejects_stale_membership_and_replies() {
    for mode in 0..4 {
        let (mut t, log) = two_blocked(Behavior::Remove);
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
            prepare(&mut t, "", Page::Confirm);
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
        fs.fail_lstat(&path, libc::EACCES);
        let (mut t, log) = setup(fs, Behavior::Remove);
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
            assert!(end.contains("end") && end.contains("permission"), "{end}");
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
    fs.set_btime("/r/a", 0);
    let (mut t, log) = setup(fs, Behavior::Reject);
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
    assert_eq!(log.factories.load(Ordering::SeqCst), 1);
}

#[test]
fn unverified_immediate_parent_names_the_directory_without_offering_a_split() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/weak/f", 5, 4096).file("/r/ok", 5, 4096);
    fs.set_btime("/r/weak", 0);
    let (mut t, log) = setup(fs.clone(), Behavior::Remove);
    let reads = fs.stats.reads.load(Ordering::SeqCst);
    let f = mark(&mut t, "/r/weak/f");
    let ok = mark(&mut t, "/r/ok");
    t.resize(120, 30);
    let blocked = prepare(&mut t, "W", Page::Blocked);
    assert!(blocked.contains("2 selected · Entire request blocked"));
    assert!(
        blocked
            .contains("Enclosing directory · /r/weak · Creation time missing or epoch unverified"),
        "{blocked}"
    );
    assert!(!blocked.contains("s Review remaining"));
    t.chars("s");
    assert_eq!(t.app().sweep.page, Page::Blocked);
    assert_eq!(t.app().selection.set, [f, ok].into());
    assert_eq!(fs.stats.reads.load(Ordering::SeqCst), reads);
    assert_eq!(log.factories.load(Ordering::SeqCst), 0);
    assert!(log.attempts.lock().unwrap().is_empty());
}

#[test]
fn unverifiable_ancestor_blocks_only_its_group() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/weak/mid/f", 5, 4096).file("/r/ok", 5, 4096);
    fs.set_btime("/r/weak", 0);
    let (mut t, log) = setup(fs, Behavior::Remove);
    mark(&mut t, "/r/weak/mid/f");
    let ok = mark(&mut t, "/r/ok");
    t.resize(120, 30);
    let blocked = prepare(&mut t, "W", Page::Blocked);
    assert!(
        blocked.contains("1 blocked · 1 remaining")
            && blocked
                .contains("Blocked entry · /r/weak · Enclosing directory · Creation time missing or epoch unverified")
            && blocked.contains("s Review remaining"),
        "{blocked}"
    );
    prepare(&mut t, "s", Page::Confirm);
    assert_eq!(t.app().selection.set, [ok].into());
    assert_eq!(log.factories.load(Ordering::SeqCst), 0);
    assert!(log.checked.lock().unwrap().is_empty());
}
