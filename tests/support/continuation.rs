//! Included only by the two confined native test modules. Each supervisor
//! checks its write boundary before we construct a disposable tree.

use super::*;
use crate::denial_tree::{identity, tree};
use ratatui::crossterm::event::KeyCode;

pub(super) fn interactive(base: &Path, explore: impl FnOnce(&Path) -> crate::tui::Harness) {
    use Status::{Denied, Kept, Removed, Skipped};

    let tmp = tempfile::tempdir_in(base).unwrap();
    let home = tmp.path();
    let paths = tree(home);
    let before = paths.each_ref().map(|p| identity(p));
    let mut t = explore(home);
    t.resize(220, 44);
    let original = t.app().result().unwrap().clone();
    let order = paths.each_ref().map(|p| {
        original
            .entry_points()
            .find(p.as_os_str().as_bytes())
            .unwrap()
    });

    for index in [7, 9] {
        mark(&mut t, &paths[index]);
    }

    t.chars("W");
    assert!(t.pump_until(UI_WAIT, |a| a.confirming_sweep()));
    let frame = t.render();
    assert!(frame.contains("10 entries · 2 roots"), "{frame}");
    confirm(&mut t);
    assert!(t.pump_until(UI_WAIT, |a| a.sweep_refreshed()));
    assert!(t.settle());

    let r = t.app().sweep_receipt();
    assert_eq!(r.stopped, None, "{r:?}");
    assert_eq!(r.request.order(), order);
    assert_eq!(
        r.counts(),
        Counts {
            removed: 5,
            failed: 1,
            skipped: 1,
            kept: 3,
            uncertain: 0,
            unattempted: 0
        }
    );
    let results = [
        Removed, Denied, Skipped, Kept, Removed, Kept, Removed, Kept, Removed, Removed,
    ];
    assert_eq!(
        r.entries().map(|(_, o)| o.status()).collect::<Vec<_>>(),
        results
    );
    let calls = r
        .entries()
        .filter_map(|(id, o)| matches!(o, Outcome::Attempted(_)).then_some(id))
        .collect::<Vec<_>>();
    assert_eq!(calls, [0, 1, 4, 6, 8, 9].map(|i| order[i]));
    let denied = r.attempts()[1];
    assert!(matches!(denied.call, Err(libc::EACCES | libc::EPERM)));
    assert_eq!(denied.observed, Observation::VerifiedRemains);
    assert_eq!(denied.uncertainty, None);

    let fresh = t.app().result().unwrap();
    assert_ne!(original.identity(), fresh.identity());

    for (i, path) in paths.iter().enumerate() {
        let live = fresh.entry_points().find(path.as_os_str().as_bytes());
        if results[i] == Removed {
            assert!(!path.try_exists().unwrap());
            assert!(live.is_none());
        } else {
            assert_eq!(identity(path), before[i]);
            assert_eq!(
                fresh.node(live.unwrap()).object_id(),
                original.node(order[i]).object_id()
            );
        }
    }

    for i in [1, 2] {
        assert_eq!(fs::read(&paths[i]).unwrap(), [i as u8]);
    }

    assert_eq!(fs::metadata(&paths[3]).unwrap().mode() & 0o777, 0o575);
    let build = fresh
        .entry_points()
        .find(paths[7].as_os_str().as_bytes())
        .unwrap();
    assert_eq!(t.app().selection.set, [build].into());
    let first = t.render();

    let why = if denied.call == Err(libc::EACCES) {
        "Permission denied (EACCES)"
    } else {
        "Operation not permitted (EPERM)"
    };

    for text in [
        "Partially completed",
        "5 confirmed removed · 1 failed call · 1 skipped · 3 kept · 0 uncertain · 0 unattempted",
        "locked/a",
        why,
    ] {
        assert!(first.contains(text), "{text}\n{first}");
    }

    t.key(KeyCode::Esc);
    assert!(t.render().contains("1 kept · 0 dropped"));
    t.chars("V");
    // The replay footer returns to the current view. The entire receipt,
    // including all ten rows above the footer, must be identical.
    let replay = t.render();
    assert!(replay.contains("Enter/Esc back"));
    assert_eq!(replay.split("\n\n").next(), first.split("\n\n").next());
    assert_eq!(t.app().selection.set, [build].into());
    println!(
        "10 reviewed, calls [1, 2, 5, 7, 9, 10], {why}, 5 removed, 1 skipped, 3 kept, only build marked, replay identical"
    );

    // Restore owner write permission for the supervisor's fixture teardown.
    fs::set_permissions(&paths[3], fs::Permissions::from_mode(0o755)).unwrap();
}

fn postchecks(base: &Path, load: &impl Fn(&Path) -> Arc<ScanResult>) {
    for (fault, reason) in [
        ("entry", Error::Changed),
        ("parent stamp", Error::Changed),
        ("home", Error::Protected),
    ] {
        let tmp = tempfile::tempdir_in(base).unwrap();
        let root = tmp.path();
        let account = root.join("account");
        let parent = root.join("parent");
        let file = parent.join("file");
        fs::create_dir(&account).unwrap();
        fs::create_dir(&parent).unwrap();
        fs::write(&file, b"before").unwrap();
        let scan = load(root);
        let req = request(&scan, &[&file]).unwrap();
        let mut native = Native::fixture(account.clone()).unwrap();

        // Invalidate one fact before the adapter can corroborate a denial.
        let denied = Err(libc::EACCES);
        let attempt =
            native.fixture_return(&scan, scan.node(req.order[0]), denied, || match fault {
                "entry" => fs::write(&file, b"changed").unwrap(),
                "parent stamp" => fs::File::open(&parent)
                    .unwrap()
                    .set_modified(std::time::UNIX_EPOCH)
                    .unwrap(),
                "home" => {
                    fs::rename(&account, root.join("original")).unwrap();
                    fs::create_dir(&account).unwrap();
                }
                _ => unreachable!(),
            });
        assert_eq!(attempt.uncertainty, Some(reason), "{fault}");
        assert_eq!(
            Outcome::Attempted(attempt).status(),
            Status::FailedUncertain
        );
        assert!(file.is_file());
    }
}

// Another process can fill a folder after its last emptiness check. The
// call then fails and the reviewed folder is still there: a known outcome.
// Only a different object at the name leaves the effect unknown.
fn refused_folders(base: &Path, load: &impl Fn(&Path) -> Arc<ScanResult>) {
    for (fault, observed, status) in [
        ("late child", Observation::Remains, Status::Failed),
        ("replaced", Observation::Changed, Status::FailedUncertain),
    ] {
        let tmp = tempfile::tempdir_in(base).unwrap();
        let root = tmp.path();
        let folder = root.join("folder");
        fs::create_dir(&folder).unwrap();
        let scan = load(root);
        let req = request(&scan, &[&folder]).unwrap();
        let mut native = Native::fixture(root.to_owned()).unwrap();
        native
            .inspect_directory(
                &scan,
                scan.node(req.order[0]),
                BindingCheck::Enter,
                &CancelToken::new(),
            )
            .unwrap();
        let refused = Err(libc::ENOTEMPTY);
        let attempt = native.fixture_return(&scan, scan.node(req.order[0]), refused, || {
            if fault == "replaced" {
                fs::rename(&folder, root.join("original")).unwrap();
                fs::create_dir(&folder).unwrap();
            }

            fs::write(folder.join("late"), b"late").unwrap();
        });
        assert_eq!(attempt.observed, observed, "{fault}");
        assert_eq!(attempt.uncertainty.is_none(), status == Status::Failed);
        assert_eq!(Outcome::Attempted(attempt).status(), status);
        assert_eq!(fs::read(folder.join("late")).unwrap(), b"late");
    }
}

// Install real changes at deterministic boundaries, outside the adapter.
// A denial must not bypass the ordinary cancellation and drift checks.
pub(super) fn boundaries(base: &Path, load: impl Fn(&Path) -> Arc<ScanResult>) {
    postchecks(base, &load);
    refused_folders(base, &load);

    for fault in ["cancel", "new child", "changed entry", "replacement"] {
        let tmp = tempfile::tempdir_in(base).unwrap();
        let home = tmp.path();
        let paths = tree(home);
        let req = request(&load(home), &[&paths[7], &paths[9]]).unwrap();
        let order = req.order.clone();
        let token = CancelToken::new();
        let mut injected = false;
        let r = dispatch(home, req, &token, |p| {
            if p.phase != Phase::Removing || p.counts.failed == 0 || injected {
                return;
            }

            injected = true;
            assert_eq!(p.current, Some(order[2]));
            match fault {
                "cancel" => token.cancel(),
                "new child" => fs::write(paths[5].join("new"), b"new").unwrap(),
                "changed entry" => fs::write(&paths[4], b"changed").unwrap(),
                "replacement" => {
                    fs::rename(&paths[4], home.join("original")).unwrap();
                    fs::write(&paths[4], [4]).unwrap();
                }
                _ => unreachable!(),
            }
        });
        fs::set_permissions(&paths[3], fs::Permissions::from_mode(0o755)).unwrap();
        assert!(injected);

        let (index, reason) = match fault {
            "cancel" => (2, Error::Cancelled),
            "changed entry" => (4, Error::Changed),
            _ => (3, Error::Changed),
        };

        let (id, stop) = r.stopped.unwrap();
        assert_eq!((id, stop.error), (Some(order[index]), reason), "{fault}");
        assert_eq!(r.unattempted(), &order[index..]);
        assert_eq!(
            (r.counts().removed, r.counts().failed, r.attempts().len()),
            (1, 1, 2)
        );
        assert_eq!(r.outcome(1).status(), Status::Denied);
        assert!(!paths[0].try_exists().unwrap());
        for path in &paths[1..] {
            assert!(path.try_exists().unwrap());
        }
    }

    // A confirmed unlink updates link accounting, the failed one does
    // not. The third name must pass the normal link count check.
    let tmp = tempfile::tempdir_in(base).unwrap();
    let home = tmp.path();
    let build = home.join("build");
    let locked = build.join("locked");
    fs::create_dir_all(&locked).unwrap();
    let kept = locked.join("link");
    fs::write(&kept, b"shared").unwrap();
    let original = identity(&kept);

    for name in ["a", "z"] {
        fs::hard_link(&kept, build.join(name)).unwrap();
    }

    fs::set_permissions(&locked, fs::Permissions::from_mode(0o575)).unwrap();
    let req = request(&load(home), &[&build, &kept]).unwrap();
    let r = dispatch(home, req, &CancelToken::new(), |_| {});
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(r.stopped, None);
    assert_eq!(
        r.counts(),
        Counts {
            removed: 2,
            failed: 1,
            kept: 2,
            ..Counts::default()
        }
    );
    assert_eq!(identity(&kept), original);
    assert_eq!(fs::metadata(&kept).unwrap().nlink(), 1);
    assert_eq!(fs::read(&kept).unwrap(), b"shared");

    for name in ["a", "z"] {
        assert!(!build.join(name).try_exists().unwrap());
    }

    // A denied empty-directory removal skips a following sibling inside
    // the containing folder. Another denied branch is handled independently.
    let empty = locked.join("empty");
    let second = build.join("second");
    fs::create_dir(&empty).unwrap();
    fs::create_dir(&second).unwrap();
    fs::write(second.join("a"), b"second").unwrap();
    fs::write(build.join("z"), b"last").unwrap();

    for dir in [&locked, &second] {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o575)).unwrap();
    }

    let req = request(&load(home), &[&build]).unwrap();
    let r = dispatch(home, req, &CancelToken::new(), |_| {});
    assert_eq!(r.stopped, None);
    assert_eq!(
        r.counts(),
        Counts {
            removed: 1,
            failed: 2,
            skipped: 1,
            kept: 3,
            ..Counts::default()
        }
    );
    assert!(empty.is_dir() && kept.is_file());
    assert_eq!(fs::read(second.join("a")).unwrap(), b"second");
    assert!(!build.join("z").try_exists().unwrap());

    // Direct marks with the very same parent are two independent roots.
    let req = request(&load(home), &[&empty, &kept]).unwrap();
    let r = dispatch(home, req, &CancelToken::new(), |_| {});

    for dir in [&locked, &second] {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o755)).unwrap();
    }

    assert_eq!(r.stopped, None);
    assert_eq!(
        r.counts(),
        Counts {
            failed: 2,
            ..Counts::default()
        }
    );
    assert!(r.entries().all(|(_, o)| o.status() == Status::Denied));
    assert!(empty.is_dir());
    assert_eq!(identity(&kept), original);
}
