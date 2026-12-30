//! Run the actual executor only inside a child with an independently tested
//! write boundary. Neither supervisor nor child accepts a target argument.
#![allow(clippy::disallowed_methods)]
use super::*;
use crate::platform::darwin::{
    Backend as Reader, Darwin,
    removal::{Native, fifo},
};
use crate::scanner::{Engine, ScanOptions};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::PathBuf;
use std::process::Command;

const PROFILE: &str = r#"
(version 1)
(deny default)
(import "dyld-support.sb")
(allow process-exec (literal (param "TEST")))
(allow sysctl-read file-read-metadata file-map-executable)
(allow file-read* (subpath "/System/Library") (subpath "/usr/lib")
 (literal (param "TEST") "/" "/private" "/private/tmp" "/dev/null" "/dev/random" "/dev/urandom")
 (subpath "/dev/fd") (subpath (param "LAB")))
(allow file-read* (regex #"^/.*/lib/rustlib/aarch64-apple-darwin/lib/librustc-nightly_rt[.]asan[.]dylib$"))
(allow file-write* (subpath (param "WRITABLE")))
"#;

fn supervise(name: &str, body: fn(&Path)) {
    supervise_with(name, |_| {}, body);
}

// The child has no socket creation entitlement. The supervisor can leave
// closed socket names inside the disposable grant before confinement.
fn sockets(writable: &Path) {
    for reader in [Reader::Bulk, Reader::Fstatat] {
        let name = writable.join(format!("{reader:?}.socket"));
        drop(std::os::unix::net::UnixListener::bind(name).unwrap());
    }
}

fn place_socket(reader: Reader, path: &Path) {
    fs::rename(format!("{reader:?}.socket"), path).unwrap();
}

fn supervise_with(name: &str, setup: fn(&Path), body: fn(&Path)) {
    if std::env::var_os("SWEEP_FIXTURE_CHILD").is_some() {
        let wd = std::env::current_dir().unwrap();
        assert_eq!(wd.file_name().unwrap(), "writable");
        let lab = wd.parent().unwrap();
        assert_eq!(lab.parent().unwrap(), Path::new("/private/tmp"));
        assert!(
            lab.file_name()
                .unwrap()
                .as_bytes()
                .starts_with(b"sweep-execution-")
        );
        // The first probe is outside the grant, under the same disposable parent.
        let denied = tempfile::tempfile_in(lab).unwrap_err();
        assert_eq!(denied.kind(), std::io::ErrorKind::PermissionDenied);
        let owned = tempfile::tempdir_in(&wd).unwrap();
        assert_eq!(fs::canonicalize(owned.path()).unwrap(), owned.path());
        body(owned.path());
        println!("confined fixture completed");
        return;
    }
    let lab = tempfile::Builder::new()
        .prefix("sweep-execution-")
        .tempdir_in("/private/tmp")
        .unwrap();
    let wd = lab.path().join("writable");
    fs::create_dir(&wd).unwrap();
    setup(&wd);
    let control = lab.path().join("outside");
    fs::write(&control, b"untouched").unwrap();
    let original = fs::symlink_metadata(&control).unwrap();
    let exe = std::env::current_exe().unwrap();
    let output = Command::new("/usr/bin/sandbox-exec")
        .env_clear()
        .env("HOME", &wd)
        .env("TMPDIR", &wd)
        .env("SWEEP_FIXTURE_CHILD", "1")
        .current_dir(&wd)
        .args([
            "-D",
            &format!("LAB={}", lab.path().display()),
            "-D",
            &format!("WRITABLE={}", wd.display()),
            "-D",
            &format!("TEST={}", exe.display()),
            "-p",
            PROFILE,
        ])
        .arg(exe)
        .args([
            "--exact",
            name,
            "--include-ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .output()
        .unwrap();
    assert_eq!(
        fs::symlink_metadata(&control).unwrap().ino(),
        original.ino()
    );
    assert_eq!(fs::read(control).unwrap(), b"untouched");
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
    .replace(lab.path().to_str().unwrap(), "<lab>");
    assert!(
        output.status.success() && log.contains("confined fixture completed"),
        "{log}"
    );
    println!("{log}");
}

fn scan(paths: &[&Path], reader: Reader, workers: usize) -> Arc<ScanResult> {
    let roots = paths.iter().map(|p| p.to_path_buf()).collect();
    Arc::new(
        Engine::new(Darwin::new(reader), workers)
            .scan(&ScanOptions::new(roots), &CancelToken::new(), None)
            .unwrap(),
    )
}

fn request(scan: &Arc<ScanResult>, paths: &[&Path]) -> Result<Request, Error> {
    let entries = scan.entry_points();
    let ids = paths
        .iter()
        .map(|p| entries.find(p.as_os_str().as_bytes()).unwrap())
        .collect();
    Request::prepare(
        scan.clone(),
        Selection::capture(scan, 1, &ids),
        Protection::Darwin,
        &CancelToken::new(),
    )
}

fn dispatch(
    home: &Path,
    req: Request,
    token: &CancelToken,
    progress: impl FnMut(Progress),
) -> Report {
    let selected = Selection::capture(&req.scan, 1, &req.selected.ids);
    let mut native = Native::fixture(home.to_owned()).unwrap();
    run(
        AuthorizedRequest::fixture(req),
        &selected,
        &mut native,
        token,
        progress,
    )
}

fn success(home: &Path, req: Request) {
    let count = req.order.len();
    let r = dispatch(home, req, &CancelToken::new(), |_| {});
    if let Some((id, reason)) = r.stopped {
        panic!(
            "stopped at {:?} {reason:?} after {} of {count} attempts",
            id.map(|i| r.request.scan.node(i).name().to_owned()),
            r.attempts().len()
        );
    }

    assert_eq!(r.counts().removed, count);
    assert!(r.unattempted().is_empty());
}

#[test]
fn native_removal() {
    supervise("execute::fixtures::native_removal", |base| {
        for reader in [Reader::Bulk, Reader::Fstatat] {
            let tmp = tempfile::tempdir_in(base).unwrap();
            let home = tmp.path();
            let single = home.join("file");
            fs::write(&single, b"x").unwrap();
            success(
                home,
                request(&scan(&[&single], reader, 1), &[&single]).unwrap(),
            );
            assert!(!single.try_exists().unwrap());

            let a = home.join("a");
            let b = home.join("b");
            let keep = home.join("keep");
            let other = home.join("other");
            fs::write(&keep, b"survivor").unwrap();
            fs::write(&other, b"sibling").unwrap();
            let before = fs::symlink_metadata(&keep).unwrap();
            fs::hard_link(&keep, &a).unwrap();
            fs::hard_link(&keep, &b).unwrap();
            let tree = home.join("Downloads");
            let dir = tree.join("work/nested");
            let empty = home.join("empty");
            fs::create_dir_all(&dir).unwrap();
            fs::create_dir(&empty).unwrap();
            fs::write(dir.join(".hidden"), b"x").unwrap();
            fs::write(dir.join("._hidden"), b"reviewed").unwrap();
            fs::write(dir.join("café"), b"x").unwrap();
            let link = home.join("link");
            symlink(&keep, &link).unwrap();
            symlink(&other, dir.join("external")).unwrap();
            symlink("absent", dir.join("dangling")).unwrap();
            let selected = [a.as_path(), &b, &link, &empty, &dir, &tree];
            let req = request(&scan(&[home, &tree, &dir], reader, 3), &selected).unwrap();
            assert_eq!(req.roots.len(), 5);
            success(home, req);
            for p in selected {
                assert_eq!(
                    fs::symlink_metadata(p).unwrap_err().kind(),
                    std::io::ErrorKind::NotFound
                );
            }
            assert_eq!(fs::read_dir(home).unwrap().count(), 2);
            let after = fs::symlink_metadata(&keep).unwrap();
            assert_eq!(
                (before.dev(), before.ino(), 1),
                (after.dev(), after.ino(), after.nlink())
            );
            assert_eq!(fs::read(keep).unwrap(), b"survivor");
            assert_eq!(fs::read(other).unwrap(), b"sibling");
        }
    });
}

#[test]
fn verified_epoch_files_and_replaced_identity() {
    supervise(
        "execute::fixtures::verified_epoch_files_and_replaced_identity",
        |base| {
            // APFS backdates creation when setting an earlier mtime. Require the
            // actual observed pair rather than assuming this fixture worked.
            let create = |path: &Path| {
                let file = fs::File::create_new(path).unwrap();
                file.set_modified(std::time::UNIX_EPOCH).unwrap();
                let m = file.metadata().unwrap();
                assert_eq!(m.modified().unwrap(), std::time::UNIX_EPOCH);
                assert_eq!(m.created().unwrap(), std::time::UNIX_EPOCH);
                m.ino()
            };
            for reader in [Reader::Bulk, Reader::Fstatat] {
                let tmp = tempfile::tempdir_in(base).unwrap();
                let home = tmp.path();
                let tree = home.join("archive");
                fs::create_dir(&tree).unwrap();
                for i in 0..48 {
                    create(&tree.join(format!("file-{i}")));
                }
                let s = scan(&[home], reader, 2);
                let req = request(&s, &[&tree]).unwrap();
                assert_eq!(req.order.len(), 49);
                for &id in &req.order[..48] {
                    let n = s.node(id);
                    assert!(n.epoch_birth() && n.object_id().unwrap().weak());
                    assert_eq!((n.mtime_ns(), n.btime_ns()), (0, 0));
                }
                success(home, req);
                assert!(!tree.try_exists().unwrap());

                // Only earlier confirmed unlinks may account for a lower
                // link count and a changed ctime at another epoch name.
                let keep = home.join("keep");
                let ino = create(&keep);
                let a = home.join("a");
                let b = home.join("b");
                fs::hard_link(&keep, &a).unwrap();
                fs::hard_link(&keep, &b).unwrap();
                success(home, request(&scan(&[home], reader, 2), &[&a, &b]).unwrap());
                let survivor = fs::symlink_metadata(&keep).unwrap();
                assert_eq!((survivor.ino(), survivor.nlink()), (ino, 1));
                assert!(!a.try_exists().unwrap() && !b.try_exists().unwrap());

                let file = home.join("direct");
                let original = create(&file);
                let s = scan(&[&file], reader, 1);
                let req = request(&s, &[&file]).unwrap();
                fs::rename(&file, home.join("saved")).unwrap();
                let replacement = create(&file);
                assert_ne!(original, replacement);
                let report = dispatch(home, req, &CancelToken::new(), |_| {});
                assert_eq!(report.stopped.unwrap().1.error, Error::Changed);
                assert_eq!(report.unattempted().len(), 1);
                assert_eq!(fs::symlink_metadata(&file).unwrap().ino(), replacement);
                success(home, request(&scan(&[&file], reader, 1), &[&file]).unwrap());
            }
        },
    );
}

#[test]
fn verified_epoch_directories_and_enclosing_chain() {
    supervise(
        "execute::fixtures::verified_epoch_directories_and_enclosing_chain",
        |base| {
            for reader in [Reader::Bulk, Reader::Fstatat] {
                println!("{reader:?}");
                let tmp = tempfile::tempdir_in(base).unwrap();
                let home = tmp.path();
                let tree = home.join("ordinary");
                let parent = tree.join("parent");
                let empty = parent.join("empty");
                let mixed = parent.join("mixed");
                let leaf = mixed.join("leaf");
                let keep = home.join("keep");
                fs::create_dir_all(&empty).unwrap();
                fs::create_dir(&mixed).unwrap();
                fs::write(&leaf, b"nested").unwrap();
                fs::write(parent.join("file"), b"ordinary").unwrap();
                fs::write(&keep, b"outside selection").unwrap();
                let original = fs::symlink_metadata(&keep).unwrap();
                epoch_dir(&empty, false);
                epoch_dir(&parent, true);
                let s = scan(&[home], reader, 2);
                let req = request(&s, &[&tree]).unwrap();
                assert_eq!(req.order.len(), 6);
                assert_eq!(
                    req.order
                        .iter()
                        .filter(|&&id| s.node(id).epoch_birth())
                        .count(),
                    2
                );
                success(home, req);
                assert!(!tree.try_exists().unwrap());

                // This time the parent is the scan root. The first two
                // confirmed removals advance its stamp. It is then a higher
                // ancestor of a third selection, without itself being marked.
                fs::create_dir_all(&mixed).unwrap();
                fs::write(&leaf, b"selected").unwrap();
                let a = parent.join("a");
                let b = parent.join("b");
                let sibling = parent.join("survivor");
                fs::write(&a, b"a").unwrap();
                fs::write(&b, b"b").unwrap();
                fs::write(&sibling, b"unselected").unwrap();
                let before = fs::symlink_metadata(&sibling).unwrap();
                epoch_dir(&mixed, true);
                epoch_dir(&parent, false);
                // A direct file scan retains only its parent's weak allocation
                // identity. No evidence may be borrowed from another scan.
                let outside = scan(&[&a], reader, 1);
                assert_eq!(request(&outside, &[&a]).unwrap_err(), Error::Incomplete);
                let s = scan(&[&parent], reader, 2);
                let root = s.node(s.trees()[0]);
                assert!(root.epoch_birth() && root.object_id().unwrap().weak());
                success(home, request(&s, &[&a, &b, &leaf]).unwrap());
                assert!(
                    !a.try_exists().unwrap()
                        && !b.try_exists().unwrap()
                        && !leaf.try_exists().unwrap()
                );
                assert_eq!(fs::symlink_metadata(&sibling).unwrap().ino(), before.ino());
                assert_eq!(fs::read(&sibling).unwrap(), b"unselected");
                assert!(mixed.is_dir());

                // Select the nonempty epoch directory as a direct root.
                let s = scan(&[&parent], reader, 1);
                let root = s.node(s.trees()[0]);
                assert!(root.epoch_birth() && root.mtime_ns() != 0);
                success(home, request(&s, &[&parent]).unwrap());
                assert!(!parent.try_exists().unwrap());
                assert_eq!(fs::symlink_metadata(&keep).unwrap().ino(), original.ino());
                assert_eq!(fs::read(&keep).unwrap(), b"outside selection");
            }
        },
    );
}

// Fixture setup only. Check what APFS actually returned after backdating,
// including when the modification time has subsequently advanced.
fn epoch_dir(path: &Path, later: bool) {
    use std::time::{Duration, UNIX_EPOCH};
    let dir = fs::File::open(path).unwrap();
    dir.set_modified(UNIX_EPOCH).unwrap();
    let mtime = if later {
        dir.set_modified(UNIX_EPOCH + Duration::from_secs(42))
            .unwrap();
        42_000_000_000
    } else {
        0
    };
    assert_eq!(dir.metadata().unwrap().created().unwrap(), UNIX_EPOCH);
    crate::platform::darwin::removal::assert_directory_epoch(path, mtime);
}

#[test]
fn epoch_directory_drift_stops_at_the_reviewed_prefix() {
    supervise(
        "execute::fixtures::epoch_directory_drift_stops_at_the_reviewed_prefix",
        |base| {
            for reader in [Reader::Bulk, Reader::Fstatat] {
                for case in [
                    "replacement",
                    "addition",
                    "parent",
                    "ancestor",
                    "late",
                    "cancel",
                ] {
                    let tmp = tempfile::tempdir_in(base).unwrap();
                    let home = tmp.path();
                    let first = home.join("a");
                    let folder = home.join("b");
                    let nested = folder.join("nested");
                    let leaf = nested.join("leaf");
                    let last = home.join("z");
                    let saved = home.join("saved");
                    let extra = folder.join("unexpected");
                    fs::create_dir_all(&nested).unwrap();
                    for p in [&first, &leaf, &last] {
                        fs::write(p, b"original").unwrap();
                    }
                    epoch_dir(&folder, false);
                    let s = scan(&[home], reader, 2);
                    let id = |p: &Path| s.entry_points().find(p.as_os_str().as_bytes()).unwrap();
                    let (target, source) = match case {
                        "parent" => (&nested, CheckSource::Enclosing(Some(id(&folder)))),
                        "ancestor" => (&leaf, CheckSource::Enclosing(Some(id(&folder)))),
                        _ => (&folder, CheckSource::Entry),
                    };
                    let req = request(&s, &[&first, target, &last]).unwrap();
                    let expected = req.order.clone();
                    assert_eq!(expected.first(), Some(&id(&first)));
                    assert_eq!(expected.last(), Some(&id(&last)));
                    let original = fs::symlink_metadata(&folder).unwrap().ino();
                    match case {
                        "replacement" | "parent" => {
                            fs::rename(&folder, &saved).unwrap();
                            fs::create_dir(&folder).unwrap();
                            if case == "parent" {
                                // Preserve the selected object under a different parent.
                                fs::rename(saved.join("nested"), &nested).unwrap();
                            } else {
                                fs::create_dir(&nested).unwrap();
                                fs::write(&leaf, b"substitute").unwrap();
                            }
                            epoch_dir(&folder, false);
                            assert_ne!(fs::symlink_metadata(&folder).unwrap().ino(), original);
                        }
                        "addition" | "ancestor" => fs::write(&extra, b"new").unwrap(),
                        _ => {}
                    }
                    let token = CancelToken::new();
                    let report = dispatch(home, req, &token, |progress| {
                        // After the file is gone, the epoch parent has an updated
                        // stamp only once the now-empty nested directory is removed.
                        if progress.phase == Phase::Removing && progress.counts.removed == 3 {
                            match case {
                                "late" => {
                                    fs::write(&extra, b"new").unwrap();
                                    // Force a distinct stamp even on a coarse clock.
                                    epoch_dir(&folder, true);
                                }
                                "cancel" => token.cancel(),
                                _ => {}
                            }
                        }
                    });
                    let advanced = matches!(case, "late" | "cancel");
                    let count = if advanced { 3 } else { 1 };
                    let reason = if case == "cancel" {
                        Error::Cancelled
                    } else {
                        Error::Changed
                    };
                    let failure = InspectionFailure {
                        source,
                        error: reason,
                    };
                    assert_eq!(
                        report.stopped,
                        Some((Some(id(target)), failure)),
                        "{reader:?} {case}"
                    );
                    assert_eq!(report.counts().removed, count);
                    assert_eq!(report.attempts().len(), count);
                    assert_eq!(report.unattempted(), &expected[count..]);
                    assert!(!first.try_exists().unwrap());
                    assert_eq!(fs::read(&last).unwrap(), b"original");
                    assert!(folder.is_dir());
                    if case == "replacement" {
                        assert_eq!(fs::read(saved.join("nested/leaf")).unwrap(), b"original");
                        assert_eq!(fs::read(&leaf).unwrap(), b"substitute");
                    } else if advanced {
                        assert!(!nested.try_exists().unwrap());
                    } else {
                        assert_eq!(fs::read(&leaf).unwrap(), b"original");
                    }
                    if matches!(case, "addition" | "ancestor" | "late") {
                        assert_eq!(fs::read(&extra).unwrap(), b"new");
                    }
                }
            }
        },
    );
}

#[test]
fn cached_parent_rechecks_higher_epoch_ancestors() {
    supervise(
        "execute::fixtures::cached_parent_rechecks_higher_epoch_ancestors",
        |base| {
            for reader in [Reader::Bulk, Reader::Fstatat] {
                for epoch_parent in [false, true] {
                    for case in ["before-first", "between", "timestamp"] {
                        let tmp = tempfile::tempdir_in(base).unwrap();
                        let home = tmp.path();
                        let epoch = home.join("epoch");
                        let branch = epoch.join("branch");
                        let parent = branch.join("parent");
                        let a = parent.join("a");
                        let b = parent.join("b");
                        let last = home.join("z");
                        fs::create_dir_all(&parent).unwrap();
                        for p in [&a, &b, &last] {
                            fs::write(p, b"original").unwrap();
                        }
                        if epoch_parent {
                            epoch_dir(&parent, false);
                        }
                        epoch_dir(&epoch, false);
                        let s = scan(&[home], reader, 2);
                        let id =
                            |p: &Path| s.entry_points().find(p.as_os_str().as_bytes()).unwrap();
                        let (req, target, prefix) = if case == "before-first" {
                            // Entering the selected parent caches its stamp before a.
                            (request(&s, &[&parent, &last]).unwrap(), id(&a), 0)
                        } else {
                            (request(&s, &[&a, &b, &last]).unwrap(), id(&b), 1)
                        };
                        let order = req.order.clone();
                        let mut changed = false;
                        let report = dispatch(home, req, &CancelToken::new(), |p| {
                            if p.phase != Phase::Removing || p.current != Some(target) {
                                return;
                            }

                            assert_eq!(p.counts.removed, prefix);
                            changed = true;
                            let stamp = || {
                                let m = fs::symlink_metadata(&parent).unwrap();
                                (
                                    m.ino(),
                                    m.mode(),
                                    m.mtime(),
                                    m.mtime_nsec(),
                                    m.ctime(),
                                    m.ctime_nsec(),
                                )
                            };
                            let before = stamp();
                            if case == "timestamp" {
                                epoch_dir(&epoch, true);
                            } else {
                                // Move the whole branch so the immediate parent
                                // and both its path and stamp remain unchanged.
                                let saved = home.join("saved");
                                fs::rename(&epoch, &saved).unwrap();
                                fs::create_dir(&epoch).unwrap();
                                fs::rename(saved.join("branch"), &branch).unwrap();
                                epoch_dir(&epoch, false);
                                assert_ne!(
                                    fs::symlink_metadata(&epoch).unwrap().ino(),
                                    fs::symlink_metadata(&saved).unwrap().ino()
                                );
                            }
                            assert_eq!(stamp(), before);
                        });
                        assert!(changed);
                        let failure = InspectionFailure {
                            source: CheckSource::Enclosing(Some(id(&epoch))),
                            error: Error::Changed,
                        };
                        assert_eq!(
                            report.stopped,
                            Some((Some(target), failure)),
                            "{reader:?} {case} epoch_parent={epoch_parent}"
                        );
                        assert_eq!(
                            (report.counts().removed, report.attempts().len()),
                            (prefix, prefix)
                        );
                        assert_eq!(report.unattempted(), &order[prefix..]);
                        assert_eq!(a.try_exists().unwrap(), prefix == 0);
                        for p in [&b, &last] {
                            assert_eq!(fs::read(p).unwrap(), b"original");
                        }
                    }
                }
            }
        },
    );
}

#[test]
fn later_replacement_keeps_confirmed_prefix_and_unattempted_suffix() {
    supervise(
        "execute::fixtures::later_replacement_keeps_confirmed_prefix_and_unattempted_suffix",
        |base| {
            for reader in [Reader::Bulk, Reader::Fstatat] {
                let tmp = tempfile::tempdir_in(base).unwrap();
                let home = tmp.path();
                let first = home.join("a-tree");
                let later = home.join("b-file");
                let last = home.join("c-tree");
                let saved = home.join("saved");
                fs::create_dir(&first).unwrap();
                fs::create_dir(&last).unwrap();
                fs::write(first.join("payload"), b"first").unwrap();
                fs::write(&later, b"original").unwrap();
                fs::write(last.join("suffix"), b"last").unwrap();
                let mut t = explorer(home, reader);
                t.resize(200, 26);
                for p in [&last, &later, &first] {
                    mark(&mut t, p);
                }
                t.chars("W");
                assert!(t.pump_until(UI_WAIT, |a| a.confirming_sweep()));
                assert!(t.render().contains("5 entries"));
                fs::rename(&later, &saved).unwrap();
                fs::write(&later, b"replaced").unwrap();
                let replacement = fs::symlink_metadata(&later).unwrap().ino();
                assert_ne!(replacement, fs::symlink_metadata(&saved).unwrap().ino());
                confirm(&mut t);
                assert!(t.pump_until(UI_WAIT, |a| a.sweep_refreshed()));
                let screen = t.render();
                assert!(
                    screen.contains("Partially completed · stopped")
                        && screen.contains(
                            "2 confirmed removed · 0 failed calls · 0 uncertain · 3 unattempted"
                        )
                        && !screen.contains("Review remaining"),
                    "{screen}"
                );
                let rows: Vec<_> = screen
                    .lines()
                    .map(str::trim)
                    .filter(|l| l.starts_with("removed  ") || l.starts_with("unattempted  "))
                    .collect();
                assert_eq!(
                    rows,
                    [
                        format!("removed  {}/payload", first.display()),
                        format!("removed  {}", first.display()),
                        format!("unattempted  {}", later.display()),
                        format!("unattempted  {}/suffix", last.display()),
                        format!("unattempted  {}", last.display()),
                    ]
                );
                assert!(!first.try_exists().unwrap());
                assert_eq!(fs::symlink_metadata(&later).unwrap().ino(), replacement);
                assert_eq!(fs::read(&later).unwrap(), b"replaced");
                assert_eq!(fs::read(&saved).unwrap(), b"original");
                assert_eq!(fs::read(last.join("suffix")).unwrap(), b"last");
            }
        },
    );
}

#[test]
fn changes_protection_and_interruption() {
    supervise(
        "execute::fixtures::changes_protection_and_interruption",
        |base| {
            for case in [
                "replace",
                "substitute",
                "moved",
                "missing",
                "edited",
                "late",
                "case",
                "cancel",
                "before",
                "partial",
                "during",
            ] {
                let tmp = tempfile::tempdir_in(base).unwrap();
                let home = tmp.path();
                let dir = home.join("Documents");
                fs::create_dir(&dir).unwrap();
                let a = dir.join("a");
                let b = dir.join("b");
                let control = home.join("outside");
                for path in [&a, &b, &control] {
                    fs::write(path, b"unchanged").unwrap();
                }
                let req = request(&scan(&[home], Reader::Bulk, 2), &[&dir]).unwrap();
                let token = CancelToken::new();
                match case {
                    "replace" => {
                        fs::rename(&b, home.join("old")).unwrap();
                        fs::write(&b, b"new").unwrap();
                    }
                    "substitute" => {
                        fs::remove_file(&b).unwrap();
                        symlink(&control, &b).unwrap();
                    }
                    "moved" => {
                        fs::rename(&dir, home.join("moved")).unwrap();
                        symlink("moved", &dir).unwrap();
                    }
                    "missing" => fs::remove_file(&b).unwrap(),
                    "edited" => fs::write(&b, b"different length").unwrap(),
                    "late" => fs::write(dir.join("._late"), b"x").unwrap(),
                    "case" => fs::rename(&b, dir.join("B")).unwrap(),
                    "before" => token.cancel(),
                    _ => {}
                }

                let changed_folder =
                    matches!(case, "replace" | "substitute" | "missing" | "late" | "case");

                if changed_folder {
                    // Force a distinct stamp even on a coarse clock.
                    continuation::touch_folder(&dir);
                }

                let report = dispatch(home, req, &token, |p| {
                    if p.phase == Phase::Removing && p.counts.removed == 1 {
                        match case {
                            "cancel" => token.cancel(),
                            "partial" => {
                                fs::write(dir.join("._new"), b"new").unwrap();
                                // Test drift before b, even in the first unlink's clock tick.
                                continuation::touch_folder(&dir);
                            }
                            "during" => fs::write(&b, b"concurrent modification").unwrap(),
                            _ => {}
                        }
                    }
                });
                let partial = matches!(case, "cancel" | "partial" | "during" | "edited");

                assert_eq!(report.partial(), partial, "{case}");

                if changed_folder {
                    continuation::assert_skipped_folder(&report, case);
                } else {
                    assert!(report.stopped.is_some(), "{case}");
                    assert_eq!(report.unattempted().len(), if partial { 2 } else { 3 });

                    if case == "cancel" || case == "before" {
                        assert_eq!(report.stopped.unwrap().1.error, Error::Cancelled);
                    }
                }

                assert_eq!(a.try_exists().unwrap(), !partial);
                assert_eq!(fs::read(control).unwrap(), b"unchanged");
                assert!(dir.try_exists().unwrap());
                match case {
                    "partial" => {
                        assert_eq!(report.attempts().len(), 1);
                        assert_eq!(fs::read(&b).unwrap(), b"unchanged");
                        assert_eq!(fs::read(dir.join("._new")).unwrap(), b"new");
                    }
                    "late" => assert_eq!(fs::read(dir.join("._late")).unwrap(), b"x"),
                    "replace" => assert_eq!(fs::read(&b).unwrap(), b"new"),
                    "substitute" => assert!(fs::symlink_metadata(&b).unwrap().is_symlink()),
                    "missing" => assert!(!b.try_exists().unwrap()),
                    "case" => assert!(dir.join("B").try_exists().unwrap()),
                    _ => assert!(b.try_exists().unwrap()),
                }
            }

            // Account home is a hard stop even when reached inside a wider selection.
            let home = base.join("home");
            fs::create_dir(&home).unwrap();
            let keep = home.join("keep");
            fs::write(&keep, b"kept").unwrap();
            let earlier = base.join("a-file");
            fs::write(&earlier, b"first").unwrap();
            let scan = scan(&[base], Reader::Fstatat, 1);
            for target in [&home, base] {
                let r = dispatch(
                    &home,
                    request(&scan, &[&earlier, target]).unwrap(),
                    &CancelToken::new(),
                    |_| {},
                );
                assert_eq!(r.stopped.unwrap().0, None);
                assert_eq!(r.stopped.unwrap().1.error, Error::Protected);
                assert!(r.attempts().is_empty());
                assert_eq!(fs::read(&earlier).unwrap(), b"first");
                assert_eq!(fs::read(&keep).unwrap(), b"kept");
            }
        },
    );
}

#[test]
fn permission_and_unsupported_object() {
    supervise_with(
        "execute::fixtures::permission_and_unsupported_object",
        sockets,
        |base| {
            for reader in [Reader::Bulk, Reader::Fstatat] {
                let socket = base.join(format!("{reader:?}"));
                place_socket(reader, &socket);
                let s = scan(&[base], reader, 1);
                let id = s
                    .entry_points()
                    .find(socket.as_os_str().as_bytes())
                    .unwrap();
                let marks = Selection::capture(&s, 1, &[id].into());
                let result = Request::prepare_with(
                    s.clone(),
                    marks,
                    Protection::Darwin,
                    &CancelToken::new(),
                    |_| {},
                );

                let Ok(Preparation::Blocked(blocked)) = result else {
                    panic!("socket approved: {result:?}")
                };

                assert_eq!(blocked.groups[0].findings[0].error, Error::Socket);
                assert!(blocked.remaining.is_empty());
                assert!(socket.try_exists().unwrap());
            }

            let a = base.join("a");
            let locked = base.join("locked");
            let b = locked.join("b");
            let z = base.join("z");
            fs::create_dir(&locked).unwrap();
            for p in [&a, &b, &z] {
                fs::write(p, b"x").unwrap();
            }

            // Group write is set, but the owner still cannot unlink. Exercise
            // a live denial that the snapshot's mode check cannot predict.
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o575)).unwrap();
            let req = request(&scan(&[base], Reader::Bulk, 2), &[&z, &b, &a]).unwrap();
            let r = dispatch(base, req, &CancelToken::new(), |_| {});
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
            assert!(r.partial());
            assert_eq!(
                (
                    r.counts().removed,
                    r.attempts().len(),
                    r.unattempted().len()
                ),
                (2, 3, 0)
            );
            assert!(r.stopped.is_none());
            assert!(matches!(
                r.attempts()[1].call,
                Err(libc::EPERM | libc::EACCES)
            ));
            assert_eq!(r.attempts()[1].observed, Observation::VerifiedRemains);
            assert!(!a.try_exists().unwrap());
            assert!(b.try_exists().unwrap() && !z.try_exists().unwrap());

            fs::write(&z, b"second").unwrap();
            let dir = locked.join("epoch");
            fs::create_dir(&dir).unwrap();
            epoch_dir(&dir, true);
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o575)).unwrap();
            let req = request(&scan(&[base], Reader::Fstatat, 1), &[&dir, &z]).unwrap();
            let r = dispatch(base, req, &CancelToken::new(), |_| {});
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
            assert_eq!(
                (
                    r.counts().removed,
                    r.attempts().len(),
                    r.unattempted().len()
                ),
                (1, 2, 0)
            );
            assert!(matches!(
                r.attempts()[0].call,
                Err(libc::EPERM | libc::EACCES)
            ));
            assert_eq!(r.attempts()[0].observed, Observation::VerifiedRemains);
            assert_eq!(r.attempts()[0].uncertainty, None);
            assert!(dir.is_dir() && !z.try_exists().unwrap());

            // The parent of a directly scanned file has no arena node.
            // Both readers must still expose its recorded mode to review.
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();

            for reader in [Reader::Bulk, Reader::Fstatat] {
                let scan = scan(&[&b], reader, 1);
                let marks = Selection::capture(&scan, 1, &[scan.trees()[0]].into());
                let result = Request::prepare_with(
                    scan,
                    marks,
                    Protection::Darwin,
                    &CancelToken::new(),
                    |_| {},
                );
                let Ok(Preparation::Blocked(blocked)) = result else {
                    panic!("direct mark in a read-only parent approved: {result:?}")
                };
                assert_eq!(
                    blocked.groups[0].findings[0].error,
                    Error::ReadOnlyDirectory
                );
                assert!(blocked.remaining.is_empty());
            }

            fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();

            let build = base.join("build");
            let archive = build.join("archive");
            let sibling = build.join("other");
            fs::create_dir(&build).unwrap();
            fs::create_dir(&archive).unwrap();
            fs::write(archive.join("b"), b"x").unwrap();
            fs::set_permissions(&archive, fs::Permissions::from_mode(0o555)).unwrap();

            for reader in [Reader::Bulk, Reader::Fstatat] {
                fs::write(&sibling, b"other").unwrap();
                let mut t = explorer(base, reader);
                mark(&mut t, &build);
                t.chars("W");
                assert!(t.pump_until(UI_WAIT, |a| a.sweep_blocked()));
                assert!(t.render().contains("Review remaining"));
                t.chars("s");
                assert!(t.pump_until(UI_WAIT, |a| a.confirming_sweep()));
                assert!(t.render().contains("Kept parent"));
                confirm(&mut t);
                assert!(t.pump_until(UI_WAIT, |a| a.sweep_refreshed()));
                assert!(!sibling.try_exists().unwrap());
                assert_eq!(fs::read(archive.join("b")).unwrap(), b"x");
                assert_eq!(
                    fs::metadata(&archive).unwrap().permissions().mode() & 0o777,
                    0o555
                );
            }

            fs::set_permissions(&archive, fs::Permissions::from_mode(0o755)).unwrap();

            // Splitting the account's home offers its ordinary contents.
            // The confirmed request must still protect the whole home.
            let account = base.join("account");
            let kept = account.join("kept");
            let notes = account.join("notes");
            fs::create_dir_all(&kept).unwrap();

            for p in [&kept.join("item"), &notes] {
                fs::write(p, b"home").unwrap();
            }

            fs::set_permissions(&kept, fs::Permissions::from_mode(0o555)).unwrap();

            for reader in [Reader::Bulk, Reader::Fstatat] {
                let mut t = explorer_for(base, &account, reader);
                mark(&mut t, &account);
                t.chars("W");
                assert!(t.pump_until(UI_WAIT, |a| a.sweep_blocked()));
                t.render();
                t.chars("s");
                assert!(t.pump_until(UI_WAIT, |a| a.confirming_sweep()));
                assert!(t.render().contains("1 entry · 1 root"));

                // The refused mark survives the refresh. A second review of
                // it must repeat the home check.
                for retry in [false, true] {
                    if retry {
                        assert!(t.settle());
                        t.key(ratatui::crossterm::event::KeyCode::Esc);
                        t.render();
                        t.chars("W");
                        assert!(t.pump_until(UI_WAIT, |a| a.confirming_sweep()));
                    }

                    confirm(&mut t);
                    assert!(t.pump_until(UI_WAIT, |a| a.sweep_refreshed()));
                    let screen = t.render();
                    assert!(
                        screen.contains("Rejected before mutation")
                            && screen.contains("1 unattempted"),
                        "{screen}"
                    );
                    assert_eq!(t.app().selection.set.len(), 1);
                    assert_eq!(fs::read(&notes).unwrap(), b"home");
                    assert_eq!(fs::read(kept.join("item")).unwrap(), b"home");
                }
            }

            fs::set_permissions(&kept, fs::Permissions::from_mode(0o755)).unwrap();
        },
    );
}

fn large(base: &Path, width: usize, depth: usize, dirs: usize) -> PathBuf {
    let root = base.join("selected");
    let mut path = root.clone();
    for _ in 0..depth {
        path.push("d");
    }
    fs::create_dir_all(&path).unwrap();
    for i in 0..dirs {
        let d = path.join(i.to_string());
        fs::create_dir(&d).unwrap();
        for j in 0..width {
            fs::write(d.join(j.to_string()), b"x").unwrap();
        }
    }
    root
}

#[test]
fn wide_tree_and_deterministic_order() {
    supervise(
        "execute::fixtures::wide_tree_and_deterministic_order",
        |base| {
            let root = large(base, 2048, 5, 2);
            epoch_dir(&root.join("d/d/d/d/d/0"), false);
            let control = base.join("sibling");
            fs::write(&control, b"keep").unwrap();
            let mut previous = None;
            for (paths, workers) in [([base, root.as_path()], 1), ([root.as_path(), base], 4)] {
                let req = request(&scan(&paths, Reader::Bulk, workers), &[&root]).unwrap();
                let paths = req
                    .order
                    .iter()
                    .map(|&id| req.scan.node(id).path())
                    .collect::<Vec<_>>();
                assert_eq!(paths.len(), 4104);
                if let Some(before) = previous.take() {
                    assert_eq!(paths, before);
                    let mut native = Native::fixture(base.to_owned()).unwrap();
                    let marks = req.selected.clone();
                    let report = run(
                        AuthorizedRequest::fixture(req),
                        &marks,
                        &mut native,
                        &CancelToken::new(),
                        |_| {},
                    );
                    assert_eq!(report.stopped, None);
                    assert_eq!(report.counts().removed, 4104);
                    assert_eq!(native.visits.leaves, 4096);
                    assert_eq!(native.visits.membership, 8);
                    assert_eq!(native.visits.emptiness, 8);
                } else {
                    previous = Some(paths);
                }
            }
            assert!(!root.try_exists().unwrap());
            assert_eq!(fs::read(control).unwrap(), b"keep");
        },
    );
}

#[test]
#[ignore = "release measurements in a disposable child"]
fn measure_native() {
    supervise("execute::fixtures::measure_native", |base| {
        use std::sync::mpsc;
        use std::time::{Duration, Instant};
        let fds = || fs::read_dir("/dev/fd").unwrap().count();
        for (shape, width, depth, dirs) in [
            ("wide", 10000, 0, 1),
            ("nested", 100, 4, 100),
            ("deep", 100, 100, 1),
            ("cancel", 2000, 0, 1),
        ] {
            for trial in 1..=3 {
                let temp = tempfile::tempdir_in(base).unwrap();
                let home = temp.path();
                let tree = large(home, width, depth, dirs);
                let sibling = home.join("control");
                fs::write(&sibling, b"unchanged").unwrap();
                let s = scan(&[home], Reader::Bulk, 2);
                let req = request(&s, &[&tree]).unwrap();
                let token = CancelToken::new();

                let initial = fds();
                let mut first_confirmed = None;
                let mut cancelled = None;
                let (r, elapsed, peak) = std::thread::scope(|scope| {
                    let (done, rx) = mpsc::channel::<()>();
                    let sampler = scope.spawn(move || {
                        let mut peak = initial;
                        while rx.recv_timeout(Duration::from_millis(1))
                            == Err(mpsc::RecvTimeoutError::Timeout)
                        {
                            peak = peak.max(fds());
                        }
                        peak
                    });
                    let start = Instant::now();
                    let r = dispatch(home, req, &token, |p| {
                        if p.counts.removed == 1 {
                            first_confirmed.get_or_insert_with(|| start.elapsed());
                        }

                        if p.phase == Phase::Removing
                            && shape == "cancel"
                            && p.counts.removed == 1000
                        {
                            cancelled = Some(start.elapsed());
                            token.cancel();
                        }
                    });
                    let elapsed = start.elapsed();
                    drop(done);
                    (r, elapsed, sampler.join().unwrap())
                });
                let first_confirmed = first_confirmed.unwrap();
                if shape == "cancel" {
                    assert_eq!(r.stopped.unwrap().1.error, Error::Cancelled);
                    assert_eq!(r.counts().removed, 1000);
                    assert_eq!(fs::read_dir(tree.join("0")).unwrap().count(), 1000);
                } else {
                    assert!(r.stopped.is_none());
                    assert_eq!(r.counts().removed, 1 + depth + dirs * (width + 1));
                    assert!(!tree.try_exists().unwrap());
                }
                assert_eq!(fs::read(&sibling).unwrap(), b"unchanged");
                assert!(fds() <= initial);
                println!(
                    "{shape} trial={trial} removed={} first_confirmed={first_confirmed:?} remaining={:?} elapsed={elapsed:?} rate={:.0}/s rss_bytes={} fds={initial}/{peak} cancel={:?}",
                    r.counts().removed,
                    elapsed - first_confirmed,
                    r.counts().removed as f64 / elapsed.as_secs_f64(),
                    crate::platform::darwin::removal::peak_rss(),
                    cancelled.map(|t| elapsed - t)
                );
            }
        }
    });
}

#[test]
fn direct_roots_verify_parent_before_first_effect() {
    supervise(
        "execute::fixtures::direct_roots_verify_parent_before_first_effect",
        |base| {
            let parent = base.join("dir");
            fs::create_dir(&parent).unwrap();
            let leaf = parent.join("item");
            let other = base.join("other");
            let link = base.join("symbolic");
            fs::write(&leaf, b"original").unwrap();
            fs::write(&other, b"unrelated").unwrap();
            symlink(&other, &link).unwrap();
            let s = scan(&[&link, &leaf, &leaf, &other], Reader::Fstatat, 2);
            let req = request(&s, &[&leaf, &other, &link]).unwrap();
            assert_eq!(req.order.len(), 3);
            // A new hard link at the same spelling shares the old object's
            // identity but lives in a different parent.
            let saved = base.join("saved");
            fs::rename(&parent, &saved).unwrap();
            fs::create_dir(&parent).unwrap();
            fs::hard_link(saved.join("item"), &leaf).unwrap();
            let r = dispatch(base, req, &CancelToken::new(), |_| {});
            assert_eq!(r.stopped.unwrap().1.error, Error::Changed);
            assert!(r.attempts().is_empty());
            assert_eq!(fs::symlink_metadata(&leaf).unwrap().nlink(), 2);
            assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
            assert_eq!(fs::read(&other).unwrap(), b"unrelated");
            let s = scan(&[&link], Reader::Bulk, 1);
            success(base, request(&s, &[&link]).unwrap());
            assert_eq!(
                fs::symlink_metadata(&link).unwrap_err().kind(),
                std::io::ErrorKind::NotFound
            );
            assert_eq!(fs::read(&other).unwrap(), b"unrelated");
        },
    );
}

fn explorer(home: &Path, reader: Reader) -> crate::tui::Harness {
    explorer_for(home, home, reader)
}

fn explorer_for(scope: &Path, home: &Path, reader: Reader) -> crate::tui::Harness {
    explorer_roots(vec![scope.to_owned()], home, reader)
}

fn explorer_roots(paths: Vec<PathBuf>, home: &Path, reader: Reader) -> crate::tui::Harness {
    let rt = explorer_runtime(paths, home, reader);
    let mut t = crate::tui::Harness::with_runtime(rt, 120, 24);
    assert!(t.settle());
    t
}

fn explorer_runtime(paths: Vec<PathBuf>, home: &Path, reader: Reader) -> crate::tui::Runtime {
    use crate::tui::{Config, DriverEnv, Runtime, ScanRequest, Scope, state::Measure};
    let cfg = Config {
        request: ScanRequest {
            scope: Scope::Paths(paths),
            exclude: Default::default(),
            exclude_raw: Vec::new(),
            cross_devices: false,
            probe: false,
        },
        measure: Measure::Allocated,
        min_size: 0,
        home: home.to_owned().into(),
        age: Default::default(),
        sort: Default::default(),
        theme: crate::tui::Theme::Mono,
        platform: crate::platform::Platform::Darwin,
    };
    let env = DriverEnv {
        platform: crate::platform::Platform::Darwin,
        home: home.to_owned().into(),
        getenv: Arc::new(|_| None),
        read_file: Arc::new(|_, _| Ok(crate::targets::ConfigRead::absent())),
        probe: Arc::new(|_, _, _| panic!("unexpected probe")),
        volume_of: Arc::new(crate::platform::darwin::volume_of),
        important_capacity: None,
    };
    let mut rt = Runtime::new(
        Engine::new(Darwin::new(reader), 2),
        cfg,
        env,
        std::time::Instant::now(),
    )
    .unwrap();
    let account = home.to_owned();
    // Only the account lookup is synthetic. The same interactive grant,
    // scan driver, operation checks and native adapter run in the child.
    rt.fixture_sweep(crate::execute::Native::fixture(
        Protection::Darwin,
        move || Ok(Box::new(Native::fixture(account.clone())?)),
    ));
    rt
}

fn mark(t: &mut crate::tui::Harness, path: &Path) {
    let r = t.app().result().unwrap();
    let id = r.entry_points().find(path.as_os_str().as_bytes()).unwrap();
    t.rt.app.goto(id);
    assert_eq!(t.app().highlighted(), Some(id));
    t.chars(" ");
}
fn confirm(t: &mut crate::tui::Harness) {
    use ratatui::crossterm::event::KeyCode;
    assert!(t.render().contains("[ Cancel ]    Delete"));
    t.key(KeyCode::Right);
    assert!(t.render().contains("Cancel    [ Delete ]"));
    t.key(KeyCode::Enter);
}
const UI_WAIT: std::time::Duration = std::time::Duration::from_secs(45);

#[path = "../../tests/support/cache_removal.rs"]
mod cache_removal;
#[path = "../../tests/support/continuation.rs"]
mod continuation;
#[path = "../../tests/support/pipes.rs"]
mod pipes;
#[path = "../../tests/support/sockets.rs"]
mod socket_review;
#[path = "../../tests/support/darwin_temp.rs"]
mod temporary;

#[test]
fn permission_denial_boundaries() {
    supervise("execute::fixtures::permission_denial_boundaries", |base| {
        for reader in [Reader::Bulk, Reader::Fstatat] {
            continuation::boundaries(base, |home| scan(&[home], reader, 2));
        }
    });
}

fn with_three_descriptors(home: &Path, invoke: impl FnOnce() -> Report) -> Report {
    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
    use std::os::fd::AsRawFd;

    // Only this single-case sandbox child gets the lower soft limit.
    // Prove the fourth open fails before handing back three slots.
    let slots = [(); 3].map(|_| fs::File::open(home).unwrap());
    let limit = getrlimit(Resource::Nofile);
    let current = Some(u64::try_from(slots[2].as_raw_fd()).unwrap() + 1);
    setrlimit(Resource::Nofile, Rlimit { current, ..limit }).unwrap();
    assert_eq!(
        fs::File::open(home).unwrap_err().raw_os_error(),
        Some(libc::EMFILE)
    );
    drop(slots);

    let report = invoke();
    setrlimit(Resource::Nofile, limit).unwrap();
    report
}

#[test]
fn changed_folder_below_epoch_ancestor_fits_three_descriptors() {
    supervise(
        "execute::fixtures::changed_folder_below_epoch_ancestor_fits_three_descriptors",
        |home| {
            let epoch = home.join("epoch");
            let parent = epoch.join("parent");
            let changed = parent.join("busy");
            let later = parent.join("z");
            fs::create_dir_all(&changed).unwrap();
            fs::write(&later, b"reviewed").unwrap();
            epoch_dir(&epoch, false);
            let s = scan(&[home], Reader::Bulk, 1);
            let req = request(&s, &[&changed, &later]).unwrap();
            continuation::touch_folder(&changed);

            let report =
                with_three_descriptors(home, || dispatch(home, req, &CancelToken::new(), |_| {}));
            assert_eq!(report.stopped, None);
            assert_eq!(report.outcome(0).status(), Status::Skipped);
            assert_eq!(report.outcome(1).status(), Status::Removed);
            assert!(changed.is_dir());
            assert!(!later.try_exists().unwrap());
        },
    );
}

#[test]
fn changed_folders_preserve_unrelated_work() {
    supervise(
        "execute::fixtures::changed_folders_preserve_unrelated_work",
        |base| {
            for reader in [Reader::Bulk, Reader::Fstatat] {
                continuation::changed_folders(
                    base,
                    |home| explorer(home, reader),
                    |home| scan(&[home], reader, 2),
                );
            }
        },
    );
}

#[test]
fn interactive_permission_denial() {
    supervise("execute::fixtures::interactive_permission_denial", |base| {
        for reader in [Reader::Bulk, Reader::Fstatat] {
            continuation::interactive(base, |home| explorer(home, reader));
        }
    });
}

#[test]
fn interactive_changed_ancestor() {
    supervise("execute::fixtures::interactive_changed_ancestor", |home| {
        let outer = home.join("outer");
        let parent = outer.join("parent");
        let mark_path = parent.join("file");
        let other = home.join("z-other");
        fs::create_dir_all(&parent).unwrap();
        fs::write(&mark_path, b"original").unwrap();
        fs::write(&other, b"independent").unwrap();
        let mut t = explorer(home, Reader::Bulk);
        t.resize(220, 24);
        mark(&mut t, &mark_path);
        mark(&mut t, &other);

        // The file and immediate parent retain their identities. Only the
        // check higher in the recorded ancestry can locate the replacement.
        let moved = home.join("moved");
        fs::rename(&outer, &moved).unwrap();
        fs::create_dir(&outer).unwrap();
        fs::rename(moved.join("parent"), &parent).unwrap();
        t.chars("W");
        assert!(t.pump_until(UI_WAIT, |a| a.confirming_sweep()));
        confirm(&mut t);
        assert!(t.pump_until(UI_WAIT, |a| a.sweep_refreshed()));
        let screen = t.render();
        assert!(
            screen.contains("Rejected before mutation")
                && screen.contains("2 unattempted")
                && screen.contains(&format!("Directory check · {}", outer.display()))
                && !screen.contains("Review remaining"),
            "{screen}"
        );
        assert_eq!(fs::read(mark_path).unwrap(), b"original");
        assert_eq!(fs::read(other).unwrap(), b"independent");
    });
}

#[test]
fn interactive_application_caches() {
    supervise_with(
        "execute::fixtures::interactive_application_caches",
        sockets,
        |base| {
            for reader in [Reader::Bulk, Reader::Fstatat] {
                cache_removal::run(
                    base,
                    |home| {
                        let mut t = explorer(home, reader);
                        t.rt.set_application_reader(crate::tui::driver::ApplicationReader::new(
                            crate::platform::darwin::config::Native,
                        ));
                        t
                    },
                    |path| place_socket(reader, path),
                );
            }
        },
    );
}

#[test]
fn interactive_socket_review() {
    // One socket for each disposable tree, plus a replacement after review.
    let setup = |writable: &Path| {
        for reader in [Reader::Bulk, Reader::Fstatat] {
            for index in 0..6 {
                let path = writable.join(format!("{reader:?}-{index}.socket"));
                drop(std::os::unix::net::UnixListener::bind(path).unwrap());
            }
        }
    };

    supervise_with(
        "execute::fixtures::interactive_socket_review",
        setup,
        |base| {
            for reader in [Reader::Bulk, Reader::Fstatat] {
                let mut names = (0..6).map(|i| format!("{reader:?}-{i}.socket"));
                socket_review::interactive(
                    base,
                    |home| explorer(home, reader),
                    |path| fs::rename(names.next().unwrap(), path).unwrap(),
                );
                assert!(names.next().is_none());
            }
        },
    );
}

#[test]
fn interactive_review_remaining() {
    supervise_with(
        "execute::fixtures::interactive_review_remaining",
        sockets,
        |base| {
            pipes::bounded(base, |base| {
                for reader in [Reader::Bulk, Reader::Fstatat] {
                    pipes::remaining(
                        base,
                        |home| explorer(home, reader),
                        |p| place_socket(reader, p),
                    );
                }
            });
        },
    );
}

fn named_pipe_without_parent_listing(base: &Path, reader: Reader) {
    use crate::report;
    use crate::storage::RootStatus;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let tmp = tempfile::tempdir_in(base).unwrap();
    let home = tmp.path();
    let dir = home.join("output");
    fs::create_dir(&dir).unwrap();
    let pipe = dir.join("pipe");
    let peer = dir.join("peer");
    fifo(&pipe);
    fs::hard_link(&pipe, &peer).unwrap();
    let ino = fs::symlink_metadata(&pipe).unwrap().ino();

    // Search and write are allowed. Knowing a name suffices for stat,
    // but the scan cannot verify its spelling by reading the parent.
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o311)).unwrap();
    let denied = fs::read_dir(&dir).unwrap_err();
    let engine = Engine::new(Darwin::new(reader), 2);
    let resolved = engine
        .resolve(std::slice::from_ref(&pipe), &CancelToken::new())
        .unwrap();
    let mut t = explorer_for(&pipe, home, reader);
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();

    assert_eq!(denied.kind(), std::io::ErrorKind::PermissionDenied);
    let public = resolved[0].as_ref().unwrap();
    assert_eq!(public.name.as_deref(), Some(b"pipe".as_slice()));
    assert_eq!(public.meta.kind, Kind::Other);
    assert_eq!(public.meta.nlink, 2);
    assert_eq!(public.meta.ino, ino);

    let scan = t.app().result().unwrap().clone();
    let root = &scan.roots()[0];
    assert_eq!(root.status, RootStatus::Scanned);
    assert_eq!(
        scan.node(root.node.unwrap()).special(),
        SpecialEvidence::Unverified
    );
    let report = report::build_scan(
        &scan,
        report::Options::default(),
        &report::Meta::new("test", std::time::UNIX_EPOCH),
    );
    let entry = report.roots[0].entry.as_ref().unwrap();
    assert_eq!(entry.kind, "other");
    assert_eq!(entry.nlink, 2);

    // Restoring permissions cannot upgrade evidence during preview.
    let calls = Arc::new(AtomicUsize::new(0));
    let observed = calls.clone();
    t.rt.fixture_sweep(crate::execute::Native::fixture(
        Protection::Darwin,
        move || {
            observed.fetch_add(1, Ordering::SeqCst);
            Err(Error::Internal)
        },
    ));
    t.chars("1");
    assert_eq!(t.app().highlighted(), root.node);
    t.chars(" W");
    assert!(t.pump_until(UI_WAIT, |a| a.sweep_blocked()));
    assert!(!t.app().confirming_sweep());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    for path in [&pipe, &peer] {
        assert_eq!(fs::symlink_metadata(path).unwrap().ino(), ino);
    }
}

fn named_pipe_aliases(base: &Path, reader: Reader) {
    use crate::storage::RootStatus;

    for (stored, alternate) in [("left", "LEFT"), ("caf\u{e9}", "cafe\u{301}")] {
        let temporary = tempfile::tempdir_in(base).unwrap();
        let home = temporary.path();
        let left = home.join(stored);
        let alias = home.join(alternate);
        let sibling = home.join("right");
        fifo(&left);
        fs::hard_link(&left, &sibling).unwrap();

        if !alias.try_exists().unwrap() {
            // A case-sensitive APFS volume need not resolve the other case.
            assert_eq!(alternate, "LEFT");
            continue;
        }

        // An alternate spelling cannot take the byte-exact shortcut.
        // Cancel between reads and check that no evidence can escape.
        use crate::platform::{FsError, Provider, RootEvidence};
        let checks = std::cell::Cell::new(0);
        let mut interrupted = RootEvidence::default();
        Darwin::new(reader)
            .resolve_root_for_scan(
                &alias,
                &|| {
                    checks.set(checks.get() + 1);
                    checks.get() >= 2
                },
                &mut interrupted,
            )
            .unwrap();
        assert_eq!(checks.get(), 2);
        assert_eq!(interrupted.special, SpecialEvidence::Unverified);

        // Change the parent after its first stamp. An inaccessible root
        // still carries the first FIFO identity back to the coordinator.
        let changed = std::cell::Cell::new(false);
        let mut failed = RootEvidence::default();
        let provider = Darwin::new(reader);
        let original = provider.lstat(&left).unwrap();
        let err = provider
            .resolve_root_for_scan(
                &left,
                &|| {
                    if !changed.replace(true) {
                        fs::create_dir(home.join("late")).unwrap();
                    }

                    false
                },
                &mut failed,
            )
            .unwrap_err();
        assert_eq!(err, FsError::identity_changed());
        assert_eq!(failed.special, SpecialEvidence::Unverified);
        assert_eq!(failed.displaced, [(original.id(), original.btime)]);

        let both = scan(&[&left, &alias, &sibling], reader, 2);
        let roots = both.roots();
        assert_eq!(roots[1].status, RootStatus::Duplicate, "{alternate}");
        assert_eq!(roots[0].node, roots[1].node);
        assert_ne!(roots[0].node, roots[2].node);

        let mut t = explorer_roots(vec![home.to_owned(), alias], home, reader);
        let covered = t.app().result().unwrap().clone();
        let root = &covered.roots()[1];
        assert_eq!(root.status, RootStatus::Covered);
        let n = covered.node(root.node.unwrap());
        assert_eq!(n.path(), left);
        assert_eq!(n.special(), SpecialEvidence::Fifo);
        assert_eq!(n.link_group().unwrap().paths, 2);
        assert_eq!(covered.totals().others, 2);

        let ino = fs::symlink_metadata(&sibling).unwrap().ino();
        mark(&mut t, &left);
        t.chars("W");
        assert!(t.pump_until(UI_WAIT, |a| a.confirming_sweep()));
        let frame = t.render();
        assert!(frame.contains("1 entry · 1 root · 1 named pipe"), "{frame}");
        assert_eq!(
            frame
                .matches("Removing pipe names can disrupt jobs.")
                .count(),
            1
        );

        confirm(&mut t);
        assert!(t.pump_until(UI_WAIT, |a| a.sweep_refreshed()));
        let receipt = t.app().sweep_receipt();
        assert_eq!(receipt.request.order(), [n.id()]);
        assert_eq!(receipt.attempts().len(), 1);
        assert_eq!(receipt.counts().removed, 1);
        assert!(!left.try_exists().unwrap());
        assert_eq!(fs::symlink_metadata(&sibling).unwrap().ino(), ino);
    }
}

#[test]
fn named_pipes() {
    supervise_with("execute::fixtures::named_pipes", sockets, |base| {
        pipes::bounded(base, |base| {
            for reader in [Reader::Bulk, Reader::Fstatat] {
                println!("{reader:?}");
                named_pipe_without_parent_listing(base, reader);
                named_pipe_aliases(base, reader);
                temporary::named_pipe(base, reader);
                pipes::interactive(base, |home| explorer(home, reader));
                pipes::bindings(
                    base,
                    |paths| scan(paths, reader, 2),
                    |p| place_socket(reader, p),
                );
            }
        });
    });
}

#[test]
fn interactive_native_sweep() {
    supervise("execute::fixtures::interactive_native_sweep", |base| {
        use ratatui::crossterm::event::KeyCode;
        for reader in [Reader::Bulk, Reader::Fstatat] {
            let tmp = tempfile::tempdir_in(base).unwrap();
            let home = tmp.path();
            let keep = home.join("survivor");
            let other = home.join("unselected");
            let tree = home.join("folder");
            let leaf = tree.join("nested/.hidden");
            let link = home.join("link");
            let hard = home.join("hard");
            let ordinary = home.join("file");
            fs::create_dir_all(leaf.parent().unwrap()).unwrap();
            for name in [&keep, &other, &leaf, &ordinary] {
                fs::write(name, b"original").unwrap();
            }
            symlink(&keep, &link).unwrap();
            fs::hard_link(&other, &hard).unwrap();
            epoch_dir(leaf.parent().unwrap(), true);
            let ids = [&keep, &other].map(|p| fs::symlink_metadata(p).unwrap().ino());
            let mut t = explorer(home, reader);
            let before = t.app().result().unwrap().identity().clone();
            let selected = [&tree, &leaf, &ordinary, &link, &hard];
            for p in selected {
                mark(&mut t, p);
            }
            t.chars("4W");
            assert!(t.pump_until(UI_WAIT, |a| a.confirming_sweep()));
            let screen = t.render();
            assert!(screen.contains("6 entries") && screen.contains("4 roots"));
            t.key(KeyCode::Enter);
            for p in selected {
                assert!(fs::symlink_metadata(p).is_ok());
            }
            // The first operation changed after review. No removal may start.
            t.chars("W");
            assert!(t.pump_until(UI_WAIT, |a| a.confirming_sweep()));
            fs::write(&ordinary, b"changed since review").unwrap();
            confirm(&mut t);
            assert!(t.pump_until(UI_WAIT, |a| a.sweep_refreshed()));
            assert!(t.render().contains("Rejected before mutation"));
            for p in selected {
                assert!(fs::symlink_metadata(p).is_ok());
            }
            assert!(t.settle());
            t.key(KeyCode::Esc);
            let points = t.app().result().unwrap().entry_points();
            let expected = selected.map(|p| points.find(p.as_os_str().as_bytes()).unwrap());
            assert_eq!(t.app().selection.set, expected.into());
            assert!(t.render().contains("5 kept · 0 dropped"));
            t.chars("W");
            assert!(t.pump_until(UI_WAIT, |a| a.confirming_sweep()));
            confirm(&mut t);
            assert!(t.pump_until(UI_WAIT, |a| a.sweep_refreshed()));
            assert!(t.settle());
            let screen = t.render();
            assert!(screen.contains("6 confirmed removed") && screen.contains("Removal complete"));
            assert!(t.app().selection.set.is_empty());
            let now = t.app().result().unwrap();
            assert_ne!(now.identity(), &before);
            assert_eq!(now.len(), 3);
            assert_eq!(fs::read_dir(home).unwrap().count(), 2);
            for p in selected {
                assert_eq!(
                    fs::symlink_metadata(p).unwrap_err().kind(),
                    std::io::ErrorKind::NotFound
                );
            }
            for (p, id) in [&keep, &other].into_iter().zip(ids) {
                assert_eq!(fs::symlink_metadata(p).unwrap().ino(), id);
                assert_eq!(fs::read(p).unwrap(), b"original");
            }
            assert_eq!(fs::symlink_metadata(&other).unwrap().nlink(), 1);
        }
    });
}

#[test]
#[ignore = "release timing in an independently confined child"]
fn measure_interactive() {
    supervise("execute::fixtures::measure_interactive", |base| {
        use std::time::Instant;
        for (shape, width, depth, dirs) in [
            ("wide", 10000, 0, 1),
            ("nested", 100, 4, 100),
            ("cancel", 10000, 0, 1),
        ] {
            for trial in 1..=3 {
                let temp = tempfile::tempdir_in(base).unwrap();
                let home = temp.path();
                let tree = large(home, width, depth, dirs);
                let sibling = home.join("control");
                fs::write(&sibling, b"untouched").unwrap();
                let mut t = explorer(home, Reader::Bulk);
                mark(&mut t, &tree);
                let total = t.app().result().unwrap().len() - 2;
                let fds = || fs::read_dir("/dev/fd").unwrap().count();
                let initial = fds();
                let begin = Instant::now();
                t.chars("W");
                assert!(t.pump_until(UI_WAIT, |a| a.confirming_sweep()));
                let prepare = begin.elapsed();
                let start = Instant::now();
                for _ in 0..100 {
                    std::hint::black_box(t.render());
                }
                let frame = start.elapsed() / 100;
                confirm(&mut t);
                let start = Instant::now();
                if shape == "cancel" {
                    assert!(t.pump_until(UI_WAIT, |a| a.sweep_removing()));
                    t.chars("x");
                }
                let stop = Instant::now();
                assert!(t.pump_until(UI_WAIT, |a| a.sweep_reported()));
                let latency = stop.elapsed();
                let elapsed = start.elapsed();
                assert!(t.pump_until(UI_WAIT, |a| a.sweep_refreshed()));
                let refresh = start.elapsed() - elapsed;
                let screen = t.render();
                if shape == "cancel" {
                    assert!(screen.contains("cancelled") || screen.contains("Cancelled"));
                    assert!(tree.exists());
                } else {
                    assert!(screen.contains("Removal complete") && !tree.exists());
                }
                assert_eq!(fs::read(&sibling).unwrap(), b"untouched");
                assert!(t.settle());
                let after = fds();
                assert!(after <= initial);
                println!(
                    "{shape} {trial} planned={total} preview={prepare:?} frame={frame:?} execution={elapsed:?} refresh={refresh:?} since_stop={latency:?} fds={initial}/{after} rss_bytes={}",
                    crate::platform::darwin::removal::peak_rss()
                );
            }
        }
    });
}
