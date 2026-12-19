//! End-to-end paths through the ordinary explorer, including real progress
//! snapshots from a scan with a single read held at a gate.

use super::*;
use KeyCode::{Down, End, Enter, Esc, Home, PageDown, PageUp};
use sweep::tui::Theme;

#[path = "capture.rs"]
mod capture;
#[path = "diagnostic_fixture.rs"]
mod diagnostic_fixture;
use diagnostic_fixture::{ROOTS, mixed};

fn open(t: &mut Harness) {
    t.chars("e");
    assert!(t.settle());
    assert_eq!(t.app().mode, Mode::Diagnostics);
}

#[test]
fn live_count_and_every_record_reconcile_even_with_a_waiting_read() {
    let fs = mixed();
    let mut gate = fs.gate("/r/pending");
    let mut t = harness(&fs, ROOTS, 40, 10);
    gate.entered.recv_timeout(WAIT).unwrap();
    assert!(t.pump_until(WAIT, |a| {
        a.progress.as_ref().is_some_and(|p| {
            p.in_flight == 1
                && p.queued == 0
                && p.stalled.iter().any(|s| s.path == Path::new("/r/pending"))
        })
    }));
    let live = t.app().progress.as_ref().unwrap().errors;
    assert_eq!(live, 275);
    t.chars("e");
    assert_eq!(t.app().mode, Mode::Normal);
    for (w, h) in [(40, 10), (80, 24)] {
        t.resize(w, h);
        let theme = if w == 40 {
            Theme::Mono
        } else {
            Theme::Midnight
        };
        t.rt.app.theme = theme;
        capture::cells(&format!("coverage-{w}x{h}"), theme, t.render_buffer());
        let screen = t.render();
        assert!(
            screen.contains("Coverage") && screen.contains("275 unreadable entries"),
            "{screen}"
        );
        assert!(
            screen.contains("Waiting") && screen.contains("/r/pending"),
            "{screen}"
        );
        assert!(!screen.contains("Errors") && !screen.contains("privacy") && !screen.contains('%'));
        assert_eq!(screen.contains("Some totals may be incomplete"), w == 80);
        golden(&format!("coverage-{w}x{h}"), &screen);
    }
    t.rt.app.theme = Theme::Mono;
    gate.release();
    assert!(t.settle());
    let result = res(&t);
    let stats = result.totals();
    assert_eq!(
        (
            stats.unreadable,
            stats.errors,
            stats.warnings,
            stats.skipped
        ),
        (live, live, 3, 1)
    );
    assert_eq!(result.issue_count(), 278);
    assert_eq!(
        result.roots().iter().filter(|r| r.issue.is_some()).count(),
        2
    );
    let opens = fs.opened();
    let generation = t.app().generation;
    assert!(footer_keys(&mut t).contains("e Diagnostics"));
    t.resize(40, 10);
    assert!(footer_keys(&mut t).contains("e Diagnostics"));
    open(&mut t);
    golden("diagnostics-40x10", &t.render());
    t.resize(80, 24);
    let screen = t.render();
    golden("diagnostics-80x24", &screen);
    for expected in [
        "275 unreadable entries",
        "2 root issues",
        "3 warnings",
        "1 skipped",
        "280  All issues",
        "92  Permission denied",
        "92  Operation not permitted",
        "92  Other read failure",
        "2  Changed during scan",
        "1  Missing root",
        "1  Symlink not followed",
    ] {
        assert!(screen.contains(expected), "missing {expected}\n{screen}");
    }

    // Independent oracle over all stored evidence, including equal paths.
    let mut expected: Vec<_> = result
        .issues_in_order()
        .into_iter()
        .map(|(id, issue)| (locate::path_of(&result, id), issue))
        .collect();
    for root in result.roots() {
        if let Some(issue) = root.issue {
            expected.push((
                root.path
                    .as_ref()
                    .unwrap()
                    .as_os_str()
                    .as_encoded_bytes()
                    .to_vec(),
                issue,
            ));
        }
    }
    expected.sort_by(|a, b| (a.1.warning, &a.0).cmp(&(b.1.warning, &b.0)));
    assert_eq!(expected.len(), 280);
    t.key(Enter);
    for (i, (path, issue)) in expected.iter().enumerate() {
        t.chars("i");
        let detail = t.render();
        assert!(
            detail.contains(&format!("Issue {} / 280", i + 1)),
            "{detail}"
        );
        assert!(
            detail.contains(&format!("Path · {}", sweep::tui::text::display(path))),
            "{detail}"
        );
        assert!(
            detail.contains(&issue.message()) && detail.contains(issue.op.as_str()),
            "{detail}"
        );
        t.key(Esc);
        t.key(Down);
    }
    let last = t.render();
    assert!(
        last.contains("280 / 280")
            && last.contains("/z-link")
            && last.contains("coverage unchanged")
            && last.contains("Reason · lstat"),
        "{last}"
    );
    golden("diagnostic-issues-end-80x24", &last);
    t.key(Home);
    t.key(Enter);
    let root = t.render();
    assert!(
        root.contains("/locked") && root.contains("No scanned entry") && root.contains("sandbox"),
        "{root}"
    );
    golden("diagnostic-root-80x24", &root);
    t.key(Esc);
    t.key(PageDown);
    t.key(PageUp);
    t.key(End);
    t.key(Enter);
    assert_eq!(t.app().view, View::Overview);
    assert_eq!(highlighted_path(&t), "/z-link");
    t.key(Esc);
    assert_eq!(t.render(), last);
    t.key(Esc);
    t.key(Esc);
    assert_eq!(t.app().mode, Mode::Normal);
    assert_eq!(t.app().generation, generation);
    assert_eq!(fs.opened(), opens);
}

#[test]
fn coverage_is_neutral_at_zero_and_warns_without_blaming_a_pending_read() {
    let fs = fixture();
    let mut gate = fs.gate("/r");
    let mut t = harness(&fs, &["/r"], 40, 10);
    gate.entered.recv_timeout(WAIT).unwrap();
    for theme in [Theme::Midnight, Theme::Paper, Theme::Terminal, Theme::Mono] {
        t.rt.app.theme = theme;
        for (count, label) in [
            (0, "No read issues so far"),
            (1, "1 unreadable entry"),
            (275, "275 unreadable entries"),
            (1_234_567, "1,234,567 unreadable entries"),
            (u64::MAX, "18446744073709551615 unreadable"),
        ] {
            t.rt.app.progress = Some(scanner::Progress {
                phase: scanner::Phase::Traversing,
                errors: count,
                ..Default::default()
            });
            let buffer = t.render_buffer();
            let frame = sweep::tui::screen_text(buffer);
            let (y, line) = frame
                .lines()
                .enumerate()
                .find(|(_, l)| l.contains("Coverage"))
                .unwrap();
            let x = line.find(label).unwrap_or_else(|| panic!("{frame}"));
            let cell = &buffer[(x as u16, y as u16)];
            if theme == Theme::Mono {
                assert_eq!(
                    cell.modifier.contains(ratatui::style::Modifier::BOLD),
                    count != 0
                );
            } else if count > 0 {
                assert_eq!(Some(cell.fg), theme.warn().fg);
                assert_ne!(Some(cell.fg), theme.error().fg);
            } else {
                assert_ne!(Some(cell.fg), theme.warn().fg);
            }
        }
    }
    gate.release();
}

#[test]
fn narrow_by_root_and_cause_reveal_hidden_entry_and_retrace_every_step() {
    let fs = mixed();
    let mut t = ready(&fs, ROOTS, 80, 24);
    t.chars("2/keep");
    t.key(Enter);
    t.chars(" ");
    assert!(t.settle());
    let marks = t.app().selection.set.clone();
    assert_eq!(marks, [node(&t, "/r/keep")].into());
    let before = t.render();
    let generation = t.app().generation;
    open(&mut t);
    t.chars("f");
    let roots = t.render();
    assert_eq!(roots.matches("272  ").count(), 2, "{roots}");
    assert!(
        roots.contains("covered") && roots.contains("duplicate"),
        "{roots}"
    );
    golden("diagnostic-roots-80x24", &roots);
    let index = t
        .app()
        .data
        .as_ref()
        .unwrap()
        .rows
        .iter()
        .position(|r| r.root == 1)
        .unwrap();
    for _ in 0..=index {
        t.key(Down);
    }
    t.key(Enter);
    let narrowed = t.render();
    assert!(
        narrowed.contains("270 unreadable entries") && narrowed.contains("2 warnings"),
        "{narrowed}"
    );
    assert!(narrowed.contains("90  Permission denied") && narrowed.contains("/r/group"));
    assert!(!narrowed.contains("skipped"), "{narrowed}");
    t.key(Down);
    t.key(Enter);
    t.key(End);
    let list = t.render();
    assert!(
        list.contains("90 / 90")
            && list.contains("267.dat")
            && list.contains("size is unknown")
            && list.contains("lstat: permission denied"),
        "{list}"
    );
    t.chars("i");
    let detail = t.render();
    assert!(
        detail.contains("unknown") && detail.contains("lstat: permission denied"),
        "{detail}"
    );
    t.chars("?");
    assert!(t.render().contains("Help"));
    t.key(Esc);
    assert_eq!(t.render(), detail);
    t.key(Enter);
    assert_eq!(t.app().view, View::Explorer);
    assert_eq!(highlighted_path(&t), "/r/group/267.dat");
    assert!(t.render().contains("unknown"));
    t.chars("i");
    assert_eq!(t.app().mode, Mode::Details);
    t.key(Esc);
    t.key(Esc);
    assert_eq!(t.render(), detail);
    t.key(Esc);
    assert_eq!(t.render(), list);
    t.key(Esc);
    t.key(Esc);
    assert_eq!(t.app().selection.set, marks);
    assert_eq!(t.app().query, "keep");
    assert_eq!(t.render(), before);
    assert_eq!(t.app().generation, generation);
}

#[test]
fn visit_returns_to_the_requested_root_after_measure_reorders_overview() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/a", 10, 1000)
        .file("/s/b", 2000, 20)
        .file("/s/bad", 1, 1)
        .fail_lstat("/s/bad", libc::EACCES);
    let mut t = ready(&fs, &["/r", "/s"], 120, 24);
    let root = node(&t, "/r");
    assert_eq!(t.app().highlighted(), Some(root));
    t.key(Enter);
    t.chars("1i");
    open(&mut t);
    t.key(Enter);
    t.key(Enter);
    assert_eq!(highlighted_path(&t), "/s/bad");
    t.chars("m");
    for _ in 0..3 {
        t.key(Esc);
    }
    assert_eq!(t.app().measure, Measure::Logical);
    assert_eq!(t.app().view, View::Overview);
    assert_eq!(t.app().highlighted(), Some(root));
    assert_eq!(t.app().overview.index, 1);
    assert_eq!(t.app().explorer.root_row, Some(1));
    assert!(t.app().details && t.render().contains("Path           /r "));
    t.chars(" ");
    assert!(t.settle());
    assert_eq!(t.app().selection.set, [root].into());
}

#[test]
fn visit_restores_the_same_file_before_and_after_a_ranking_answer() {
    for (input, view) in [("3t0", View::Files), ("F.dat", View::Search)] {
        for pending in [false, true] {
            let fs = Arc::new(MemFs::new());
            fs.file("/r/a.dat", 10, 1000)
                .file("/r/b.dat", 2000, 400)
                .file("/r/bad", 1, 1)
                .fail_lstat("/r/bad", libc::EACCES);
            let mut t = ready(&fs, &["/r"], 120, 20);
            t.chars(input);
            t.key(Enter);
            assert!(t.settle());
            assert_eq!(highlighted_path(&t), "/r/a.dat");
            t.chars("i");
            open(&mut t);
            t.key(Enter);
            t.key(Enter);
            t.chars("m");
            // Harness delivers answers only when pumped.
            if !pending {
                assert!(t.settle());
            }
            for _ in 0..3 {
                t.key(Esc);
            }
            assert!(t.settle());
            assert_eq!(t.app().view, view);
            assert_eq!(highlighted_path(&t), "/r/a.dat");
            assert!(t.app().details);
            t.chars(" ");
            assert!(t.settle());
            assert_eq!(t.app().selection.set, [node(&t, "/r/a.dat")].into());
        }
    }
}

#[test]
fn visit_dismisses_details_if_the_restored_filter_hides_the_entry() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/a", 10, 1000)
        .file("/r/b", 2000, 400)
        .file("/r/bad", 1, 1)
        .fail_lstat("/r/bad", libc::EACCES);
    let mut cfg = config(&["/r"]);
    cfg.min_size = 100;
    let mut t = Harness::new(Engine::new(fs, 2), cfg, env(), 120, 20);
    assert!(t.settle());
    assert_eq!(highlighted_path(&t), "/r/a");
    t.chars("i");
    assert!(t.app().details);
    open(&mut t);
    t.key(Enter);
    t.key(Enter);
    assert_eq!(highlighted_path(&t), "/r/bad");
    t.chars("m");
    for _ in 0..3 {
        t.key(Esc);
    }
    assert_eq!(t.app().view, View::Explorer);
    assert_eq!(t.app().filter.min_size, 100);
    assert_eq!(highlighted_path(&t), "/r/b");
    assert!(!t.app().details, "{}", t.render());
    assert!(t.app().selection.set.is_empty());
}

#[test]
fn interrupted_summary_keeps_all_counts_at_minimum_size() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/slow/deep/file", 1, 1)
        .mount("/r/boundary", 88)
        .file("/r/gone", 1, 1)
        .vanish_on_lstat("/r/gone");
    let mut gate = fs.gate("/r/slow");
    let mut t = harness(&fs, &["/r", "/r/slow/deep"], 40, 10);
    gate.entered.recv_timeout(WAIT).unwrap();
    ctrl(&mut t, 'c');
    assert!(t.settle());
    gate.release();
    open(&mut t);
    let screen = t.render();
    for count in [
        "1 warning",
        "1 skipped",
        "1 unvisited root",
        "1  All issues",
    ] {
        assert!(screen.contains(count), "{screen}");
    }
    assert_eq!(screen.matches("1 unvisited").count(), 2);
    golden("diagnostics-interrupted-40x10", &screen);
    t.key(End);
    assert!(t.render().contains("Changed during scan"));
    t.key(Enter);
    assert!(t.render().contains("Warning"));
}

#[test]
fn warnings_keep_coverage_and_reveal_only_the_recorded_parent() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/folder/vanished", 100, 100)
        .vanish_on_lstat("/r/folder/vanished")
        .file("/r/folder/visible", 0, 0);
    let mut t = ready(&fs, &["/r"], 80, 24);
    assert!(res(&t).complete());
    t.chars("1");
    assert!(footer_keys(&mut t).contains("e Diagnostics"));
    open(&mut t);
    let screen = t.render();
    assert!(screen.contains("Complete · warnings only") && screen.contains("1 warning"));
    assert!(screen.contains("0 unreadable entries") && screen.contains("leave coverage intact"));
    t.key(Enter);
    t.chars("i");
    let details = t.render();
    assert!(
        details.contains("containing folder") && details.contains("Path · /r/folder"),
        "{details}"
    );
    assert!(!details.contains("vanished"));
    t.key(Enter);
    assert_eq!(highlighted_path(&t), "/r/folder");
    assert!(t.render().contains("child name unknown"));
    t.key(Esc);
    assert_eq!(t.render(), details);
}

#[test]
fn absent_defaults_clean_scans_and_unvisited_work_are_distinct() {
    let mut cfg = config(&[]);
    cfg.request.scope = Scope::Defaults;
    let mut t = Harness::new(Engine::new(MemFs::new(), 1), cfg, env(), 80, 24);
    assert!(t.settle());
    let data = t.app().data.as_ref().unwrap();
    assert!(data.complete() && !data.not_present.is_empty());
    assert!(data.rows.is_empty());
    assert!(!footer_keys(&mut t).contains("e Diagnostics"));
    open(&mut t);
    let screen = t.render();
    assert!(
        screen.contains("optional roots absent") && screen.contains("No read issues"),
        "{screen}"
    );
    assert!(!screen.contains("Missing root") && !screen.contains("Enter list"));
    assert!(!screen.contains("f root") && !screen.contains("↑↓"));
    t.chars("f");
    t.key(Enter);
    assert_eq!(t.render(), screen);

    let mut clean = ready(&fixture(), &["/r"], 40, 10);
    open(&mut clean);
    let screen = clean.render();
    assert!(
        screen.contains("Complete for the scanned scope") && screen.contains("No read issues"),
        "{screen}"
    );
    assert!(screen.contains("1 requested location in scope") && !screen.contains("↑↓"));

    let fs = fixture();
    let mut gate = fs.gate("/r/cache");
    let mut partial = harness(&fs, &["/r"], 40, 10);
    gate.entered.recv_timeout(WAIT).unwrap();
    assert!(partial.pump_until(WAIT, |a| {
        a.progress
            .as_ref()
            .is_some_and(|p| p.in_flight == 1 && p.queued == 0)
    }));
    ctrl(&mut partial, 'c');
    assert!(partial.settle());
    gate.release();
    open(&mut partial);
    let screen = partial.render();
    assert!(
        screen.contains("Interrupted") && screen.contains("1 unvisited"),
        "{screen}"
    );
    assert!(screen.contains("0 unreadable entries") && screen.contains("0 root issues"));
    assert!(screen.contains("No read issues") && !screen.contains("Complete"));
}

#[test]
fn long_hostile_paths_and_reportable_root_failures_remain_inspectable() {
    let fs = Arc::new(MemFs::new());
    let path = format!("/r/\u{1b}[2J\u{202e}{}終/end.dat", "界".repeat(180));
    fs.file(&path, 0, 0).fail_lstat(&path, libc::EPERM);
    let mut t = ready(&fs, &["/r"], 40, 10);
    open(&mut t);
    t.key(Enter);
    let list = t.render();
    assert!(
        list.contains("Operation not permitted") && list.contains("終/end.dat"),
        "{list}"
    );
    assert!(!list.contains(['\u{1b}', '\u{202e}']));
    t.chars("i");
    let mut path_text = String::new();
    for _ in 0..20 {
        let screen = t.render();
        assert!(!screen.contains(['\u{1b}', '\u{202e}']));
        for line in screen.lines().skip(2).take(6) {
            if let Some(first) = line.strip_prefix(" Path · ") {
                path_text.push_str(first);
            } else if !path_text.is_empty() {
                path_text.push_str(line.trim_start());
            }
        }
        if path_text.contains("end.dat") {
            break;
        }
        t.key(PageDown);
    }
    assert!(path_text.starts_with("\"/r/\\x1b[2J\\u202e"), "{path_text}");
    t.key(End);
    assert!(t.render().contains("終/end.dat"));
    t.resize(120, 40);
    let whole = t.render();
    assert_eq!(whole.matches('界').count(), 180, "{whole}");
    t.key(Enter);
    assert_eq!(t.app().highlighted(), Some(node(&t, &path)));

    let fs = Arc::new(MemFs::new());
    fs.mkdir_all("/denied").fail_open("/denied", libc::EACCES);
    let mut root = ready(&fs, &["/denied"], 80, 24);
    open(&mut root);
    let screen = root.render();
    assert!(screen.contains("1 unreadable entry") && screen.contains("0 root issues"));
    root.key(Enter);
    root.key(Enter);
    assert_eq!(root.app().view, View::Explorer);
    assert_eq!(root.app().explorer.dir, Some(node(&root, "/denied")));
    assert!(root.render().contains("contents unknown"));
}

#[test]
fn modal_focus_numbered_views_and_ordinary_file_measurements_are_preserved() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/empty", 0, 0)
        .file("/r/fail", 4, 4)
        .fail_lstat("/r/fail", libc::EIO);
    let mut t = ready(&fs, &["/r"], 80, 24);
    let normal = t.render();
    assert!(normal.contains("0 B") && normal.contains("unknown"));
    t.chars("/e");
    assert!(matches!(t.app().mode, Mode::Input { .. }));
    assert_eq!(t.app().query, "e");
    t.key(Esc);
    t.chars("ie");
    assert_eq!(t.app().mode, Mode::Details);
    t.key(Esc);
    t.chars("f");
    for _ in 0..3 {
        t.key(Down);
    }
    t.chars(" ");
    t.key(Esc);
    assert_eq!(t.app().list_len(), 1);
    assert_eq!(highlighted_path(&t), "/r/fail");
    for key in '1'..='6' {
        t.key(KeyCode::Char(key));
        assert!(t.settle());
        let view = t.app().view;
        let before = t.render();
        open(&mut t);
        t.chars(" WVpr");
        t.send(Msg::Paste("7Wx".into()));
        assert_eq!(t.app().mode, Mode::Diagnostics);
        assert_eq!(t.app().view, view);
        assert!(t.app().selection.set.is_empty());
        t.key(Enter);
        t.key(Enter);
        assert_eq!(highlighted_path(&t), "/r/fail");
        for _ in 0..3 {
            t.key(Esc);
        }
        assert_eq!(t.app().view, view);
        assert!(t.app().filter.incomplete_only);
        assert_eq!(t.render(), before);
    }
    open(&mut t);
    t.chars("2");
    assert_eq!(t.app().view, View::Explorer);
    assert_eq!(t.app().mode, Mode::Normal);
    assert!(t.app().filter.incomplete_only);
    t.resize(120, 24);
    t.chars("Ie");
    assert!(t.app().details_focus && t.app().mode == Mode::Normal);
    t.key(Esc);
    let panel = t.render();
    open(&mut t);
    t.key(Enter);
    t.key(Enter);
    assert!(!t.app().details);
    for _ in 0..3 {
        t.key(Esc);
    }
    assert!(t.app().details && !t.app().details_focus);
    assert_eq!(t.render(), panel);
    t.chars("i");
    t.chars("Fe");
    assert!(matches!(t.app().mode, Mode::Input { .. }));
    assert_eq!(t.app().search.input, "e");
    t.key(Enter);
    t.chars("7e");
    assert_eq!(t.app().view, View::Review);
    assert_eq!(t.app().mode, Mode::Normal);
}

#[test]
fn cancelled_rescan_retains_the_issue_but_success_dismisses_it() {
    let fs = Arc::new(MemFs::new());
    fs.mkdir_all("/r/problem")
        .fail_open("/r/problem", libc::EPERM);
    let mut t = ready(&fs, &["/r"], 80, 24);
    let old = res(&t);
    open(&mut t);
    t.key(Esc);
    let mut gate = fs.gate_resolve("/r");
    t.chars("re");
    gate.entered.recv_timeout(WAIT).unwrap();
    assert!(t.app().data.as_ref().unwrap().generation < t.app().generation);
    t.key(Enter);
    assert!(t.render().contains("/r/problem"));
    ctrl(&mut t, 'c');
    gate.release();
    assert!(t.pump_until(WAIT, |a| a.phase == Phase::Browsing));
    assert_eq!(t.app().mode, Mode::Diagnostics);
    assert!(Arc::ptr_eq(&res(&t), &old));
    assert!(t.settle());
    assert!(t.render().contains("/r/problem"));
    t.key(Esc);
    t.key(Esc);
    fs.replace_file("/r/problem", 123);
    let mut gate = fs.gate_resolve("/r");
    t.chars("re");
    gate.entered.recv_timeout(WAIT).unwrap();
    t.key(Enter);
    t.chars("i");
    assert!(t.render().contains("Path · /r/problem"));
    gate.release();
    assert!(t.settle());
    assert_ne!(res(&t).identity(), old.identity());
    assert_eq!(t.app().mode, Mode::Normal);
    assert!(res(&t).complete());
    open(&mut t);
    assert!(t.render().contains("No read issues"));
}

#[test]
fn changed_directory_is_a_failure_and_skips_stay_out_of_the_issue_list() {
    let mut previous = None;
    for workers in [1, 2] {
        let fs = Arc::new(MemFs::new());
        fs.mkdir_all("/r/a-change")
            .file("/r/cache/data", 100, 100)
            .fail_lstat("/r/cache/data", libc::EACCES)
            .mount("/r/boundary", 7)
            .file("/r/io/file", 10, 10)
            .fail_lstat("/r/io/file", libc::EIO)
            .file("/r/other/gone", 1, 1)
            .vanish_on_lstat("/r/other/gone");
        let mut gate = fs.gate("/r/a-change");
        let mut cfg = config(&["/r"]);
        cfg.request.exclude = Exclude::new(&["cache"]).unwrap();
        let mut t = Harness::new(Engine::new(fs.clone(), workers), cfg, env(), 80, 24);
        gate.entered.recv_timeout(WAIT).unwrap();
        fs.replace_dir("/r/a-change");
        gate.release();
        assert!(t.settle());
        open(&mut t);
        let summary = t.render();
        for text in [
            "2 unreadable entries",
            "1 warning",
            "2 skipped",
            "2  Changed during scan",
        ] {
            assert!(summary.contains(text), "{summary}");
        }
        t.key(Enter);
        let first = t.render();
        assert!(
            first.contains("1 / 3") && first.contains("verify: directory changed"),
            "{first}"
        );
        assert!(!first.contains("cache") && !first.contains("boundary"));
        t.key(Down);
        let io = t.render();
        assert!(
            io.contains("/r/io/file") && io.contains("input/output error"),
            "{io}"
        );
        t.key(Down);
        let last = t.render();
        assert!(
            last.contains("3 / 3") && last.contains("coverage unchanged"),
            "{last}"
        );
        let screens = [summary, first, io, last];
        if let Some(old) = previous.replace(screens.clone()) {
            assert_eq!(screens, old);
        }
    }
}

#[test]
fn root_only_failures_have_no_jump_and_unresolved_work_is_separate() {
    let fs = Arc::new(MemFs::new());
    fs.mkdir_all("/denied").fail_lstat("/denied", libc::EACCES);
    let mut t = ready(&fs, &["/denied", "/absent"], 40, 10);
    assert!(footer_keys(&mut t).contains("e Diagnostics"));
    open(&mut t);
    let summary = t.render();
    assert!(
        summary.contains("0 unreadable entries") && summary.contains("2 root issues"),
        "{summary}"
    );
    t.key(Enter);
    for path in ["/absent", "/denied"] {
        let list = t.render();
        assert!(!list.contains("Enter reveal"));
        t.key(Enter);
        let detail = t.render();
        assert!(detail.contains("No scanned entry"), "{detail}");
        t.key(End);
        assert!(t.render().contains(&format!("Path · {path}")));
        t.key(Enter);
        assert_eq!(t.app().mode, Mode::Diagnostics);
        assert_eq!(t.app().highlighted(), None);
        t.key(Esc);
        t.key(Down);
    }

    let fs = fixture();
    let mut gate = fs.gate_resolve("/r");
    let mut t = harness(&fs, &["/r"], 40, 10);
    gate.entered.recv_timeout(WAIT).unwrap();
    ctrl(&mut t, 'c');
    assert!(t.settle());
    gate.release();
    open(&mut t);
    let summary = t.render();
    assert!(
        summary.contains("Interrupted") && summary.contains("1 unvisited root"),
        "{summary}"
    );
    assert!(summary.contains("0 root issues") && summary.contains("No read issues"));
}
