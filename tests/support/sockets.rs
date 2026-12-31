//! The native suites invoke these cases inside their verified write grants.
//! On Darwin the supervisor supplies closed names before entering the sandbox.
use super::*;
use crate::denial_tree::identity;
use crate::tui::Harness;
use ratatui::crossterm::event::KeyCode;
use std::os::unix::fs::FileTypeExt;

#[derive(Clone, Copy)]
enum Case {
    Unchanged,
    Replacement,
    NewChild,
}

impl Case {
    fn check_receipt(self, r: &Report, order: [NodeId; 3]) {
        assert_eq!(r.request.roots(), [order[1], order[2]]);
        assert_eq!(r.request.order(), order);
        let calls = r
            .entries()
            .filter_map(|(id, outcome)| matches!(outcome, Outcome::Attempted(_)).then_some(id))
            .collect::<Vec<_>>();

        match self {
            Self::Unchanged => {
                assert_eq!(r.stopped, None);
                assert_eq!(calls, order);
                assert_eq!(
                    r.counts(),
                    Counts {
                        removed: 3,
                        ..Counts::default()
                    }
                );
            }
            Self::Replacement => {
                assert_eq!(calls, order[..2]);
                assert!(r.partial());
                assert_eq!(r.unattempted(), [order[2]]);
            }
            Self::NewChild => {
                assert_eq!(calls, [order[2]]);
                assert_eq!(
                    r.counts(),
                    Counts {
                        skipped: 2,
                        removed: 1,
                        ..Counts::default()
                    }
                );
            }
        }
    }
}

pub(super) fn interactive(
    base: &Path,
    explore: impl Fn(&Path) -> Harness,
    mut socket: impl FnMut(&Path),
) {
    for case in [Case::Unchanged, Case::Replacement, Case::NewChild] {
        nested(base, &explore, &mut socket, case);
    }

    narrow(base, &explore, &mut socket);
    unreadable(base, &explore, &mut socket);
}

fn id(scan: &ScanResult, path: &Path) -> NodeId {
    scan.entry_points()
        .find(path.as_os_str().as_bytes())
        .unwrap()
}

fn review(t: &mut Harness, counts: &str) -> String {
    t.resize(190, 36);
    t.chars("W");
    assert!(t.pump_until(UI_WAIT, |a| a.sweep_blocked()));
    let screen = t.render();
    assert!(
        screen.contains("Unix socket") && screen.contains("s Review remaining"),
        "{screen}"
    );
    assert!(!screen.contains("Delete"));
    t.chars("s");
    assert!(t.pump_until(UI_WAIT, |a| a.confirming_sweep()));
    let screen = t.render();
    assert!(
        screen.contains(counts) && screen.contains("[ Cancel ]    Delete"),
        "{screen}"
    );
    screen
}

fn finish(t: &mut Harness) {
    let generation = t.app().generation;
    confirm(t);
    assert!(t.pump_until(UI_WAIT, |a| a.sweep_refreshed()));
    assert!(t.settle());
    let receipt = t.render();
    t.key(KeyCode::Esc);
    t.chars("V");
    assert_eq!(
        receipt.split("\n\n").next(),
        t.render().split("\n\n").next()
    );
    assert_eq!(t.app().generation, generation + 1);
}

fn review_nested(t: &mut Harness, proposed: [&Path; 3], order: [NodeId; 3]) {
    let screen = review(t, "3 entries · 2 roots");
    let (_, rows) = screen.split_once("deletion order").unwrap();
    let (operations, _) = rows.split_once("[ Cancel ]").unwrap();
    assert!(screen.contains("Toolbox/run/s-1234abcd"));
    let paths = operations
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    assert_eq!(paths, proposed.map(|p| p.to_str().unwrap()));
    assert_eq!(t.app().selection.set, [order[1], order[2]].into());
}

fn nested(
    base: &Path,
    explore: impl FnOnce(&Path) -> Harness,
    socket: &mut impl FnMut(&Path),
    case: Case,
) {
    let tmp = tempfile::tempdir_in(base).unwrap();
    let home = tmp.path();
    let root = home.join("Toolbox");
    let run = root.join("run");
    let kept = run.join("s-1234abcd");
    let sentinel = home.join("sentinel");
    let downloads = root.join("downloads");
    let archive = downloads.join("archive");
    let trace = run.join("trace.log");
    fs::create_dir_all(&run).unwrap();
    fs::create_dir(&downloads).unwrap();
    socket(&kept);
    fs::write(&sentinel, b"original").unwrap();
    fs::write(&archive, [1; 16384]).unwrap();
    fs::write(&trace, [2; 8192]).unwrap();

    let survivors = [&root, &run, &kept, &sentinel];
    let saved = survivors.map(|p| identity(p));
    let proposed: [&Path; 3] = [&archive, &downloads, &trace];
    let original = proposed.map(identity);
    let mut t = explore(home);
    let before = t.app().result().unwrap().clone();
    let order = proposed.map(|p| id(&before, p));
    let mark_id = id(&before, &root);
    mark(&mut t, &root);

    for cancel in [true, false] {
        review_nested(&mut t, proposed, order);
        assert_eq!(proposed.map(identity), original);
        assert_eq!(survivors.map(|p| identity(p)), saved);

        if cancel {
            t.key(KeyCode::Enter);
            assert!(t.settle());
            assert_eq!(t.app().selection.set, [mark_id].into());
        }
    }

    let new = downloads.join("new");

    let changed = match case {
        Case::Unchanged => None,
        Case::Replacement => {
            fs::rename(&trace, home.join("moved")).unwrap();
            socket(&trace);
            Some(identity(&trace))
        }
        Case::NewChild => {
            fs::write(&new, b"new").unwrap();
            // Make the folder change observable even within one clock tick.
            continuation::touch_folder(&downloads);
            Some(identity(&new))
        }
    };

    finish(&mut t);
    case.check_receipt(t.app().sweep_receipt(), order);
    let fresh = t.app().result().unwrap();
    assert_ne!(before.identity(), fresh.identity());
    assert_eq!(survivors.map(|p| identity(p)), saved);
    assert_eq!(fs::read(&sentinel).unwrap(), b"original");
    assert!(fs::symlink_metadata(&kept).unwrap().file_type().is_socket());

    for p in survivors {
        assert_eq!(
            fresh.node(id(fresh, p)).object_id(),
            before.node(id(&before, p)).object_id()
        );
    }

    match case {
        Case::Unchanged => {
            assert_eq!((fresh.totals().files, fresh.totals().others), (1, 1));
            assert!(fresh.totals().logical < before.totals().logical);
            assert!(fresh.totals().allocated < before.totals().allocated);

            for p in proposed {
                assert!(!p.try_exists().unwrap());
                assert!(
                    fresh
                        .entry_points()
                        .find(p.as_os_str().as_bytes())
                        .is_none()
                );
            }
        }
        Case::Replacement => {
            assert_eq!(Some(identity(&trace)), changed);
            assert!(
                fs::symlink_metadata(&trace)
                    .unwrap()
                    .file_type()
                    .is_socket()
            );
            assert_eq!(fresh.totals().others, 2);
            assert!(!downloads.try_exists().unwrap());
        }
        Case::NewChild => {
            assert_eq!(identity(&archive), original[0]);
            assert_eq!(identity(&downloads), original[1]);
            assert_eq!(Some(identity(&new)), changed);
            assert!(!trace.try_exists().unwrap());
        }
    }
}

fn narrow(base: &Path, explore: impl FnOnce(&Path) -> Harness, socket: impl FnOnce(&Path)) {
    let tmp = tempfile::tempdir_in(base).unwrap();
    let home = tmp.path();
    let app = home.join("JetBrains");
    let root = app.join("Toolbox");
    let kept = root.join("s-1234abcd");
    let downloads = root.join("downloads");
    let archive = downloads.join("archive");
    let plugins = root.join("plugins");
    let example = plugins.join("example");
    let keep = example.join("keep");
    fs::create_dir_all(&downloads).unwrap();
    fs::create_dir_all(&example).unwrap();
    socket(&kept);
    fs::write(&archive, b"archive").unwrap();
    fs::write(&keep, b"plugin").unwrap();
    let survivors = [&app, &root, &kept, &downloads, &plugins, &example, &keep];
    let original = survivors.map(|p| identity(p));
    let mut t = explore(home);
    let before = t.app().result().unwrap().clone();
    mark(&mut t, &root);
    let screen = review(&mut t, "5 entries · 2 roots");
    assert!(screen.contains("downloads/archive") && screen.contains("plugins/example/keep"));
    assert_eq!(
        t.app().selection.set,
        [id(&before, &downloads), id(&before, &plugins)].into()
    );
    t.key(KeyCode::Esc);
    assert!(Arc::ptr_eq(&before, t.app().result().unwrap()));
    assert_eq!(t.app().selection.set, [id(&before, &root)].into());
    assert_eq!(survivors.map(|p| identity(p)), original);
    assert_eq!(fs::read(&archive).unwrap(), b"archive");
    assert_eq!(fs::read(&keep).unwrap(), b"plugin");
    mark(&mut t, &root);
    assert!(t.app().selection.set.is_empty());
    mark(&mut t, &archive);
    t.chars("W");
    assert!(t.pump_until(UI_WAIT, |a| a.confirming_sweep()));
    assert!(t.render().contains("1 entry · 1 root"));
    finish(&mut t);
    let r = t.app().sweep_receipt();
    assert_eq!(r.request.order(), [id(&before, &archive)]);
    assert_eq!(r.attempts().len(), 1);
    assert_eq!(r.counts().removed, 1);
    assert!(!archive.try_exists().unwrap());
    assert_eq!(survivors.map(|p| identity(p)), original);
    assert_eq!(fs::read(&keep).unwrap(), b"plugin");
}

fn unreadable(base: &Path, explore: impl FnOnce(&Path) -> Harness, socket: impl FnOnce(&Path)) {
    let tmp = tempfile::tempdir_in(base).unwrap();
    let home = tmp.path();
    let root = home.join("incomplete");
    let kept = root.join("socket");
    let file = root.join("file");
    let denied = root.join("denied");
    let independent = home.join("independent");
    fs::create_dir_all(&denied).unwrap();
    socket(&kept);
    fs::write(&file, b"file").unwrap();
    fs::write(&independent, b"independent").unwrap();
    let survivors = [&root, &kept, &file, &denied];
    let original = survivors.map(|p| identity(p));
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o000)).unwrap();
    let mut t = explore(home);
    let before = t.app().result().unwrap().clone();
    mark(&mut t, &root);
    mark(&mut t, &file);
    mark(&mut t, &independent);
    let screen = review(&mut t, "1 entry · 1 root");
    assert!(
        screen.contains("Skipped folder") && screen.contains("denied"),
        "{screen}"
    );
    finish(&mut t);
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(survivors.map(|p| identity(p)), original);
    assert!(!independent.try_exists().unwrap());
    let r = t.app().sweep_receipt();
    assert_eq!(r.request.order(), [id(&before, &independent)]);
    assert_eq!(r.attempts().len(), 1);
}
