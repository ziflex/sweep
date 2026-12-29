//! Confined native fixtures of the Linux removal adapter (LINUX.4). The
//! actual executor and adapter run only in a child process whose test
//! thread Landlock confines to a fresh writable directory, after the child
//! has proven that writes outside it are denied. Neither supervisor nor
//! child accepts a target argument, and nothing runs on developer data.
//!
//! Each case needs an ordinary account (not root, no capabilities) and
//! Landlock ABI 3 or later. Non-mount cases also need a temporary
//! directory (`TMPDIR`, else `/tmp`) on writable local ext4. Elsewhere a case
//! prints `skipping:` and returns; `SWEEP_REMOVAL_FIXTURES=required` (set in
//! CI) turns the skip into a failure. The mount cases instead need the
//! privileged fixtures of `scripts/linux_mounts.sh` (`SWEEP_LINUX_MOUNTS`).
//! See docs/execution.md, *Linux confined fixtures*.
#![allow(clippy::disallowed_methods)]
use super::*;
use crate::platform::linux::{Linux, mounts, removal::Native};
use crate::platform::{Provider, landlock};
use crate::scanner::{Engine, ScanOptions};
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::PathBuf;
use std::process::Command;

/// The lab's parent, passed to the confined child.
const PARENT: &str = "SWEEP_FIXTURE_PARENT";
const REQUIRED: &str = "SWEEP_REMOVAL_FIXTURES";
const CHILD: &str = "SWEEP_FIXTURE_CHILD";
const COMPLETED: &str = "confined fixture completed";

/// Why the effectful cases cannot run on this host, if they cannot.
fn preflight() -> Result<u32, String> {
    use rustix::process::{getegid, geteuid, getgid, getuid};
    if getuid().is_root() {
        return Err("uid 0: the adapter refuses root, run as an ordinary user".into());
    }
    if getuid() != geteuid() || getgid() != getegid() {
        return Err("real and effective IDs differ".into());
    }
    let caps = rustix::thread::capabilities(None).map_err(|e| format!("capget: {e}"))?;
    if !caps.effective.is_empty() || !caps.permitted.is_empty() {
        return Err("the process holds capabilities".into());
    }
    let abi = landlock::abi()?;
    if abi < 3 {
        return Err(format!("Landlock ABI {abi} is older than 3"));
    }
    Ok(abi)
}

/// The lab's parent: this process's temporary directory (`TMPDIR`, else
/// `/tmp`), which must be on writable local ext4.
fn parent() -> Result<PathBuf, String> {
    let dir = std::env::temp_dir();
    let dir = fs::canonicalize(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let v = mounts::volume_of(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if v.fs_type != "ext4" || v.read_only {
        return Err(format!(
            "the temporary directory is on {} (read-only {}); set TMPDIR to a \
             directory on writable local ext4",
            v.fs_type, v.read_only
        ));
    }
    Ok(dir)
}

fn skip(why: &str) {
    assert_ne!(
        std::env::var(REQUIRED).as_deref(),
        Ok("required"),
        "{REQUIRED}=required, but {why}"
    );
    println!("skipping: {why}");
}

/// An entry's identity, kind, size, modification time and contents, read
/// without following a final link.
fn snapshot(p: &Path) -> (u64, u64, u32, u64, i64, Vec<u8>) {
    let m = fs::symlink_metadata(p).unwrap();
    let contents = if m.is_file() {
        fs::read(p).unwrap()
    } else {
        Vec::new()
    };
    (m.dev(), m.ino(), m.mode(), m.size(), m.mtime(), contents)
}

fn names(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    out.sort();
    out
}

/// Re-executes this test binary for the single case `name` with a cleared
/// environment and returns its log, with `redact` replaced.
fn child(name: &str, cwd: &Path, env: &[(&str, &OsStr)], redact: &Path) -> String {
    let exe = std::env::current_exe().unwrap();
    let mut cmd = Command::new(exe);
    cmd.env_clear()
        .env("HOME", cwd)
        .env("TMPDIR", cwd)
        .env(CHILD, "1")
        .current_dir(cwd)
        .args(["--exact", name, "--nocapture", "--test-threads=1"]);
    for (k, v) in env {
        cmd.env(k, v);
    }
    let output = cmd.output().unwrap();
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
    .replace(redact.to_str().unwrap(), "<lab>");
    assert!(
        output.status.success() && log.contains(COMPLETED) && log.contains("1 passed"),
        "{log}"
    );
    log
}

fn supervise(name: &str, body: fn(&Path)) {
    if std::env::var_os(CHILD).is_some() {
        let wd = std::env::current_dir().unwrap();
        assert_eq!(wd.file_name().unwrap(), "writable");
        let lab = wd.parent().unwrap();
        assert_eq!(
            lab.parent().unwrap(),
            Path::new(&std::env::var_os(PARENT).unwrap())
        );
        assert!(
            lab.file_name()
                .unwrap()
                .as_bytes()
                .starts_with(b"sweep-execution-")
        );
        let abi = landlock::confine(&[&wd], &[]).unwrap();
        // Writes outside the grant must fail before anything runs.
        landlock::prove(lab, &lab.join("outside"), &wd).unwrap();
        println!("Landlock ABI {abi}: writes outside the grant denied");
        let owned = tempfile::tempdir_in(&wd).unwrap();
        assert_eq!(fs::canonicalize(owned.path()).unwrap(), owned.path());
        body(owned.path());
        println!("{COMPLETED}");
        return;
    }
    let parent = match preflight().and_then(|_| parent()) {
        Ok(parent) => parent,
        Err(why) => return skip(&why),
    };
    let lab = tempfile::Builder::new()
        .prefix("sweep-execution-")
        .tempdir_in(&parent)
        .unwrap();
    let wd = lab.path().join("writable");
    fs::create_dir(&wd).unwrap();
    let control = lab.path().join("outside");
    fs::write(&control, b"untouched").unwrap();
    let original = snapshot(&control);
    let listing = names(lab.path());
    let log = child(name, &wd, &[(PARENT, parent.as_os_str())], lab.path());
    assert_eq!(snapshot(&control), original);
    assert_eq!(names(lab.path()), listing);
    println!("{log}");
}

fn scan(paths: &[&Path], workers: usize) -> Arc<ScanResult> {
    scan_as(paths, workers, |result| result)
}

/// A scan whose recorded evidence `alter` changed before it was published
/// (`ScanResult::fixture_node_epochs`, `fixture_root_parent_epochs`).
fn scan_as(
    paths: &[&Path],
    workers: usize,
    alter: impl FnOnce(ScanResult) -> ScanResult,
) -> Arc<ScanResult> {
    let roots = paths.iter().map(|p| p.to_path_buf()).collect();
    let result = Engine::new(Linux::new().unwrap(), workers)
        .scan(&ScanOptions::new(roots), &CancelToken::new(), None)
        .unwrap();

    Arc::new(alter(result))
}

fn marks(scan: &Arc<ScanResult>, paths: &[&Path]) -> Selection {
    let entries = scan.entry_points();
    let ids = paths
        .iter()
        .map(|p| entries.find(p.as_os_str().as_bytes()).unwrap())
        .collect();
    Selection::capture(scan, 1, &ids)
}

fn request(scan: &Arc<ScanResult>, paths: &[&Path]) -> Result<Request, Error> {
    Request::prepare(
        scan.clone(),
        marks(scan, paths),
        Protection::Linux,
        &CancelToken::new(),
    )
}

fn blocked(scan: &Arc<ScanResult>, paths: &[&Path]) -> Blockers {
    let result = Request::prepare_with(
        scan.clone(),
        marks(scan, paths),
        Protection::Linux,
        &CancelToken::new(),
        |_| {},
    );
    let Ok(Preparation::Blocked(b)) = result else {
        panic!("approved: {result:?}")
    };
    b
}

fn dispatch(
    home: &Path,
    req: Request,
    token: &CancelToken,
    progress: impl FnMut(Progress),
) -> Report {
    dispatch_with(
        Native::fixture(home.to_owned()).unwrap(),
        req,
        token,
        progress,
    )
}

fn dispatch_with(
    mut native: Native,
    req: Request,
    token: &CancelToken,
    progress: impl FnMut(Progress),
) -> Report {
    let selected = Selection::capture(&req.scan, 1, &req.selected.ids);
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

/// A refusal before the first effect: nothing attempted, `error` stated.
fn refused(home: &Path, req: Request, error: Error) {
    let count = req.order.len();
    let r = dispatch(home, req, &CancelToken::new(), |_| {});
    assert_eq!(r.stopped.map(|s| s.1.error), Some(error));
    assert!(r.attempts().is_empty());
    assert_eq!(r.unattempted().len(), count);
}

fn fifo(path: &Path) {
    use rustix::fs::{CWD, FileType, Mode, mknodat};
    mknodat(CWD, path, FileType::Fifo, Mode::from_raw_mode(0o600), 0).unwrap();
}

fn gone(p: &Path) {
    assert_eq!(
        fs::symlink_metadata(p).unwrap_err().kind(),
        std::io::ErrorKind::NotFound,
        "{}",
        p.display()
    );
}

#[test]
fn native_removal() {
    supervise("execute::linux_fixtures::native_removal", |base| {
        for workers in [1, 3] {
            let tmp = tempfile::tempdir_in(base).unwrap();
            let home = tmp.path();
            let single = home.join("file");
            fs::write(&single, b"x").unwrap();
            success(home, request(&scan(&[&single], 1), &[&single]).unwrap());
            gone(&single);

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
            fs::write(dir.join("café"), b"x").unwrap();
            // Names are bytes on Linux: not every name is UTF-8.
            fs::write(dir.join(OsStr::from_bytes(b"caf\xe9")), b"latin-1").unwrap();
            let link = home.join("link");
            symlink(&keep, &link).unwrap();
            symlink(&other, dir.join("external")).unwrap();
            symlink("absent", dir.join("dangling")).unwrap();
            let selected = [a.as_path(), &b, &link, &empty, &dir, &tree];
            let req = request(&scan(&[home, &tree, &dir], workers), &selected).unwrap();
            assert_eq!(req.roots.len(), 5);
            success(home, req);
            for p in selected {
                gone(p);
            }
            assert_eq!(names(home), [keep.clone(), other.clone()]);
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
        "execute::linux_fixtures::changes_protection_and_interruption",
        |base| {
            for case in [
                "replace",
                "substitute",
                "moved",
                "ancestor",
                "missing",
                "edited",
                "mode",
                "touched",
                "late",
                "case",
                "cancel",
                "before",
                "partial",
                "during",
            ] {
                let tmp = tempfile::tempdir_in(base).unwrap();
                let home = tmp.path().to_owned();
                let dir = home.join("Documents");
                fs::create_dir(&dir).unwrap();
                let a = dir.join("a");
                let b = dir.join("b");
                let control = home.join("outside");
                for path in [&a, &b, &control] {
                    fs::write(path, b"unchanged").unwrap();
                }
                let req = request(&scan(&[&home], 2), &[&dir]).unwrap();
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
                    // A symbolic link now stands where an ancestor was.
                    "ancestor" => {
                        let moved = base.join("ancestor-moved");
                        fs::rename(&home, &moved).unwrap();
                        symlink(&moved, &home).unwrap();
                    }
                    "missing" => fs::remove_file(&b).unwrap(),
                    "edited" => fs::write(&b, b"different length").unwrap(),
                    "mode" => fs::set_permissions(&b, fs::Permissions::from_mode(0o600)).unwrap(),
                    "touched" => fs::File::open(&dir)
                        .unwrap()
                        .set_modified(std::time::UNIX_EPOCH)
                        .unwrap(),
                    "late" => fs::write(dir.join(".late"), b"x").unwrap(),
                    // ext4 without case folding: another name entirely.
                    "case" => fs::rename(&b, dir.join("B")).unwrap(),
                    "before" => token.cancel(),
                    _ => {}
                }

                let changed_folder = matches!(
                    case,
                    "replace" | "substitute" | "missing" | "late" | "case" | "touched"
                );

                if changed_folder {
                    // Force a distinct stamp even on a coarse clock.
                    continuation::touch_folder(&dir);
                }

                let report = dispatch(&home, req, &token, |p| {
                    if p.phase == Phase::Removing && p.counts.removed == 1 {
                        match case {
                            "cancel" => token.cancel(),
                            "partial" => fs::write(dir.join(".new"), b"new").unwrap(),
                            "during" => fs::write(&b, b"concurrent modification").unwrap(),
                            _ => {}
                        }
                    }
                });
                let partial = matches!(case, "cancel" | "partial" | "during" | "edited" | "mode");

                assert_eq!(report.partial(), partial, "{case}");

                if changed_folder {
                    continuation::assert_skipped_folder(&report, case);
                } else {
                    assert!(report.stopped.is_some(), "{case}");
                    assert_eq!(
                        report.unattempted().len(),
                        if partial { 2 } else { 3 },
                        "{case}"
                    );
                    let error = report.stopped.unwrap().1.error;

                    if matches!(case, "cancel" | "before") {
                        assert_eq!(error, Error::Cancelled);
                    } else {
                        assert_eq!(error, Error::Changed, "{case}");
                    }
                }

                assert_eq!(a.try_exists().unwrap(), !partial, "{case}");
                assert_eq!(fs::read(&control).unwrap(), b"unchanged");
                assert!(dir.try_exists().unwrap());
                match case {
                    "partial" => assert_eq!(fs::read(dir.join(".new")).unwrap(), b"new"),
                    "late" => assert_eq!(fs::read(dir.join(".late")).unwrap(), b"x"),
                    "replace" => assert_eq!(fs::read(&b).unwrap(), b"new"),
                    "substitute" => assert!(fs::symlink_metadata(&b).unwrap().is_symlink()),
                    "missing" => assert!(!b.try_exists().unwrap()),
                    "case" => assert!(dir.join("B").try_exists().unwrap()),
                    _ => assert!(b.try_exists().unwrap()),
                }
            }

            // The account home is a hard stop even inside a wider selection,
            // and so is any directory enclosing it.
            let home = base.join("home");
            fs::create_dir(&home).unwrap();
            let keep = home.join("keep");
            fs::write(&keep, b"kept").unwrap();
            let earlier = base.join("a-file");
            fs::write(&earlier, b"first").unwrap();
            let scan = scan(&[base], 1);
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
fn symlinked_home_protects_every_spelling() {
    supervise(
        "execute::linux_fixtures::symlinked_home_protects_every_spelling",
        |base| {
            let earlier = base.join("a-file");
            let accounts = base.join("accounts");
            let alias = base.join("homes");
            let entry = accounts.join("user");
            let configured = alias.join("user");
            let resolved = base.join("data/user");
            let keep = resolved.join("keep");
            let ordinary = resolved.join("ordinary");
            let unrelated = accounts.join("other");
            fs::create_dir(&accounts).unwrap();
            fs::create_dir_all(&resolved).unwrap();
            symlink("accounts", &alias).unwrap();
            symlink("../data/user", &entry).unwrap();
            symlink(&resolved, &unrelated).unwrap();
            for p in [&earlier, &keep, &ordinary] {
                fs::write(p, b"original").unwrap();
            }
            let s = scan(&[base], 1);
            let protected = [&earlier, &alias, &accounts, &entry, &resolved, &keep];
            let before = protected.map(|p| snapshot(p));
            // The configured prefix, the link under its real parent, and
            // the destination must all veto the earlier, independent file.
            for target in [&alias, &entry, &accounts, &resolved, &base.join("data")] {
                let req = request(&s, &[&earlier, target]).unwrap();
                let r = dispatch(&configured, req, &CancelToken::new(), |_| {});
                assert_eq!(r.stopped, Some((None, Error::Protected.into())));
                assert!(r.attempts().is_empty());
                assert_eq!(protected.map(|p| snapshot(p)), before);
                assert_eq!(fs::canonicalize(&configured).unwrap(), resolved);
            }
            // An unrelated link to the same destination is still just a link.
            success(&configured, request(&s, &[&ordinary, &unrelated]).unwrap());
            gone(&ordinary);
            gone(&unrelated);
            assert_eq!(fs::read(&keep).unwrap(), b"original");
            assert_eq!(fs::canonicalize(&configured).unwrap(), resolved);
        },
    );
}

#[test]
fn permission_and_unsupported_object() {
    supervise(
        "execute::linux_fixtures::permission_and_unsupported_object",
        |base| {
            let pipe = base.join("pipe");
            fifo(&pipe);
            let sock = base.join("sock");
            let _listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
            let s = scan(&[base], 1);
            let b = blocked(&s, &[&pipe, &sock]);
            assert_eq!(b.groups.len(), 2);
            for g in &b.groups {
                assert_eq!(g.findings[0].error, Error::Unsupported);
            }
            assert!(b.remaining.is_empty());
            assert!(pipe.try_exists().unwrap() && sock.try_exists().unwrap());

            // The kernel refuses an unlink in a directory without write
            // permission. Preserve that name and continue to the next root.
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
            let req = request(&scan(&[base], 2), &[&z, &b, &a]).unwrap();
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
            assert_eq!(r.attempts()[1].call, Err(libc::EACCES));
            assert_eq!(r.attempts()[1].observed, Observation::VerifiedRemains);
            assert_eq!(r.attempts()[1].uncertainty, None);
            assert!(!a.try_exists().unwrap());
            assert!(b.try_exists().unwrap() && !z.try_exists().unwrap());

            fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
            let direct = blocked(&scan(&[&b], 1), &[&b]);
            assert_eq!(direct.groups[0].findings[0].error, Error::ReadOnlyDirectory);
            assert!(direct.remaining.is_empty());
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();

            let build = base.join("build");
            fs::create_dir(&build).unwrap();
            let archive = build.join("archive");
            fs::rename(&locked, &archive).unwrap();
            fs::set_permissions(&archive, fs::Permissions::from_mode(0o555)).unwrap();
            let sibling = build.join("other");
            fs::write(&sibling, b"other").unwrap();
            let mut t = explorer(base);
            mark(&mut t, &build);
            t.chars("W");
            assert!(t.pump_until(UI_WAIT, |a| a.sweep_blocked()));
            assert!(t.render().contains("Review remaining"));
            t.chars("s");
            assert!(t.pump_until(UI_WAIT, |a| a.confirming_sweep()));
            assert!(t.render().contains("Kept parent"));
            confirm(&mut t);
            assert!(t.pump_until(UI_WAIT, |a| a.sweep_refreshed()));
            gone(&sibling);
            assert_eq!(fs::read(archive.join("b")).unwrap(), b"x");
            assert_eq!(fs::metadata(&archive).unwrap().mode() & 0o777, 0o555);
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
            let mut t = explorer_for(base, &account);
            mark(&mut t, &account);
            t.chars("W");
            assert!(t.pump_until(UI_WAIT, |a| a.sweep_blocked()));
            t.render();
            t.chars("s");
            assert!(t.pump_until(UI_WAIT, |a| a.confirming_sweep()));
            assert!(t.render().contains("1 entry · 1 root"));

            // The refused mark survives the refresh. A second review of it
            // must repeat the home check.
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
                    screen.contains("Rejected before mutation") && screen.contains("1 unattempted"),
                    "{screen}"
                );
                assert_eq!(t.app().selection.set.len(), 1);
                assert_eq!(fs::read(&notes).unwrap(), b"home");
                assert_eq!(fs::read(kept.join("item")).unwrap(), b"home");
            }

            fs::set_permissions(&kept, fs::Permissions::from_mode(0o755)).unwrap();
        },
    );
}

#[test]
fn direct_roots_verify_parent_before_first_effect() {
    supervise(
        "execute::linux_fixtures::direct_roots_verify_parent_before_first_effect",
        |base| {
            let parent = base.join("dir");
            fs::create_dir(&parent).unwrap();
            let leaf = parent.join("item");
            let other = base.join("other");
            let link = base.join("symbolic");
            fs::write(&leaf, b"original").unwrap();
            fs::write(&other, b"unrelated").unwrap();
            symlink(&other, &link).unwrap();
            let s = scan(&[&link, &leaf, &leaf, &other], 2);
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
            success(base, request(&scan(&[&link], 1), &[&link]).unwrap());
            gone(&link);
            assert_eq!(fs::read(&other).unwrap(), b"unrelated");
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
        "execute::linux_fixtures::wide_tree_and_deterministic_order",
        |base| {
            let root = large(base, 512, 5, 2);
            let control = base.join("sibling");
            fs::write(&control, b"keep").unwrap();
            let mut previous = None;
            for (paths, workers) in [([base, root.as_path()], 1), ([root.as_path(), base], 4)] {
                let req = request(&scan(&paths, workers), &[&root]).unwrap();
                let paths = req
                    .order
                    .iter()
                    .map(|&id| req.scan.node(id).path())
                    .collect::<Vec<_>>();
                assert_eq!(paths.len(), 1032);
                if let Some(before) = previous.take() {
                    assert_eq!(paths, before);
                    let report = dispatch(base, req, &CancelToken::new(), |_| {});
                    assert_eq!(report.stopped, None);
                    assert_eq!(report.counts().removed, 1032);
                } else {
                    previous = Some(paths);
                }
            }
            gone(&root);
            assert_eq!(fs::read(control).unwrap(), b"keep");
        },
    );
}

fn explorer(home: &Path) -> crate::tui::Harness {
    explorer_for(home, home)
}

fn explorer_for(scope: &Path, home: &Path) -> crate::tui::Harness {
    use crate::tui::{Config, DriverEnv, Harness, ScanRequest, Scope, state::Measure};
    let linux = crate::platform::Platform::Linux;
    let cfg = Config {
        request: ScanRequest {
            scope: Scope::Paths(vec![scope.to_owned()]),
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
        platform: linux,
    };
    let env = DriverEnv {
        platform: linux,
        home: home.to_owned().into(),
        getenv: Arc::new(|_| None),
        read_file: Arc::new(|_, _| Ok(crate::targets::ConfigRead::absent())),
        probe: Arc::new(|_, _, _| panic!("unexpected probe")),
        volume_of: Arc::new(mounts::volume_of),
        important_capacity: None,
    };
    let mut t = Harness::new(Engine::new(Linux::new().unwrap(), 2), cfg, env, 120, 24);
    let account = home.to_owned();
    // Only the account lookup is synthetic. The same interactive grant,
    // scan driver, operation checks and native adapter run in the child.
    t.rt.fixture_sweep(crate::execute::Native::fixture(
        Protection::Linux,
        move || Ok(Box::new(Native::fixture(account.clone())?)),
    ));
    assert!(t.settle());
    t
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

#[path = "../../tests/support/continuation.rs"]
mod continuation;

#[test]
fn permission_denial_boundaries() {
    supervise(
        "execute::linux_fixtures::permission_denial_boundaries",
        |base| {
            continuation::boundaries(base, |home| scan(&[home], 2));
        },
    );
}

#[test]
fn changed_folders_preserve_unrelated_work() {
    supervise(
        "execute::linux_fixtures::changed_folders_preserve_unrelated_work",
        |base| {
            continuation::changed_folders(base, explorer, |home| scan(&[home], 2));
        },
    );
}

#[test]
fn interactive_permission_denial() {
    supervise(
        "execute::linux_fixtures::interactive_permission_denial",
        |base| {
            continuation::interactive(base, explorer);
        },
    );
}

#[test]
fn later_replacement_keeps_confirmed_prefix_and_unattempted_suffix() {
    supervise(
        "execute::linux_fixtures::later_replacement_keeps_confirmed_prefix_and_unattempted_suffix",
        |home| {
            let first = home.join("a-tree");
            let later = home.join("b-file");
            let last = home.join("c-tree");
            let saved = home.join("saved");
            fs::create_dir(&first).unwrap();
            fs::create_dir(&last).unwrap();
            fs::write(first.join("payload"), b"first").unwrap();
            fs::write(&later, b"original").unwrap();
            fs::write(last.join("suffix"), b"last").unwrap();
            let mut t = explorer(home);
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
            gone(&first);
            assert_eq!(fs::symlink_metadata(&later).unwrap().ino(), replacement);
            assert_eq!(fs::read(&later).unwrap(), b"replaced");
            assert_eq!(fs::read(&saved).unwrap(), b"original");
            assert_eq!(fs::read(last.join("suffix")).unwrap(), b"last");
        },
    );
}

#[test]
fn interactive_changed_ancestor() {
    supervise(
        "execute::linux_fixtures::interactive_changed_ancestor",
        |home| {
            let outer = home.join("outer");
            let parent = outer.join("parent");
            let mark_path = parent.join("file");
            let other = home.join("z-other");
            fs::create_dir_all(&parent).unwrap();
            fs::write(&mark_path, b"original").unwrap();
            fs::write(&other, b"independent").unwrap();
            let mut t = explorer(home);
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
        },
    );
}

#[test]
fn interactive_review_remaining() {
    supervise(
        "execute::linux_fixtures::interactive_review_remaining",
        |home| {
            use ratatui::crossterm::event::KeyCode;
            let blocked = home.join("git-shadow");
            let nested = blocked.join("nested");
            let pipe = nested.join("pipe");
            let hidden = blocked.join(".hidden");
            let other = home.join("git-shadow-copy");
            let target = other.join("output");
            let sentinel = home.join("unselected");
            fs::create_dir_all(&nested).unwrap();
            fs::create_dir(&other).unwrap();
            fifo(&pipe);
            for p in [&hidden, &target, &sentinel] {
                fs::write(p, b"original").unwrap();
            }
            let survivors = [&blocked, &nested, &pipe, &hidden, &sentinel];
            let identity = |p: &Path| {
                let m = fs::symlink_metadata(p).unwrap();
                (m.dev(), m.ino())
            };
            let original = survivors.map(|p| identity(p));
            let mut t = explorer(home);
            let before = t.app().result().unwrap().identity().clone();
            for p in [&blocked, &nested, &hidden, &other] {
                mark(&mut t, p);
            }
            t.chars("W");
            assert!(t.pump_until(UI_WAIT, |a| a.sweep_blocked()));
            let screen = t.render();
            assert!(
                screen.contains("1 blocked · 1 remaining") && screen.contains("nested/pipe"),
                "{screen}"
            );
            t.chars("s");
            assert!(t.pump_until(UI_WAIT, |a| a.confirming_sweep()));
            let screen = t.render();
            assert!(
                screen.contains("2 entries · 1 root")
                    && screen.contains("Skipped groups")
                    && screen.contains("Skipped folder")
                    && !screen.contains("Selected folder"),
                "{screen}"
            );
            assert_eq!(fs::read(&target).unwrap(), b"original");
            confirm(&mut t);
            assert!(t.pump_until(UI_WAIT, |a| a.sweep_refreshed()));
            assert!(t.settle());
            let screen = t.render();
            assert!(
                screen.contains("2 confirmed removed")
                    && screen.contains("git-shadow-copy/output")
                    && screen.contains("Skipped groups")
                    && screen.contains("Skipped folder")
                    && screen.contains("nested/pipe"),
                "{screen}"
            );
            gone(&other);
            assert_eq!(original, survivors.map(|p| identity(p)));
            assert!(!fs::symlink_metadata(&pipe).unwrap().is_file());
            for p in [&hidden, &sentinel] {
                assert_eq!(fs::read(p).unwrap(), b"original");
            }
            assert_ne!(t.app().result().unwrap().identity(), &before);
            assert!(t.app().selection.set.is_empty());
            t.key(KeyCode::Esc);
            t.chars("V");
            assert!(t.render().contains("Skipped groups"));
        },
    );
}

/// The explorer workflow end to end: overlapping marks (a folder and its
/// hidden child, a file, a symbolic link itself and one name of a hard
/// link), a default Cancel and a change after review. Refresh preserves
/// the five marks after rejection. A fresh confirmation removes them.
/// The disk is inspected independently afterwards.
#[test]
fn interactive_native_sweep() {
    supervise(
        "execute::linux_fixtures::interactive_native_sweep",
        |home| {
            use ratatui::crossterm::event::KeyCode;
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
            let ids = [&keep, &other].map(|p| fs::symlink_metadata(p).unwrap().ino());
            assert_eq!(fs::symlink_metadata(&other).unwrap().nlink(), 2);
            let mut t = explorer(home);
            let before = t.app().result().unwrap().identity().clone();
            let selected = [&tree, &leaf, &ordinary, &link, &hard];
            for p in selected {
                mark(&mut t, p);
            }
            t.chars("4W");
            assert!(t.pump_until(UI_WAIT, |a| a.confirming_sweep()));
            let screen = t.render();
            assert!(
                screen.contains("6 entries") && screen.contains("4 roots"),
                "{screen}"
            );
            // Enter on the default choice cancels.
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
            assert!(
                screen.contains("6 confirmed removed") && screen.contains("Removal complete"),
                "{screen}"
            );
            assert!(t.app().selection.set.is_empty());
            let now = t.app().result().unwrap();
            assert_ne!(now.identity(), &before);
            assert_eq!(now.len(), 3);
            assert_eq!(names(home), [keep.clone(), other.clone()]);
            for p in selected {
                gone(p);
            }
            for (p, id) in [&keep, &other].into_iter().zip(ids) {
                assert_eq!(fs::symlink_metadata(p).unwrap().ino(), id);
                assert_eq!(fs::read(p).unwrap(), b"original");
            }
            assert_eq!(fs::symlink_metadata(&other).unwrap().nlink(), 1);
        },
    );
}

// ------------------------------------------------------- mount fixtures

const MOUNTS: &str = "SWEEP_LINUX_MOUNTS";
const LAB: &str = "SWEEP_FIXTURE_LAB";
const CHANGE: &str = "SWEEP_MOUNT_CHANGE";

/// Fresh directories inside the privileged fixtures of
/// `scripts/linux_mounts.sh`, named after one lab.
struct MountLab {
    dir: PathBuf,
    lab: String,
}

impl MountLab {
    fn fold(&self) -> Option<PathBuf> {
        Some(self.dir.join("fold")).filter(|p| p.join("ci").is_dir())
    }

    /// The lab on the ext4 image whose inodes report an epoch creation
    /// time. An epoch case finds its claimed kit at `kit` inside it.
    fn epoch(&self) -> PathBuf {
        self.dir.join("epoch").join(&self.lab)
    }

    /// The loop ext4 root, the tmpfs, the source of the read-only bind
    /// mount, the small-inode ext4, the epoch ext4 and both casefold
    /// directories.
    fn grants(&self) -> Vec<PathBuf> {
        let mut out = vec![
            self.dir.join(&self.lab),
            self.dir.join("tree/tmp").join(&self.lab),
            self.dir.join("src").join(&self.lab),
            self.dir.join("small").join(&self.lab),
            self.epoch(),
        ];
        if let Some(fold) = self.fold() {
            out.push(fold.join("ci").join(&self.lab));
            out.push(fold.join("plain").join(&self.lab));
        }
        out
    }
    /// One sentinel beside each grant, on the same mount.
    fn sentinels(&self) -> Vec<PathBuf> {
        self.grants()
            .iter()
            .map(|g| g.with_extension("sentinel"))
            .collect()
    }
}

enum Created {
    Grant(PathBuf),
    Sentinel(PathBuf),
}

/// Register each entry only after exclusive creation. A failed setup must
/// leave any pre-existing names alone, including those on later mounts.
#[derive(Default)]
struct Cleanup(Vec<Created>);

impl Cleanup {
    fn create_pair(&mut self, grant: &Path, sentinel: &Path) -> io::Result<()> {
        fs::create_dir(grant)?;
        self.0.push(Created::Grant(grant.to_owned()));
        let mut file = fs::File::create_new(sentinel)?;
        self.0.push(Created::Sentinel(sentinel.to_owned()));
        file.write_all(b"untouched")
    }
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        for entry in self.0.iter().rev() {
            let _ = match entry {
                Created::Grant(path) => fs::remove_dir_all(path),
                Created::Sentinel(path) => fs::remove_file(path),
            };
        }
    }
}

#[test]
fn mount_lab_preserves_collisions() {
    supervise(
        "execute::linux_fixtures::mount_lab_preserves_collisions",
        |base| {
            for existing_dir in [true, false] {
                let tmp = tempfile::tempdir_in(base).unwrap();
                let first = tmp.path().join("first");
                let second = tmp.path().join("second");
                let sentinel = second.with_extension("sentinel");
                let existing = if existing_dir {
                    fs::create_dir(&second).unwrap();
                    second.join("keep")
                } else {
                    sentinel.clone()
                };
                fs::write(&existing, b"pre-existing").unwrap();
                let before = snapshot(&existing);
                let listing = names(tmp.path());
                {
                    let mut cleanup = Cleanup::default();
                    cleanup
                        .create_pair(&first, &first.with_extension("sentinel"))
                        .unwrap();
                    fs::write(first.join("payload"), b"temporary").unwrap();
                    let err = cleanup.create_pair(&second, &sentinel).unwrap_err();
                    assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
                }
                assert_eq!(names(tmp.path()), listing);
                assert_eq!(snapshot(&existing), before);
            }
        },
    );
}

fn supervise_mounts(name: &str, body: fn(&MountLab)) {
    supervise_fixtures(name, false, body);
}

/// Like [`supervise_mounts`], with one unused kit of the epoch image moved
/// into the lab first. Only the supervisor can claim it: the confined
/// child may not write outside its grants. A rename keeps each inode, and
/// with it the creation time the fixture script zeroed.
fn supervise_epoch(name: &str, body: fn(&MountLab)) {
    supervise_fixtures(name, true, body);
}

fn supervise_fixtures(name: &str, kit: bool, body: fn(&MountLab)) {
    if std::env::var_os(CHILD).is_some() {
        let m = MountLab {
            dir: PathBuf::from(std::env::var_os(MOUNTS).unwrap()),
            lab: std::env::var(LAB).unwrap(),
        };
        assert!(m.lab.starts_with("sweep-removal-"));
        let grants = m.grants();
        let refs: Vec<&Path> = grants.iter().map(PathBuf::as_path).collect();
        let abi = landlock::confine(&refs, &[]).unwrap();
        for (grant, sentinel) in grants.iter().zip(m.sentinels()) {
            landlock::prove(grant.parent().unwrap(), &sentinel, grant).unwrap();
        }
        println!("Landlock ABI {abi}: writes outside the grants denied");
        body(&m);
        println!("{COMPLETED}");
        return;
    }
    let Some(dir) = std::env::var_os(MOUNTS) else {
        // Not prepared: the step that sets the variable requires the case.
        println!(
            "skipping: {MOUNTS} is not set (prepare the fixtures with \
             `sudo scripts/linux_mounts.sh setup DIR OWNER`)"
        );
        return;
    };
    if let Err(why) = preflight() {
        return skip(&why);
    }
    let dir = fs::canonicalize(dir).unwrap();
    // The boundary case scans the entire bind, including sibling labs.
    // Serialize supervisors on this fixture through setup, child execution
    // and cleanup. The confined child never acquires or inherits the lock.
    let lab_lock = fs::File::open(&dir).unwrap();
    lab_lock.lock().unwrap();
    let m = MountLab {
        lab: format!("sweep-removal-{}-{name}", std::process::id()),
        dir,
    };
    let fixtures = [m.dir.join("tree/plain/f"), m.dir.join("src/g")];
    let before: Vec<_> = fixtures.iter().map(|p| snapshot(p)).collect();
    let mut cleanup = Cleanup::default();
    let mut sentinels = Vec::new();
    for (grant, sentinel) in m.grants().iter().zip(m.sentinels()) {
        cleanup.create_pair(grant, &sentinel).unwrap();
        sentinels.push((sentinel.clone(), snapshot(&sentinel)));
    }

    let kits = m.dir.join("epoch/kits");
    let mut unclaimed = names(&kits);

    if kit {
        assert!(
            !unclaimed.is_empty(),
            "no unused kit under {}: run the fixture script's teardown and setup again",
            kits.display()
        );
        fs::rename(unclaimed.remove(0), m.epoch().join("kit")).unwrap();
    }

    let lab = m.dir.join(&m.lab);
    let mut env = vec![(MOUNTS, m.dir.as_os_str()), (LAB, OsStr::new(&m.lab))];
    let control = std::env::var_os(CHANGE);
    if let Some(socket) = control.as_deref() {
        env.push((CHANGE, socket));
    }
    let log = child(name, &lab, &env, &m.dir);
    for (p, s) in &sentinels {
        assert_eq!(&snapshot(p), s, "{}", p.display());
    }
    let after: Vec<_> = fixtures.iter().map(|p| snapshot(p)).collect();
    assert_eq!(after, before);
    assert_eq!(names(&kits), unclaimed, "another kit was touched");
    drop(cleanup);
    for p in m.grants().into_iter().chain(m.sentinels()) {
        assert!(fs::symlink_metadata(&p).is_err(), "{}", p.display());
    }
    println!("{log}");
}

/// Mount boundaries on Linux: an item inside a separate ext4 mount is
/// removed; mount roots are refused (in preparation when found inside a
/// scan, live when a mount root is itself a scan root); items on tmpfs,
/// on a read-only bind mount and in a case-folded directory are refused
/// before any effect; an ext4 without creation times blocks preparation.
#[test]
fn mounts_removal_boundaries() {
    supervise_mounts("execute::linux_fixtures::mounts_removal_boundaries", |m| {
        let lab = m.dir.join(&m.lab);
        let home = lab.join("home");
        fs::create_dir(&home).unwrap();

        // An eligible item inside a mount: the separate loop ext4.
        let item = lab.join("item");
        let tree = lab.join("tree");
        fs::write(&item, b"x").unwrap();
        fs::create_dir(&tree).unwrap();
        fs::write(tree.join("a"), b"x").unwrap();
        success(&home, request(&scan(&[&lab], 2), &[&item, &tree]).unwrap());
        gone(&item);
        gone(&tree);

        // Mount roots found during a scan: blocked in preparation.
        let t = m.dir.join("tree");
        let roots = [t.join("bind"), t.join("leaf"), t.join("tmp")];
        let refs: Vec<&Path> = roots.iter().map(PathBuf::as_path).collect();
        let b = blocked(&scan(&[&t], 2), &refs);
        assert_eq!(b.groups.len(), 3);
        for g in &b.groups {
            assert_eq!(g.findings[0].error, Error::Boundary);
        }
        assert!(b.remaining.is_empty());
        let mut tops = vec![m.dir.join("ro"), m.dir.join("small")];
        if let Some(fold) = m.fold() {
            tops.push(fold);
        }
        let refs: Vec<&Path> = tops.iter().map(PathBuf::as_path).collect();
        let b = blocked(&scan(&[&m.dir], 2), &refs);
        assert_eq!(b.groups.len(), tops.len());
        for g in &b.groups {
            assert_eq!(g.findings[0].error, Error::Boundary);
        }

        // A mount root selected as a scan root: refused live.
        for root in [t.join("bind"), t.join("leaf")] {
            refused(
                &home,
                request(&scan(&[&root], 1), &[&root]).unwrap(),
                Error::Boundary,
            );
        }

        // Items whose parent is not on writable local ext4.
        let tmpfs = m.dir.join("tree/tmp").join(&m.lab).join("item");
        fs::write(&tmpfs, b"x").unwrap();
        let source = m.dir.join("src").join(&m.lab).join("item");
        fs::write(&source, b"x").unwrap();
        let read_only = m.dir.join("ro").join(&m.lab).join("item");
        assert!(read_only.is_file());
        for p in [&tmpfs, &read_only] {
            let s = scan(&[p.parent().unwrap()], 1);
            let prepared = Request::prepare_with(
                s.clone(),
                marks(&s, &[p]),
                Protection::Linux,
                &CancelToken::new(),
                |_| {},
            );
            match prepared.unwrap() {
                Preparation::Ready(req) => refused(&home, req, Error::Boundary),
                // A tmpfs without creation times never reaches dispatch.
                Preparation::Blocked(b) if p == &tmpfs => {
                    println!("tmpfs item blocked in preparation: {b:?}");
                }
                Preparation::Blocked(b) => panic!("{}: {b:?}", p.display()),
            }
            assert!(p.is_file());
        }
        if let Some(fold) = m.fold() {
            use crate::platform::linux::live::FS_CASEFOLD_FL;
            use rustix::fs::{IFlags, ioctl_getflags, ioctl_setflags};

            let folded = fold.join("ci").join(&m.lab).join("item");
            let parent = fold.join("plain").join(&m.lab);
            let plain = parent.join("item");
            fs::write(&folded, b"x").unwrap();
            fs::write(&plain, b"x").unwrap();
            let req = request(&scan(&[folded.parent().unwrap()], 1), &[&folded]).unwrap();
            refused(&home, req, Error::Boundary);
            assert!(folded.is_file());

            // Mark the directory itself. With no children, it never opens
            // as a parent and only its own qualification can refuse it.
            let empty = parent.join("folded-empty");
            let sibling = parent.join("plain-empty");
            fs::create_dir(&empty).unwrap();
            fs::create_dir(&sibling).unwrap();
            let fd = fs::File::open(&empty).unwrap();
            let flag = IFlags::from_bits_retain(FS_CASEFOLD_FL);
            ioctl_setflags(&fd, ioctl_getflags(&fd).unwrap() | flag).unwrap();
            assert!(ioctl_getflags(&fd).unwrap().contains(flag));
            drop(fd);
            let s = scan(&[&parent], 1);
            refused(&home, request(&s, &[&empty]).unwrap(), Error::Boundary);
            assert!(empty.is_dir());
            success(&home, request(&s, &[&plain, &sibling]).unwrap());
            gone(&plain);
            gone(&sibling);
        } else {
            println!("no casefold fixture: the kernel lacks ext4 case folding");
        }

        // 128-byte inodes record no creation time: preparation refuses at
        // the enclosing directory, before any entry is judged.
        let small = m.dir.join("small").join(&m.lab).join("item");
        fs::write(&small, b"x").unwrap();
        let s = scan(&[small.parent().unwrap()], 1);
        let prepared = Request::prepare_with(
            s.clone(),
            marks(&s, &[&small]),
            Protection::Linux,
            &CancelToken::new(),
            |_| {},
        );
        let Err(failure) = prepared else {
            panic!("prepared: {prepared:?}")
        };
        assert!(matches!(failure.source, CheckSource::Enclosing(Some(_))));
        assert_eq!(failure.error, Error::UnverifiedEpoch);
        assert!(small.is_file());
    });
}

/// The standard library's own `statx`: the filesystem reports a creation
/// time for `p`, and it is exactly the epoch.
fn reports_epoch(p: &Path) -> bool {
    fs::symlink_metadata(p).unwrap().created().ok() == Some(std::time::UNIX_EPOCH)
}

/// What the adapter itself answers for `path`, without preparation and
/// without any effect: the binding checks of one entry on a fresh backend.
fn inspect(home: &Path, s: &Arc<ScanResult>, path: &Path) -> Result<(), (CheckSource, Error)> {
    let id = s.entry_points().find(path.as_os_str().as_bytes()).unwrap();

    Native::fixture(home.to_owned())
        .unwrap()
        .inspect_directory(s, s.node(id), BindingCheck::Enter, &CancelToken::new())
        .map_err(|failure| (failure.source, failure.error))
}

/// Why preparation refuses the marks, whether it refuses the whole
/// request or blocks their group.
fn unprepared(s: &Arc<ScanResult>, paths: &[&Path]) -> (CheckSource, Error) {
    let prepared = Request::prepare_with(
        s.clone(),
        marks(s, paths),
        Protection::Linux,
        &CancelToken::new(),
        |_| {},
    );

    match prepared {
        Err(failure) => (failure.source, failure.error),
        Ok(Preparation::Blocked(b)) => {
            let finding = &b.groups[0].findings[0];
            (finding.source, finding.error)
        }
        Ok(Preparation::Ready(_)) => panic!("approved"),
    }
}

/// A dispatch that stopped before its first effect, and where.
fn stopped_at(home: &Path, req: Request) -> (CheckSource, Error) {
    let count = req.order.len();
    let r = dispatch(home, req, &CancelToken::new(), |_| {});

    assert!(r.attempts().is_empty());
    assert_eq!(r.unattempted().len(), count);

    let failure = r.stopped.expect("the request ran to completion").1;
    (failure.source, failure.error)
}

/// Reported epoch creation times on Linux, on an ext4 image whose inodes
/// all report one (`DIR/epoch`): entries, their parents and the directories
/// above a scan root are removed under the same checks as any other, a
/// replacement is recognized although it shares the zero, and the scan's
/// record of the report cannot be omitted or invented.
#[test]
fn mounts_epoch_creation_times() {
    supervise_epoch(
        "execute::linux_fixtures::mounts_epoch_creation_times",
        |m| {
            let lab = m.epoch();
            let kit = lab.join("kit");
            let home = kit.join("home");
            let at = |rel: &str| kit.join(rel);
            let ino = |p: &Path| fs::symlink_metadata(p).unwrap().ino();

            // The fixture, by an observation that owes nothing to sweep.
            for rel in [
                "",
                "file",
                "pair-a",
                "pair-b",
                "link",
                "tree",
                "tree/a",
                "tree/inner",
                "tree/inner/leaf",
                "keep",
                "keep/child",
                "keep/stay",
                "deep",
                "deep/root",
                "deep/root/x",
                "home",
                "home/data",
                "swap",
                "swap/under",
                "swap/under/victim",
                "spare",
                "replaced",
            ] {
                assert!(reports_epoch(&at(rel)), "{rel}");
            }

            assert!(reports_epoch(&m.dir.join("epoch")), "the mount root");
            assert!(!reports_epoch(&lab), "the lab was created by this run");
            assert_eq!(fs::symlink_metadata(at("pair-a")).unwrap().nlink(), 2);
            assert_eq!(ino(&at("pair-a")), ino(&at("pair-b")));

            // The immediate parent of the kit has a regular birth time.
            // Only an ancestor higher up needs the epoch filesystem check.
            let s = scan(&[&kit], 1);
            let mut native = Native::fixture(m.dir.join(&m.lab)).unwrap();
            native.fixture_unverified_filesystem(observed_mount(&s, &kit));
            let failure = native
                .check_root(&s, s.node(s.trees()[0]), &CancelToken::new())
                .unwrap_err();
            assert_eq!(failure.source, CheckSource::Enclosing(None));
            assert_eq!(failure.error, Error::UnverifiedEpoch);

            // The scan records the report for exactly the directories above
            // a root that have one, up to the filesystem root.
            let x = at("deep/root/x");
            let direct = scan(&[&x], 1);
            let tree = direct
                .entry_points()
                .find(x.as_os_str().as_bytes())
                .unwrap();
            let chain = direct.root_parents(tree).unwrap();
            assert_eq!(chain.len(), x.ancestors().skip(1).count());

            for (depth, dir) in x.ancestors().skip(1).enumerate() {
                assert_eq!(
                    direct.root_parent_epoch(tree, depth),
                    reports_epoch(dir),
                    "{}",
                    dir.display()
                );
                assert_eq!(chain[depth].weak(), reports_epoch(dir), "{}", dir.display());
            }

            assert!(direct.node(tree).epoch_birth());

            // A file given as a root: its parent and the directories above
            // it, the mount root among them, are known only by that record.
            success(&home, request(&direct, &[&x]).unwrap());
            gone(&x);

            // The directory it was in, now empty, as a root of its own.
            let root = at("deep/root");
            success(&home, request(&scan(&[&root], 1), &[&root]).unwrap());
            gone(&root);
            assert!(at("deep").is_dir());

            // Listed entries: a file, both names of a hard link, a symbolic
            // link, nested directories and a child of an unmarked parent.
            let listed = scan(&[&kit], 2);
            let marked = ["file", "pair-a", "pair-b", "link", "tree", "keep/child"].map(at);
            let refs: Vec<&Path> = marked.iter().map(PathBuf::as_path).collect();
            let stay = snapshot(&at("keep/stay"));
            let data = snapshot(&at("home/data"));
            success(&home, request(&listed, &refs).unwrap());

            for p in &marked {
                gone(p);
            }

            assert_eq!(snapshot(&at("keep/stay")), stay);
            assert_eq!(snapshot(&at("home/data")), data);

            // The home reports the epoch too and stays protected, by itself
            // and through a directory that encloses it.
            let s = scan(&[&lab], 1);

            for protected in [&home, &kit] {
                refused(&home, request(&s, &[protected]).unwrap(), Error::Protected);
            }

            assert_eq!(snapshot(&at("home/data")), data);

            // A new inode at a reviewed name. The kernel stamps it with the
            // current time, so it differs even when the number is reused.
            let replaced = at("replaced");
            let s = scan(&[&kit], 1);
            let req = request(&s, &[&replaced]).unwrap();
            let old = ino(&replaced);
            fs::remove_file(&replaced).unwrap();
            fs::write(&replaced, b"replaced\n").unwrap();
            assert!(!reports_epoch(&replaced));
            println!(
                "the replacement reused the inode number: {}",
                ino(&replaced) == old
            );
            let replacement = snapshot(&replaced);
            assert_eq!(stopped_at(&home, req), (CheckSource::Entry, Error::Changed));
            assert_eq!(snapshot(&replaced), replacement);

            // Another directory above the scan root. It reports the epoch
            // as well, and the reviewed parent is back under the reviewed
            // spelling: only the inode number tells the two apart.
            let under = at("swap/under");
            let victim = under.join("victim");
            // A valid file sorts first. A veto above the second root must
            // leave even that first name unattempted.
            let first = at("keep/stay");
            let s = scan(&[&first, &under], 1);
            let req = request(&s, &[&first, &victim]).unwrap();
            assert_eq!(req.order.len(), 2);
            assert_eq!(s.node(req.order[0]).path(), first);
            assert_eq!(inspect(&home, &s, &victim), Ok(()));
            let (parent, original) = (ino(&under), ino(&at("swap")));
            let untouched = snapshot(&victim);
            fs::rename(&under, at("held")).unwrap();
            fs::rename(at("swap"), at("swap-old")).unwrap();
            fs::rename(at("spare"), at("swap")).unwrap();
            fs::rename(at("held"), &under).unwrap();
            assert!(reports_epoch(&at("swap")) && ino(&at("swap")) != original);
            assert_eq!(ino(&under), parent);
            assert_eq!(
                stopped_at(&home, req),
                (CheckSource::Enclosing(None), Error::Changed)
            );
            assert_eq!(snapshot(&victim), untouched);
            assert_eq!(snapshot(&first), stay);

            // The same tree with the scan's record withheld. Preparation
            // refuses it, and so does the adapter when asked directly. The
            // kit encloses the epoch home, so these checks use another.
            let home = m.dir.join(&m.lab);
            let stay = at("keep/stay");
            let keep = at("keep");
            let recorded = scan(&[&lab], 1);
            let node =
                |s: &ScanResult, p: &Path| s.entry_points().find(p.as_os_str().as_bytes()).unwrap();

            for p in [&kit, &keep, &stay] {
                assert_eq!(inspect(&home, &recorded, p), Ok(()), "{}", p.display());
            }

            let bare = scan_as(&[&lab], 1, |s| s.fixture_node_epochs(false));
            assert!(!bare.node(node(&bare, &kit)).epoch_birth());
            assert_eq!(
                inspect(&home, &bare, &kit),
                Err((CheckSource::Entry, Error::UnverifiedEpoch))
            );
            assert_eq!(
                inspect(&home, &bare, &stay),
                Err((
                    CheckSource::Enclosing(Some(node(&bare, &keep))),
                    Error::UnverifiedEpoch
                ))
            );
            assert_eq!(
                unprepared(&bare, &[&stay]),
                (
                    CheckSource::Enclosing(Some(node(&bare, &keep))),
                    Error::UnverifiedEpoch
                )
            );

            let unanchored = scan_as(&[&lab], 1, |s| s.fixture_root_parent_epochs(false));
            assert!(unanchored.node(node(&unanchored, &keep)).epoch_birth());

            for p in [&kit, &stay] {
                assert_eq!(
                    inspect(&home, &unanchored, p),
                    Err((CheckSource::Enclosing(None), Error::Incomplete)),
                    "{}",
                    p.display()
                );
            }

            assert_eq!(
                unprepared(&unanchored, &[&stay]),
                (CheckSource::Enclosing(None), Error::Incomplete)
            );

            // The opposite: a record the filesystem never gave. 128-byte
            // inodes report no creation time. Preparation trusts the scan,
            // the adapter's own examination does not, and a home there is
            // not accepted either.
            let small = m.dir.join("small").join(&m.lab);
            let item = small.join("item");
            fs::write(&item, b"x").unwrap();
            fs::create_dir(small.join("home")).unwrap();
            assert!(fs::symlink_metadata(&item).unwrap().created().is_err());
            let claimed = scan_as(&[&small], 1, |s| {
                s.fixture_node_epochs(true).fixture_root_parent_epochs(true)
            });
            let parent = node(&claimed, &small);
            assert_eq!(
                stopped_at(&home, request(&claimed, &[&item]).unwrap()),
                (CheckSource::Enclosing(Some(parent)), Error::Incomplete)
            );
            assert!(item.is_file());
            assert_eq!(
                Native::fixture(small.join("home")).err(),
                Some(Error::Protected)
            );
        },
    );
}

fn observed_mount(s: &ScanResult, path: &Path) -> u64 {
    let id = s.entry_points().find(path.as_os_str().as_bytes()).unwrap();
    s.parent_mount(s.node(id)).unwrap()
}

#[test]
fn mounts_alias_protection() {
    supervise_mounts("execute::linux_fixtures::mounts_alias_protection", |m| {
        let home = m.dir.join(&m.lab);
        let src = m.dir.join("src").join(&m.lab);
        let alias = m.dir.join("tree/bind").join(&m.lab);
        let protected = src.join("protected");
        fs::create_dir(&protected).unwrap();
        fs::write(protected.join("item"), b"original").unwrap();
        fs::write(src.join("eligible"), b"ok").unwrap();
        symlink("eligible", src.join("link")).unwrap();
        let original = snapshot(&protected.join("item"));
        let target = alias.join("protected/item");
        let sibling = alias.join("eligible");
        let source_scan = scan(&[&src], 1);
        let source_mount = observed_mount(&source_scan, &protected);
        let listed = scan(&[&alias], 4);
        let bind_mount = observed_mount(&listed, &target);
        assert_ne!(source_mount, bind_mount);
        for p in [&sibling, &alias.join("link"), &alias.join("protected")] {
            assert_eq!(observed_mount(&listed, p), bind_mount);
            assert_eq!(observed_mount(&scan(&[p], 1), p), bind_mount);
        }

        for (path, hide, error) in [
            (&target, None, Error::ProtectedAlias),
            (&sibling, Some(source_mount), Error::MountMapping),
        ] {
            let mut native = Native::fixture(home.clone()).unwrap();
            native.fixture_alias(protected.clone(), hide);
            let req = request(&listed, &[path]).unwrap();
            let report = dispatch_with(native, req, &CancelToken::new(), |_| {});
            assert_eq!(report.stopped.unwrap().1.error, error);
            assert!(report.attempts().is_empty());
            assert_eq!(report.unattempted().len(), 1);
            assert_eq!(snapshot(&protected.join("item")), original);
            assert_eq!(snapshot(&target), original);
            assert_eq!(fs::read(src.join("eligible")).unwrap(), b"ok");
        }

        // An eligible sibling and a protected alias in one request: the
        // alias is refused before the sibling's step.
        let mut native = Native::fixture(home.clone()).unwrap();
        native.fixture_alias(protected.clone(), None);
        let req = request(&listed, &[&sibling, &target]).unwrap();
        let stop = listed
            .entry_points()
            .find(target.as_os_str().as_bytes())
            .unwrap();
        let report = dispatch_with(native, req, &CancelToken::new(), |_| {});
        let (at, failure) = report.stopped.unwrap();
        assert_eq!((at, failure.error), (Some(stop), Error::ProtectedAlias));
        assert!(report.attempts().is_empty());
        assert_eq!(report.unattempted().len(), 2);
        assert_eq!(fs::read(src.join("eligible")).unwrap(), b"ok");
        assert_eq!(snapshot(&protected.join("item")), original);

        // Reduce the bind spelling around a read-only branch. A home
        // established later below the source has no identity in this scan.
        // Only the original root's mount views reveal the protected alias.
        fs::set_permissions(&protected, fs::Permissions::from_mode(0o555)).unwrap();
        let reviewed = scan(&[&alias], 1);
        let exclusions = blocked(&reviewed, &[&alias]);
        assert!(exclusions.groups[0].split);
        let cancel = CancelToken::new();
        let split = split_roots(&exclusions.groups).collect();
        let current = Selection::reduced(&reviewed, 2, &exclusions.remaining, &split);
        let reduced = Request::prepare(
            reviewed.clone(),
            current.clone(),
            Protection::Linux,
            &cancel,
        )
        .unwrap();
        assert_eq!(reduced.order.len(), 2);
        fs::set_permissions(&protected, fs::Permissions::from_mode(0o755)).unwrap();
        let late_home = protected.join("home");
        fs::create_dir(&late_home).unwrap();
        let mut native = Native::fixture(late_home).unwrap();
        let report = run(
            AuthorizedRequest::fixture(reduced),
            &current,
            &mut native,
            &cancel,
            |_| {},
        );
        let (at, failure) = report.stopped.unwrap();
        assert_eq!(
            (at, failure.error),
            (Some(exclusions.groups[0].root), Error::ProtectedAlias)
        );
        assert!(report.attempts().is_empty());
        assert_eq!(snapshot(&target), original);
        assert_eq!(fs::read(&sibling).unwrap(), b"ok");

        // Same writable bind, same extra protection, eligible sibling.
        let mut native = Native::fixture(home).unwrap();
        native.fixture_alias(protected.clone(), None);
        let req = request(&listed, &[&sibling]).unwrap();
        let report = dispatch_with(native, req, &CancelToken::new(), |_| {});
        assert_eq!(report.stopped, None);
        assert_eq!(report.counts().removed, 1);
        gone(&src.join("eligible"));
        assert_eq!(snapshot(&protected.join("item")), original);
    });
}

// Only the controller can remove the prearranged upper layer. No paths
// or commands pass over this connection. The grant, cwd and home stay put.
fn change_mount(dir: &Path) {
    use std::io::Read;
    use std::os::unix::net::UnixStream;
    let linux = Linux::new().unwrap();
    let (before, top) = linux.lstat_with_mount(dir).unwrap();
    assert_ne!(before.btime, 0);
    let mut stream = UnixStream::connect(std::env::var_os(CHANGE).unwrap()).unwrap();
    stream.set_read_timeout(Some(UI_WAIT)).unwrap();
    stream.set_write_timeout(Some(UI_WAIT)).unwrap();
    stream.write_all(b"R").unwrap();
    let mut ack = [0];
    stream.read_exact(&mut ack).unwrap();
    assert_eq!(ack, *b"K");
    let (after, lower) = linux.lstat_with_mount(dir).unwrap();
    assert_eq!(before, after);
    assert_ne!(top.unwrap(), lower.unwrap());
    println!(
        "mount ID {:?} -> {:?}, unchanged parent identity and stamp",
        top, lower
    );
}

#[test]
fn mount_identity_transition() {
    if std::env::var_os(CHANGE).is_none() {
        println!("skipping: requires the serial mount change controller");
        return;
    }
    supervise_mounts("execute::linux_fixtures::mount_identity_transition", |m| {
        let home = m.dir.join(&m.lab);
        let src = m.dir.join("src").join(&m.lab);
        let alias = m.dir.join("tree/bind").join(&m.lab);
        fs::create_dir_all(src.join("first/tree")).unwrap();
        let locked = src.join("aa");
        fs::create_dir(&locked).unwrap();
        fs::write(locked.join("held"), b"denied").unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o575)).unwrap();

        for name in [
            "a",
            "b",
            "c",
            "first/listed",
            "first/direct",
            "first/tree/child",
            "upper",
            "lower",
            "during",
        ] {
            fs::write(src.join(name), name).unwrap();
        }
        let upper = alias.join("upper");
        success(&home, request(&scan(&[&upper], 1), &[&upper]).unwrap());
        gone(&src.join("upper"));

        // Keep the first-use parent untouched by the sibling removal.
        let first = alias.join("first");
        let listed = first.join("listed");
        let direct = first.join("direct");
        let tree = first.join("tree");
        let s = scan(&[&alias], 4);
        let file = scan(&[&direct], 1);
        assert_eq!(observed_mount(&s, &listed), observed_mount(&file, &direct));
        let first_listed = request(&s, &[&listed]).unwrap();
        let first_direct = request(&file, &[&direct]).unwrap();
        let first_tree = request(&scan(&[&tree], 1), &[&tree]).unwrap();
        let linux = Linux::new().unwrap();
        let (before, top) = linux.lstat_with_mount(&first).unwrap();
        assert_eq!(top, Some(observed_mount(&s, &listed)));

        // Independently check invalidation of the old table. This path
        // stays on the original volume when the upper bind disappears.
        let stable = src.join("lower");
        let during = src.join("during");
        let original = scan(&[&stable, &during], 1);
        let unchanged = request(&original, &[&stable]).unwrap();
        let mut watching = Native::fixture(home.clone()).unwrap();
        watching.fixture_alias(home.clone(), None);

        let paths = ["a", "aa/held", "b", "c"].map(|p| alias.join(p));
        let req = request(&s, &paths.each_ref().map(PathBuf::as_path)).unwrap();
        let expected = req.order.clone();
        let mut report = None;

        // The other volume's mount changes while this removal is in flight.
        // Its own result is still known.
        let completed = original.entry_points().find(during.as_os_str().as_bytes());
        let completed = original.node(completed.unwrap());
        let attempt = watching.fixture_return(&original, completed, Ok(()), || {
            fs::remove_file(&during).unwrap();
            report = Some(dispatch(&home, req, &CancelToken::new(), |p| {
                if p.phase == Phase::Removing && p.counts.failed == 1 {
                    assert_eq!(p.counts.removed, 1);
                    assert_eq!(p.current, Some(expected[2]));
                    change_mount(&alias);
                }
            }));
        });
        let report = report.unwrap();
        assert_eq!(attempt.uncertainty, None);
        assert_eq!(Outcome::Attempted(attempt).status(), Status::Removed);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(report.stopped.unwrap().1.error, Error::MountChanged);
        assert!(report.partial());
        assert_eq!(report.outcome(1).status(), Status::Denied);
        assert_eq!((report.counts().removed, report.attempts().len()), (1, 2));
        assert_eq!(report.unattempted(), &expected[2..]);
        assert_eq!(fs::read(locked.join("held")).unwrap(), b"denied");
        gone(&src.join("a"));

        // Fresh adapters have no earlier binding or watch. Only the scan
        // can distinguish these parents from their previous mount.
        let (after, lower) = linux.lstat_with_mount(&first).unwrap();
        assert_eq!(before, after);
        assert_ne!(top.unwrap(), lower.unwrap());
        for request in [first_listed, first_direct, first_tree] {
            refused(&home, request, Error::MountChanged);
        }
        let invalidated = dispatch_with(watching, unchanged, &CancelToken::new(), |_| {});
        assert_eq!(invalidated.stopped.unwrap().1.error, Error::MountChanged);
        assert!(invalidated.attempts().is_empty());

        for name in ["b", "c", "first/listed", "first/direct", "first/tree/child"] {
            assert_eq!(fs::read(src.join(name)).unwrap(), name.as_bytes());
        }
        let lower = alias.join("lower");
        success(&home, request(&scan(&[&lower], 2), &[&lower]).unwrap());
        gone(&src.join("lower"));
        println!("first listed, first direct and later mount checks passed");
    });
}
