//! A name alone cannot attach a cache or establish which process wrote it.

use super::*;

const BUNDLE: &str = "org.godotengine.godot";
const DESKTOP: &str = "org.godotengine.Godot";
const MAC: &str = "/home/u/Library/Caches";
const LINUX: &str = "/home/u/.cache";

fn enable(t: &mut Harness, root: &str) {
    let frame = preview(t);
    assert!(frame.contains("[ ] Include caches") && frame.contains("full trees"));
    assert!(!frame.contains(root));
    t.chars("C");
    let frame = t.render();
    assert!(
        frame.contains("[x] Include caches") && frame.contains(&format!("Caches · {root}")),
        "{frame}"
    );
}

fn caches(t: &mut Harness) -> String {
    t.chars("C");
    let frame = t.render();
    assert!(frame.contains("Applications · Caches"), "{frame}");
    t.chars(" W");
    assert_eq!(t.render(), frame);
    frame
}

fn visit(t: &mut Harness, path: &str) {
    let panel = t.render();
    t.key(KeyCode::Enter);
    assert!(t.settle());
    assert_eq!(t.app().view, View::Explorer);
    assert_eq!(t.app().highlighted(), Some(node(t, path)));
    assert_eq!(highlighted_path(t), path);
    t.key(KeyCode::Esc);
    assert_eq!(installed(t), panel);
}

#[test]
fn macos_copies_compete_for_one_measurement_and_a_namesake_never_qualifies() {
    let f = Fixture::new();
    let first = "/Applications/Renamed.app";
    let other = "/home/u/Applications/Second.app";
    let namesake = "/Applications/Godot.app";
    let directory = format!("{MAC}/Godot");
    f.bundle(first, BUNDLE, 9, 4096);
    f.bundle(other, BUNDLE, 3, 1024);
    f.bundle(namesake, "org.example.unrelated", 1, 128);
    f.fs.file(&format!("{directory}/tiles/a"), 200, 131_072)
        .link(
            &format!("{directory}/tiles/a"),
            &format!("{directory}/tiles/b"),
        )
        .file(&format!("{MAC}/Godot-old/big"), 9999, 512)
        .file(&format!("{MAC}/Fake.app/Contents/Info.plist"), 200, 256);
    let mut frames = Vec::new();

    for workers in [1, 4] {
        let mut t = f.harness(Darwin, workers);
        let initial = f.counts();
        enable(&mut t, MAC);
        t.chars("C");
        assert!(!t.render().contains(MAC));
        assert_eq!(f.counts(), initial);
        begin(&mut t);
        let list = installed(&mut t);
        let info = details(&mut t);
        assert!(info.contains(first));
        assert_eq!(f.counts().2 - initial.2, 3);
        assert!(
            !f.fs
                .opened()
                .iter()
                .skip(initial.0)
                .any(|p| p.starts_with(MAC.as_bytes()))
        );
        assert!(caches(&mut t).contains("discovery is off"));
        t.key(KeyCode::Enter);
        assert_eq!(t.app().mode, Mode::Applications);
        t.key(KeyCode::Esc);
        t.key(KeyCode::Esc);

        enable(&mut t, MAC);
        begin(&mut t);
        assert_eq!(installed(&mut t), list);
        assert_eq!(details(&mut t), info);
        assert_eq!(f.counts().2 - initial.2, 6);
        assert_eq!(
            res(&t).totals().allocated - res(&t).totals().unique,
            131_072
        );
        let before = f.counts();
        let panel = caches(&mut t);

        for expected in [
            &directory,
            "262144 B allocated",
            "2 competing declarations",
            "Writer unknown",
            "Selected · 1 of 2",
            first,
            BUNDLE,
            "4.5 standard editor layout",
            "disrupt running apps",
            "may reappear",
        ] {
            assert!(panel.contains(expected), "{expected}\n{panel}");
        }

        golden("applications-caches-macos-140x30", &panel);
        t.chars("]");
        let competing = t.render();
        assert!(competing.contains("Competing · 2 of 2") && competing.contains(other));
        visit(&mut t, &directory);
        t.chars("?");
        assert!(t.render().contains("Include caches"));
        t.key(KeyCode::Esc);
        assert_eq!(t.render(), competing);
        t.key(KeyCode::Esc);
        t.chars("j");
        assert!(caches(&mut t).contains("Selected · 2 of 2"));
        t.key(KeyCode::Esc);
        t.chars("S");
        let unbound = caches(&mut t);
        assert!(unbound.contains("No supported cache rule") && !unbound.contains(&directory));
        t.key(KeyCode::Enter);
        assert_eq!(t.render(), unbound);
        assert!(t.app().selection.set.is_empty());
        assert_eq!(f.counts(), before);
        frames.push((panel, competing));
    }

    assert_eq!(frames[0], frames[1]);
}

#[test]
fn linux_shipped_declaration_and_local_target_show_only_the_confirmed_cache() {
    let f = Fixture::new();
    let redirected = "/redirect/cache";
    let candidate = "/redirect/cache/godot";
    let local = "/opt/files/editor";
    f.fs.file(local, 350, 4096)
        .file("/redirect/cache/godot/tiles/a", 4096, 512)
        .file("/redirect/cache/godot-old/namesake", 7000, 7777)
        .file("/redirect/cache/fake.desktop", 100, 200)
        .file("/redirect/cache/editor", 100, 250)
        .file("/home/u/.cache/godot/decoy", 128, 32768);

    for (command, files) in [("godot %f", false), ("godot %f", true), (local, true)] {
        f.desktop(USER, DESKTOP, "Editor", command);
        f.desktop(SYSTEM, "unrelated", "Godot", "/redirect/cache/editor");
        let mut cfg = config(&["/r"]);
        cfg.min_size = 100_000;
        let mut t = f.with_cache_home(Linux, 3, cfg, move || Some(redirected.into()));
        let initial = f.counts();
        enable(&mut t, redirected);

        if files {
            let proposal = add(&mut t, "f", FILES);
            assert!(proposal.find(FILES).unwrap() < proposal.find(redirected).unwrap());
        } else {
            let proposal = t.render();
            assert!(
                proposal.contains("No files chosen · targets unresolved"),
                "{proposal}"
            );
        }

        assert_eq!(f.counts(), initial);
        begin(&mut t);
        let list = installed(&mut t);

        let expected = if command == local {
            "1 measured · 1 unknown"
        } else {
            "0 measured · 2 unknown"
        };

        assert!(list.contains(expected), "{list}");

        if command != local {
            t.key(KeyCode::End);
        }

        let info = details(&mut t);
        assert!(info.contains("Installation size unknown"), "{info}");
        assert!(info.contains(command), "{info}");
        let panel = caches(&mut t);

        for expected in [
            candidate,
            "512 B allocated",
            "Active desktop ID",
            DESKTOP,
            "Editor",
            command,
        ] {
            assert!(panel.contains(expected), "{expected}\n{panel}");
        }

        assert!(!panel.contains(LINUX));
        let counts = f.counts();
        assert_eq!(counts.2 - initial.2, 2);
        assert!(
            !f.fs
                .opened()
                .iter()
                .any(|p| p.starts_with(LINUX.as_bytes()))
        );
        assert_eq!(t.app().filter.min_size, 100_000);
        t.resize(40, 10);

        if command != local {
            golden("applications-caches-linux-40x10", &t.render());
        }

        t.chars("? W");
        assert!(t.render().contains("Applications · Help"));
        t.key(KeyCode::Esc);
        t.key(KeyCode::End);
        assert!(t.render().contains(command));
        visit(&mut t, candidate);
        t.resize(140, 30);
        assert_eq!(t.render(), panel);
        t.key(KeyCode::Esc);
        t.key(KeyCode::Esc);
        assert_eq!(t.app().filter.min_size, 100_000);
        assert!(t.app().selection.set.is_empty());
        assert_eq!(f.counts(), counts);
    }
}

#[test]
fn a_shared_file_keeps_cache_provenance_independent_of_the_list_label() {
    let target = "/opt/files/editor";
    let cache = "/home/u/.cache/godot";

    for id in ["a", "z"] {
        let f = Fixture::new();
        f.fs.file(target, 350, 4096)
            .file("/home/u/.cache/godot/tiles/a", 4096, 512);
        f.desktop(USER, id, "Other", target);
        f.desktop(USER, DESKTOP, "Editor", target);
        let mut t = f.harness(Linux, 2);
        enable(&mut t, LINUX);
        add(&mut t, "f", FILES);
        begin(&mut t);
        let list = installed(&mut t);
        assert!(list.contains("1 measured · 0 unknown"), "{list}");
        let primary = if id == "a" { "Other" } else { "Editor" };
        assert!(list.contains(&format!("{primary} · 2 refs")), "{list}");

        let panel = caches(&mut t);
        assert!(panel.contains("File · /opt/files/editor"), "{panel}");
        assert!(panel.contains("512 B allocated"), "{panel}");
        assert!(
            panel.contains(&format!("{USER}/{DESKTOP}.desktop")),
            "{panel}"
        );
        assert!(!panel.contains("Other"), "{panel}");
        t.resize(40, 10);
        let small = t.render();
        assert!(small.contains("File · /opt/files/editor"), "{small}");
        visit(&mut t, cache);
        assert!(t.app().selection.set.is_empty());
    }
}

#[test]
fn hidden_uncertain_shadowed_and_flatpak_launchers_do_not_supply_host_cache_evidence() {
    for case in [
        "hidden",
        "shadowed",
        "uncertain",
        "flatpak",
        "outside",
        "dbus",
        "name",
        "unverified",
    ] {
        let f = Fixture::new();
        let host = "/opt/files/godot";
        f.fs.file(host, 13, 2048).mkdir_all("/home/u/.cache/godot");
        f.desktop(SYSTEM, DESKTOP, "Godot", host);

        match case {
            "hidden" => f.desktop(USER, DESKTOP, "User", "godot %f\nHidden=true"),
            "shadowed" => f.desktop(USER, DESKTOP, "User", "unsupported --args"),
            "uncertain" => {
                f.fs.fail_open(USER, libc::EACCES);
            }
            "flatpak" => f.desktop(
                USER,
                DESKTOP,
                "Container",
                &format!("{host}\nX-Flatpak={DESKTOP}"),
            ),
            "outside" => f.desktop(USER, DESKTOP, "Other", "/elsewhere/editor"),
            "dbus" => f.desktop(USER, DESKTOP, "DBus", "godot %f\nDBusActivatable=true"),
            "name" => {
                f.fs.remove(&format!("{SYSTEM}/{DESKTOP}.desktop"));
                f.desktop(USER, "godot", "Godot", host);
            }
            _ => f.record(&format!("{USER}/{DESKTOP}.desktop"), "bad"),
        }

        let mut t = f.harness(Linux, 2);
        enable(&mut t, LINUX);
        add(&mut t, "f", FILES);
        begin(&mut t);
        let list = installed(&mut t);
        assert!(list.contains("1 measured"), "{case}\n{list}");

        for _ in 0..2 {
            let hint = caches(&mut t);
            assert!(hint.contains("No supported cache rule"), "{case}\n{hint}");
            t.key(KeyCode::Enter);
            assert_eq!(t.render(), hint);
            t.key(KeyCode::Esc);
            t.chars("j");
        }
    }
}

#[test]
fn incomplete_and_unknown_cache_sizes_do_not_turn_into_empty_directories() {
    for (case, expected) in [
        ("zero", "Measured cache · 0 B allocated"),
        ("partial", "Measured cache · ≥ 512 B allocated"),
        ("absent", "No observed match"),
        ("missing", "location incomplete or inaccessible"),
        ("denied", "permission"),
        ("leaf", "unreadable"),
        ("link", "Symlink not followed"),
        ("file", "Expected a directory"),
        ("skipped", "excluded"),
        ("mount", "Filesystem boundary"),
        ("weak", "Could not verify"),
        ("mixed", "coincides with data"),
    ] {
        let f = Fixture::new();
        f.desktop(USER, DESKTOP, "Editor", "godot %f");
        let dir = "/home/u/.cache/godot";
        let mut cfg = config(&["/r"]);

        match case {
            "zero" => {
                f.fs.mkdir_all(dir);
            }
            "partial" => {
                f.fs.file(&format!("{dir}/a"), 30, 512)
                    .mkdir_all(&format!("{dir}/secret"))
                    .fail_open(&format!("{dir}/secret"), libc::EACCES);
            }
            "absent" => {
                f.fs.mkdir_all("/home/u/.cache/Godot");
            }
            "missing" => {}
            "denied" => {
                f.fs.mkdir_all(dir).fail_open(LINUX, libc::EACCES);
            }
            "leaf" => {
                f.fs.mkdir_all(dir).fail_open(dir, libc::EACCES);
            }
            "link" => {
                f.fs.file("/outside/stays", 503, 512)
                    .symlink(dir, "/outside");
            }
            "file" => {
                f.fs.file(dir, 100, 4096);
            }
            "skipped" => {
                f.fs.mkdir_all(dir);
                cfg.request.exclude = Exclude::new(&["godot".to_owned()]).unwrap();
            }
            "mount" => {
                f.fs.mount_same_device(dir);
            }
            "weak" => {
                f.fs.mkdir_all(dir).set_btime(LINUX, 0);
            }
            _ => {
                f.fs.mkdir_all("/user/godot");
            }
        }

        let mut t = f.with_cache_home(Linux, 4, cfg, move || {
            (case == "mixed").then(|| "/user".into())
        });
        preview(&mut t);
        t.chars("C");
        begin(&mut t);
        installed(&mut t);
        let panel = caches(&mut t);
        assert!(
            panel.contains(expected),
            "{case} · missing {expected}\n{panel}"
        );

        if matches!(case, "zero" | "partial") {
            visit(&mut t, dir);
        } else {
            assert!(
                panel.contains("Size unknown") && !panel.contains("Enter reveal"),
                "{panel}"
            );
            t.key(KeyCode::Enter);
            assert_eq!(t.render(), panel);
        }

        assert!(!f.fs.opened().iter().any(|p| p.starts_with(b"/outside")));
        assert_eq!(f.counts().2, 1);
    }
}

#[test]
fn changing_only_an_off_tree_writer_record_changes_neither_evidence_nor_selection() {
    for (platform, root, relative) in [(Darwin, MAC, "Godot"), (Linux, LINUX, "godot")] {
        let f = Fixture::new();
        let directory = format!("{root}/{relative}");
        f.bundle("/Applications/Edited.app", BUNDLE, 128, 512);
        f.desktop(USER, DESKTOP, "Editor", "godot %f");
        f.fs.file(&format!("{directory}/part"), 1024, 8192);
        let truth = "/outside/writer";
        f.record(truth, "Editor");
        let mut t = f.harness(platform, 2);
        enable(&mut t, root);
        begin(&mut t);
        let first_list = installed(&mut t);
        let panel = caches(&mut t);
        assert!(panel.contains(&directory) && panel.contains("Writer unknown"));
        let old = res(&t);
        assert!(t.app().selection.set.is_empty());

        f.record(truth, "Helper");
        t.chars("r");
        assert_eq!(installed(&mut t), first_list);
        assert_ne!(res(&t).identity(), old.identity());
        assert_eq!(caches(&mut t), panel);
        assert!(t.app().selection.set.is_empty());
        assert_eq!(f.counts().2, 2);
        assert!(!f.fs.opened().iter().any(|p| p.starts_with(b"/outside")));
        assert!(
            !f.reads
                .lock()
                .unwrap()
                .iter()
                .any(|p| p == Path::new(truth))
        );
    }
}

#[test]
fn overlapping_and_non_utf8_cache_locations_reveal_only_the_exact_native_name() {
    use std::os::unix::ffi::OsStringExt;

    let f = Fixture::new();
    let root = b"/overlap/\xff\x1b[2J";
    let path = b"/overlap/\xff\x1b[2J/godot";
    f.fs.mkdir_all_raw(path)
        .file_raw(b"/overlap/\xff\x1b[2J/godot/part", 1024, 8192)
        .file("/overlap/�/godot/decoy", 4096, 131072);
    f.desktop(USER, DESKTOP, "Editor", "godot %f");
    let mut t = f.with_cache_home(Linux, 3, config(&["/r"]), move || {
        Some(std::ffi::OsString::from_vec(root.to_vec()))
    });
    enable(&mut t, "\"/overlap/\\xff\\x1b[2J\"");
    add(&mut t, "f", "/overlap");
    begin(&mut t);
    installed(&mut t);
    let panel = caches(&mut t);
    assert!(panel.contains("/overlap/\\xff\\x1b[2J/godot"), "{panel}");
    assert!(!panel.contains('\x1b') && !panel.contains('�'));
    assert!(panel.contains("8192 B allocated"));
    let scan = res(&t);
    let id = locate::find(&scan, path).unwrap();
    t.key(KeyCode::Enter);
    assert!(t.settle());
    assert_eq!(t.app().highlighted(), Some(id));
    assert_eq!(locate::path_of(&scan, id), path);
    assert!(t.app().selection.set.is_empty());
    assert_eq!(f.counts().2, 1);
}
