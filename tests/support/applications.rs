//! Applications through the same chooser, driver and scan as Explorer.

#[path = "applications/caches.rs"]
mod caches;
#[path = "applications/evidence.rs"]
mod evidence;
#[path = "applications/lifecycle.rs"]
mod lifecycle;

use super::*;
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use sweep::platform::Platform::{self, Darwin, Linux};

const USER: &str = "/user/applications";
const SYSTEM: &str = "/system/applications";
const FILES: &str = "/opt/files";

fn preview(t: &mut Harness) -> String {
    t.chars("O");
    let menu = t.render();
    assert!(menu.contains("Applications…"), "{menu}");
    t.key(KeyCode::End);
    t.key(KeyCode::Enter);
    t.render()
}

#[test]
fn applications_preserve_both_selections_until_scan() {
    let fs = review_fixture();
    fs.mkdir_all("/Applications")
        .mkdir_all("/home/u/Applications");
    let mut t = ready(&fs, &["/r"], 100, 18);
    t.chars(" ");
    open_review(&mut t);
    t.chars("A2");
    assert!(t.settle());
    let project = res(&t);
    let marks = t.app().selection.set.clone();
    assert_eq!(marks.len(), 1);
    assert_eq!(t.app().review.selected(), 2);
    let opened = fs.opened();
    let frame = preview(&mut t);
    assert!(frame.contains("/Applications") && frame.contains("/home/u/Applications"));
    assert!(frame.contains("[Cancel]"), "{frame}");
    t.key(KeyCode::Enter);
    assert_eq!(t.app().view, View::Explorer);
    assert!(Arc::ptr_eq(&project, &res(&t)));
    assert_eq!(t.app().selection.set, marks);
    assert_eq!(t.app().review.selected(), 2);
    assert_eq!(fs.opened(), opened);

    preview(&mut t);
    t.key(KeyCode::Right);
    assert!(t.render().contains("[Scan]"));
    t.key(KeyCode::Enter);
    assert!(t.settle());
    let frame = t.render();
    assert!(
        frame.contains("Applications") && frame.contains("No applications"),
        "{frame}"
    );
    assert!(t.app().selection.set.is_empty());
    assert_eq!(t.app().review.selected(), 0);
    assert!(!Arc::ptr_eq(&project, &res(&t)));
}

struct Fixture {
    fs: Arc<MemFs>,
    records: Arc<Mutex<BTreeMap<PathBuf, String>>>,
    reads: Arc<Mutex<Vec<PathBuf>>>,
    probes: Arc<AtomicUsize>,
}

impl Fixture {
    fn new() -> Self {
        let fs = review_fixture();
        fs.mkdir_all(USER).mkdir_all(SYSTEM).mkdir_all(FILES);
        Self {
            fs,
            records: Arc::default(),
            reads: Arc::default(),
            probes: Arc::default(),
        }
    }

    fn record(&self, path: &str, text: &str) {
        self.fs.file(path, text.len() as u64, text.len() as u64);
        self.records
            .lock()
            .unwrap()
            .insert(path.into(), text.into());
    }

    fn desktop(&self, source: &str, id: &str, name: &str, exec: &str) {
        self.record(
            &format!("{source}/{id}.desktop"),
            &format!("[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\n"),
        );
    }

    fn bundle(&self, path: &str, id: &str, logical: u64, allocated: u64) {
        self.record(
            &format!("{path}/Contents/Info.plist"),
            &format!(
                "<plist version=\"1.0\"><dict>\
                <key>CFBundlePackageType</key><string>APPL</string>\
                <key>CFBundleIdentifier</key><string>{id}</string>\
                <key>CFBundleDisplayName</key><string>Atlas</string>\
                <key>CFBundleExecutable</key><string>Atlas</string>\
                </dict></plist>"
            ),
        );
        self.fs
            .file(&format!("{path}/Contents/MacOS/Atlas"), logical, allocated);
    }

    fn harness(&self, platform: Platform, workers: usize) -> Harness {
        self.start(platform, workers, config(&["/r"]))
    }

    fn start(&self, platform: Platform, workers: usize, cfg: Config) -> Harness {
        self.with_cache_home(platform, workers, cfg, || None)
    }

    fn with_cache_home(
        &self,
        platform: Platform,
        workers: usize,
        mut cfg: Config,
        home: impl Fn() -> Option<std::ffi::OsString> + Send + Sync + 'static,
    ) -> Harness {
        cfg.platform = platform;
        let probes = self.probes.clone();
        let driver = DriverEnv {
            platform,
            probe: Arc::new(move |_, _, _| {
                probes.fetch_add(1, Ordering::SeqCst);
                None
            }),
            getenv: Arc::new(move |key| match key {
                "XDG_CACHE_HOME" => home(),
                "XDG_DATA_HOME" => Some("/user".into()),
                "XDG_DATA_DIRS" => Some("/system".into()),
                _ => None,
            }),
            ..env()
        };
        let mut runtime = sweep::tui::Runtime::new(
            Engine::new(self.fs.clone(), workers),
            cfg,
            driver,
            std::time::Instant::now(),
        )
        .unwrap();
        let records = self.records.clone();
        let reads = self.reads.clone();
        runtime.set_application_reader(self.fs.application_reader(move |path, _| {
            reads.lock().unwrap().push(path.into());
            Ok(records
                .lock()
                .unwrap()
                .get(path)
                .unwrap_or_else(|| panic!("unexpected read of {path:?}"))
                .clone())
        }));
        let mut t = Harness::with_runtime(runtime, 140, 30);
        assert!(t.settle());
        t
    }

    fn counts(&self) -> (usize, usize, usize) {
        (
            self.fs.stats.opens.load(Ordering::SeqCst),
            self.fs.stats.application_lookups.load(Ordering::SeqCst),
            self.reads.lock().unwrap().len(),
        )
    }
}

fn add(t: &mut Harness, role: &str, path: &str) -> String {
    t.chars(role);
    t.chars(path);
    t.key(KeyCode::Enter);
    t.render()
}

fn begin(t: &mut Harness) {
    t.key(KeyCode::Right);
    let frame = t.render();
    assert!(frame.contains("[Scan]"), "{frame}");
    t.key(KeyCode::Enter);
}

fn installed(t: &mut Harness) -> String {
    assert!(t.settle());
    let frame = t.render();
    assert_eq!(t.app().mode, Mode::Applications, "{frame}");
    frame
}

fn choose_files(t: &mut Harness) {
    let frame = preview(t);
    assert!(
        frame.find(USER).unwrap() < frame.find(SYSTEM).unwrap(),
        "{frame}"
    );
    assert!(frame.contains("No files chosen"), "{frame}");
    let frame = add(t, "f", FILES);
    assert!(frame.contains("Files") && frame.contains(FILES), "{frame}");
    begin(t);
}

fn details(t: &mut Harness) -> String {
    t.chars("i");
    let frame = t.render();
    assert!(frame.contains("Applications · Details"), "{frame}");
    frame
}

fn assert_entry(t: &mut Harness, path: &str, kind: &str) -> String {
    let scan = res(t);
    let id = node(t, path);
    let stats = scan.node(id).stats();
    let before = t.render();
    let info = details(t);

    let bound = if stats.complete() && stats.skipped == 0 {
        ""
    } else {
        "≥ "
    };

    for expected in [
        format!("Path · {path}"),
        format!("Measured {kind} · {bound}{} B allocated", stats.allocated),
        format!("Logical · {bound}{} B", stats.logical),
        "Installation method unknown".into(),
    ] {
        assert!(info.contains(&expected), "missing {expected}\n{info}");
    }

    t.key(KeyCode::Enter);
    assert!(t.settle());
    assert_eq!(t.app().view, View::Explorer);
    assert_eq!(t.app().highlighted(), Some(id));
    assert_eq!(highlighted_path(t), path);
    t.key(KeyCode::Esc);
    assert_eq!(installed(t), before);
    info
}

#[test]
fn macos_compares_copies_by_allocated_bundle_tree_with_helpers_once() {
    let f = Fixture::new();
    let original = "/Applications/Atlas.app";
    let copy = "/home/u/Applications/Renamed.app";
    let nested = "/Applications/Atlas.app/Contents/Helpers";
    f.bundle(original, "org.example.Atlas", 900_000, 4096);
    f.bundle(copy, "org.example.Atlas", 100_000, 32_768);
    f.bundle(
        &format!("{nested}/Helper.app"),
        "org.example.Helper",
        512,
        4096,
    );
    f.fs.file("/home/u/Library/Caches/Atlas/big", 1_000_000, 1_000_000);
    let mut screens = Vec::new();

    for workers in [1, 4] {
        let mut t = f.harness(Darwin, workers);
        let initial = f.counts();

        if workers == 1 {
            assert_eq!((initial.1, initial.2), (0, 0));
        }

        let frame = preview(&mut t);
        assert!(frame.contains("Bundles") && !frame.contains("/System/Applications"));
        add(&mut t, "a", "/Applications");
        add(&mut t, "a", nested);
        assert_eq!(initial, f.counts());
        begin(&mut t);
        let frame = installed(&mut t);
        assert!(frame.contains("2 measured · 0 unknown"), "{frame}");
        assert!(!frame.contains("Helper.app"));
        assert_eq!(f.counts().2 - initial.2, 2);
        let counts = f.counts();
        let info = assert_entry(&mut t, copy, "bundle");
        assert!(
            info.contains("org.example.Atlas") && info.contains("Renamed.app/Contents/Info.plist"),
            "{info}"
        );
        golden("applications-macos-140x30", &info);
        t.chars("j");
        let second = assert_entry(&mut t, original, "bundle");
        assert!(second.contains("org.example.Atlas"));
        let scan = res(&t);
        let first = scan.node(node(&t, copy)).stats();
        let parent = scan.node(node(&t, original)).stats();
        assert!(first.logical < parent.logical && parent.allocated < first.allocated);
        assert_eq!(parent.files, 4);
        t.chars("S");
        assert_entry(&mut t, original, "bundle");
        t.chars("S");
        screens.push(t.render());
        assert_eq!(counts, f.counts());
    }

    assert_eq!(screens[0], screens[1]);
}

#[test]
fn linux_groups_by_entry_preserves_unknowns_and_reopens_without_io() {
    let f = Fixture::new();
    let atlas = "/opt/files/Atlas.AppImage";
    let beacon = "/opt/files/Beacon";
    f.fs.file(atlas, 1_000_000, 4096)
        .file(beacon, 8192, 8192)
        .file("/outside/Other", 99_000, 99_000);
    f.desktop(USER, "atlas", "Atlas", atlas);
    f.desktop(SYSTEM, "other", "Atlas", atlas);
    f.desktop(USER, "beacon", "Beacon", beacon);
    f.desktop(SYSTEM, "outside", "Other", "/outside/Other");
    let mut t = f.harness(Linux, 2);
    assert_eq!((f.counts().1, f.counts().2), (0, 0));
    t.chars(" ");
    open_review(&mut t);
    t.chars("A2");
    assert!(t.settle());
    let old = res(&t);
    choose_files(&mut t);
    let frame = installed(&mut t);
    assert!(!Arc::ptr_eq(&old, &res(&t)));
    assert!(t.app().selection.set.is_empty());
    assert_eq!(t.app().review.selected(), 0);
    assert!(frame.contains("2 measured · 1 unknown"), "{frame}");
    assert_eq!(f.counts().2, 4);
    let counts = f.counts();
    golden("applications-linux-140x30", &frame);
    assert_entry(&mut t, beacon, "file size");
    t.chars("j");
    let info = assert_entry(&mut t, atlas, "file size");

    for expected in [
        "2 source records",
        "atlas.desktop",
        "other.desktop",
        "Installation size unknown",
    ] {
        assert!(info.contains(expected), "{info}");
    }

    golden("applications-linux-details-140x30", &info);
    t.chars("j");
    let last = t.render();
    t.key(KeyCode::Enter);
    let info = t.render();
    assert!(
        info.contains("Outside selected file locations") && !info.contains("Measured file size"),
        "{info}"
    );
    t.key(KeyCode::Esc);
    assert_eq!(t.render(), last);
    t.chars("S");
    assert_entry(&mut t, atlas, "file size");
    t.key(KeyCode::End);
    assert!(t.render().contains("Outside selected"));
    t.chars("S");
    t.resize(40, 10);
    golden("applications-linux-40x10", &t.render());
    t.chars("?");
    assert!(t.render().contains("Applications · Help"));
    t.key(KeyCode::Esc);
    t.chars("i");
    t.key(KeyCode::End);
    assert!(t.render().contains("Exec"));
    t.resize(140, 30);
    t.key(KeyCode::Esc);
    t.chars("2");
    assert_eq!(t.app().view, View::Explorer);
    assert!(t.settle());
    t.chars("A");
    assert_eq!(installed(&mut t), frame);
    assert_eq!(counts, f.counts());
}
