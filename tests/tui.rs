//! The interactive explorer driven without a terminal: the real runtime
//! (state machine, scan driver, engine, query worker) on an in-memory
//! filesystem, rendered to ratatui's `TestBackend`.
//!
//! Concurrency is synchronised with `MemFs` gates, never with sleeps.
//! Golden screens live in `tests/golden/tui-*.txt`; `UPDATE_GOLDEN=1`
//! rewrites them (review the diff).

use ratatui::crossterm::event::{Event as TerminalEvent, KeyCode, KeyEvent, KeyModifiers};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use sweep::platform::{FsError, SysOp, Volume};
use sweep::scanner::{self, Engine, Exclude};
use sweep::storage::{NodeId, ScanResult};
use sweep::testkit::{MEMFS_TIME_NS, MemFs};
use sweep::tui::app::{Confirm, Mode, Phase};
use sweep::tui::driver::DriverEvent;
use sweep::tui::query::{FilesSpec, largest_files};
use sweep::tui::state::Measure;
use sweep::tui::{Config, DriverEnv, Harness, Msg, ScanRequest, Scope, View, locate};

const WAIT: Duration = Duration::from_secs(10);

#[path = "support/applications.rs"]
mod applications;
#[path = "support/capacity.rs"]
mod capacity;
#[path = "support/diagnostics.rs"]
mod diagnostics;
#[path = "support/modification_age.rs"]
mod modification_age;
#[path = "support/overview.rs"]
mod overview;
#[path = "support/scope.rs"]
mod scope;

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
    Config {
        request: request(roots),
        measure: Measure::Allocated,
        min_size: 0,
        home: "/home/u".into(),
        age: Default::default(),
        sort: Default::default(),
        theme: sweep::tui::Theme::Mono,
        platform: sweep::platform::Platform::Darwin,
    }
}

fn env() -> DriverEnv {
    DriverEnv {
        platform: sweep::platform::Platform::Darwin,
        home: "/home/u".into(),
        getenv: Arc::new(|_: &str| None),
        read_file: Arc::new(|_, _| Ok(sweep::targets::ConfigRead::absent())),
        probe: Arc::new(|_, _, _| -> Option<String> { panic!("probes must not run") }),
        important_capacity: None,
        volume_of: Arc::new(|p: &Path| -> Result<Volume, FsError> {
            if p.starts_with("/r") || p.starts_with("/s") {
                Ok(Volume {
                    mount_point: "/".into(),
                    device: "/dev/disk3s1".into(),
                    fs_type: "apfs".into(),
                    total: 500_000_000_000,
                    used: 300_000_000_000,
                    available: 200_000_000_000,
                    important: None,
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

// Pin the result before the app or any query can see it. A fixed session
// clock would leave the scan start (and thus boundary comparisons) live.
fn install_at(t: &mut Harness, started: SystemTime) {
    use sweep::tui::Next;
    let deadline = std::time::Instant::now() + WAIT;
    let input = crossbeam_channel::never();
    let signals = crossbeam_channel::never();

    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        let Next::Msg(msg) = t.rt.next(&input, &signals, Some(left)) else {
            panic!("timed out before the scan result");
        };

        match msg {
            Msg::Driver(DriverEvent::Finished {
                generation,
                result,
                labels,
                locations,
            }) => {
                let result = Arc::try_unwrap(result)
                    .unwrap()
                    .with_timing(started, Duration::from_secs(1));
                t.send(Msg::Driver(DriverEvent::Finished {
                    generation,
                    result: Arc::new(result),
                    labels,
                    locations,
                }));
                assert!(t.settle());
                return;
            }
            other => t.send(other),
        }
    }
}

fn golden_ready(fs: &Arc<MemFs>, roots: &[&str], w: u16, h: u16) -> Harness {
    let mut t = harness(fs, roots, w, h);
    let start =
        UNIX_EPOCH + Duration::from_nanos(MEMFS_TIME_NS as u64) + Duration::from_secs(3 * 86_400);
    install_at(&mut t, start);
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
/// A line can lose its final space when the harness trims a rendered row.
/// Give its suffix the same column budget on every run, as if the
/// duration had been `MAX_DURATION` characters wide, so the comparison does
/// not depend on how long the scan took.
fn normalize(screen: &str, width: Option<usize>) -> String {
    const MAX_DURATION: usize = 10;
    let mut out = String::with_capacity(screen.len());
    for line in screen.lines() {
        let mut l = String::with_capacity(line.len());
        // (chars of `l` after the first placeholder, original start column)
        let mut first_duration: Option<(usize, usize)> = None;
        let mut col = 0usize;
        let mut first = true;
        for word in line.split(' ') {
            if !first {
                l.push(' ');
                col += 1;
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
                l.push_str("<t>");
                if first_duration.is_none() {
                    first_duration = Some((l.chars().count(), col));
                }
                l.push_str(tail);
            } else {
                l.push_str(word);
            }
            col += word.chars().count();
        }

        if let Some((at, _)) = first_duration
            && let Some((label, mark)) = l.split_once("<t>  ")
            && label.trim() == "Elapsed"
        {
            // The broom is anchored to the right, independently of the
            // duration. Preserve its column when the clock gains a digit.
            let room = line.chars().count().saturating_sub(at);
            l = format!("{label}<t>{:>room$}", mark.trim_start());
        } else if let (Some(w), Some((at, start))) = (width, first_duration) {
            let keep = w.saturating_sub(start + MAX_DURATION);
            l = l.chars().take(at + keep).collect();
        }
        out.push_str(&l);
        out.push('\n');
    }
    out
}

/// The width encoded in a golden name (`overview-80x24` → 80).
fn width_of(name: &str) -> Option<usize> {
    let dims = name.rsplit('-').next()?;
    dims.split('x').next()?.parse().ok()
}

#[test]
fn golden_normalization_does_not_depend_on_the_duration() {
    // The same 40-column line, clipped after durations of different widths.
    let line = |d: &str| {
        let full = format!("Scanned 11 entries in {d} · 1 location is missing");
        full.chars().take(40).collect::<String>()
    };
    let short = normalize(&line("3ms"), Some(40));
    assert_eq!(normalize(&line("123.456ms"), Some(40)), short);
    assert_eq!(normalize(&line("1.2s"), Some(40)), short);
    // A clipped row ending in a space is one column shorter once rendered.
    let clipped = |d: &str| {
        format!(" Scanned 11 entries in {d} · INCOMPLETE: 1 requested location is missing")
            .chars()
            .take(40)
            .collect::<String>()
            .trim_end()
            .to_owned()
    };
    assert_eq!(
        normalize(&clipped("0s"), Some(40)),
        normalize(&clipped("10ms"), Some(40))
    );
    let elapsed = |time: &str| normalize(&format!("   Elapsed     {time:<56}▄▄██▄"), Some(80));

    assert_eq!(elapsed("3s"), elapsed("120s"));
    assert!(elapsed("3s").ends_with("▄▄██▄\n"));

    // Lines narrower than the screen keep their text.
    assert_eq!(normalize("took 3ms · done", Some(40)), "took <t> · done\n");
}

fn golden(name: &str, screen: &str) {
    let got = normalize(screen, width_of(name));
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
    let keys = footer_keys(&mut t);
    assert!(keys.contains("Ctrl+C stop") && keys.ends_with("q quit"));
    assert_eq!(progress.matches("Ctrl+C").count(), 1);
    assert!(progress.contains("scanning") || progress.contains("resolving"));
    assert!(!progress.contains('%'), "no fake percentage:\n{progress}");

    // The read stays blocked: cancellation must not wait for it.
    ctrl(&mut t, 'c');
    assert_eq!(t.app().phase, Phase::Cancelling);
    assert!(footer_keys(&mut t).contains("Ctrl+C quit"));
    assert!(t.pump_until(WAIT, |a| a.phase == Phase::Browsing));
    let r = res(&t);
    assert!(r.info().interrupted);
    assert!(!r.complete());
    let screen = t.render();
    assert!(screen.contains("PARTIAL"), "{screen}");
    // Reopen the known root. The first child can be a file or a directory
    // depending on which listings finished before cancellation.
    t.chars("1");
    let overview = t.render();
    assert!(
        overview.contains("Selected path") && overview.contains("PARTIAL: interrupted"),
        "{overview}"
    );
    assert!(overview.contains("Allocated ≥"), "{overview}");
    t.key(KeyCode::Enter);
    assert_eq!(t.app().view, View::Explorer);
    gate.release();
    t.resize(40, 10);
    t.chars("3t12345");
    let screen = t.render();
    assert!(
        screen.contains("PARTIAL: interrupted") && screen.contains("12345▏"),
        "{screen}"
    );
    t.key(KeyCode::Esc);
    t.chars("Fx");
    assert!(t.settle());
    assert!(t.render().contains("PARTIAL: interrupted"));
    let data = t.app().data.as_ref().unwrap();
    assert_eq!(data.volumes.as_ref().unwrap().len(), 1);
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
        locations: Default::default(),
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
    assert!(footer_keys(&mut t).contains("Ctrl+C"));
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
    assert!(msg.contains("1 kept · 1 dropped: path gone"), "{msg}");
    assert_eq!(t.app().explorer.dir, Some(node(&t, "/r/apps")));
    assert_eq!(highlighted_path(&t), here);
    t.key(KeyCode::Left);
    assert_mark(&t.render(), "apps/", "- ");
    fs.remove("/r/apps/big.bin");
    t.chars("ry");
    assert!(t.settle());
    assert_mark(&t.render(), "apps/", "  ");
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

fn open_files_at_zero(t: &mut Harness) {
    t.chars("3");
    assert!(t.settle());
    assert!(t.app().files.list.rows.as_ref().unwrap().rows.is_empty());
    t.chars("t0");
    t.key(KeyCode::Enter);
    assert!(t.settle());
    assert_eq!(t.app().files.min_size, 0);
}

#[test]
fn largest_files_ranks_only_measured_zeroes_and_refreshes_coverage() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/a-denied", 4, 4096)
        .file("/r/z-empty", 0, 0)
        .fail_lstat("/r/a-denied", libc::EACCES);
    let mut t = ready(&fs, &["/r"], 100, 20);
    open_files_at_zero(&mut t);
    let screen = t.render();
    let rows = t.app().files.list.rows.as_ref().unwrap();
    assert_eq!(rows.rows, [node(&t, "/r/z-empty")], "{screen}");
    assert_eq!(rows.value, 0);
    assert!(
        screen.contains("INCOMPLETE") && screen.contains("1 file · 0 B"),
        "{screen}"
    );
    assert!(screen.contains("/r/z-empty") && !screen.contains("a-denied"));

    t.resize(40, 10);
    t.chars("/denied");
    t.key(KeyCode::Enter);
    assert!(t.settle());
    assert!(t.app().files.list.rows.as_ref().unwrap().rows.is_empty());
    assert!(t.render().contains("INCOMPLETE"));
    t.chars("c");
    assert!(t.settle());
    assert_eq!(highlighted_path(&t), "/r/z-empty");
    assert!(t.render().contains("INCOMPLETE"));

    fs.remove("/r/a-denied");
    fs.file("/r/new", 32, 512);
    t.chars("r");
    assert!(t.settle());
    let rows = t.app().files.list.rows.as_ref().unwrap();
    assert_eq!(rows.rows, [node(&t, "/r/new"), node(&t, "/r/z-empty")]);
    assert_eq!(rows.value, 512);
    assert!(r_complete(&t) && !t.render().contains("INCOMPLETE"));
    t.chars("Fnew");
    assert!(t.settle());
    assert_eq!(highlighted_path(&t), "/r/new");
    assert!(!t.render().contains("INCOMPLETE"));
}

#[test]
fn largest_files_and_search_keep_coverage_without_matches() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/a-denied", 4, 4096)
        .fail_lstat("/r/a-denied", libc::EACCES);
    let mut t = ready(&fs, &["/r"], 40, 10);
    open_files_at_zero(&mut t);
    let screen = t.render();
    let rows = t.app().files.list.rows.as_ref().unwrap();
    assert!(rows.rows.is_empty() && rows.value == 0, "{screen}");
    assert!(
        screen.contains("INCOMPLETE") && screen.contains("no measured files match"),
        "{screen}"
    );
    t.chars("t12345");
    assert!(t.render().contains("INCOMPLETE"));
    t.key(KeyCode::Esc);
    t.chars("Fvery-long-search-with-no-results");
    assert!(t.settle());
    assert!(t.app().search.list.rows.as_ref().unwrap().rows.is_empty());
    let screen = t.render();
    assert!(
        screen.contains("INCOMPLETE") && screen.contains("results▏"),
        "{screen}"
    );
    assert!(screen.contains("no match in this scan"), "{screen}");
}

#[test]
fn browsing_keeps_unmeasured_leaves_distinct_from_empty_files() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/a-denied", 4, 4096)
        .file("/r/z-empty", 0, 0)
        // A nonzero base makes a spurious 0.0% observable.
        .file("/r/ordinary", 1, 512)
        .fail_lstat("/r/a-denied", libc::EACCES);
    let mut t = ready(&fs, &["/r"], 100, 20);
    let denied = node(&t, "/r/a-denied");
    let check_row = |screen: &str| {
        let row = screen
            .lines()
            .find(|l| l.contains("a-denied") && l.contains('!'))
            .unwrap();
        let mut cells = row.split_whitespace();
        assert_eq!(cells.nth(1), Some("unknown"), "{row}");
        // The type or name must follow immediately, with no bar or percentage.
        assert!(
            matches!(cells.next(), Some("file" | "a-denied" | "/r/a-denied")),
            "{row}"
        );
    };
    let screen = t.render();
    check_row(&screen);
    let empty = screen.lines().find(|l| l.contains("z-empty")).unwrap();
    assert!(empty.contains("0 B") && empty.contains("0.0%") && !empty.contains('!'));
    assert!(detail(&t, "/r/a-denied", "Size").contains("metadata could not be read"));
    assert_eq!(detail(&t, "/r/z-empty", "Allocated"), "0 B");
    t.resize(40, 10);
    check_row(&t.render());
    t.chars("Fa-denied");
    assert!(t.settle());
    assert_eq!(t.app().search.list.rows.as_ref().unwrap().rows, [denied]);
    let screen = t.render();
    assert!(screen.contains("INCOMPLETE"), "{screen}");
    check_row(&screen);
    t.key(KeyCode::Enter);
    t.resize(100, 20);
    check_row(&t.render());
    t.chars(" 4");
    assert!(t.settle());
    assert_eq!(t.app().selection.local.unwrap().no_identity, 1);
    check_row(&t.render());
}

#[test]
fn largest_files_query_filters_measured_paths_in_the_active_measure() {
    use Measure::{Allocated, Logical, Unique};
    let fs = MemFs::new();
    fs.file("/r/a-denied", 4, 4096)
        .fail_lstat("/r/a-denied", libc::EACCES)
        .file("/r/ordinary", 2048, 4096)
        .file("/r/one/file", 1024, 8192)
        .link("/r/one/file", "/r/two/file")
        .file("/r/sparse", 4096, 0);
    let r = Engine::new(fs, 2)
        .scan(
            &scanner::ScanOptions::new(vec!["/r".into()]),
            &scanner::CancelToken::new(),
            None,
        )
        .unwrap();
    let id = |path: &str| locate::find(&r, path.as_bytes()).unwrap();
    let (one, two) = (id("/r/one/file"), id("/r/two/file"));
    let (ordinary, sparse) = (id("/r/ordinary"), id("/r/sparse"));
    let check = |measure, min_size, text: &str, ids: &[NodeId], value| {
        let spec = FilesSpec {
            measure,
            min_size,
            text: text.into(),
            sort: Default::default(),
        };
        let rows = largest_files(&r, &spec, &|| false).unwrap();
        assert_eq!(rows.rows, ids, "{spec:?}");
        assert_eq!(rows.value, value, "{spec:?}");
    };
    check(Allocated, 0, "", &[one, two, ordinary, sparse], 20480);
    check(Logical, 0, "", &[sparse, ordinary, one, two], 8192);
    check(Unique, 0, "", &[one, ordinary, sparse, two], 12288);
    check(Allocated, 1, "", &[one, two, ordinary], 20480);
    check(Logical, 1, "", &[sparse, ordinary, one, two], 8192);
    check(Unique, 1, "", &[one, ordinary], 12288);
    check(Unique, 0, "/TWO/", &[two], 0);
    check(Allocated, 0, "denied", &[], 0);
}

fn assert_mark(screen: &str, name: &str, prefix: &str) {
    let line = screen
        .lines()
        .find(|line| line.split_whitespace().any(|cell| cell == name))
        .unwrap_or_else(|| panic!("missing {name} in {screen}"));
    assert!(
        line.starts_with(prefix),
        "expected {prefix:?} on {line:?}\n{screen}"
    );
}

#[test]
fn overview_marks_the_folder_until_its_last_selection_is_removed() {
    let fs = Arc::new(MemFs::new());
    fs.mkdir_all("/r/.gradle/caches")
        .mkdir_all("/r/.gradle/.tmp")
        .mkdir_all("/r/.gradle-old")
        .file("/r/.gradle/caches/data", 9000, 12288)
        .file("/r/.gradle/.tmp/part", 10, 4096);
    let mut t = ready(&fs, &["/r/.gradle", "/r/.gradle-old"], 80, 24);
    t.key(KeyCode::Enter);
    t.chars("  ");
    let screen = t.render();
    assert_mark(&screen, "caches/", "* ");
    assert_mark(&screen, ".tmp/", "* ");
    t.key(KeyCode::Left);
    assert_eq!(t.app().view, View::Overview);
    let screen = theme_text(&mut t);
    assert_mark(&screen, "/r/.gradle", "- ");
    assert_mark(&screen, "/r/.gradle-old", "  ");
    assert!(screen.contains("2 in this folder"), "{screen}");
    assert_eq!(t.app().selection.totals.selected, 2);
    let gradle = node(&t, "/r/.gradle");
    assert!(!t.app().is_selected(gradle));
    assert!(
        sweep::tui::views::details::fields(t.app(), gradle)
            .contains(&("Selection", "2 selected inside".into()))
    );

    t.chars("j k"); // Select the other location and return to .gradle.
    let screen = t.render();
    assert!(screen.contains("3 selected"), "{screen}");
    assert!(screen.contains("2 in this folder"), "{screen}");
    t.chars("j k"); // Unmark the other location.

    t.chars("4-1");
    let screen = t.render();
    assert_mark(&screen, "/r/.gradle", "- ");
    assert!(screen.contains("1 in this folder"), "{screen}");
    t.chars("4-1");
    assert_mark(&t.render(), "/r/.gradle", "  ");
}

#[test]
fn selection_marks_follow_the_tree_and_preserve_inclusion_and_warnings() {
    let fs = fixture();
    fs.mkdir_all("/r/cache/blocked");
    fs.fail_open("/r/cache/blocked", libc::EACCES);
    let mut t = ready(&fs, &["/r"], 80, 24);
    t.chars("Fdeep.log");
    assert!(t.settle());
    t.key(KeyCode::Enter);
    t.chars(" 2"); // Mark the search hit and return to the explorer.
    let screen = t.render();
    assert_mark(&screen, "cache/", "-!");
    assert_mark(&screen, "apps/", "  ");
    t.key(KeyCode::Enter);
    assert_mark(&t.render(), "nested/", "- ");
    t.key(KeyCode::Left);
    t.key(KeyCode::Left);
    t.resize(40, 10);
    let screen = theme_text(&mut t);
    assert_mark(&screen, "/r", "-!");
    assert!(screen.contains("1 selected · 8.2 KB allocated"), "{screen}");

    t.chars(" "); // Select the root as well.
    assert_mark(&t.render(), "/r", "*!");
    t.key(KeyCode::Enter);
    assert_mark(&t.render(), "cache/", "+!");
    assert_eq!(t.app().selection.totals.nested, 1);
    t.chars("1 2"); // Unmark the root, keeping the search hit.
    assert_mark(&t.render(), "cache/", "-!");
    t.chars("4Uy2");
    assert_mark(&t.render(), "cache/", " !");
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

// Compare the same state across palettes, away from the optional Help artwork.
fn theme_text(t: &mut Harness) -> String {
    use sweep::tui::Theme;
    let original = t.app().theme;
    let expected = t.render();
    for theme in [Theme::Terminal, Theme::Mono, Theme::Midnight, Theme::Paper] {
        t.rt.app.theme = theme;
        assert_eq!(t.render(), expected, "{theme:?}");
    }
    t.rt.app.theme = original;
    expected
}

fn footer_keys(t: &mut Harness) -> String {
    let frame = t.render();
    let (w, h) = t.app().size;
    let keys = frame.lines().nth(h as usize - 1).unwrap();
    assert!(
        !keys.is_empty() && !keys.contains('…') && !keys.ends_with('·'),
        "{frame}"
    );
    assert!(sweep::tui::text::width(keys) <= w as usize);
    keys.to_owned()
}

#[test]
fn active_view_owns_the_bottom_row() {
    for (w, h) in [(40, 10), (80, 24), (120, 40)] {
        let mut t = ready(&fixture(), &["/r"], w, h);
        t.chars(" ");
        for view in '1'..='6' {
            t.key(KeyCode::Char(view));
            assert!(t.settle());
            if matches!(t.app().mode, Mode::Input { .. }) {
                t.key(KeyCode::Esc);
            }
            let original = footer_keys(&mut t);
            assert!(
                original.ends_with("q quit") && original.contains("? help"),
                "{view} {original}"
            );
            assert!(!original.contains("W Sweep"));
            t.chars("?");
            let help = footer_keys(&mut t);
            assert!(help.contains("↑↓ scroll") && help.ends_with("Esc close"));
            assert!(!help.contains("q quit") && !help.contains("? help"));
            t.key(KeyCode::Esc);
            assert_eq!(footer_keys(&mut t), original);
        }
        t.chars("2I");
        let details = footer_keys(&mut t);
        assert!(
            details.contains("↑↓ scroll")
                && details.contains(if w < 120 { "Esc close" } else { "Esc back" })
        );
        assert!(!details.contains("Space") && !details.contains("q quit"));
        t.key(KeyCode::Esc);
        assert!(footer_keys(&mut t).contains("q quit"));
        t.chars("f");
        let field = footer_keys(&mut t);
        assert!(field.contains("Enter close") && field.contains("Esc close"));
        assert!(t.render().contains("Minimum size"));
        t.key(KeyCode::Down);
        let field = footer_keys(&mut t);
        assert!(field.contains("Enter change") && !field.contains("Enter close"));

        for _ in 0..5 {
            t.key(KeyCode::Down);
        }

        assert!(t.render().contains("Unclassified only:"));
        t.key(KeyCode::Down);
        assert!(t.render().contains("Older than:"));
        assert!(footer_keys(&mut t).contains("Enter apply"));
        t.key(KeyCode::Esc);
        t.chars("4U");
        let keys = footer_keys(&mut t);
        assert!(keys.contains("y/Enter confirm") && keys.ends_with("n/Esc cancel"));
        assert!(!t.render().contains("y yes"));
        t.chars("q");
        assert_eq!(t.app().mode, Mode::Normal);
        assert!(t.app().exit.is_none());
    }
}

#[test]
fn narrow_inputs_keep_literal_text_and_the_caret() {
    let mut t = ready(&fixture(), &["/r"], 40, 10);
    let paste = format!("{}|W|q", "深".repeat(25));
    for keys in ["/", "3/", "t", "F", "2f", "7/", "f"] {
        t.chars(keys);
        t.send(Msg::Paste(paste.clone()));
        assert!(t.settle());
        let shown = theme_text(&mut t);
        assert!(shown.contains("|W|q▏"), "{keys}\n{shown}");
        let hints = footer_keys(&mut t);
        assert!(
            hints.contains("Esc") && !hints.contains("q quit") && !hints.contains("W Sweep"),
            "{keys}: {hints}"
        );
        assert!(t.app().exit.is_none());
        t.key(KeyCode::Esc);
    }
}

#[test]
fn review_controls_follow_the_visible_page_and_selection() {
    let mut t = ready(&review_fixture(), &["/r"], 120, 24);
    open_review(&mut t);
    let list = footer_keys(&mut t);
    assert!(list.contains("Enter") && list.contains("Space") && !list.contains("W Sweep"));
    assert!(!list.contains("x cancel") && !list.contains("p retry"));
    t.chars("D");
    let diagnostics = footer_keys(&mut t);
    assert!(diagnostics.contains("Enter observations") && !diagnostics.contains("Space"));
    t.key(KeyCode::Esc);
    t.chars("V");
    assert!(!footer_keys(&mut t).contains("L inspect"));
    t.key(KeyCode::Esc);
    t.chars(" ");
    assert!(t.settle());
    t.chars("V");
    let summary = footer_keys(&mut t);
    assert!(summary.contains("L inspect") && !summary.contains("x cancel"));
    t.chars("U");
    t.resize(40, 10);
    let frame = t.render();
    assert!(frame.contains("Nothing on disk changes."));
    let keys = footer_keys(&mut t);
    assert!(keys.contains("y/Enter confirm") && !keys.contains("inspect"));
    t.chars("n");
    assert!(footer_keys(&mut t).contains("L inspect"));
}

#[test]
fn narrow_help_scrolls_through_review_to_the_last_instruction_and_back() {
    let mut t = ready(&fixture(), &["/r"], 40, 10);
    t.chars("?");
    let first = theme_text(&mut t);
    t.key(KeyCode::PageDown);
    assert_ne!(first, theme_text(&mut t));
    t.key(KeyCode::PageUp);
    assert_eq!(first, theme_text(&mut t));
    assert!(first.contains("quit") && first.contains("Esc"), "{first}");
    let mut screens = String::new();
    let mut previous = first.clone();
    for _ in 0..400 {
        t.key(KeyCode::Down);
        let frame = t.render();
        if frame == previous {
            break;
        }
        screens.push_str(&frame);
        previous = frame;
    }
    assert!(previous.contains("Review stays read-only."), "{previous}");
    for phrase in [
        "potential Cargo",
        "V summary",
        "L inspect",
        "x cancel",
        "last Sweep report",
    ] {
        assert!(screens.contains(phrase), "{phrase}");
    }
    t.key(KeyCode::Up);
    assert_ne!(previous, t.render(), "no overscroll at the bottom");
    t.key(KeyCode::End);
    assert_eq!(previous, theme_text(&mut t));
    t.resize(120, 30);
    assert!(theme_text(&mut t).contains("Review stays read-only."));
    t.resize(40, 10);
    t.key(KeyCode::Home);
    assert_eq!(first, theme_text(&mut t));
    t.key(KeyCode::Esc);
    assert_eq!(t.app().mode, Mode::Normal);
}

#[test]
fn resize_down_to_too_small_and_back() {
    let fs = fixture();
    let mut t = ready(&fs, &["/r"], 120, 40);
    for (w, h) in [
        (80, 24),
        (40, 12),
        (39, 9),
        (36, 9),
        (20, 5),
        (1, 1),
        (200, 60),
        (120, 40),
    ] {
        t.resize(w, h);
        let s = t.render();
        if w == 36 {
            assert!(s.contains("40×10"), "{s}");
        }
        if w < 40 || h < 10 {
            assert!(s.contains("too small") || w < 20, "{w}x{h}:\n{s}");
            assert!(s.contains("q quits") || w < 8, "{w}x{h}:\n{s}");
        }
        t.key(KeyCode::Down);
        t.key(KeyCode::PageDown);
    }
}

#[test]
fn golden_screens() {
    for (w, h) in [(120u16, 40u16), (80, 24), (40, 12)] {
        let fs = fixture();
        let mut t = golden_ready(&fs, &["/r", "/r/cache", "/nope"], w, h);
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
    let generation = t.app().generation;
    t.send(Msg::Progress(sweep::tui::driver::ProgressEvent {
        generation,
        progress: scanner::Progress {
            phase: scanner::Phase::Finalizing,
            ..Default::default()
        },
    }));
    let finalizing = footer_keys(&mut t);
    assert!(finalizing.contains("q quit") && !finalizing.contains("stop"));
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
    assert!(footer_keys(&mut t).contains("r scan again"));
    t.send(Msg::Lost(sweep::tui::Component::Driver));
    assert!(!footer_keys(&mut t).contains("r scan again"));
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

// ------------------------------------------------ lifecycle and shutdown

/// Waits until a thread-exit receiver disconnects (the thread ended).
fn ended(exited: &crossbeam_channel::Receiver<()>) -> bool {
    matches!(
        exited.recv_timeout(WAIT),
        Err(crossbeam_channel::RecvTimeoutError::Disconnected)
    )
}

fn exits(t: &Harness) -> [crossbeam_channel::Receiver<()>; 2] {
    [t.rt.driver_exited().clone(), t.rt.queries_exited().clone()]
}

#[test]
fn replacement_discovery_finishes_before_a_cancelled_probe_returns() {
    use crossbeam_channel::bounded;
    use std::sync::atomic::{AtomicBool, Ordering};
    for interrupt in [true, false] {
        let (enter, entered) = bounded(1);
        let (release, gate) = bounded(0);
        let (finish, finished) = bounded(1);
        let first = AtomicBool::new(true);
        let mut e = env();
        e.probe = Arc::new(move |name, _, stopped| {
            if name != "go" {
                return None;
            }
            let path = if first.swap(false, Ordering::SeqCst) {
                enter.send(()).unwrap();
                gate.recv_timeout(WAIT).unwrap();
                finish.send(stopped()).unwrap();
                "/r/apps"
            } else {
                assert!(!stopped());
                "/r/cache"
            };
            Some(format!("/go\n/mod\n{path}"))
        });
        let mut cfg = config(&["/r"]);
        cfg.request.probe = true;
        let mut t = Harness::new(Engine::new(fixture(), 2), cfg, e, 120, 30);
        entered.recv_timeout(WAIT).unwrap();
        if interrupt {
            ctrl(&mut t, 'c');
            assert!(t.pump_until(WAIT, |a| matches!(a.phase, Phase::Failed(_))));
        }
        // A replacement also cancels the old generation without Ctrl+C.
        t.key(KeyCode::Char('r'));
        assert!(t.settle());
        let current = res(&t);
        release.send_timeout((), WAIT).unwrap();
        assert!(finished.recv_timeout(WAIT).unwrap());
        // A new query exercises the UI after the old callback returned.
        t.key(KeyCode::Char('6'));
        assert!(t.settle());
        assert_eq!(t.app().generation, 2);
        assert!(Arc::ptr_eq(&current, &res(&t)));
        let labels = &t.app().analysis().unwrap().classification;
        let tag = |path| labels.tag(&current, node(&t, path)).unwrap();
        assert_eq!(tag("/r/cache").unwrap().rule().id, "go.buildcache");
        assert!(tag("/r/apps").is_none());
    }
}

#[test]
fn discovery_fallbacks_follow_the_installed_scan() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use sweep::targets::{ConfigError, ConfigRead};

    for defaults in [false, true] {
        let fs = fixture();
        fs.mkdir_all("/home/u/.npm");
        let unread = Arc::new(AtomicBool::new(true));
        let active = unread.clone();
        let mut driver = env();
        driver.read_file = Arc::new(move |p, _| {
            if p.ends_with(".npmrc") && active.load(Ordering::SeqCst) {
                return Err(ConfigError::Inaccessible);
            }

            Ok(ConfigRead::absent())
        });
        let mut cfg = config(&["/r"]);

        if defaults {
            cfg.request.scope = Scope::Defaults;
        }

        let mut t = Harness::new(Engine::new(fs, 2), cfg, driver, 100, 24);
        assert!(t.settle());
        let screen = t.render();
        assert!(screen.contains("Target settings unread"), "{screen}");
        assert!(t.app().data.as_ref().unwrap().complete());
        t.chars("e");
        assert!(t.settle());
        assert!(t.render().contains("d target fallbacks"));
        t.chars("d");
        t.resize(40, 10);
        let screen = t.render();
        assert!(screen.contains("pkg.npm · inaccessible"), "{screen}");
        assert!(screen.contains("pkg.pnpm · inaccessible"), "{screen}");
        t.key(KeyCode::Esc);
        t.key(KeyCode::Esc);
        t.resize(100, 24);

        unread.store(false, Ordering::SeqCst);
        t.chars("r");
        assert!(t.settle());
        assert!(t.app().data.as_ref().unwrap().fallbacks().is_empty());
        t.chars("e");
        assert!(t.settle());
        assert!(!t.render().contains("d target fallbacks"));
    }
}

#[test]
fn dropping_the_runtime_during_discovery_cancels_it() {
    let fs = fixture();
    let (entered_tx, entered) = crossbeam_channel::bounded::<()>(16);
    let (release, release_rx) = crossbeam_channel::bounded::<()>(0);
    let mut e = env();
    // Discovery blocks inside an environment lookup (like a hung probe).
    e.getenv = Arc::new(move |_: &str| {
        let _ = entered_tx.try_send(());
        let _ = release_rx.recv();
        None
    });
    let mut cfg = config(&[]);
    cfg.request.scope = Scope::Defaults;
    let t = Harness::new(Engine::new(fs.clone(), 2), cfg, e, 100, 30);
    entered.recv_timeout(WAIT).expect("discovery started");
    let [driver, queries] = exits(&t);
    drop(t);
    assert!(ended(&driver), "the driver ends while discovery is blocked");
    assert!(ended(&queries));
    drop(release);
}

#[test]
fn dropping_the_runtime_during_a_blocked_scan_cancels_it() {
    let fs = fixture();
    let mut gate = fs.gate("/r/cache");
    let t = harness(&fs, &["/r"], 100, 30);
    gate.entered.recv_timeout(WAIT).unwrap();
    let [driver, queries] = exits(&t);
    drop(t);
    // The read stays blocked in the provider; nothing waits for it.
    assert!(ended(&driver));
    assert!(ended(&queries));
    gate.release();
}

#[test]
fn dropping_the_runtime_during_follow_up_work_aborts_it() {
    // After finalization the driver looks volumes up; that may block on a
    // hung mount. Dropping the runtime aborts the wait.
    let fs = fixture();
    fs.mkdir_all("/s");
    let (entered_tx, entered) = crossbeam_channel::bounded::<()>(16);
    let (release, release_rx) = crossbeam_channel::bounded::<()>(0);
    let mut e = env();
    let inner = e.volume_of.clone();
    e.volume_of = Arc::new(move |p: &Path| {
        let _ = entered_tx.try_send(());
        let _ = release_rx.recv();
        inner(p)
    });
    let mut t = Harness::new(Engine::new(fs, 1), config(&["/r", "/s"]), e, 100, 30);
    entered.recv_timeout(WAIT).expect("volume lookup started");
    assert!(t.pump_until(WAIT, |a| a.phase == Phase::Browsing));
    let [driver, _] = exits(&t);
    drop(t);
    assert!(ended(&driver));
    drop(release);
    // The last sender lives in the provider. Wait for the actual worker
    // to drop it, so a second call cannot race a negative assertion.
    assert!(
        ended(&entered),
        "another volume lookup started after shutdown"
    );
}

#[test]
fn dropping_the_runtime_during_a_query_cancels_it() {
    let fs = fixture();
    let (entered_tx, entered) = crossbeam_channel::bounded::<()>(16);
    let exec: sweep::tui::query::Exec = Arc::new(move |_q, cancelled| {
        let _ = entered_tx.try_send(());
        // A long query: it only stops when cancelled.
        while !cancelled() {
            std::thread::yield_now();
        }
        None
    });
    let queries = sweep::tui::query::QueryWorker::spawn_with(exec).unwrap();
    let rt = sweep::tui::Runtime::with_queries(
        Engine::new(fs.clone(), 2),
        config(&["/r"]),
        env(),
        std::time::Instant::now(),
        queries,
    )
    .unwrap();
    let mut t = Harness::with_runtime(rt, 100, 30);
    assert!(t.pump_until(WAIT, |a| a.phase == Phase::Browsing));
    t.key(KeyCode::Char('3')); // largest files: a query
    entered.recv_timeout(WAIT).expect("query running");
    let [_, queries] = exits(&t);
    drop(t);
    assert!(ended(&queries));
}

#[test]
fn shutdown_is_idempotent_and_late_messages_are_ignored() {
    let fs = fixture();
    let mut t = ready(&fs, &["/r"], 100, 30);
    let before = t.app().view;
    t.rt.shutdown();
    t.rt.shutdown();
    assert!(t.rt.closed());
    t.key(KeyCode::Char('q'));
    t.key(KeyCode::Tab);
    t.send(Msg::Signal);
    assert_eq!(t.app().exit, None, "no state change after shutdown");
    assert_eq!(t.app().view, before);
    let [driver, queries] = exits(&t);
    assert!(ended(&driver));
    assert!(ended(&queries));
}

#[test]
fn repeated_runtimes_leave_no_threads_behind() {
    let fs = fixture();
    let mut all = Vec::new();
    for i in 0..50 {
        let mut gate = (i % 2 == 0).then(|| fs.gate("/r/apps"));
        let t = harness(&fs, &["/r"], 100, 30);
        all.extend(exits(&t));
        drop(t);
        if let Some(g) = gate.as_mut() {
            g.release();
        }
    }
    for e in &all {
        assert!(ended(e));
    }
}

#[test]
fn a_stopped_driver_is_reported_once_and_never_spins() {
    let fs = fixture();
    let mut t = ready(&fs, &["/r"], 100, 30);
    t.rt.stop_driver_for_test();
    assert!(t.pump_until(WAIT, |a| a.scanner_lost));
    let no_input = crossbeam_channel::never();
    let signals = crossbeam_channel::never();
    for _ in 0..3 {
        assert!(
            matches!(
                t.rt.next(&no_input, &signals, Some(Duration::ZERO)),
                sweep::tui::Next::Timeout
            ),
            "a disconnected channel must not be selected again"
        );
    }
    assert_eq!(t.app().phase, Phase::Browsing, "the result stays browsable");
    t.key(KeyCode::Char('r'));
    assert!(
        t.app()
            .message
            .as_deref()
            .unwrap_or_default()
            .contains("unavailable")
    );
    assert!(!t.app().phase.scanning(), "no scan is pending forever");
}

#[test]
fn a_stopped_driver_before_any_result_is_a_failed_session() {
    let fs = fixture();
    let mut gate = fs.gate("/r/cache");
    let mut t = harness(&fs, &["/r"], 100, 30);
    gate.entered.recv_timeout(WAIT).unwrap();
    // The thread can only end after its generation: cancel it first.
    ctrl(&mut t, 'c');
    t.rt.stop_driver_for_test();
    gate.release();
    assert!(t.pump_until(WAIT, |a| a.scanner_lost || a.data.is_some()));
    // Either the partial result arrived first (browsing, degraded) or the
    // driver was lost before it: never a pending scan.
    assert!(t.pump_until(WAIT, |a| a.scanner_lost));
    assert!(!t.app().phase.scanning());
}

#[test]
fn a_stopped_query_thread_fails_pending_queries_and_never_spins() {
    let fs = fixture();
    let mut t = ready(&fs, &["/r"], 100, 30);
    t.rt.stop_queries_for_test();
    assert!(t.pump_until(WAIT, |a| a.queries_lost));
    t.key(KeyCode::Char('3'));
    assert!(
        t.app().files.list.pending.is_none(),
        "never pending forever"
    );
    let screen = t.render();
    assert!(screen.contains("stopped unexpectedly"), "{screen}");
    let no_input = crossbeam_channel::never();
    let signals = crossbeam_channel::never();
    assert!(matches!(
        t.rt.next(&no_input, &signals, Some(Duration::ZERO)),
        sweep::tui::Next::Timeout
    ));
}

#[test]
fn a_failing_query_is_shown_and_the_next_one_works() {
    let fs = fixture();
    let first = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let f = first.clone();
    let exec: sweep::tui::query::Exec = Arc::new(move |q, cancelled| {
        if matches!(q.spec, sweep::tui::query::Spec::Files(_))
            && f.swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            panic!("injected query failure");
        }
        sweep::tui::query::execute(q, cancelled)
    });
    let rt = sweep::tui::Runtime::with_queries(
        Engine::new(fs.clone(), 2),
        config(&["/r"]),
        env(),
        std::time::Instant::now(),
        sweep::tui::query::QueryWorker::spawn_with(exec).unwrap(),
    )
    .unwrap();
    let mut t = Harness::with_runtime(rt, 100, 30);
    assert!(t.pump_until(WAIT, |a| a.phase == Phase::Browsing));
    t.key(KeyCode::Char('3'));
    assert!(t.pump_until(WAIT, |a| a.files.list.error.is_some()));
    assert!(t.render().contains("query failed: injected query failure"));
    t.key(KeyCode::Char('s')); // another query
    assert!(t.pump_until(WAIT, |a| a.files.list.rows.is_some()));
    assert!(t.app().files.list.error.is_none());
}

#[test]
fn a_failing_classification_leaves_an_explorer_without_labels() {
    use sweep::tui::app::AnalysisState;
    let fs = fixture();
    let exec: sweep::tui::query::Exec = Arc::new(move |q, cancelled| {
        if matches!(q.spec, sweep::tui::query::Spec::Classify(_)) {
            panic!("injected classification failure");
        }
        sweep::tui::query::execute(q, cancelled)
    });
    let rt = sweep::tui::Runtime::with_queries(
        Engine::new(fs.clone(), 2),
        config(&["/r"]),
        env(),
        std::time::Instant::now(),
        sweep::tui::query::QueryWorker::spawn_with(exec).unwrap(),
    )
    .unwrap();
    let mut t = Harness::with_runtime(rt, 100, 30);
    assert!(t.pump_until(WAIT, |a| {
        a.data
            .as_ref()
            .is_some_and(|d| matches!(d.analysis, AnalysisState::Failed(_)))
    }));
    // Everything else keeps working; the failure is stated, not hidden.
    t.key(KeyCode::Char('2'));
    let screen = t.render();
    assert!(
        screen.contains("big.bin") || screen.contains("cache"),
        "{screen}"
    );
    t.key(KeyCode::Char('6'));
    assert!(
        t.render().contains("classification failed"),
        "{}",
        t.render()
    );
}

#[test]
fn a_recoverable_provider_panic_leaves_a_browsable_result() {
    let fs = fixture();
    fs.panic_on_open("/r/cache");
    let mut t = ready(&fs, &["/r"], 100, 30);
    let r = res(&t);
    let cache = r.node(node(&t, "/r/cache"));
    assert!(
        !cache.issues().is_empty(),
        "the panic is an error on the entry"
    );
    assert!(!r.complete());
    t.chars("e");
    assert!(t.settle());
    assert!(t.render().contains("1  Internal failure"));
    t.key(KeyCode::Enter);
    assert!(t.render().contains("internal: internal error"));
    t.key(KeyCode::Esc);
    t.key(KeyCode::Esc);
    t.key(KeyCode::Char('j'));
    t.key(KeyCode::Enter);
    assert!(t.render().contains("big.bin") || t.app().explorer.dir.is_some());
}

// ------------------------------------------- selection across rescans

use sweep::tui::reconcile::Reason;

/// Selects `paths`, applies `change`, rescans with `scope` (the same roots
/// when `None`) and returns the harness.
fn reselect(
    fs: &Arc<MemFs>,
    paths: &[&str],
    change: impl FnOnce(&MemFs),
    scope: Option<&str>,
) -> Harness {
    let mut t = ready(fs, &["/r"], 100, 30);
    for p in paths {
        let id = node(&t, p);
        t.rt.app.selection.set.insert(id);
    }
    change(fs);
    match scope {
        None => t.key(KeyCode::Char('r')),
        Some(dir) => {
            let id = node(&t, dir);
            t.rt.app.goto(id);
            t.key(KeyCode::Char('R'));
        }
    }
    assert!(matches!(t.app().mode, Mode::Confirm(_)));
    t.key(KeyCode::Char('y'));
    assert!(t.settle());
    t
}

fn kept(t: &Harness) -> Vec<String> {
    let r = res(t);
    let v = t
        .app()
        .selection
        .set
        .iter()
        .map(|id| String::from_utf8_lossy(&locate::path_of(&r, *id)).into_owned());
    let mut v: Vec<String> = v.collect();
    v.sort();
    v
}

fn dropped(t: &Harness) -> Vec<(String, Reason)> {
    t.app()
        .selection
        .dropped
        .iter()
        .map(|d| (String::from_utf8_lossy(&d.path).into_owned(), d.reason))
        .collect()
}

#[test]
fn unchanged_and_modified_in_place_entries_stay_selected() {
    let fs = fixture();
    let t = reselect(
        &fs,
        &["/r/apps/small.txt", "/r/cache", "/r/empty"],
        |fs| fs.modify("/r/apps/small.txt", 99_999),
        None,
    );
    assert_eq!(kept(&t), ["/r/apps/small.txt", "/r/cache", "/r/empty"]);
    assert!(dropped(&t).is_empty());
    assert!(t.app().message.is_none(), "{:?}", t.app().message);
}

#[test]
fn replaced_objects_lose_their_selection() {
    type Change = fn(&MemFs);
    let cases: [(&str, Change); 4] = [
        ("/r/apps/small.txt", |fs| {
            fs.replace_file("/r/apps/small.txt", 5)
        }),
        ("/r/empty", |fs| fs.replace_dir("/r/empty")),
        ("/r/apps/small.txt", |fs| {
            fs.replace_with_symlink("/r/apps/small.txt", "big.bin")
        }),
        ("/r/apps/small.txt", |fs| {
            fs.reuse_inode("/r/apps/small.txt", 7)
        }),
    ];
    for (path, change) in cases {
        let fs = fixture();
        let t = reselect(&fs, &[path], change, None);
        assert!(kept(&t).is_empty(), "{path}");
        assert_eq!(
            dropped(&t),
            [(path.to_string(), Reason::Replaced)],
            "{path}"
        );
        let msg = t.app().message.clone().unwrap_or_default();
        assert!(
            msg.contains("1 dropped: a different object at the path"),
            "{msg}"
        );
    }
}

#[test]
fn unverifiable_identity_is_not_preserved() {
    let fs = fixture();
    let t = reselect(
        &fs,
        &["/r/apps/small.txt"],
        |fs| {
            fs.fail_lstat("/r/apps/small.txt", libc::EACCES);
        },
        None,
    );
    assert_eq!(
        dropped(&t),
        [("/r/apps/small.txt".to_string(), Reason::Unverifiable)]
    );
    // A filesystem that reports no birth time: (dev, ino) alone is not
    // proof of sameness.
    let fs = fixture();
    fs.set_btime("/r/apps/small.txt", 0);
    let t = reselect(&fs, &["/r/apps/small.txt"], |_| {}, None);
    assert_eq!(
        dropped(&t),
        [("/r/apps/small.txt".to_string(), Reason::Unverifiable)]
    );
}

#[test]
fn renames_and_other_hard_links_are_never_followed() {
    let fs = fixture();
    let t = reselect(
        &fs,
        &["/r/apps/small.txt", "/r/cache/hl"],
        |fs| {
            fs.rename("/r/apps/small.txt", "/r/apps/renamed.txt");
            fs.remove("/r/cache/hl");
        },
        None,
    );
    assert!(kept(&t).is_empty(), "nothing transferred: {:?}", kept(&t));
    assert_eq!(
        dropped(&t),
        [
            ("/r/apps/small.txt".to_string(), Reason::Missing),
            ("/r/cache/hl".to_string(), Reason::Missing)
        ]
    );
}

#[test]
fn non_utf8_paths_are_carried_by_bytes() {
    let fs = fixture();
    fs.file_raw(b"/r/bad\xff.bin", 10, 4096);
    let mut t = ready(&fs, &["/r"], 100, 30);
    let id = locate::find(&res(&t), b"/r/bad\xff.bin").unwrap();
    t.rt.app.selection.set.insert(id);
    t.key(KeyCode::Char('r'));
    t.key(KeyCode::Char('y'));
    assert!(t.settle());
    let r = res(&t);
    let ids: Vec<_> = t.app().selection.set.iter().copied().collect();
    assert_eq!(ids.len(), 1);
    assert_eq!(locate::path_of(&r, ids[0]), b"/r/bad\xff.bin");
}

#[test]
fn partial_and_narrower_rescans_explain_what_was_dropped() {
    // The rescan cannot read /r/cache: its own identity is still known, the
    // files inside are unexamined.
    let fs = fixture();
    let t = reselect(
        &fs,
        &["/r/cache", "/r/cache/data"],
        |fs| {
            fs.fail_open("/r/cache", libc::EACCES);
        },
        None,
    );
    assert_eq!(kept(&t), ["/r/cache"]);
    assert_eq!(
        dropped(&t),
        [("/r/cache/data".to_string(), Reason::NotExamined)]
    );

    // Rescanning only /r/apps.
    let fs = fixture();
    let mut t = reselect(
        &fs,
        &["/r/apps/small.txt", "/r/cache/data"],
        |_| {},
        Some("/r/apps"),
    );
    assert_eq!(kept(&t), ["/r/apps/small.txt"]);
    assert_eq!(
        dropped(&t),
        [("/r/cache/data".to_string(), Reason::OutsideScope)]
    );
    let msg = t.app().message.clone().unwrap_or_default();
    assert!(
        msg.contains("1 kept · 1 dropped: outside the new scope"),
        "{msg}"
    );
    // D lists the dropped entries with their reasons.
    t.key(KeyCode::Char('4'));
    t.key(KeyCode::Char('D'));
    assert!(matches!(t.app().mode, Mode::Dropped { .. }));
    let screen = t.render();
    assert!(screen.contains("/r/cache/data"), "{screen}");
    assert!(footer_keys(&mut t).ends_with("Esc close"));
    assert!(screen.contains("outside the rescanned scope"), "{screen}");
    t.key(KeyCode::Esc);
    assert_eq!(t.app().mode, Mode::Normal);
}

/// The status line text of the last load.
fn message(t: &Harness) -> String {
    t.app().message.clone().unwrap_or_default()
}

#[test]
fn a_removed_root_is_missing_not_outside_the_scope() {
    // The selected root itself and a descendant: the requested root is
    // gone, so both are missing (not "outside the rescanned scope").
    let fs = fixture();
    let t = reselect(
        &fs,
        &["/r", "/r/apps/small.txt"],
        |fs| fs.remove("/r"),
        None,
    );
    assert!(kept(&t).is_empty());
    assert_eq!(
        dropped(&t),
        [
            ("/r".to_string(), Reason::Missing),
            ("/r/apps/small.txt".to_string(), Reason::Missing)
        ]
    );
    assert!(
        message(&t).contains("2 dropped: path gone"),
        "{}",
        message(&t)
    );
}

#[test]
fn an_inaccessible_root_is_not_examined() {
    let fs = fixture();
    let t = reselect(
        &fs,
        &["/r/apps/small.txt", "/r/cache"],
        |fs| {
            fs.fail_lstat("/r", libc::EACCES);
        },
        None,
    );
    assert!(kept(&t).is_empty());
    assert_eq!(
        dropped(&t),
        [
            ("/r/apps/small.txt".to_string(), Reason::NotExamined),
            ("/r/cache".to_string(), Reason::NotExamined)
        ]
    );
    let msg = message(&t);
    assert!(
        msg.contains("2 dropped: not examined by the rescan"),
        "{msg}"
    );
    assert!(!msg.contains("identity not established"), "{msg}");
}

#[test]
fn cancelling_a_rescan_before_resolution_retains_the_original_scope_and_selection() {
    let fs = fixture();
    fs.file("/s/sub/f", 10, 4096);
    let mut t = ready(&fs, &["/r", "/s"], 100, 30);
    for p in ["/r/apps/small.txt", "/s/sub/f", "/s"] {
        let id = node(&t, p);
        t.rt.app.selection.set.insert(id);
    }
    let original = res(&t);
    let selected = t.app().selection.set.clone();
    fs.remove("/r/apps/small.txt");
    let mut gate = fs.gate_resolve("/s");
    t.key(KeyCode::Char('r'));
    t.key(KeyCode::Char('y'));
    gate.entered.recv_timeout(WAIT).unwrap();
    ctrl(&mut t, 'c');
    assert!(t.pump_until(WAIT, |a| a.phase == Phase::Browsing));
    gate.release();
    assert!(Arc::ptr_eq(&res(&t), &original));
    assert_eq!(t.app().selection.set, selected);
    assert!(t.app().selection.dropped.is_empty());
    assert_eq!(
        t.app().request.scope,
        Scope::Paths(vec!["/r".into(), "/s".into()])
    );
}
#[test]
fn cancelling_a_rescan_mid_traversal_retains_the_original_result() {
    let fs = fixture();
    let mut t = ready(&fs, &["/r"], 100, 30);
    for p in ["/r/.hidden", "/r/cache/data", "/r/empty"] {
        let id = node(&t, p);
        t.rt.app.selection.set.insert(id);
    }
    let original = res(&t);
    let selected = t.app().selection.set.clone();
    fs.remove("/r/.hidden");
    let mut gate = fs.gate("/r/cache");
    t.key(KeyCode::Char('r'));
    t.key(KeyCode::Char('y'));
    gate.entered.recv_timeout(WAIT).unwrap();
    ctrl(&mut t, 'c');
    assert!(t.pump_until(WAIT, |a| a.phase == Phase::Browsing));
    gate.release();
    assert!(Arc::ptr_eq(&res(&t), &original));
    assert_eq!(t.app().selection.set, selected);
    assert!(t.app().selection.dropped.is_empty());
}

#[test]
fn dropped_entries_under_an_unavailable_root_are_listed_with_the_right_reason() {
    let fs = fixture();
    fs.file_raw(b"/r/bad\xff.bin", 10, 4096);
    let mut t = ready(&fs, &["/r"], 100, 30);
    let id = locate::find(&res(&t), b"/r/bad\xff.bin").unwrap();
    t.rt.app.selection.set.insert(id);
    fs.remove("/r");
    t.key(KeyCode::Char('r'));
    t.key(KeyCode::Char('y'));
    assert!(t.settle());
    let d = &t.app().selection.dropped;
    assert_eq!(d.len(), 1);
    assert_eq!(d[0].path, b"/r/bad\xff.bin");
    assert_eq!(d[0].reason, Reason::Missing);
    t.key(KeyCode::Char('4'));
    t.key(KeyCode::Char('D'));
    let screen = t.render();
    assert!(screen.contains("path no longer exists"), "{screen}");
    assert!(!screen.contains("outside the rescanned scope"), "{screen}");
}

// --------------------------------------------------------------- details

/// An entry whose details do not fit a small screen: long, wide-character
/// path and an error.
fn deep() -> Arc<MemFs> {
    let fs = Arc::new(MemFs::new());
    let dir = "/r/very-long-directory-name-that-will-not-fit/深い階層のディレクトリ名前";
    fs.mkdir_all(dir)
        .file(
            &format!("{dir}/ファイル名がとても長いファイル.bin"),
            4096,
            4096,
        )
        .mkdir_all("/r/denied");
    fs.fail_open("/r/denied", libc::EACCES);
    fs
}

#[test]
fn details_scroll_to_the_last_field_in_a_small_terminal() {
    let fs = deep();
    let mut t = golden_ready(
        &fs,
        &["/r/very-long-directory-name-that-will-not-fit"],
        40,
        12,
    );
    t.key(KeyCode::Enter); // into the wide-character directory
    t.key(KeyCode::Char('i'));
    assert_eq!(t.app().mode, Mode::Details);
    let top = t.render();
    golden("details-scroll-top-40x12", &top);
    assert!(top.contains("more"), "a hint that more follows:\n{top}");
    t.key(KeyCode::Char('G'));
    let end = t.render();
    golden("details-scroll-end-40x12", &end);
    assert!(
        end.contains("Created"),
        "the last field is reachable:\n{end}"
    );
    t.key(KeyCode::Char('g'));
    assert_eq!(t.app().details_scroll, 0);
    t.key(KeyCode::PageDown);
    assert!(t.app().details_scroll > 0);
    // Every screen line fits the terminal width (wide characters included).
    for l in end.lines() {
        assert!(unicode_width::UnicodeWidthStr::width(l) <= 40, "{l}");
    }
}

#[test]
fn details_panel_focus_scrolls_instead_of_moving() {
    let fs = deep();
    let mut t = golden_ready(&fs, &["/r"], 120, 14);
    let before = highlighted_path(&t);
    t.key(KeyCode::Char('I'));
    assert!(t.app().details && t.app().details_focus);
    t.key(KeyCode::Char('j'));
    assert_eq!(highlighted_path(&t), before, "j scrolls the focused panel");
    assert_eq!(t.app().details_scroll, 1);
    golden("details-panel-focused-120x14", &t.render());
    t.key(KeyCode::Esc);
    assert!(t.app().details && !t.app().details_focus);
    let listing = t.render();
    assert!(
        listing
            .lines()
            .nth(12)
            .unwrap()
            .ends_with("Details · ↑1 ↓13 more")
    );
    assert!(footer_keys(&mut t).contains("↑↓ move"));
    t.key(KeyCode::Char('j'));
    assert_ne!(highlighted_path(&t), before, "unfocused: j moves");
    assert_eq!(t.app().details_scroll, 0, "a new entry starts at the top");
}

fn check_first_tree_sort_focus(view: View) {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/a/f", 30, 30).file("/r/b/f", 20, 20);

    for cached in [true, false] {
        let mut t = golden_ready(&fs, &["/r"], 120, 14);

        if view == View::Search {
            t.chars("5/>1");
            t.key(KeyCode::Enter);
            assert!(t.settle());
        }

        // Warm up the shared table, then return to size order.
        if cached {
            t.chars("sss");
            assert!(t.settle());
            t.chars("sss");
            assert!(t.settle());
        }

        t.chars("ss");
        assert!(t.settle());
        t.chars("I");
        assert!(t.app().details_focus);
        let before = highlighted_path(&t);

        t.chars("s");
        assert!(t.settle());
        assert!(t.render().contains("tree modified ↓"));
        assert_eq!(highlighted_path(&t), before);

        t.key(KeyCode::Down);
        assert_eq!(highlighted_path(&t), before, "{view:?}, cached={cached}");
        assert!(t.app().details && t.app().details_focus);
        assert_eq!(t.app().details_scroll, 1);
    }
}

#[test]
fn explorer_keeps_details_on_first_tree_sort() {
    check_first_tree_sort_focus(View::Explorer);
}

#[test]
fn search_keeps_details_on_first_tree_sort() {
    check_first_tree_sort_focus(View::Search);
}

fn check_directory_scroll(t: &mut Harness, dir: &str, hidden: usize) {
    assert_eq!(highlighted_path(t), dir);
    t.key(KeyCode::End);
    let end = t.render();
    let status = end.lines().nth_back(1).unwrap();
    assert!(
        end.contains("Directory time Own modification time only.")
            && end.contains("Editing a nested file can")
            && end.contains("leave this unchanged.")
            && status.ends_with(&format!("↑{hidden}")),
        "{end}"
    );
    t.key(KeyCode::PageDown);
    assert_eq!(t.render(), end);

    t.key(KeyCode::Home);
    let top = t.render();
    let status = top.lines().nth_back(1).unwrap();
    assert!(
        top.contains("│Path") && status.ends_with(&format!("↓{hidden} more")),
        "{top}"
    );
    assert_eq!(t.app().details_scroll, 0);
    assert_eq!(highlighted_path(t), dir);
}

fn check_age_panel_end(view: View) {
    let mut t = golden_ready(&deep(), &["/r"], 120, 14);
    let dir = highlighted_path(&t);

    if view == View::Search {
        t.chars("5/very-long-directory");
        t.key(KeyCode::Enter);
        assert!(t.settle());
    }

    // The directory wraps to 22 lines in the panel. Eight fit without
    // the age row and seven with it.
    assert_eq!(t.app().view, view);
    t.chars("I");
    assert!(t.app().details_focus);
    assert_eq!(t.app().list_height(), 9);
    check_directory_scroll(&mut t, &dir, 14);
    t.key(KeyCode::Esc);

    t.chars("f");
    t.key(KeyCode::Up); // Newer than is the last field in both views.
    t.chars("1w");
    t.key(KeyCode::Enter);
    assert!(t.settle());
    t.chars("I");
    assert!(t.app().details_focus);
    assert!(t.render().contains("Age <1w"));
    assert_eq!(t.app().list_height(), 8);
    check_directory_scroll(&mut t, &dir, 15);
    t.key(KeyCode::PageDown);
    assert_eq!(t.app().details_scroll, 7);

    // The modal covers the summary and has ten text rows. Resizing at
    // the end must clamp to its last page without losing the entry.
    t.key(KeyCode::End);
    t.resize(119, 14);
    assert_eq!(t.app().mode, Mode::Details);
    assert_eq!(t.app().details_scroll, 8);
    t.key(KeyCode::Home);
    check_directory_scroll(&mut t, &dir, 8);
    t.resize(120, 14);
    assert!(t.app().details && t.app().details_focus);
    check_directory_scroll(&mut t, &dir, 15);

    t.key(KeyCode::Esc);
    t.chars("c");
    assert!(t.settle());
    t.chars("I");
    assert!(!t.render().contains("Age <1w"));
    assert_eq!(t.app().list_height(), 9);
    check_directory_scroll(&mut t, &dir, 14);
}

#[test]
fn explorer_age_panel_reaches_last_line() {
    check_age_panel_end(View::Explorer);
}

#[test]
fn search_age_panel_reaches_last_line() {
    check_age_panel_end(View::Search);
}

#[test]
fn details_list_every_error() {
    let fs = deep();
    let mut t = ready(&fs, &["/r"], 80, 24);
    let id = node(&t, "/r/denied");
    t.rt.app.goto(id);
    t.key(KeyCode::Char('i'));
    t.key(KeyCode::Char('G'));
    let screen = t.render();
    assert!(screen.contains("Error"), "{screen}");
    assert!(screen.contains("open"), "{screen}");
}

#[test]
fn details_scroll_survives_resizing_between_modal_and_panel() {
    let fs = deep();
    let mut t = ready(
        &fs,
        &["/r/very-long-directory-name-that-will-not-fit"],
        60,
        12,
    );
    t.key(KeyCode::Enter);
    t.key(KeyCode::Char('i'));
    t.key(KeyCode::Char('j'));
    t.key(KeyCode::Char('j'));
    let s = t.app().details_scroll;
    assert!(s > 0);
    t.resize(130, 12);
    assert!(t.app().details && t.app().details_focus);
    assert!(t.app().details_scroll <= s);
    t.resize(60, 12);
    assert_eq!(t.app().mode, Mode::Details);
    t.render();
}

#[test]
fn skipped_entries_are_not_shown_as_measured() {
    let fs = fixture();
    let mut cfg = config(&["/r"]);
    cfg.request.exclude = Exclude::new(&["cache".to_string()]).unwrap();
    let mut t = Harness::new(Engine::new(fs.clone(), 2), cfg, env(), 80, 24);
    assert!(t.settle());
    let id = node(&t, "/r/cache");
    let f = sweep::tui::views::details::fields(t.app(), id);
    assert!(
        f.iter()
            .any(|(k, v)| *k == "Size" && v.contains("not measured")),
        "{f:?}"
    );
    assert!(!f.iter().any(|(k, _)| *k == "Allocated"), "{f:?}");
}

// ------------------------------------------------------- classification

/// A Rust project with its build output, a Node project with `node_modules`,
/// a lone `target` (no project marker) and unrelated data.
fn dev() -> Arc<MemFs> {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/app/Cargo.toml", 100, 4096)
        .file("/r/app/src/main.rs", 100, 4096)
        .file("/r/app/target/CACHEDIR.TAG", 10, 4096)
        .file("/r/app/target/debug/app", 2_000_000, 2_000_000)
        .file("/r/web/package.json", 100, 4096)
        .file("/r/web/node_modules/dep/index.js", 500_000, 500_000)
        .file("/r/lone/target/x", 300_000, 300_000)
        .file("/r/notes/readme.txt", 700_000, 700_000);
    fs
}

fn classified(fs: &Arc<MemFs>, w: u16, h: u16) -> Harness {
    let t = ready(fs, &["/r"], w, h);
    assert!(t.app().analysis().is_some(), "classification is ready");
    t
}

/// Rows currently listed in the explorer, as paths.
fn listed(t: &Harness) -> Vec<String> {
    let r = res(t);
    t.app()
        .explorer
        .listing
        .as_ref()
        .map(|l| {
            l.rows
                .iter()
                .map(|id| String::from_utf8(locate::path_of(&r, *id)).unwrap())
                .collect()
        })
        .unwrap_or_default()
}

fn open_filter_field(t: &mut Harness, field: usize) {
    t.key(KeyCode::Char('f'));
    for _ in 0..field {
        t.key(KeyCode::Down);
    }
}

#[test]
fn labels_and_details_show_their_evidence() {
    use sweep::classify::{Confidence, Ecosystem};
    let fs = dev();
    let mut t = classified(&fs, 120, 30);
    let an = t.app().analysis().unwrap().clone();
    let target = node(&t, "/r/app/target");
    let r = res(&t);
    let tag = an.classification.tag(&r, target).unwrap().expect("a label");
    assert_eq!(tag.rule().ecosystem, Ecosystem::Rust);
    assert_ne!(tag.confidence, Confidence::Ambiguous);
    let f = sweep::tui::views::details::fields(t.app(), target);
    let label = f.iter().find(|(k, _)| *k == "Label").expect("label field");
    assert!(label.1.to_lowercase().contains("rust"), "{f:?}");
    // The lone `target` has no project marker: it is not labelled Rust as
    // recognized; whatever it gets is weaker, never silently "Recognized".
    let lone = node(&t, "/r/lone/target");
    if let Some(tag) = an.classification.tag(&r, lone).unwrap() {
        assert_ne!(tag.confidence, Confidence::Recognized);
    }
    // Plain data stays unlabelled and says so.
    let notes = node(&t, "/r/notes/readme.txt");
    assert!(an.classification.tag(&r, notes).unwrap().is_none());
    let f = sweep::tui::views::details::fields(t.app(), notes);
    let label = f.iter().find(|(k, _)| *k == "Label").expect("label field");
    assert!(label.1.starts_with("none"), "{f:?}");

    // The listing of /r/app shows the label column.
    t.key(KeyCode::Enter);
    assert_eq!(t.app().explorer.dir, Some(node(&t, "/r/app")));
    let screen = t.render();
    assert!(screen.contains("Label"), "{screen}");
    assert!(screen.to_lowercase().contains("rust"), "{screen}");
}

#[test]
fn label_filters_narrow_the_listing_without_touching_totals() {
    use sweep::classify::Ecosystem;
    let fs = dev();
    let mut t = classified(&fs, 120, 30); // a single root opens in the explorer
    let all = listed(&t);
    assert!(all.len() >= 3, "{all:?}");
    let total = res(&t).totals().allocated;

    // Ecosystem: Rust only.
    open_filter_field(&mut t, 4);
    for _ in 0..Ecosystem::ALL.len() {
        if t.app().filter.ecosystem == Some(Ecosystem::Rust) {
            break;
        }
        t.key(KeyCode::Char(' '));
    }
    assert_eq!(t.app().filter.ecosystem, Some(Ecosystem::Rust));
    t.key(KeyCode::Esc);
    assert!(t.settle());
    assert_eq!(listed(&t), vec!["/r/app".to_string()]);
    assert_eq!(res(&t).totals().allocated, total, "totals never change");

    // Unclassified only: the lone target and notes, never the labelled app.
    t.key(KeyCode::Char('c'));
    open_filter_field(&mut t, 6);
    t.key(KeyCode::Char(' '));
    t.key(KeyCode::Esc);
    assert!(t.settle());
    let rows = listed(&t);
    assert!(rows.contains(&"/r/notes".to_string()), "{rows:?}");
    assert!(!rows.contains(&"/r/app".to_string()), "{rows:?}");
    t.key(KeyCode::Char('c'));
    assert_eq!(listed(&t), all);
}

#[test]
fn artifacts_view_groups_roots_goto_and_selection() {
    use sweep::tui::app::{ArtMode, ArtRow};
    let fs = dev();
    let mut t = classified(&fs, 120, 30);
    t.key(KeyCode::Char('6'));
    assert_eq!(t.app().view, View::Artifacts);
    assert_eq!(t.app().artifacts.mode, ArtMode::Groups);
    let screen = t.render();
    assert!(screen.contains("Storage by ecosystem"), "{screen}");
    assert!(screen.contains("unclassified"), "{screen}");
    golden("artifacts-groups-120x30", &screen);

    // Group rows plus the unclassified row sum to the scan total.
    let an = t.app().analysis().unwrap().clone();
    let sum: u64 = an
        .summary
        .groups(sweep::classify::GroupBy::Ecosystem)
        .iter()
        .map(|g| g.exclusive.allocated)
        .sum::<u64>()
        + an.summary.unclassified().allocated;
    assert_eq!(sum, res(&t).totals().allocated);

    // Enter on the Rust group lists its roots; Enter on a root goes there.
    let rust = t
        .app()
        .artifacts
        .rows
        .iter()
        .position(|r| matches!(r, ArtRow::Group(i) if t.app().artifacts.groups[*i].label == "Rust"))
        .expect("a Rust group");
    for _ in 0..rust {
        t.key(KeyCode::Down);
    }
    t.key(KeyCode::Enter);
    assert_eq!(t.app().artifacts.mode, ArtMode::Roots);
    let screen = t.render();
    assert!(screen.contains("/r/app/target"), "{screen}");
    golden("artifacts-roots-120x30", &screen);
    t.key(KeyCode::Char(' ')); // select the root
    assert_eq!(t.app().selection.set.len(), 1);
    assert!(t.app().selection.set.contains(&node(&t, "/r/app/target")));
    t.key(KeyCode::Up);
    t.key(KeyCode::Enter); // go to the original location
    assert_eq!(t.app().view, View::Explorer);
    assert_eq!(highlighted_path(&t), "/r/app/target");

    // Esc in roots goes back to the groups.
    t.key(KeyCode::Char('6'));
    t.key(KeyCode::Esc);
    assert_eq!(t.app().artifacts.mode, ArtMode::Groups);
}

#[test]
fn artifacts_view_unclassified_mode_names_where_storage_sits() {
    use sweep::tui::app::ArtMode;
    let fs = dev();
    let mut t = classified(&fs, 100, 24);
    t.key(KeyCode::Char('6'));
    t.key(KeyCode::Char('u'));
    assert_eq!(t.app().artifacts.mode, ArtMode::Unclassified);
    let screen = t.render();
    assert!(
        screen.contains("Where unclassified storage sits"),
        "{screen}"
    );
    assert!(screen.contains("/r/notes"), "{screen}");
    golden("artifacts-unclassified-100x24", &screen);
    t.key(KeyCode::Char('u'));
    assert_eq!(t.app().artifacts.mode, ArtMode::Groups);
    // Grouping can be cycled.
    let by = t.app().artifacts.group_by;
    t.key(KeyCode::Char('g'));
    assert_ne!(t.app().artifacts.group_by, by);
    t.render();
}

#[test]
fn a_rescan_invalidates_the_classification_and_stale_results_are_ignored() {
    use sweep::tui::app::AnalysisState;
    let fs = dev();
    let mut t = classified(&fs, 100, 30);
    let old = t.app().analysis().unwrap().clone();
    fs.remove("/r/web");
    t.key(KeyCode::Char('r'));
    assert!(
        t.app().data.as_ref().is_some_and(|d| d.analysis.pending()) || t.app().phase.scanning(),
        "the analysis never outlives its scan"
    );
    assert!(t.settle());
    let new = t.app().analysis().expect("classified again").clone();
    assert!(!Arc::ptr_eq(&old, &new));
    let r = res(&t);
    assert!(locate::find(&r, b"/r/web").is_none());
    assert!(
        new.classification
            .tag(&r, node(&t, "/r/app/target"))
            .unwrap()
            .is_some()
    );
    assert!(matches!(
        t.app().data.as_ref().unwrap().analysis,
        AnalysisState::Ready(_)
    ));
    t.key(KeyCode::Char('6'));
    let screen = t.render();
    assert!(!screen.contains("node_modules"), "{screen}");
}

#[test]
fn dropping_the_runtime_during_a_blocked_classification_cancels_it() {
    let fs = dev();
    let (entered_tx, entered) = crossbeam_channel::bounded::<()>(16);
    let exec: sweep::tui::query::Exec = Arc::new(move |q, cancelled| {
        if matches!(q.spec, sweep::tui::query::Spec::Classify(_)) {
            let _ = entered_tx.try_send(());
            while !cancelled() {
                std::thread::yield_now();
            }
            return None;
        }
        sweep::tui::query::execute(q, cancelled)
    });
    let rt = sweep::tui::Runtime::with_queries(
        Engine::new(fs.clone(), 2),
        config(&["/r"]),
        env(),
        std::time::Instant::now(),
        sweep::tui::query::QueryWorker::spawn_with(exec).unwrap(),
    )
    .unwrap();
    let mut t = Harness::with_runtime(rt, 100, 30);
    // The explorer works while the classification is pending.
    assert!(t.pump_until(WAIT, |a| a.phase == Phase::Browsing));
    entered.recv_timeout(WAIT).expect("classification running");
    t.key(KeyCode::Char('6'));
    assert!(t.render().contains("classifying"), "{}", t.render());
    t.key(KeyCode::Char('2'));
    t.render();
    let [_, queries] = exits(&t);
    drop(t);
    assert!(ended(&queries));
}

#[test]
fn artifacts_and_labels_do_no_filesystem_io_and_render_in_small_terminals() {
    let fs = dev();
    let mut t = classified(&fs, 120, 40);
    let opened = fs.opened().len();
    for (w, h) in [(120u16, 40u16), (80, 24), (40, 12), (20, 6)] {
        t.resize(w, h);
        for k in [
            KeyCode::Char('6'),
            KeyCode::Down,
            KeyCode::Enter,
            KeyCode::Char(' '),
            KeyCode::Esc,
            KeyCode::Char('u'),
            KeyCode::Char('u'),
            KeyCode::Char('g'),
            KeyCode::Char('2'),
            KeyCode::Char('f'),
            KeyCode::Esc,
            KeyCode::Char('i'),
            KeyCode::Esc,
        ] {
            t.key(k);
            let screen = t.render();
            for line in screen.lines() {
                assert!(
                    unicode_width::UnicodeWidthStr::width(line) <= w as usize,
                    "{w}x{h}: {line:?}"
                );
            }
            assert!(screen.lines().count() <= h as usize);
        }
    }
    assert_eq!(fs.opened().len(), opened, "navigation reads nothing");
}

#[test]
fn hostile_names_are_safe_in_the_artifacts_view() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/app/Cargo.toml", 100, 4096)
        .file("/r/app/target/CACHEDIR.TAG", 10, 4096)
        .file("/r/\u{202e}evil/Cargo.toml", 1, 4096)
        .file("/r/\u{202e}evil/target/f", 7_000, 7_000)
        .file("/r/\u{1b}[2Jdir/Cargo.toml", 1, 4096)
        .file("/r/\u{1b}[2Jdir/target/f", 6_000, 6_000)
        .mkdir_all("/r/app/target/debug");
    fs.file_raw(b"/r/app/target/debug/\xff\xfe\x1b[2Jraw", 5_000, 5_000);
    for (w, h) in [(120, 30), (60, 14), (40, 12)] {
        let mut t = classified(&fs, w, h);
        t.key(KeyCode::Char('6'));
        for _ in 0..3 {
            t.key(KeyCode::Enter);
            let screen = t.render();
            assert!(!screen.contains('\x1b'), "{screen}");
            assert!(!screen.contains('\u{202e}'), "{screen}");
            t.key(KeyCode::Esc);
        }
        t.key(KeyCode::Char('u'));
        let screen = t.render();
        assert!(!screen.contains('\x1b') && !screen.contains('\u{202e}'));
    }
}

/// Confidence groups are entry-oriented: the recognized build directory's
/// own entry is recognized, the entries inheriting its label are inferred.
/// The inferred group's drill-down lists that directory as the provider of
/// its bytes (with its own, different confidence), and navigation reaches
/// the entry. A rescan rebuilds the rows from the new analysis.
#[test]
fn confidence_groups_drill_down_to_their_providers() {
    use sweep::classify::{Confidence, GroupBy, GroupKey};
    use sweep::tui::app::{ArtMode, ArtRow};
    let fs = dev();
    let mut t = classified(&fs, 140, 30);
    t.key(KeyCode::Char('6'));
    while t.app().artifacts.group_by != GroupBy::Confidence {
        t.key(KeyCode::Char('g'));
    }
    let inferred = t
        .app()
        .artifacts
        .rows
        .iter()
        .position(|r| {
            matches!(r, ArtRow::Group(i)
                if t.app().artifacts.groups[*i].id == GroupKey::Confidence(Confidence::Inferred))
        })
        .expect("an inferred group");
    let g = match t.app().artifacts.rows[inferred] {
        ArtRow::Group(i) => t.app().artifacts.groups[i].clone(),
        _ => unreachable!(),
    };
    assert!(g.exclusive.allocated >= 2_000_000);
    for _ in 0..inferred {
        t.key(KeyCode::Down);
    }
    t.key(KeyCode::Enter);
    assert_eq!(t.app().artifacts.mode, ArtMode::Roots);
    let a = &t.app().artifacts;
    assert_eq!(a.rows.len() as u64, g.contributors);
    let total: u64 = a.attributed.iter().map(|x| x.allocated).sum();
    assert_eq!(
        total, g.exclusive.allocated,
        "rows reconcile with the group"
    );
    // The largest provider is the recognized build directory.
    let an = t.app().analysis().unwrap().clone();
    let ArtRow::Root(first) = a.rows[0] else {
        panic!("{:?}", a.rows[0])
    };
    let r = &an.summary.artifacts()[first as usize];
    assert_eq!(r.node, node(&t, "/r/app/target"));
    assert_eq!(r.confidence, Confidence::Recognized);
    assert!(a.attributed[0].allocated >= 2_000_000);
    let screen = t.render();
    assert!(screen.contains("attributed at inferred"), "{screen}");
    assert!(screen.contains("recognized"), "{screen}");
    t.key(KeyCode::Enter);
    assert_eq!(t.app().view, View::Explorer);
    assert_eq!(highlighted_path(&t), "/r/app/target");

    // Rescan with less build output: the drill-down is rebuilt from the new
    // analysis, never from the stale one.
    t.key(KeyCode::Char('6'));
    assert_eq!(t.app().artifacts.mode, ArtMode::Roots);
    fs.remove("/r/app/target/debug/app");
    t.key(KeyCode::Char('r'));
    assert!(t.settle());
    let an2 = t.app().analysis().expect("reclassified").clone();
    assert!(!Arc::ptr_eq(&an, &an2));
    let a = &t.app().artifacts;
    assert_eq!(a.rows.len(), a.attributed.len());
    for (row, at) in a.rows.iter().zip(&a.attributed) {
        let ArtRow::Root(i) = row else { continue };
        let r = &an2.summary.artifacts()[*i as usize];
        assert_eq!(
            r.attributed_to(GroupKey::Confidence(Confidence::Inferred)),
            *at
        );
    }
    assert!(a.attributed.iter().all(|x| x.allocated < 2_000_000));
}

// ------------------------------------------- narrow scans and requested roots

fn claude_home_fs() -> Arc<MemFs> {
    let fs = Arc::new(MemFs::new());
    fs.file("/home/u/.claude/projects/p1/session.jsonl", 40_000, 40_960)
        .file("/home/u/.claude/history.jsonl", 100, 4096);
    fs
}

fn detail(t: &Harness, path: &str, key: &str) -> String {
    sweep::tui::views::details::fields(t.app(), node(t, path))
        .into_iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v)
        .unwrap_or_default()
}

/// The explorer reads the same evidence as the report: a redundant covered
/// root does not weaken it, and a label that is only context says so.
#[test]
fn explorer_labels_follow_evidence_not_requested_roots() {
    let fs = claude_home_fs();
    for roots in [
        vec!["/home/u/.claude"],
        vec!["/home/u/.claude", "/home/u/.claude/projects"],
        vec!["/home/u/.claude/projects", "/home/u/.claude"],
    ] {
        let t = ready(&fs, &roots, 120, 30);
        assert!(t.app().analysis().is_some());
        let p = "/home/u/.claude/projects";
        assert_eq!(detail(&t, p, "Confidence"), "recognized", "{roots:?}");
        let prov = detail(&t, p, "Provenance");
        assert!(!prov.contains("outside the scan"), "{roots:?}: {prov}");
    }
    // A scan rooted at the file itself: context, only the file's bytes.
    let f = "/home/u/.claude/projects/p1/session.jsonl";
    let t = ready(&fs, &[f], 120, 30);
    assert!(t.app().analysis().is_some());
    assert_eq!(detail(&t, f, "Label"), "Claude Code session transcripts");
    assert_eq!(detail(&t, f, "Confidence"), "inferred");
    assert!(
        detail(&t, f, "Provenance")
            .contains("inside a registered location that lies outside the scan"),
        "{}",
        detail(&t, f, "Provenance")
    );
    assert_eq!(res(&t).totals().allocated, 40_960);
}

#[test]
fn live_review_supersession_and_history() {
    use sweep::tui::live::{Event, Inspect, Update};
    let fs = review_fixture();
    let mut t = ready(&fs, &["/r"], 120, 30);
    let (enter, entered) = crossbeam_channel::bounded(2);
    let (release, gate) = crossbeam_channel::bounded(2);
    t.rt.set_inspector(Inspect(Arc::new(move |req, stop, progress| {
        progress(sweep::qualify::Progress::Processes);
        enter.send(req.clone()).unwrap();
        gate.recv().unwrap();
        if stop() {
            return Err("obsolete fixture response".into());
        }
        Err("fixture inspection failed".into())
    })));
    t.resize(40, 10);
    open_review(&mut t);
    t.key(KeyCode::Char('A'));
    assert!(t.settle());
    t.key(KeyCode::Char('V'));
    let screen = t.render();
    assert!(
        screen.lines().last().unwrap().contains("L inspect") && !screen.contains("x cancel"),
        "{screen}"
    );
    assert!(entered.try_recv().is_err());
    t.key(KeyCode::Char('L'));
    let first = entered.recv_timeout(WAIT).unwrap();
    assert!(t.pump_until(WAIT, |a| a.review.live_status.as_deref()
        == Some("Inspecting process resources")));
    t.resize(120, 30);
    golden("review-live-progress-120x30", &t.render());
    assert!(footer_keys(&mut t).contains("x cancel"));
    for _ in 0..30 {
        t.key(KeyCode::Char('L'));
    }
    assert!(entered.try_recv().is_err());
    t.send(Msg::Live(Event {
        binding: first.binding().clone(),
        update: Update::Progress(sweep::qualify::Progress::Finished),
    }));
    assert_ne!(
        t.app().review.live_status.as_deref(),
        Some("Finishing inspection")
    );
    release.send(()).unwrap();
    let last = entered.recv_timeout(WAIT).unwrap();
    assert_ne!(last.binding(), first.binding());
    t.resize(40, 10);
    t.key(KeyCode::Char('x'));
    assert!(t.app().review.cancelling_live);
    t.resize(120, 30);
    release.send(()).unwrap();
    assert!(t.pump_until(WAIT, |a| a.review.active_live.is_none()));
    assert!(
        t.app()
            .review
            .live_report
            .as_ref()
            .unwrap()
            .units()
            .iter()
            .all(|u| u.outcome == sweep::qualify::Outcome::Cancelled)
    );
    golden(
        "review-live-cancelled-120x30",
        &t.render()
            .lines()
            .map(|line| {
                if line.contains("live observations ·") {
                    line.split("observations ·").next().unwrap().to_owned()
                        + "observations · [interval]"
                } else {
                    line.to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
    );
    assert_eq!(t.app().review.selected(), 2);
}

/// LINUX.3: a live report names each holder only as far as it was
/// established: a pinned process with its own platform's start time, a lock
/// holder that could not be pinned without any start, and a lock that names
/// no process at all.
#[test]
fn live_uses_show_start_times_only_for_pinned_processes() {
    use sweep::qualify::process::{Holder, Start, Use};
    use sweep::qualify::*;
    use sweep::storage::AllocId;
    use sweep::tui::live::Inspect;
    struct Observers;
    impl FileObserver for Observers {
        fn mounts(&self) -> Result<Mounts, i32> {
            Ok(Mounts::from([("/".into(), MountKey::stack(vec![22]))]))
        }
        fn directory(
            &self,
            _: &std::path::Path,
            _: &[(PathBuf, AllocId)],
            _: Option<usize>,
            _: bool,
            _: &dyn Fn() -> bool,
        ) -> Result<Directory, Reason> {
            Err(Reason::Unreadable(13))
        }
    }
    impl ProcessObserver for Observers {
        fn observe(
            &self,
            index: &Index,
            _: &dyn Fn() -> bool,
            found: &mut dyn FnMut(usize, ResourceUse),
        ) -> Coverage {
            let (&object, owners) = index.iter().next().unwrap();
            for (holder, usage) in [
                (
                    Holder::Pinned {
                        pid: 41,
                        start: Start::BootTicks(873_412),
                    },
                    Use::ReadDescriptor,
                ),
                (Holder::Unpinned { pid: 42 }, Use::LockAssociation),
                (Holder::Unnamed, Use::LockAssociation),
            ] {
                found(
                    owners[0],
                    ResourceUse {
                        holder,
                        object,
                        usage,
                    },
                );
            }
            Coverage {
                listed: 2,
                identified: 2,
                ..Default::default()
            }
        }
    }
    let fs = review_fixture();
    let mut t = ready(&fs, &["/r"], 140, 60);
    t.rt.set_inspector(Inspect(Arc::new(|r, stop, progress| {
        Ok(r.inspect(&Observers, &Observers, stop, progress))
    })));
    open_review(&mut t);
    t.key(KeyCode::Char('A'));
    assert!(t.settle());
    t.key(KeyCode::Char('V'));
    t.key(KeyCode::Char('L'));
    assert!(t.pump_until(WAIT, |a| a.review.live_report.is_some()));
    let screen = t.render();
    for expected in [
        "PID 41 started 873412 clock ticks after boot · read-only descriptor",
        "PID 42 not pinned (may have exited or been reused) · file lock listed, identity incomplete",
        "no holding process named · file lock listed, identity incomplete",
    ] {
        assert!(screen.contains(expected), "{expected}: {screen}");
    }
    // No start time, real or placeholder, for a holder that was not pinned.
    assert!(!screen.contains("PID -1"), "{screen}");
    assert!(!screen.contains("started 0."), "{screen}");
    assert_eq!(screen.matches(" started ").count(), 1, "{screen}");
}

#[test]
fn live_outcomes_are_revision_bound_across_edits_and_rescans() {
    use sweep::qualify::*;
    use sweep::storage::AllocId;
    use sweep::tui::live::{Event, Inspect, Update};
    struct Observers(std::sync::atomic::AtomicUsize);
    impl FileObserver for Observers {
        fn mounts(&self) -> Result<Mounts, i32> {
            Ok(Mounts::from([
                ("/".into(), MountKey::fsid([1, 1])),
                ("/r/a/target/cache".into(), MountKey::fsid([1, 1])),
                ("/r/a/target/other".into(), MountKey::fsid([1, 1])),
            ]))
        }
        fn directory(
            &self,
            _: &std::path::Path,
            _: &[(PathBuf, AllocId)],
            _: Option<usize>,
            _: bool,
            _: &dyn Fn() -> bool,
        ) -> Result<Directory, Reason> {
            if self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 0 {
                Err(Reason::Replaced)
            } else {
                Err(Reason::Unreadable(13))
            }
        }
    }
    impl ProcessObserver for Observers {
        fn observe(
            &self,
            _: &Index,
            _: &dyn Fn() -> bool,
            _: &mut dyn FnMut(usize, ResourceUse),
        ) -> Coverage {
            Coverage {
                unavailable: true,
                ..Default::default()
            }
        }
    }
    let fs = review_fixture();
    let mut t = ready(&fs, &["/r"], 120, 30);
    t.rt.set_inspector(Inspect(Arc::new(|r, stop, progress| {
        let o = Observers(Default::default());
        Ok(r.inspect(&o, &o, stop, progress))
    })));
    open_review(&mut t);
    t.key(KeyCode::Char('A'));
    assert!(t.settle());
    t.key(KeyCode::Char('V'));
    t.key(KeyCode::Char('L'));
    assert!(t.pump_until(WAIT, |a| a.review.live_report.is_some()));
    let report = t.app().review.live_report.clone().unwrap();
    assert_eq!(report.units().len(), 2);
    assert_eq!(report.units()[0].outcome, Outcome::Blocked);
    assert_eq!(report.units()[1].outcome, Outcome::Insufficient);
    let snapshot = |screen: String| {
        screen
            .lines()
            .map(|line| {
                if line.contains("live observations ·") {
                    line.split("observations ·").next().unwrap().to_owned()
                        + "observations · [interval]"
                } else {
                    line.to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let findings = t.render();
    for expected in [
        "initial mount table",
        "final mount table",
        "1 more omitted",
        "live-identity-revalidated · unsatisfied",
        "no-filesystem-boundary · unsatisfied",
        "new scan and plan required",
    ] {
        assert!(findings.contains(expected), "{expected}: {findings}");
    }
    golden("review-live-findings-120x30", &snapshot(findings));
    t.key(KeyCode::Esc);
    t.key(KeyCode::Char('7'));
    assert!(t.settle());
    t.key(KeyCode::Char(' '));
    assert!(t.settle());
    assert!(t.app().review.historical);
    t.key(KeyCode::Char('V'));
    golden("review-live-historical-120x30", &snapshot(t.render()));
    let mut gate = fs.gate("/r/a");
    t.key(KeyCode::Char('r'));
    t.key(KeyCode::Char('y'));
    gate.entered.recv_timeout(WAIT).unwrap();
    ctrl(&mut t, 'c');
    gate.release();
    assert!(t.settle());
    assert!(t.app().review.historical);
    assert_eq!(t.app().review.selected(), 1);
    t.key(KeyCode::Char('r'));
    t.key(KeyCode::Char('y'));
    assert!(t.settle());
    t.send(Msg::Live(Event {
        binding: report.binding().clone(),
        update: Update::Complete(report),
    }));
    assert!(t.app().review.live_report.is_none());
    assert_eq!(t.app().review.selected(), 0);
}

fn review_fixture() -> Arc<MemFs> {
    let fs = Arc::new(MemFs::new());
    for p in ["a", "b", "blocked"] {
        fs.file(&format!("/r/{p}/Cargo.toml"), 1, 0).file(
            &format!("/r/{p}/target/CACHEDIR.TAG"),
            0,
            0,
        );
    }
    fs.file("/r/a/target/independent", 4000, 4096)
        .file("/r/b/target/independent", 3000, 3072)
        .file("/r/a/target/shared", 2000, 2048)
        .link("/r/a/target/shared", "/r/b/target/shared")
        .mkdir_all("/r/blocked/target/denied");
    fs.fail_open("/r/blocked/target/denied", libc::EACCES);
    fs
}
fn open_review(t: &mut Harness) {
    t.key(KeyCode::Char('7'));
    assert!(t.settle(), "{:?}", t.app().review);
}

// Check only the list cells. The details panel may repeat the focused path.
fn review_candidate_rows(screen: &str, width: usize) -> Vec<&str> {
    screen
        .lines()
        .filter(|line| {
            line.trim_start_matches([' ', '*'])
                .starts_with("potential ")
        })
        .map(|line| {
            let row = line.split('│').next().unwrap().trim_end();
            assert!(sweep::tui::text::width(row) <= width, "{row}");
            row
        })
        .collect()
}

// Visible rows share one layout: `needle` appears in every row or none,
// and starts at the same display column wherever it appears.
fn assert_aligned(rows: &[&str], needle: &str) {
    let columns: Vec<Option<usize>> = rows
        .iter()
        .map(|row| row.find(needle).map(|i| sweep::tui::text::width(&row[..i])))
        .collect();
    assert!(
        columns.windows(2).all(|pair| pair[0] == pair[1]),
        "{needle:?} is not aligned: {rows:#?}"
    );
}

#[test]
fn review_candidate_paths_survive_resize_and_details_with_an_unknown_bound() {
    let fs = Arc::new(MemFs::new());
    for project in ["alpha", "bravo"] {
        fs.file(&format!("/r/{project}/Cargo.toml"), 1, 0).file(
            &format!("/r/{project}/target/CACHEDIR.TAG"),
            0,
            0,
        );
    }
    fs.file("/r/alpha/target/unknown", 10, 10)
        .set_nlink("/r/alpha/target/unknown", 2);
    let mut t = ready(&fs, &["/r"], 94, 30);
    open_review(&mut t);
    t.key(KeyCode::Down);
    t.key(KeyCode::Char(' '));
    assert!(t.settle());
    let review = &t.app().review;
    let cursor = review.cursor;
    let focused = review.candidate().unwrap().id().clone();
    let selection = review.selection.clone();
    let revision = review.revision;
    let check = |t: &mut Harness, width| {
        let screen = theme_text(t);
        let rows = review_candidate_rows(&screen, width);
        assert_eq!(rows.len(), 2, "{screen}");
        assert!(
            rows[0].starts_with("  potential") && rows[0].split_whitespace().nth(1) == Some("10")
        );
        assert!(
            rows[1].starts_with("* potential") && rows[1].split_whitespace().nth(2) == Some("0")
        );
        assert!(rows[0].ends_with("alpha/target"), "{width}: {rows:?}");
        assert!(rows[1].ends_with("bravo/target"), "{width}: {rows:?}");
        for needle in ["cargo-build-output", "file allocation estimate", "/r/"] {
            assert_aligned(&rows, needle);
        }
        if width >= 94 {
            assert!(
                rows[0].contains("file allocation estimate bound unknown"),
                "{width}: {rows:?}"
            );
            assert!(
                rows[1].contains("file allocation estimate up to 0 B"),
                "{width}: {rows:?}"
            );
        }
        let r = &t.app().review;
        assert_eq!(r.cursor, cursor);
        assert_eq!(r.candidate().unwrap().id(), &focused);
        assert_eq!(r.selection, selection);
        assert_eq!(r.revision, revision);
    };
    for width in [94, 95, 100, 110, 120, 94, 120] {
        t.resize(width, 30);
        check(&mut t, usize::from(width));
    }
    t.key(KeyCode::Enter);
    assert!(t.render().contains("Review details"));
    check(&mut t, 74);
    t.key(KeyCode::Esc); // Return focus to the list with the panel still open.
    check(&mut t, 74);
    t.key(KeyCode::Esc); // Close the panel.
    check(&mut t, 120);
    t.key(KeyCode::Up);
    t.key(KeyCode::Enter);
    let details = t.app().review.detail_cache.concat();
    assert!(details.contains("Path: /r/alpha/target"), "{details}");
    assert!(
        details.contains("bound unknown (0 B eligible observed)"),
        "{details}"
    );
}

#[test]
fn review_candidate_paths_keep_wide_escaped_project_suffixes() {
    let fs = Arc::new(MemFs::new());
    let prefix = "shared/".repeat(20);
    for project in ["海\n東", "海\n西"] {
        let root = format!("/r/{prefix}{project}");
        fs.file(&format!("{root}/Cargo.toml"), 1, 0).file(
            &format!("{root}/target/CACHEDIR.TAG"),
            0,
            0,
        );
    }
    let mut t = ready(&fs, &["/r"], 95, 30);
    open_review(&mut t);
    for width in [95, 40, 120] {
        t.resize(width, 30);
        let screen = theme_text(&mut t);
        let rows = review_candidate_rows(&screen, usize::from(width));
        assert_eq!(rows.len(), 2, "{screen}");
        for (row, project) in rows.iter().zip(["海\\n東", "海\\n西"]) {
            assert!(
                row.contains('…') && row.ends_with(&format!("{project}/target\"")),
                "{row}"
            );
        }
        assert_aligned(&rows, "…");
    }
}

#[test]
fn review_candidate_unavailable_estimate_is_distinct_from_zero() {
    let mut t = ready(&review_fixture(), &["/r"], 120, 30);
    open_review(&mut t);
    t.chars("vv");
    assert!(t.settle());
    let screen = theme_text(&mut t);
    let row = screen
        .lines()
        .find(|line| line.starts_with("  blocked "))
        .unwrap();
    assert!(row.contains("≥ 0 B"), "{row}");
    assert!(
        row.contains("file allocation estimate unavailable"),
        "{row}"
    );
    assert!(row.ends_with("blocked/target"), "{row}");
}

#[test]
fn t6_01_to_03_review_is_lazy_reused_and_preserves_explorer_state() {
    use sweep::tui::review::Preparation;
    let fs = review_fixture();
    let mut t = ready(&fs, &["/r"], 120, 30);
    assert_eq!(t.app().review.preparation, Preparation::NotPrepared);
    let opened = fs.opened().len();
    let position = highlighted_path(&t);
    t.key(KeyCode::Char(' '));
    assert!(t.settle());
    let ordinary = t.app().selection.set.clone();
    open_review(&mut t);
    let id = t.app().review.plan.as_ref().unwrap().0.identity();
    t.key(KeyCode::Char(' '));
    assert!(t.settle());
    assert_eq!(t.app().review.selected(), 1);
    t.key(KeyCode::Esc);
    assert_eq!(t.app().view, View::Explorer);
    assert_eq!(t.app().selection.set, ordinary);
    assert_ne!(highlighted_path(&t), position); // ordinary Space advanced
    open_review(&mut t);
    assert_eq!(t.app().review.plan.as_ref().unwrap().0.identity(), id);
    assert_eq!(t.app().review.selected(), 1);
    assert_eq!(
        fs.opened().len(),
        opened,
        "review performs no filesystem reads"
    );
}
#[test]
fn t6_07_to_15_authoritative_selection_filters_bulk_and_hard_links() {
    use sweep::tui::review::{Category, Page};
    let fs = review_fixture();
    let mut t = ready(&fs, &["/r"], 120, 30);
    open_review(&mut t);
    assert_eq!(
        t.app().review.plan.as_ref().unwrap().0.counts().potential,
        2
    );
    t.key(KeyCode::Char(' '));
    assert!(t.settle());
    let one = t.app().review.accounting.as_ref().unwrap().totals;
    assert_eq!(one.estimate.eligible_observed_bytes, 4096);
    t.key(KeyCode::Char('/'));
    t.chars("/b/");
    t.key(KeyCode::Enter);
    assert!(t.settle());
    assert_eq!(t.app().review.presented_rows().unwrap().hidden_selected, 1);
    t.key(KeyCode::Char('A'));
    assert!(t.settle());
    let r = &t.app().review;
    let a = r.accounting.as_ref().unwrap();
    assert_eq!(
        a.totals,
        r.selection
            .as_ref()
            .unwrap()
            .totals(&r.plan.as_ref().unwrap().0, &|| false)
            .unwrap()
    );
    assert_eq!(a.totals.units, 2);
    assert_eq!(a.totals.estimate.eligible_observed_bytes, 9216);
    t.key(KeyCode::Char('c'));
    t.key(KeyCode::Char('v'));
    assert!(t.settle());
    assert_eq!(t.app().review.spec.category, Category::Selected);
    t.key(KeyCode::Char('-'));
    assert!(t.settle());
    assert_eq!(t.app().review.selected(), 1);
    t.key(KeyCode::Char('v'));
    assert!(t.settle());
    assert_eq!(t.app().review.spec.category, Category::Blocked);
    t.key(KeyCode::Char(' '));
    assert_eq!(t.app().review.selected(), 1);
    assert!(t.app().message.as_ref().unwrap().contains("only potential"));
    t.key(KeyCode::Char('V'));
    assert_eq!(t.app().review.page, Page::Summary);
    let text = t.app().review.summary_cache.join("\n");
    assert!(text.contains("no filesystem mutation occurred"));
    assert!(text.contains("live-identity-revalidated"));
    t.key(KeyCode::Esc);
    t.key(KeyCode::Char('U'));
    t.key(KeyCode::Char('y'));
    assert!(t.settle());
    assert_eq!(t.app().review.selected(), 0);
}
#[test]
fn t6_18_19_rescans_clear_review_only_when_a_new_result_is_installed() {
    use sweep::tui::review::Preparation;
    let fs = review_fixture();
    let mut t = ready(&fs, &["/r"], 100, 25);
    open_review(&mut t);
    t.key(KeyCode::Char('A'));
    assert!(t.settle());
    let original = res(&t);
    let plan = t.app().review.plan.as_ref().unwrap().0.identity();
    let mut gate = fs.gate("/r/a");
    t.key(KeyCode::Char('r'));
    assert!(t.app().selection.set.is_empty());
    assert!(matches!(t.app().mode, Mode::Confirm(Confirm::Rescan(_))));
    assert_eq!(t.app().generation, 1);
    t.key(KeyCode::Char('y'));
    gate.entered.recv_timeout(WAIT).unwrap();
    ctrl(&mut t, 'c');
    assert!(t.pump_until(WAIT, |a| a.phase == Phase::Browsing));
    gate.release();
    assert!(t.settle());
    assert!(Arc::ptr_eq(&res(&t), &original));
    assert_eq!(t.app().review.selected(), 2);
    assert_eq!(t.app().review.plan.as_ref().unwrap().0.identity(), plan);
    t.key(KeyCode::Char('r'));
    t.key(KeyCode::Char('y'));
    assert!(t.settle());
    assert_ne!(res(&t).identity(), original.identity());
    assert_eq!(t.app().review.preparation, Preparation::Stale);
    assert!(t.app().review.plan.is_none());
    assert_eq!(t.app().review.selected(), 0);
    t.key(KeyCode::Char('p'));
    assert!(t.settle());
    assert_eq!(t.app().review.preparation, Preparation::Available);
    assert_ne!(t.app().review.plan.as_ref().unwrap().0.identity(), plan);
}
#[test]
fn t6b_leaving_review_after_a_rescan_to_an_empty_listing_restores_navigation() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/cache/entry", 512, 512);
    let mut t = ready(&fs, &["/r"], 80, 20);
    t.key(KeyCode::Enter);
    assert_eq!(highlighted_path(&t), "/r/cache/entry");
    t.key(KeyCode::Char('i'));
    assert_eq!(t.app().mode, Mode::Details);
    assert!(t.render().contains("┌ Details "));
    let original = res(&t);
    t.key(KeyCode::Char('p'));
    assert!(t.settle());
    assert_eq!(t.app().view, View::Review);

    fs.remove("/r/cache/entry");
    t.key(KeyCode::Char('r'));
    assert!(t.settle());
    assert_ne!(res(&t).identity(), original.identity());
    t.key(KeyCode::Esc);
    assert_eq!(t.app().view, View::Explorer);
    assert_eq!(t.app().list_len(), 0);
    assert!(t.app().highlighted().is_none());
    assert!(!t.render().contains("┌ Details "));
    assert_eq!(t.app().mode, Mode::Normal);
    assert!(!t.app().details && !t.app().details_focus);

    t.key(KeyCode::Left);
    assert_eq!(highlighted_path(&t), "/r/cache");
}

#[test]
fn t6b_a_fallback_highlight_does_not_restore_the_removed_entry_details() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/a-entry", 200, 200)
        .file("/r/z-fallback", 100, 100);
    let mut t = ready(&fs, &["/r"], 80, 20);
    assert_eq!(highlighted_path(&t), "/r/a-entry");
    let old_id = t.app().highlighted();
    t.key(KeyCode::Char('i'));
    t.key(KeyCode::Char('p'));
    assert!(t.settle());

    fs.remove("/r/a-entry");
    t.key(KeyCode::Char('r'));
    assert!(t.settle());
    t.key(KeyCode::Esc);
    assert_eq!(highlighted_path(&t), "/r/z-fallback");
    assert_eq!(
        t.app().highlighted(),
        old_id,
        "the new scan reused the node id"
    );
    assert_eq!(t.app().mode, Mode::Normal);
    assert!(!t.app().details && !t.app().details_focus);
    assert!(!t.render().contains("┌ Details "));
}

#[test]
fn t6b_a_retained_highlight_restores_details_at_the_current_terminal_size() {
    let fs = Arc::new(MemFs::new());
    let entry = "/r/this-entry-has-a-long-name-for-a-scrollable-details-panel";
    fs.file(entry, 200, 200);
    let mut t = ready(&fs, &["/r"], 80, 10);
    let old_id = t.app().highlighted();
    t.key(KeyCode::Char('i'));
    t.key(KeyCode::Char('G'));
    let scroll = t.app().details_scroll;
    assert!(scroll > 0);
    t.key(KeyCode::Char('p'));
    assert!(t.settle());
    t.key(KeyCode::Esc);
    assert_eq!(t.app().mode, Mode::Details);
    assert_eq!(t.app().details_scroll, scroll);

    t.key(KeyCode::Char('p'));
    t.resize(120, 10);
    t.key(KeyCode::Esc);
    assert_eq!(t.app().mode, Mode::Normal);
    assert!(t.app().details && t.app().details_focus);
    assert!(t.app().details_scroll <= scroll);
    assert!(t.render().lines().last().unwrap().contains("Esc back"));

    t.key(KeyCode::Char('p'));
    fs.file("/r/a-smaller-entry", 100, 100);
    t.key(KeyCode::Char('r'));
    assert!(t.settle());
    t.resize(80, 10);
    t.key(KeyCode::Esc);
    assert_eq!(highlighted_path(&t), entry);
    assert_ne!(t.app().highlighted(), old_id);
    assert_eq!(t.app().mode, Mode::Details);
    assert_eq!(t.app().details_scroll, 0);
    assert!(t.render().contains("┌ Details "));

    t.key(KeyCode::Char('p'));
    assert!(t.settle());
    t.resize(39, 9);
    t.key(KeyCode::Esc);
    assert_eq!(t.app().mode, Mode::Normal);
    t.resize(80, 10);
    assert!(!t.render().contains("┌ Details "));
}

#[test]
fn t6b_a_delayed_files_result_does_not_reopen_details() {
    use sweep::tui::{
        Runtime,
        query::{self, QueryWorker, Spec},
    };
    let (entered, rx) = crossbeam_channel::bounded(1);
    let (release, wait) = crossbeam_channel::bounded(0);
    let worker = QueryWorker::spawn_with(Arc::new(move |q, stop| {
        if q.generation == 2 && matches!(q.spec, Spec::Files(_)) {
            entered.send(()).unwrap();
            wait.recv().ok()?;
        }
        query::execute(q, stop)
    }))
    .unwrap();
    let fs = fixture();
    let rt = Runtime::with_queries(
        Engine::new(fs, 2),
        config(&["/r"]),
        env(),
        std::time::Instant::now(),
        worker,
    )
    .unwrap();
    let mut t = Harness::with_runtime(rt, 120, 24);
    assert!(t.settle());
    t.key(KeyCode::Char('3'));
    assert!(t.settle());
    let entry = highlighted_path(&t);
    t.key(KeyCode::Char('I'));
    assert!(t.app().details && t.app().details_focus);
    t.key(KeyCode::Char('p'));
    assert!(t.settle());

    t.key(KeyCode::Char('r'));
    assert!(t.settle());
    t.resize(80, 20);
    t.key(KeyCode::Esc);
    rx.recv_timeout(WAIT).unwrap();
    assert_eq!(t.app().view, View::Files);
    assert!(t.app().files.list.pending.is_some());
    assert!(t.app().highlighted().is_none());
    assert_eq!(t.app().mode, Mode::Normal);
    assert!(!t.app().details && !t.app().details_focus);

    release.send(()).unwrap();
    assert!(t.settle());
    assert_eq!(highlighted_path(&t), entry);
    assert_eq!(t.app().mode, Mode::Normal);
    assert!(!t.app().details && !t.app().details_focus);
    t.resize(120, 24);
    assert!(!t.render().contains("Details"));
    t.key(KeyCode::Char('I'));
    assert!(t.render().lines().last().unwrap().contains("Esc back"));
}

#[test]
fn t6_23_to_28_diagnostics_summary_and_small_terminal_rendering() {
    let fs = review_fixture();
    let mut t = ready(&fs, &["/r"], 120, 30);
    open_review(&mut t);
    let diagnostics = t
        .app()
        .review
        .plan
        .as_ref()
        .unwrap()
        .0
        .diagnostic_summaries()
        .to_vec();
    golden("review-120x30", &t.render());
    t.key(KeyCode::Char('/'));
    t.chars("no-matches");
    t.key(KeyCode::Enter);
    assert!(t.settle());
    assert_eq!(
        t.app()
            .review
            .plan
            .as_ref()
            .unwrap()
            .0
            .diagnostic_summaries(),
        diagnostics
    );
    t.key(KeyCode::Char('D'));
    golden("review-diagnostics-120x30", &t.render());
    t.key(KeyCode::Enter);
    assert!(t.settle());
    assert!(t.app().review.spec.diagnostic.is_some());
    t.key(KeyCode::Char('c'));
    assert!(t.settle());
    t.key(KeyCode::Enter);
    t.resize(40, 10);
    assert!(t.render().contains("READ-ONLY REVIEW"));
    t.key(KeyCode::Char('G'));
    assert!(t.app().review.scroll > 0);
    golden("review-details-40x10", &t.render());
    t.resize(120, 30);
    assert!(t.render().contains("Review details"));
}
#[test]
fn t6_05_06_cancel_retry_failure_and_no_duplicate_preparation() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use sweep::tui::{
        Runtime,
        query::{self, QueryKind, QueryWorker},
        review::Preparation,
    };
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let (entered, rx) = crossbeam_channel::bounded(1);
    let (release, wait) = crossbeam_channel::bounded(0);
    let worker = QueryWorker::spawn_with(Arc::new(move |q, stop| {
        if q.spec.kind() == QueryKind::PreparePlan {
            let n = count.fetch_add(1, Ordering::SeqCst);
            if n == 0 {
                entered.send(()).unwrap();
                wait.recv().unwrap();
            }
            if n == 1 {
                return Some(query::Output::Failed(query::QueryFailure {
                    kind: QueryKind::PreparePlan,
                    message: "injected failure".into(),
                }));
            }
        }
        query::execute(q, stop)
    }))
    .unwrap();
    let fs = review_fixture();
    let rt = Runtime::with_queries(
        Engine::new(fs, 2),
        config(&["/r"]),
        env(),
        std::time::Instant::now(),
        worker,
    )
    .unwrap();
    let mut t = Harness::with_runtime(rt, 100, 24);
    assert!(t.settle());
    t.key(KeyCode::Char('7'));
    rx.recv_timeout(WAIT).unwrap();
    t.key(KeyCode::Char('7'));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(footer_keys(&mut t).contains("x cancel"));
    t.key(KeyCode::Char('x'));
    assert_eq!(t.app().review.preparation, Preparation::Cancelled);
    assert!(footer_keys(&mut t).contains("p retry"));
    release.send(()).unwrap();
    t.key(KeyCode::Esc);
    assert_eq!(t.app().view, View::Explorer);
    t.key(KeyCode::Char('7'));
    assert!(t.settle());
    assert!(matches!(t.app().review.preparation, Preparation::Failed(_)));
    t.key(KeyCode::Char('p'));
    assert!(t.settle());
    assert_eq!(t.app().review.preparation, Preparation::Available);
}

#[test]
fn t6_16_17_20_rapid_changes_reject_obsolete_accounting_and_handles() {
    use sweep::tui::{
        Runtime,
        query::{self, Answer, QueryWorker, Spec},
    };
    let (entered, rx) = crossbeam_channel::bounded(1);
    let (release, wait) = crossbeam_channel::bounded(0);
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let executed = calls.clone();
    let worker = QueryWorker::spawn_with(Arc::new(move |q, stop| {
        if matches!(q.spec, Spec::ReviewAccounting(_)) {
            executed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        let output = query::execute(q, stop);
        if let Spec::ReviewAccounting(r) = &q.spec
            && r.revision == 2
        {
            entered
                .send(Answer {
                    id: q.id,
                    generation: q.generation,
                    output: output.clone().unwrap(),
                })
                .unwrap();
            wait.recv().unwrap();
        }
        output
    }))
    .unwrap();
    let fs = review_fixture();
    let rt = Runtime::with_queries(
        Engine::new(fs.clone(), 2),
        config(&["/r"]),
        env(),
        std::time::Instant::now(),
        worker,
    )
    .unwrap();
    let mut t = Harness::with_runtime(rt, 100, 24);
    assert!(t.settle());
    open_review(&mut t);
    let old_handle = t.app().review.candidate().unwrap().id().clone();
    t.key(KeyCode::Char(' '));
    let stale = rx.recv_timeout(WAIT).unwrap();
    assert!(t.app().review.accounting.is_none());
    t.key(KeyCode::Char(' '));
    for _ in 0..100 {
        t.key(KeyCode::Char(' '));
        t.key(KeyCode::Char(' '));
    }
    t.key(KeyCode::Down);
    t.key(KeyCode::Char(' '));
    let newest = t.app().review.accounting_pending.unwrap();
    t.send(Msg::Answer(stale.clone()));
    assert!(t.app().review.accounting.is_none());
    t.send(Msg::Answer(Answer {
        id: newest,
        ..stale
    }));
    assert!(
        t.app().review.accounting.is_none(),
        "revision checked independently of request id"
    );
    release.send(()).unwrap();
    assert!(t.settle());
    assert_eq!(
        t.app()
            .review
            .accounting
            .as_ref()
            .unwrap()
            .totals
            .estimate
            .eligible_observed_bytes,
        3072
    );
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        3,
        "initial, cancelled, latest only; pending calculations coalesce"
    );
    t.key(KeyCode::Char('r'));
    t.key(KeyCode::Char('y'));
    assert!(t.settle());
    t.key(KeyCode::Char('p'));
    assert!(t.settle());
    let r = &mut t.rt.app.review;
    let p = r.plan.as_ref().unwrap();
    assert!(
        r.selection
            .as_mut()
            .unwrap()
            .select(&p.0, &old_handle)
            .is_err()
    );
}
#[test]
fn t6_19_failed_rescan_and_completion_racing_with_cancel_preserve_review() {
    use sweep::tui::driver::ProgressEvent;
    let fs = review_fixture();
    let mut t = ready(&fs, &["/r"], 100, 10);
    let inspected = highlighted_path(&t);
    t.key(KeyCode::Char('i'));
    t.key(KeyCode::Char('G'));
    let scroll = t.app().details_scroll;
    assert!(scroll > 0);
    t.key(KeyCode::Char('p'));
    assert!(t.settle());
    t.key(KeyCode::Char('A'));
    assert!(t.settle());
    let original = res(&t);
    let identity = t.app().review.plan.as_ref().unwrap().0.identity();
    let mut gate = fs.gate("/r/a");
    t.key(KeyCode::Char('r'));
    t.key(KeyCode::Char('y'));
    gate.entered.recv_timeout(WAIT).unwrap();
    let generation = t.app().generation;
    t.send(Msg::Progress(ProgressEvent {
        generation,
        progress: sweep::scanner::Progress {
            phase: sweep::scanner::Phase::Finalizing,
            ..Default::default()
        },
    }));
    ctrl(&mut t, 'c');
    // Even a fully finalized result arriving after the user's cancellation
    // intent cannot replace the authoritative snapshot.
    t.send(Msg::Driver(DriverEvent::Finished {
        generation,
        result: original.clone(),
        labels: Arc::new(Vec::new()),
        locations: Default::default(),
    }));
    // A duplicate late completion of this cancelled generation remains
    // rejected after the first discarded result was handled.
    t.send(Msg::Driver(DriverEvent::Finished {
        generation,
        result: original.clone(),
        labels: Arc::new(Vec::new()),
        locations: Default::default(),
    }));
    gate.release();
    assert_eq!(t.app().review.selected(), 2);
    assert_eq!(t.app().review.plan.as_ref().unwrap().0.identity(), identity);
    assert!(Arc::ptr_eq(&res(&t), &original));
    t.key(KeyCode::Esc);
    assert_eq!(t.app().mode, Mode::Details);
    assert_eq!(highlighted_path(&t), inspected);
    assert_eq!(t.app().details_scroll, scroll);
    t.key(KeyCode::Char('p'));
    t.key(KeyCode::Char('r'));
    t.key(KeyCode::Char('y'));
    let generation = t.app().generation;
    t.send(Msg::Driver(DriverEvent::Failed {
        generation,
        message: "injected rescan failure".into(),
        interrupted: false,
    }));
    assert!(Arc::ptr_eq(&res(&t), &original));
    assert!(t.render().contains("Rescan failed"));
    assert_eq!(
        t.app().request.scope,
        t.app().data.as_ref().unwrap().request.scope
    );
    assert_eq!(t.app().review.selected(), 2);
    t.key(KeyCode::Esc);
    assert_eq!(t.app().mode, Mode::Details);
    assert_eq!(highlighted_path(&t), inspected);
    assert_eq!(t.app().details_scroll, scroll);
}
#[test]
fn t6_09_descendant_and_details_entry_never_select_an_enclosing_unit() {
    let fs = review_fixture();
    let mut t = ready(&fs, &["/r/a/target"], 100, 24);
    t.key(KeyCode::Char(' '));
    assert!(t.settle());
    let ordinary = t.app().selection.set.clone();
    t.key(KeyCode::Char('i'));
    assert_eq!(t.app().mode, Mode::Details);
    t.key(KeyCode::Char('p'));
    assert!(t.settle());
    assert_eq!(t.app().view, View::Review);
    assert_eq!(t.app().review.selected(), 0);
    assert_eq!(t.app().selection.set, ordinary);
    assert!(
        t.app()
            .review
            .plan
            .as_ref()
            .unwrap()
            .0
            .candidates()
            .iter()
            .all(|c| c.status() != sweep::plan::Status::Potential)
    );
    t.key(KeyCode::Esc);
    assert_eq!(t.app().mode, Mode::Details);
}
#[test]
fn t6_25_26_28_empty_diagnostic_and_hostile_reviews() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/plain", 0, 0);
    let mut t = ready(&fs, &["/r"], 40, 10);
    open_review(&mut t);
    assert_eq!(t.app().review.len(), 0);
    assert!(t.render().contains("READ-ONLY"));
    let fs = review_fixture();
    fs.mkdir_all_raw(b"/r/\xff\x1b[2J/target");
    fs.file_raw(b"/r/\xff\x1b[2J/Cargo.toml", 1, 0).file_raw(
        b"/r/\xff\x1b[2J/target/CACHEDIR.TAG",
        0,
        0,
    );
    let mut t = ready(&fs, &["/r"], 120, 30);
    open_review(&mut t);
    assert!(t.render().contains("\\xff\\x1b[2J"));
    t.key(KeyCode::Char('I'));
    let all = t.app().review.detail_cache.join("\n");
    assert!(all.contains("not-evaluated"));
    assert!(
        all.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .contains("not implementation or authorization")
    );
    t.resize(40, 10);
    for line in t.render().lines() {
        assert!(unicode_width::UnicodeWidthStr::width(line) <= 40);
    }
    t.key(KeyCode::Esc);
    t.key(KeyCode::Char('/'));
    t.send(Msg::Paste("q\nr\x1b[2J".into()));
    assert!(t.app().exit.is_none());
    assert_eq!(t.app().generation, 1);
}

#[test]
fn t6_29_shutdown_cancels_review_work_and_releases_the_scan() {
    use sweep::tui::{
        Runtime,
        query::{self, QueryKind, QueryWorker},
    };
    let (entered, rx) = crossbeam_channel::bounded(1);
    let (release, wait) = crossbeam_channel::bounded(0);
    let worker = QueryWorker::spawn_with(Arc::new(move |q, stop| {
        if q.spec.kind() == QueryKind::PreparePlan {
            entered.send(()).unwrap();
            wait.recv().unwrap();
            assert!(stop());
        }
        query::execute(q, stop)
    }))
    .unwrap();
    let fs = review_fixture();
    let rt = Runtime::with_queries(
        Engine::new(fs, 2),
        config(&["/r"]),
        env(),
        std::time::Instant::now(),
        worker,
    )
    .unwrap();
    let mut t = Harness::with_runtime(rt, 100, 24);
    assert!(t.settle());
    let weak = Arc::downgrade(t.app().result().unwrap());
    let queries = t.rt.queries_exited().clone();
    let driver = t.rt.driver_exited().clone();
    t.key(KeyCode::Char('7'));
    rx.recv_timeout(WAIT).unwrap();
    drop(t);
    release.send(()).unwrap();
    assert_eq!(
        queries.recv_timeout(WAIT),
        Err(crossbeam_channel::RecvTimeoutError::Disconnected)
    );
    assert_eq!(
        driver.recv_timeout(WAIT),
        Err(crossbeam_channel::RecvTimeoutError::Disconnected)
    );
    assert!(weak.upgrade().is_none());
}

#[test]
fn t6a_failed_list_cannot_change_selection() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use sweep::tui::{
        Runtime,
        query::{self, Output, QueryFailure, QueryKind, QueryWorker},
    };
    let requests = AtomicUsize::new(0);
    let worker = QueryWorker::spawn_with(Arc::new(move |q, stop| {
        if q.spec.kind() == QueryKind::ReviewRows && requests.fetch_add(1, Ordering::SeqCst) == 2 {
            return Some(Output::Failed(QueryFailure {
                kind: QueryKind::ReviewRows,
                message: "injected list failure".into(),
            }));
        }
        query::execute(q, stop)
    }))
    .unwrap();
    let fs = review_fixture();
    let rt = Runtime::with_queries(
        Engine::new(fs, 2),
        config(&["/r"]),
        env(),
        std::time::Instant::now(),
        worker,
    )
    .unwrap();
    let mut t = Harness::with_runtime(rt, 120, 30);
    assert!(t.settle());
    open_review(&mut t);
    t.key(KeyCode::Char(' '));
    assert!(t.settle());
    let accounting = t.app().review.accounting.clone().unwrap();
    t.key(KeyCode::Char('c')); // refresh the same specification
    assert!(t.settle());
    let screen = t.render();
    assert!(screen.contains("List failed: injected list failure"));
    assert!(!screen.contains("/r/a/target"));
    for key in ['-', ' ', 'A', 'i', 'o'] {
        t.key(KeyCode::Char(key));
        assert_eq!(t.app().review.selected(), 1, "key {key:?} used hidden rows");
        assert_eq!(t.app().review.accounting.as_ref(), Some(&accounting));
        assert_eq!(t.app().view, View::Review);
        assert!(!t.app().review.inspect);
    }
    assert!(t.render().contains("visibility unavailable"));
    t.key(KeyCode::Char('p'));
    assert!(t.settle());
    assert!(t.render().contains("/r/a/target"));
    assert_eq!(t.app().review.accounting.as_ref(), Some(&accounting));
    t.key(KeyCode::Char('-'));
    assert_eq!(t.app().review.selected(), 0);
    golden("review-list-failed-120x30", &screen);
}

#[test]
fn t6a_review_resize_keeps_review_key_routing() {
    use sweep::tui::review::Page;
    let fs = review_fixture();
    let mut t = ready(&fs, &["/r"], 120, 14);
    let path = highlighted_path(&t);
    t.key(KeyCode::Char('I'));
    assert!(t.app().details_focus);
    t.key(KeyCode::Char('j'));
    let initial_scroll = t.app().details_scroll;
    t.key(KeyCode::Char('p'));
    assert!(t.settle());
    t.resize(80, 12);
    t.key(KeyCode::Char('D'));
    assert_eq!(t.app().review.page, Page::Diagnostics);
    assert_eq!(t.app().mode, Mode::Normal);
    t.key(KeyCode::Esc);
    t.key(KeyCode::Esc);
    assert_eq!(t.app().view, View::Explorer);
    assert_eq!(highlighted_path(&t), path);
    assert_eq!(t.app().mode, Mode::Details);
    assert!(t.app().details_scroll <= initial_scroll);
    t.key(KeyCode::Char('j'));
    assert_eq!(highlighted_path(&t), path);
}

fn review_diagnostics_fixture() -> Arc<MemFs> {
    let fs = review_fixture();
    fs.file(
        "/home/u/.claude/projects/fixture/memory/MEMORY.md",
        1024,
        4096,
    );
    fs
}

#[test]
fn t6a_diagnostic_enter_uses_the_visible_highlight() {
    use sweep::tui::review::Page;
    let mut t = ready(
        &review_diagnostics_fixture(),
        &["/r", "/home/u/.claude"],
        40,
        10,
    );
    open_review(&mut t);
    t.key(KeyCode::Char('D'));
    assert_eq!(t.app().review.page, Page::Diagnostics);
    assert!(t.app().review.len() > 4, "{:?}", t.app().review.plan);
    for _ in 0..4 {
        t.key(KeyCode::Down);
    }
    let cursor = t.app().review.cursor;
    assert_eq!(cursor.index, 4);
    assert!(
        cursor.index < cursor.offset + 4,
        "diagnostic is outside the four displayed rows"
    );
    let d = t
        .app()
        .review
        .plan
        .as_ref()
        .unwrap()
        .0
        .diagnostic_summaries()[cursor.index];
    t.key(KeyCode::Enter);
    assert_eq!(t.app().review.spec.diagnostic, Some(d));
}

#[test]
fn t6a_refresh_only_retains_compatible_rows_and_rejects_obsolete_failures() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use sweep::tui::{
        Runtime,
        query::{self, Answer, Output, QueryFailure, QueryKind, QueryWorker},
    };
    let hold = Arc::new(AtomicBool::new(false));
    let pause = hold.clone();
    let (entered, notice) = crossbeam_channel::bounded(1);
    let (release, wait) = crossbeam_channel::bounded(0);
    let worker = QueryWorker::spawn_with(Arc::new(move |q, stop| {
        if q.spec.kind() == QueryKind::ReviewRows && pause.swap(false, Ordering::SeqCst) {
            entered.send((q.id, q.generation)).unwrap();
            wait.recv().unwrap();
        }
        query::execute(q, stop)
    }))
    .unwrap();
    let rt = Runtime::with_queries(
        Engine::new(review_fixture(), 2),
        config(&["/r"]),
        env(),
        std::time::Instant::now(),
        worker,
    )
    .unwrap();
    let mut t = Harness::with_runtime(rt, 120, 30);
    assert!(t.settle());
    open_review(&mut t);
    let original = t.app().review.presented_rows().unwrap().clone();

    hold.store(true, Ordering::SeqCst);
    t.key(KeyCode::Char('c'));
    let (obsolete, generation) = notice.recv_timeout(WAIT).unwrap();
    assert_eq!(t.app().review.presented_rows(), Some(&original));
    assert!(t.render().contains("visibility updating"));
    t.key(KeyCode::Char('A'));
    assert_eq!(t.app().review.selected(), 0, "bulk waits for publication");
    t.key(KeyCode::Char(' '));
    assert_eq!(t.app().review.selected(), 1);
    assert!(t.app().review.presented_rows().is_some());
    assert!(t.render().contains("visibility updating"));
    t.send(Msg::Answer(Answer {
        id: obsolete,
        generation,
        output: Output::Failed(QueryFailure {
            kind: QueryKind::ReviewRows,
            message: "obsolete failure".into(),
        }),
    }));
    assert!(!t.render().contains("obsolete failure"));
    let current_id = t.app().review.rows_pending().unwrap();
    let mut incompatible = original.clone();
    incompatible.revision = t.app().review.revision;
    incompatible.spec.text = "a different filter".into();
    t.send(Msg::Answer(Answer {
        id: current_id,
        generation,
        output: Output::ReviewRows(Box::new(incompatible)),
    }));
    assert_eq!(t.app().review.rows_pending(), Some(current_id));
    assert_eq!(t.app().review.presented_rows(), Some(&original));
    release.send(()).unwrap();
    assert!(t.settle());
    assert_eq!(t.app().review.presented_rows().unwrap().rows, original.rows);
    assert!(t.render().contains("0 hidden"));

    t.key(KeyCode::Char('v')); // Selected
    assert!(t.settle());
    assert_eq!(t.app().review.len(), 1);
    hold.store(true, Ordering::SeqCst);
    t.key(KeyCode::Char('-'));
    notice.recv_timeout(WAIT).unwrap();
    assert!(t.app().review.presented_rows().is_none());
    for key in [' ', '-', 'A', 'i'] {
        t.key(KeyCode::Char(key));
        assert_eq!(t.app().review.selected(), 0);
        assert!(!t.app().review.inspect);
    }
    release.send(()).unwrap();
    assert!(t.settle());
    assert!(t.app().review.presented_rows().unwrap().rows.is_empty());
    assert!(t.render().contains("No matching candidates"));
}

#[test]
fn t6a_review_modals_and_view_switches_preserve_workspace_state() {
    use sweep::tui::review::{Input, Page};
    let mut t = ready(&review_fixture(), &["/r"], 80, 14);
    let position = highlighted_path(&t);
    t.key(KeyCode::Char('i'));
    assert_eq!(t.app().mode, Mode::Details);
    open_review(&mut t); // Direct entry from the ordinary modal.
    t.key(KeyCode::Char(' '));
    assert!(t.settle());
    t.key(KeyCode::Char('f'));
    t.resize(120, 30);
    t.resize(40, 10);
    t.send(Msg::Paste("q7".into()));
    assert!(matches!(t.app().review.input, Some(Input::Minimum(_))));
    assert_eq!(t.app().view, View::Review);
    t.key(KeyCode::Esc);

    t.key(KeyCode::Char('V'));
    assert_eq!(t.app().review.page, Page::Summary);
    t.key(KeyCode::Char('U'));
    t.resize(120, 14);
    assert!(t.render().contains("Clear the entire review selection?"));
    t.key(KeyCode::Char('7'));
    assert!(t.app().review.clear_confirm);
    t.key(KeyCode::Char('n'));
    t.key(KeyCode::Char('?'));
    t.resize(80, 14);
    assert!(matches!(t.app().mode, Mode::Help { .. }));
    t.key(KeyCode::Esc);
    assert_eq!(t.app().review.page, Page::Summary);
    t.key(KeyCode::Esc);
    t.resize(120, 30);
    t.key(KeyCode::Esc);
    assert_eq!(t.app().view, View::Explorer);
    assert_eq!(highlighted_path(&t), position);
    assert!(t.app().details && t.app().details_focus);

    t.key(KeyCode::Char('i')); // Close focused ordinary details.
    t.key(KeyCode::Char('i')); // Open an unfocused ordinary panel.
    assert!(t.app().details && !t.app().details_focus);
    t.key(KeyCode::Char('7'));
    t.resize(40, 10);
    t.key(KeyCode::Esc);
    assert_eq!(t.app().mode, Mode::Normal, "passive panel stays passive");
    assert_eq!(highlighted_path(&t), position);
    t.key(KeyCode::Char('6'));
    t.key(KeyCode::Tab);
    assert_eq!(t.app().view, View::Review);
    t.key(KeyCode::BackTab);
    assert_eq!(t.app().view, View::Artifacts);
    t.key(KeyCode::Tab);
    t.key(KeyCode::Tab);
    assert_eq!(t.app().view, View::Overview);
    t.key(KeyCode::BackTab);
    assert_eq!(t.app().view, View::Review);
    t.key(KeyCode::Char('2'));
    assert_eq!(t.app().view, View::Explorer);
    assert_eq!(t.app().mode, Mode::Normal);
    assert_eq!(highlighted_path(&t), position);
    assert_eq!(t.app().review.selected(), 1);
    assert!(t.app().selection.set.is_empty());
}

#[test]
fn t6a_diagnostic_paging_clamps_the_highlight_and_reaches_the_end() {
    use ratatui::style::Modifier;
    let mut t = ready(
        &review_diagnostics_fixture(),
        &["/r", "/home/u/.claude"],
        80,
        20,
    );
    open_review(&mut t);
    t.key(KeyCode::Char('D'));
    assert!(t.render().contains("visibility unavailable"));
    let len = t.app().review.len();
    t.resize(80, len as u16 + 6); // exactly fits
    t.key(KeyCode::End);
    assert_eq!(t.app().review.cursor.offset, 0);
    t.resize(40, len as u16 + 5); // now one row above the viewport
    assert_eq!(t.app().review.cursor.offset, 1);
    t.key(KeyCode::Home);
    t.key(KeyCode::PageDown);
    assert_eq!(t.app().review.cursor.index, len - 1);
    t.resize(40, 10);
    let cursor = t.app().review.cursor;
    assert_eq!(cursor.offset, len - 4);
    t.render();
    let displayed = t.terminal.backend().buffer().cell((0, 6)).unwrap();
    assert!(displayed.modifier.contains(Modifier::REVERSED));
    t.key(KeyCode::PageUp);
    assert_eq!(t.app().review.cursor.index, len.saturating_sub(5));
    t.key(KeyCode::End);
    let final_reason = t
        .app()
        .review
        .plan
        .as_ref()
        .unwrap()
        .0
        .diagnostic_summaries()[len - 1];
    t.key(KeyCode::Enter);
    assert_eq!(t.app().review.spec.diagnostic, Some(final_reason));

    let fs = Arc::new(MemFs::new());
    fs.file("/r/plain", 1, 4096);
    let mut t = ready(&fs, &["/r"], 40, 10);
    open_review(&mut t);
    t.key(KeyCode::Char('D'));
    t.key(KeyCode::End);
    t.key(KeyCode::Enter);
    assert_eq!(t.app().review.page, sweep::tui::review::Page::Diagnostics);
    assert!(t.app().review.is_empty());
}

#[test]
fn t6a_details_and_summary_scroll_by_their_visible_height() {
    let mut t = ready(&review_fixture(), &["/r"], 40, 10);
    open_review(&mut t);
    t.key(KeyCode::Enter);
    t.key(KeyCode::PageDown);
    assert_eq!(t.app().review.scroll, 4); // 6 body rows minus the details border
    t.key(KeyCode::Char(' '));
    assert_eq!(t.app().review.selected(), 0, "the modal covers the row");
    t.key(KeyCode::End);
    assert_eq!(t.app().review.scroll, t.app().review.detail_cache.len() - 4);
    t.resize(120, 30);
    assert!(t.app().review.focused);
    assert_eq!(
        t.app().review.scroll,
        t.app().review.detail_cache.len().saturating_sub(24)
    );
    t.key(KeyCode::Esc); // unfocus the wide details
    assert!(
        t.render()
            .lines()
            .nth(28)
            .unwrap()
            .ends_with("Details · 0 below")
    );
    assert!(footer_keys(&mut t).contains("↑↓ move"));
    t.key(KeyCode::Esc); // close the details
    t.key(KeyCode::Char('A'));
    assert!(t.settle());
    t.key(KeyCode::Char('V'));
    t.resize(40, 10);
    t.key(KeyCode::PageDown);
    assert_eq!(t.app().review.summary_scroll, 6);
    t.key(KeyCode::End);
    assert_eq!(
        t.app().review.summary_scroll,
        t.app().review.summary_cache.len() - 6
    );
    t.key(KeyCode::Down);
    assert_eq!(
        t.app().review.summary_scroll,
        t.app().review.summary_cache.len() - 6
    );
    t.resize(120, 50);
    assert_eq!(t.app().review.summary_scroll, 0);
    assert!(t.render().contains("READ-ONLY REVIEW SUMMARY"));
}

#[test]
fn t6a_rescan_confirmation_and_review_progress_preserve_the_original() {
    let fs = review_fixture();
    let mut t = ready(&fs, &["/r"], 40, 10);
    let original = res(&t);
    t.key(KeyCode::Char(' '));
    assert!(t.settle());
    let ordinary = t.app().selection.set.clone();
    open_review(&mut t);
    t.key(KeyCode::Char(' '));
    assert!(t.settle());
    let plan = t.app().review.plan.as_ref().unwrap().0.identity();
    let accounting = t.app().review.accounting.clone();
    t.key(KeyCode::Char('r'));
    assert!(matches!(t.app().mode, Mode::Confirm(Confirm::Rescan(_))));
    let screen = t.render();
    golden("review-rescan-confirm-40x10", &screen);
    t.resize(100, 18);
    golden("review-rescan-confirm-100x18", &t.render());
    t.resize(40, 10);
    let confirmation = screen
        .replace('│', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    for text in [
        "same object at the same path",
        "plan and estimates",
        "Cancellation or failure",
        "y/Enter confirm",
    ] {
        assert!(confirmation.contains(text), "{confirmation}");
    }
    t.key(KeyCode::Char('n'));
    assert_eq!(t.app().generation, 1);
    assert_eq!(t.app().review.accounting, accounting);
    assert_eq!(t.app().review.selected(), 1);
    assert_eq!(t.app().selection.set, ordinary);
    assert_eq!(t.app().review.plan.as_ref().unwrap().0.identity(), plan);

    let mut gate = fs.gate("/r/a");
    t.key(KeyCode::Char('r'));
    t.key(KeyCode::Char('y'));
    gate.entered.recv_timeout(WAIT).unwrap();
    t.key(KeyCode::Char('/'));
    let screen = t.render();
    assert!(screen.contains("Rescan in progress"), "{screen}");
    assert!(screen.contains("Path filter"), "{screen}");
    t.send(Msg::Progress(sweep::tui::driver::ProgressEvent {
        generation: t.app().generation,
        progress: sweep::scanner::Progress {
            phase: sweep::scanner::Phase::Complete,
            ..Default::default()
        },
    }));
    assert!(t.render().contains("installing scan"));
    assert!(!footer_keys(&mut t).contains("q quit"));
    assert!(Arc::ptr_eq(&res(&t), &original));
    ctrl(&mut t, 'c');
    assert!(t.render().contains("Cancelling rescan"));
    gate.release();
    assert!(t.settle());
    assert!(t.render().contains("Rescan cancelled"));
    assert_eq!(t.app().review.selected(), 1);
    assert_eq!(t.app().selection.set, ordinary);
    assert_eq!(t.app().review.accounting, accounting);
    assert!(Arc::ptr_eq(&res(&t), &original));
}

#[test]
fn blocked_registry_keeps_search_and_shutdown_independent() {
    use sweep::{classify::RegistryContext, qualify::*, targets, tui::live::Inspect};
    struct Block {
        enter: crossbeam_channel::Sender<()>,
        gate: crossbeam_channel::Receiver<()>,
    }
    impl FileObserver for Block {
        fn mounts(&self) -> Result<Mounts, i32> {
            Ok(Mounts::from([("/".into(), MountKey::fsid([1, 1]))]))
        }
        fn live_registry(&self, stop: &dyn Fn() -> bool) -> Option<RegistryContext> {
            let r = targets::resolve_observed(
                sweep::platform::Platform::Darwin,
                "/fixture".into(),
                &|_| None,
                &|_, stop| {
                    self.enter.send(()).unwrap();
                    self.gate.recv().unwrap();
                    assert!(stop());
                    Err(targets::ConfigError::Cancelled)
                },
                None,
                stop,
            );
            Some((&r).into())
        }
        fn directory(
            &self,
            _: &Path,
            _: &[(PathBuf, sweep::storage::AllocId)],
            _: Option<usize>,
            _: bool,
            _: &dyn Fn() -> bool,
        ) -> Result<Directory, Reason> {
            panic!("cancelled before traversal")
        }
    }
    impl ProcessObserver for Block {
        fn observe(
            &self,
            _: &Index,
            _: &dyn Fn() -> bool,
            _: &mut dyn FnMut(usize, ResourceUse),
        ) -> Coverage {
            panic!("cancelled before inventory")
        }
    }
    let mut t = ready(&review_fixture(), &["/r"], 120, 30);
    let (enter, entered) = crossbeam_channel::bounded(1);
    let (release, gate) = crossbeam_channel::bounded(0);
    let (done, finished) = crossbeam_channel::bounded(1);
    let observer = Block { enter, gate };
    t.rt.set_inspector(Inspect(Arc::new(move |req, stop, progress| {
        let r = req.inspect(&observer, &observer, stop, progress);
        done.send(
            r.units()
                .iter()
                .all(|u| matches!(u.outcome, Outcome::Superseded | Outcome::Cancelled)),
        )
        .unwrap();
        Ok(r)
    })));
    open_review(&mut t);
    t.key(KeyCode::Char('A'));
    assert!(t.settle());
    t.chars("VL");
    entered.recv_timeout(WAIT).unwrap();
    t.key(KeyCode::Esc);
    t.key(KeyCode::Char('1'));
    t.chars("Findependent");
    assert!(t.settle());
    assert_eq!(t.app().search.list.rows.as_ref().unwrap().rows.len(), 2);
    let [driver, queries] = exits(&t);
    drop(t);
    assert!(ended(&driver) && ended(&queries));
    release.send(()).unwrap();
    assert!(finished.recv_timeout(WAIT).unwrap());
}

// ------------------------------------------------------------ Linux sessions

fn linux_harness(fs: &Arc<MemFs>, roots: &[&str], w: u16, h: u16) -> Harness {
    use sweep::platform::Platform;
    let cfg = Config {
        platform: Platform::Linux,
        ..config(roots)
    };
    let env = DriverEnv {
        platform: Platform::Linux,
        volume_of: Arc::new(|p: &Path| -> Result<Volume, FsError> {
            if p.starts_with("/r") {
                Ok(Volume {
                    mount_point: "/".into(),
                    device: "/dev/nvme0n1p2".into(),
                    fs_type: "ext4".into(),
                    total: 500_000_000_000,
                    used: 280_000_000_000,
                    available: 195_000_000_000,
                    important: None,
                    read_only: false,
                    local: true,
                })
            } else {
                Err(FsError::os(SysOp::Lstat, libc::ENOENT))
            }
        }),
        ..env()
    };
    let mut t = Harness::new(Engine::new(fs.clone(), 2), cfg, env, w, h);
    assert!(t.settle(), "scan did not finish: {:?}", t.app().phase);
    t
}

/// LINUX.1c: every view is offered and Largest Files ranks the scan.
/// LINUX.4: a session without the native Linux backend (here the harness;
/// in the binary, a session without a terminal) explains why Sweep is
/// unavailable and never starts one.
#[test]
fn linux_explorer_offers_every_view_and_explains_sweep_availability() {
    let fs = fixture();
    let mut t = linux_harness(&fs, &["/r", "/s"], 100, 30);
    for (key, view) in [
        ('1', View::Overview),
        ('2', View::Explorer),
        ('3', View::Files),
        ('4', View::Selection),
        ('5', View::Search),
        ('6', View::Artifacts),
        ('7', View::Review),
        ('1', View::Overview),
    ] {
        t.key(KeyCode::Char(key));
        assert!(t.settle());
        assert_eq!(t.app().view, view, "{key}");
        t.key(KeyCode::Esc);
        t.key(KeyCode::Char(key));
        assert_eq!(t.app().view, view, "{key} again");
    }
    let overview = t.render();
    assert!(
        overview.contains("Space reserved for the superuser"),
        "{overview}"
    );
    assert!(!overview.contains("macOS"), "{overview}");

    t.key(KeyCode::Char('3'));
    assert!(t.settle());
    t.chars("t0");
    t.key(KeyCode::Enter);
    assert!(t.settle());
    assert_eq!(t.app().files.min_size, 0);
    for (w, h) in [(40, 10), (60, 16), (100, 30)] {
        t.resize(w, h);
        golden(&format!("linux-files-{w}x{h}"), &t.render());
    }
    t.resize(100, 30);

    // Mark an entry: the Selection view says Sweep is unavailable, the
    // footer has no Sweep, and W changes nothing but the message.
    t.key(KeyCode::Char('2'));
    t.key(KeyCode::Enter);
    t.key(KeyCode::Char(' '));
    assert!(t.settle());
    assert_eq!(t.app().selection.set.len(), 1);
    assert!(!footer_keys(&mut t).contains("W Sweep"));
    t.key(KeyCode::Char('4'));
    let selection = t.render();
    assert!(
        selection.contains("Selected entries · Sweep unavailable"),
        "{selection}"
    );
    for view in ['2', '4'] {
        t.key(KeyCode::Char(view));
        t.key(KeyCode::Char('W'));
        assert_eq!(t.app().mode, Mode::Normal);
        assert_eq!(
            t.app().message.as_deref(),
            Some("Sweep unavailable · requires the native Linux explorer and writable local ext4")
        );
        assert!(!t.render().contains("Confirm"));
        assert!(!footer_keys(&mut t).contains("V report"));
    }
    assert_eq!(t.app().selection.set.len(), 1, "the selection is kept");
}

/// Linux help lists the manual Sweep keys, offers live inspection and
/// explains the Linux capacity figures; macOS help is unchanged.
#[test]
fn linux_help_describes_manual_sweep() {
    let fs = fixture();
    let mut t = linux_harness(&fs, &["/r", "/s"], 100, 200);
    t.key(KeyCode::Char('?'));
    let help = t.render();
    for absent in ["macOS", "APFS", "Nothing is deleted on Linux"] {
        assert!(!help.contains(absent), "{absent}: {help}");
    }
    for present in [
        " W ",
        "permanent deletion",
        "last Sweep report",
        "Free now shows filesystem space available to your account.",
        "Space reserved for the superuser is in neither Free now nor Used.",
        "User and group quotas are not reflected.",
        "L inspect",
        "Stop live inspection or Review preparation",
        "Only an explicitly confirmed manual Sweep permanently deletes entries.",
        "Pause builds and file syncing before deleting.",
        "delete a different file.",
        "reflinks",
        "Cargo Review stays read-only.",
    ] {
        assert!(help.contains(present), "{present}: {help}");
    }
    golden("linux-help-100x200", &help);

    let mut mac = ready(&fs, &["/r", "/s"], 100, 200);
    mac.key(KeyCode::Char('?'));
    let help = mac.render();
    for present in [
        " W ",
        "L inspect",
        "macOS may count purgeable space",
        "Pause builds and file syncing before deleting.",
        "delete a different file.",
    ] {
        assert!(help.contains(present), "{present}: {help}");
    }
}

/// LINUX.3: Review opens through 7 and p; L dispatches exactly one live
/// request per press while none is active, x cancels it, a completed rescan
/// retires its result, and the manual Sweep stays unavailable.
#[test]
fn linux_review_runs_one_live_inspection_and_never_sweeps() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use sweep::tui::live::{Event, Inspect, Update};
    let fs = review_fixture();
    let mut t = linux_harness(&fs, &["/r"], 120, 30);
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = calls.clone();
    let (enter, entered) = crossbeam_channel::bounded(2);
    let (release, gate) = crossbeam_channel::bounded::<()>(2);
    t.rt.set_inspector(Inspect(Arc::new(move |req, stop, progress| {
        seen.fetch_add(1, Ordering::SeqCst);
        progress(sweep::qualify::Progress::Processes);
        enter.send(req.clone()).unwrap();
        gate.recv().unwrap();
        if stop() {
            return Err("cancelled fixture inspection".into());
        }
        Err("fixture inspection failed".into())
    })));
    open_review(&mut t);
    assert_eq!(t.app().view, View::Review);
    t.key(KeyCode::Char('A'));
    assert!(t.settle());
    assert_eq!(t.app().review.selected(), 2);
    t.key(KeyCode::Char('V'));
    assert!(footer_keys(&mut t).contains("L inspect"));
    t.key(KeyCode::Char('L'));
    let first = entered.recv_timeout(WAIT).unwrap();
    assert!(t.pump_until(WAIT, |a| a.review.live_status.as_deref()
        == Some("Inspecting process resources")));
    assert!(footer_keys(&mut t).contains("x cancel"));
    // Presses while one runs replace the waiting request; none starts.
    for _ in 0..3 {
        t.key(KeyCode::Char('L'));
    }
    assert!(entered.try_recv().is_err());
    // The manual Sweep is refused before anything is prepared.
    t.key(KeyCode::Char('W'));
    assert!(!matches!(t.app().mode, Mode::Confirm(_)));
    assert!(!t.render().contains("Confirm"));
    t.key(KeyCode::Char('x'));
    assert!(t.app().review.cancelling_live);
    // The waiting request runs after the first, and x cancelled it too.
    release.send(()).unwrap();
    let last = entered.recv_timeout(WAIT).unwrap();
    assert_ne!(last.binding(), first.binding());
    release.send(()).unwrap();
    assert!(t.pump_until(WAIT, |a| a.review.active_live.is_none()));
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let report = t.app().review.live_report.clone().unwrap();
    assert!(
        report
            .units()
            .iter()
            .all(|u| u.outcome == sweep::qualify::Outcome::Cancelled)
    );

    // A completed rescan retires the result; a late event is ignored.
    t.key(KeyCode::Esc);
    t.key(KeyCode::Char('r'));
    t.key(KeyCode::Char('y'));
    assert!(t.settle());
    t.send(Msg::Live(Event {
        binding: report.binding().clone(),
        update: Update::Complete(report),
    }));
    assert!(t.app().review.live_report.is_none());
    assert_eq!(t.app().review.selected(), 0);

    // `p` on a highlighted artifact opens the same Review.
    t.key(KeyCode::Char('2'));
    t.key(KeyCode::Enter);
    assert_eq!(highlighted_path(&t), "/r/a/target");
    t.key(KeyCode::Char('p'));
    assert!(t.settle());
    assert_eq!(t.app().view, View::Review);
    assert!(entered.try_recv().is_err());
}

/// Diagnostics explain "Operation not permitted" without macOS privacy
/// controls on Linux; macOS keeps its sentence (control).
#[test]
fn linux_diagnostics_explain_operation_not_permitted_without_privacy_controls() {
    const LINUX: &str = "A security module, a sandbox or another system rule may apply.";
    const DARWIN: &str = "Privacy controls, a sandbox or another system rule may apply.";
    for linux in [true, false] {
        let fs = Arc::new(MemFs::new());
        fs.file("/r/denied.dat", 4, 4)
            .fail_lstat("/r/denied.dat", libc::EPERM);
        let mut t = if linux {
            linux_harness(&fs, &["/r"], 120, 30)
        } else {
            harness(&fs, &["/r"], 120, 30)
        };
        assert!(t.settle());
        t.chars("e");
        assert!(t.settle());
        assert_eq!(t.app().mode, Mode::Diagnostics);
        t.key(KeyCode::Enter);
        assert!(t.settle());
        // The issue preview, then the full record.
        let preview = t.render();
        t.chars("i");
        let record = t.render();
        let (shown, hidden) = if linux {
            (LINUX, DARWIN)
        } else {
            (DARWIN, LINUX)
        };
        for screen in [&preview, &record] {
            assert!(screen.contains("Operation not permitted"), "{screen}");
            assert!(screen.contains(shown), "{screen}");
            assert!(!screen.contains(hidden), "{screen}");
        }
        if linux {
            assert!(!record.contains("Privacy"), "{record}");
        }
    }
}

/// A directory the Linux provider refused to open because opening it would
/// trigger an automount has its own Diagnostics cause and explanation,
/// never an unexpected read failure.
#[test]
fn linux_diagnostics_explain_an_automount_that_was_not_entered() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/auto/x.dat", 4, 4)
        .file("/r/kept.dat", 4, 4)
        .fail_open_with("/r/auto", FsError::automount_not_triggered());
    let mut t = linux_harness(&fs, &["/r"], 120, 30);
    assert!(t.settle());
    t.chars("e");
    assert!(t.settle());
    assert_eq!(t.app().mode, Mode::Diagnostics);
    let summary = t.render();
    assert!(summary.contains("Automount not entered"), "{summary}");
    t.key(KeyCode::Enter);
    assert!(t.settle());
    // The issue preview, then the full record.
    let preview = t.render();
    t.chars("i");
    let record = t.render();
    for screen in [&preview, &record] {
        assert!(screen.contains("Automount not entered"), "{screen}");
        assert!(screen.contains("Sweep never triggers a mount"), "{screen}");
        assert!(!screen.contains("unexpected read failure"), "{screen}");
        assert!(!screen.contains("Other read failure"), "{screen}");
    }
}

/// The ecosystem filter offers what can occur on the platform.
#[test]
fn ecosystem_filter_offers_the_platform_ecosystems() {
    use sweep::classify::Ecosystem;
    use sweep::platform::Platform;
    let fs = dev();
    let cycle = |t: &mut Harness| {
        open_filter_field(t, 4);
        let mut seen = Vec::new();
        for _ in 0..=Ecosystem::ALL.len() {
            t.key(KeyCode::Char(' '));
            match t.app().filter.ecosystem {
                Some(e) => seen.push(e),
                None => break,
            }
        }
        t.key(KeyCode::Esc);
        seen
    };
    let mut mac = classified(&fs, 120, 30);
    assert_eq!(cycle(&mut mac), Ecosystem::offered(Platform::Darwin));
    let mut linux = linux_harness(&fs, &["/r"], 120, 30);
    assert_eq!(cycle(&mut linux), Ecosystem::offered(Platform::Linux));
    assert!(Ecosystem::offered(Platform::Linux).contains(&Ecosystem::Linux));
    assert!(!Ecosystem::offered(Platform::Darwin).contains(&Ecosystem::Linux));
}

#[test]
fn unavailable_home_keeps_explicit_and_highlighted_rescan_scope() {
    for platform in [
        sweep::platform::Platform::Darwin,
        sweep::platform::Platform::Linux,
    ] {
        let fs = fixture();
        let home = sweep::Home::from("relative");
        let mut cfg = config(&["/r"]);
        cfg.platform = platform;
        cfg.home = home.clone();
        let mut driver = env();
        driver.platform = platform;
        driver.home = home;
        driver.getenv = Arc::new(|key| {
            assert_ne!(key, "HOME", "discovery must use the startup observation");
            (key == "HOMEBREW_CACHE").then(|| "/brew".into())
        });
        driver.read_file = Arc::new(|_, _| panic!("no applicable configuration files"));
        let mut t = Harness::new(Engine::new(fs.clone(), 2), cfg, driver, 100, 30);
        assert!(t.settle());
        t.chars("r");
        assert!(t.settle());
        assert_eq!(res(&t).roots()[0].requested, Path::new("/r"));
        assert!(t.app().home.is_empty());
        t.key(KeyCode::Down);
        assert_eq!(highlighted_path(&t), "/r/apps");
        t.chars("R");
        assert!(t.settle());
        assert_eq!(res(&t).roots()[0].requested, Path::new("/r/apps"));
        assert!(t.app().home.is_empty());
    }
}

// Regression for SCOPE.4. The event loop can process a driver event and
// queued input before it draws again. Use Runtime::next so the same input
// filter as the terminal decides whether that event is still applicable.
fn pending_scope_input(event: TerminalEvent, editing: bool) -> Harness {
    let fs = fixture();
    fs.file("/home/u/new-file", 7, 7);
    let mut t = ready(&fs, &["/r"], 80, 18);
    let mut gate = fs.gate("/home/u");

    t.chars("Oj");
    t.key(KeyCode::Enter);
    assert!(t.render().contains("[Scan]"));
    t.key(KeyCode::Enter);
    gate.entered.recv_timeout(WAIT).unwrap();

    if editing {
        t.chars("Fs");
    }

    let frame = t.render();
    assert!(frame.contains("Pending · Home"), "{frame}");

    if editing {
        assert!(frame.contains("Search names: s"), "{frame}");
        assert!(matches!(t.app().mode, Mode::Input { .. }));
    }

    // Queue input for the visible screen. Choose the legal event order
    // Finished -> input -> draw by holding the input back for one turn.
    let (tx, rx) = crossbeam_channel::bounded(1);
    tx.send(event).unwrap();
    gate.release();
    assert!(t.pump_until(WAIT, |a| a.phase == Phase::Browsing));
    assert_eq!(t.app().request.scope, Scope::Home("/home/u".into()));
    assert!(t.app().selection.set.is_empty());
    assert!(
        queued_input(&mut t, &rx).is_none(),
        "input crossed the scope change"
    );
    t
}

fn queued_input(t: &mut Harness, rx: &crossbeam_channel::Receiver<TerminalEvent>) -> Option<Msg> {
    use sweep::tui::Next;

    let signals = crossbeam_channel::never();
    let deadline = std::time::Instant::now() + WAIT;

    loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        assert!(!remaining.is_zero(), "queued input timed out");

        match t.rt.next(rx, &signals, Some(remaining)) {
            Next::Msg(msg) if rx.is_empty() => return Some(msg),
            Next::Msg(msg) => t.rt.handle(msg),
            Next::Timeout if rx.is_empty() => return None,
            _ => panic!("queued input was never consumed"),
        }
    }
}

fn pending_scope_key(key: KeyCode, modifiers: KeyModifiers, editing: bool) -> Harness {
    pending_scope_input(TerminalEvent::Key(KeyEvent::new(key, modifiers)), editing)
}

#[test]
fn scope_frame_paste_is_discarded_before_the_new_result_is_visible() {
    let paste = TerminalEvent::Paste("new-file".into());
    let mut t = pending_scope_input(paste.clone(), true);
    assert!(t.app().search.input.is_empty());
    assert!(t.render().contains("new-file"));

    // After the replacement is visible the same paste must reach Search.
    t.chars("F");
    assert!(t.render().contains("Search names:"));
    let (tx, rx) = crossbeam_channel::bounded(1);
    tx.send(paste).unwrap();
    let msg = queued_input(&mut t, &rx).unwrap();
    t.send(msg);
    assert_eq!(t.app().search.input, "new-file");
    t.key(KeyCode::Enter);
    assert!(t.settle());
    assert_eq!(highlighted_path(&t), "/home/u/new-file");
}

#[test]
fn scope_frame_search_q_cannot_quit() {
    let t = pending_scope_key(KeyCode::Char('q'), KeyModifiers::NONE, true);
    assert_eq!(t.app().exit, None, "the user was typing sql");
}

#[test]
fn scope_frame_space_cannot_mark_an_unseen_file() {
    let t = pending_scope_key(KeyCode::Char(' '), KeyModifiers::NONE, true);
    assert!(
        t.app().selection.set.is_empty(),
        "unexpected mark on {:?}",
        t.app()
            .selection
            .set
            .iter()
            .map(|&id| String::from_utf8_lossy(&locate::path_of(&res(&t), id)).into_owned())
            .collect::<Vec<_>>()
    );
}

#[test]
fn scope_frame_cancel_cannot_quit() {
    let t = pending_scope_key(KeyCode::Char('c'), KeyModifiers::CONTROL, false);
    assert_eq!(
        t.app().exit,
        None,
        "Ctrl+C was offered to cancel the pending change"
    );
}
