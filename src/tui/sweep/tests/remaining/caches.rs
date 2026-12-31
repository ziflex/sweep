//! Applications only navigates. Exercise the existing manual issuer with
//! a counting backend, including a real change of ordinary selection.

use super::*;
use crate::platform::Platform::{self, Darwin, Linux};
use crate::tui::View;

const PLIST: &str = "<plist><dict>\
    <key>CFBundlePackageType</key><string>APPL</string>\
    <key>CFBundleIdentifier</key><string>test.sweep.Toolbox</string>\
    <key>CFBundleExecutable</key><string>Toolbox</string>\
    </dict></plist>";
const LAUNCHER: &str = "[Desktop Entry]\nType=Application\nName=Toolbox\nExec=/bin/Toolbox\n";
const KEEP: &str = "plugins/example/keep";
const ARCHIVE: &str = "downloads/archive";

struct Toolbox {
    t: Harness,
    fs: Arc<MemFs>,
    log: Arc<Log>,
    path: String,
    survivors: Vec<(String, crate::platform::FileId)>,
}

impl Toolbox {
    fn new(platform: Platform, sockets: usize) -> Self {
        let (root, record, contents, binary) = match platform {
            Darwin => (
                "/home/test/Library/Caches",
                "/apps/Toolbox.app/Contents/Info.plist",
                PLIST,
                "/apps/Toolbox.app/Contents/MacOS/Toolbox",
            ),
            Linux => (
                "/redirected",
                "/apps/test.sweep.Toolbox.desktop",
                LAUNCHER,
                "/bin/Toolbox",
            ),
        };

        let path = format!("{root}/JetBrains/Toolbox");
        let fs = Arc::new(MemFs::new());
        fs.mkdir_all("/r")
            .file(record, contents.len() as u64, 512)
            .file(binary, 300, 1024)
            .file("/settings", 3, 512)
            .file(&format!("{path}/{ARCHIVE}"), 1 << 25, 1 << 25)
            .file(&format!("{path}/{KEEP}"), 4, 4096);
        let mut paths = vec![
            record.to_owned(),
            binary.to_owned(),
            "/settings".into(),
            root.into(),
            format!("{root}/JetBrains"),
            path.clone(),
        ];

        for name in ["downloads", "plugins", "plugins/example", KEEP] {
            paths.push(format!("{path}/{name}"));
        }

        for i in 0..sockets {
            let name = format!("{path}/s-{:08x}", 0x1234abcd + i);
            fs.socket(&name);
            paths.push(name);
        }

        let survivors = paths
            .into_iter()
            .map(|p| {
                let id = fs.id(&p);
                (p, id)
            })
            .collect();

        let driver = DriverEnv {
            platform,
            getenv: Arc::new(|key| (key == "XDG_CACHE_HOME").then(|| "/redirected".into())),
            ..env()
        };
        let workers = if platform == Linux { 4 } else { 1 };
        let mut t = Harness::new(
            Engine::new(fs.clone(), workers),
            Config {
                platform,
                ..config()
            },
            driver,
            160,
            44,
        );
        assert!(t.settle());
        let log = install(&mut t, fs.clone(), Behavior::Remove, None, |_| {});
        t.rt.set_application_reader(fs.application_reader(move |p, _| {
            assert_eq!(p, std::path::Path::new(record));
            Ok(contents.into())
        }));
        t.chars("OG");
        t.key(KeyCode::Enter);
        t.render();
        t.chars("xa/apps");
        t.key(KeyCode::Enter);

        if platform == Linux {
            t.chars("f/bin");
            t.key(KeyCode::Enter);
        }

        t.chars("C");
        t.key(KeyCode::Right);
        assert!(t.render().contains(&format!("Caches · {root}")));
        t.key(KeyCode::Enter);
        assert!(t.settle());
        assert!(t.render().contains("1 measured"));
        t.chars("C W");
        let panel = t.render();
        assert!(
            panel.contains(&path) && panel.contains("may be shared"),
            "{panel}"
        );
        assert!(t.app().selection.set.is_empty());
        t.key(KeyCode::Enter);
        assert_eq!(t.app().highlighted(), Some(node(&t, &path)));
        Self {
            t,
            fs,
            log,
            path,
            survivors,
        }
    }

    fn rescan(&mut self) {
        let t = &mut self.t;
        let before = t.app().result().unwrap().identity().clone();
        t.key(KeyCode::Esc);
        let panel = t.render();
        t.chars("r");
        assert!(t.settle());
        assert_ne!(t.app().result().unwrap().identity(), &before);
        t.render();
        t.chars("C W");
        assert_eq!(t.render(), panel);
        assert!(t.app().selection.set.is_empty());
        t.key(KeyCode::Enter);
        assert_eq!(t.app().highlighted(), Some(node(t, &self.path)));
        self.untouched();
    }

    fn untouched(&self) {
        assert_eq!(self.log.factories.load(Ordering::SeqCst), 0);
        assert!(self.log.attempts.lock().unwrap().is_empty());
        self.check_survivors();
    }

    fn check_survivors(&self) {
        for (path, original) in &self.survivors {
            assert_eq!(&self.fs.id(path), original, "{path}");
        }

        assert_eq!(self.fs.stats.socket_opens.load(Ordering::SeqCst), 0);
    }

    fn remove_archive(&mut self) {
        let archive = format!("{}/{ARCHIVE}", self.path);
        let t = &mut self.t;
        assert!(t.app().selection.set.is_empty());
        let file = mark(t, &archive);
        t.chars("4");
        assert_eq!(t.app().view, View::Selection);
        let generation = t.app().generation;

        for cancel in [true, false] {
            let review = prepare(t, "W", Page::Confirm);
            assert!(review.contains("1 entry · 1 root") && review.contains("[ Cancel ]    Delete"));
            assert_eq!(t.app().sweep.prepared.as_ref().unwrap().order(), [file]);

            if cancel {
                t.key(KeyCode::Enter);
                assert_eq!(t.app().selection.set, [file].into());
                assert_eq!(self.log.factories.load(Ordering::SeqCst), 0);
            }
        }

        accept(t);
        finished(t);
        assert_eq!(t.app().generation, generation + 1);
        assert!(t.app().selection.set.is_empty());
        assert!(t.render().contains("1 confirmed removed"));
        assert_eq!(t.app().sweep_receipt().request.order(), [file]);
        assert_eq!(*self.log.attempts.lock().unwrap(), [file]);
        assert_eq!(self.log.factories.load(Ordering::SeqCst), 1);
        let fresh = t.app().result().unwrap();
        assert!(locate::find(fresh, archive.as_bytes()).is_none());
        assert_eq!(fresh.node(node(t, &self.path)).stats().allocated, 4096);
        t.key(KeyCode::Esc);
        t.chars("AC");
        let panel = t.render();
        assert!(
            panel.contains("Measured cache · 4096 B allocated"),
            "{panel}"
        );
        self.check_survivors();
    }
}

#[test]
fn seventeen_sockets_keep_the_same_five_operations_until_the_user_narrows_the_mark() {
    for platform in [Darwin, Linux] {
        for count in [1, 17] {
            let mut case = Toolbox::new(platform, count);
            case.rescan();
            let t = &mut case.t;
            let before = t.app().result().unwrap().clone();
            let parent = node(t, &case.path);
            t.chars(" ");
            let original = t.app().sweep.revision;
            let blocked = prepare(t, "W", Page::Blocked);
            assert_eq!(t.app().sweep.revision, original);
            assert!(blocked.contains("Unix socket") && blocked.contains("s Review remaining"));

            if count == 17 {
                assert!(blocked.contains("17 × Unix socket"), "{blocked}");
            }

            let review = prepare(t, "s", Page::Confirm);
            assert!(
                review.contains("5 entries · 2 roots") && review.contains(KEEP),
                "{review}"
            );
            let order = [ARCHIVE, "downloads", KEEP, "plugins/example", "plugins"]
                .map(|p| node(t, &format!("{}/{p}", case.path)));
            assert_eq!(t.app().selection.set, [order[1], order[4]].into());
            assert_eq!(t.app().sweep.prepared.as_ref().unwrap().order(), order);
            // Restore only from the same scan and unchanged reduced revision.
            // Splitting and restoring are each a new membership revision.
            assert_eq!(t.app().sweep.revision, original + 1);
            t.render();
            assert_eq!(t.app().sweep.revision, original + 1);
            t.key(KeyCode::Esc);
            assert!(Arc::ptr_eq(&before, t.app().result().unwrap()));
            assert_eq!(t.app().selection.set, [parent].into());
            assert_eq!(t.app().sweep.revision, original + 2);
            assert!(t.app().selection.split_roots.is_empty());
            assert!(t.app().sweep.prepared.is_none());
            case.untouched();
            case.t.chars(" ");
            case.remove_archive();
        }
    }
}

#[test]
fn a_hidden_plugin_mark_and_a_covered_child_remain_part_of_the_ordinary_selection() {
    let mut case = Toolbox::new(Linux, 1);
    let t = &mut case.t;
    let keep = format!("{}/{KEEP}", case.path);
    let plugin = mark(t, &keep);
    t.chars("/nothing");
    t.key(KeyCode::Enter);
    assert!(t.settle());
    assert_eq!(t.app().highlighted(), None);
    t.key(KeyCode::Esc);
    assert!(t.render().contains("Applications · Caches"));
    t.chars(" W");
    assert_eq!(t.app().selection.set, [plugin].into());
    assert_eq!(t.app().sweep.page, Page::Closed);
    t.key(KeyCode::Enter);
    let archive = node(t, &format!("{}/{ARCHIVE}", case.path));
    t.rt.app.goto(archive);
    t.chars("/archive");
    t.key(KeyCode::Enter);
    assert!(t.settle());
    assert_eq!(t.app().highlighted(), Some(archive));
    t.chars(" ");
    let review = prepare(t, "W", Page::Confirm);
    assert_eq!(t.app().query, "archive");
    assert!(
        review.contains("2 entries · 2 roots") && review.contains(KEEP) && review.contains(ARCHIVE)
    );
    assert_eq!(
        t.app().sweep.prepared.as_ref().unwrap().order(),
        [archive, plugin]
    );
    t.key(KeyCode::Esc);
    mark(t, &keep);
    assert_eq!(t.app().selection.set, [archive].into());
    let parent = mark(t, &format!("{}/downloads", case.path));
    assert_eq!(t.app().selection.set, [archive, parent].into());
    assert_eq!(t.app().selection.totals.nested, 1);
    prepare(t, "W", Page::Confirm);
    assert_eq!(
        t.app().sweep.prepared.as_ref().unwrap().order(),
        [archive, parent]
    );
    t.key(KeyCode::Esc);
    mark(t, &format!("{}/downloads", case.path));
    assert_eq!(t.app().selection.set, [archive].into());
    case.untouched();
}
