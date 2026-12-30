//! An active manual backend and an ordinary mark are the positive control.
//! All effects here are on the in-memory fixture.

use super::*;

#[test]
fn inspection_never_requests_removal_and_projection_drops_visits() {
    let Case {
        mut t, fs, calls, ..
    } = case(Behavior::Remove, false);
    let plist = "<plist><dict>\
        <key>CFBundlePackageType</key><string>APPL</string>\
        <key>CFBundleIdentifier</key><string>org.example.Atlas</string>\
        <key>CFBundleExecutable</key><string>Atlas</string>\
        </dict></plist>";
    fs.file(
        "/apps/Atlas.app/Contents/Info.plist",
        plist.len() as u64,
        512,
    )
    .file("/apps/Atlas.app/Contents/MacOS/Atlas", 2048, 2048);
    t.rt.set_application_reader(fs.application_reader(move |_, _| Ok(plist.into())));
    t.chars("OG");
    t.key(KeyCode::Enter);
    t.render();
    t.chars("xa/apps");
    t.key(KeyCode::Enter);
    t.key(KeyCode::Right);
    assert!(t.render().contains("[Scan]"));
    t.key(KeyCode::Enter);
    assert!(t.settle());
    assert!(t.render().contains("1 measured"));
    let reads = fs.stats.reads.load(Ordering::SeqCst);
    let lookups = fs.stats.application_lookups.load(Ordering::SeqCst);
    let selected = node(&t, "/apps/Atlas.app");

    // Deliberately mark in Explorer, then return to the same row.
    t.key(KeyCode::Enter);
    assert_eq!(t.app().highlighted(), Some(selected));
    t.chars(" ");
    assert!(t.settle());
    t.key(KeyCode::Esc);
    assert_eq!(t.app().selection.set, [selected].into());

    for keys in [" W", "i W", "? W?", "c W"] {
        t.chars(keys);
        assert!(t.render().contains("read-only"));
        assert_eq!(t.app().mode, Mode::Applications);
        assert_eq!(t.app().sweep.page, Page::Closed);
        assert_eq!(t.app().selection.set, [selected].into());
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    t.chars("cr");
    assert!(matches!(t.app().mode, Mode::Confirm(_)));
    t.chars("n");
    assert_eq!(t.app().mode, Mode::Applications);
    assert_eq!(reads, fs.stats.reads.load(Ordering::SeqCst));
    assert_eq!(lookups, fs.stats.application_lookups.load(Ordering::SeqCst));

    t.key(KeyCode::Enter);
    assert!(t.app().applications.visiting());
    let old = t.app().applications.index.clone().unwrap();
    let mut gate = blocked_at(&mut t, &fs, "/apps");
    assert!(calls.load(Ordering::SeqCst) > 0);
    t.render();
    t.key(KeyCode::Enter);
    assert!(t.app().data.as_ref().unwrap().projection.hidden(selected));
    assert!(!t.app().applications.visiting());
    assert!(t.app().applications.index.is_none());
    t.chars("A");
    assert_ne!(t.app().mode, Mode::Applications);
    assert!(t.app().refreshing());
    t.chars("1");
    assert!(!t.render().contains("A to browse"));
    gate.release();
    assert!(t.settle());
    assert!(!Arc::ptr_eq(
        &old,
        t.app().applications.index.as_ref().unwrap()
    ));
    assert!(t.render().contains("A to browse"));
    t.chars("A");
    let frame = t.render();
    assert!(
        frame.contains("No applications") && !frame.contains("Atlas"),
        "{frame}"
    );
}

#[test]
fn mandatory_refresh_accepts_the_missing_last_application_location() {
    for redirect in [false, true] {
        refresh_last_location(redirect);
    }
}

fn refresh_last_location(redirect: bool) {
    let Case { mut t, fs, .. } = case(Behavior::Remove, false);
    fs.mkdir_all("/selected/apps/Atlas.app");
    t.chars("OG");
    t.key(KeyCode::Enter);
    t.render();
    t.chars("xa/selected/apps");
    t.key(KeyCode::Enter);
    t.key(KeyCode::Right);
    assert!(t.render().contains("[Scan]"));
    t.key(KeyCode::Enter);
    assert!(t.settle());
    assert!(t.render().contains("Atlas.app"));
    let before = t.app().result().unwrap().identity().clone();
    t.key(KeyCode::Esc);
    t.chars("1 ");
    assert!(t.settle());
    assert_eq!(t.app().selection.set, [node(&t, "/selected/apps")].into());
    let mut gate = blocked_at(&mut t, &fs, "/selected/apps");
    assert!(t.render().contains("2 confirmed removed"));
    t.chars("1");
    assert!(t.app().provisional());
    let opened = fs.opened();

    if redirect {
        fs.mkdir_all("/other/apps");
        fs.replace_with_symlink("/selected", "/other");
    }

    gate.release();

    if redirect {
        assert!(t.pump_until(WAIT, |a| a.report_state() == ReportState::Retry));
        let frame = t.render();
        assert!(
            frame.contains("Application locations changed") && !frame.contains("O to review"),
            "{frame}"
        );
        assert!(t.app().provisional());
        assert_eq!(fs.opened(), opened);
        fs.replace_dir("/selected");
        t.chars("r");
    }

    assert!(t.settle());
    assert!(!t.app().provisional(), "{}", t.render());
    let fresh = t.app().result().unwrap();
    assert_ne!(fresh.identity(), &before);
    assert_eq!(fresh.roots()[0].status, crate::storage::RootStatus::Missing);
    assert!(t.app().sweep.record.is_some());
    t.chars("A");
    let empty = t.render();
    assert!(
        empty.contains("No applications") && !empty.contains("Atlas.app"),
        "{empty}"
    );
    t.key(KeyCode::Esc);
    t.chars("O");
    assert!(matches!(t.app().mode, Mode::Scope(_)));
}

#[test]
fn failed_cache_refresh_keeps_the_receipt_and_retry_only_rebuilds_evidence() {
    for (behavior, outcome) in [
        (Behavior::Remove, "1 confirmed removed"),
        (Behavior::Unknown, "1 uncertain"),
    ] {
        let Case {
            mut t, fs, calls, ..
        } = case(behavior, false);
        let plist = "<plist><dict>\
            <key>CFBundlePackageType</key><string>APPL</string>\
            <key>CFBundleIdentifier</key><string>org.godotengine.godot</string>\
            <key>CFBundleExecutable</key><string>Atlas</string>\
            </dict></plist>";
        let cache = "/home/test/Library/Caches/Godot";
        let file = format!("{cache}/tiles/a");
        fs.file(
            "/apps/Atlas.app/Contents/Info.plist",
            plist.len() as u64,
            512,
        )
        .file("/apps/Atlas.app/Contents/MacOS/Atlas", 2048, 2048)
        .file(&file, 4096, 32768)
        .file(&format!("{cache}/index/b"), 20, 512);
        t.rt.set_application_reader(fs.application_reader(move |_, _| Ok(plist.into())));
        t.resize(140, 30);
        t.chars("OG");
        t.key(KeyCode::Enter);
        t.render();
        t.chars("xa/apps");
        t.key(KeyCode::Enter);
        t.chars("C");
        t.key(KeyCode::Right);
        assert!(t.render().contains("[Scan]"));
        t.key(KeyCode::Enter);
        assert!(t.settle());
        t.render();
        t.chars("C W");
        let initial = t.render();
        assert!(initial.contains("33280 B allocated"), "{initial}");
        let before = t.app().result().unwrap().identity().clone();
        t.key(KeyCode::Enter);
        assert_eq!(t.app().highlighted(), Some(node(&t, cache)));
        let selected = mark(&mut t, &file);
        t.key(KeyCode::Esc);
        t.chars(" W");
        assert_eq!(t.app().selection.set, [selected].into());
        assert_eq!(t.app().sweep.page, Page::Closed);
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        t.key(KeyCode::Enter);

        let mut gate = blocked_at(&mut t, &fs, "/apps");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let report = t.render();
        assert!(report.contains(outcome), "{report}");
        assert!(!t.app().applications.visiting());
        assert!(t.app().applications.index.is_none());
        t.send(Msg::Driver(DriverEvent::Failed {
            generation: t.app().generation,
            message: "cache scan failed".into(),
            interrupted: false,
        }));
        assert_eq!(t.app().report_state(), ReportState::Retry);
        assert!(t.render().contains("Refresh failed · cache scan failed"));
        t.key(KeyCode::Esc);
        t.chars("A");
        assert_ne!(t.app().mode, Mode::Applications);
        assert!(t.app().applications.index.is_none());
        assert!(t.app().provisional());
        assert!(!t.render().contains("33280 B allocated"));
        t.chars("V");
        assert!(t.render().contains(outcome));

        gate.release();
        t.chars("r");
        assert!(t.settle());
        assert_ne!(t.app().result().unwrap().identity(), &before);
        assert!(!t.app().provisional());
        assert!(t.render().contains("Measurements refreshed"));
        t.key(KeyCode::Esc);
        t.chars("AC");
        let fresh = t.render();
        assert!(
            fresh.contains("Measured cache · 512 B allocated"),
            "{fresh}"
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(t.app().selection.set.is_empty());
    }
}
