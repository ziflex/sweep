//! The real explorer event loop and query worker, with only removal and the
//! filesystem simulated. A blocked root resolution cannot complete early.

use super::*;
use crate::scanner::ScanOptions;
use crate::testkit::GateHandle;
use crate::tui::{Component, View, driver::DriverEvent, query, reconcile::Reason};

mod applications;
mod boundaries;
mod diagnostics;

fn node(t: &Harness, path: &str) -> NodeId {
    t.app()
        .result()
        .unwrap()
        .entry_points()
        .find(path.as_bytes())
        .unwrap()
}

fn mark(t: &mut Harness, path: &str) -> NodeId {
    let id = node(t, path);
    t.rt.app.goto(id);
    assert_eq!(t.app().highlighted(), Some(id));
    t.chars(" ");
    id
}

pub(super) fn blocked(t: &mut Harness, fs: &MemFs) -> GateHandle {
    blocked_at(t, fs, "/r")
}

fn blocked_at(t: &mut Harness, fs: &MemFs, path: &str) -> GateHandle {
    let gate = fs.gate_resolve(path);
    prompt(t);
    accept(t);
    assert!(t.pump_until(WAIT, |a| a.sweep.page == Page::Report && a.refreshing()));
    gate.entered.recv_timeout(WAIT).unwrap();
    gate
}

fn workload(dirs: usize) -> Case {
    let fs = Arc::new(MemFs::new());
    for i in 0..660 {
        fs.file(&format!("/r/build/{i:03}.o"), 1_000_000, 1_000_000);
    }
    for i in 0..25 {
        fs.file(&format!("/r/next/keep-{i:02}"), 7_000_000, 7_000_000);
    }
    for i in 0..dirs {
        for j in 0..100 {
            fs.file(&format!("/r/src/d{i:04}/{j:02}"), 1024, 1024);
        }
    }
    fixture_case(fs, Behavior::Remove, false)
}

fn overview_and_mark(t: &mut Harness) -> (Instant, Duration, Duration) {
    let report = t.render();
    let start = Instant::now();
    assert!(report.contains("661 confirmed removed") && report.contains("1 Overview"));
    t.chars("1");
    let overview = t.render();
    let first = start.elapsed();
    assert!(
        overview.contains("Selected path") && overview.contains("Estimated sizes"),
        "{overview}"
    );
    t.key(KeyCode::Enter);
    let explorer = t.render();
    assert!(
        explorer.contains("next/") && !explorer.contains("build/"),
        "{explorer}"
    );
    t.chars(" ");
    let mark = start.elapsed();
    assert_eq!(t.app().selection.totals.allocated, 175_000_000);
    assert!(t.render().contains("1 selected"));
    (start, first, mark)
}

#[test]
fn browse_search_mark_and_replay_before_one_refresh_finishes() {
    let Case {
        mut t, fs, calls, ..
    } = workload(40);
    let before = t.app().generation;
    let old = t.app().result().unwrap().clone();
    let opens = fs.opened();
    let mut gate = blocked(&mut t, &fs);
    let generation = t.app().generation;
    assert_eq!(generation, before + 1);
    assert!(t.app().selection.set.is_empty());
    assert!(t.app().sweep.binding.is_none() && t.app().sweep.preview.is_none());
    assert!(t.app().analysis().is_none());
    let (start, overview, first_mark) = overview_and_mark(&mut t);
    assert_eq!(t.app().result().unwrap().identity(), old.identity());
    for (width, height) in [(40, 10), (100, 18)] {
        t.resize(width, height);
        t.rt.app.clock = t.app().scan_started + Duration::from_secs(22);
        let screen = t.render();
        assert!(
            screen.contains("Refreshing · 22s") && screen.contains("Est"),
            "{screen}"
        );
        let footer = screen.lines().last().unwrap();
        for hint in ["Space", "V report", "stop", "q quit"] {
            assert!(footer.contains(hint), "{hint}\n{screen}");
        }
        capture(&format!("provisional-{width}x{height}"), &screen);
    }
    let selected = node(&t, "/r/next");
    assert!(t.app().is_selected(selected));
    t.chars("4-");
    assert!(t.app().selection.set.is_empty());
    t.chars("3t0");
    t.key(KeyCode::Enter);
    assert!(t.pump_until(WAIT, |a| a.files.list.pending.is_none()));
    let files = t.app().files.list.rows.as_ref().unwrap();
    assert_eq!(files.rows.len(), 4025);
    assert_eq!(files.value, 175_000_000 + 4000 * 1024);
    let build = node(&t, "/r/build");
    assert!(
        files
            .rows
            .iter()
            .all(|&id| old.node(id).parent() != Some(build))
    );
    t.chars("Fkeep-");
    t.key(KeyCode::Enter);
    t.chars("s");
    assert!(t.pump_until(WAIT, |a| a.search.list.pending.is_none()));
    t.key(KeyCode::End);
    t.resize(40, 10);
    let screen = t.render();
    let footer = screen.lines().last().unwrap();
    for hint in ["Space", "V report", "stop", "q quit"] {
        assert!(footer.contains(hint), "{hint}\n{screen}");
    }
    t.resize(100, 18);
    let cursor = t.app().search.list.cursor;
    assert!(cursor.offset > 0);
    let keep = node(&t, "/r/next/keep-24");
    assert_eq!(t.app().highlighted(), Some(keep));
    t.chars(" ");
    assert!(t.app().is_selected(keep));
    t.chars("i");
    assert!(t.render().contains("keep-24"));
    t.key(KeyCode::Esc);
    for key in [KeyCode::Enter, KeyCode::Esc] {
        t.chars("V");
        assert!(t.render().contains("661 confirmed removed"));
        t.key(KeyCode::End);
        t.key(key);
        assert_eq!(t.app().view, View::Search);
        assert_eq!(t.app().highlighted(), Some(keep));
        assert_eq!(t.app().search.list.cursor, cursor);
        assert!(t.app().is_selected(keep));
    }

    // This hook is consumed synchronously if the runtime submits any
    // preparation job, even if no native backend is ever constructed.
    let (entered, submitted) = bounded(1);
    let (_release, held) = bounded(1);
    t.rt.manual.prepare_gate = Some((entered, held));
    t.chars("rR7pWW");
    let frame = t.render();
    assert!(
        frame.contains("Selection kept. You can sweep when refresh finishes."),
        "{frame}"
    );
    assert!(!frame.contains("W Sweep"));
    assert_eq!(t.app().sweep.page, Page::Closed);
    assert_eq!(t.app().view, View::Search);
    assert_eq!(
        t.app().review.preparation,
        crate::tui::review::Preparation::NotPrepared
    );
    assert_eq!(t.app().selection.set, [keep].into());
    assert_eq!(t.app().generation, generation);
    assert_eq!(fs.opened(), opens);
    assert!(gate.entered.is_empty());
    assert!(t.rt.manual.prepare_gate.is_some() && submitted.is_empty());
    assert_eq!(calls.load(Ordering::SeqCst), 661);
    assert!(t.app().refreshing());

    let queued = Instant::now();
    gate.release();
    assert!(t.pump_until(WAIT, |a| !a.provisional()));
    let fresh = start.elapsed();
    assert!(t.settle());
    t.chars("W");
    assert!(t.rt.manual.prepare_gate.is_some() && t.app().sweep.binding.is_none());
    let ready = t.render();
    assert!(
        ready.contains("W Sweep") && !ready.contains("Refreshing"),
        "{ready}"
    );
    let w = Msg::Key(KeyEvent::new(KeyCode::Char('W'), KeyModifiers::NONE));
    assert!(!t.app().accept_sweep_input(queued, &w));
    assert!(t.app().accept_sweep_input(Instant::now(), &w));
    assert_eq!(t.app().view, View::Search);
    assert_eq!(t.app().search.input, "keep-");
    assert_eq!(t.app().search.list.cursor, cursor);
    let current = node(&t, "/r/next/keep-24");
    assert_eq!(t.app().highlighted(), Some(current));
    assert_eq!(t.app().selection.set, [current].into());
    assert!(t.rt.manual.prepare_gate.is_some() && submitted.is_empty());
    assert_eq!(t.app().sweep.page, Page::Closed);
    assert_eq!(calls.load(Ordering::SeqCst), 661);
    assert_eq!(fs.opened().iter().filter(|p| *p == b"/r").count(), 2);
    let now = t.app().result().unwrap();
    assert_ne!(old.identity(), now.identity());
    assert_eq!(old.totals().allocated, now.totals().allocated + 660_000_000);

    // Only the test performs this independent scan, after counting opens.
    let check = Engine::new(fs, 1)
        .scan(
            &ScanOptions::new(vec!["/r".into()]),
            &CancelToken::new(),
            None,
        )
        .unwrap();
    assert_eq!(now.totals(), check.totals());
    assert_eq!(now.len(), check.len());
    let points = check.entry_points();
    for &root in now.trees() {
        now.walk(root, |n| {
            let other = check.node(points.find(&locate::path_of(now, n.id())).unwrap());
            assert_eq!(
                (n.kind(), n.stats(), n.counted()),
                (other.kind(), other.stats(), other.counted())
            );
            true
        });
    }
    println!("gated report to overview={overview:?} mark={first_mark:?} fresh={fresh:?}");
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "release measurement of the synthetic explorer workload"]
fn measure_background_refresh() {
    for trial in 1..=7 {
        for gated in [true, false] {
            let Case { mut t, fs, .. } = workload(1000);
            assert_eq!(t.app().result().unwrap().len(), 101_689);
            let gate = if gated {
                Some(blocked(&mut t, &fs))
            } else {
                prompt(&mut t);
                accept(&mut t);
                assert!(t.pump_until(WAIT, |a| a.sweep.page == Page::Report));
                None
            };
            let (start, overview, mark) = overview_and_mark(&mut t);
            let mut held = Duration::ZERO;
            if let Some(mut gate) = gate {
                held = start.elapsed();
                gate.release();
            }
            assert!(t.pump_until(WAIT, |a| !a.provisional()));
            let fresh = start.elapsed();
            assert!(t.settle());
            assert_eq!(t.app().result().unwrap().len(), 101_028);
            assert_eq!(t.app().selection.totals.allocated, 175_000_000);
            println!(
                "UX6 trial={trial} gated={gated} overview_us={} mark_us={} held_us={} refresh_us={}",
                overview.as_micros(),
                mark.as_micros(),
                held.as_micros(),
                fresh.as_micros()
            );
        }
    }
}

#[test]
fn confirmed_subtrees_adjust_every_view_and_surviving_links_remain_markable() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/a/first", 3_000_000, 3_000_000)
        .file("/r/a/second", 7_000_000, 7_000_000)
        .file("/r/b/other", 8_000_000, 8_000_000)
        .file("/r/dump/nested/part", 12_000_000, 12_000_000)
        .link("/r/dump/nested/part", "/r/surviving-link");
    let mut cfg = config();
    cfg.request.scope = Scope::Paths(vec![
        "/r".into(),
        "/r/a".into(),
        "/r/a".into(),
        "/r/dump".into(),
    ]);
    let Case { mut t, .. } = configured_case(fs.clone(), Behavior::Remove, false, cfg);
    // Remove overlapping marks and the original owner of the link group.
    t.chars(" ");
    mark(&mut t, "/r/dump");
    mark(&mut t, "/r/dump/nested/part");
    mark(&mut t, "/r/a/first");
    t.chars("Ffirst");
    t.key(KeyCode::Enter);
    assert!(t.pump_until(WAIT, |a| a.search.list.pending.is_none()));
    assert_eq!(t.app().list_len(), 1);
    let mut gate = blocked(&mut t, &fs);
    assert!(t.render().contains("4 confirmed removed"));
    t.key(KeyCode::Esc);
    assert_eq!(t.app().view, View::Search);
    assert!(t.pump_until(WAIT, |a| a.search.list.pending.is_none()));
    assert_eq!(t.app().list_len(), 0);
    t.chars("1");
    let overview = t.render();
    assert!(
        !overview.contains("dump") && overview.contains("unique pending"),
        "{overview}"
    );
    let d = t.app().data.as_ref().unwrap();
    let estimated = *d.projection.totals(&d.result);
    assert_eq!(
        (estimated.logical, estimated.allocated),
        (27_000_000, 27_000_000)
    );
    assert_eq!((estimated.files, estimated.dirs), (3, 2));
    assert_eq!(d.rows.len(), 3);
    assert_eq!(d.result.totals().logical, 42_000_000);
    t.key(KeyCode::Enter);
    let listing = t.app().explorer.listing.as_ref().unwrap();
    assert_eq!(listing.total, 27_000_000);
    assert_eq!(
        listing.rows,
        ["/r/surviving-link", "/r/b", "/r/a"].map(|p| node(&t, p))
    );
    let frame = t.render();
    assert!(
        frame.contains("7.0 MB") && !frame.contains("dump"),
        "{frame}"
    );
    t.chars("f8MB");
    t.key(KeyCode::Enter);
    assert_eq!(t.app().list_len(), 2);
    assert_eq!(
        t.app().explorer.listing.as_ref().unwrap().hidden_value,
        7_000_000
    );
    t.chars("c");
    t.key(KeyCode::End);
    t.chars("i");
    let details = t.render();
    assert!(
        details.contains("7.0 MB") && details.contains("1 file"),
        "{details}"
    );
    t.key(KeyCode::Esc);
    t.chars(" ");
    mark(&mut t, "/r/a/second");
    mark(&mut t, "/r/surviving-link");
    t.chars("4");
    assert!(t.pump_until(WAIT, |a| a.selection.pending.is_none()));
    let sel = &t.app().selection;
    assert_eq!(
        (sel.totals.selected, sel.totals.nested, sel.totals.logical),
        (3, 1, 19_000_000)
    );
    assert_eq!(sel.local.unwrap().unique, 19_000_000);
    let frame = t.render();
    assert!(!frame.contains("also linked") && !frame.contains("first") && !frame.contains("dump"));
    t.chars("F");
    t.key_mod(KeyCode::Char('u'), KeyModifiers::CONTROL);
    t.chars(">8MB");
    t.key(KeyCode::Enter);
    assert!(t.pump_until(WAIT, |a| a.search.list.pending.is_none()));
    let hits = t.app().search.list.rows.as_ref().unwrap();
    assert_eq!(
        hits.rows,
        ["/r", "/r/surviving-link", "/r/b", "/r/b/other"].map(|p| node(&t, p))
    );
    fs.set_nlink("/r/surviving-link", 1);
    gate.release();
    assert!(t.settle());
    let fresh = t.app().result().unwrap();
    assert_eq!(
        (fresh.totals().logical, fresh.totals().unique),
        (27_000_000, 27_000_000)
    );
    assert_eq!(fresh.totals().entries(), estimated.entries());
    assert_eq!(t.app().selection.totals.logical, 19_000_000);
    assert!(t.app().is_selected(node(&t, "/r/surviving-link")));
    assert_eq!(
        t.app().selection.local.unwrap().shared_observed.identities,
        0
    );
}

#[test]
fn temporary_measure_for_shared_allocations_respects_later_input() {
    for change in [false, true] {
        let fs = Arc::new(MemFs::new());
        fs.file("/r/first", 11, 12).link("/r/first", "/r/second");
        let mut cfg = config();
        cfg.measure = Measure::Unique;
        let Case { mut t, .. } = configured_case(fs.clone(), Behavior::Remove, false, cfg);
        let mut gate = blocked(&mut t, &fs);
        assert!(t.render().contains("1 confirmed removed"));
        t.key(KeyCode::Esc);
        assert_eq!(t.app().measure, Measure::Allocated);
        assert!(t.render().contains("second"));
        if change {
            t.chars("m");
            assert_eq!(t.app().measure, Measure::Logical);
        }
        fs.set_nlink("/r/second", 1);
        gate.release();
        assert!(t.settle());
        let expected = if change {
            Measure::Logical
        } else {
            Measure::Unique
        };
        assert_eq!(t.app().measure, expected);
        assert_eq!(
            t.app().explorer.listing.as_ref().unwrap().key.measure,
            expected
        );
    }
}

#[test]
fn every_confirmed_prefix_matches_the_refresh_of_a_stable_tree() {
    // Stop before each operation in turn, including just before and just
    // after each directory. The final pass completes the whole batch.
    for removed in 0..=7 {
        let fs = Arc::new(MemFs::new());
        fs.file("/r/stay", 1, 2)
            .file("/r/work/a/one", 7, 8)
            .file("/r/work/a/two", 11, 12)
            .file("/r/work/three", 19, 20)
            .symlink("/r/work/b/link", "/r/stay");
        let Case { mut t, .. } = fixture_case(fs.clone(), Behavior::Fail(removed), false);
        let mut gate = blocked(&mut t, &fs);
        let report = t.render();
        assert!(
            report.contains(&format!("{removed} confirmed removed")),
            "{report}"
        );
        t.key(KeyCode::Enter);
        let data = t.app().data.as_ref().unwrap();
        let prior = data.result.clone();
        let projection = data.projection.clone();
        assert!(!projection.unknown(None));
        gate.release();
        assert!(t.settle());
        let fresh = t.app().result().unwrap();
        assert_eq!(fresh.len() + removed, prior.len());
        assert_eq!(projection.totals(&prior), fresh.totals());
        let points = fresh.entry_points();
        prior.walk(prior.trees()[0], |n| {
            let path = locate::path_of(&prior, n.id());
            let found = points.find(&path);
            assert_eq!(projection.hidden(n.id()), found.is_none());
            if let Some(id) = found {
                assert_eq!(
                    projection.stats(&n),
                    fresh.node(id).stats(),
                    "{removed} {path:?}"
                );
            }
            true
        });
    }
}

#[test]
fn latest_marks_reconcile_and_new_review_includes_changed_folder() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/build/delete", 100, 100)
        .file("/r/next/stable", 3, 3)
        .file("/r/gone", 5, 5)
        .file("/r/replaced", 4, 4)
        .file("/r/weak", 2, 2)
        .file("/r/denied/child", 1, 1);
    let Case { mut t, calls, .. } = fixture_case(fs.clone(), Behavior::Remove, false);
    let mut gate = blocked(&mut t, &fs);
    assert!(t.render().contains("2 confirmed removed"));
    t.key(KeyCode::Enter);
    for path in [
        "/r/gone",
        "/r/replaced",
        "/r/weak",
        "/r/denied/child",
        "/r/next",
    ] {
        mark(&mut t, path);
    }
    t.chars("4W");
    assert_eq!(t.app().selection.totals.selected, 5);
    assert_eq!(t.app().sweep.page, Page::Closed);
    fs.remove("/r/gone");
    fs.replace_file("/r/replaced", 42);
    fs.set_btime("/r/weak", 0)
        .fail_open("/r/denied", libc::EACCES);
    fs.file("/r/next/new", 11, 11)
        .file("/r/build/recreated", 6, 6);
    fs.modify("/r/next/stable", 13);
    gate.release();
    assert!(t.settle());
    assert_eq!(t.app().view, View::Selection);
    assert_eq!(t.app().selection.set, [node(&t, "/r/next")].into());
    assert_eq!(t.app().selection.totals.logical, 24);
    let dropped: Vec<_> = t
        .app()
        .selection
        .dropped
        .iter()
        .map(|d| (d.path.as_slice(), d.reason))
        .collect();
    assert_eq!(
        dropped,
        [
            (b"/r/denied/child".as_slice(), Reason::NotExamined),
            (b"/r/gone", Reason::Missing),
            (b"/r/replaced", Reason::Replaced),
            (b"/r/weak", Reason::Unverifiable),
        ]
    );
    assert!(t.app().message.as_deref().unwrap().contains("1 kept"));
    t.chars("D");
    assert!(t.render().contains("a different object"));
    t.key(KeyCode::Esc);
    t.chars("1");
    assert!(t.render().contains("INCOMPLETE"));
    t.key(KeyCode::Enter);
    assert!(t.render().contains("build/"));
    assert!(!t.app().is_selected(node(&t, "/r/build")));
    assert!(t.app().sweep.binding.is_none());
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    // Only an explicit new W opens a new, cancel-focused confirmation.
    prompt(&mut t);
    let preview = t.app().sweep.preview.as_ref().unwrap();
    assert_eq!((preview.total, preview.stats.logical), (3, 24));
    t.key(KeyCode::Enter);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(t.app().sweep.page, Page::Closed);
}

#[test]
fn partial_and_uncertain_calls_do_not_hide_unconfirmed_names() {
    for (behavior, status, removed) in [
        (Behavior::Fail(1), "failed", 1),
        (Behavior::Unknown, "uncertain", 0),
        (Behavior::Panic, "uncertain", 0),
        (Behavior::Reject, "unattempted", 0),
    ] {
        let Case { mut t, fs, .. } = case(behavior, false);
        let mut gate = blocked(&mut t, &fs);
        let frame = t.render();
        assert!(frame.contains(&format!("{removed} confirmed removed")));
        t.key(KeyCode::Esc);
        let root = node(&t, "/r/build");
        t.rt.app.open_dir(root);
        assert_eq!(t.app().list_len(), 2 - removed);
        let screen = t.render();
        assert!(screen.contains(&format!("[{status}]")), "{screen}");
        assert_eq!(screen.contains(".hidden"), removed == 0);
        assert!(screen.contains("output"));
        t.chars("Fbuild");
        t.key(KeyCode::Enter);
        assert!(t.pump_until(WAIT, |a| a.search.list.pending.is_none()));
        assert_eq!(t.app().is_selected(root), status != "uncertain");

        if status == "uncertain" {
            t.chars(" ");
        }

        assert!(t.app().is_selected(root));
        assert_eq!(t.app().selection.totals.unknown, status == "uncertain");
        if status == "uncertain" {
            assert!(t.render().contains("[unattempted]"));
            t.chars("4");
            assert!(t.render().contains("sizes unavailable"));
        }
        gate.release();
        assert!(t.settle());
        assert_eq!(t.app().sweep.page, Page::Closed);
        assert!(t.app().is_selected(node(&t, "/r/build")));
    }
}

#[test]
fn removed_explicit_root_disappears_and_recreated_path_returns_unmarked() {
    for recreate in [false, true] {
        let fs = Arc::new(MemFs::new());
        fs.file("/r/build", 200, 200).file("/other/stable", 10, 10);
        let mut cfg = config();
        cfg.request.scope = Scope::Paths(vec!["/r".into(), "/other".into(), "/r".into()]);
        let Case { mut t, .. } = configured_case(fs.clone(), Behavior::Remove, false, cfg);
        let mut gate = blocked(&mut t, &fs);
        assert!(t.render().contains("2 confirmed removed"));
        t.key(KeyCode::Esc);
        assert_eq!(t.app().view, View::Overview);
        assert_eq!(t.app().list_len(), 1);
        let frame = t.render();
        assert!(
            frame.contains("Selected paths (3)") && frame.contains("Estimated"),
            "{frame}"
        );
        let remaining = node(&t, "/other");
        assert_eq!(t.app().highlighted(), Some(remaining));
        let d = t.app().data.as_ref().unwrap();
        let totals = d.projection.totals(&d.result);
        assert_eq!((totals.logical, totals.files, totals.dirs), (10, 1, 0));
        t.key(KeyCode::Enter);
        t.chars(" ");
        if recreate {
            fs.file("/r/new", 32, 32);
        }
        gate.release();
        assert!(t.settle());
        assert_eq!(t.app().view, View::Explorer);
        assert_eq!(t.app().selection.set, [node(&t, "/other/stable")].into());
        t.chars("1");
        let overview = t.render();
        assert!(overview.contains("Selected paths (3)"), "{overview}");
        assert_eq!(overview.contains("missing"), !recreate, "{overview}");
        assert_eq!(t.app().highlighted(), Some(node(&t, "/other")));
        assert_eq!(
            t.app()
                .result()
                .unwrap()
                .entry_points()
                .find(b"/r/new")
                .is_some(),
            recreate
        );
    }
}

#[test]
fn volume_figures_require_a_fresh_lookup_after_manual_sweep() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/build/output", 4096, 8192).file("/r/keep", 1, 1);
    let mut cfg = config();
    cfg.home = "/r".into();
    cfg.request.scope = Scope::Home("/r".into());
    let Case { mut t, .. } = configured_case(fs.clone(), Behavior::Remove, false, cfg);

    let reading = |generation, available| {
        Msg::Driver(DriverEvent::Volumes {
            generation,
            volumes: vec![crate::platform::Volume {
                mount_point: "/Volumes/Test".into(),
                fs_type: "apfs".into(),
                local: true,
                total: 1000,
                available,
                important: Some(931),
                ..Default::default()
            }],
        })
    };
    let original = t.app().generation;
    t.send(reading(original, 762));
    t.chars("1");
    let reads = fs.stats.reads.load(Ordering::SeqCst);
    assert!(t.render().contains("Free now 762 B"));
    t.chars("?");
    assert!(t.render().contains("sweep explore PATH"));
    t.key(KeyCode::Esc);
    assert_eq!(fs.stats.reads.load(Ordering::SeqCst), reads);
    t.chars("2");
    let mut gate = blocked(&mut t, &fs);
    t.render();
    t.chars("1");

    let check = |t: &mut Harness, estimates: bool| {
        t.send(reading(original, 762));
        t.send(reading(t.app().generation, 765));
        assert!(t.app().data.as_ref().unwrap().volumes.is_none());
        let frame = t.render();
        assert!(
            frame.contains("Home directory") && !frame.contains("Complete for this scope"),
            "{frame}"
        );
        assert_eq!(frame.contains("Estimated"), estimates, "{frame}");
        assert_eq!(frame.contains("Allocated"), estimates, "{frame}");

        for key in ["", "?"] {
            t.chars(key);
            let frame = t.render();
            for value in [
                "762 B",
                "765 B",
                "931 B",
                "/Volumes/Test",
                "important writes",
            ] {
                assert!(!frame.contains(value), "{frame}");
            }
        }
        t.key(KeyCode::Esc);
    };

    check(&mut t, true);
    t.chars("x");
    assert!(t.pump_until(WAIT, |a| a.report_state() == ReportState::Retry));
    check(&mut t, false);
    let cancelled = t.app().generation;
    let mut retry = fs.gate_resolve("/r");
    gate.release();
    t.chars("r");
    retry.entered.recv_timeout(WAIT).unwrap();
    check(&mut t, false);
    retry.release();
    assert!(t.settle());
    t.send(reading(cancelled, 762));
    assert!(!t.render().contains("762 B"));
    t.send(reading(t.app().generation, 753));
    let frame = t.render();
    assert!(
        frame.contains("Home directory") && frame.contains("Complete for this scope"),
        "{frame}"
    );
    assert!(
        frame.contains("Free now 753 B") && frame.contains("931 B"),
        "{frame}"
    );
}

#[test]
fn late_queries_and_cancelled_generations_cannot_restore_removed_rows() {
    let Case {
        mut t, fs, calls, ..
    } = case(Behavior::Remove, false);
    let old = t.app().data.as_ref().unwrap().clone();
    let removed = node(&t, "/r/build/output");
    let finished = |generation| {
        Msg::Driver(DriverEvent::Finished {
            generation,
            result: old.result.clone(),
            labels: old.labels.clone(),
            locations: old.locations.clone(),
        })
    };
    let stale = |id| {
        Msg::Answer(query::Answer {
            generation: old.generation,
            id,
            output: query::Output::Search(query::Rows {
                rows: vec![removed],
                ..Default::default()
            }),
        })
    };
    t.chars("Foutput");
    t.key(KeyCode::Enter);
    let before = t.app().search.list.pending.unwrap();
    let mut gate = blocked(&mut t, &fs);
    let generation = t.app().generation;
    t.render();
    t.key(KeyCode::Esc);
    t.send(stale(before));
    t.send(finished(old.generation));
    t.send(Msg::Answer(query::Answer {
        generation: old.generation,
        id: before,
        output: query::Output::Classified(query::AnalysisHandle(
            old.analysis.ready().unwrap().clone(),
        )),
    }));
    t.send(Msg::Driver(DriverEvent::Volumes {
        generation: old.generation,
        volumes: vec![],
    }));
    assert!(t.pump_until(WAIT, |a| a.search.list.pending.is_none()));
    assert!(t.app().refreshing() && t.app().analysis().is_none());
    assert!(t.app().data.as_ref().unwrap().volumes.is_none());
    assert_eq!(t.app().list_len(), 0);
    t.chars("2 ");
    let mark = node(&t, "/r/keep");
    assert_eq!(t.app().selection.set, [mark].into());
    t.key_mod(KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert_eq!(t.app().phase, Phase::Cancelling);
    // Even a completed result racing cancellation cannot enable another W.
    let early = Instant::now();
    t.send(finished(generation));
    assert_eq!(t.app().report_state(), ReportState::Retry);
    t.chars("r");
    assert_eq!(t.app().generation, generation);
    t.resize(40, 10);
    let failure = t.render();
    assert!(
        failure.contains("Refresh incomplete") && !failure.contains("1 B"),
        "{failure}"
    );
    capture("incomplete-40x10", &failure);
    let retry = Msg::Key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
    assert!(!t.app().accept_sweep_input(early, &retry));
    assert!(t.app().accept_sweep_input(Instant::now(), &retry));
    let mut next = fs.gate_resolve("/r");
    gate.release();
    t.chars("r");
    assert_eq!(t.app().generation, generation + 1);
    next.entered.recv_timeout(WAIT).unwrap();
    assert!(Arc::ptr_eq(&t.app().request, &old.request));
    t.send(finished(generation));
    t.send(Msg::Driver(DriverEvent::Failed {
        generation,
        message: "late failure".into(),
        interrupted: false,
    }));
    assert!(t.app().refreshing() && t.app().is_selected(mark));
    let retrying = t.render();
    assert!(
        retrying.contains("Refreshing") && !retrying.contains("1 B") && !retrying.contains("Est."),
        "{retrying}"
    );
    t.chars("W");
    assert!(t.app().sweep.binding.is_none());
    next.release();
    assert!(t.settle());
    t.chars("5");
    let current = t.app().search.list.pending.unwrap();
    // The generation check protects even a matching query number.
    t.send(stale(current));
    assert_eq!(t.app().search.list.pending, Some(current));
    assert!(t.settle());
    assert_eq!(t.app().list_len(), 0);
    assert_eq!(t.app().selection.set, [node(&t, "/r/keep")].into());
    assert!(!t.app().provisional());
    assert_eq!(calls.load(Ordering::SeqCst), 3);
}

#[test]
fn failure_hides_old_figures_in_every_view_and_rejects_the_old_result() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/build/gone", 600_000_000, 600_000_000)
        .file("/r/keep", 123_000_000, 456_000_000);
    let Case { mut t, calls, .. } = fixture_case(fs.clone(), Behavior::Remove, false);
    let mut gate = blocked(&mut t, &fs);
    t.render();
    t.key(KeyCode::Esc);
    t.chars(" ");
    let keep = node(&t, "/r/keep");
    assert!(t.render().contains("456.0 MB"));
    let d = t.app().data.as_ref().unwrap();
    t.send(Msg::Driver(DriverEvent::Finished {
        generation: t.app().generation,
        result: d.result.clone(),
        labels: d.labels.clone(),
        locations: d.locations.clone(),
    }));
    assert_eq!(t.app().report_state(), ReportState::Retry);
    t.resize(120, 36);
    t.chars("Fkeep");
    t.key(KeyCode::Enter);
    for key in ["5", "1", "2", "3", "4", "6"] {
        t.chars(key);
        assert!(t.pump_until(WAIT, |a| a.files.list.pending.is_none()
            && a.search.list.pending.is_none()
            && a.selection.pending.is_none()));
        let check = |frame: String| {
            assert!(frame.contains("Refresh incomplete"), "{frame}");
            for stale in ["456.0 MB", "123.0 MB", "600.0 MB", "100.0%", "W Sweep"] {
                assert!(!frame.contains(stale), "{key} leaked {stale}\n{frame}");
            }
        };
        check(t.render());
        if t.app().highlighted().is_some() {
            t.chars("i");
            check(t.render());
            t.key(KeyCode::Esc);
        }
        t.chars("W");
        assert!(
            t.render()
                .contains("Selection kept. Press r to retry refresh.")
        );
        assert_eq!(t.app().selection.set, [keep].into());
    }
    t.chars("2");
    t.send(Msg::Lost(Component::Driver));
    t.chars("rRW");
    assert_eq!(t.app().report_state(), ReportState::ScannerStopped);
    let screen = t.render();
    assert!(
        screen.contains("Restart Sweep") && !screen.contains("retry"),
        "{screen}"
    );
    assert_eq!(t.app().selection.set, [keep].into());
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    gate.release();
}

#[test]
fn fresh_scan_during_report_replay_preserves_latest_explorer_position() {
    let Case { mut t, fs, .. } = workload(2);
    let mut gate = blocked(&mut t, &fs);
    t.render();
    t.key(KeyCode::Esc);
    t.key(KeyCode::Enter);
    t.chars("/keep-");
    t.key(KeyCode::Enter);
    t.chars("s");
    t.key(KeyCode::End);
    t.chars(" ");
    let cursor = t.app().explorer.cursor;
    assert!(cursor.offset > 0);
    let sort = t.app().sort;
    let keep = "/r/next/keep-24";
    assert!(t.app().is_selected(node(&t, keep)));
    t.chars("V");
    t.key(KeyCode::End);
    let replay = t.render();
    assert!(replay.contains("Enter/Esc back"));
    let top = t.app().sweep.report_top;
    // A new, nonmatching sibling changes ids without changing the filtered list.
    fs.file("/r/next/another", 11, 11);
    gate.release();
    assert!(t.settle());
    assert_eq!(t.app().sweep.page, Page::Report);
    assert_eq!(t.app().sweep.report_top, top);
    assert!(t.render().contains("Measurements refreshed"));
    t.key(KeyCode::Enter);
    assert_eq!(t.app().view, View::Explorer);
    assert_eq!(t.app().explorer.dir, Some(node(&t, "/r/next")));
    assert_eq!(t.app().highlighted(), Some(node(&t, keep)));
    assert_eq!(t.app().explorer.cursor, cursor);
    assert_eq!(t.app().query, "keep-");
    assert_eq!(t.app().sort, sort);
    assert_eq!(t.app().explorer.listing.as_ref().unwrap().hidden, 1);
    assert!(t.app().is_selected(node(&t, keep)));
}

#[test]
fn provisional_arena_cannot_authorize_preparation_even_with_matching_marks() {
    let Case {
        mut t, fs, calls, ..
    } = case(Behavior::Remove, false);
    let mut gate = blocked(&mut t, &fs);
    t.render();
    t.key(KeyCode::Esc);
    t.chars(" ");
    let (entered, submitted) = bounded(1);
    let (_release, held) = bounded(1);
    t.rt.manual.prepare_gate = Some((entered, held));
    // Exercise the runtime boundary independently of routing, scan phase
    // and revision checks. No prepared request or grant is constructed.
    let a = &mut t.rt.app;
    a.phase = Phase::Browsing;
    let binding = Arc::new(engine::Selection::capture(
        a.result().unwrap(),
        a.sweep.revision,
        &a.selection.set,
    ));
    a.sweep.binding = Some(binding.clone());
    assert!(a.sweep_matches());
    assert!(!a.sweep_eligible());
    a.sweep.action = Some(Action::Prepare(Box::new(Review {
        scan: a.result().unwrap().clone(),
        selection: binding,
        analysis: None,
        width: a.size.0,
        show_contents: false,
    })));
    t.rt.apply_sweep();
    assert_eq!(t.app().sweep.page, Page::Blocked);
    assert!(t.app().sweep.remaining.is_none());
    assert!(t.rt.manual.prepare_gate.is_some() && submitted.is_empty());
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    gate.release();
}

#[test]
fn quitting_while_browsing_never_waits_for_the_refresh_read() {
    for interrupt in [false, true] {
        let Case {
            mut t, fs, calls, ..
        } = case(Behavior::Remove, false);
        let mut gate = blocked(&mut t, &fs);
        t.render();
        t.key(KeyCode::Esc);
        t.chars(" W");
        let driver = t.rt.driver_exited().clone();
        let queries = t.rt.queries_exited().clone();
        if interrupt {
            t.key_mod(KeyCode::Char('c'), KeyModifiers::CONTROL);
            assert!(t.render().contains("Ctrl+C quit"));
            t.key_mod(KeyCode::Char('c'), KeyModifiers::CONTROL);
            assert_eq!(t.app().exit, Some(crate::tui::EXIT_INTERRUPTED));
        } else {
            t.chars("q");
            assert_eq!(t.app().exit, Some(0));
        }
        drop(t);
        for exit in [driver, queries] {
            assert_eq!(
                exit.recv_timeout(WAIT),
                Err(crossbeam_channel::RecvTimeoutError::Disconnected)
            );
        }
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        gate.release();
    }
}

#[test]
fn removed_nested_tree_also_hides_its_matching_excluded_row() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/skip/large", 123, 123).file("/r/small", 2, 2);
    let mut cfg = config();
    cfg.request.scope = Scope::Paths(vec!["/r".into(), "/r/skip".into()]);
    cfg.request.exclude = Exclude::new(&["/r/skip"]).unwrap();
    let Case { mut t, .. } = configured_case(fs.clone(), Behavior::Remove, false, cfg);
    let skipped = node(&t, "/r/skip");
    assert_eq!(t.app().selection.set, [skipped].into());
    let old = t.app().result().unwrap().clone();
    assert_eq!(old.totals().skipped, 1);
    let placeholder = crate::storage::locate::attachments(&old)
        .into_iter()
        .find(|a| a.tree == skipped)
        .unwrap()
        .representation
        .unwrap();
    assert_eq!(old.node(placeholder).state(), State::Excluded);
    let mut gate = blocked(&mut t, &fs);
    assert!(t.render().contains("2 confirmed removed"));
    t.chars("1");
    assert_eq!(t.app().list_len(), 1);
    let d = t.app().data.as_ref().unwrap();
    assert!(d.projection.hidden(placeholder));
    let estimated = *d.projection.totals(&old);
    assert_eq!((estimated.allocated, estimated.skipped), (2, 0));
    t.key(KeyCode::Enter);
    assert_eq!(t.app().list_len(), 1);
    assert_eq!(t.app().highlighted(), Some(node(&t, "/r/small")));
    t.chars("Fskip");
    t.key(KeyCode::Enter);
    assert!(t.pump_until(WAIT, |a| a.search.list.pending.is_none()));
    assert_eq!(t.app().list_len(), 0);
    gate.release();
    assert!(t.settle());
    assert_eq!(
        t.app().result().unwrap().totals().allocated,
        estimated.allocated
    );
}

#[test]
fn old_cargo_plan_cannot_return_and_largest_files_keeps_its_anchor() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/gone", 1_000, 1_000)
        .file("/r/pkg/Cargo.toml", 1, 1)
        .file("/r/pkg/target/CACHEDIR.TAG", 0, 0)
        .file("/r/pkg/target/item", 3, 3);
    for i in 0..25 {
        fs.file(&format!("/r/src/keep-{i:02}"), 2, 2);
    }
    let Case { mut t, .. } = fixture_case(fs.clone(), Behavior::Remove, false);
    t.chars("7");
    assert!(t.settle());
    t.chars("A");
    assert!(t.settle());
    let old_plan = t.app().review.plan.as_ref().unwrap().clone();
    let old_generation = t.app().generation;
    assert_eq!(t.app().review.selected(), 1);
    t.chars("2");
    let mut gate = blocked(&mut t, &fs);
    assert!(t.render().contains("1 confirmed removed"));
    t.key(KeyCode::Esc);
    t.chars("7p");
    assert_ne!(t.app().view, View::Review);
    assert_eq!(t.app().review.selected(), 0);
    t.send(Msg::Answer(query::Answer {
        generation: old_generation,
        id: 1,
        output: query::Output::Prepared(old_plan),
    }));
    assert!(t.app().review.plan.is_none() && t.app().review.accounting.is_none());
    t.chars("6");
    assert!(t.render().contains("Labels and groups need a fresh scan."));
    t.key(KeyCode::Tab);
    assert_eq!(t.app().view, View::Overview);
    t.chars("3t0");
    t.key(KeyCode::Enter);
    t.chars("/keep-");
    t.key(KeyCode::Enter);
    assert!(t.pump_until(WAIT, |a| a.files.list.pending.is_none()));
    t.key(KeyCode::End);
    t.chars(" ");
    let cursor = t.app().files.list.cursor;
    assert!(cursor.offset > 0);
    let path = "/r/src/keep-24";
    assert!(t.app().is_selected(node(&t, path)));
    t.resize(70, 12);
    t.chars("i");
    t.key(KeyCode::Down);
    assert_eq!(t.app().details_scroll, 1);
    fs.file("/r/src/keep-25", 30, 30);
    gate.release();
    assert!(t.pump_until(WAIT, |a| !a.provisional()));
    // The query is outstanding. Only the inspected entry is already known
    // in the fresh arena, so it can be displayed but has no list action.
    assert!(t.app().files.list.pending.is_some());
    assert!(t.app().highlighted().is_none());
    assert_eq!(t.app().mode, crate::tui::app::Mode::Details);
    assert_eq!(t.app().details_scroll, 1);
    assert_eq!(t.app().inspected(), Some(node(&t, path)));
    t.key(KeyCode::Home);
    assert!(t.render().contains("keep-24"));
    t.key(KeyCode::Down);
    assert!(t.settle());
    assert_eq!(t.app().mode, crate::tui::app::Mode::Details);
    assert_eq!(t.app().details_scroll, 1);
    t.key(KeyCode::Esc);
    assert_eq!(t.app().view, View::Files);
    assert_eq!(t.app().files.text, "keep-");
    assert_eq!(t.app().list_len(), 26);
    let keep = node(&t, path);
    assert_eq!(t.app().highlighted(), Some(keep));
    assert_eq!(t.app().selection.set, [keep].into());
    assert_eq!(t.app().files.list.cursor.index, cursor.index + 1);
    assert!(t.app().review.plan.is_none());
    assert!(
        t.app()
            .analysis()
            .unwrap()
            .belongs_to(t.app().result().unwrap())
    );
}

#[test]
fn search_details_never_transfer_to_a_replacement_or_the_next_match() {
    for replaced in [false, true] {
        let fs = Arc::new(MemFs::new());
        let path = "/r/data-a";
        fs.file("/r/gone", 1_000, 1_000)
            .file(path, 300, 300)
            .file("/r/data-b", 200, 200);
        let Case { mut t, .. } = fixture_case(fs.clone(), Behavior::Remove, false);
        let mut gate = blocked(&mut t, &fs);
        t.render();
        t.key(KeyCode::Esc);
        t.resize(120, 24);
        t.chars("Fdata- >100");
        t.key(KeyCode::Enter);
        assert!(t.pump_until(WAIT, |a| a.search.list.pending.is_none()));
        assert_eq!(t.app().highlighted(), Some(node(&t, path)));
        t.chars(" I");
        assert!(t.app().details_focus);
        if replaced {
            fs.reuse_inode(path, 300);
        } else {
            fs.modify(path, 50);
        }
        gate.release();
        assert!(t.pump_until(WAIT, |a| !a.provisional()));
        assert_eq!(t.app().details_focus, !replaced);
        assert!(t.settle());
        assert!(!t.app().details && !t.app().details_focus);
        assert_eq!(t.app().view, View::Search);
        assert_eq!(t.app().is_selected(node(&t, path)), !replaced);
        let current = if replaced { path } else { "/r/data-b" };
        assert_eq!(t.app().highlighted(), Some(node(&t, current)));
    }
}

#[test]
fn provisional_lists_preserve_unknown_sizes_and_reject_interrupted_results() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/removed", 100, 100)
        .file("/r/denied", 4, 4096)
        .file("/r/measured", 0, 0)
        .fail_lstat("/r/denied", libc::EACCES);
    let Case { mut t, .. } = fixture_case(fs.clone(), Behavior::Remove, false);
    let mut gate = blocked(&mut t, &fs);
    t.render();
    t.key(KeyCode::Esc);
    let entries = t.render();
    assert!(
        entries.contains("unknown") && entries.contains("0 B"),
        "{entries}"
    );
    t.chars("3t0");
    t.key(KeyCode::Enter);
    assert!(t.pump_until(WAIT, |a| a.files.list.pending.is_none()));
    let files = t.render();
    assert!(
        files.contains("INCOMPLETE") && files.contains("1 file · 0 B"),
        "{files}"
    );
    assert_eq!(t.app().highlighted(), Some(node(&t, "/r/measured")));
    t.chars(" Fdenied");
    t.key(KeyCode::Enter);
    assert!(t.pump_until(WAIT, |a| a.search.list.pending.is_none()));
    let search = t.render();
    assert!(
        search.contains("unknown") && !search.contains("0.0%"),
        "{search}"
    );

    // A matching generation with a different arena still needs a usable result.
    let d = t.app().data.as_ref().unwrap();
    let interrupted = ScanBuilder::new().finish(
        vec![],
        ScanInfo {
            interrupted: true,
            ..ScanInfo::default()
        },
    );
    t.send(Msg::Driver(DriverEvent::Finished {
        generation: t.app().generation,
        result: Arc::new(interrupted),
        labels: d.labels.clone(),
        locations: d.locations.clone(),
    }));
    t.chars("3W");
    let stopped = t.render();
    assert!(
        stopped.contains("Refresh incomplete") && !stopped.contains("1 file · 0 B"),
        "{stopped}"
    );
    assert!(!t.app().sweep_eligible() && t.app().sweep.binding.is_none());
    assert!(t.app().is_selected(node(&t, "/r/measured")));
    gate.release();
}

#[test]
fn disconnected_worker_starts_a_new_clock_without_guessing_removals() {
    let Case { mut t, fs, .. } = case(Behavior::Remove, false);
    let mut gate = fs.gate_resolve("/r");
    let generation = t.app().generation;
    // Synthesize the worker disconnect at the runtime boundary. There is
    // no delivery timestamp or operation list in this case.
    t.rt.app.sweep.page = Page::Running;
    let received = Instant::now();
    t.rt.sweep_reply(Err(crossbeam_channel::RecvError));
    assert!(t.app().scan_started >= received);
    gate.entered.recv_timeout(WAIT).unwrap();
    assert!(t.render().contains("Worker stopped without a report"));
    assert_eq!(t.app().generation, generation + 1);
    t.key(KeyCode::Esc);
    let frame = t.render();
    assert!(
        frame.contains("Sizes hidden") && frame.contains("build/") && frame.contains("keep"),
        "{frame}"
    );
    assert!(t.app().selection.set.is_empty());
    t.chars(" W");
    assert!(t.app().selection.totals.unknown && t.app().sweep.binding.is_none());
    gate.release();
    assert!(t.settle());
    assert_eq!(t.app().selection.totals.selected, 1);
    assert!(!t.app().selection.totals.unknown);
}

#[test]
fn unavailable_home_preserves_explicit_scope_on_mandatory_refresh() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/build/out", 4096, 4096)
        .file("/r/keep", 10, 10)
        .file("/r/ignore", 2, 2)
        .file("/outside/other", 1, 1);
    let mut cfg = config();
    cfg.home = crate::Home::new(None);
    cfg.request.exclude = Exclude::new(&["ignore"]).unwrap();
    let Case { mut t, .. } = configured_case(fs.clone(), Behavior::Remove, false, cfg);
    assert!(t.app().home.is_empty());
    assert_eq!(t.app().selection.set, [node(&t, "/r/build")].into());
    let old = t.app().generation;
    let mut gate = blocked(&mut t, &fs);
    gate.release();
    finished(&mut t);
    assert!(t.app().home.is_empty());
    assert_eq!(t.app().generation, old + 1);
    let result = t.app().result().unwrap();
    assert_eq!(result.roots().len(), 1);
    assert_eq!(result.roots()[0].requested, std::path::Path::new("/r"));
    assert_eq!(result.totals().skipped, 1);
    assert_eq!(result.totals().files, 1);
    assert_eq!(result.totals().allocated, 10);
}

#[test]
fn scope_switch_waits_for_a_successful_mandatory_refresh() {
    let Case {
        mut t, fs, calls, ..
    } = case(Behavior::Remove, false);
    fs.file("/home/test/fresh", 17, 17);
    let original = t.app().request.clone();
    let reads = fs.stats.reads.load(Ordering::SeqCst);
    t.chars("Oj");
    t.key(KeyCode::Enter);
    t.render();
    t.key(KeyCode::Esc);
    t.key(KeyCode::Esc);
    assert_eq!(fs.stats.reads.load(Ordering::SeqCst), reads);

    let mut gate = blocked(&mut t, &fs);
    t.render();
    t.chars("1");

    let blocked = |t: &mut Harness| {
        let generation = t.app().generation;
        t.chars("O");
        assert_eq!(t.app().mode, Mode::Normal);
        assert_eq!(t.app().generation, generation);
        assert!(Arc::ptr_eq(&t.app().request, &original));
        assert!(t.app().switching.is_none() && t.app().provisional());
        t.render();
    };

    blocked(&mut t);
    t.chars("x");
    assert!(t.pump_until(WAIT, |a| a.report_state() == ReportState::Retry));
    blocked(&mut t);
    gate.release();

    let mut retry = fs.gate_resolve("/r");
    t.chars("r");
    retry.entered.recv_timeout(WAIT).unwrap();
    blocked(&mut t);
    t.send(Msg::Driver(DriverEvent::Failed {
        generation: t.app().generation,
        message: "fixture failure".into(),
        interrupted: false,
    }));
    blocked(&mut t);
    retry.release();
    t.chars("r");
    assert!(t.settle());
    assert!(!t.app().provisional());
    t.render();
    let mut gate = fs.gate_resolve("/home/test");
    t.chars("Oj");
    t.key(KeyCode::Enter);
    assert!(t.render().contains("[Scan]"));
    t.key(KeyCode::Enter);
    gate.entered.recv_timeout(WAIT).unwrap();
    t.chars(" WVR");
    assert!(t.app().selection.set.is_empty());
    assert_eq!(t.app().sweep.page, Page::Closed);
    assert!(t.app().sweep.binding.is_none() && t.app().sweep.prepared.is_none());
    gate.release();
    assert!(t.settle());
    assert_eq!(t.app().request.scope, Scope::Home("/home/test".into()));
    assert_eq!(t.app().result().unwrap().totals().allocated, 17);
    assert!(t.app().selection.set.is_empty());
    assert!(t.app().sweep.binding.is_none() && t.app().sweep.prepared.is_none());
    t.render();
    t.chars("W");
    assert_eq!(t.app().sweep.page, Page::Closed);
    t.chars("Ffresh");
    t.key(KeyCode::Enter);
    assert!(t.settle());
    assert_eq!(t.app().highlighted(), Some(node(&t, "/home/test/fresh")));
    fs.modify("/home/test/fresh", 23);
    t.chars("r");
    assert!(t.settle());
    assert_eq!(t.app().result().unwrap().totals().allocated, 23);
    t.chars("q");
    assert_eq!(t.app().exit, Some(0));
    assert_eq!(calls.load(Ordering::SeqCst), 3);
}

#[test]
fn age_edits_use_no_provider_reads_and_survive_mandatory_refresh() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/build/output", 4096, 8192)
        .file("/r/keep", 100, 100)
        .set_mtime("/r/build", i64::MAX)
        .set_mtime("/r/keep", 1);
    let Case { mut t, calls, .. } = fixture_case(fs.clone(), Behavior::Remove, false);
    assert!(t.settle());
    let reads = fs.stats.reads.load(Ordering::SeqCst);
    let selected = t.app().selection.clone();
    assert_eq!(selected.set, [node(&t, "/r/build")].into());
    assert_eq!(selected.totals.allocated, 8192);
    t.chars("f");
    t.key(KeyCode::Up);
    t.key(KeyCode::Up);
    t.chars("7d");
    t.key(KeyCode::Enter);
    let age = t.app().filter.age;
    assert!(age.active());
    assert_eq!(
        t.app().explorer.listing.as_ref().unwrap().rows,
        [node(&t, "/r/keep")]
    );
    t.chars("5f7d");
    t.key(KeyCode::Enter);
    assert!(t.settle());
    t.resize(40, 10);
    assert!(t.render().contains("Age >7d"));
    t.chars("c2");
    assert!(t.settle());
    assert_eq!(t.app().selection.set, selected.set);
    assert_eq!(t.app().selection.local, selected.local);
    assert_eq!(t.app().selection.totals, selected.totals);
    let after = fs.stats.reads.load(Ordering::SeqCst);
    println!(
        "Provider reads {reads} -> {after}, hidden marks {}, selected bytes {}",
        selected.totals.selected, selected.totals.allocated
    );
    assert_eq!(after, reads);
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    // Keep the ordinary confirmation sequence and simulated adapter. While
    // refresh waits, a changed mtime is invisible to both views.
    t.resize(100, 18);
    t.chars("c");
    let mut gate = blocked(&mut t, &fs);
    assert!(t.render().contains("2 confirmed removed"));
    t.key(KeyCode::Esc);
    t.chars("f");
    t.key(KeyCode::Up);
    t.key(KeyCode::Up);
    t.chars("7d");
    t.key(KeyCode::Enter);
    t.chars("5f7d");
    t.key(KeyCode::Enter);
    assert!(t.pump_until(WAIT, |a| a.search.list.pending.is_none()));
    fs.set_mtime("/r/keep", i64::MAX);
    assert!(t.render().contains("/r/keep"), "{}", t.render());
    gate.release();
    assert!(t.settle());
    assert_eq!(t.app().filter.age, age);
    assert_eq!(t.app().search.age, age);
    assert!(!t.render().contains("/r/keep"));
    t.chars("2");
    assert!(t.app().explorer.listing.as_ref().unwrap().rows.is_empty());
    t.chars("c");
    assert_eq!(t.app().highlighted(), Some(node(&t, "/r/keep")));
}

#[test]
fn tree_times_are_read_free_and_wait_for_a_fresh_projection() {
    use crate::report::AgeSource;

    for behavior in [Behavior::Remove, Behavior::Unknown] {
        let fs = Arc::new(MemFs::new());
        fs.file("/r/build/output", 4096, 8192)
            .file("/r/keep", 100, 100)
            .set_mtime("/r", 1)
            .set_mtime("/r/build", 1)
            .set_mtime("/r/build/output", i64::MAX)
            .set_mtime("/r/keep", 1);
        let Case { mut t, calls, .. } = fixture_case(fs.clone(), behavior, false);
        assert!(t.settle());
        let reads = fs.stats.reads.load(Ordering::SeqCst);
        let selected = t.app().selection.clone();
        let old = t.app().data.as_ref().unwrap().clone();
        let root = node(&t, "/r");
        let output = node(&t, "/r/build/output");
        assert_eq!(selected.set, [node(&t, "/r/build")].into());
        t.chars("sss");
        assert!(t.settle());
        let times = t
            .app()
            .explorer
            .listing
            .as_ref()
            .unwrap()
            .key
            .tree
            .clone()
            .unwrap();
        assert_eq!(
            times
                .get(&old.result, root)
                .unwrap()
                .contributor
                .unwrap()
                .id(),
            output
        );
        t.chars("Si");
        t.key(KeyCode::End);
        assert!(t.render().contains("Time coverage"));
        t.key(KeyCode::Esc);
        t.chars("f");
        t.key(KeyCode::Up);
        t.key(KeyCode::Up);
        t.key(KeyCode::Right);
        t.chars("7d");
        t.key(KeyCode::Enter);
        let age = t.app().filter.age;
        assert_eq!(age.source(), AgeSource::Tree);
        assert_eq!(
            t.app().explorer.listing.as_ref().unwrap().rows,
            [node(&t, "/r/keep")]
        );
        t.chars("5f7d");
        t.key(KeyCode::Right);
        t.key(KeyCode::Enter);
        t.chars("sssS");
        assert!(t.settle());
        t.chars("i");
        t.key(KeyCode::End);
        assert!(t.render().contains("Tree modified"));
        t.key(KeyCode::Esc);
        t.chars("c2c");
        assert!(t.settle());
        let listing = t.app().explorer.listing.as_ref().unwrap();
        assert!(listing.rows.contains(&node(&t, "/r/build")));
        assert_eq!(t.app().selection.set, selected.set);
        assert_eq!(t.app().selection.local, selected.local);
        assert_eq!(t.app().selection.totals, selected.totals);
        assert_eq!(t.app().result().unwrap().totals(), old.result.totals());
        let after = fs.stats.reads.load(Ordering::SeqCst);
        println!(
            "Tree mode provider reads {reads} -> {after}, {} selected bytes",
            selected.totals.allocated
        );
        assert_eq!(after, reads);
        assert_eq!(calls.load(Ordering::SeqCst), 0);

        // Keep both views in tree order while the fake adapter returns
        // either confirmed removal or an uncertain result.
        let mut gate = blocked(&mut t, &fs);
        t.render();
        t.key(KeyCode::Esc);
        t.send(Msg::Answer(query::Answer {
            generation: old.generation,
            id: 1,
            output: query::Output::TreeTimes(times.clone()),
        }));
        assert!(t.app().provisional());
        assert!(t.app().tree_time(root).is_none());
        assert!(t.app().explorer.listing.is_none());
        assert!(t.render().contains("Tree modified pending refresh"));
        t.chars("O");
        assert_eq!(t.app().mode, Mode::Normal);
        assert!(t.app().switching.is_none() && t.app().refreshing());
        t.chars("5f7d");
        t.key(KeyCode::Right);
        t.key(KeyCode::Enter);
        assert!(t.app().search.list.rows.is_none());
        assert!(t.app().highlighted().is_none());
        assert!(t.render().contains("Tree modified pending refresh"));

        fs.set_mtime("/r/keep", i64::MAX);
        gate.release();
        assert!(t.settle());
        let fresh = t.app().result().unwrap().clone();
        assert!(!times.belongs_to(&fresh));
        assert_eq!(t.app().search.age, age);
        assert!(
            !t.app()
                .search
                .list
                .rows
                .as_ref()
                .unwrap()
                .rows
                .contains(&node(&t, "/r/keep"))
        );
        let winner = t
            .app()
            .tree_time(node(&t, "/r"))
            .unwrap()
            .contributor
            .unwrap();
        // The fake removes the file even when it loses the observation.
        assert!(fresh.entry_points().find(b"/r/build/output").is_none());
        assert_eq!(winner.id(), node(&t, "/r/keep"));
        t.chars("2");
        assert!(
            t.app()
                .explorer
                .listing
                .as_ref()
                .unwrap()
                .key
                .tree
                .as_ref()
                .unwrap()
                .belongs_to(&fresh)
        );
    }
}
