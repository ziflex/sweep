//! Run the actual executor only inside a child with an independently tested
//! write boundary. Neither supervisor nor child accepts a target argument.
#![allow(clippy::disallowed_methods)]
use super::*;
use crate::platform::darwin::{Backend as Reader, Darwin, removal::Native};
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
            r.attempts.len()
        );
    }
    assert_eq!(r.removed, count);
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
                let report = dispatch(home, req, &token, |p| {
                    if p.phase == Phase::Removing && p.removed == 1 {
                        match case {
                            "cancel" => token.cancel(),
                            "partial" => fs::write(dir.join("._new"), b"new").unwrap(),
                            "during" => fs::write(&b, b"concurrent modification").unwrap(),
                            _ => {}
                        }
                    }
                });
                let partial = matches!(case, "cancel" | "partial" | "during");
                assert!(report.stopped.is_some(), "{case}");
                assert_eq!(report.partial(), partial, "{case}");
                assert_eq!(report.unattempted().len(), if partial { 2 } else { 3 });
                if case == "cancel" || case == "before" {
                    assert_eq!(report.stopped.unwrap().1, Error::Cancelled);
                }
                assert_eq!(a.try_exists().unwrap(), !partial);
                assert_eq!(fs::read(control).unwrap(), b"unchanged");
                assert!(dir.try_exists().unwrap());
                match case {
                    "partial" => assert_eq!(fs::read(dir.join("._new")).unwrap(), b"new"),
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
            let scan = scan(&[base], Reader::Fstatat, 1);
            for target in [&home, base] {
                let r = dispatch(
                    &home,
                    request(&scan, &[target]).unwrap(),
                    &CancelToken::new(),
                    |_| {},
                );
                assert_eq!(r.stopped.unwrap().1, Error::Protected);
                assert!(r.attempts.is_empty());
                assert_eq!(fs::read(&keep).unwrap(), b"kept");
            }
        },
    );
}

#[test]
fn permission_and_unsupported_object() {
    supervise(
        "execute::fixtures::permission_and_unsupported_object",
        |base| {
            let pipe = base.join("pipe");
            crate::platform::darwin::removal::fifo(&pipe);
            let s = scan(&[base], Reader::Bulk, 1);
            assert_eq!(request(&s, &[&pipe]).unwrap_err(), Error::Unsupported);
            assert!(pipe.try_exists().unwrap());

            let a = base.join("a");
            let locked = base.join("locked");
            let b = locked.join("b");
            let z = base.join("z");
            fs::create_dir(&locked).unwrap();
            for p in [&a, &b, &z] {
                fs::write(p, b"x").unwrap();
            }
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
            let req = request(&scan(&[base], Reader::Bulk, 2), &[&z, &b, &a]).unwrap();
            let r = dispatch(base, req, &CancelToken::new(), |_| {});
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
            assert!(r.partial());
            assert_eq!(
                (r.removed, r.attempts.len(), r.unattempted().len()),
                (1, 2, 1)
            );
            assert!(matches!(
                r.stopped.unwrap().1,
                Error::Io(libc::EPERM | libc::EACCES)
            ));
            assert_eq!(r.attempts[1].observed, Observation::Remains);
            assert!(!a.try_exists().unwrap());
            assert!(b.try_exists().unwrap() && z.try_exists().unwrap());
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
                    success(base, req);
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
                let mut validation = None;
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
                        if p.phase == Phase::Removing && p.removed == 0 {
                            validation = Some(start.elapsed());
                        }
                        if p.phase == Phase::Removing && shape == "cancel" && p.removed == 1000 {
                            cancelled = Some(start.elapsed());
                            token.cancel();
                        }
                    });
                    let elapsed = start.elapsed();
                    drop(done);
                    (r, elapsed, sampler.join().unwrap())
                });
                let validation = validation.unwrap();
                if shape == "cancel" {
                    assert_eq!(r.stopped.unwrap().1, Error::Cancelled);
                    assert_eq!(r.removed, 1000);
                    assert_eq!(fs::read_dir(tree.join("0")).unwrap().count(), 1000);
                } else {
                    assert!(r.stopped.is_none());
                    assert_eq!(r.removed, 1 + depth + dirs * (width + 1));
                    assert!(!tree.try_exists().unwrap());
                }
                assert_eq!(fs::read(&sibling).unwrap(), b"unchanged");
                assert!(fds() <= initial);
                println!(
                    "{shape} trial={trial} removed={} validation={validation:?} effects={:?} elapsed={elapsed:?} rate={:.0}/s rss_bytes={} fds={initial}/{peak} cancel={:?}",
                    r.removed,
                    elapsed - validation,
                    r.removed as f64 / elapsed.as_secs_f64(),
                    crate::platform::darwin::removal::peak_rss(),
                    cancelled.map(|t| elapsed - t)
                );
            }
        }
    });
}

#[test]
fn direct_roots_and_whole_selection_preflight() {
    supervise(
        "execute::fixtures::direct_roots_and_whole_selection_preflight",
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
            assert_eq!(r.stopped.unwrap().1, Error::Changed);
            assert!(r.attempts.is_empty());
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
