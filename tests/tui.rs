//! The interactive explorer driven without a terminal: the real runtime
//! (state machine, scan driver, engine, query worker) on an in-memory
//! filesystem, rendered to ratatui's `TestBackend`.
//!
//! Concurrency is synchronised with `MemFs` gates, never with sleeps.
//! Golden screens live in `tests/golden/tui-*.txt`; `UPDATE_GOLDEN=1`
//! rewrites them (review the diff).

use ratatui::crossterm::event::{KeyCode, KeyModifiers};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use sweep::platform::{FsError, SysOp, Volume};
use sweep::scanner::{self, Engine, Exclude};
use sweep::storage::{NodeId, ScanResult};
use sweep::testkit::{MEMFS_TIME_NS, MemFs};
use sweep::tui::app::{Mode, Phase};
use sweep::tui::driver::DriverEvent;
use sweep::tui::state::Measure;
use sweep::tui::{Config, DriverEnv, Harness, Msg, ScanRequest, Scope, View, locate};

const WAIT: Duration = Duration::from_secs(10);

fn request(roots: &[&str]) -> ScanRequest {
    ScanRequest {
        scope: Scope::Paths(roots.iter().map(PathBuf::from).collect()),
        exclude: Exclude::default(),
        exclude_raw: Vec::new(),
        cross_devices: false,
        probe: false,
    }
}

fn config(roots: &[&str]) -> Config {
    let three_days = 3 * 86_400;
    let now = UNIX_EPOCH
        + Duration::from_secs(u64::try_from(MEMFS_TIME_NS / 1_000_000_000).unwrap() + three_days);
    Config {
        request: request(roots),
        measure: Measure::Allocated,
        min_size: 0,
        home: PathBuf::from("/home/u"),
        now,
        color: false,
    }
}

fn env() -> DriverEnv {
    DriverEnv {
        home: PathBuf::from("/home/u"),
        getenv: Arc::new(|_: &str| None),
        read_file: Arc::new(|_: &Path| None),
        probe: Arc::new(|_: &str, _: &[&str]| -> Option<String> { panic!("probes must not run") }),
        volume_of: Arc::new(|p: &Path| -> Result<Volume, FsError> {
            if p.starts_with("/r") || p.starts_with("/s") {
                Ok(Volume {
                    mount_point: "/".into(),
                    device: "/dev/disk3s1".into(),
                    fs_type: "apfs".into(),
                    total: 500_000_000_000,
                    used: 300_000_000_000,
                    available: 200_000_000_000,
                    read_only: false,
                    local: true,
                })
            } else {
                Err(FsError::os(SysOp::Lstat, libc::ENOENT))
            }
        }),
    }
}

/// /r with directories of different sizes, a dotfile, an empty directory,
/// a wide-character name and a hard link spanning two directories.
fn fixture() -> Arc<MemFs> {
    let fs = Arc::new(MemFs::new());
    fs.mkdir_all("/r/apps")
        .mkdir_all("/r/cache/nested")
        .mkdir_all("/r/empty")
        .file("/r/apps/big.bin", 300_000_000, 300_003_328)
        .file("/r/apps/small.txt", 10_000, 12_288)
        .file("/r/cache/data", 120_000_000, 120_000_256)
        .file("/r/cache/nested/deep.log", 5_000, 8_192)
        .file("/r/.hidden", 1_000, 4_096)
        .file("/r/名前.txt", 2_000, 4_096)
        .link("/r/apps/big.bin", "/r/cache/hl");
    fs
}

fn harness(fs: &Arc<MemFs>, roots: &[&str], w: u16, h: u16) -> Harness {
    Harness::new(Engine::new(fs.clone(), 2), config(roots), env(), w, h)
}

fn ready(fs: &Arc<MemFs>, roots: &[&str], w: u16, h: u16) -> Harness {
    let mut t = harness(fs, roots, w, h);
    assert!(t.settle(), "scan did not finish: {:?}", t.app().phase);
    t
}

fn res(t: &Harness) -> Arc<ScanResult> {
    t.app().result().cloned().expect("a result")
}

fn node(t: &Harness, path: &str) -> NodeId {
    locate::find(&res(t), path.as_bytes()).unwrap_or_else(|| panic!("{path} not in the result"))
}

fn highlighted_path(t: &Harness) -> String {
    let id = t.app().highlighted().expect("a highlighted row");
    String::from_utf8(locate::path_of(&res(t), id)).unwrap()
}

fn ctrl(t: &mut Harness, c: char) {
    t.key_mod(KeyCode::Char(c), KeyModifiers::CONTROL);
}

/// Replaces wall-clock figures (scan duration, query time) so screens
/// compare byte for byte. Durations are Go-style (`12.3ms`, `1.2s`, `450µs`).
fn normalize(screen: &str) -> String {
    let mut out = String::with_capacity(screen.len());
    for line in screen.lines() {
        let mut first = true;
        for word in line.split(' ') {
            if !first {
                out.push(' ');
            }
            first = false;
            let core = word.trim_end_matches([',', ')', ';', '.']);
            let tail = &word[core.len()..];
            let is_duration = core.starts_with(|c: char| c.is_ascii_digit())
                && ["ns", "µs", "ms", "s"].iter().any(|u| core.ends_with(u))
                && core
                    .chars()
                    .all(|c| c.is_ascii_digit() || ".hmsnµ".contains(c));
            if is_duration {
                out.push_str("<t>");
                out.push_str(tail);
            } else {
                out.push_str(word);
            }
        }
        out.push('\n');
    }
    out
}

fn golden(name: &str, screen: &str) {
    let got = normalize(screen);
    assert!(!got.contains('\x1b'), "escape byte in {name}");
    let path = format!("{}/tests/golden/tui-{name}.txt", env!("CARGO_MANIFEST_DIR"));
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        #[allow(clippy::disallowed_methods)] // writes the repository's own golden file
        std::fs::write(&path, &got).unwrap();
        return;
    }
    let want = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{path}: {e} (UPDATE_GOLDEN=1 to create)"));
    assert_eq!(
        got, want,
        "{name} differs from golden (UPDATE_GOLDEN=1 to rewrite)\n--- got ---\n{got}"
    );
}

// ---------------------------------------------------------------- browsing

#[test]
fn single_directory_opens_in_the_explorer_sorted_by_size() {
    let fs = fixture();
    let t = ready(&fs, &["/r"], 100, 30);
    let a = t.app();
    assert_eq!(a.phase, Phase::Browsing);
    assert_eq!(a.view, View::Explorer);
    assert_eq!(a.explorer.dir, Some(node(&t, "/r")));
    // Allocated, descending; allocated counts hard links per path (like
    // du), so cache (120 MB + a link to the 300 MB file) leads.
    assert_eq!(highlighted_path(&t), "/r/cache");
}

#[test]
fn navigation_remembers_the_cursor_per_directory() {
    let fs = fixture();
    let mut t = ready(&fs, &["/r"], 100, 30);
    t.key(KeyCode::Down); // apps
    assert_eq!(highlighted_path(&t), "/r/apps");
    t.key(KeyCode::Enter);
    assert_eq!(t.app().explorer.dir, Some(node(&t, "/r/apps")));
    t.key(KeyCode::Char('G'));
    let inside = highlighted_path(&t);
    t.key(KeyCode::Backspace);
    assert_eq!(
        highlighted_path(&t),
        "/r/apps",
        "going up highlights the child we came from"
    );
    t.key(KeyCode::Enter);
    assert_eq!(highlighted_path(&t), inside, "per-directory memory");
    // Up from the tree root leads to the overview.
    t.key(KeyCode::Left);
    t.key(KeyCode::Left);
    assert_eq!(t.app().view, View::Overview);
}

#[test]
fn navigation_never_rescans() {
    let fs = fixture();
    let mut t = ready(&fs, &["/r"], 100, 30);
    let opened = fs.opened().len();
    let generation = t.app().generation;
    for k in [
        KeyCode::Enter,
        KeyCode::Down,
        KeyCode::Backspace,
        KeyCode::Char('s'),
        KeyCode::Char('m'),
        KeyCode::Char('S'),
        KeyCode::Char('3'),
        KeyCode::Char('1'),
        KeyCode::Char('2'),
    ] {
        t.key(k);
    }
    assert!(t.settle());
    t.render();
    assert_eq!(fs.opened().len(), opened, "no directory was read again");
    assert_eq!(t.app().generation, generation);
}

#[test]
fn sort_and_measure_change_the_order_not_the_totals() {
    let fs = fixture();
    let mut t = ready(&fs, &["/r"], 100, 30);
    let before = res(&t).node(node(&t, "/r")).stats();
    t.key(KeyCode::Char('s')); // name
    t.key(KeyCode::Char('g'));
    assert_eq!(highlighted_path(&t), "/r/.hidden");
    t.key(KeyCode::Char('S')); // name, descending
    t.key(KeyCode::Char('g'));
    assert_eq!(highlighted_path(&t), "/r/名前.txt");
    t.key(KeyCode::Char('m'));
    assert_eq!(t.app().measure, Measure::Logical);
    t.key(KeyCode::Char('m'));
    assert_eq!(t.app().measure, Measure::Unique);
    assert_eq!(res(&t).node(node(&t, "/r")).stats(), before);
}

#[test]
fn text_input_captures_navigation_keys() {
    let fs = fixture();
    let mut t = ready(&fs, &["/r"], 100, 30);
    t.key(KeyCode::Char('/'));
    t.chars("qjkGhapp");
    assert!(t.app().exit.is_none(), "q in an input must not quit");
    assert!(matches!(t.app().mode, Mode::Input { .. }));
    assert_eq!(t.app().query, "qjkGhapp");
    assert_eq!(t.app().explorer.dir, Some(node(&t, "/r")));
    t.key(KeyCode::Esc);
    assert_eq!(t.app().mode, Mode::Normal);
    assert!(t.app().query.is_empty(), "Esc clears the local filter");
    t.key(KeyCode::Char('/'));
    t.chars("app");
    t.key(KeyCode::Enter);
    assert_eq!(t.app().list_len(), 1);
    assert_eq!(highlighted_path(&t), "/r/apps");
}

#[test]
fn pasted_text_never_runs_commands() {
    let fs = fixture();
    let mut t = ready(&fs, &["/r"], 100, 30);
    t.send(Msg::Paste("q".into()));
    t.send(Msg::Paste("rRU\n".into()));
    assert!(t.app().exit.is_none());
    assert_eq!(t.app().generation, 1, "no rescan");
    assert_eq!(t.app().mode, Mode::Normal);
    // Inside an input, a paste is text (control characters removed).
    t.key(KeyCode::Char('/'));
    t.send(Msg::Paste("ca\x1b[2J\nche".into()));
    assert!(!t.app().query.contains('\x1b'));
    assert!(!t.app().query.contains('\n'));
}

#[test]
fn quit_keys_and_signals() {
    let fs = fixture();
    let mut t = ready(&fs, &["/r"], 100, 30);
    t.key(KeyCode::Char('q'));
    assert_eq!(t.app().exit, Some(0));

    let mut t = ready(&fs, &["/r"], 100, 30);
    ctrl(&mut t, 'c');
    assert_eq!(t.app().exit, Some(0), "Ctrl+C while browsing quits");

    let mut t = ready(&fs, &["/r"], 100, 30);
    t.send(Msg::Signal);
    assert_eq!(t.app().exit, Some(130));
}

// ------------------------------------------------- scanner integration

#[test]
fn cancellation_mid_scan_leaves_a_browsable_partial_result() {
    let fs = fixture();
    let mut gate = fs.gate("/r/cache");
    let mut t = harness(&fs, &["/r"], 100, 30);
    gate.entered
        .recv_timeout(WAIT)
        .expect("scan reached the gate");
    assert!(t.pump_until(WAIT, |a| matches!(a.phase, Phase::Scanning(_))));
    let progress = t.render();
    assert!(progress.contains("scanning") || progress.contains("resolving"));
    assert!(!progress.contains('%'), "no fake percentage:\n{progress}");

    // The read stays blocked: cancellation must not wait for it.
    ctrl(&mut t, 'c');
    assert_eq!(t.app().phase, Phase::Cancelling);
    assert!(t.pump_until(WAIT, |a| a.phase == Phase::Browsing));
    let r = res(&t);
    assert!(r.info().interrupted);
    assert!(!r.complete());
    let screen = t.render();
    assert!(screen.contains("PARTIAL"), "{screen}");
    // Still navigable.
    t.key(KeyCode::Char('g'));
    t.key(KeyCode::Enter);
    gate.release();
}

#[test]
fn second_ctrl_c_while_cancelling_quits() {
    let fs = fixture();
    let mut gate = fs.gate("/r/cache");
    let mut t = harness(&fs, &["/r"], 100, 30);
    gate.entered.recv_timeout(WAIT).unwrap();
    assert!(t.pump_until(WAIT, |a| matches!(a.phase, Phase::Scanning(_))));
    ctrl(&mut t, 'c');
    ctrl(&mut t, 'c');
    assert_eq!(t.app().exit, Some(130));
    gate.release();
}

#[test]
fn ui_stays_responsive_while_a_read_is_blocked() {
    let fs = fixture();
    let mut gate = fs.gate("/r/apps");
    let mut t = harness(&fs, &["/r"], 100, 30);
    gate.entered.recv_timeout(WAIT).unwrap();
    for _ in 0..50 {
        t.key(KeyCode::Char('?'));
        t.key(KeyCode::Esc);
        t.render();
    }
    t.key(KeyCode::Char('?'));
    assert!(matches!(t.app().mode, Mode::Help { .. }));
    assert!(t.app().phase.scanning());
    gate.release();
    assert!(t.settle());
}

#[test]
fn a_replaced_generation_never_overwrites_the_new_one() {
    let fs = fixture();
    let mut t = ready(&fs, &["/r"], 100, 30);
    let first = res(&t);

    // Generation 2 is held at a gate; generation 3 replaces it.
    let mut gate = fs.gate("/r/apps");
    t.key(KeyCode::Char('r'));
    assert_eq!(t.app().generation, 2);
    gate.entered.recv_timeout(WAIT).unwrap();
    fs.file("/r/apps/new.bin", 1, 4096);
    t.key(KeyCode::Char('r'));
    assert_eq!(t.app().generation, 3);
    gate.release();
    assert!(t.settle());
    let r = res(&t);
    assert_eq!(t.app().data.as_ref().unwrap().generation, 3);
    assert!(!r.info().interrupted, "the newest generation completed");
    assert!(locate::find(&r, b"/r/apps/new.bin").is_some());

    // A late event of an old generation is ignored.
    t.send(Msg::Driver(DriverEvent::Finished {
        generation: 1,
        result: first.clone(),
        labels: Arc::new(Vec::new()),
    }));
    t.send(Msg::Driver(DriverEvent::Failed {
        generation: 2,
        message: "stale".into(),
        interrupted: true,
    }));
    assert!(Arc::ptr_eq(&res(&t), &r));
    assert_eq!(t.app().phase, Phase::Browsing);
}

#[test]
fn previous_result_stays_browsable_during_a_rescan() {
    let fs = fixture();
    let mut t = ready(&fs, &["/r"], 100, 30);
    let mut gate = fs.gate("/r/apps");
    t.key(KeyCode::Char('r'));
    gate.entered.recv_timeout(WAIT).unwrap();
    assert!(t.app().phase.scanning());
    assert!(t.app().data.is_some());
    t.key(KeyCode::Down);
    assert_eq!(highlighted_path(&t), "/r/apps");
    gate.release();
    assert!(t.settle());
}

#[test]
fn rescan_reconciles_selection_and_position_by_path() {
    let fs = fixture();
    let mut t = ready(&fs, &["/r"], 100, 30);
    t.key(KeyCode::Char(' ')); // cache; Space advances to apps
    assert_eq!(highlighted_path(&t), "/r/apps");
    t.key(KeyCode::Enter); // into apps
    t.key(KeyCode::Char('g'));
    t.key(KeyCode::Char(' ')); // apps/big.bin
    assert_eq!(t.app().selection.set.len(), 2);
    let here = highlighted_path(&t);

    fs.remove("/r/cache");
    t.key(KeyCode::Char('r'));
    assert!(
        matches!(t.app().mode, Mode::Confirm(_)),
        "confirm with a selection"
    );
    t.key(KeyCode::Char('y'));
    assert!(t.settle());
    let r = res(&t);
    let selected: Vec<_> = t
        .app()
        .selection
        .set
        .iter()
        .map(|id| String::from_utf8(locate::path_of(&r, *id)).unwrap())
        .collect();
    assert_eq!(selected, vec!["/r/apps/big.bin".to_string()]);
    let msg = t.app().message.clone().unwrap_or_default();
    assert!(
        msg.contains("1 kept · 1 dropped: path gone"),
        "{msg}"
    );
    assert_eq!(t.app().explorer.dir, Some(node(&t, "/r/apps")));
    assert_eq!(highlighted_path(&t), here);
}

#[test]
fn rescan_of_the_highlighted_directory_changes_the_scope() {
    let fs = fixture();
    let mut t = ready(&fs, &["/r"], 100, 30);
    t.key(KeyCode::Down); // apps
    t.key(KeyCode::Char('R'));
    assert!(t.settle());
    let r = res(&t);
    assert_eq!(r.roots().len(), 1);
    assert_eq!(r.roots()[0].requested, PathBuf::from("/r/apps"));
}

#[test]
fn missing_and_unreadable_roots_are_explicit() {
    let fs = fixture();
    fs.mkdir_all("/s/locked")
        .fail_open("/s/locked", libc::EACCES);
    let mut t = ready(&fs, &["/r", "/s/locked", "/nope", "/r/cache"], 120, 30);
    assert_eq!(t.app().view, View::Overview);
    let screen = t.render();
    assert!(screen.contains("INCOMPLETE"), "{screen}");
    assert!(screen.contains("/nope"), "{screen}");
    assert!(screen.contains("included in"), "covered root:\n{screen}");
    assert!(!r_complete(&t));
}

fn r_complete(t: &Harness) -> bool {
    t.app().data.as_ref().unwrap().complete()
}

#[test]
fn unreadable_entries_are_never_shown_as_empty() {
    let fs = fixture();
    fs.fail_open("/r/cache/nested", libc::EACCES);
    let mut t = ready(&fs, &["/r"], 100, 30);
    let screen = t.render();
    assert!(screen.contains('≥'), "lower bound marker:\n{screen}");
    t.key(KeyCode::Enter); // cache (first row)
    let screen = t.render();
    assert!(screen.contains('!'), "warning mark:\n{screen}");
}

// ----------------------------------------------------- queries and selection

#[test]
fn global_search_and_jump_to_location() {
    let fs = fixture();
    let mut t = ready(&fs, &["/r"], 100, 30);
    t.key(KeyCode::Char('F'));
    t.chars("DEEP");
    assert!(t.settle());
    let rows = t.app().search.list.rows.clone().expect("search rows");
    assert_eq!(rows.rows.len(), 1);
    t.key(KeyCode::Enter); // leave the input
    t.key(KeyCode::Enter); // go to location
    assert_eq!(t.app().view, View::Explorer);
    assert_eq!(t.app().explorer.dir, Some(node(&t, "/r/cache/nested")));
    assert_eq!(highlighted_path(&t), "/r/cache/nested/deep.log");
}

#[test]
fn largest_files_lists_every_hard_link() {
    let fs = fixture();
    let mut t = ready(&fs, &["/r"], 100, 30);
    t.key(KeyCode::Char('3'));
    assert!(t.settle());
    let rows = t.app().files.list.rows.clone().expect("rows");
    let r = res(&t);
    let paths: Vec<_> = rows
        .rows
        .iter()
        .map(|id| String::from_utf8(locate::path_of(&r, *id)).unwrap())
        .collect();
    assert_eq!(paths, ["/r/apps/big.bin", "/r/cache/hl", "/r/cache/data"]);
    // Threshold edit: typing in the input does not navigate.
    t.key(KeyCode::Char('t'));
    t.chars("200MB");
    t.key(KeyCode::Enter);
    assert!(t.settle());
    let rows = t.app().files.list.rows.clone().unwrap();
    assert_eq!(rows.rows.len(), 2);
}

#[test]
fn selection_never_double_counts_and_unique_is_selection_local() {
    let fs = fixture();
    let mut t = ready(&fs, &["/r"], 100, 30);
    let r = res(&t);
    let apps = r.node(node(&t, "/r/apps")).stats();
    t.key(KeyCode::Down);
    t.key(KeyCode::Char(' ')); // apps
    t.key(KeyCode::Up);
    t.key(KeyCode::Enter);
    t.key(KeyCode::Char(' ')); // apps/big.bin, inside a selected directory
    assert!(t.settle());
    let s = t.app().selection.totals;
    assert_eq!(s.selected, 2);
    assert_eq!(s.nested, 1);
    assert_eq!(s.allocated, apps.allocated, "descendant not added again");
    assert_eq!(s.logical, apps.logical);

    // Add the other hard link: allocated counts per path (like du), the
    // selection-local unique counts the shared allocation once.
    t.key(KeyCode::Backspace); // back on apps
    t.key(KeyCode::Up);
    t.key(KeyCode::Enter); // cache
    t.key(KeyCode::Char('/'));
    t.chars("hl");
    t.key(KeyCode::Enter);
    t.key(KeyCode::Char(' '));
    assert!(t.settle());
    let s = t.app().selection.totals;
    let hl = r.node(node(&t, "/r/cache/hl")).stats();
    assert_eq!(s.allocated, apps.allocated + hl.allocated);
    let local = t.app().selection.local.expect("local accounting");
    assert_eq!(local.unique, apps.allocated, "shared allocation once");

    // Clearing needs confirmation.
    t.key(KeyCode::Char('4'));
    t.key(KeyCode::Char('U'));
    assert!(matches!(t.app().mode, Mode::Confirm(_)));
    t.key(KeyCode::Char('n'));
    assert_eq!(t.app().selection.set.len(), 3);
    t.key(KeyCode::Char('U'));
    t.key(KeyCode::Char('y'));
    assert!(t.app().selection.set.is_empty());
}

#[test]
fn selection_reports_allocation_shared_outside_it() {
    let fs = fixture();
    let mut t = ready(&fs, &["/r"], 100, 30);
    t.key(KeyCode::Down);
    t.key(KeyCode::Char(' ')); // apps: big.bin is also linked from cache/hl
    assert!(t.settle());
    let local = t.app().selection.local.unwrap();
    assert_eq!(local.shared_observed.identities, 1);
    assert!(local.shared_observed.bytes >= 300_000_000);
}

// ----------------------------------------------------------- rendering

fn hostile() -> Arc<MemFs> {
    let fs = Arc::new(MemFs::new());
    fs.mkdir_all("/r")
        .file_raw(b"/r/\x1b[2Jclear", 1, 4096)
        .file_raw(b"/r/\xff\xferaw", 1, 4096)
        .file_raw(b"/r/\xe2\x80\xaeevil.txt", 1, 4096) // U+202E
        .file_raw(b"/r/tab\there", 1, 4096)
        .file("/r/日本語のファイル名.txt", 1, 4096)
        .file("/r/e\u{301}", 1, 4096)
        .file("/r/\u{e9}", 1, 4096);
    fs
}

#[test]
fn hostile_names_render_safely_and_distinctly() {
    let fs = hostile();
    for (w, h) in [(120, 40), (80, 24), (40, 12)] {
        let mut t = ready(&fs, &["/r"], w, h);
        let screen = t.render();
        assert!(!screen.contains('\x1b'), "raw ESC at {w}x{h}");
        assert!(!screen.contains('\u{202e}'), "raw bidi override at {w}x{h}");
        assert!(!screen.contains('\t'));
        if w >= 80 {
            assert!(screen.contains("日本語"), "{screen}");
        }
    }
    let mut t = ready(&fs, &["/r"], 120, 40);
    t.key(KeyCode::Char('s')); // by name
    let screen = t.render();
    let rows: Vec<&str> = screen.lines().filter(|l| l.contains("4.1 KB")).collect();
    let mut uniq = rows.clone();
    uniq.sort();
    uniq.dedup();
    assert_eq!(rows.len(), 7, "{screen}");
    assert_eq!(uniq.len(), 7, "distinct names stay distinct:\n{screen}");
    golden("hostile-120x40", &screen);

    // Canonically equivalent names look alike; details show their bytes.
    let bytes = |path: &str| {
        let id = node(&t, path);
        sweep::tui::views::details::fields(t.app(), id)
            .into_iter()
            .find(|(k, _)| *k == "Name bytes")
            .map(|(_, v)| v)
    };
    let nfd = bytes("/r/e\u{301}").expect("non-ASCII name bytes");
    let nfc = bytes("/r/\u{e9}").expect("non-ASCII name bytes");
    assert_eq!(nfd, "e\\xcc\\x81");
    assert_eq!(nfc, "\\xc3\\xa9");
}

#[test]
fn resize_down_to_too_small_and_back() {
    let fs = fixture();
    let mut t = ready(&fs, &["/r"], 120, 40);
    for (w, h) in [
        (80, 24),
        (40, 12),
        (39, 9),
        (20, 5),
        (1, 1),
        (200, 60),
        (120, 40),
    ] {
        t.resize(w, h);
        let s = t.render();
        if w < 40 || h < 10 {
            assert!(s.contains("too small") || w < 20, "{w}x{h}:\n{s}");
        }
        t.key(KeyCode::Down);
        t.key(KeyCode::PageDown);
    }
}

#[test]
fn golden_screens() {
    for (w, h) in [(120u16, 40u16), (80, 24), (40, 12)] {
        let fs = fixture();
        let mut t = ready(&fs, &["/r", "/r/cache", "/nope"], w, h);
        let sz = format!("{w}x{h}");
        golden(&format!("overview-{sz}"), &t.render());

        t.key(KeyCode::Enter);
        golden(&format!("explorer-{sz}"), &t.render());

        t.key(KeyCode::Char(' '));
        t.key(KeyCode::Char('i'));
        assert!(t.settle());
        golden(&format!("details-{sz}"), &t.render());
        if matches!(t.app().mode, Mode::Details) {
            t.key(KeyCode::Esc);
        } else {
            t.key(KeyCode::Char('i'));
        }

        t.key(KeyCode::Char('f'));
        golden(&format!("filter-{sz}"), &t.render());
        t.key(KeyCode::Esc);

        t.key(KeyCode::Char('3'));
        assert!(t.settle());
        golden(&format!("files-{sz}"), &t.render());

        t.key(KeyCode::Char('F'));
        t.chars("a");
        assert!(t.settle());
        golden(&format!("search-{sz}"), &t.render());
        t.key(KeyCode::Esc);

        t.key(KeyCode::Char('4'));
        assert!(t.settle());
        golden(&format!("selection-{sz}"), &t.render());

        t.key(KeyCode::Char('?'));
        golden(&format!("help-{sz}"), &t.render());
    }
}

#[test]
fn golden_failed_and_progress_screens() {
    // Progress: held at a gate; elapsed time is normalised.
    let fs = fixture();
    let mut gate = fs.gate("/r/cache");
    let mut t = harness(&fs, &["/r"], 80, 24);
    gate.entered.recv_timeout(WAIT).unwrap();
    assert!(t.pump_until(WAIT, |a| {
        a.progress
            .as_ref()
            .is_some_and(|p| p.phase == scanner::Phase::Traversing)
    }));
    let s = t.render();
    assert!(s.contains("Elapsed"), "{s}");
    assert!(!s.contains('%'));
    gate.release();
    assert!(t.settle());

    // Failed: synthetic failure of the current generation (discovery
    // interrupted before any result existed).
    let fs = fixture();
    let mut gate = fs.gate_resolve("/r");
    let mut t = harness(&fs, &["/r"], 80, 24);
    gate.entered.recv_timeout(WAIT).unwrap();
    let generation = t.app().generation;
    t.send(Msg::Driver(DriverEvent::Failed {
        generation,
        message: "target discovery was interrupted".into(),
        interrupted: true,
    }));
    assert!(matches!(t.app().phase, Phase::Failed(_)));
    golden("failed-80x24", &t.render());
    gate.release();
}

#[test]
fn render_does_no_filesystem_io() {
    let fs = fixture();
    let mut t = ready(&fs, &["/r"], 120, 40);
    let opened = fs.opened().len();
    for k in [
        KeyCode::Char('i'),
        KeyCode::Enter,
        KeyCode::Char('1'),
        KeyCode::Char('3'),
        KeyCode::Char('?'),
    ] {
        t.key(k);
        t.render();
    }
    assert_eq!(fs.opened().len(), opened);
    let _ = SystemTime::now();
}

/// A whole session on the real filesystem (navigation, every view, search,
/// selection, details, rescans, cancellation) leaves the inspected tree
/// exactly as it was: names, kinds, sizes, modes, inodes, modification and
/// change times.
#[cfg(target_os = "macos")]
#[test]
#[allow(clippy::disallowed_methods)] // builds its own fixture
fn a_session_changes_nothing_on_disk() {
    use std::os::unix::fs::MetadataExt;
    use sweep::platform::darwin::Darwin;

    fn snapshot(dir: &Path, out: &mut Vec<String>) {
        let mut names: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        names.sort();
        for p in names {
            let m = std::fs::symlink_metadata(&p).unwrap();
            out.push(format!(
                "{} {:o} {} {} {} {} {}",
                p.display(),
                m.mode(),
                m.len(),
                m.ino(),
                m.nlink(),
                m.mtime_nsec() + m.mtime() * 1_000_000_000,
                m.ctime_nsec() + m.ctime() * 1_000_000_000,
            ));
            if m.is_dir() {
                snapshot(&p, out);
            }
        }
    }

    let d = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(d.path()).unwrap();
    std::fs::create_dir_all(root.join("a/b/c")).unwrap();
    std::fs::write(root.join("a/b/c/file"), vec![0u8; 100_000]).unwrap();
    std::fs::write(root.join("a/top"), b"x").unwrap();
    std::fs::hard_link(root.join("a/top"), root.join("link")).unwrap();
    std::os::unix::fs::symlink("a/top", root.join("sym")).unwrap();
    std::fs::create_dir(root.join("empty")).unwrap();
    let mut before = Vec::new();
    snapshot(&root, &mut before);

    let r = root.to_str().unwrap();
    let mut t = Harness::new(
        Engine::new(Darwin::default(), 2),
        config(&[r]),
        env(),
        120,
        40,
    );
    assert!(t.settle());
    for k in "jjkl hgG i 2 3 4 1 m m m s S".chars() {
        t.key(KeyCode::Char(k));
        t.render();
    }
    t.key(KeyCode::Char('F'));
    t.chars("file");
    t.key(KeyCode::Enter);
    t.key(KeyCode::Enter);
    t.key(KeyCode::Char(' '));
    t.key(KeyCode::Char('r'));
    t.key(KeyCode::Char('y'));
    ctrl(&mut t, 'c'); // cancel the rescan (or quit if it already finished)
    assert!(t.pump_until(WAIT, |a| !a.phase.scanning()));
    t.render();

    let mut after = Vec::new();
    snapshot(&root, &mut after);
    assert_eq!(before, after);
}
