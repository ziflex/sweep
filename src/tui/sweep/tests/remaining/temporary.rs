use super::*;
use crate::platform::Provider;
use crate::storage::{AllocId, DarwinTemp};
use std::path::Path;

const USER: &str = "/private/var/folders/00/0h40r40m30f209185hr38f1w0000gn";
const TEMP: &str = "/private/var/folders/00/0h40r40m30f209185hr38f1w0000gn/T";
const TREE: &str = "/private/var/folders/00/0h40r40m30f209185hr38f1w0000gn/T/tmp.example";

fn evidence(fs: &MemFs) -> DarwinTemp {
    let mut chain = Path::new(TEMP)
        .ancestors()
        .map(|p| {
            let m = fs.lstat(p).unwrap();
            AllocId {
                dev: m.dev,
                ino: m.ino,
                btime: m.btime,
            }
        })
        .collect::<Vec<_>>();
    chain.reverse();
    DarwinTemp {
        account: crate::platform::user_temp::account(501, std::array::from_fn(|i| i as u8), 501)
            .unwrap(),
        volume: [1, 2],
        var_link: AllocId {
            dev: 1,
            ino: 93,
            btime: 1,
        },
        chain: chain.into(),
    }
}

fn explorer(
    fs: Arc<MemFs>,
    roots: &[&str],
    tmpdir: &str,
    behavior: Behavior,
    reader: impl Fn(&CancelToken) -> Option<DarwinTemp> + Send + Sync + 'static,
) -> (Harness, Arc<Log>) {
    let mut cfg = config();
    cfg.request.scope = Scope::Paths(roots.iter().map(Into::into).collect());
    let mut driver = env();
    let tmpdir = tmpdir.to_owned();
    driver.getenv = Arc::new(move |key| (key == "TMPDIR").then(|| tmpdir.clone().into()));
    let mut rt = Runtime::new(Engine::new(fs.clone(), 2), cfg, driver, Instant::now()).unwrap();
    rt.fixture_temp(reader);
    let mut t = Harness::with_runtime(rt, 120, 36);
    assert!(t.settle());
    let log = install(&mut t, fs, behavior, None, |_| {});
    (t, log)
}

#[test]
fn verified_temp_selection_requires_confirmation_and_refresh() {
    for (scope, single) in [(TEMP, false), (TREE, false), (USER, false), (USER, true)] {
        let fs = Arc::new(MemFs::new());
        let hidden = format!("{TREE}/.hidden");
        let build = format!("{TREE}/build");
        let output = format!("{build}/output");
        let keep = format!("{TEMP}/keep");
        let cache = format!("{USER}/C");
        fs.file(&hidden, 1, 1)
            .file(&output, 2, 2)
            .file(&keep, 3, 3)
            .mkdir_all(&cache);
        let survivors = [&keep, TEMP, &cache, TREE, &build].map(|path| (path, fs.id(path)));
        let source = fs.clone();
        let ui = std::thread::current().id();
        let (mut t, log) = explorer(fs.clone(), &[scope], "/tmp", Behavior::Remove, move |_| {
            assert_ne!(std::thread::current().id(), ui);
            Some(evidence(&source))
        });
        let generation = t.app().generation;
        let reads = fs.stats.reads.load(Ordering::SeqCst);

        let expected = if single {
            vec![node(&t, &output)]
        } else {
            [&hidden, &output, &build, TREE]
                .map(|path| node(&t, path))
                .to_vec()
        };

        if scope == TREE {
            t.chars("1 ");
            assert_eq!(t.app().selection.set, [node(&t, TREE)].into());
        } else {
            mark(&mut t, if single { &output } else { TREE });
        }

        for cancel in [true, false] {
            t.chars("W");
            assert!(t.pump_until(WAIT, |a| a.sweep.page != Page::Preparing));
            assert_eq!(fs.stats.reads.load(Ordering::SeqCst), reads);
            assert_eq!(log.factories.load(Ordering::SeqCst), 0);
            assert!(log.attempts.lock().unwrap().is_empty());
            let screen = t.render();
            assert!(screen.contains("[ Cancel ]    Delete"), "{screen}");
            assert!(
                screen.contains("Temporary files may still be in use."),
                "{screen}"
            );
            assert_eq!(
                t.app().sweep.preview.as_ref().unwrap().total,
                expected.len()
            );

            if cancel {
                t.key(KeyCode::Enter);
                assert_eq!(t.app().generation, generation);
            }
        }

        accept(&mut t);
        finished(&mut t);
        assert_eq!(t.app().generation, generation + 1);
        assert_eq!(*log.attempts.lock().unwrap(), expected);

        for (path, id) in survivors.iter().take(if single { 5 } else { 3 }) {
            assert_eq!(fs.id(path), *id);
        }

        let receipt = format!("{} confirmed removed", expected.len());
        assert_eq!(t.app().sweep_receipt().request.order(), expected);
        assert!(t.render().contains(&receipt));
        t.key(KeyCode::Esc);
        t.chars("V");
        assert!(t.render().contains(&receipt));
        assert_eq!(t.app().sweep_receipt().request.order(), expected);
        assert_eq!(log.factories.load(Ordering::SeqCst), 1);
        assert_eq!(*log.attempts.lock().unwrap(), expected);
    }
}

#[test]
fn protected_groups_never_promote_nested_temp_marks() {
    let ordinary = "/private/tmp/log";

    for protected in [TEMP, USER, "/private/var/folders", "/private/var"] {
        let fs = Arc::new(MemFs::new());
        let nested = format!("{TREE}/item");
        fs.file(&nested, 1, 1).file(ordinary, 1, 1);
        let before = fs.id(&nested);
        let source = fs.clone();
        let (mut t, log) = explorer(
            fs.clone(),
            &["/private"],
            TEMP,
            Behavior::Remove,
            move |_| Some(evidence(&source)),
        );

        let original = [protected, &nested, ordinary].map(|p| mark(&mut t, p));
        let reads = fs.stats.reads.load(Ordering::SeqCst);

        for cancel in [true, false] {
            let blocked = prepare(&mut t, "W", Page::Blocked);
            assert!(
                blocked.contains("Protected location") && blocked.contains("s Review remaining"),
                "{blocked}"
            );
            let reduced = prepare(&mut t, "s", Page::Confirm);
            assert!(reduced.contains("[ Cancel ]    Delete"), "{reduced}");
            assert_eq!(t.app().selection.set, [original[2]].into());
            assert_eq!(t.app().sweep.preview.as_ref().unwrap().total, 1);
            assert_eq!(fs.stats.reads.load(Ordering::SeqCst), reads);
            assert_eq!(log.factories.load(Ordering::SeqCst), 0);
            assert!(log.attempts.lock().unwrap().is_empty());

            if cancel {
                t.key(KeyCode::Enter);
                assert_eq!(t.app().selection.set, original.into());
            }
        }

        accept(&mut t);
        finished(&mut t);
        assert_eq!(log.factories.load(Ordering::SeqCst), 1);
        assert_eq!(*log.attempts.lock().unwrap(), [original[2]]);
        assert_eq!(fs.id(&nested), before);
        assert!(t.app().sweep_receipt().request.darwin_temp.is_none());
    }
}

#[test]
fn tmpdir_cannot_supply_missing_evidence_or_move_the_exception() {
    for dir in [
        TEMP.to_owned(),
        format!("{USER}/C"),
        format!("{USER}/0"),
        format!("{USER}/T-old"),
        format!("{USER}/t"),
        "/private/var/folders/00/0h40r40m30f209185hr38f1w0000gp/T".into(),
        "/private/var/tmp".into(),
        "/private/var/owned/T".into(),
    ] {
        let fs = Arc::new(MemFs::new());
        let selected = format!("{dir}/item");
        fs.mkdir_all(TEMP).file(&selected, 1, 1);
        let missing = dir == TEMP;
        let source = fs.clone();
        let (mut t, log) = explorer(
            fs.clone(),
            &["/private"],
            &dir,
            Behavior::Remove,
            move |_| (!missing).then(|| evidence(&source)),
        );
        mark(&mut t, &selected);
        let reads = fs.stats.reads.load(Ordering::SeqCst);
        let blocked = prepare(&mut t, "W", Page::Blocked);
        assert!(
            blocked.contains("Protected location") && !blocked.contains("s Review remaining"),
            "{blocked}"
        );

        if dir.starts_with("/private/var/folders/") {
            assert!(blocked.contains("verified macOS temporary"), "{blocked}");
        }

        if !dir.starts_with(USER) {
            assert!(!blocked.contains(USER), "{blocked}");
        }

        assert_eq!(fs.stats.reads.load(Ordering::SeqCst), reads);
        assert_eq!(log.factories.load(Ordering::SeqCst), 0);
        assert!(log.attempts.lock().unwrap().is_empty());
    }
}

#[test]
fn an_enclosing_link_cannot_redirect_a_temp_selection() {
    let fs = Arc::new(MemFs::new());
    let inside = format!("{TREE}/inside");
    let outside = "/private/tmp/elsewhere/outside";
    let alias = TEMP.strip_prefix("/private").unwrap();
    fs.file(&inside, 1, 1)
        .file(outside, 1, 1)
        .symlink("/var", "private/var")
        .symlink("/shortcut", TREE)
        .symlink(&format!("{TEMP}/other"), "/private/tmp/elsewhere");

    for (requested, resolved, allowed) in [
        (format!("{TEMP}/other/outside"), outside, false),
        (
            format!("/private/tmp/..{alias}/other/outside"),
            outside,
            false,
        ),
        (format!("/private/..{alias}/other/outside"), outside, false),
        (outside.to_owned(), outside, true),
        (
            "/private/tmp/elsewhere/../elsewhere/outside".into(),
            outside,
            true,
        ),
        ("/shortcut/inside".into(), &inside, false),
        (
            inside.strip_prefix("/private").unwrap().into(),
            &inside,
            true,
        ),
    ] {
        for alongside_temp in [false, true] {
            let mut roots = vec![requested.as_str()];

            if alongside_temp {
                roots.push(TEMP);
            }

            let source = fs.clone();
            let (mut t, log) = explorer(fs.clone(), &roots, TEMP, Behavior::Remove, move |_| {
                Some(evidence(&source))
            });
            assert_eq!(
                t.app().result().unwrap().darwin_temp.is_some(),
                alongside_temp || resolved == inside
            );

            select_root(&mut t, resolved);
            assert_eq!(t.app().selection.set, [node(&t, resolved)].into());
            prepare(
                &mut t,
                "W",
                if allowed {
                    Page::Confirm
                } else {
                    Page::Blocked
                },
            );
            t.key(KeyCode::Esc);
            assert_eq!(log.factories.load(Ordering::SeqCst), 0);
            assert!(log.attempts.lock().unwrap().is_empty());
        }
    }
}

fn select_root(t: &mut Harness, path: &str) -> NodeId {
    let id = node(t, path);
    t.chars("1g");

    if t.app().highlighted() != Some(id) {
        t.key(KeyCode::Down);
    }

    assert_eq!(t.app().highlighted(), Some(id));
    t.chars(" ");
    id
}

#[test]
fn a_materialized_system_link_must_match_the_independent_observation() {
    for (present, drift) in [(true, false), (true, true), (false, false)] {
        let fs = Arc::new(MemFs::new());
        let item = format!("{TREE}/item");
        let ordinary = "/private/tmp/log";
        fs.file(&item, 1, 1).file(ordinary, 1, 1);
        let mut link = evidence(&fs).var_link;

        if present {
            fs.symlink("/var", "private/var");
            let system_link = fs.lstat(Path::new("/var")).unwrap();
            link = AllocId {
                dev: system_link.dev,
                ino: system_link.ino,
                btime: system_link.btime + i64::from(drift),
            };
        }

        let source = fs.clone();
        let (mut t, log) = explorer(fs, &["/"], TEMP, Behavior::Remove, move |_| {
            let mut observed = evidence(&source);
            observed.var_link = link;
            Some(observed)
        });
        mark(&mut t, &item);
        let keep = mark(&mut t, ordinary);

        if present && !drift {
            prepare(&mut t, "W", Page::Confirm);
        } else {
            prepare(&mut t, "W", Page::Blocked);
            prepare(&mut t, "s", Page::Confirm);
            assert_eq!(t.app().selection.set, [keep].into());
        }

        assert_eq!(log.factories.load(Ordering::SeqCst), 0);
        assert!(log.attempts.lock().unwrap().is_empty());
    }
}

#[test]
fn rescan_and_failed_refresh_require_fresh_temp_evidence_and_confirmation() {
    let fs = Arc::new(MemFs::new());
    let item = format!("{TEMP}/item");
    fs.file(&item, 1, 1);
    let available = Arc::new(AtomicBool::new(true));
    let enabled = available.clone();
    let source = fs.clone();
    let (mut t, log) = explorer(fs.clone(), &[TEMP], TEMP, Behavior::Fail(0), move |_| {
        enabled.load(Ordering::SeqCst).then(|| evidence(&source))
    });
    let selected = mark(&mut t, &item);
    prepare(&mut t, "W", Page::Confirm);
    t.key(KeyCode::Enter);
    available.store(false, Ordering::SeqCst);
    t.chars("ry");
    assert!(t.settle());
    prepare(&mut t, "W", Page::Blocked);
    assert_eq!(log.factories.load(Ordering::SeqCst), 0);

    t.key(KeyCode::Esc);
    available.store(true, Ordering::SeqCst);
    t.chars("ry");
    assert!(t.settle());
    prepare(&mut t, "W", Page::Confirm);
    let mut gate = fs.gate_resolve(TEMP);
    accept(&mut t);
    assert!(t.pump_until(WAIT, |a| a.sweep.page == Page::Report && a.refreshing()));
    gate.entered.recv_timeout(WAIT).unwrap();
    let generation = t.app().generation;
    t.send(Msg::Driver(crate::tui::driver::DriverEvent::Failed {
        generation,
        message: "injected".into(),
        interrupted: false,
    }));
    assert!(t.render().contains("Refresh incomplete"));
    t.chars("W");
    assert_eq!(t.app().sweep.page, Page::Report);

    available.store(false, Ordering::SeqCst);
    gate.release();
    t.chars("r");
    finished(&mut t);
    assert!(t.render().contains("Measurements refreshed"));
    t.key(KeyCode::Esc);
    assert_eq!(t.app().selection.set, [node(&t, &item)].into());
    prepare(&mut t, "W", Page::Blocked);
    t.key(KeyCode::Esc);
    t.chars("V");
    assert_eq!(t.app().sweep_receipt().counts().failed, 1);
    assert_eq!(log.factories.load(Ordering::SeqCst), 1);
    assert_eq!(*log.attempts.lock().unwrap(), [selected]);
}

#[test]
fn a_covered_root_cannot_lose_conflicting_temp_ancestry() {
    for workers in [1, 3] {
        for drift in [false, true] {
            let fs = Arc::new(MemFs::new());
            let item = format!("{TREE}/item");
            fs.file(&item, 1, 1);
            let mut gate = fs.gate(USER);
            let mut cfg = config();
            cfg.request.scope = Scope::Paths(vec![USER.into(), TREE.into()]);
            let mut rt =
                Runtime::new(Engine::new(fs.clone(), workers), cfg, env(), Instant::now()).unwrap();
            let source = fs.clone();
            rt.fixture_temp(move |_| Some(evidence(&source)));
            let mut t = Harness::with_runtime(rt, 120, 36);

            // All requested roots have resolved. The covering listing has
            // yet to observe T. Device and inode stay the same throughout.
            gate.entered.recv_timeout(WAIT).unwrap();

            if drift {
                let old = fs.lstat(Path::new(TEMP)).unwrap();
                fs.set_btime(TEMP, old.btime + 1);
            }

            gate.release();
            assert!(t.settle());
            let log = install(&mut t, fs, Behavior::Remove, None, |_| {});
            let s = t.app().result().unwrap();
            assert_eq!(s.trees().len(), 1);
            assert_eq!(s.roots()[1].status, crate::storage::RootStatus::Covered);
            mark(&mut t, &item);
            prepare(
                &mut t,
                "W",
                if drift { Page::Blocked } else { Page::Confirm },
            );
            assert_eq!(log.factories.load(Ordering::SeqCst), 0);
            assert!(log.attempts.lock().unwrap().is_empty());
        }
    }
}

#[test]
fn separate_trees_and_sibling_roots_must_agree_on_shared_directories() {
    let folders = "/private/var/folders";
    let cache = format!("{USER}/C");
    let item = format!("{TREE}/item");
    let ordinary = "/private/tmp/log";
    let mut unexpected = Vec::new();

    for (outer, inner, excluded, changed, blocked) in [
        (TEMP, TREE, Some("tmp.example"), None, false),
        (TEMP, TREE, Some("tmp.example"), Some(TREE), true),
        (folders, &cache, None, None, false),
        (folders, &cache, None, Some(&cache), false),
        (folders, &cache, None, Some(USER), true),
        (folders, &cache, Some("C"), Some(USER), true),
    ] {
        let fs = Arc::new(MemFs::new());
        fs.file(&item, 1, 1).mkdir_all(&cache).file(ordinary, 1, 1);
        let mut cfg = config();
        cfg.request.scope = Scope::Paths(vec![outer.into(), inner.into(), "/private/tmp".into()]);

        if let Some(name) = excluded {
            cfg.request.exclude = Exclude::new(&[name]).unwrap();
        }

        let mut gate = fs.gate(outer);
        let source = fs.clone();
        let mut rt = Runtime::new(Engine::new(fs.clone(), 2), cfg, env(), Instant::now()).unwrap();
        rt.fixture_temp(move |_| Some(evidence(&source)));
        let mut t = Harness::with_runtime(rt, 120, 36);
        gate.entered.recv_timeout(WAIT).unwrap();

        if let Some(path) = changed {
            let old = fs.lstat(Path::new(path)).unwrap();
            fs.set_btime(path, old.btime + 1);
        }

        gate.release();
        assert!(t.settle());
        let log = install(&mut t, fs, Behavior::Remove, None, |_| {});
        assert_eq!(
            t.app().result().unwrap().trees().len(),
            if excluded.is_some() { 3 } else { 2 }
        );
        mark(&mut t, &item);
        let keep = mark(&mut t, ordinary);
        t.chars("W");
        assert!(t.pump_until(WAIT, |a| a.sweep.page != Page::Preparing));
        t.render();

        let expected = if blocked {
            Page::Blocked
        } else {
            Page::Confirm
        };

        if t.app().sweep.page != expected {
            unexpected.push((
                outer,
                excluded,
                changed,
                expected,
                format!("{:?}", t.app().sweep.page),
            ));
        } else if blocked {
            prepare(&mut t, "s", Page::Confirm);
            assert_eq!(t.app().selection.set, [keep].into());
        }

        assert_eq!(log.factories.load(Ordering::SeqCst), 0);
        assert!(log.attempts.lock().unwrap().is_empty());
    }

    assert!(unexpected.is_empty(), "{unexpected:?}");
}

#[test]
fn an_incomplete_sibling_chain_cannot_hide_a_conflicting_user_directory() {
    use crate::storage::RootStatus::{Covered, Duplicate, Scanned};
    let cache = format!("{USER}/C");

    for status in [Covered, Duplicate, Scanned] {
        shared_conflict(
            &cache,
            USER,
            "/private/var/folders",
            status,
            Some("/private"),
        );
    }
}

#[test]
fn sibling_roots_outside_folders_must_agree_on_shared_ancestors() {
    use crate::storage::RootStatus::{Covered, Duplicate, Scanned};

    for status in [Covered, Duplicate, Scanned] {
        for gap in [None, Some("/private")] {
            shared_conflict(
                "/private/var/tmp",
                "/private/var",
                "/private/var",
                status,
                gap,
            );
        }
    }

    // A different branch can also contradict /private.
    shared_conflict("/private/other", "/private", "/private", Scanned, Some("/"));
}

fn shared_conflict(
    sibling: &str,
    shared: &str,
    covering: &str,
    status: crate::storage::RootStatus,
    gap: Option<&str>,
) {
    use crate::storage::RootStatus;
    let alias = sibling.strip_prefix("/private").unwrap();
    let item = format!("{TREE}/item");
    let ordinary = "/private/tmp/log";
    let fs = Arc::new(MemFs::new());
    fs.file(&item, 1, 1)
        .file(ordinary, 1, 1)
        .mkdir_all(sibling)
        .symlink("/var", "private/var");

    let outer = if status == RootStatus::Covered {
        covering
    } else {
        TEMP
    };

    let mut paths = vec![outer.into(), "/private/tmp".into(), sibling.into()];
    let duplicate = status == RootStatus::Duplicate;

    if duplicate {
        paths.push(alias.into());
    }

    let mut cfg = config();
    cfg.request.scope = Scope::Paths(paths);
    let mut resolve = fs.gate_resolve(if duplicate { alias } else { sibling });
    let mut listing = fs.gate(outer);
    let original = fs.lstat(Path::new(shared)).unwrap().btime;
    let independent = Mutex::new(Some(evidence(&fs)));
    let mut rt = Runtime::new(Engine::new(fs.clone(), 1), cfg, env(), Instant::now()).unwrap();
    rt.fixture_temp(move |_| independent.lock().unwrap().take());
    let mut t = Harness::with_runtime(rt, 120, 36);

    // One worker resolves earlier roots completely. Only the final
    // observation sees a different shared ancestor and a possible gap.
    resolve.entered.recv_timeout(WAIT).unwrap();
    fs.set_btime(shared, original + 1);

    if let Some(path) = gap {
        fs.fail_lstat(path, libc::EIO);
    }

    resolve.release();
    listing.entered.recv_timeout(WAIT).unwrap();
    fs.set_btime(shared, original);
    listing.release();
    assert!(t.settle());
    let log = install(&mut t, fs, Behavior::Remove, None, |_| {});
    let scan = t.app().result().unwrap();
    assert_eq!(scan.roots().last().unwrap().status, status);
    mark(&mut t, &item);
    let keep = mark(&mut t, ordinary);
    prepare(&mut t, "W", Page::Blocked);
    prepare(&mut t, "s", Page::Confirm);
    assert_eq!(t.app().selection.set, [keep].into());
    assert_eq!(log.factories.load(Ordering::SeqCst), 0);
    assert!(log.attempts.lock().unwrap().is_empty());
}

#[test]
fn a_stopped_split_with_lost_evidence_still_allows_independent_review() {
    let fs = Arc::new(MemFs::new());
    let item = format!("{TREE}/item");
    let ordinary = "/private/tmp/log";
    let locked = format!("{TREE}/locked");
    fs.file(&item, 1, 1)
        .file(&format!("{locked}/read"), 1, 1)
        .set_mode(&locked, 0o555)
        .file(ordinary, 1, 1);
    let available = Arc::new(AtomicBool::new(true));
    let enabled = available.clone();
    let source = fs.clone();
    let (mut t, failed) = explorer(
        fs.clone(),
        &["/private"],
        TEMP,
        Behavior::Fail(0),
        move |_| enabled.load(Ordering::SeqCst).then(|| evidence(&source)),
    );
    let first = node(&t, &item);
    mark(&mut t, TREE);
    prepare(&mut t, "W", Page::Blocked);
    prepare(&mut t, "s", Page::Confirm);
    available.store(false, Ordering::SeqCst);
    accept(&mut t);
    finished(&mut t);
    assert_eq!(*failed.attempts.lock().unwrap(), [first]);
    t.render();
    t.key(KeyCode::Esc);
    let guard = node(&t, TREE);
    let surviving = node(&t, &item);
    assert_eq!(t.app().selection.set, [surviving].into());
    assert_eq!(t.app().selection.split_roots, [guard].into());
    let log = install(&mut t, fs.clone(), Behavior::Remove, None, |_| {});
    let protected = mark(&mut t, TEMP);
    let independent = mark(&mut t, ordinary);
    let before = fs.id(&item);

    for cancel in [true, false] {
        let blocked = prepare(&mut t, "W", Page::Blocked);
        assert!(blocked.contains("s Review remaining"), "{blocked}");
        prepare(&mut t, "s", Page::Confirm);
        assert_eq!(t.app().selection.set, [independent].into());
        assert!(t.app().selection.split_roots.is_empty());
        assert_eq!(log.factories.load(Ordering::SeqCst), 0);
        if cancel {
            t.key(KeyCode::Enter);
            assert_eq!(
                t.app().selection.set,
                [surviving, protected, independent].into()
            );
            assert_eq!(t.app().selection.split_roots, [guard].into());
        }
    }

    accept(&mut t);
    finished(&mut t);
    assert_eq!(*log.attempts.lock().unwrap(), [independent]);
    assert_eq!(fs.id(&item), before);
}

#[test]
fn a_removed_direct_root_does_not_disqualify_its_surviving_sibling() {
    for (spelling, directory) in [("a", false), ("./a", false), ("a/", true), (".//a//", true)] {
        surviving_sibling(spelling, directory);
    }
}

fn surviving_sibling(spelling: &str, directory: bool) {
    let fs = Arc::new(MemFs::new());
    let first = format!("{TEMP}/a");
    let second = format!("{TEMP}/b");

    if directory {
        fs.mkdir_all(&first);
    } else {
        fs.file(&first, 1, 1);
    }

    fs.file(&second, 1, 1);
    let source = fs.clone();
    let (mut t, log) = explorer(
        fs.clone(),
        &[&format!("{TEMP}/{spelling}"), &format!("{TEMP}/./b")],
        TEMP,
        Behavior::Remove,
        move |_| Some(evidence(&source)),
    );

    let removed = select_root(&mut t, &first);
    prepare(&mut t, "W", Page::Confirm);
    accept(&mut t);
    finished(&mut t);
    t.render();
    t.key(KeyCode::Esc);
    assert_eq!(
        t.app().result().unwrap().roots()[0].status,
        crate::storage::RootStatus::Missing
    );
    select_root(&mut t, &second);
    assert!(prepare(&mut t, "W", Page::Confirm).contains("[ Cancel ]    Delete"));
    t.key(KeyCode::Enter);
    assert_eq!(*log.attempts.lock().unwrap(), [removed]);
}

#[test]
fn cancelling_a_delayed_temp_read_publishes_the_complete_scan_without_it() {
    use crate::tui::app::Phase;
    let fs = Arc::new(MemFs::new());
    let item = format!("{TREE}/item");
    fs.file(&item, 1, 1);
    let mut cfg = config();
    cfg.request.scope = Scope::Paths(vec![TEMP.into()]);
    let mut rt = Runtime::new(Engine::new(fs.clone(), 2), cfg, env(), Instant::now()).unwrap();
    let (tx, entered) = bounded(1);
    let (release, rx) = bounded(1);
    let (done, finished) = bounded(1);
    let source = fs.clone();
    rt.fixture_temp(move |_| {
        tx.send(()).unwrap();
        rx.recv().ok()?;
        let late = evidence(&source);
        done.send(()).unwrap();
        Some(late)
    });
    let mut t = Harness::with_runtime(rt, 120, 36);
    entered.recv_timeout(WAIT).unwrap();
    assert!(t.pump_until(WAIT, |a| a.phase
        == Phase::Scanning(crate::scanner::Phase::Complete)));
    assert!(t.render().contains("Ctrl+C skip optional checks"));
    t.key_mod(KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert_eq!(t.app().phase, Phase::Cancelling);
    assert!(t.pump_until(WAIT, |a| a.phase == Phase::Browsing));
    assert!(!t.app().result().unwrap().info().interrupted);
    assert!(t.app().result().unwrap().darwin_temp.is_none());
    release.send(()).unwrap();
    finished.recv_timeout(WAIT).unwrap();
    assert!(t.settle());
    let log = install(&mut t, fs, Behavior::Remove, None, |_| {});
    mark(&mut t, &item);
    prepare(&mut t, "W", Page::Blocked);
    assert_eq!(log.factories.load(Ordering::SeqCst), 0);
}
