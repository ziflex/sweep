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
    gate.release();
    assert!(t.settle());
    assert!(!Arc::ptr_eq(
        &old,
        t.app().applications.index.as_ref().unwrap()
    ));
    t.chars("A");
    let frame = t.render();
    assert!(
        frame.contains("No applications") && !frame.contains("Atlas"),
        "{frame}"
    );
}
