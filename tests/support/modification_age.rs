//! Compare actual paths from the same installed result across all four views.

use super::*;
use sweep::platform::Platform;
use sweep::report::{self, AgeFilter, Meta, Options, TextOptions};
use sweep::tui::query::{Answer, Output, Rows};

const START: i64 = 1_769_860_800_000_000_000; // 2026-01-31T12:00:00Z
const DAY: i64 = 86_400_000_000_000;
const MIB: u64 = 1 << 20;
const MATCHES: [&str; 3] = ["/r/recent/large", "/r/jan12", "/r/link"];

fn at(delta: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_nanos(START as u64 + delta)
}

fn downloads() -> Arc<MemFs> {
    let fs = Arc::new(MemFs::new());

    for (path, mib, time) in [
        ("/r/recent/large", 300, START - 7 * DAY - 1),
        ("/r/jan12", 100, START - 19 * DAY),
        ("/r/small", 99, START - 19 * DAY),
        ("/r/jan01", 450, START - 30 * DAY),
        ("/r/jan24", 400, START - 7 * DAY),
        ("/r/future", 360, START + DAY),
        ("/r/unknown", 350, 0),
    ] {
        fs.file(path, mib * MIB, mib * MIB).set_mtime(path, time);
    }

    fs.link("/r/jan12", "/r/link")
        .set_mtime("/r", START)
        .set_mtime("/r/recent", START)
        .mkdir_all("/r/denied")
        .fail_open("/r/denied", libc::EACCES)
        .set_mtime("/r/denied", START);
    fs
}

fn paths(t: &Harness, ids: &[NodeId]) -> Vec<String> {
    ids.iter()
        .map(|&id| String::from_utf8(locate::path_of(&res(t), id)).unwrap())
        .collect()
}

fn search_rows(t: &Harness) -> &Rows {
    t.app().search.list.rows.as_ref().unwrap()
}

fn range() -> AgeFilter {
    AgeFilter::parse(Some("7d"), Some("30d")).unwrap()
}

fn check_reports(scan: &ScanResult) {
    let meta = Meta::new("test", at(10 * DAY as u64));
    let options = Options {
        depth: 2,
        min_size: 100 * MIB,
        age: range(),
        ..Options::default()
    };
    let files = report::build_files(scan, options, &meta);
    assert_eq!(
        files
            .files
            .iter()
            .map(|f| f.path.as_str())
            .collect::<Vec<_>>(),
        MATCHES
    );
    assert_eq!(files.presentation.unknown_mtime, 1);
    assert!(files.files[2].duplicate_link);
    let limited = report::build_files(scan, Options { top: 1, ..options }, &meta);
    assert_eq!(
        (limited.matched.count, limited.matched.allocated_bytes),
        (3, 500 * MIB)
    );
    assert_eq!(limited.files.len(), 1);
    let mut text = Vec::new();
    report::write_files_text(&limited, &mut text, &TextOptions::default()).unwrap();
    let output = String::from_utf8(text).unwrap();
    assert!(output.contains("older than 7d · newer than 30d · 1 unknown"));
    assert!(output.contains("/r/recent/large") && !output.contains("/r/link"));

    let tree = report::build_scan(scan, options, &meta);
    let root = tree.roots[0].entry.as_ref().unwrap();
    assert!(root.age_context && tree.totals.lower_bound);
    assert_eq!(tree.totals.allocated_bytes, scan.totals().allocated);
    assert_eq!(tree.issues.total, 1);
    assert_eq!(tree.presentation.unknown_mtime, 1);
    let mut matches = Vec::new();

    for child in root.children.iter() {
        if child.age_context {
            assert_eq!(child.path, "/r/recent");
            matches.extend(child.children.iter().map(|c| c.path));
        } else {
            matches.push(child.path);
        }
    }

    assert_eq!(matches, MATCHES);
    let limited = report::build_scan(scan, Options { top: 1, ..options }, &meta);
    let doc = serde_json::to_value(&limited).unwrap();
    let entry = &doc["roots"][0]["entry"];
    assert_eq!(entry["children"][0]["age_context"], true);
    assert_eq!(entry["children"][0]["children"][0]["path"], MATCHES[0]);
    assert_eq!(entry["children_omitted"], 8);
    assert_eq!(
        entry["omitted_allocated_bytes"],
        scan.totals().allocated - 300 * MIB
    );
    assert_eq!(doc["presentation"]["unknown_mtime"], 1);
    assert_eq!(doc["presentation"]["older_than"], "7d");
    assert_eq!(doc["presentation"]["newer_than"], "30d");
    let mut text = Vec::new();
    report::write_scan_text(&limited, &mut text, &TextOptions::default()).unwrap();
    let output = String::from_utf8(text).unwrap();
    assert!(output.contains("recent  [context]") && output.contains("large"));
    assert!(output.contains("1 unknown") && output.contains("INCOMPLETE"));
    let shallow = report::build_scan(
        scan,
        Options {
            depth: 1,
            ..options
        },
        &meta,
    );
    let root = shallow.roots[0].entry.as_ref().unwrap();
    assert_eq!(
        root.children.iter().map(|e| e.path).collect::<Vec<_>>(),
        MATCHES[1..]
    );
}

#[test]
fn one_snapshot_agrees_across_reports_explorer_and_search() {
    for platform in [Platform::Darwin, Platform::Linux] {
        let fs = downloads();
        let cfg = Config {
            platform,
            age: range(),
            min_size: 100 * MIB,
            ..config(&["/r"])
        };
        let driver = DriverEnv { platform, ..env() };
        let mut t = Harness::new(Engine::new(fs.clone(), 2), cfg, driver, 100, 18);
        install_at(&mut t, at(0));
        let scan = res(&t);
        let opened = fs.opened();
        check_reports(&scan);
        let listing = t.app().explorer.listing.as_ref().unwrap();
        assert_eq!(paths(&t, &listing.rows), MATCHES[1..]);
        assert_eq!(listing.unknown_mtime, 1);
        t.chars(" ");
        assert!(t.settle());
        let marks = t.app().selection.clone();
        assert_eq!(marks.totals.allocated, 100 * MIB);
        assert!(marks.set.contains(&node(&t, "/r/jan12")));
        golden("age-100x18", &t.render());

        t.resize(40, 10);
        open_filter_field(&mut t, 7);
        ctrl(&mut t, 'u');
        t.send(Msg::Paste("30d".into()));
        t.key(KeyCode::Enter);
        assert_eq!(t.app().filter.age, range());
        assert!(
            t.render()
                .contains("Older duration must be < newer duration")
        );
        golden("age-error-40x10", &t.render());
        t.key(KeyCode::Esc);
        assert_eq!(t.app().filter.age, range());

        open_filter_field(&mut t, 7);
        ctrl(&mut t, 'u');
        t.chars("20d");
        t.key(KeyCode::Enter);
        assert!(t.app().explorer.listing.as_ref().unwrap().rows.is_empty());
        assert_eq!(t.app().selection.set, marks.set);
        assert_eq!(t.app().selection.totals, marks.totals);
        assert_eq!(t.app().selection.local, marks.local);
        golden("age-hidden-40x10", &t.render());
        t.chars("c");
        assert!(t.app().is_selected(node(&t, "/r/jan12")));
        t.key(KeyCode::End);
        assert!(
            t.render()
                .lines()
                .any(|l| l.starts_with('*') && l.contains("jan12"))
        );
        t.rt.app.goto(node(&t, MATCHES[0]));
        open_filter_field(&mut t, 7);
        t.chars("7d");
        t.key(KeyCode::Tab);
        t.chars("30d");
        t.key(KeyCode::Enter);
        assert_eq!(highlighted_path(&t), MATCHES[0]);

        t.chars("5f7d");
        t.key(KeyCode::Tab);
        t.send(Msg::Paste("30d".into()));
        t.key(KeyCode::Enter);
        assert!(t.settle());
        assert_eq!(search_rows(&t).rows.len(), 4);
        t.chars("/>100MiB");
        ctrl(&mut t, 't');
        ctrl(&mut t, 't');
        t.key(KeyCode::Enter);
        assert!(t.settle());
        assert_eq!(paths(&t, &search_rows(&t).rows), MATCHES);
        assert_eq!(search_rows(&t).unknown_mtime, 1);
        golden("age-search-40x10", &t.render());
        t.chars("/");
        ctrl(&mut t, 'n');
        t.chars(" recent/");
        t.key(KeyCode::Enter);
        assert!(t.settle());
        assert_eq!(paths(&t, &search_rows(&t).rows), &MATCHES[..1]);
        t.chars("c");
        assert!(t.settle());
        assert_eq!(t.app().search.input, ">100MiB recent/");
        assert!(!t.app().search.age.active());
        assert_eq!(t.app().filter.age, range());
        assert!(Arc::ptr_eq(&scan, &res(&t)));
        assert_eq!(fs.opened(), opened);
        assert_eq!(t.app().selection.set, marks.set);
    }
}

#[test]
fn a_cutoff_moves_only_when_a_new_scan_is_installed() {
    let fs = downloads();
    let mut t = harness(&fs, &["/r"], 100, 18);
    install_at(&mut t, at(0));
    open_filter_field(&mut t, 7);
    t.chars("7d");
    t.key(KeyCode::Enter);
    t.chars("5f7d");
    t.key(KeyCode::Enter);
    assert!(t.settle());
    let old = res(&t);
    let before = search_rows(&t).rows.clone();
    assert!(!before.contains(&node(&t, "/r/jan24")));
    let mut gate = fs.gate("/r");
    t.chars("r");
    gate.entered.recv_timeout(WAIT).unwrap();
    t.send(Msg::Tick);
    t.chars("sS");
    assert!(t.pump_until(WAIT, |a| a.search.list.pending.is_none()));
    assert!(Arc::ptr_eq(&old, &res(&t)));
    assert!(!search_rows(&t).rows.contains(&node(&t, "/r/jan24")));
    ctrl(&mut t, 'c');
    gate.release();
    assert!(t.settle());
    assert!(Arc::ptr_eq(&old, &res(&t)));
    t.chars("r");
    install_at(&mut t, at(1));
    let crossed = node(&t, "/r/jan24");
    assert!(search_rows(&t).rows.contains(&crossed));
    t.chars("2");
    assert!(
        t.app()
            .explorer
            .listing
            .as_ref()
            .unwrap()
            .rows
            .contains(&crossed)
    );
}

#[test]
fn directory_age_and_search_use_the_new_reference_after_highlighted_rescan() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/dir/child", 12, 12)
        .set_mtime("/r/dir", START - 20 * DAY)
        .set_mtime("/r/dir/child", START - 7 * DAY);
    let mut t = harness(&fs, &["/r"], 110, 30);
    install_at(&mut t, at(0));
    open_filter_field(&mut t, 7);
    t.chars("7d");
    t.key(KeyCode::Enter);
    t.chars("i");
    let details = t.render();
    assert!(
        details.contains("20d ago") && details.contains("nested file"),
        "{details}"
    );
    t.key(KeyCode::Esc);
    t.chars("5f7d");
    t.key(KeyCode::Enter);
    assert!(t.settle());
    assert!(!search_rows(&t).rows.contains(&node(&t, "/r/dir/child")));
    t.chars("2R");
    install_at(&mut t, at(1));
    assert_eq!(res(&t).roots()[0].requested, Path::new("/r/dir"));
    t.chars("5");
    assert!(t.settle());
    assert!(search_rows(&t).rows.contains(&node(&t, "/r/dir/child")));
    assert_eq!(t.app().search.age, t.app().filter.age);
}

#[test]
fn invalid_age_drafts_and_stale_answers_never_replace_current_search() {
    let fs = downloads();
    let mut t = harness(&fs, &["/r"], 100, 24);
    install_at(&mut t, at(0));
    t.chars("5f7d");
    t.key(KeyCode::Enter);
    let stale = t.app().search.list.pending.unwrap();
    t.chars("f");
    ctrl(&mut t, 'u');
    t.key(KeyCode::Tab);
    t.chars("1h");
    t.key(KeyCode::Enter);
    let current = t.app().search.list.pending.unwrap();
    assert_ne!(current, stale);
    t.send(Msg::Answer(Answer {
        id: stale,
        generation: t.app().generation,
        output: Output::Search(Rows::default()),
    }));
    assert_eq!(t.app().search.list.pending, Some(current));
    assert!(t.app().search.list.rows.is_none());
    assert!(t.settle());
    let rows = search_rows(&t).clone();
    assert!(rows.rows.contains(&node(&t, "/r/future")));
    t.chars("fqrO 5");
    t.send(Msg::Paste("c\nF".into()));
    t.key(KeyCode::Enter);
    assert!(t.render().contains("qrO 5cF"));
    assert_eq!(*search_rows(&t), rows);
    t.key(KeyCode::Esc);
    assert_eq!(*search_rows(&t), rows);
    t.chars("/");
    t.send(Msg::Paste(">bad".into()));
    t.key(KeyCode::Enter);
    t.chars("c");
    assert!(t.app().search.error.is_some());
    assert!(t.app().search.age.active());
    assert_eq!(*search_rows(&t), rows);
    t.chars("/");
    ctrl(&mut t, 'u');
    t.chars("future");
    t.key(KeyCode::Enter);
    assert!(t.settle());
    assert_eq!(highlighted_path(&t), "/r/future");
    t.chars("i");
    assert!(t.render().contains("in the future"));
    t.key(KeyCode::Esc);
    t.chars("/");
    ctrl(&mut t, 'u');
    t.key(KeyCode::Enter);
    t.chars("c");
    assert!(t.app().search.list.rows.is_none());
    assert!(t.app().search.list.pending.is_none());
    assert!(t.app().selection.set.is_empty());
}

#[test]
fn a_marked_directory_includes_children_hidden_by_its_age_filter() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/dir/old", 30, 10)
        .file("/r/dir/new", 70, 40)
        .set_mtime("/r/dir", START - 10 * DAY)
        .set_mtime("/r/dir/old", START - 20 * DAY)
        .set_mtime("/r/dir/new", START);
    let mut t = harness(&fs, &["/r"], 40, 10);
    install_at(&mut t, at(0));
    t.chars(" mS");
    assert!(t.settle());
    let sort = t.app().sort;
    let measure = t.app().measure;
    let totals = t.app().selection.totals;
    assert_eq!(totals.allocated, 50);
    t.key(KeyCode::Enter);
    open_filter_field(&mut t, 7);
    t.chars("7d");
    t.key(KeyCode::Enter);
    let age = t.app().filter.age;
    assert_eq!(highlighted_path(&t), "/r/dir/old");
    assert_eq!(t.app().list_len(), 1);
    assert_eq!(t.app().selection.totals, totals);
    assert_eq!(
        t.app().selected_ancestor(node(&t, "/r/dir/new")),
        Some(node(&t, "/r/dir"))
    );

    open_filter_field(&mut t, 7);
    ctrl(&mut t, 'r');
    t.key(KeyCode::Esc);
    assert_eq!(t.app().filter.age, age);
    assert_eq!(t.app().list_len(), 1);
    open_filter_field(&mut t, 7);
    ctrl(&mut t, 'u');
    t.key(KeyCode::Enter);
    assert!(!t.app().filter.age.active());
    assert_eq!(t.app().list_len(), 2);
    assert_eq!(t.app().selection.totals, totals);
    assert_eq!(t.app().measure, measure);
    assert_eq!(t.app().sort, sort);
}

#[path = "tree_age.rs"]
mod tree_age;
