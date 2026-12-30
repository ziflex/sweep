//! Negative controls and accounting for both native record formats.

use super::*;

#[test]
fn links_are_per_path_ties_survive_reversal_and_filter_is_temporary() {
    let f = Fixture::new();
    f.fs.file("/opt/files/A", 20, 8192)
        .link("/opt/files/A", "/opt/files/B")
        .file("/opt/files/Z", 0, 0);

    for id in ["Z", "B", "A"] {
        f.desktop(USER, id, "Atlas", &format!("/opt/files/{id}"));
    }

    f.desktop(USER, "missing", "Unknown", "/opt/files/absent");
    f.desktop(SYSTEM, "A", "Another", "/opt/files/A");
    let mut frames = Vec::new();

    for workers in [1, 4] {
        let mut cfg = config(&["/r"]);
        cfg.min_size = 100_000;
        let mut t = f.start(Linux, workers, cfg);
        preview(&mut t);
        add(&mut t, "a", SYSTEM);
        add(&mut t, "f", "/opt");
        add(&mut t, "f", FILES);
        add(&mut t, "f", FILES);
        begin(&mut t);
        let frame = installed(&mut t);
        assert!(
            frame.contains("3 measured · 1 unknown") && frame.contains("0 B"),
            "{frame}"
        );
        assert_eq!(res(&t).totals().allocated - res(&t).totals().unique, 8192);
        let info = assert_entry(&mut t, "/opt/files/A", "file size");
        assert!(
            info.contains("2 source records") && info.contains("Hard links · 2 paths"),
            "{info}"
        );
        assert!(info.contains("Shadowed by source 1"), "{info}");
        assert_eq!(t.app().filter.min_size, 100_000);
        t.chars("j");
        assert_entry(&mut t, "/opt/files/B", "file size");
        t.chars("S");
        assert_entry(&mut t, "/opt/files/Z", "file size");
        t.chars("j");
        assert_entry(&mut t, "/opt/files/A", "file size");
        t.chars("j");
        assert_entry(&mut t, "/opt/files/B", "file size");
        t.chars("j");
        assert!(t.render().contains("Target missing"));
        frames.push((frame, info, t.render()));
    }

    assert_eq!(frames[0], frames[1]);
}

#[test]
fn shadowed_targets_are_explicit_even_when_the_first_is_stale_or_hidden() {
    let f = Fixture::new();
    f.fs.file("/opt/files/Visible", 3, 3)
        .file("/opt/files/Second", 2, 2)
        .file("/opt/files/Third", 1, 1);
    f.desktop(USER, "stale", "Stale", "/opt/files/Gone");
    f.desktop(SYSTEM, "stale", "Fallback", "/opt/files/Second");
    f.desktop(USER, "hidden", "Mask", "/opt/files/Visible\nHidden=true");
    f.desktop(SYSTEM, "hidden", "Masked", "/opt/files/Third");
    f.desktop(
        USER,
        "private",
        "Private",
        "/opt/files/Visible\nNoDisplay=true\nOnlyShowIn=Example;\nTryExec=never",
    );
    let mut t = f.harness(Linux, 3);
    choose_files(&mut t);
    let frame = installed(&mut t);
    assert!(frame.contains("3 measured · 2 unknown"), "{frame}");
    assert!(
        frame.contains("Shadowed · Fallback") && frame.contains("Shadowed · Masked"),
        "{frame}"
    );
    let info = assert_entry(&mut t, "/opt/files/Visible", "file size");
    assert!(
        info.contains("1 source record")
            && info.contains("NoDisplay=true")
            && info.contains("OnlyShowIn · Example;")
            && info.contains("hidden on this desktop")
            && info.contains("TryExec present"),
        "{info}"
    );
    t.chars("j");
    let info = assert_entry(&mut t, "/opt/files/Second", "file size");
    assert!(
        info.contains("Shadowed by source 1") && !info.contains("Hidden=true"),
        "{info}"
    );
    t.chars("j");
    let info = assert_entry(&mut t, "/opt/files/Third", "file size");
    assert!(
        info.contains("Shadowed by source 1 · Hidden=true"),
        "{info}"
    );
    t.chars("j");
    assert!(t.render().contains("Hidden=true · masks lower"));
    t.chars("j");
    assert!(t.render().contains("Target missing"));
}

#[test]
fn nested_ids_can_compete_without_becoming_candidates_or_causing_reads() {
    for source in [USER, SYSTEM] {
        let f = Fixture::new();
        f.fs.file("/opt/files/Atlas", 1, 1);
        f.desktop(
            &format!("{source}/org"),
            "atlas",
            "Nested",
            "/opt/files/Atlas",
        );
        f.desktop(SYSTEM, "org-atlas", "Direct", "/opt/files/Atlas");
        let mut t = f.harness(Linux, 2);
        choose_files(&mut t);
        let frame = installed(&mut t);
        assert!(frame.contains("Priority ? · Direct"), "{frame}");
        let info = assert_entry(&mut t, "/opt/files/Atlas", "file size");
        assert!(info.contains("possible nested desktop ID"), "{info}");
        assert!(!info.contains("Nested"));
        assert_eq!(f.counts().2, 1);
    }
}

#[test]
fn unavailable_higher_directory_leaves_precedence_uncertain() {
    let f = Fixture::new();
    f.fs.fail_open(USER, libc::EACCES)
        .file("/opt/files/Atlas", 1, 1);
    f.desktop(SYSTEM, "atlas", "Atlas", "/opt/files/Atlas");
    let mut t = f.harness(Linux, 2);
    choose_files(&mut t);
    assert!(installed(&mut t).contains("Priority ?"));
    let info = assert_entry(&mut t, "/opt/files/Atlas", "file size");
    assert!(info.contains("Precedence uncertain"), "{info}");
    t.chars("c");
    let coverage = t.render();
    assert!(
        coverage.contains(USER) && coverage.contains("permission"),
        "{coverage}"
    );
}

#[test]
fn rejected_records_never_open_and_rejected_targets_never_supply_sizes() {
    let f = Fixture::new();
    f.fs.file("/outside/sentinel", 50, 50)
        .symlink("/user/applications/link.desktop", "/outside/sentinel")
        .fifo("/user/applications/pipe.desktop")
        .file("/user/applications/huge.desktop", 1_048_577, 4)
        .file("/opt/files/skip", 50, 50)
        .symlink("/opt/files/link", "/outside/sentinel")
        .fifo("/opt/files/pipe")
        .file("/opt/files/inside/deeper", 50, 50);

    for file in ["skip", "link", "pipe", "inside/deeper"] {
        f.desktop(
            SYSTEM,
            file.split('/').next().unwrap(),
            "Atlas",
            &format!("{FILES}/{file}"),
        );
    }

    f.desktop(
        SYSTEM,
        "broken",
        "Unsafe\nExec=/outside/sentinel",
        "/opt/files/skip",
    );
    f.desktop(
        SYSTEM,
        "escape",
        "Unsafe\u{1b}[31m\\n\u{202e}",
        "/outside/sentinel",
    );
    f.desktop(SYSTEM, "args", "Arguments", "/opt/files/skip %u");
    let mut cfg = config(&["/r"]);
    cfg.request.exclude_raw = vec!["skip".into()];
    cfg.request.exclude = Exclude::new(&cfg.request.exclude_raw).unwrap();
    cfg.request.probe = true;
    let mut t = f.start(Linux, 2, cfg);
    let probes = f.probes.load(Ordering::SeqCst);
    assert!(
        probes > 0,
        "ordinary opt-in probes are the positive control"
    );
    choose_files(&mut t);
    let frame = installed(&mut t);
    assert_eq!(f.probes.load(Ordering::SeqCst), probes);
    assert!(frame.contains("0 measured · 10 unknown"), "{frame}");
    assert!(!frame.contains(['\x1b', '\u{202e}']), "{frame}");
    let mut reasons = Vec::new();

    for _ in 0..10 {
        let info = details(&mut t);
        assert!(!info.contains("Measured file size") && !info.contains(['\x1b', '\u{202e}']));
        reasons.push(info);
        t.key(KeyCode::Esc);
        t.chars("j");
    }

    for (why, count) in [
        ("Symlink or special file", 2),
        ("exceeds 1 MiB", 1),
        ("Outside selected", 2),
        ("Target excluded", 1),
        ("not a regular application file", 2),
        ("Duplicate or conflicting", 1),
        ("Exec needs one literal", 1),
    ] {
        assert_eq!(
            reasons.iter().filter(|s| s.contains(why)).count(),
            count,
            "{why}\n{frame}"
        );
    }

    let reads = f.reads.lock().unwrap();
    assert_eq!(reads.len(), 7);
    assert!(reads.iter().all(|p| p.starts_with(SYSTEM)));
    assert!(!f.fs.opened().iter().any(|p| p.starts_with(b"/outside")));
    drop(reads);
    t.chars("r");
    installed(&mut t);
    assert_eq!(f.probes.load(Ordering::SeqCst), probes);
}

#[test]
fn unsupported_bundles_keep_folder_measurements_distinct_from_partial_traversal() {
    let f = Fixture::new();
    let partial = "/Applications/Partial.app";
    let other = "/Applications/Other.app";
    f.bundle(partial, "org.example.One", 20, 20);
    f.bundle(other, "org.example.Two", 10, 10);
    f.bundle("/Applications/Missing.app", "org.example.Gone", 1, 1);
    f.fs.remove("/Applications/Missing.app/Contents/MacOS/Atlas");
    f.fs.mkdir_all("/Applications/Partial.app/Cache")
        .fail_open("/Applications/Partial.app/Cache", libc::EACCES)
        .mkdir_all("/Applications/Empty.app")
        .symlink(
            "/Applications/Redirect.app/Contents/Info.plist",
            "/outside/sentinel",
        )
        .file("/Applications/Binary.app/file", 800_000, 800_000);
    f.record("/Applications/Binary.app/Contents/Info.plist", "bplist00");
    f.record("/Applications/Broken.app/Contents/Info.plist", "<plist>");
    let mut t = f.harness(Darwin, 2);
    preview(&mut t);
    begin(&mut t);
    let frame = installed(&mut t);
    assert!(
        frame.contains("7 measured · 0 unknown") && frame.contains('≥'),
        "{frame}"
    );
    let info = assert_entry(&mut t, partial, "bundle");
    assert!(
        info.contains("org.example.One") && info.contains("Traversal partial"),
        "{info}"
    );
    t.chars("j");
    assert!(assert_entry(&mut t, other, "bundle").contains("org.example.Two"));
    t.chars("j");
    let info = assert_entry(&mut t, "/Applications/Binary.app", "folder");
    assert!(
        info.contains("Binary plist") && info.contains("Traversal complete"),
        "{info}"
    );
    let mut reasons = Vec::new();

    for _ in 0..4 {
        t.chars("j");
        reasons.push(details(&mut t));
        t.key(KeyCode::Esc);
    }

    for why in [
        "Main file missing",
        "Symlink or special",
        "Malformed or unsupported XML",
        "Record missing",
    ] {
        assert!(reasons.iter().any(|s| s.contains(why)), "{why}\n{frame}");
    }

    assert_eq!(f.counts().2, 5);
}

#[test]
fn bounded_discovery_reports_exhaustion_without_truncating_the_scan() {
    let f = Fixture::new();

    for i in 0..2050 {
        f.fs.fifo(&format!("/user/applications/{i:04}.desktop"));
    }

    let mut t = f.harness(Linux, 2);
    choose_files(&mut t);
    let frame = installed(&mut t);
    assert!(frame.contains("2048 unknown"), "{frame}");
    assert_eq!(res(&t).node(node(&t, USER)).child_count(), 2050);
    assert_eq!(f.counts().2, 0);
    t.chars("c");
    assert!(t.render().contains("Discovery limit · 2,048 records"));
}

#[test]
fn startup_and_ordinary_rescans_ignore_records_even_in_the_scanned_directory() {
    for platform in [Darwin, Linux] {
        let f = Fixture::new();
        f.bundle("/r/Atlas.app", "org.example.Atlas", 42, 42);
        f.desktop("/r", "atlas", "Atlas", "/r/Atlas");
        f.fs.file("/r/Atlas", 4, 4);
        let mut t = f.harness(platform, 2);
        t.chars("r");
        assert!(t.settle());
        assert_eq!((f.counts().1, f.counts().2), (0, 0));
        t.chars("A");
        assert_eq!(t.app().mode, Mode::Normal);
    }
}

#[test]
fn source_pages_keep_each_reference_when_help_and_resize_interrupt_details() {
    let f = Fixture::new();
    f.fs.file("/opt/files/Atlas", 20, 20);

    for id in 1..=9 {
        f.desktop(USER, &format!("atlas{id}"), "Atlas", "/opt/files/Atlas");
    }

    let mut t = f.harness(Linux, 4);
    choose_files(&mut t);
    let list = installed(&mut t);
    assert!(list.contains("Atlas · 9 refs"));
    let counts = f.counts();
    let first = details(&mut t);
    assert!(
        first.contains("Sources 1–8 of 9") && first.contains("atlas1.desktop"),
        "{first}"
    );
    // A PTY resize can reach the backend before the event queue.
    t.terminal.backend_mut().resize(40, 10);
    assert!(t.render().contains("Applications · Details"));
    t.resize(40, 10);
    t.chars("]?");
    t.terminal.backend_mut().resize(140, 30);
    assert!(t.render().contains("Applications · Help"));
    t.terminal.backend_mut().resize(40, 10);
    t.key(KeyCode::Esc);
    t.key(KeyCode::End);
    assert!(t.render().contains("atlas9.desktop"));
    t.resize(140, 30);
    let last = t.render();
    assert!(
        last.contains("Sources 9–9 of 9") && last.contains("atlas9.desktop"),
        "{last}"
    );
    t.chars("[");
    assert_eq!(first, t.render());
    t.key(KeyCode::Esc);
    assert_eq!(list, t.render());
    assert_eq!(counts, f.counts());
}

#[test]
fn metadata_budget_stops_before_reading_the_next_record() {
    let f = Fixture::new();

    for id in 0..17 {
        f.fs.file(&format!("{USER}/{id:02}.desktop"), 1 << 20, 16);
    }

    let mut t = f.harness(Linux, 2);
    let reads = f.reads.clone();
    t.rt.set_application_reader(f.fs.application_reader(move |path, _| {
        reads.lock().unwrap().push(path.into());
        Ok("#".repeat(1 << 20))
    }));
    choose_files(&mut t);
    let list = installed(&mut t);
    assert!(list.contains("16 unknown"), "{list}");
    assert_eq!(f.counts().2, 16);
    assert_eq!(res(&t).node(node(&t, USER)).child_count(), 17);
    t.chars("c");
    assert!(t.render().contains("Discovery limit · 16 MiB"));
}

#[test]
fn unreported_birth_times_and_weak_ancestry_leave_only_an_observation() {
    for weak in [
        "/Applications",
        "/Applications/Atlas.app/Contents/Info.plist",
        "/Applications/Atlas.app/Contents/MacOS/Atlas",
    ] {
        let f = Fixture::new();
        f.bundle("/Applications/Atlas.app", "org.example.Atlas", 1000, 4096);
        f.fs.set_btime(weak, 0);
        let mut t = f.harness(Darwin, 2);
        preview(&mut t);
        begin(&mut t);
        let list = installed(&mut t);
        assert!(
            list.contains("folder") && !list.contains("bundle"),
            "{weak}\n{list}"
        );
        let info = assert_entry(&mut t, "/Applications/Atlas.app", "folder");
        assert!(
            info.contains("Could not verify") && !info.contains("org.example.Atlas"),
            "{info}"
        );
        assert_eq!(f.counts().2, usize::from(weak.ends_with("MacOS/Atlas")));
    }
}

#[test]
fn only_a_selected_outer_application_candidate_suppresses_helpers() {
    let f = Fixture::new();
    let source = "/staging.example.app";
    let nested = "/staging.example.app/Atlas.app/Contents/Helpers";
    f.bundle(&format!("{source}/Atlas.app"), "org.example.Atlas", 12, 512);
    f.bundle(
        &format!("{source}/Beacon.app"),
        "org.example.Beacon",
        2,
        1024,
    );
    f.bundle(&format!("{nested}/Helper.app"), "org.example.Helper", 1, 16);
    for roots in [
        vec![source],
        vec![nested, source],
        vec![source, nested],
        vec![nested],
    ] {
        let mut t = f.harness(Darwin, 2);
        preview(&mut t);
        t.chars("x");

        for root in &roots {
            add(&mut t, "a", root);
        }

        begin(&mut t);
        let frame = installed(&mut t);
        if roots == [nested] {
            assert!(
                frame.contains("1 measured") && frame.contains("Helper.app"),
                "{frame}"
            );
        } else {
            assert!(
                frame.contains("2 measured")
                    && frame.contains("Atlas.app")
                    && frame.contains("Beacon.app")
                    && !frame.contains("Helper.app"),
                "{frame}"
            );
        }
    }
}

#[test]
fn the_primary_label_prefers_an_active_name_without_reordering_masked_sources() {
    let f = Fixture::new();
    f.fs.file("/opt/files/Current", 12, 12);
    f.record(
        "/user/applications/a.desktop",
        "[Desktop Entry]\nHidden=true\n",
    );
    f.desktop(SYSTEM, "a", "Old", "/opt/files/Current");
    f.desktop(SYSTEM, "b", "Preferred", "/opt/files/Current");
    let mut t = f.harness(Linux, 3);
    choose_files(&mut t);
    let frame = installed(&mut t);
    assert!(
        frame.contains("Preferred · 2 refs") && !frame.contains("Old ·"),
        "{frame}"
    );
    let evidence = assert_entry(&mut t, "/opt/files/Current", "file size");
    assert!(evidence.contains("Shadowed by source 1 · Hidden=true"));
    assert!(evidence.find("Name · Old").unwrap() < evidence.find("Name · Preferred").unwrap());
}

#[test]
fn missing_active_names_cannot_promote_a_shadowed_name() {
    for name in ["", "Name=\n", "Name=  \n", "Name=\\s\\s\n"] {
        let f = Fixture::new();
        f.fs.file("/opt/files/Current", 12, 12);
        f.record(
            "/user/applications/a.desktop",
            "[Desktop Entry]\nHidden=true\n",
        );
        f.desktop(SYSTEM, "a", "Old", "/opt/files/Current");
        f.record(
            "/system/applications/b.desktop",
            &format!("[Desktop Entry]\nType=Application\n{name}Exec=/opt/files/Current\n"),
        );

        let mut t = f.harness(Linux, 3);
        choose_files(&mut t);
        let frame = installed(&mut t);
        assert!(
            frame.contains("Current · 2 refs") && !frame.contains("Old ·"),
            "{frame}"
        );
        let info = assert_entry(&mut t, "/opt/files/Current", "file size");
        assert!(info.contains("Shadowed by source 1 · Hidden=true"));
        assert!(info.find("Name · Old").unwrap() < info.find("Desktop ID · b.desktop").unwrap());

        // Another name in the same active class is still usable.
        f.desktop(SYSTEM, "c", "Named", "/opt/files/Current");
        t.chars("r");
        assert!(installed(&mut t).contains("Named · 3 refs"));
    }
}

#[test]
fn a_known_reservation_still_shadows_lower_ids_after_an_uncertain_source() {
    for mask in [false, true] {
        let f = Fixture::new();
        f.fs.file("/opt/files/Final", 12, 12);
        f.record(
            "/user/applications/a.desktop",
            "[Desktop Entry]\nType=Malformed\n",
        );

        let target = if mask {
            "/opt/files/Gone\nHidden=true"
        } else {
            "/opt/files/Gone"
        };

        f.desktop(SYSTEM, "a", "Middle", target);
        f.desktop("/third", "a", "Last", "/opt/files/Final");
        let mut t = f.harness(Linux, 2);
        preview(&mut t);
        add(&mut t, "a", "/third");
        add(&mut t, "f", FILES);
        begin(&mut t);
        let frame = installed(&mut t);
        assert!(frame.contains("Priority ? · Middle"), "{frame}");
        assert!(frame.contains("Shadowed · Last"), "{frame}");
        let info = assert_entry(&mut t, "/opt/files/Final", "file size");
        assert!(info.contains("Shadowed by source 2"), "{info}");
        assert_eq!(info.contains("Hidden=true"), mask, "{info}");
    }
}
