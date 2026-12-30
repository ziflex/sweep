//! Interleave discovery with namespace changes and scan replacement.

use super::*;
use crossbeam_channel::{Receiver, Sender, bounded};
use std::sync::atomic::AtomicBool;

const RECORD: &str = "/user/applications/atlas.desktop";
const OLD: &str = "/opt/files/Old";
const NEW: &str = "/opt/files/New";

const EDITOR: &str = "org.godotengine.Godot";
const ENTRY: &str = "/user/applications/org.godotengine.Godot.desktop";
const CACHE: &str = "/home/u/.cache/godot";

fn atlas() -> Fixture {
    let f = Fixture::new();
    f.fs.file(OLD, 60, 60).file(NEW, 70, 70);
    f.desktop(USER, "atlas", "Atlas", OLD);
    f
}

struct Gate {
    entered: Receiver<()>,
    release: Sender<()>,
    stopped: Receiver<bool>,
}

fn block(f: &Fixture, t: &mut Harness) -> Gate {
    block_at(f, t, RECORD)
}

fn block_at(f: &Fixture, t: &mut Harness, blocked: &'static str) -> Gate {
    let (enter, entered) = bounded(1);
    let (release, await_release) = bounded(1);
    let (finished, stopped) = bounded(1);
    let records = f.records.clone();
    let first = AtomicBool::new(true);
    t.rt.set_application_reader(f.fs.application_reader(move |path, stop| {
        let text = records.lock().unwrap()[path].clone();

        if path == Path::new(blocked) && first.swap(false, Ordering::SeqCst) {
            enter.send(()).unwrap();
            await_release.recv_timeout(WAIT).unwrap();
            finished.send(stop()).unwrap();
        }

        Ok(text)
    }));
    Gate {
        entered,
        release,
        stopped,
    }
}

#[test]
fn same_size_replacements_and_reparented_records_cannot_bind() {
    for replace in [
        "record",
        "parent",
        "target",
        "target parent",
        "reused inode",
    ] {
        let f = atlas();
        let mut t = f.harness(Linux, 2);
        let gate = block(&f, &mut t);
        choose_files(&mut t);
        gate.entered.recv_timeout(WAIT).unwrap();
        let bytes = f.records.lock().unwrap()[Path::new(RECORD)].len() as u64;

        match replace {
            "record" => f.fs.replace_file(RECORD, bytes),
            "parent" => {
                f.fs.rename(USER, "/before");
                f.fs.mkdir_all(USER);
                f.fs.rename("/before/atlas.desktop", RECORD);
            }
            "target" => f.fs.replace_file(OLD, 60),
            "target parent" => {
                f.fs.rename(FILES, "/before");
                f.fs.mkdir_all(FILES);
                f.fs.rename("/before/Old", OLD);
            }
            _ => f.fs.reuse_inode(RECORD, bytes),
        }

        gate.release.send(()).unwrap();
        assert!(!gate.stopped.recv_timeout(WAIT).unwrap());
        let frame = installed(&mut t);
        assert!(
            frame.contains("0 measured · 1 unknown") && frame.contains("Changed or conflicting"),
            "{replace}\n{frame}"
        );
        let info = details(&mut t);
        assert!(!info.contains("Name · Atlas"), "{info}");
    }
}

#[test]
fn cancelled_lookup_keeps_the_old_list_and_a_new_generation_can_finish_first() {
    let f = atlas();
    let mut t = f.harness(Linux, 2);
    choose_files(&mut t);
    installed(&mut t);
    let current = res(&t);
    let gate = block(&f, &mut t);
    t.chars("r");
    gate.entered.recv_timeout(WAIT).unwrap();
    ctrl(&mut t, 'c');
    let frame = installed(&mut t);
    assert!(
        frame.contains("Rescan cancelled") && frame.contains(OLD),
        "{frame}"
    );
    assert!(Arc::ptr_eq(&current, &res(&t)));
    f.desktop(USER, "atlas", "Atlas", NEW);
    t.chars("r");
    let new = installed(&mut t);
    assert!(new.contains(NEW) && !new.contains(OLD), "{new}");
    gate.release.send(()).unwrap();
    assert!(gate.stopped.recv_timeout(WAIT).unwrap());
    assert_entry(&mut t, NEW, "file size");
    assert!(!Arc::ptr_eq(&current, &res(&t)));
}

#[test]
fn shutdown_discards_the_blocked_read_and_ordinary_project_survives_until_install() {
    let f = atlas();
    let mut t = f.harness(Linux, 2);
    let project = res(&t);
    let gate = block(&f, &mut t);
    choose_files(&mut t);
    gate.entered.recv_timeout(WAIT).unwrap();
    let generation = t.app().generation;
    t.chars("2j 4-UW7pOrR1A");
    t.send(Msg::Paste("quit".into()));
    assert_eq!(t.app().generation, generation);
    assert!(Arc::ptr_eq(&project, &res(&t)));
    let exited = exits(&t);
    t.rt.shutdown();
    assert!(exited.iter().all(ended));
    gate.release.send(()).unwrap();
    assert!(gate.stopped.recv_timeout(WAIT).unwrap());
    assert!(Arc::ptr_eq(&project, &res(&t)));
}

fn receive_index(t: &mut Harness) -> DriverEvent {
    use sweep::tui::Next;
    let deadline = std::time::Instant::now() + WAIT;
    let input = crossbeam_channel::never();
    let signals = crossbeam_channel::never();
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        let Next::Msg(msg) = t.rt.next(&input, &signals, Some(left)) else {
            panic!("no application result");
        };

        if let Msg::Driver(event @ DriverEvent::Applications { .. }) = msg {
            return event;
        }

        t.send(msg);
    }
}

fn assert_waiting_for_frame(t: &mut Harness) {
    for event in [
        TerminalEvent::Paste("ignore".into()),
        TerminalEvent::Key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE)),
        TerminalEvent::Key(KeyEvent::new(KeyCode::Char('W'), KeyModifiers::NONE)),
        TerminalEvent::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
        TerminalEvent::Key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)),
    ] {
        let (tx, rx) = bounded(1);
        tx.send(event).unwrap();
        assert!(queued_input(t, &rx).is_none());
    }
}

#[test]
fn unpainted_replacement_and_late_scan_evidence_are_ignored() {
    let f = atlas();
    let mut t = f.harness(Linux, 3);
    choose_files(&mut t);
    let old = receive_index(&mut t);
    t.send(Msg::Driver(old.clone()));

    assert_waiting_for_frame(&mut t);

    assert!(installed(&mut t).contains(OLD));
    let previous = res(&t);
    f.desktop(USER, "atlas", "Atlas", NEW);
    t.chars("r");
    let current = receive_index(&mut t);

    if let (
        DriverEvent::Applications {
            generation,
            result,
            locations,
            ..
        },
        DriverEvent::Applications { index, .. },
    ) = (&current, &old)
    {
        t.send(Msg::Driver(DriverEvent::Applications {
            generation: *generation,
            result: result.clone(),
            locations: locations.clone(),
            index: index.clone(),
        }));
        assert!(Arc::ptr_eq(&previous, &res(&t)));
    }

    t.send(Msg::Driver(current));
    assert_waiting_for_frame(&mut t);
    let new = installed(&mut t);
    assert!(new.contains(NEW) && !new.contains(OLD));
    t.send(Msg::Driver(old.clone()));
    assert_eq!(installed(&mut t), new);
    t.rt.shutdown();
    t.send(Msg::Driver(old));
    assert_eq!(t.render(), new);
}

#[test]
fn unreadable_scope_retains_project_and_selections_but_empty_directory_is_usable() {
    let f = Fixture::new();
    f.fs.mkdir_all("/denied")
        .fail_open("/denied", libc::EACCES)
        .mkdir_all("/empty");
    let mut t = f.harness(Darwin, 2);
    t.chars(" ");
    open_review(&mut t);
    t.chars("A2");
    assert!(t.settle());
    let original = res(&t);
    let marks = t.app().selection.set.clone();
    preview(&mut t);
    t.chars("x");
    add(&mut t, "a", "/denied");
    begin(&mut t);
    assert!(t.settle());
    let frame = t.render();
    assert!(
        frame.contains("No readable locations") && frame.contains("original scan retained"),
        "{frame}"
    );
    assert!(Arc::ptr_eq(&original, &res(&t)));
    assert_eq!(t.app().selection.set, marks);
    assert_eq!(t.app().review.selected(), 2);
    preview(&mut t);
    t.chars("x");
    add(&mut t, "a", "/empty");
    begin(&mut t);
    assert!(installed(&mut t).contains("No applications"));
    assert_eq!(res(&t).roots().len(), 1);
    assert_eq!(res(&t).roots()[0].requested, Path::new("/empty"));

    let previous = res(&t);
    f.fs.remove("/empty");
    t.chars("r");
    let frame = installed(&mut t);
    assert!(
        frame.contains("Rescan failed") && frame.contains("No readable locations"),
        "{frame}"
    );
    assert!(Arc::ptr_eq(&previous, &res(&t)));
}

#[test]
fn changed_xdg_sources_and_resolved_parents_require_a_new_preview_before_traversal() {
    let f = Fixture::new();
    f.fs.mkdir_all("/fresh/applications")
        .symlink("/alias", "/opt");
    let flag = Arc::new(AtomicBool::new(false));
    let changed = flag.clone();
    let env = DriverEnv {
        platform: Linux,
        getenv: Arc::new(move |key| match key {
            "XDG_DATA_HOME" if changed.load(Ordering::SeqCst) => Some("/fresh".into()),
            "XDG_DATA_HOME" => Some("/user".into()),
            "XDG_DATA_DIRS" => Some("/system".into()),
            _ => None,
        }),
        ..env()
    };
    let mut cfg = config(&["/r"]);
    cfg.platform = Linux;
    let mut t = Harness::new(Engine::new(f.fs.clone(), 2), cfg, env, 100, 20);
    assert!(t.settle());
    let opened = f.fs.opened();
    let project = res(&t);
    assert!(preview(&mut t).contains(USER));
    add(&mut t, "f", "/unneeded");
    t.chars("-");
    assert!(!t.render().contains("/unneeded"));
    add(&mut t, "f", "/alias/files");
    flag.store(true, Ordering::SeqCst);

    for files in ["/alias/files", FILES] {
        begin(&mut t);
        assert!(t.pump_until(WAIT, |a| matches!(a.mode, Mode::Scope(_))));
        let frame = t.render();

        for s in [
            "Locations changed",
            "Desktop · /fresh/applications",
            "[Cancel]",
            &format!("Files · {files}"),
        ] {
            assert!(frame.contains(s), "{s}\n{frame}");
        }

        assert_eq!(f.fs.opened(), opened);
        assert!(Arc::ptr_eq(&project, &res(&t)));
    }

    begin(&mut t);
    installed(&mut t);
    assert_eq!(res(&t).roots().len(), 3);
    assert_eq!(res(&t).roots()[2].requested, Path::new(FILES));
}

#[test]
fn vanished_bundle_is_no_longer_reachable_after_rescan_or_a_scope_switch() {
    let f = Fixture::new();
    f.bundle("/Applications/Atlas.app", "org.example.Atlas", 4, 4);
    let mut t = f.harness(Darwin, 2);
    preview(&mut t);
    begin(&mut t);
    assert!(installed(&mut t).contains("Atlas"));
    t.chars("i");
    f.fs.remove("/Applications/Atlas.app");
    t.chars("r");
    let frame = installed(&mut t);
    assert!(
        frame.contains("No applications") && !frame.contains("Atlas"),
        "{frame}"
    );
    t.key(KeyCode::Esc);
    t.chars("O");
    t.key(KeyCode::End);
    t.key(KeyCode::Up);
    t.key(KeyCode::Enter);
    let frame = t.render();
    assert!(frame.contains("/r"), "{frame}");
    begin(&mut t);
    assert!(t.settle());
    t.render();
    t.chars("A");
    assert_eq!(t.app().mode, Mode::Normal);
    assert_eq!(res(&t).roots()[0].requested, Path::new("/r"));
}

#[test]
fn a_replaced_shared_target_invalidates_every_join_but_a_changed_source_only_its_own() {
    const SECOND: &str = "/user/applications/second.desktop";
    for workers in [1, 4] {
        for replaced in [OLD, RECORD, SECOND] {
            let f = atlas();
            f.desktop(USER, "second", "Second", OLD);
            f.desktop(USER, "unrelated", "Other", NEW);
            let mut t = f.harness(Linux, workers);
            let gate = block_at(&f, &mut t, SECOND);
            choose_files(&mut t);
            gate.entered.recv_timeout(WAIT).unwrap();

            let size = if replaced == OLD {
                60
            } else {
                f.records.lock().unwrap()[Path::new(replaced)].len() as u64
            };

            f.fs.replace_file(replaced, size);
            gate.release.send(()).unwrap();
            assert!(!gate.stopped.recv_timeout(WAIT).unwrap());
            let frame = installed(&mut t);
            assert_entry(&mut t, NEW, "file size");
            t.chars("j");
            if replaced == OLD {
                assert!(
                    frame.contains("1 measured · 2 unknown") && !frame.contains(OLD),
                    "{frame}"
                );
                for _ in 0..2 {
                    t.key(KeyCode::Enter);
                    let info = t.render();
                    assert!(
                        info.contains("Changed or conflicting") && !info.contains(OLD),
                        "{info}"
                    );
                    t.key(KeyCode::Esc);
                    t.chars("j");
                }
            } else {
                assert!(frame.contains("2 measured · 1 unknown"), "{frame}");
                let info = assert_entry(&mut t, OLD, "file size");
                assert!(
                    info.contains("1 source record") && !info.contains(replaced),
                    "{info}"
                );
            }
        }
    }
}

#[test]
fn a_nested_desktop_source_must_keep_the_confirmed_spelling() {
    for rename in [true, false] {
        let f = Fixture::new();
        f.fs.file("/tree/Atlas", 7, 7);
        f.desktop("/tree/source", "atlas", "Nested", "/tree/Atlas");
        f.desktop(SYSTEM, "atlas", "Lower", "/tree/Atlas");
        let mut t = f.harness(Linux, 3);
        let mut gate = f.fs.gate("/tree");
        preview(&mut t);
        t.chars("x");
        add(&mut t, "a", "/tree/source");
        add(&mut t, "a", SYSTEM);
        add(&mut t, "f", "/tree");
        begin(&mut t);
        gate.entered.recv_timeout(WAIT).unwrap();

        if rename {
            f.fs.rename("/tree/source", "/tree/other");
            let mut records = f.records.lock().unwrap();
            let text = records
                .remove(Path::new("/tree/source/atlas.desktop"))
                .unwrap();
            records.insert("/tree/other/atlas.desktop".into(), text);
        }

        gate.release();
        let frame = installed(&mut t);
        let info = assert_entry(&mut t, "/tree/Atlas", "file size");

        if rename {
            assert!(frame.contains("Priority ? · Lower"), "{frame}");
            assert!(
                info.contains("Precedence uncertain") && !info.contains("Nested"),
                "{info}"
            );
            t.chars("c");
            let coverage = t.render();
            assert!(
                coverage.contains("/tree/source") && coverage.contains("location changed"),
                "{coverage}"
            );
        } else {
            assert!(
                info.contains("2 source records") && info.contains("Shadowed by source 1"),
                "{info}"
            );
        }

        let reads = f.reads.lock().unwrap();
        assert_eq!(reads.len(), if rename { 1 } else { 2 });
        assert!(!reads.iter().any(|p| p.starts_with("/tree/other")));
    }
}

#[test]
fn a_directory_rescan_that_replaces_the_open_browser_needs_a_new_frame() {
    let f = atlas();
    let mut t = f.harness(Linux, 3);
    choose_files(&mut t);
    installed(&mut t);
    t.chars("1");
    assert_eq!(t.app().view, View::Overview);
    let path = highlighted_path(&t);
    let mut gate = f.fs.gate(&path);
    t.chars("R");
    gate.entered.recv_timeout(WAIT).unwrap();
    t.chars("A");
    assert_eq!(t.app().mode, Mode::Applications);
    assert!(t.render().contains("Atlas"));

    gate.release();
    assert!(t.settle());
    assert_eq!(t.app().mode, Mode::Normal);
    assert_eq!(res(&t).roots().len(), 1);
    assert_eq!(res(&t).roots()[0].requested, Path::new(&path));
    assert_waiting_for_frame(&mut t);
    assert!(t.app().selection.set.is_empty());

    t.render();
    let (tx, rx) = bounded(1);
    tx.send(TerminalEvent::Key(KeyEvent::new(
        KeyCode::Char(' '),
        KeyModifiers::NONE,
    )))
    .unwrap();
    let mark = queued_input(&mut t, &rx).unwrap();
    t.send(mark);
    assert_eq!(t.app().selection.set.len(), 1);
}

#[test]
fn a_redirected_parent_refuses_a_rescan_without_listing_or_suggesting_a_scope_change() {
    let f = atlas();
    f.fs.mkdir_all("/other/files");
    let mut t = f.harness(Linux, 2);
    choose_files(&mut t);
    installed(&mut t);
    let before = res(&t);
    let opened = f.fs.opened();

    f.fs.rename("/opt", "/original");
    f.fs.symlink("/opt", "/other");
    t.chars("r");
    let frame = installed(&mut t);
    assert!(
        frame.contains("Application locations changed") && !frame.contains("O to review"),
        "{frame}"
    );
    assert!(Arc::ptr_eq(&before, &res(&t)));
    assert_eq!(f.fs.opened(), opened);

    f.fs.remove("/opt");
    f.fs.rename("/original", "/opt");
    t.chars("r");
    assert!(installed(&mut t).contains(OLD));
    assert!(!Arc::ptr_eq(&before, &res(&t)));
}

fn editor() -> Fixture {
    let f = Fixture::new();
    f.desktop(USER, EDITOR, "Editor", "godot %f");
    f.fs.file(&format!("{CACHE}/file"), 12, 512);
    f
}

fn start_editor(t: &mut Harness) {
    preview(t);
    t.chars("C");
    begin(t);
}

#[test]
fn a_cache_replacement_during_metadata_reads_cannot_inherit_the_join() {
    for path in [CACHE, "/home/u/.cache", "/home/u"] {
        let f = editor();
        let mut t = f.harness(Linux, 2);
        let gate = block_at(&f, &mut t, ENTRY);
        start_editor(&mut t);
        gate.entered.recv_timeout(WAIT).unwrap();
        f.fs.rename(path, "/original");
        f.fs.file(&format!("{CACHE}/file"), 12, 512);
        gate.release.send(()).unwrap();
        assert!(!gate.stopped.recv_timeout(WAIT).unwrap());
        assert!(installed(&mut t).contains("Editor"));
        t.chars("C");
        let frame = t.render();
        assert!(
            frame.contains("Changed or conflicting") && frame.contains("Size unknown"),
            "{frame}"
        );
        t.key(KeyCode::Enter);
        assert_eq!(t.render(), frame);
        assert!(t.app().selection.set.is_empty());
        t.chars("r");
        installed(&mut t);
        t.chars("C");
        assert!(t.render().contains("512 B allocated"));
    }
}

#[test]
fn cancelled_cache_rescan_keeps_the_panel_until_a_new_declaration_displaces_it() {
    let f = editor();
    let mut t = f.harness(Linux, 2);
    start_editor(&mut t);
    let old = receive_index(&mut t);
    t.send(Msg::Driver(old.clone()));
    installed(&mut t);
    let current = res(&t);
    t.chars("C");
    let panel = t.render();
    t.key(KeyCode::Enter);
    assert_eq!(highlighted_path(&t), CACHE);
    t.chars(" ");
    t.key(KeyCode::Esc);
    assert_eq!(installed(&mut t), panel);
    let mark = t.app().selection.set.clone();
    let gate = block_at(&f, &mut t, ENTRY);
    t.chars("ry");
    gate.entered.recv_timeout(WAIT).unwrap();
    ctrl(&mut t, 'c');
    let frame = installed(&mut t);
    assert!(
        frame.contains("Rescan cancelled") && frame.contains(CACHE),
        "{frame}"
    );
    assert!(Arc::ptr_eq(&current, &res(&t)));
    assert_eq!(t.app().selection.set, mark);
    t.key(KeyCode::Enter);
    assert_eq!(highlighted_path(&t), CACHE);
    t.key(KeyCode::Esc);
    f.desktop(USER, EDITOR, "Changed", "other --mode");
    t.chars("ry");
    let new = installed(&mut t);
    assert!(new.contains("Changed") && !new.contains(CACHE), "{new}");
    assert_eq!(t.app().selection.set, [node(&t, CACHE)].into());
    gate.release.send(()).unwrap();
    assert!(gate.stopped.recv_timeout(WAIT).unwrap());
    t.send(Msg::Driver(old));
    t.chars("C");
    let unavailable = t.render();
    assert!(unavailable.contains("No supported cache rule") && !unavailable.contains(CACHE));
    t.key(KeyCode::Enter);
    assert_eq!(t.render(), unavailable);
    f.fs.remove(ENTRY);
    f.fs.replace_dir(CACHE);
    t.chars("ry");
    assert!(installed(&mut t).contains("No applications"));
    assert!(t.app().selection.set.is_empty());
}

#[test]
fn edited_sources_keep_priority_but_redirected_caches_require_a_new_preview() {
    let f = editor();
    f.fs.file("/other/godot/only", 42, 4096);
    let redirect = Arc::new(AtomicBool::new(false));
    let flag = redirect.clone();
    let mut t = f.with_cache_home(Linux, 2, config(&["/r"]), move || {
        flag.load(Ordering::SeqCst).then(|| "/other".into())
    });
    t.chars(" ");
    open_review(&mut t);
    t.chars("A2");
    assert!(t.settle());
    let original = res(&t);
    let marks = t.app().selection.set.clone();
    let before = f.counts();
    preview(&mut t);
    t.chars("x");
    add(&mut t, "a", USER);
    t.chars("C");
    let first = t.render();
    assert!(
        first.contains("Caches · /home/u/.cache") && first.contains("[Cancel]"),
        "{first}"
    );
    redirect.store(true, Ordering::SeqCst);
    begin(&mut t);
    assert!(t.pump_until(WAIT, |a| matches!(a.mode, Mode::Scope(_))));
    let revised = t.render();

    for expected in ["Locations changed", "[Cancel]", "Caches · /other", USER] {
        assert!(revised.contains(expected), "{expected}\n{revised}");
    }

    assert!(!revised.contains(SYSTEM));
    assert_eq!(before, f.counts());
    assert!(Arc::ptr_eq(&original, &res(&t)));
    assert_eq!(t.app().selection.set, marks);
    assert_eq!(t.app().review.selected(), 2);
    let mut gate = f.fs.gate("/other");
    begin(&mut t);
    gate.entered.recv_timeout(WAIT).unwrap();
    ctrl(&mut t, 'c');
    gate.release();
    assert!(t.settle());
    assert!(Arc::ptr_eq(&original, &res(&t)));
    assert_eq!(t.app().selection.set, marks);
    assert_eq!(t.app().review.selected(), 2);
    start_editor(&mut t);
    installed(&mut t);
    assert_eq!(t.app().review.selected(), 0);
    assert!(t.app().selection.set.is_empty());
    t.chars("C");
    assert!(t.render().contains("/other/godot"));
}

#[test]
fn the_same_paths_can_change_roles_only_through_a_new_scan() {
    let f = editor();
    let mut t = f.harness(Linux, 2);
    preview(&mut t);
    add(&mut t, "f", "/home/u/.cache");
    begin(&mut t);
    installed(&mut t);
    let old = res(&t);
    t.chars("C");
    assert!(t.render().contains("discovery is off"));
    t.key(KeyCode::Esc);
    t.key(KeyCode::Esc);
    start_editor(&mut t);
    installed(&mut t);
    assert!(!Arc::ptr_eq(&old, &res(&t)));
    t.chars("C");
    assert!(t.render().contains(CACHE));
}

#[test]
fn cache_parents_require_reconfirmation_and_cannot_hide_a_mixed_location() {
    for (target, plain) in [("/volume", true), ("/", false)] {
        let f = editor();
        f.fs.mkdir_all("/volume/user/godot")
            .mkdir_all("/user/godot")
            .symlink("/redirect", target);
        let mut t = f.with_cache_home(Linux, 2, config(&["/r"]), || Some("/redirect/user".into()));
        let before = f.counts();
        let old = res(&t);
        start_editor(&mut t);
        assert!(t.pump_until(WAIT, |a| matches!(a.mode, Mode::Scope(_))));
        let proposal = t.render();
        let root = if plain { "/volume/user" } else { "/user" };
        assert!(
            proposal.contains("Locations changed") && proposal.contains("[Cancel]"),
            "{proposal}"
        );
        assert!(proposal.contains(&format!("Caches · {root}")), "{proposal}");
        assert_eq!(
            proposal.contains("standard layout unsupported"),
            !plain,
            "{proposal}"
        );
        assert_eq!(f.counts(), before);
        assert!(Arc::ptr_eq(&old, &res(&t)));
        begin(&mut t);
        installed(&mut t);
        t.chars("C");
        let frame = t.render();
        assert!(frame.contains(&format!("{root}/godot")), "{frame}");
        assert_eq!(frame.contains("Measured cache"), plain);
        assert_eq!(frame.contains("coincides with data"), !plain);
        t.key(KeyCode::Enter);

        if plain {
            assert_eq!(highlighted_path(&t), "/volume/user/godot");
        } else {
            assert_eq!(t.render(), frame);
        }
    }
}

#[test]
fn a_full_preview_keeps_all_desktop_sources_until_a_slot_is_explicitly_freed() {
    let f = Fixture::new();
    let sources = (1..64)
        .map(|i| format!("/root{i}"))
        .collect::<Vec<_>>()
        .join(":");
    let env = DriverEnv {
        platform: Linux,
        getenv: Arc::new(move |key| match key {
            "XDG_DATA_HOME" => Some("/user".into()),
            "XDG_DATA_DIRS" => Some(sources.clone().into()),
            _ => None,
        }),
        ..env()
    };
    let mut cfg = config(&["/r"]);
    cfg.platform = Linux;
    let mut t = Harness::new(Engine::new(f.fs.clone(), 2), cfg, env, 100, 20);
    assert!(t.settle());
    let counts = f.counts();
    preview(&mut t);
    t.key(KeyCode::End);
    t.chars("C");
    let frame = t.render();
    assert!(frame.contains("64 locations maximum") && frame.contains("[ ] Include caches"));
    assert!(frame.contains("64. Desktop · /root63/applications"));
    t.chars("-C");
    let frame = t.render();
    assert!(frame.contains("[x] Include caches") && frame.contains("64. Caches · /home/u/.cache"));
    assert!(frame.contains("63. Desktop · /root62/applications"));
    assert_eq!(f.counts(), counts);
}
