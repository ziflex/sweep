//! Scope changes through the actual driver, without native discovery.

use super::*;
use std::os::unix::ffi::OsStringExt;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use sweep::platform::Platform;

const HOME: &str = "/home/u";
const PROJECT: &str = "/work/project";
const ARCHIVE: &str = "/work/project/archive";
const PROJECT_SIZE: u64 = 128 << 20;

fn preview(t: &mut Harness, keys: &str) -> String {
    t.chars("O");
    assert!(t.render().contains("Change scope"));
    t.chars(keys);
    t.key(KeyCode::Enter);
    t.render()
}

fn directory(t: &mut Harness, path: &str) -> String {
    assert!(preview(t, "jj").contains("absolute path"));
    t.chars(path);
    t.key(KeyCode::Enter);
    t.render()
}

fn confirm(t: &mut Harness) {
    t.key(KeyCode::Right);
    assert!(t.render().contains("[Scan]"));
    t.key(KeyCode::Enter);
    assert!(t.app().phase.scanning());
}

fn default_targets(driver: &DriverEnv) -> sweep::targets::Resolution {
    sweep::targets::resolve_observed(
        driver.platform,
        HOME.into(),
        &*driver.getenv,
        &*driver.read_file,
        None,
        &|| false,
    )
}

fn installed(t: &mut Harness, scope: &Scope, roots: &[PathBuf], bytes: u64, title: &str) {
    assert!(t.settle());
    let data = t.app().data.as_ref().unwrap();
    assert_eq!(&data.request.scope, scope);
    assert_eq!(data.generation, t.app().generation);
    assert_eq!(data.result.totals().allocated, bytes);
    assert!(data.complete());
    assert!(
        data.result
            .roots()
            .iter()
            .map(|r| r.requested.as_os_str())
            .eq(roots.iter().map(|p| p.as_os_str()))
    );
    assert!(t.app().analysis().unwrap().belongs_to(&data.result));
    t.chars("1");
    let frame = t.render();
    let allocated = format!("Allocated {}", sweep::report::format_bytes(bytes));
    assert!(
        frame.contains(title)
            && frame.contains("Complete for this scope")
            && frame.contains(&allocated),
        "{frame}"
    );
}

fn check_cargo_only_defaults(t: &mut Harness, resolved: &sweep::targets::Resolution) {
    let roots: Vec<_> = resolved.targets().iter().map(|r| r.path.clone()).collect();
    let missing: Vec<_> = resolved
        .targets()
        .iter()
        .filter(|r| r.path != Path::new("/home/u/.cargo"))
        .map(|r| r.id)
        .collect();
    assert!(!missing.is_empty());
    let heading = format!("Default targets (1 present, {} absent)", missing.len());
    installed(t, &Scope::Defaults, &roots, 30, &heading);
    assert_eq!(t.app().data.as_ref().unwrap().not_present, missing);
}

fn switch_from_home_to_project(t: &mut Harness, fs: &MemFs, started: SystemTime) {
    let home = res(t);
    let opened = fs.opened().len();
    let mut gate = fs.gate_resolve(PROJECT);
    assert!(directory(t, PROJECT).contains(PROJECT));
    confirm(t);
    gate.entered.recv_timeout(WAIT).unwrap();

    // The active scope and its totals stay together until the new scan installs.
    let pending = t.render();
    assert!(
        pending.contains("Home directory") && pending.contains("Allocated 70 B"),
        "{pending}"
    );
    assert!(Arc::ptr_eq(&home, &res(t)));
    gate.release();
    install_at(t, started);
    let scope = Scope::Paths(vec![PROJECT.into()]);
    installed(t, &scope, &[PROJECT.into()], PROJECT_SIZE, "Selected path");
    assert_eq!(
        &fs.opened()[opened..],
        [PROJECT.as_bytes(), ARCHIVE.as_bytes()]
    );
    assert!(locate::find(&res(t), b"/work/neighbor").is_none());
}

fn filter_old_trees(t: &mut Harness) {
    use sweep::report::{AgeFilter, AgeSource};

    t.chars("2f100MiB");
    t.key(KeyCode::Up);
    t.key(KeyCode::Up);
    t.chars("30d");
    t.key(KeyCode::Right);
    t.key(KeyCode::Enter);
    assert!(t.settle());
    let age = AgeFilter::parse(Some("30d"), None)
        .unwrap()
        .with_source(AgeSource::Tree);
    assert_eq!(t.app().filter.min_size, 100 << 20);
    assert_eq!(t.app().filter.age, age);
}

#[test]
fn defaults_home_project_and_previous_paths_keep_filters_across_refresh() {
    const EDIT: &str = "/work/project/archive/edited";
    const DAY: i64 = 86_400_000_000_000;
    let now = MEMFS_TIME_NS + 40 * DAY;
    let started = UNIX_EPOCH + Duration::from_nanos(now as u64);

    for platform in [Platform::Darwin, Platform::Linux] {
        let fs = Arc::new(MemFs::new());
        fs.file("/home/u/.cargo/tool", 30, 30)
            .file("/home/u/other/data", 40, 40)
            .file("/work/project/archive/data", PROJECT_SIZE, PROJECT_SIZE)
            .file("/work/neighbor/private", 2 * PROJECT_SIZE, 2 * PROJECT_SIZE);
        let mut cfg = config(&[]);
        cfg.platform = platform;
        cfg.request.scope = Scope::Defaults;
        let driver = DriverEnv { platform, ..env() };
        let resolved = default_targets(&driver);
        let mut t = Harness::new(Engine::new(fs.clone(), 2), cfg, driver, 40, 10);
        install_at(&mut t, started);
        check_cargo_only_defaults(&mut t, &resolved);
        assert_eq!(fs.opened(), [b"/home/u/.cargo".to_vec()]);

        preview(&mut t, "j");
        confirm(&mut t);
        install_at(&mut t, started);
        installed(
            &mut t,
            &Scope::Home(HOME.into()),
            &[HOME.into()],
            70,
            "Home directory",
        );

        switch_from_home_to_project(&mut t, &fs, started);
        filter_old_trees(&mut t);
        assert_eq!(highlighted_path(&t), ARCHIVE);
        let filter = t.app().filter.clone();
        let old = res(&t);
        t.chars("Fdata");
        t.key(KeyCode::Enter);
        assert!(t.settle());
        assert_eq!(highlighted_path(&t), "/work/project/archive/data");

        preview(&mut t, "");
        confirm(&mut t);
        install_at(&mut t, started);
        check_cargo_only_defaults(&mut t, &resolved);
        assert!(t.app().search.input.is_empty() && t.app().search.list.rows.is_none());
        assert_eq!(t.app().filter, filter);

        fs.file(EDIT, 1, 1).set_mtime(EDIT, now - DAY);
        assert!(preview(&mut t, "jjj").contains(PROJECT));
        confirm(&mut t);
        install_at(&mut t, started);
        let scope = Scope::Paths(vec![PROJECT.into()]);
        installed(
            &mut t,
            &scope,
            &[PROJECT.into()],
            PROJECT_SIZE + 1,
            "Selected path",
        );
        assert!(!Arc::ptr_eq(&old, &res(&t)));
        t.chars("2");
        assert_eq!(t.app().filter, filter);
        assert_eq!(t.app().list_len(), 0, "the new edit makes this tree recent");

        fs.set_mtime(EDIT, MEMFS_TIME_NS);
        t.chars("r");
        install_at(&mut t, started);
        assert_eq!(highlighted_path(&t), ARCHIVE);

        t.chars("R");
        install_at(&mut t, started);
        installed(
            &mut t,
            &Scope::Paths(vec![ARCHIVE.into()]),
            &[ARCHIVE.into()],
            PROJECT_SIZE + 1,
            "Selected path",
        );
        t.chars("Fedited");
        t.key(KeyCode::Enter);
        assert!(t.settle());
        assert_eq!(highlighted_path(&t), EDIT);
        t.chars("q");
        assert_eq!(t.app().exit, Some(0));
    }
}

#[test]
fn projects_home_defaults_and_previous_paths_use_exact_native_roots() {
    let raw = b"/projects/\xff";
    let projects = vec![
        PathBuf::from(std::ffi::OsString::from_vec(raw.to_vec())),
        "/second".into(),
        "/second".into(),
    ];
    let home = Scope::Home(HOME.into());
    let paths = Scope::Paths(projects.clone());

    for platform in [Platform::Darwin, Platform::Linux] {
        let fs = Arc::new(MemFs::new());
        fs.mkdir_all_raw(raw)
            .file_raw(b"/projects/\xff/x", 11, 11)
            .file("/second/y", 12, 12)
            .file("/home/u/.cargo/bin/tool", 30, 30)
            .file("/home/u/Documents/other", 40, 40);
        let mut cfg = config(&[]);
        cfg.platform = platform;
        cfg.request.scope = paths.clone();
        let driver = DriverEnv { platform, ..env() };
        let resolved = default_targets(&driver);
        let defaults: Vec<_> = resolved.targets().iter().map(|r| r.path.clone()).collect();
        let mut t = Harness::new(Engine::new(fs.clone(), 2), cfg, driver, 100, 18);
        let mut offset = 0;

        let mut opened = |expected: &[&[u8]]| {
            let paths = fs.opened();
            let mut actual = paths[offset..].to_vec();
            offset = paths.len();
            actual.sort();
            assert_eq!(actual, expected);
        };

        installed(&mut t, &paths, &projects, 23, "Selected paths (3)");
        opened(&[raw, b"/second"]);
        assert!(t.render().contains("O Change scope"));
        assert!(preview(&mut t, "j").contains(HOME));
        confirm(&mut t);
        installed(&mut t, &home, &[HOME.into()], 70, "Home directory");
        opened(&[
            b"/home/u",
            b"/home/u/.cargo",
            b"/home/u/.cargo/bin",
            b"/home/u/Documents",
        ]);

        for _ in 0..2 {
            t.chars("r");
            installed(&mut t, &home, &[HOME.into()], 70, "Home directory");
            opened(&[
                b"/home/u",
                b"/home/u/.cargo",
                b"/home/u/.cargo/bin",
                b"/home/u/Documents",
            ]);
        }

        assert!(preview(&mut t, "").contains("Preview · Default targets"));
        confirm(&mut t);
        installed(&mut t, &Scope::Defaults, &defaults, 30, "Default targets");
        opened(&[b"/home/u/.cargo", b"/home/u/.cargo/bin"]);
        let labels = &t.app().data.as_ref().unwrap().labels;
        assert!(
            labels
                .iter()
                .map(|l| l.id.as_str())
                .eq(resolved.targets().iter().map(|target| target.id))
        );
        assert!(preview(&mut t, "").contains("r to rescan"));
        t.key(KeyCode::Esc);

        fs.modify("/second/y", 50);
        let frame = preview(&mut t, "jjj");
        assert!(
            frame.contains("/projects/") && frame.matches("/second").count() == 2,
            "{frame}"
        );
        confirm(&mut t);
        installed(&mut t, &paths, &projects, 61, "Selected paths (3)");
        opened(&[raw, b"/second"]);
        assert!(t.app().data.as_ref().unwrap().labels.is_empty());

        preview(&mut t, "");
        confirm(&mut t);
        installed(&mut t, &Scope::Defaults, &defaults, 30, "Default targets");
        opened(&[b"/home/u/.cargo", b"/home/u/.cargo/bin"]);
        preview(&mut t, "j");
        confirm(&mut t);
        installed(&mut t, &home, &[HOME.into()], 70, "Home directory");
        opened(&[
            b"/home/u",
            b"/home/u/.cargo",
            b"/home/u/.cargo/bin",
            b"/home/u/Documents",
        ]);
    }
}

#[test]
fn highlighted_rescan_saves_paths_and_home_is_distinct_from_the_same_directory() {
    let fs = Arc::new(MemFs::new());
    fs.file("/home/u/item", 8, 8).file("/project/item", 2, 2);
    let mut t = ready(&fs, &[HOME, "/project"], 100, 18);
    t.chars("R");
    let explicit = Scope::Paths(vec![HOME.into()]);
    installed(&mut t, &explicit, &[HOME.into()], 8, "Selected path ·");
    assert!(preview(&mut t, "jjj").contains("/project"));
    t.key(KeyCode::Esc);
    t.key(KeyCode::Esc);
    let generation = t.app().generation;
    assert!(directory(&mut t, "~").contains("r to rescan"));
    assert_eq!(t.app().generation, generation);
    t.key(KeyCode::Esc);
    t.key(KeyCode::Esc);
    preview(&mut t, "j");
    confirm(&mut t);
    installed(
        &mut t,
        &Scope::Home(HOME.into()),
        &[HOME.into()],
        8,
        "Home directory",
    );
    assert!(preview(&mut t, "jjj").contains("1. /home/u"));
    confirm(&mut t);
    installed(&mut t, &explicit, &[HOME.into()], 8, "Selected path ·");
}

#[test]
fn dismissal_and_literal_editing_are_passive_even_with_probes_enabled() {
    let fs = fixture();
    let count = Arc::new(AtomicUsize::new(0));
    let mut driver = env();
    let reads = count.clone();
    driver.read_file = Arc::new(move |_, _| {
        reads.fetch_add(1, Ordering::SeqCst);
        Ok(sweep::targets::ConfigRead::absent())
    });
    let probes = count.clone();
    driver.probe = Arc::new(move |_, _, _| {
        probes.fetch_add(1, Ordering::SeqCst);
        None
    });
    let mut cfg = config(&["/r"]);
    cfg.request.probe = true;
    let mut t = Harness::new(Engine::new(fs.clone(), 2), cfg, driver, 100, 18);
    assert!(t.settle());
    let before = t.render();
    let baseline = count.load(Ordering::SeqCst);
    let opened = fs.opened();
    assert!(baseline > 0);
    preview(&mut t, "");
    t.key(KeyCode::End);
    t.key(KeyCode::Esc);
    t.key(KeyCode::Esc);
    let path = format!("~//qOrRWjk $({})/tail", "abcdefgh".repeat(24));
    directory(&mut t, &path);
    t.resize(40, 10);
    assert!(t.render().contains("/home/u/qOrRWjk"));
    t.key(KeyCode::End);
    let last = t.render();
    assert!(last.contains("/tail") && last.contains("0 below"), "{last}");
    t.resize(100, 18);

    for _ in 0..3 {
        t.key(KeyCode::Esc);
    }

    assert_eq!(t.render(), before);
    assert_eq!(t.app().generation, 1);
    assert_eq!(opened, fs.opened());
    assert_eq!(baseline, count.load(Ordering::SeqCst));
    t.chars("FO");
    assert_eq!(t.app().search.input, "O");
    t.key(KeyCode::Esc);
    t.chars("7O");
    assert_eq!(t.app().view, View::Review);
    assert_eq!(t.app().mode, Mode::Normal);
}

#[test]
fn directory_preview_uses_the_edited_path_and_keeps_scan_settings() {
    let fs = Arc::new(MemFs::new());
    fs.mkdir_all("/r")
        .file("/home/u/q O/visible", 13, 13)
        .file("/home/u/q O/cache/item", 7, 7)
        .file("/home/u/.cargo/other", 19, 19);
    let mut cfg = config(&["/r"]);
    cfg.request.exclude_raw = vec!["cache".into()];
    cfg.request.exclude = Exclude::new(&cfg.request.exclude_raw).unwrap();
    cfg.request.cross_devices = true;
    cfg.request.probe = true;
    let mut driver = env();
    driver.probe = Arc::new(|_, _, _| None);
    let mut t = Harness::new(Engine::new(fs.clone(), 2), cfg, driver, 80, 18);
    assert!(t.settle());
    preview(&mut t, "jj");
    t.chars("~");
    t.send(Msg::Paste("/q O\n/other".into()));
    t.key(KeyCode::Enter);
    assert!(t.render().contains("single path"));
    t.send(Msg::Paste("//q O".into()));
    t.key(KeyCode::Enter);
    assert!(t.render().contains("1. /home/u/q O"));
    assert_eq!(fs.opened(), [b"/r".to_vec()]);
    confirm(&mut t);
    let root = PathBuf::from("/home/u/q O");
    installed(
        &mut t,
        &Scope::Paths(vec![root.clone()]),
        &[root],
        13,
        "Selected path",
    );
    assert_eq!(fs.opened(), [b"/r".to_vec(), b"/home/u/q O".to_vec()]);
    let request = &t.app().data.as_ref().unwrap().request;
    assert!(request.cross_devices && request.probe);
    assert_eq!(request.exclude_raw, ["cache"]);
}

#[test]
fn unprepared_defaults_need_explicit_resolution_and_a_second_preview() {
    let fs = fixture();
    fs.file("/home/u/.cargo/item", 5, 5);
    let mut t = ready(&fs, &["/r"], 40, 10);
    // Explicit scans can still finish when discovery was unavailable.
    t.rt.app.data.as_mut().unwrap().locations = Default::default();
    let opened = fs.opened();
    let old = res(&t);
    assert!(preview(&mut t, "").contains("[Resolve]"));
    assert_eq!(t.app().generation, 1);
    t.key(KeyCode::Enter);
    assert!(t.pump_until(WAIT, |a| matches!(a.mode, Mode::Scope(_))));
    let mut revised = t.render();
    assert!(
        revised.contains("Locations changed") && revised.contains("[Cancel]"),
        "{revised}"
    );

    while !revised.contains("/home/u/.cargo") {
        t.key(KeyCode::PageDown);
        let next = t.render();
        assert_ne!(
            next, revised,
            "Cargo location missing from the resolved list"
        );
        revised = next;
    }

    assert!(Arc::ptr_eq(&old, &res(&t)));
    assert_eq!(fs.opened(), opened);
    t.key(KeyCode::Enter);
    assert_eq!(t.app().mode, Mode::Normal);
    assert_eq!(fs.opened(), opened);
}

#[test]
fn changed_defaults_require_another_confirmation_before_any_traversal() {
    let fs = fixture();
    fs.file("/new-cargo/tool", 88, 88);
    let changed = Arc::new(AtomicBool::new(false));
    let flag = changed.clone();
    let mut driver = env();
    driver.getenv = Arc::new(move |key| {
        (key == "CARGO_HOME" && flag.load(Ordering::SeqCst)).then(|| "/new-cargo".into())
    });
    let mut t = Harness::new(Engine::new(fs.clone(), 2), config(&["/r"]), driver, 100, 60);
    assert!(t.settle());
    let opened = fs.opened();
    let old = res(&t);
    changed.store(true, Ordering::SeqCst);
    let frame = preview(&mut t, "");
    assert!(
        frame.contains("/home/u/.cargo") && !frame.contains("/new-cargo"),
        "{frame}"
    );
    confirm(&mut t);
    assert!(t.pump_until(WAIT, |a| matches!(a.mode, Mode::Scope(_))));
    let revised = t.render();
    assert!(
        revised.contains("Locations changed")
            && revised.contains("/new-cargo")
            && revised.contains("[Cancel]"),
        "{revised}"
    );
    assert_eq!(fs.opened(), opened);
    assert!(Arc::ptr_eq(&old, &res(&t)));
    confirm(&mut t);
    assert!(t.settle());
    assert_eq!(res(&t).totals().allocated, 88);
    assert_eq!(&fs.opened()[opened.len()..], [b"/new-cargo".to_vec()]);
}

#[test]
fn unavailable_home_never_falls_back_and_absolute_directories_still_work() {
    let fs = fixture();
    fs.mkdir_all("/empty");
    let mut cfg = config(&["/r"]);
    cfg.home = sweep::Home::new(None);
    let mut driver = env();
    driver.home = cfg.home.clone();
    let mut t = Harness::new(Engine::new(fs, 2), cfg, driver, 40, 10);
    assert!(t.settle());

    for choice in ["", "j"] {
        assert!(preview(&mut t, choice).contains("HOME is unset"));
        t.key(KeyCode::Esc);
    }

    for path in ["", "relative", "~somebody", "~/cache"] {
        let frame = directory(&mut t, path);
        assert!(
            frame.contains("Use an absolute") || frame.contains("HOME is unset"),
            "{frame}"
        );
        t.key(KeyCode::Esc);
        t.key(KeyCode::Esc);
    }

    assert_eq!(t.app().generation, 1);
    directory(&mut t, "/empty");
    confirm(&mut t);
    installed(
        &mut t,
        &Scope::Paths(vec!["/empty".into()]),
        &["/empty".into()],
        0,
        "Selected path",
    );
}

#[test]
fn unusable_roots_keep_marks_and_an_incomplete_tree_installs_lower_bounds() {
    let fs = fixture();
    fs.file("/outside/visible", 7, 7)
        .mkdir_all("/outside/denied")
        .fail_open("/outside/denied", libc::EACCES)
        .symlink("/link", "/outside");
    let mut t = ready(&fs, &["/r"], 100, 18);
    t.chars(" ");
    assert!(t.settle());
    let old = res(&t);
    let marks = t.app().selection.set.clone();
    let opened = fs.opened();

    for (path, reason) in [
        ("/missing", "Directory missing"),
        ("/outside/visible", "Not a directory"),
        ("/link/", "Symlink not followed"),
        ("/outside/denied", "No readable locations"),
    ] {
        directory(&mut t, path);
        confirm(&mut t);
        assert!(t.settle());
        let frame = t.render();
        assert!(
            frame.contains(reason) && frame.contains("original scan retained"),
            "{frame}"
        );
        assert!(Arc::ptr_eq(&old, &res(&t)));
        assert_eq!(t.app().selection.set, marks);
        assert!(!fs.opened()[opened.len()..].contains(&b"/outside".to_vec()));
    }

    // Neither the empty default set nor the missing Home can replace /r.
    for choice in ["", "j"] {
        preview(&mut t, choice);
        confirm(&mut t);
        assert!(t.settle());
        assert!(t.render().contains("No readable locations"));
        assert!(Arc::ptr_eq(&old, &res(&t)));
        assert_eq!(t.app().selection.set, marks);
    }

    t.chars("ry");
    assert!(t.settle());
    assert_eq!(res(&t).roots()[0].requested, Path::new("/r"));
    assert_eq!(t.app().selection.set.len(), 1);
    directory(&mut t, "/outside");
    confirm(&mut t);
    assert!(t.settle());
    assert!(t.app().selection.set.is_empty());
    assert!(!t.app().data.as_ref().unwrap().complete());
    t.chars("1");
    let frame = t.render();
    assert!(
        frame.contains("Allocated ≥ 7 B") && frame.contains("INCOMPLETE"),
        "{frame}"
    );
}

#[test]
fn home_measures_a_link_or_file_without_traversing_the_target() {
    for link in [true, false] {
        let fs = fixture();

        let label = if link {
            fs.symlink(HOME, "/r");
            "Home · symlink not followed"
        } else {
            fs.file(HOME, 6, 6);
            "Home · regular file"
        };

        let mut t = ready(&fs, &["/r"], 100, 18);
        let opened = fs.opened();
        preview(&mut t, "j");
        confirm(&mut t);
        assert!(t.settle());
        let frame = t.render();
        assert!(frame.contains(label), "{frame}");
        assert_eq!(fs.opened(), opened);
        assert_eq!(res(&t).totals().allocated, if link { 0 } else { 6 });
    }
}

#[test]
fn cancelled_and_failed_switches_preserve_both_selections_until_a_new_snapshot_wins() {
    use sweep::tui::driver::ProgressEvent;
    use sweep::tui::live::{Event, Update};
    let fs = review_fixture();
    fs.file("/home/u/other", 100, 100);
    let mut t = ready(&fs, &["/r"], 100, 18);
    t.chars(" /hidden");
    t.key(KeyCode::Enter);
    assert!(t.settle());
    assert_eq!(t.app().list_len(), 0);
    assert_eq!(t.app().selection.set.len(), 1);
    open_review(&mut t);
    t.chars("A/hidden");
    t.key(KeyCode::Enter);
    assert!(t.settle());
    assert_eq!(t.app().review.len(), 0);
    assert_eq!(t.app().review.selected(), 2);
    t.chars("VL");
    assert!(t.pump_until(WAIT, |a| a.review.live_report.is_some()));
    let report = t.app().review.live_report.clone().unwrap();
    t.chars("1");
    let original = t.app().data.clone().unwrap();
    let marks = t.app().selection.set.clone();
    let opened = fs.opened();
    let frame = preview(&mut t, "j");
    assert!(frame.contains("1 mark") && frame.contains("2 Review selections"));
    assert!(frame.contains("[Cancel]"));
    golden("scope-warning-100x18", &frame);
    t.resize(40, 10);
    golden("scope-warning-40x10", &t.render());
    t.key(KeyCode::Enter);
    assert_eq!(t.app().generation, original.generation);
    assert!(!t.app().review.historical);
    assert_eq!(t.app().selection.set, marks);
    assert_eq!(t.app().review.selected(), 2);
    assert_eq!(fs.opened(), opened);
    t.resize(100, 18);
    let mut gate = fs.gate(HOME);
    preview(&mut t, "j");
    confirm(&mut t);
    gate.entered.recv_timeout(WAIT).unwrap();
    let cancelled = t.app().generation;
    t.chars("2j 4-UW7pOrR1");
    assert_eq!(t.app().view, View::Overview);
    assert_eq!(t.app().mode, Mode::Normal);
    assert_eq!(t.app().generation, cancelled);
    let frame = t.render();
    assert!(
        frame.contains("Pending · Home") && frame.contains("Selected path ·"),
        "{frame}"
    );
    assert!(t.app().review.historical);
    ctrl(&mut t, 'c');
    assert!(t.render().contains("original scan retained"));
    gate.release();
    assert!(Arc::ptr_eq(&res(&t), &original.result));
    assert_eq!(t.app().request.scope, original.request.scope);
    assert_eq!(t.app().review.selected(), 2);
    assert_eq!(t.app().selection.set, marks);

    let mut gate = fs.gate_resolve(HOME);
    preview(&mut t, "j");
    confirm(&mut t);
    gate.entered.recv_timeout(WAIT).unwrap();
    let failed = t.app().generation;
    t.send(Msg::Driver(DriverEvent::Failed {
        generation: failed,
        message: "test failure".into(),
        interrupted: false,
    }));
    assert!(t.render().contains("test failure"));
    assert!(Arc::ptr_eq(&res(&t), &original.result));
    assert!(t.app().review.historical);
    assert_eq!(t.app().review.selected(), 2);
    assert_eq!(t.app().selection.set, marks);
    gate.release();

    // Switching into an overlapping tree still clears every old mark.
    directory(&mut t, "/r/a");
    confirm(&mut t);
    assert!(t.settle());
    let new = res(&t);

    for generation in [cancelled, failed] {
        t.send(Msg::Driver(DriverEvent::Finished {
            generation,
            result: original.result.clone(),
            labels: original.labels.clone(),
            locations: original.locations.clone(),
        }));
        t.send(Msg::Driver(DriverEvent::Revised {
            generation,
            roots: vec!["/stale".into()].into(),
        }));
        t.send(Msg::Driver(DriverEvent::Failed {
            generation,
            message: "late error".into(),
            interrupted: false,
        }));
        t.send(Msg::Progress(ProgressEvent {
            generation,
            progress: Default::default(),
        }));
    }

    t.send(Msg::Live(Event {
        binding: report.binding().clone(),
        update: Update::Complete(report),
    }));
    assert!(Arc::ptr_eq(&new, &res(&t)));
    assert_eq!(new.roots()[0].requested, Path::new("/r/a"));
    assert_eq!(t.app().view, View::Explorer);
    assert_eq!(t.app().mode, Mode::Normal);
    assert!(t.app().selection.set.is_empty());
    assert_eq!(t.app().review.selected(), 0);
    assert!(t.app().review.plan.is_none() && t.app().review.live_report.is_none());
    assert!(!t.render().contains("late error"));
}

#[test]
fn scope_replacement_preserves_age_until_the_new_scan_installs() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/old", 42, 42)
        .set_mtime("/r/old", 1)
        .file("/home/u/new", 10, 10);
    let mut t = ready(&fs, &["/r"], 100, 18);
    open_filter_field(&mut t, 7);
    t.chars("30d");
    t.key(KeyCode::Enter);
    t.chars("5f7d");
    t.key(KeyCode::Enter);
    assert!(t.settle());
    let original = res(&t);
    let explorer = t.app().filter.age;
    let search = t.app().search.clone();
    assert!(search.age.active() && search.age != explorer);
    assert!(
        search
            .list
            .rows
            .as_ref()
            .unwrap()
            .rows
            .contains(&node(&t, "/r/old"))
    );

    for cancel in [true, false] {
        let mut gate = fs.gate_resolve(HOME);
        preview(&mut t, "j");
        confirm(&mut t);
        gate.entered.recv_timeout(WAIT).unwrap();

        if cancel {
            ctrl(&mut t, 'c');
        } else {
            t.send(Msg::Driver(DriverEvent::Failed {
                generation: t.app().generation,
                message: "test failure".into(),
                interrupted: false,
            }));
        }

        gate.release();
        assert!(t.settle());
        assert!(Arc::ptr_eq(&original, &res(&t)));
        assert_eq!(t.app().filter.age, explorer);
        assert_eq!(t.app().search.age, search.age);
        assert_eq!(t.app().search.list.rows, search.list.rows);
    }

    preview(&mut t, "j");
    confirm(&mut t);
    assert!(t.settle());
    assert_eq!(t.app().filter.age, explorer);
    assert!(!t.app().search.age.active());
    assert!(t.app().search.list.rows.is_none());
}

#[test]
fn changing_scope_rebuilds_tree_times_for_explorer_and_clears_search() {
    use sweep::report::{AgeFilter, AgeSource};

    let fs = Arc::new(MemFs::new());
    fs.file("/r/old/first", 42, 42)
        .set_mtime("/r/old", 1)
        .file("/home/u/new/second", 10, 10)
        .set_mtime("/home/u/new", 1);
    let mut t = ready(&fs, &["/r"], 100, 18);
    open_filter_field(&mut t, 7);
    t.key(KeyCode::Right);
    t.key(KeyCode::Enter);
    t.chars("5f");
    t.key(KeyCode::Right);
    t.key(KeyCode::Enter);
    assert!(t.settle());

    let times = |t: &Harness| {
        t.app()
            .explorer
            .listing
            .as_ref()
            .unwrap()
            .key
            .tree
            .clone()
            .unwrap()
    };

    let previous = times(&t);
    assert_eq!(t.app().search.age.source(), AgeSource::Tree);
    assert_eq!(t.app().search.list.rows.as_ref().unwrap().rows.len(), 3);
    let mut gate = fs.gate_resolve(HOME);
    preview(&mut t, "j");
    confirm(&mut t);
    gate.entered.recv_timeout(WAIT).unwrap();
    assert_eq!(times(&t), previous);
    gate.release();
    assert!(t.settle());
    assert_eq!(t.app().filter.age.source(), AgeSource::Tree);
    assert_eq!(t.app().search.age, AgeFilter::default());
    assert!(t.app().search.list.rows.is_none());
    let current = res(&t);
    assert!(!previous.belongs_to(&current));
    let observation = times(&t).get(&current, node(&t, "/home/u/new")).unwrap();
    assert_eq!(
        observation.contributor.unwrap().id(),
        node(&t, "/home/u/new/second")
    );
}
