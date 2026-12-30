//! Exercise the ordinary mark, refusal, new review and receipt path.
use super::*;
use crate::platform::Platform;
use crate::tui::driver::DriverEvent;

const KEPT: [&str; 4] = [
    "/r/Toolbox",
    "/r/Toolbox/run",
    "/r/Toolbox/run/s-1234abcd",
    "/r/sentinel",
];
const ORDER: [&str; 3] = [
    "/r/Toolbox/downloads/archive",
    "/r/Toolbox/downloads",
    "/r/Toolbox/run/trace.log",
];

fn toolbox() -> Arc<MemFs> {
    let fs = Arc::new(MemFs::new());
    fs.file(ORDER[0], 7, 512)
        .file(ORDER[2], 11, 1024)
        .socket(KEPT[2])
        .file(KEPT[3], 32, 2048);
    fs
}

#[test]
fn fresh_confirmation_removes_only_the_displayed_siblings() {
    for (platform, workers) in [(Platform::Darwin, 1), (Platform::Linux, 4)] {
        let fs = toolbox();
        let survivors = KEPT.map(|p| fs.id(p));
        let mut t = Harness::new(
            Engine::new(fs.clone(), workers),
            Config {
                platform,
                ..config()
            },
            DriverEnv { platform, ..env() },
            100,
            24,
        );
        assert!(t.settle());
        let log = install(&mut t, fs.clone(), Behavior::Remove, None, |_| {});
        let generation = t.app().generation;
        let root = mark(&mut t, KEPT[0]);
        let order = ORDER.map(|p| node(&t, p));
        let reads = fs.stats.reads.load(Ordering::SeqCst);

        for cancel in [true, false] {
            let blocked = prepare(&mut t, "W", Page::Blocked);
            assert!(blocked.contains("1 selected · 2 to review"), "{blocked}");
            assert!(blocked.contains("s Review remaining") && !blocked.contains("Delete"));
            assert!(blocked.contains(SOCKET_NOTICE));
            assert_eq!(t.app().selection.set, [root].into());

            if cancel {
                capture("socket-blocked", &blocked);
                t.resize(40, 10);
                let narrow = t.render();
                assert!(narrow.contains("Unix sockets") && narrow.contains("communicate"));
                capture("socket-blocked-40x10", &narrow);
                t.resize(100, 24);
                t.render();
            }

            let review = prepare(&mut t, "s", Page::Confirm);

            for name in &KEPT[..3] {
                assert!(blocked.contains(name) && review.contains(name));
            }

            assert!(
                review.contains("[ Cancel ]    Delete") && review.contains("3 entries · 2 roots")
            );
            assert_eq!(t.app().selection.set, [order[1], order[2]].into());
            let p = t.app().sweep.preview.as_ref().unwrap();
            assert_eq!((p.total, p.stats.logical, p.stats.allocated), (3, 18, 1536));
            assert_eq!(p.contents.as_ref().unwrap().order, order);
            assert_eq!(fs.stats.reads.load(Ordering::SeqCst), reads);
            assert_eq!(log.factories.load(Ordering::SeqCst), 0);
            assert!(log.attempts.lock().unwrap().is_empty());

            if cancel {
                capture("socket-review", &review);
                t.resize(40, 10);
                capture("socket-40x10", &t.render());
                t.key(KeyCode::End);
                assert!(t.render().contains(ORDER[2]));
                t.key(KeyCode::Enter);
                assert_eq!(t.app().selection.set, [root].into());
                assert!(t.app().selection.split_roots.is_empty());
                assert_eq!(t.app().generation, generation);
                t.resize(100, 24);
            }
        }

        accept(&mut t);
        finished(&mut t);
        assert_eq!(t.app().generation, generation + 1);
        assert!(t.app().selection.set.is_empty());
        let result = t.app().result().unwrap();
        assert_eq!(
            (result.totals().logical, result.totals().allocated),
            (32, 2048)
        );
        assert_eq!(result.totals().others, 1);
        assert_eq!(KEPT.map(|p| result.node(node(&t, p)).file_id()), survivors);
        assert_eq!(
            *log.roots.lock().unwrap(),
            [(root, 0), (order[1], 0), (order[2], 0)]
        );
        let receipt = t.render();
        assert!(
            receipt.contains("3 confirmed removed") && receipt.contains("Unix socket"),
            "{receipt}"
        );
        t.key(KeyCode::Esc);
        t.chars("V");
        assert_eq!(
            receipt.split("\n\n").next(),
            t.render().split("\n\n").next()
        );
        assert_eq!(t.app().sweep_receipt().request.order(), order);
        assert_eq!(*log.attempts.lock().unwrap(), order);
        assert_eq!(log.factories.load(Ordering::SeqCst), 1);
        assert_eq!(fs.stats.socket_opens.load(Ordering::SeqCst), 0);
    }
}

#[test]
fn a_newer_edit_wins_over_a_cancelled_socket_review() {
    let (mut t, log) = setup(toolbox(), Behavior::Remove);
    t.rt.app.data.as_mut().unwrap().analysis =
        crate::tui::app::AnalysisState::Failed("fixture".into());
    mark(&mut t, KEPT[0]);
    prepare(&mut t, "W", Page::Blocked);
    prepare(&mut t, "s", Page::Confirm);
    t.resize(40, 10);
    assert!(t.render().contains("classification unavailable"));
    assert!(
        t.app()
            .sweep
            .lines
            .iter()
            .any(|s| s == "3 entries · 2 roots")
    );

    let newer = node(&t, KEPT[3]);
    t.rt.app.selection.set = [newer].into();
    t.rt.app.selection_changed();
    t.key(KeyCode::Esc);
    assert_eq!(t.app().selection.set, [newer].into());
    assert!(t.app().selection.split_roots.is_empty());
    assert_eq!(log.factories.load(Ordering::SeqCst), 0);
}

#[test]
fn direct_and_socket_only_marks_never_enable_deletion() {
    let fs = Arc::new(MemFs::new());
    fs.mkdir_all("/r/only/run")
        .socket("/r/only/run/ordinary")
        .file("/r/s-1234abcd", 0, 0);
    let (mut t, log) = setup(fs, Behavior::Remove);

    for path in ["/r/only/run/ordinary", "/r/only"] {
        mark(&mut t, path);
        let screen = prepare(&mut t, "W", Page::Blocked);
        assert!(screen.contains("Unix socket") && screen.contains("Nothing to review"));
        assert!(!screen.contains("Review remaining") && !screen.contains("Delete"));
        t.chars("s");
        assert!(t.app().sweep.prepared.is_none());
        t.key(KeyCode::Esc);
        mark(&mut t, path);
    }

    mark(&mut t, "/r/only/run/ordinary");
    let file = mark(&mut t, "/r/s-1234abcd");
    prepare(&mut t, "W", Page::Blocked);
    let revised = prepare(&mut t, "s", Page::Confirm);
    assert_eq!(t.app().selection.set, [file].into());
    assert!(revised.contains("file  /r/s-1234abcd") && revised.contains("1 entry · 1 root"));
    t.key(KeyCode::Esc);
    assert_eq!(log.factories.load(Ordering::SeqCst), 0);
}

#[test]
fn overlapping_marks_keep_shared_parents_and_read_only_branches() {
    let fs = toolbox();
    fs.socket("/r/Toolbox/run/second")
        .file("/r/Toolbox/run/cache/.hidden", 1, 2)
        .fifo("/r/Toolbox/run/cache/channel")
        .file("/r/Toolbox/locked/data", 4096, 4096)
        .socket("/r/Toolbox/locked/socket")
        .set_mode("/r/Toolbox/locked", 0o555);
    let (mut t, log) = setup(fs.clone(), Behavior::Remove);
    t.resize(116, 42);

    for path in [
        KEPT[0],
        KEPT[1],
        KEPT[2],
        ORDER[0],
        "/r/Toolbox/locked/data",
        KEPT[3],
    ] {
        mark(&mut t, path);
    }

    let original = t.app().selection.set.clone();
    let cache = "/r/Toolbox/run/cache";
    let roots = [ORDER[1], cache, ORDER[2], KEPT[3]].map(|p| node(&t, p));
    let order = [
        ORDER[0],
        ORDER[1],
        "/r/Toolbox/run/cache/.hidden",
        "/r/Toolbox/run/cache/channel",
        cache,
        ORDER[2],
        KEPT[3],
    ]
    .map(|p| node(&t, p));

    for cancel in [true, false] {
        let blocked = prepare(&mut t, "W", Page::Blocked);
        assert_eq!(blocked.matches("Kept parent · /r/Toolbox/run").count(), 1);
        assert!(
            blocked.contains("3 × Unix socket") && blocked.contains("Read-only folder"),
            "{blocked}"
        );
        assert!(
            blocked.contains("/r/Toolbox/run/second")
                && blocked.contains("/r/Toolbox/locked/socket")
        );
        let reduced = prepare(&mut t, "s", Page::Confirm);
        assert!(
            reduced.contains("7 entries · 4 roots · 1 named pipe"),
            "{reduced}"
        );
        assert!(reduced.contains(".hidden") && reduced.contains("Removing pipe names"));
        assert_eq!(t.app().selection.set, roots.into());
        let p = t.app().sweep.preview.as_ref().unwrap();
        assert_eq!(p.stats.logical, 51);
        assert_eq!(p.contents.as_ref().unwrap().order, order);

        if cancel {
            t.key(KeyCode::Esc);
            assert_eq!(t.app().selection.set, original);
        }
    }

    accept(&mut t);
    finished(&mut t);
    assert_eq!(*log.attempts.lock().unwrap(), order);
    assert_eq!(t.app().result().unwrap().totals().others, 3);
    assert_eq!(t.app().result().unwrap().totals().logical, 4096);
    assert_eq!(fs.stats.socket_opens.load(Ordering::SeqCst), 0);
}

#[test]
fn a_second_blocker_keeps_the_whole_group() {
    for read_only_parent in [false, true] {
        let fs = toolbox();

        if read_only_parent {
            fs.set_mode(KEPT[0], 0o555);
        } else {
            fs.other("/r/Toolbox/run/device");
        }

        let (mut t, log) = setup(fs, Behavior::Remove);
        mark(&mut t, KEPT[0]);
        mark(&mut t, ORDER[0]);
        let independent = mark(&mut t, KEPT[3]);
        let blocked = prepare(&mut t, "W", Page::Blocked);
        assert!(
            blocked.contains("Unix socket") && blocked.contains("1 remaining"),
            "{blocked}"
        );
        let reduced = prepare(&mut t, "s", Page::Confirm);
        assert!(reduced.contains("Skipped folder") && reduced.contains("1 entry · 1 root"));
        assert_eq!(t.app().selection.set, [independent].into());
        accept(&mut t);
        finished(&mut t);
        assert_eq!(*log.attempts.lock().unwrap(), [independent]);

        for path in ORDER {
            node(&t, path);
        }
    }
}

#[test]
fn interrupted_refresh_cannot_repeat_a_confirmed_prefix() {
    for cancel in [false, true] {
        let fs = toolbox();
        let (mut t, log) = setup(
            fs.clone(),
            Behavior::RejectEnclosing(2, engine::Error::Changed),
        );
        mark(&mut t, KEPT[0]);
        let order = ORDER.map(|p| node(&t, p));
        prepare(&mut t, "W", Page::Blocked);
        prepare(&mut t, "s", Page::Confirm);
        let mut gate = fs.gate_resolve("/r");
        accept(&mut t);
        assert!(t.pump_until(WAIT, |a| a.sweep.page == Page::Report && a.refreshing()));
        gate.entered.recv_timeout(WAIT).unwrap();
        let report = t.render();
        assert!(
            report.contains("2 confirmed removed") && report.contains("1 unattempted"),
            "{report}"
        );
        assert_eq!(t.app().selection.set, [order[2]].into());

        if cancel {
            t.chars("x");
        } else {
            t.send(Msg::Driver(DriverEvent::Failed {
                generation: t.app().generation,
                message: "injected".into(),
                interrupted: false,
            }));
        }

        assert!(t.pump_until(WAIT, |a| a.report_state() == ReportState::Retry));
        assert!(t.render().contains("Refresh incomplete"));
        t.key(KeyCode::Esc);
        t.chars("W");
        assert!(t.app().sweep.binding.is_none());
        t.chars("V");
        t.render();
        gate.release();
        t.chars("r");
        finished(&mut t);
        assert_eq!(t.app().selection.set, [node(&t, ORDER[2])].into());
        assert_eq!(t.app().sweep_receipt().request.order(), order);
        assert_eq!(log.factories.load(Ordering::SeqCst), 1);
        assert_eq!(*log.attempts.lock().unwrap(), order[..2]);
    }
}
