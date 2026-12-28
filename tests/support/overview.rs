//! Overview describes the installed scan even while a replacement is in flight.

use super::*;
use sweep::platform::Platform;

const PLATFORMS: [Platform; 2] = [Platform::Darwin, Platform::Linux];
const HOME: &str = "/home/u";

fn start(fs: &Arc<MemFs>, platform: Platform, scope: Scope) -> Harness {
    let mut cfg = config(&[]);
    cfg.platform = platform;
    cfg.request.scope = scope;
    let driver = DriverEnv { platform, ..env() };
    Harness::new(Engine::new(fs.clone(), 2), cfg, driver, 100, 18)
}

#[test]
fn complete_defaults_can_cover_only_part_of_the_volume() {
    for platform in PLATFORMS {
        let fs = Arc::new(MemFs::new());
        fs.file("/home/u/.cargo/cache", 40_000_000_000, 40_000_000_000)
            .file("/home/u/elsewhere/data", 80_000_000_000, 80_000_000_000);
        let mut t = start(&fs, platform, Scope::Defaults);
        assert!(t.settle());
        assert_eq!(t.app().view, View::Overview);
        let loaded = t.app().data.as_ref().unwrap();
        assert_eq!(loaded.rows.len(), 1);
        assert!(!loaded.not_present.is_empty());
        let title = format!(
            "Default targets (1 present, {} absent)",
            loaded.not_present.len()
        );
        assert!(locate::find(&res(&t), b"/home/u/elsewhere").is_none());
        t.send(Msg::Driver(DriverEvent::Volumes {
            generation: t.app().generation,
            volumes: vec![Volume {
                mount_point: "/".into(),
                local: true,
                total: 500_000_000_000,
                used: 300_000_000_000,
                available: 200_000_000_000,
                ..Volume::default()
            }],
        }));
        let opened = fs.opened();

        for (w, h) in [(100, 18), (40, 10), (100, 18)] {
            t.resize(w, h);
            let frame = t.render();

            for value in [
                title.as_str(),
                "Complete for this scope",
                "Cargo home",
                "Allocated 40.0 GB",
                "Free now 200.0 GB of 500.0 GB",
            ] {
                assert!(frame.contains(value), "{value}\n{frame}");
            }

            assert!(
                !frame.contains("260.0 GB") && !frame.contains("unscanned"),
                "{frame}"
            );
            assert!(frame.lines().last().unwrap().contains("? help"), "{frame}");

            if w == 40 {
                assert!(frame.contains("? for scan tips"), "{frame}");
                t.chars("?");
                t.key(KeyCode::PageDown);
                let help = t.render();
                assert!(
                    help.contains("sweep --home") && help.contains("sweep explore PATH"),
                    "{help}"
                );
                assert!(help.lines().last().unwrap().contains("Esc close"));
                t.key(KeyCode::Esc);
            } else {
                assert!(frame.contains("sweep explore PATH"), "{frame}");
            }
        }

        assert_eq!(fs.opened(), opened);
        assert_eq!(t.app().generation, 1);

        // A failed lookup cannot establish that a default is present or absent.
        fs.fail_lstat("/home/u/.cargo", libc::EACCES);
        t.chars("r");
        assert!(t.settle());
        t.resize(40, 10);
        let frame = t.render();
        assert!(
            frame.contains(&title.replace("present", "shown")),
            "{frame}"
        );
        assert!(frame.contains("INCOMPLETE · 1 inaccessible"), "{frame}");
    }
}

#[test]
fn home_and_the_same_explicit_path_keep_their_launch_intent() {
    for platform in PLATFORMS {
        for (scope, progress, title) in [
            (
                Scope::Home(HOME.into()),
                "Scanning home directory",
                "Home directory",
            ),
            (
                Scope::Paths(vec![HOME.into()]),
                "Scanning ~",
                "Selected path",
            ),
        ] {
            let fs = Arc::new(MemFs::new());
            fs.file("/home/u/work", 1200, 1200);
            let mut gate = fs.gate_resolve(HOME);
            let mut t = start(&fs, platform, scope);
            gate.entered.recv_timeout(WAIT).unwrap();
            assert!(t.render().contains(progress));
            gate.release();
            assert!(t.settle());
            assert_eq!(t.app().view, View::Explorer);
            t.resize(40, 10);

            let check = |t: &mut Harness, size| {
                let frame = t.render();
                assert!(
                    frame.contains(title) && frame.contains("Complete for this scope"),
                    "{frame}"
                );
                assert!(
                    frame.contains(&format!("{size} ~")) && frame.contains("Volumes: unavailable"),
                    "{frame}"
                );
                assert_eq!(res(t).roots().len(), 1);
                assert_eq!(res(t).roots()[0].requested, Path::new(HOME));
            };

            t.chars("1");
            check(&mut t, "1.2 KB");
            fs.file("/home/u/new", 1200, 1200);
            t.chars("r");
            assert!(t.settle());
            check(&mut t, "2.4 KB");
        }
    }
}

#[test]
fn skipped_entries_and_failed_reads_have_different_effects_on_coverage() {
    for platform in PLATFORMS {
        let fs = Arc::new(MemFs::new());
        fs.file("/r/a/data", 3200, 3200)
            .file("/r/omit/ignored", 9000, 9000)
            .mount("/r/other", 2)
            .mkdir_all("/r/locked");
        let mut cfg = config(&["/r", "/r/a", "/r"]);
        cfg.platform = platform;
        cfg.request.exclude = Exclude::new(&["omit"]).unwrap();
        cfg.request.exclude_raw = vec!["omit".into()];
        let driver = DriverEnv { platform, ..env() };
        let mut t = Harness::new(Engine::new(fs.clone(), 2), cfg, driver, 100, 18);
        assert!(t.settle());
        let frame = t.render();

        for value in [
            "Selected paths (3)",
            "Complete for this scope · 2 skipped",
            "Allocated 3.2 KB",
            "excluding omit",
            "(included in /r)",
            "(same as /r)",
            "e Diagnostics",
        ] {
            assert!(frame.contains(value), "{value}\n{frame}");
        }

        t.resize(40, 10);
        assert_eq!(t.app().list_height(), 1);
        t.key(KeyCode::PageDown);
        assert!(t.render().contains("included in"));
        t.key(KeyCode::PageDown);
        assert!(t.render().contains("same as"));
        t.key(KeyCode::Home);
        assert!(t.render().contains("2 skipped"));
        fs.fail_open("/r/locked", libc::EACCES);
        t.chars("r");
        assert!(t.settle());
        let frame = t.render();
        assert!(
            frame.contains("Selected paths (3)") && frame.contains("INCOMPLETE"),
            "{frame}"
        );
        assert!(
            frame.contains("Allocated ≥ 3.2 KB") && frame.contains("1 unreadable"),
            "{frame}"
        );
        assert!(
            frame.lines().last().unwrap().contains("e Diagnostics"),
            "{frame}"
        );
        t.chars("e");
        assert!(t.settle());
        t.resize(100, 18);
        let issues = t.render();
        assert!(
            issues.contains("Permission denied") && issues.contains("2 skipped"),
            "{issues}"
        );
        t.key(KeyCode::Esc);
        assert!(t.render().contains("INCOMPLETE"));
    }
}

#[test]
fn a_directory_rescan_changes_scope_only_when_installed() {
    let fs = Arc::new(MemFs::new());
    fs.file("/home/u/work/data", 8000, 8000)
        .file("/home/u/other", 2000, 2000);
    let mut t = start(&fs, Platform::Linux, Scope::Home(HOME.into()));
    assert!(t.settle());
    let original = res(&t);

    let check_home = |t: &mut Harness, status: &str| {
        assert!(Arc::ptr_eq(&res(t), &original));
        assert_eq!(highlighted_path(t), HOME);
        let frame = t.render();

        for expected in [
            "Home directory",
            "10.0 KB",
            "Complete for this scope",
            status,
        ] {
            assert!(frame.contains(expected), "{expected}\n{frame}");
        }
    };

    let rescan_work = |t: &mut Harness| {
        let gate = fs.gate_resolve("/home/u/work");
        t.chars("2R1");
        gate.entered.recv_timeout(WAIT).unwrap();
        check_home(t, "rescan");
        gate
    };

    let mut cancelled = rescan_work(&mut t);
    ctrl(&mut t, 'c');
    assert!(t.settle());
    check_home(&mut t, "Rescan cancelled");
    cancelled.release();

    let mut failed = rescan_work(&mut t);
    t.send(Msg::Driver(DriverEvent::Failed {
        generation: t.app().generation,
        message: "test failure".into(),
        interrupted: false,
    }));
    check_home(&mut t, "Rescan failed");
    failed.release();

    let mut successful = rescan_work(&mut t);
    successful.release();
    assert!(t.settle());
    t.send(Msg::Driver(DriverEvent::Finished {
        generation: 1,
        result: original,
        labels: Default::default(),
        locations: Default::default(),
    }));
    let frame = t.render();
    assert!(
        frame.contains("Selected path") && frame.contains("8.0 KB") && frame.contains("~/work"),
        "{frame}"
    );
    assert!(
        !frame.contains("Home directory") && !frame.contains("10.0 KB"),
        "{frame}"
    );
}
