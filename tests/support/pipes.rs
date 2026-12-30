//! Run exclusively in the native suites' confined children. No fixture
//! connects a reader or a writer to any pipe.

use super::*;
use crate::denial_tree::identity;
use ratatui::crossterm::event::KeyCode;
use std::os::unix::fs::FileTypeExt;

const WARNING: &str = "Removing pipe names can disrupt jobs.";

// An accidental blocking endpoint open would otherwise hang the suite.
// The single-case child exits on timeout. Its parent still checks the
// outside sentinel and owns cleanup of the disposable tree.
pub(super) fn bounded(base: &Path, body: impl FnOnce(&Path) + Send + 'static) {
    let base = base.to_owned();
    let (done, completion) = crossbeam_channel::bounded(1);
    let worker = std::thread::spawn(move || {
        body(&base);
        done.send(()).unwrap();
    });
    assert!(
        !matches!(
            completion.recv_timeout(UI_WAIT),
            Err(crossbeam_channel::RecvTimeoutError::Timeout)
        ),
        "no-peer fixture blocked"
    );
    worker.join().unwrap();
}

fn replay(t: &mut crate::tui::Harness) {
    let receipt = t.render();
    t.key(KeyCode::Esc);
    t.chars("V");
    assert_eq!(
        receipt.split("\n\n").next(),
        t.render().split("\n\n").next()
    );
}

pub(super) fn interactive(base: &Path, explore: impl Fn(&Path) -> crate::tui::Harness) {
    for marks in [&[6][..], &[0], &[6, 0]] {
        let tmp = tempfile::tempdir_in(base).unwrap();
        let home = tmp.path();
        let paths = [
            "out/a/channel",
            "out/a/log",
            "out/a",
            "out/b/input.c",
            "out/b",
            "out/fifo",
            "out",
            "unselected",
        ]
        .map(|p| home.join(p));

        for i in [2, 4] {
            fs::create_dir_all(&paths[i]).unwrap();
        }

        for i in [0, 3] {
            fifo(&paths[i]);
        }

        for i in [1, 5, 7] {
            fs::write(&paths[i], b"original").unwrap();
        }

        let before = paths.each_ref().map(|p| identity(p));
        let mut t = explore(home);
        t.resize(190, 36);
        let generation = t.app().generation;
        let original = t.app().result().unwrap().clone();
        let order = paths.each_ref().map(|p| {
            original
                .entry_points()
                .find(p.as_os_str().as_bytes())
                .unwrap()
        });
        assert_eq!(original.totals().others, 2);

        for i in [0, 3] {
            let n = original.node(order[i]);
            assert_eq!(n.kind(), Kind::Other);
            assert_eq!(n.special(), SpecialEvidence::Fifo);
        }

        for &i in marks {
            mark(&mut t, &paths[i]);
        }

        let (count, summary) = if marks == [0] {
            (1, "1 entry · 1 root · 1 named pipe")
        } else {
            (7, "7 entries · 1 root · 2 named pipes")
        };

        for cancel in [true, false] {
            t.chars("W");
            assert!(t.pump_until(UI_WAIT, |a| a.confirming_sweep()));
            let screen = t.render();
            assert!(
                screen.contains(summary) && screen.contains("[ Cancel ]    Delete"),
                "{screen}"
            );
            assert_eq!(screen.matches(WARNING).count(), 1);
            assert_eq!(paths.each_ref().map(|p| identity(p)), before);
            assert_eq!(t.app().generation, generation);
            if cancel {
                t.key(KeyCode::Enter);
                assert!(t.settle());
            }
        }

        confirm(&mut t);
        assert!(t.pump_until(UI_WAIT, |a| a.sweep_refreshed()));
        assert!(t.settle());
        let r = t.app().sweep_receipt();
        assert_eq!(r.stopped, None);
        assert_eq!(r.request.order(), &order[..count]);
        assert_eq!(
            r.counts(),
            Counts {
                removed: count,
                ..Counts::default()
            }
        );
        assert_eq!(r.attempts().len(), count);
        assert!(t.app().selection.set.is_empty());
        let fresh = t.app().result().unwrap();
        assert_ne!(fresh.identity(), original.identity());

        for (i, p) in paths.iter().enumerate() {
            assert_eq!(
                fresh
                    .entry_points()
                    .find(p.as_os_str().as_bytes())
                    .is_none(),
                i < count
            );
            if i < count {
                assert_eq!(
                    fs::symlink_metadata(p).unwrap_err().kind(),
                    std::io::ErrorKind::NotFound
                );
            } else {
                assert_eq!(identity(p), before[i]);
            }
        }

        assert_eq!(fs::read(&paths[7]).unwrap(), b"original");
        replay(&mut t);
        assert_eq!(t.app().generation, generation + 1);
        println!(
            "{summary}, Cancel intact, {count} calls confirmed in order, sentinel intact, one refresh, replay identical"
        );
    }
}

pub(super) fn remaining(
    base: &Path,
    explore: impl FnOnce(&Path) -> crate::tui::Harness,
    socket: impl FnOnce(&Path),
) {
    let tmp = tempfile::tempdir_in(base).unwrap();
    let home = tmp.path();
    let blocked = home.join("git-shadow");
    let nested = blocked.join("nested");
    let kept = nested.join("socket");
    let pipe = nested.join("pipe");
    let hidden = blocked.join(".hidden");
    let other = home.join("git-shadow-copy");
    let target = other.join("output");
    let channel = other.join("channel");
    let sentinel = home.join("unselected");
    fs::create_dir_all(&nested).unwrap();
    fs::create_dir(&other).unwrap();
    socket(&kept);
    fifo(&pipe);
    fifo(&channel);

    for p in [&hidden, &target, &sentinel] {
        fs::write(p, b"original").unwrap();
    }

    let survivors = [&blocked, &nested, &kept, &sentinel];
    let original = survivors.map(|p| identity(p));
    let mut t = explore(home);
    t.resize(190, 36);
    let before = t.app().result().unwrap().clone();
    let generation = t.app().generation;
    // Roots use byte order: the '-' in git-shadow-copy precedes '/'.
    let removals = [&channel, &target, &other, &hidden, &pipe];
    let order = removals.map(|p| {
        before
            .entry_points()
            .find(p.as_os_str().as_bytes())
            .unwrap()
    });

    for p in [&blocked, &nested, &hidden, &other] {
        mark(&mut t, p);
    }

    t.chars("W");
    assert!(t.pump_until(UI_WAIT, |a| a.sweep_blocked()));
    let screen = t.render();
    assert!(
        screen.contains("4 selected · 3 to review") && screen.contains("nested/socket"),
        "{screen}"
    );
    t.chars("s");
    assert!(t.pump_until(UI_WAIT, |a| a.confirming_sweep()));
    let screen = t.render();
    assert!(
        screen.contains("5 entries · 3 roots · 2 named pipes")
            && screen.contains(WARNING)
            && screen.contains("Skipped groups")
            && screen.contains("Kept parent")
            && screen.contains("git-shadow/.hidden")
            && screen.contains("git-shadow/nested/pipe"),
        "{screen}"
    );
    assert_eq!(fs::read(&target).unwrap(), b"original");
    confirm(&mut t);
    assert!(t.pump_until(UI_WAIT, |a| a.sweep_refreshed()));
    assert!(t.settle());
    let screen = t.render();
    assert!(
        screen.contains("5 confirmed removed")
            && screen.contains("git-shadow-copy/output")
            && screen.contains("git-shadow-copy/channel")
            && screen.contains("Skipped groups")
            && screen.contains("Kept parent")
            && screen.contains("nested/socket"),
        "{screen}"
    );
    let r = t.app().sweep_receipt();
    assert_eq!(r.request.order(), order);
    assert_eq!(r.request.roots(), [order[2], order[3], order[4]]);
    assert_eq!(r.attempts().len(), 5);
    assert_eq!(
        r.counts(),
        Counts {
            removed: 5,
            ..Counts::default()
        }
    );

    for p in removals {
        assert_eq!(
            fs::symlink_metadata(p).unwrap_err().kind(),
            std::io::ErrorKind::NotFound
        );
    }

    assert_eq!(original, survivors.map(|p| identity(p)));
    assert!(fs::symlink_metadata(&kept).unwrap().file_type().is_socket());
    assert_eq!(fs::read(&sentinel).unwrap(), b"original");

    assert_ne!(t.app().result().unwrap().identity(), before.identity());
    assert_eq!(t.app().generation, generation + 1);
    assert!(t.app().selection.set.is_empty());
    replay(&mut t);
    assert!(t.render().contains("Skipped groups"));
}

pub(super) fn bindings(
    base: &Path,
    load: impl Fn(&[&Path]) -> Arc<ScanResult>,
    socket: impl Fn(&Path),
) {
    roots_and_links(base, &load);
    denied_link(base, &load);
    before_binding(base, load, socket);
}

fn roots_and_links(base: &Path, load: impl Fn(&[&Path]) -> Arc<ScanResult>) {
    let tmp = tempfile::tempdir_in(base).unwrap();
    let home = tmp.path();
    let direct = home.join("direct");
    fifo(&direct);
    let root = load(&[&direct]);
    success(home, request(&root, &[&direct]).unwrap());
    assert!(!direct.try_exists().unwrap());

    let left = home.join("left");
    let right = home.join("right");
    fifo(&left);
    fs::hard_link(&left, &right).unwrap();
    let both = load(&[home, &right, &left]);

    for p in [&left, &right] {
        let root = both.roots().iter().find(|r| r.requested == *p).unwrap();
        assert_eq!(both.node(root.node.unwrap()).path(), *p);
    }

    let id = identity(&left);
    let root = load(&[&right]);
    success(home, request(&root, &[&right]).unwrap());
    assert_eq!(identity(&left), id);
    assert_eq!(fs::symlink_metadata(&left).unwrap().nlink(), 1);
    assert!(!right.try_exists().unwrap());

    // A different spelling is not a substitute, even if the volume
    // resolves the old spelling to this same multiply linked inode.
    fs::hard_link(&left, &right).unwrap();
    let root = load(&[&right]);
    let req = request(&root, &[&right]).unwrap();
    let renamed = home.join("Right");
    // A single case-only rename to a name resolving to the same inode
    // may be a no-op. Move through an unused name and check raw entries.
    let intermediate = home.join("moved");
    fs::rename(&right, &intermediate).unwrap();
    fs::rename(&intermediate, &renamed).unwrap();
    let names: Vec<_> = fs::read_dir(home)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert!(!names.contains(&right) && names.contains(&renamed));

    let report = dispatch(home, req, &CancelToken::new(), |_| {});
    assert!(report.attempts().is_empty());
    assert_eq!(identity(&renamed), id);
    assert_eq!(identity(&left), id);
    assert_eq!(fs::symlink_metadata(&left).unwrap().nlink(), 2);

    success(home, request(&load(&[home]), &[&left]).unwrap());
    assert_eq!(identity(&renamed), id);
    assert_eq!(fs::symlink_metadata(&renamed).unwrap().nlink(), 1);
    success(home, request(&load(&[&renamed]), &[&renamed]).unwrap());
}

fn denied_link(base: &Path, load: impl Fn(&[&Path]) -> Arc<ScanResult>) {
    let tmp = tempfile::tempdir_in(base).unwrap();
    let home = tmp.path();

    // Denial on the middle name must corroborate the same pipe. Removing
    // its other names legitimately changes both link count and ctime.
    let first = home.join("a");
    let locked = home.join("locked");
    let survivor = locked.join("pipe");
    let last = home.join("z");
    fs::create_dir(&locked).unwrap();
    fifo(&survivor);
    fs::hard_link(&survivor, &first).unwrap();
    fs::hard_link(&survivor, &last).unwrap();
    let before = identity(&survivor);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o575)).unwrap();
    let scan = load(&[home, &survivor]);
    let req = request(&scan, &[&first, &survivor, &last]).unwrap();
    let r = dispatch(home, req, &CancelToken::new(), |_| {});
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(r.stopped, None);
    assert_eq!(r.attempts().len(), 3);
    assert_eq!(r.counts().removed, 2);
    let denied = r.attempts()[1];
    assert!(matches!(denied.call, Err(libc::EACCES | libc::EPERM)));
    assert_eq!(denied.observed, Observation::VerifiedRemains);
    assert_eq!(denied.uncertainty, None);
    assert!(!first.try_exists().unwrap() && !last.try_exists().unwrap());
    assert_eq!(identity(&survivor), before);
    let meta = fs::symlink_metadata(&survivor).unwrap();
    assert!(meta.file_type().is_fifo());
    assert_eq!(meta.nlink(), 1);

    // Return a synthetic denial, but substitute the name before
    // corroboration. This cannot be reported as a verified survivor.
    let scan = load(&[home]);
    let req = request(&scan, &[&survivor]).unwrap();
    let mut native = Native::fixture(home.to_owned()).unwrap();
    let a = native.fixture_return(&scan, scan.node(req.order()[0]), Err(libc::EACCES), || {
        fs::rename(&survivor, &first).unwrap();
        fifo(&survivor);
    });
    assert_eq!(a.observed, Observation::Changed);
    assert_eq!(a.uncertainty, Some(Error::Uncertain));
    assert_eq!(identity(&first), before);
    assert_ne!(identity(&survivor), before);
}

fn before_binding(base: &Path, load: impl Fn(&[&Path]) -> Arc<ScanResult>, socket: impl Fn(&Path)) {
    for change in ["fifo", "file", "symlink", "socket", "ancestor", "cancel"] {
        let tmp = tempfile::tempdir_in(base).unwrap();
        let home = tmp.path();
        let earlier = home.join("a");
        let outer = home.join("b/outer");
        let parent = outer.join("parent");
        let name = parent.join("channel");
        let saved = home.join("b/saved");
        let later = home.join("z");
        fs::create_dir_all(&parent).unwrap();
        fs::write(&earlier, b"first").unwrap();
        fifo(&name);
        fs::write(&later, b"last").unwrap();
        let original = identity(&name);
        let scan = load(&[home]);
        let req = request(&scan, &[&earlier, &name, &later]).unwrap();
        let order = req.order().to_vec();
        let token = CancelToken::new();
        let mut at_gate = None;

        // The synchronous callback runs after the prefix and before the
        // next binding. No scheduling assumptions or racing system calls.
        let report = dispatch(home, req, &token, |p| {
            if p.phase != Phase::Removing || p.current != Some(order[1]) {
                return;
            }

            assert_eq!(p.counts.removed, 1);
            assert!(at_gate.is_none());

            if change == "cancel" {
                token.cancel();
            } else if change == "ancestor" {
                fs::rename(&outer, &saved).unwrap();
                fs::create_dir(&outer).unwrap();
                fs::rename(saved.join("parent"), &parent).unwrap();
            } else {
                fs::rename(&name, &saved).unwrap();

                match change {
                    "fifo" => fifo(&name),
                    "file" => fs::write(&name, b"replacement").unwrap(),
                    "symlink" => symlink(&later, &name).unwrap(),
                    "socket" => socket(&name),
                    _ => unreachable!(),
                }

                assert_ne!(identity(&name), original);
                assert_eq!(identity(&saved), original);
            }

            at_gate = Some(identity(&name));
        });

        let reason = if change == "cancel" {
            Error::Cancelled
        } else {
            Error::Changed
        };

        assert_eq!(
            report.stopped.map(|s| s.1.error),
            Some(reason),
            "{change}: {report:?}"
        );
        assert_eq!(report.attempts().len(), 1);
        assert_eq!(report.counts().removed, 1);
        assert_eq!(report.unattempted(), &order[1..]);
        assert!(!earlier.try_exists().unwrap());
        assert_eq!(Some(identity(&name)), at_gate);
        assert_eq!(fs::read(&later).unwrap(), b"last");
    }
}
