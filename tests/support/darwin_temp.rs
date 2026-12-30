//! Compiled into the Darwin supervisor only. The same protected tree below
//! the write grant is refused unless the independent reader corroborates it.
use super::*;
use crate::denial_tree::identity;
use crate::platform::{darwin::removal::fixture_temp, user_temp};
use crate::tui::Harness;
use ratatui::crossterm::event::KeyCode;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[derive(Clone, Copy, Debug)]
enum Drift {
    Temp,
    User,
    EnclosingLink,
    Alias,
    Account,
    Mount,
    Lost,
}

struct Lab {
    _dir: tempfile::TempDir,
    home: PathBuf,
    system: PathBuf,
    user: PathBuf,
    temp: PathBuf,
    tree: PathBuf,
    uid: u32,
}

impl Lab {
    fn new(base: &Path) -> Self {
        let dir = tempfile::tempdir_in(base).unwrap();
        let home = dir.path().to_owned();
        let system = home.join("temp.1-system");
        let uid = rustix::process::getuid().as_raw();
        let account = user_temp::account(uid, std::array::from_fn(|i| i as u8), uid).unwrap();
        let temp = account.in_fixture(&system).path().to_owned();
        let user = temp.parent().unwrap().to_owned();
        let tree = temp.join("tmp.example");
        fs::create_dir_all(tree.join("build")).unwrap();

        for path in temp.ancestors().take_while(|p| p.starts_with(&system)) {
            fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
        }

        symlink("private/var", system.join("var")).unwrap();
        fs::create_dir(user.join("C")).unwrap();
        fs::write(temp.join("keep"), b"outside selection").unwrap();
        fs::write(tree.join(".hidden"), b"hidden").unwrap();
        fs::write(tree.join("build/output"), b"output").unwrap();

        Self {
            _dir: dir,
            home,
            system,
            user,
            temp,
            tree,
            uid,
        }
    }

    fn read(&self) -> DarwinTemp {
        fixture_temp(&self.system, self.uid, &CancelToken::new()).unwrap()
    }

    fn scan(&self, roots: &[&Path], reader: Reader) -> Arc<ScanResult> {
        let mut result = scan(roots, reader, 2);
        Arc::get_mut(&mut result).unwrap().darwin_temp = Some(Arc::new(self.read()));
        result
    }

    fn backend(&self) -> Native {
        let mut native = Native::fixture(self.home.clone()).unwrap();
        let system = self.system.clone();
        let uid = self.uid;
        native.read_temp = Some(Arc::new(move |c| fixture_temp(&system, uid, c)));
        native
    }

    fn explorer(
        &self,
        scope: &Path,
        reader: Reader,
        evidence: bool,
    ) -> (Harness, Arc<AtomicUsize>) {
        let mut rt = explorer_runtime(vec![scope.to_owned()], &self.home, reader);
        let uid = self.uid;
        let source = self.system.clone();

        if evidence {
            rt.fixture_temp(move |c| fixture_temp(&source, uid, c));
        }

        let system = self.system.clone();
        let home = self.home.clone();
        let factories = Arc::new(AtomicUsize::new(0));
        let count = factories.clone();
        rt.fixture_sweep(crate::execute::Native::fixture(
            Protection::Darwin,
            move || {
                count.fetch_add(1, Ordering::SeqCst);
                let mut native = Native::fixture(home.clone())?;
                let live = system.clone();
                native.read_temp = Some(Arc::new(move |c| fixture_temp(&live, uid, c)));
                Ok(Box::new(native))
            },
        ));
        let mut t = Harness::with_runtime(rt, 180, 40);
        assert!(t.settle());
        (t, factories)
    }
}

fn select(t: &mut Harness, scope: &Path, path: &Path) {
    if scope == path {
        t.chars("1 ");
    } else {
        mark(t, path);
    }

    assert_eq!(t.app().selection.set.len(), 1);
    t.chars("W");
    assert!(t.pump_until(UI_WAIT, |a| a.confirming_sweep() || a.sweep_blocked()));
}

#[test]
fn relative_roots_keep_the_original_route() {
    supervise(
        "execute::fixtures::temporary::relative_roots_keep_the_original_route",
        |base| {
            let cwd = std::env::current_dir().unwrap();

            for reader in [Reader::Bulk, Reader::Fstatat] {
                let lab = Lab::new(base);
                let outside = lab.home.join("ordinary");
                fs::create_dir(&outside).unwrap();
                fs::write(outside.join("item"), b"untouched").unwrap();
                symlink(&outside, lab.temp.join("redirect")).unwrap();
                let relative = lab.temp.strip_prefix(&cwd).unwrap();
                let parent_step = lab
                    .system
                    .strip_prefix(&cwd)
                    .unwrap()
                    .join("private/..")
                    .join(lab.temp.strip_prefix(&lab.system).unwrap());

                for (scope, allowed) in [
                    (relative.join("redirect/item"), false),
                    (parent_step.join("redirect/item"), false),
                    (relative.join("./tmp.example"), true),
                ] {
                    let (mut t, factories) = lab.explorer(&scope, reader, true);
                    let record = &t.app().result().unwrap().roots()[0];
                    assert_eq!(record.requested.as_os_str(), scope.as_os_str());
                    select(&mut t, &scope, &scope);
                    assert_eq!(t.app().confirming_sweep(), allowed);
                    assert_eq!(t.app().sweep_blocked(), !allowed);

                    if allowed {
                        assert!(t.render().contains("[ Cancel ]    Delete"));
                        t.key(KeyCode::Enter);
                    }

                    assert_eq!(factories.load(Ordering::SeqCst), 0);
                }

                assert_eq!(fs::read(outside.join("item")).unwrap(), b"untouched");
            }
        },
    );
}

// Called inside the bounded no-peer fixture. A hard-linked FIFO needs
// both the exact stored name and the temporary directory observation.
pub(super) fn named_pipe(base: &Path, reader: Reader) {
    let lab = Lab::new(base);
    let pipe = lab.temp.join("channel");
    let peer = lab.home.join("peer");
    fifo(&pipe);
    fs::hard_link(&pipe, &peer).unwrap();
    let original = identity(&peer);

    let (mut blocked, factories) = lab.explorer(&lab.temp, reader, false);
    select(&mut blocked, &lab.temp, &pipe);
    assert!(blocked.app().sweep_blocked());
    assert!(blocked.render().contains("Protected location"));
    assert_eq!(factories.load(Ordering::SeqCst), 0);
    drop(blocked);

    let (mut t, factories) = lab.explorer(&lab.temp, reader, true);
    let generation = t.app().generation;
    select(&mut t, &lab.temp, &pipe);
    let screen = t.render();
    let warning = "Temporary files may still be in use.";
    let risk = "Removing pipe names can disrupt jobs.";
    assert!(
        screen.contains("1 entry · 1 root · 1 named pipe"),
        "{screen}"
    );
    assert!(
        screen.contains(warning) && screen.contains(risk),
        "{screen}"
    );

    t.resize(40, 10);
    let mut compact = t.render();

    for _ in 0..6 {
        assert!(compact.contains("[ Cancel ]    Delete"), "{compact}");
        assert!(compact.contains(risk), "{compact}");

        if compact.contains(warning) {
            break;
        }

        t.key(KeyCode::Down);
        compact = t.render();
    }

    assert!(compact.contains(warning), "{compact}");
    t.key(KeyCode::Enter);
    assert_eq!(factories.load(Ordering::SeqCst), 0);
    assert_eq!(identity(&pipe), original);
    assert_eq!(fs::symlink_metadata(&peer).unwrap().nlink(), 2);

    t.chars("W");
    assert!(t.pump_until(UI_WAIT, |a| a.confirming_sweep()));
    confirm(&mut t);
    assert!(t.pump_until(UI_WAIT, |a| a.sweep_refreshed()));
    assert!(t.settle());
    let receipt = t.app().sweep_receipt();
    assert_eq!(receipt.stopped, None, "{receipt:?}");
    assert_eq!(receipt.attempts().len(), 1);
    assert_eq!(receipt.counts().removed, 1);
    assert_eq!(factories.load(Ordering::SeqCst), 1);
    assert_eq!(t.app().generation, generation + 1);
    assert!(!pipe.try_exists().unwrap());
    assert_eq!(identity(&peer), original);
    assert_eq!(fs::symlink_metadata(&peer).unwrap().nlink(), 1);
}

#[test]
fn reviewed_names_only() {
    supervise(
        "execute::fixtures::temporary::reviewed_names_only",
        |base| {
            for reader in [Reader::Bulk, Reader::Fstatat] {
                let lab = Lab::new(base);
                check_review(&lab, reader, &lab.temp, false);
                let lab = Lab::new(base);
                check_review(&lab, reader, &lab.tree, false);
                let lab = Lab::new(base);
                check_review(&lab, reader, &lab.user, false);
                let lab = Lab::new(base);
                check_review(&lab, reader, &lab.user, true);
            }
        },
    );
}

fn check_review(lab: &Lab, reader: Reader, scope: &Path, single: bool) {
    let output = lab.tree.join("build/output");
    let selected = if single { &output } else { &lab.tree };
    let reviewed = [
        lab.tree.join(".hidden"),
        output.clone(),
        lab.tree.join("build"),
        lab.tree.clone(),
    ];
    let order = if single { &reviewed[1..2] } else { &reviewed };
    let survivors = [lab.temp.clone(), lab.temp.join("keep"), lab.user.join("C")];
    let before = survivors.each_ref().map(|p| identity(p));
    let enclosing = [identity(&lab.tree), identity(&reviewed[2])];

    let (mut blocked, factories) = lab.explorer(scope, reader, false);
    select(&mut blocked, scope, selected);
    assert!(blocked.app().sweep_blocked());
    assert!(blocked.render().contains("Protected location"));
    assert_eq!(factories.load(Ordering::SeqCst), 0);
    drop(blocked);

    let (mut t, factories) = lab.explorer(scope, reader, true);
    let generation = t.app().generation;
    select(&mut t, scope, selected);
    let screen = t.render();
    assert!(screen.contains("[ Cancel ]    Delete"), "{screen}");
    t.key(KeyCode::Enter);
    assert_eq!(factories.load(Ordering::SeqCst), 0);
    assert!(reviewed.iter().all(|p| p.exists()));
    t.chars("W");
    assert!(t.pump_until(UI_WAIT, |a| a.confirming_sweep()));
    confirm(&mut t);
    assert!(t.pump_until(UI_WAIT, |a| a.sweep_refreshed()));
    assert!(t.settle());
    assert_eq!(t.app().generation, generation + 1);

    for _ in 0..2 {
        let receipt = t.app().sweep_receipt();
        assert_eq!(receipt.stopped, None, "{receipt:?}");
        assert_eq!(receipt.attempts().len(), order.len());
        assert_eq!(receipt.counts().removed, order.len());
        let paths = receipt.entries().map(|(id, outcome)| {
            assert_eq!(outcome.status(), Status::Removed);
            receipt.request.scan().node(id).path()
        });
        assert!(paths.eq(order.iter().cloned()));
        assert!(
            t.render()
                .contains(&format!("{} confirmed removed", order.len()))
        );
        t.key(KeyCode::Esc);
        t.chars("V");
    }

    assert_eq!(factories.load(Ordering::SeqCst), 1);
    assert!(order.iter().all(|p| !p.try_exists().unwrap()));
    assert_eq!(survivors.each_ref().map(|p| identity(p)), before);
    assert_eq!(fs::read(&survivors[1]).unwrap(), b"outside selection");

    if single {
        assert_eq!([identity(&lab.tree), identity(&reviewed[2])], enclosing);
        assert_eq!(fs::read(&reviewed[0]).unwrap(), b"hidden");
    }
}

fn run_native(req: Request, native: &mut Native, progress: impl FnMut(Progress)) -> Report {
    let selection = req.selected.clone();
    run(
        AuthorizedRequest::fixture(req),
        &selection,
        native,
        &CancelToken::new(),
        progress,
    )
}

#[test]
fn links_and_independent_roots() {
    supervise(
        "execute::fixtures::temporary::links_and_independent_roots",
        |base| {
            let sentinel = base.parent().unwrap().parent().unwrap().join("outside");
            let original = identity(&sentinel);

            for reader in [Reader::Bulk, Reader::Fstatat] {
                let lab = Lab::new(base);
                let link = lab.temp.join("link");
                let hard = lab.temp.join("hard");
                let partner = lab.home.join("partner");
                fs::write(&partner, b"other name").unwrap();
                let allocation = identity(&partner);
                symlink(&sentinel, &link).unwrap();
                fs::hard_link(&partner, &hard).unwrap();

                let s = lab.scan(&[&link, &hard], reader);
                let req = request(&s, &[&link, &hard]).unwrap();
                let r = run_native(req, &mut lab.backend(), |_| {});
                assert_eq!(r.stopped, None, "{r:?}");
                assert_eq!(r.attempts().len(), 2);
                assert_eq!(r.counts().removed, 2);

                for p in [&link, &hard] {
                    assert_eq!(
                        fs::symlink_metadata(p).unwrap_err().kind(),
                        std::io::ErrorKind::NotFound
                    );
                }

                assert_eq!(identity(&sentinel), original);
                assert_eq!(fs::read(&sentinel).unwrap(), b"untouched");
                assert_eq!(identity(&partner), allocation);
                assert_eq!(fs::metadata(&partner).unwrap().nlink(), 1);
                assert_eq!(fs::read(&partner).unwrap(), b"other name");

                // Even when the scan knew T, an independent operation needs no
                // temp evidence and must not call that reader at all.
                let s = lab.scan(&[&lab.home], reader);
                let req = request(&s, &[&partner]).unwrap();
                assert!(req.darwin_temp.is_none());
                let mut native = lab.backend();
                native.read_temp = Some(Arc::new(|_| panic!("unrelated temp lookup")));
                let r = run_native(req, &mut native, |_| {});
                assert_eq!(r.stopped, None);
                assert_eq!(r.counts().removed, 1);
            }
        },
    );
}

fn replace_above(parent: &Path, child: &str) {
    let saved = parent.with_extension("saved");
    let before = identity(parent);
    let preserved = identity(&parent.join(child));
    fs::rename(parent, &saved).unwrap();
    fs::create_dir(parent).unwrap();
    fs::set_permissions(parent, fs::Permissions::from_mode(0o700)).unwrap();
    fs::rename(saved.join(child), parent.join(child)).unwrap();
    assert_ne!(identity(parent), before);
    assert_eq!(identity(&parent.join(child)), preserved);
}

fn drift(lab: &Lab, kind: Drift, active: &AtomicBool) {
    match kind {
        Drift::Temp => replace_above(&lab.temp, "tmp.example"),
        Drift::User => replace_above(&lab.user, "T"),
        Drift::EnclosingLink => {
            let moved = lab.home.join("moved");
            fs::rename(&lab.tree, &moved).unwrap();
            symlink(&moved, &lab.tree).unwrap();
        }
        Drift::Alias => {
            fs::rename(lab.system.join("var"), lab.system.join("old-var")).unwrap();
            symlink("private/var", lab.system.join("var")).unwrap();
        }
        Drift::Account | Drift::Mount | Drift::Lost => active.store(true, Ordering::SeqCst),
    }
}

#[test]
fn binding_loss_before_and_between_calls() {
    supervise(
        "execute::fixtures::temporary::binding_loss_before_and_between_calls",
        |base| {
            for reader in [Reader::Bulk, Reader::Fstatat] {
                for kind in [
                    Drift::Temp,
                    Drift::User,
                    Drift::EnclosingLink,
                    Drift::Alias,
                    Drift::Account,
                    Drift::Mount,
                    Drift::Lost,
                ] {
                    check_drift(base, reader, kind, false);
                    check_drift(base, reader, kind, true);
                }
            }
        },
    );
}

fn changing_backend(lab: &Lab, kind: Drift, active: Arc<AtomicBool>) -> Native {
    let mut native = lab.backend();
    let read = native.read_temp.take().unwrap();
    native.read_temp = Some(Arc::new(move |c| {
        let mut current = read(c)?;

        if active.load(Ordering::SeqCst) {
            match kind {
                Drift::Account => {
                    let uid = current.account.uid() + 1;
                    current.account = user_temp::account(uid, [42; 16], uid).unwrap();
                }
                Drift::Mount => current.volume[0] ^= 1,
                Drift::Lost => return None,
                _ => unreachable!(),
            }
        }

        Some(current)
    }));
    native
}

fn build_stamp(path: &Path) -> (u64, i64, i64, i64, i64) {
    let m = fs::symlink_metadata(path).unwrap();
    assert!(m.is_dir());
    (
        m.ino(),
        m.mtime(),
        m.mtime_nsec(),
        m.ctime(),
        m.ctime_nsec(),
    )
}

fn check_drift(base: &Path, reader: Reader, kind: Drift, late: bool) {
    let lab = Lab::new(base);
    let build = lab.tree.join("build");

    // Never follow the substituted enclosing link in the survivor checks.
    let after = match kind {
        Drift::EnclosingLink => lab.home.join("moved/build"),
        _ => build.clone(),
    };

    let first = if late {
        build.join("a")
    } else {
        lab.home.join("a")
    };

    let second = build.join("output");
    let last = lab.home.join("z");
    fs::write(&first, b"first").unwrap();
    fs::write(&last, b"last").unwrap();
    let kept = [identity(&second), identity(&last)];
    let s = lab.scan(&[&lab.home], reader);
    let req = request(&s, &[&first, &second, &last]).unwrap();
    assert_eq!(req.scan().node(req.order()[0]).path(), first);
    assert!(req.darwin_temp.is_some());
    let active = Arc::new(AtomicBool::new(false));
    let mut native = changing_backend(&lab, kind, active.clone());

    if !late {
        drift(&lab, kind, &active);
    }

    let mut changed = false;
    let r = run_native(req, &mut native, |p| {
        if late && !changed && p.counts.removed == 1 && p.phase == Phase::Removing {
            // Cached build keeps its inode and both timestamps.
            let stamp = build_stamp(&build);
            drift(&lab, kind, &active);
            assert_eq!(build_stamp(&after), stamp);
            changed = true;
        }
    });
    let count = usize::from(late);
    assert_eq!(changed, late);
    assert!(r.stopped.is_some(), "{reader:?} {kind:?} late={late}");
    assert_ne!(r.stopped.unwrap().1.error, Error::Internal);
    assert_eq!(r.attempts().len(), count, "{r:?}");
    assert_eq!(r.counts().removed, count);
    assert_eq!(r.counts().unattempted, 3 - count);
    assert_eq!(r.partial(), late);

    if late {
        assert!(!after.join("a").try_exists().unwrap());
    } else {
        assert_eq!(fs::read(first).unwrap(), b"first");
    }

    let second = after.join("output");
    assert_eq!([identity(&second), identity(&last)], kept);
    assert_eq!(fs::read(&second).unwrap(), b"output");
    assert_eq!(fs::read(&last).unwrap(), b"last");
}

#[test]
fn account_owner_spelling_and_missing_directory() {
    supervise(
        "execute::fixtures::temporary::account_owner_spelling_and_missing_directory",
        |base| {
            let lab = Lab::new(base);
            let cancel = CancelToken::new();
            let observe = || fixture_temp(&lab.system, lab.uid, &cancel);
            let expected = observe().unwrap();
            let other = lab.uid + 1;
            let wrong = user_temp::account(other, std::array::from_fn(|i| i as u8), other)
                .unwrap()
                .in_fixture(&lab.system);
            fs::create_dir_all(wrong.path()).unwrap();

            for path in [wrong.path(), wrong.path().parent().unwrap()] {
                fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
                assert_eq!(fs::metadata(path).unwrap().uid(), lab.uid);
            }

            assert!(fixture_temp(&lab.system, other, &cancel).is_none());

            let saved = lab.user.join("saved");
            fs::rename(&lab.temp, &saved).unwrap();
            assert!(observe().is_none());
            assert!(!lab.temp.try_exists().unwrap());
            symlink(&saved, &lab.temp).unwrap();
            assert!(observe().is_none());
            fs::rename(&lab.temp, lab.user.join("link")).unwrap();
            let lowercase = lab.user.join("t");
            fs::rename(&saved, &lowercase).unwrap();
            assert!(observe().is_none());
            fs::rename(&lowercase, &lab.temp).unwrap();
            assert_eq!(observe().unwrap(), expected);

            // The expected target is a strict prefix of the substitute.
            fs::rename(lab.system.join("var"), lab.system.join("saved")).unwrap();
            symlink("private/var-extra", lab.system.join("var")).unwrap();
            assert!(observe().is_none());
        },
    );
}

#[test]
fn split_review_keeps_the_original_temp_guard() {
    supervise(
        "execute::fixtures::temporary::split_review_keeps_the_original_temp_guard",
        |base| {
            for reader in [Reader::Bulk, Reader::Fstatat] {
                let lab = Lab::new(base);
                let locked = lab.tree.join("build");
                fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
                let first = lab.home.join("a");
                let hidden = lab.tree.join(".hidden");
                fs::write(&first, b"first").unwrap();
                let s = lab.scan(&[&lab.home], reader);
                let id = |p: &Path| s.entry_points().find(p.as_os_str().as_bytes()).unwrap();
                let root = id(&lab.tree);
                let original = Selection::capture(&s, 1, &[id(&first), root].into());
                let cancel = CancelToken::new();
                let Preparation::Blocked(blocked) =
                    Request::prepare_with(s.clone(), original, Protection::Darwin, &cancel, |_| {})
                        .unwrap()
                else {
                    panic!("read-only subtree reached confirmation")
                };
                assert_eq!(blocked.remaining, [id(&first), id(&hidden)].into());
                let guards = split_roots(&blocked.groups).collect();
                assert_eq!(guards, [root].into());
                let reduced = Selection::reduced(&s, 2, &blocked.remaining, &guards);
                let req =
                    Request::prepare(s.clone(), reduced, Protection::Darwin, &cancel).unwrap();
                assert_eq!(req.order(), [id(&first), id(&hidden)]);
                assert!(req.darwin_temp.is_some());

                // The selected file has not changed, but its kept parent has.
                fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
                replace_above(&lab.tree, ".hidden");
                let report = run_native(req, &mut lab.backend(), |_| {});
                assert_eq!(report.stopped.unwrap().0, Some(root));
                assert!(report.attempts().is_empty());
                assert_eq!(report.counts().unattempted, 2);
                assert_eq!(fs::read(first).unwrap(), b"first");
                assert_eq!(fs::read(hidden).unwrap(), b"hidden");
            }
        },
    );
}

// One unavailable observation, then healthy again. A retry could succeed
// and is therefore observable in both the read count and the call log.
fn lose_read(native: &mut Native, at: usize) -> Arc<AtomicUsize> {
    let read = native.read_temp.take().unwrap();
    let count = Arc::new(AtomicUsize::new(0));
    let counter = count.clone();
    native.read_temp = Some(Arc::new(move |c| {
        if counter.fetch_add(1, Ordering::SeqCst) + 1 == at {
            return None;
        }

        read(c)
    }));
    count
}

#[test]
fn changed_folder_needs_a_fresh_binding_with_three_descriptors() {
    supervise(
        "execute::fixtures::temporary::changed_folder_needs_a_fresh_binding_with_three_descriptors",
        |base| {
            for reader in [Reader::Bulk, Reader::Fstatat] {
                for loss in [false, true] {
                    let lab = Lab::new(base);
                    let changed = lab.tree.join("build");
                    let later = lab.temp.join("z");
                    fs::write(&later, b"later").unwrap();
                    epoch_dir(&lab.tree, false);
                    let s = lab.scan(&[&lab.temp], reader);
                    let req = request(&s, &[&changed, &later]).unwrap();
                    continuation::touch_folder(&changed);
                    let mut native = lab.backend();
                    // Startup succeeds. The changed-folder check must not use
                    // that observation to continue with the independent file.
                    let reads = loss.then(|| lose_read(&mut native, 2));
                    let r =
                        with_three_descriptors(&lab.home, || run_native(req, &mut native, |_| {}));
                    assert_eq!(fs::read(changed.join("output")).unwrap(), b"output");

                    if let Some(reads) = reads {
                        assert_eq!(reads.load(Ordering::SeqCst), 2);
                        assert_eq!(r.stopped.unwrap().1.error, Error::UnverifiedTemp);
                        assert_eq!(r.counts().unattempted, 3);
                        assert!(r.attempts().is_empty());
                        assert_eq!(fs::read(&later).unwrap(), b"later");
                    } else {
                        assert_eq!(r.stopped, None, "{r:?}");
                        assert_eq!(r.counts().skipped, 2);
                        assert_eq!(r.counts().removed, 1);
                        assert_eq!(r.attempts().len(), 1);
                        assert!(!later.try_exists().unwrap());
                    }
                }
            }
        },
    );
}

#[test]
fn denial_and_success_require_independent_postchecks() {
    supervise(
        "execute::fixtures::temporary::denial_and_success_require_independent_postchecks",
        |base| {
            for reader in [Reader::Bulk, Reader::Fstatat] {
                // 1 startup, 2 binding, 3 postcheck, 4 fresh binding after denial.
                for (deny, lose) in [
                    (true, None),
                    (true, Some(4)),
                    (true, Some(3)),
                    (false, Some(3)),
                ] {
                    let lab = Lab::new(base);
                    let parent = lab.tree.join("build");
                    let first = parent.join("output");
                    let later = lab.home.join("z");
                    fs::write(&later, b"later").unwrap();

                    if deny {
                        fs::set_permissions(&parent, fs::Permissions::from_mode(0o575)).unwrap();
                    }

                    let s = lab.scan(&[&lab.home], reader);
                    let req = request(&s, &[&first, &later]).unwrap();
                    let mut native = lab.backend();
                    let reads = lose.map(|at| lose_read(&mut native, at));
                    let r = run_native(req, &mut native, |_| {});
                    let attempt = r.attempts()[0];

                    if deny {
                        fs::set_permissions(&parent, fs::Permissions::from_mode(0o755)).unwrap();
                        assert!(matches!(attempt.call, Err(libc::EACCES | libc::EPERM)));
                        assert_eq!(fs::read(first).unwrap(), b"output");
                    } else {
                        assert_eq!(attempt.call, Ok(()));
                        assert_eq!(attempt.observed, Observation::Absent);
                        assert!(!first.try_exists().unwrap());
                    }

                    if let Some(reads) = reads {
                        assert_eq!(Some(reads.load(Ordering::SeqCst)), lose);
                        assert_eq!(attempt.uncertainty, Some(Error::UnverifiedTemp));
                        assert!(r.stopped.is_some());
                        assert_eq!(r.attempts().len(), 1);
                        assert_eq!(r.counts().uncertain, 1);
                        assert_eq!(r.counts().unattempted, 1);
                        assert_eq!(r.counts().removed, 0);
                        assert_eq!(fs::read(later).unwrap(), b"later");
                    } else {
                        assert_eq!(r.stopped, None);
                        assert_eq!(r.attempts().len(), 2);
                        assert_eq!(attempt.observed, Observation::VerifiedRemains);
                        assert_eq!(r.outcome(0).status(), Status::Denied);
                        assert_eq!(r.outcome(1).status(), Status::Removed);
                        assert!(!later.try_exists().unwrap());
                    }
                }
            }
        },
    );
}
