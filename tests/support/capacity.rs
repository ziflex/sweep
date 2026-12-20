//! Volume lookups are independent of directory reads and UI frames.

use super::*;
use crossbeam_channel::bounded;
use std::sync::atomic::{AtomicUsize, Ordering};
use sweep::tui::text;

fn data() -> Volume {
    Volume {
        mount_point: "/System/Volumes/Data".into(),
        device: "/dev/disk3s5".into(),
        fs_type: "apfs".into(),
        total: 994_662_584_320,
        available: 258_855_690_240,
        used: 735_806_894_080,
        local: true,
        ..Volume::default()
    }
}

fn publish(t: &mut Harness, volumes: Vec<Volume>) {
    t.send(Msg::Driver(DriverEvent::Volumes {
        generation: t.app().generation,
        volumes,
    }));
}

#[test]
fn capacity_skips_final_links_and_refused_automounts() {
    use sweep::platform::{ErrClass, Platform};

    for platform in [Platform::Darwin, Platform::Linux] {
        let fs = fixture();
        fs.mkdir_all("/other")
            .symlink("/link", "/other")
            .mkdir_all("/auto")
            .fail_open_with("/auto", FsError::automount_not_triggered())
            .mkdir_all("/changed")
            .fail_open_with("/changed", FsError::identity_changed());
        let mut cfg = config(&["/link", "/auto", "/changed", "/r"]);
        let mut e = env();
        cfg.platform = platform;
        e.platform = platform;
        let (record, calls) = crossbeam_channel::unbounded();
        e.volume_of = Arc::new(move |p| {
            record.send(p.to_path_buf()).unwrap();
            Ok(Volume {
                mount_point: p.to_path_buf(),
                ..data()
            })
        });
        let mut t = Harness::new(Engine::new(fs, 1), cfg, e, 100, 18);
        assert!(t.settle());
        let r = res(&t);
        for (i, class) in [
            ErrClass::SymlinkNotFollowed,
            ErrClass::AutomountNotTriggered,
            ErrClass::Changed,
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(
                r.node(r.roots()[i].node.unwrap()).issues()[0].class(),
                class
            );
        }
        assert_eq!(calls.try_iter().collect::<Vec<_>>(), [Path::new("/r")]);
        let volumes = t.app().data.as_ref().unwrap().volumes.as_ref().unwrap();
        assert_eq!(volumes.len(), 1);
        assert_eq!(volumes[0].mount_point, Path::new("/r"));
    }
}

#[test]
fn free_now_and_help_keep_the_figures_separate_from_scan_totals() {
    let fs = fixture();
    fs.fail_open("/r/cache", libc::EACCES);
    let mut t = ready(&fs, &["/r", "/missing"], 100, 18);
    let mut v = data();
    v.important = Some(332_514_689_342);
    publish(&mut t, vec![v.clone()]);
    for (w, h) in [(100, 18), (80, 24), (40, 10)] {
        t.resize(w, h);
        let frame = theme_text(&mut t);
        assert!(frame.contains("Allocated ≥"), "{frame}");
        assert!(frame.contains("Free now 258.9 GB of 994.7 GB"), "{frame}");
        assert!(frame.contains("Data"), "{frame}");
        assert!(
            frame.contains("Estimated for important writes 332.5 GB"),
            "{frame}"
        );
        assert!(frame.lines().last().unwrap().contains("? help"));
        assert_eq!(t.app().list_height(), usize::from(h) - 9);
        if w != 80 {
            golden(&format!("capacity-{w}x{h}"), &frame);
        }
    }
    t.chars("?");
    let help = t.render();
    assert!(
        help.contains("purgeable") && help.contains("automatically"),
        "{help}"
    );
    assert!(help.lines().last().unwrap().ends_with("Esc close"));
    golden("capacity-help-40x10", &help);
    t.resize(100, 18);
    let help = t.render();
    for phrase in [
        "Do not add the two",
        "/System/Volumes/Data",
        "332.5 GB",
        "share space",
    ] {
        assert!(help.contains(phrase), "{help}");
    }
    t.key(KeyCode::Esc);
    t.resize(40, 10);
    v.available = 265_200_000_000;
    v.important = None;
    publish(&mut t, vec![v.clone()]);
    let frame = t.render();
    assert!(frame.contains("Free now 265.2 GB of 994.7 GB") && frame.contains("macOS"));
    golden("capacity-fallback-40x10", &frame);

    for important in [
        Some(0),
        Some(v.available - 1),
        Some(v.available + 1),
        Some(v.total + 1),
    ] {
        v.important = important;
        publish(&mut t, vec![v.clone()]);
        assert_eq!(t.render(), frame);
    }
    v.available = 0;
    v.important = Some(0);
    publish(&mut t, vec![v]);
    assert!(t.render().contains("Free now 0 B of 994.7 GB"));
    publish(&mut t, vec![]);
    let missing = t.render();
    assert!(missing.contains("Volumes: unavailable") && !missing.contains("0 B of"));
}

#[test]
fn default_targets_keep_the_narrow_summary_while_the_reader_is_blocked() {
    let fs = Arc::new(MemFs::new());
    fs.mkdir_all("/home/u/.cargo");
    let mut cfg = config(&[]);
    cfg.request.scope = Scope::Defaults;
    let (start, started) = bounded(1);
    let (release, gate) = bounded::<()>(0);
    let mut e = env();
    e.volume_of = Arc::new(|_| Ok(data()));
    e.important_capacity = Some(Arc::new(move |_| {
        start.send(()).unwrap();
        let _ = gate.recv_timeout(WAIT);
        Some(332_514_689_342)
    }));
    let mut t = Harness::new(Engine::new(fs, 1), cfg, e, 40, 10);
    started.recv_timeout(WAIT).unwrap();
    assert!(t.settle());
    let frame = t.render();
    assert!(
        frame.contains("present, ") && frame.contains("absent)"),
        "{frame}"
    );
    assert!(frame.contains("Free now 258.9 GB of 994.7 GB") && frame.contains("macOS"));
    let [driver, queries] = exits(&t);
    drop(t);
    assert!(ended(&driver) && ended(&queries));
    release.send_timeout((), WAIT).unwrap();
}

#[test]
fn help_wraps_full_escaped_mount_points_and_keeps_exclusions_visible() {
    let mut cfg = config(&["/r"]);
    cfg.request.exclude_raw = vec!["*.o".into()];
    let mut t = Harness::new(Engine::new(fixture(), 1), cfg, env(), 40, 10);
    assert!(t.settle());
    t.chars("1");
    let mut v = data();
    v.mount_point = format!("/Volumes/{}\x1b[2J\u{202e}XYZ", "名前".repeat(24)).into();
    let safe = text::display(v.mount_point.as_os_str().as_encoded_bytes());
    publish(&mut t, vec![v]);
    let frame = t.render();
    assert!(frame.contains("Free now 258.9 GB of 994.7 GB") && frame.contains("XYZ"));
    assert!(frame.contains("excluding *.o") && frame.contains("? help"));
    t.chars("?");
    let mut joined = String::new();
    for _ in 0..5 {
        let help = t.render();
        assert!(!help.contains(['\x1b', '\u{202e}']));
        for row in help.lines().skip(1).take(6) {
            joined.push_str(row.trim_matches('│').trim());
        }
        t.key(KeyCode::PageDown);
    }
    assert!(joined.contains(&safe), "{joined}");
    t.key(KeyCode::End);
    publish(&mut t, vec![]);
    assert!(t.render().contains("Review stays read-only."));
}

#[test]
fn exclusions_keep_their_line_and_still_carry_the_estimate() {
    let mut cfg = config(&["/r"]);
    cfg.request.exclude_raw = vec!["*.o".into()];
    let mut t = Harness::new(Engine::new(fixture(), 1), cfg, env(), 100, 18);
    assert!(t.settle());
    t.chars("1");
    let mut v = data();
    v.important = Some(332_514_689_342);
    publish(&mut t, vec![v]);
    for (w, h, shown) in [
        (100, 18, "Estimated for important writes 332.5 GB"),
        (40, 10, "excluding *.o · ? estimate"),
    ] {
        t.resize(w, h);
        let frame = t.render();
        assert!(
            frame.contains("excluding *.o") && frame.contains(shown),
            "{frame}"
        );
        assert!(frame.lines().last().unwrap().contains("? help"), "{frame}");
    }
    // Room on the exclusions line: the estimate itself follows them.
    t.resize(64, 10);
    let frame = t.render();
    assert!(
        frame.contains("excluding *.o · Estimated for important writes 332.5 GB"),
        "{frame}"
    );
}

#[test]
fn lookups_scale_with_mounts_and_rendering_does_no_io() {
    let fs = fixture();
    for i in 0..500 {
        fs.file(&format!("/r/nested/{i}"), 1, 4096);
    }
    for root in ["/s", "/t", "/u", "/v", "/w"] {
        fs.mkdir_all(root);
    }
    let mut e = env();
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    e.volume_of = Arc::new(move |p| {
        count.fetch_add(1, Ordering::SeqCst);
        let mut v = data();
        match p.to_str().unwrap() {
            "/r" | "/s" => (),
            "/t" => {
                v.mount_point = "/".into();
                v.read_only = true;
            }
            "/u" => {
                v.mount_point = "/Volumes/Other".into();
                v.fs_type = "exfat".into();
            }
            "/v" => {
                v.mount_point = "/Volumes/Remote".into();
                v.local = false;
            }
            "/w" => v.mount_point = "/Volumes/Work".into(),
            _ => unreachable!(),
        }
        Ok(v)
    });
    let (send, reads) = bounded(20);
    e.important_capacity = Some(Arc::new(move |v| {
        send.send((v.mount_point.clone(), std::thread::current().id()))
            .unwrap();
        Some(332_514_689_342)
    }));
    let mut t = Harness::new(
        Engine::new(fs.clone(), 1),
        config(&["/r", "/s", "/t", "/u", "/v", "/w"]),
        e,
        100,
        24,
    );
    assert!(t.pump_until(WAIT, |a| {
        a.data
            .as_ref()
            .and_then(|d| d.volumes.as_ref())
            .is_some_and(|vs| vs.iter().filter(|v| v.important.is_some()).count() == 2)
    }));
    let opened = fs.opened();
    assert_eq!(calls.load(Ordering::SeqCst), 6);
    let first = reads.try_recv().unwrap();
    let second = reads.try_recv().unwrap();
    assert_eq!(first.0, data().mount_point);
    assert_eq!(second.0, Path::new("/Volumes/Work"));
    assert_ne!(first.1, std::thread::current().id());
    assert_eq!(first.1, second.1);
    let overview = t.render();
    // The read-only "/" sorts first; the writable Data mount leads instead,
    // with its estimate inline and the caveat that it includes Free now.
    assert!(
        overview.contains("/System/Volumes/Data +4 · Estimated for important writes 332.5 GB")
            && overview.contains("Estimate includes Free now."),
        "{overview}"
    );
    t.chars("?");
    let help = t.render();
    assert_eq!(
        help.matches("Free now 258.9 GB of 994.7 GB").count(),
        5,
        "{help}"
    );
    assert_eq!(help.matches("Estimated for important writes").count(), 2);
    assert!(help.contains("share space") && !help.contains("517.7 GB"));
    for width in [40, 80, 120, 40] {
        t.resize(width, 10);
        t.key(KeyCode::PageDown);
        t.render();
        t.key(KeyCode::Home);
        t.chars("?");
        t.render();
        t.chars("?");
    }
    assert_eq!(fs.opened(), opened);
    assert_eq!(calls.load(Ordering::SeqCst), 6);
    assert!(reads.is_empty());
}

#[test]
fn a_blocked_estimate_cannot_delay_free_now_or_take_the_only_scan_worker() {
    let (send, entered) = bounded(8);
    let (release, gate) = bounded::<()>(0);
    let first = std::sync::atomic::AtomicBool::new(true);
    let mut e = env();
    e.important_capacity = Some(Arc::new(move |_| {
        send.send(std::thread::current().id()).unwrap();
        if first.swap(false, Ordering::SeqCst) {
            let _ = gate.recv_timeout(WAIT);
            Some(400_000_000_000)
        } else {
            Some(310_000_000_000)
        }
    }));
    let mut t = Harness::new(Engine::new(fixture(), 1), config(&["/r"]), e, 100, 18);
    let worker = entered.recv_timeout(WAIT).unwrap();
    assert!(t.settle());
    t.chars("1");
    let basic = t.render();
    assert!(basic.contains("Free now 200.0 GB") && !basic.contains("important writes"));
    let old = t.app().generation;
    t.chars("r");
    assert!(t.settle());
    assert_eq!(t.app().data.as_ref().unwrap().generation, old + 1);
    assert!(entered.is_empty());
    drop(release);
    // Even when the second batch timed out, a third scan can use this reader.
    t.chars("r");
    assert!(t.pump_until(WAIT, |a| a.data.as_ref().is_some_and(|d| {
        d.generation == old + 2
            && d.volumes
                .as_ref()
                .is_some_and(|vs| vs[0].important == Some(310_000_000_000))
    })));
    assert_eq!(entered.recv_timeout(WAIT).unwrap(), worker);
    t.send(Msg::Driver(DriverEvent::Volumes {
        generation: old,
        volumes: vec![data()],
    }));
    let frame = t.render();
    assert!(
        frame.contains("310.0 GB") && !frame.contains("400.0 GB"),
        "{frame}"
    );
}
