//! Included only by the verified Darwin and Linux removal supervisors.
//! Compare every surviving name against an independent filesystem snapshot.

use super::*;
use crate::cache_snapshot::{allocated, snapshot};
use crate::tui::{Harness, View};
use ratatui::crossterm::event::KeyCode;
use std::os::unix::fs::FileTypeExt;

#[derive(Clone, Copy)]
enum Case {
    Tiles,
    Replace,
    Deny,
}

pub(super) fn run(base: &Path, explore: impl Fn(&Path) -> Harness, socket: impl FnOnce(&Path)) {
    one_file(base, &explore, socket);

    for case in [Case::Tiles, Case::Replace, Case::Deny] {
        editor(base, &explore, case);
    }
}

fn cache_home(home: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        home.join("Library/Caches")
    } else {
        home.join("redirected")
    }
}

fn application(home: &Path, name: &str, id: &str, size: usize) {
    let apps = home.join("apps");
    fs::create_dir_all(&apps).unwrap();

    #[cfg(target_os = "macos")]
    {
        let contents = apps.join(format!("{name}.app/Contents"));
        fs::create_dir_all(contents.join("MacOS")).unwrap();
        fs::write(contents.join("MacOS/editor"), vec![4; size]).unwrap();
        let xml = format!(
            "<plist><dict>\
            <key>CFBundlePackageType</key><string>APPL</string>\
            <key>CFBundleIdentifier</key><string>{id}</string>\
            <key>CFBundleDisplayName</key><string>{name}</string>\
            <key>CFBundleExecutable</key><string>editor</string>\
            </dict></plist>"
        );
        fs::write(contents.join("Info.plist"), xml).unwrap();
    }

    #[cfg(target_os = "linux")]
    {
        let binary = home.join("bin").join(name);
        fs::create_dir_all(home.join("bin")).unwrap();
        fs::write(&binary, vec![4; size]).unwrap();
        let entry = format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec={}\n",
            binary.display()
        );
        fs::write(apps.join(format!("{id}.desktop")), entry).unwrap();
    }

    fs::write(home.join("settings"), b"user preference").unwrap();
}

fn id(t: &Harness, path: &Path) -> NodeId {
    t.app()
        .result()
        .unwrap()
        .entry_points()
        .find(path.as_os_str().as_bytes())
        .unwrap()
}

fn choose(t: &mut Harness, root: &Path) {
    t.resize(190, 45);
    assert!(t.app().selection.set.is_empty());
    t.chars("OG");
    t.key(KeyCode::Enter);
    assert!(t.render().contains("[ ] Include caches"));
    t.chars("xa~/apps");
    t.key(KeyCode::Enter);

    #[cfg(target_os = "linux")]
    {
        t.chars("f~/bin");
        t.key(KeyCode::Enter);
    }

    t.chars("C");
    t.key(KeyCode::Right);
    let frame = t.render();
    assert!(
        frame
            .lines()
            .map(str::trim)
            .collect::<String>()
            .contains(&format!("Caches · {}", root.display()))
            && frame.contains("[Scan]"),
        "{frame}"
    );
    assert!(!frame.contains("· /Applications"));
    t.key(KeyCode::Enter);
    assert!(t.settle());
    let list = t.render();
    assert!(
        list.contains("Applications") && list.contains("read-only"),
        "{list}"
    );
}

fn inspect(t: &mut Harness, path: &Path, bytes: u64) -> String {
    t.chars("C W");
    let panel = t.render();

    for expected in [
        path.to_str().unwrap(),
        "read-only",
        "Writer unknown",
        "disrupt running apps",
        "may reappear",
        &format!("{bytes} B allocated"),
    ] {
        assert!(panel.contains(expected), "missing {expected}\n{panel}");
    }

    let scan = t.app().result().unwrap();
    assert_eq!(scan.node(id(t, path)).stats().allocated, bytes);
    assert!(t.app().selection.set.is_empty());
    panel
}

fn visit(t: &mut Harness, path: &Path) {
    t.key(KeyCode::Enter);
    assert!(t.settle());
    assert_eq!(t.app().view, View::Explorer);
    assert_eq!(t.app().highlighted(), Some(id(t, path)), "{}", t.render());
}

fn open_first(t: &mut Harness, path: &Path) {
    t.key(KeyCode::Enter);
    assert!(t.settle());
    // Explorer remembers the prior cursor, including a previously reviewed socket.
    t.key(KeyCode::Home);
    assert_eq!(t.app().highlighted(), Some(id(t, path)), "{}", t.render());
}

fn review(t: &mut Harness, counts: &str) {
    t.chars("4W");
    assert!(t.pump_until(UI_WAIT, |a| a.confirming_sweep() || a.sweep_blocked()));
    let screen = t.render();
    assert!(
        screen.contains("[ Cancel ]    Delete") && screen.contains(counts),
        "{screen}"
    );
}

fn finish(t: &mut Harness, order: &[NodeId]) {
    let generation = t.app().generation;
    confirm(t);
    assert!(t.pump_until(UI_WAIT, |a| a.sweep_refreshed()));
    assert!(t.settle());
    assert_eq!(t.app().generation, generation + 1);
    let report = t.app().sweep_receipt();
    assert_eq!(report.request.order(), order);
    let screen = t.render();
    t.key(KeyCode::Esc);
    t.chars("V");
    assert_eq!(screen.split("\n\n").next(), t.render().split("\n\n").next());
    t.key(KeyCode::Esc);
}

fn assert_success(t: &mut Harness, name: &Path, order: &[NodeId]) {
    let report = t.app().sweep_receipt();
    assert_eq!(report.stopped, None, "{report:?}");
    assert_eq!(report.request.roots(), [*order.last().unwrap()]);
    assert_eq!(report.attempts().len(), order.len());
    assert_eq!(
        report.counts(),
        Counts {
            removed: order.len(),
            ..Counts::default()
        }
    );
    assert!(t.app().selection.set.is_empty());
    t.chars("A");
    inspect(t, name, allocated(name));
}

// Deliberately independent of socket-specific copy and reduced review.
fn one_file(base: &Path, explore: impl FnOnce(&Path) -> Harness, socket: impl FnOnce(&Path)) {
    let tmp = tempfile::tempdir_in(base).unwrap();
    let home = tmp.path();
    application(home, "Toolbox", "test.sweep.Toolbox", 4096);
    let cache = cache_home(home);
    let root = cache.join("JetBrains/Toolbox");
    let kept = root.join("s-1234abcd");
    let archive = root.join("downloads/archive");
    fs::create_dir_all(root.join("downloads")).unwrap();
    fs::create_dir_all(root.join("plugins/example")).unwrap();
    fs::write(&archive, vec![7; 1 << 20]).unwrap();
    fs::write(root.join("plugins/example/keep"), b"plugin").unwrap();
    socket(&kept);
    let mut saved = snapshot(home);
    let bytes = allocated(&root);
    let mut t = explore(home);
    choose(&mut t, &cache);
    let panel = inspect(&mut t, &root, bytes);
    visit(&mut t, &root);
    t.key(KeyCode::Esc);
    assert_eq!(t.render(), panel);
    let before = t.app().result().unwrap().identity().clone();
    t.chars("r");
    assert!(t.settle());
    assert_ne!(t.app().result().unwrap().identity(), &before);
    t.render();
    assert_eq!(inspect(&mut t, &root, bytes), panel);
    visit(&mut t, &root);

    for path in [&kept, &root] {
        mark(&mut t, path);
        assert_eq!(t.app().selection.set, [id(&t, path)].into());
        t.chars("W");
        assert!(t.pump_until(UI_WAIT, |a| a.sweep_blocked() || a.confirming_sweep()));
        assert!(t.app().sweep_blocked());
        assert!(!t.render().contains("Delete"));
        t.key(KeyCode::Esc);
        mark(&mut t, path);
        assert!(t.app().selection.set.is_empty());
    }

    // Space advances the cursor. Return to the only child of JetBrains.
    t.key(KeyCode::Home);
    assert_eq!(t.app().highlighted(), Some(id(&t, &root)), "{}", t.render());

    // The largest entry under Toolbox is downloads, containing only archive.
    open_first(&mut t, &root.join("downloads"));
    open_first(&mut t, &archive);
    let file = id(&t, &archive);
    t.chars(" ");
    review(&mut t, "1 entry · 1 root");
    t.key(KeyCode::Enter);
    assert_eq!(t.app().selection.set, [file].into());
    assert_eq!(snapshot(home), saved);
    review(&mut t, "1 entry · 1 root");
    finish(&mut t, &[file]);
    saved.remove(&archive).unwrap();
    assert_eq!(snapshot(home), saved);
    assert!(fs::symlink_metadata(&kept).unwrap().file_type().is_socket());
    assert!(allocated(&root) < bytes);
    assert_success(&mut t, &root, &[file]);
}

fn editor(base: &Path, explore: impl FnOnce(&Path) -> Harness, case: Case) {
    let tmp = tempfile::tempdir_in(base).unwrap();
    let home = tmp.path();

    #[cfg(target_os = "macos")]
    let (declaration, relative) = ("org.godotengine.godot", "Godot");
    #[cfg(target_os = "linux")]
    let (declaration, relative) = ("org.godotengine.Godot", "godot");

    application(home, "Renamed", declaration, 131_072);
    application(home, "First", "test.sweep.First", 32_768);
    application(home, "Second", "test.sweep.Second", 16_384);
    let cache = cache_home(home);
    let root = cache.join(relative);
    let tiles = root.join("tiles");
    let a = tiles.join("a");
    let b = tiles.join("b");
    fs::create_dir_all(&tiles).unwrap();
    fs::create_dir(root.join("index")).unwrap();
    fs::write(&a, vec![1; 32768]).unwrap();
    fs::write(&b, vec![2; 16384]).unwrap();

    for dir in [
        cache.join("shared"),
        cache.join(format!("{relative}-old")),
        root.join("index"),
    ] {
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("keep"), b"original").unwrap();
    }

    if matches!(case, Case::Deny) {
        fs::set_permissions(&tiles, fs::Permissions::from_mode(0o575)).unwrap();
    }

    let mut saved = snapshot(home);
    let bytes = allocated(&root);
    let mut t = explore(home);
    choose(&mut t, &cache);
    t.chars("j");
    let shared = cache.join("shared");
    assert!(inspect(&mut t, &shared, allocated(&shared)).contains("2 competing declarations"));
    t.key(KeyCode::Esc);
    t.key(KeyCode::Home);
    assert!(inspect(&mut t, &root, bytes).contains(declaration));
    visit(&mut t, &root);
    open_first(&mut t, &tiles);
    let order = [&a, &b, &tiles].map(|p| id(&t, p));

    match case {
        Case::Tiles => {
            t.chars(" ");
            review(&mut t, "3 entries · 1 root");
            finish(&mut t, &order);

            for path in [&a, &b, &tiles] {
                saved.remove(path).unwrap();
            }

            assert!(allocated(&root) < bytes);
            assert_success(&mut t, &root, &order);
        }
        Case::Replace => {
            mark(&mut t, &a);
            review(&mut t, "1 entry · 1 root");
            fs::rename(&a, home.join("original")).unwrap();
            fs::write(&a, vec![1; 32768]).unwrap();
            assert_ne!(saved[&a].identity, crate::denial_tree::identity(&a));
            saved = snapshot(home);
            finish(&mut t, &order[..1]);
            let report = t.app().sweep_receipt();
            assert!(
                report.attempts().is_empty() && report.stopped.is_some(),
                "{report:?}"
            );
            assert_eq!(report.unattempted(), order[..1]);
        }
        Case::Deny => {
            let index = root.join("index/keep");
            mark(&mut t, &a);
            mark(&mut t, &index);
            review(&mut t, "2 entries · 2 roots");
            let proposed = [id(&t, &index), order[0]];
            finish(&mut t, &proposed);
            let report = t.app().sweep_receipt();
            assert!(report.partial(), "{report:?}");
            assert_eq!(report.outcome(0).status(), Status::Removed);
            assert_eq!(report.outcome(1).status(), Status::Denied);
            assert_eq!(report.attempts()[1].observed, Observation::VerifiedRemains);
            saved.remove(&index).unwrap();
        }
    }

    assert_eq!(snapshot(home), saved);

    if matches!(case, Case::Deny) {
        fs::set_permissions(&tiles, fs::Permissions::from_mode(0o755)).unwrap();
    }
}
