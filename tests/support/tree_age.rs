//! The same clock, scan and age bounds in Explorer, Search, text and JSON.

use super::*;
use sweep::report::{AgeSource, SortKey as ReportSort, TreeStatus, TreeTimes};
use sweep::tui::state::SortKey;
use sweep::tui::views::details;

const OLD: i64 = START - 19 * DAY;
const TODAY: i64 = START - DAY;
const ARCHIVE: &str = "/Downloads/archive";
const RECENT: &str = "/Downloads/archive/notes/today.txt";
const ALBUM: &str = "/Downloads/album";
const ISO: &str = "/Downloads/archive.iso";
const GAP: &str = "/Downloads/archive-gap";

fn archive(gap: bool) -> Arc<MemFs> {
    let fs = Arc::new(MemFs::new());
    fs.file("/Downloads/archive/data", 200 * MIB, 200 * MIB)
        .file(RECENT, 4096, 4096)
        .set_mtime("/Downloads", OLD)
        .set_mtime(ARCHIVE, OLD)
        .set_mtime("/Downloads/archive/data", OLD)
        .set_mtime("/Downloads/archive/notes", OLD)
        .set_mtime(RECENT, TODAY);

    if gap {
        fs.mkdir_all("/Downloads/archive/private")
            .set_mtime("/Downloads/archive/private", OLD)
            .fail_open("/Downloads/archive/private", libc::EACCES);
    }

    fs
}

fn controls(fs: &MemFs) {
    fs.file("/Downloads/album/photo", 250 * MIB, 250 * MIB)
        .set_mtime(ALBUM, OLD)
        .set_mtime("/Downloads/album/photo", START - 7 * DAY + 1)
        .file("/Downloads/absent/missing", 120 * MIB, 120 * MIB)
        .set_mtime("/Downloads/absent", 0)
        .set_mtime("/Downloads/absent/missing", 0)
        .file("/Downloads/ancient/old", 130 * MIB, 130 * MIB)
        .set_mtime("/Downloads/ancient", OLD)
        .set_mtime("/Downloads/ancient/old", 0);
}

fn setup(fs: &Arc<MemFs>, platform: Platform, age: AgeFilter) -> Harness {
    let cfg = Config {
        platform,
        age,
        min_size: 100 * MIB,
        ..config(&["/Downloads"])
    };
    let mut t = Harness::new(
        Engine::new(fs.clone(), 4),
        cfg,
        DriverEnv { platform, ..env() },
        120,
        18,
    );
    install_at(&mut t, at(0));
    t
}

fn set_tree(t: &mut Harness) {
    if t.app().view == View::Search {
        t.chars("f");
    } else {
        open_filter_field(t, 7);
    }

    t.key(KeyCode::Right);
    t.key(KeyCode::Enter);
    assert!(t.settle());
}

fn explorer(t: &Harness) -> &sweep::tui::listing::Listing {
    t.app().explorer.listing.as_ref().unwrap()
}

fn details_field(t: &Harness, id: NodeId, key: &str) -> String {
    details::fields(t.app(), id)
        .into_iter()
        .find(|(k, _)| *k == key)
        .unwrap()
        .1
}

fn newer() -> AgeFilter {
    AgeFilter::parse(None, Some("7d")).unwrap()
}

fn report_for(scan: &ScanResult, age: AgeFilter, top: usize) -> report::ScanReport<'_> {
    report::build_scan(
        scan,
        Options {
            age,
            min_size: 100 * MIB,
            top,
            depth: 1,
            ..Default::default()
        },
        &Meta::new("test", at(DAY as u64)),
    )
}

// Only the top-level names contain "archive". Search and a depth-one
// scan should expose the same rows as Explorer.
fn check_archive_rows(t: &Harness, age: AgeFilter, expected: &[&str], partial: usize) {
    let scan = res(t);
    assert_eq!(t.app().filter.age, age);
    assert_eq!(t.app().search.age, age);
    assert_eq!(t.app().search.min_size, 100 * MIB);
    assert_eq!(t.app().filter.min_size, 100 * MIB);
    assert_eq!(t.app().sort.key, SortKey::Size);
    assert_eq!(t.app().search.sort.key, SortKey::Size);
    let listing = explorer(t);
    let search = search_rows(t);
    assert_eq!(paths(t, &listing.rows), expected);
    assert_eq!(paths(t, &search.rows), expected);
    assert_eq!((listing.unknown_mtime, listing.partial_mtime), (1, partial));
    assert_eq!((search.unknown_mtime, search.partial_mtime), (1, partial));

    let report = report_for(&scan, age, 0);
    assert_eq!(report.schema_version, 1);
    assert!(report.totals.lower_bound);
    assert_eq!(report.totals.allocated_bytes, scan.totals().allocated);
    let root = report.roots[0].entry.as_ref().unwrap();
    let rows: Vec<_> = root.children.iter().map(|row| row.path).collect();
    assert_eq!(rows, expected);
    let counts = &report.presentation;
    assert_eq!(counts.partial_tree_mtime, partial);
    assert_eq!(
        counts.unknown_tree_mtime,
        usize::from(age.source() == AgeSource::Tree)
    );
    assert_eq!(
        counts.unknown_mtime,
        usize::from(age.source() == AgeSource::Entry)
    );
}

fn check_old_files(scan: &ScanResult) {
    let options = Options {
        age: AgeFilter::parse(Some("30d"), None).unwrap(),
        min_size: 100 * MIB,
        ..Default::default()
    };
    let files = report::build_files(scan, options, &Meta::new("test", at(0)));
    let doc = serde_json::to_value(files).unwrap();
    assert_eq!(doc["schema_version"], 1);
    assert_eq!(doc["matched"]["count"], 1);
    assert_eq!(doc["files"][0]["path"], ISO);
    assert_eq!(doc["files"][0]["modified_at"], "2025-12-31T12:00:00Z");
    assert!(doc["files"][0].get("tree_modified").is_none());
    assert_eq!(doc["presentation"]["unknown_mtime"], 1);
    assert!(doc["presentation"].get("age_source").is_none());
}

fn inspect_old_folder(t: &mut Harness) {
    // Compare both dates while the Entry filter still shows the folder.
    t.chars("s");
    assert_eq!(t.app().sort.key, SortKey::Name);
    t.chars("ss");
    assert!(t.settle());
    assert_eq!(t.app().sort.key, SortKey::TreeModified);
    assert_eq!(t.app().filter.age.source(), AgeSource::Entry);
    assert_eq!(highlighted_path(t), ARCHIVE);
    t.chars("I");
    t.key(KeyCode::Down);
    assert_eq!(t.app().details_scroll, 1);
    assert_eq!(highlighted_path(t), ARCHIVE);
    assert_eq!(details_field(t, node(t, ARCHIVE), "Contributor"), RECENT);
    t.key(KeyCode::Esc);
    t.chars("sss");
    assert!(t.settle());
    assert_eq!(t.app().sort.key, SortKey::Size);
}

#[test]
fn strict_entry_and_tree_bounds_agree_on_a_marked_folder_with_a_recent_edit() {
    let older = AgeFilter::parse(Some("7d"), None).unwrap();

    for platform in [Platform::Darwin, Platform::Linux] {
        let fs = archive(true);
        fs.file(ISO, 100 * MIB, 100 * MIB)
            .set_mtime(ISO, START - 31 * DAY)
            .file("/Downloads/archive-cutoff", 140 * MIB, 140 * MIB)
            .set_mtime("/Downloads/archive-cutoff", START - 7 * DAY)
            .file("/Downloads/archive-unknown", 160 * MIB, 160 * MIB)
            .set_mtime("/Downloads/archive-unknown", 0)
            .file("/Downloads/archive-gap/data", 150 * MIB, 150 * MIB)
            .mkdir_all("/Downloads/archive-gap/private")
            .fail_open("/Downloads/archive-gap/private", libc::EACCES)
            .set_mtime(GAP, OLD)
            .set_mtime("/Downloads/archive-gap/data", OLD)
            .set_mtime("/Downloads/archive-gap/private", OLD);
        let mut t = setup(&fs, platform, older);
        let scan = res(&t);
        let opened = fs.opened();
        check_old_files(&scan);
        assert_eq!(highlighted_path(&t), ARCHIVE);
        inspect_old_folder(&mut t);
        t.chars(" ");
        t.chars("F>100MiB archive");
        t.key(KeyCode::Enter);
        t.chars("f7d");
        t.key(KeyCode::Enter);
        assert!(t.settle());
        let marks = t.app().selection.clone();
        assert_eq!(marks.set, [node(&t, ARCHIVE)].into());
        check_archive_rows(&t, older, &[ARCHIVE, GAP, ISO], 0);

        set_tree(&mut t);
        t.chars("2");
        set_tree(&mut t);
        check_archive_rows(&t, older.with_source(AgeSource::Tree), &[ISO], 1);
        assert_eq!(t.app().selection.set, marks.set);
        assert_eq!(t.app().selection.totals, marks.totals);

        for view in [View::Explorer, View::Search] {
            if view == View::Explorer {
                open_filter_field(&mut t, 7);
            } else {
                t.chars("5f");
            }

            ctrl(&mut t, 'u');
            t.key(KeyCode::Tab);
            t.chars("7d");
            t.key(KeyCode::Enter);
            assert!(t.settle());
        }

        check_archive_rows(&t, newer().with_source(AgeSource::Tree), &[ARCHIVE], 1);
        assert_eq!(highlighted_path(&t), ARCHIVE);
        assert!(t.app().is_selected(node(&t, ARCHIVE)));
        assert_eq!(t.app().selection.totals, marks.totals);
        assert_eq!(details_field(&t, node(&t, ARCHIVE), "Contributor"), RECENT);
        assert!(
            t.render()
                .lines()
                .any(|line| line.starts_with('*') && line.contains(ARCHIVE))
        );
        assert!(Arc::ptr_eq(&scan, &res(&t)));
        assert_eq!(fs.opened(), opened);
    }
}

fn check_tree_report(scan: &ScanResult, gap: bool) {
    let age = newer().with_source(AgeSource::Tree);
    let report = report_for(scan, age, 0);
    let mut text = Vec::new();
    report::write_scan_text(&report, &mut text, &TextOptions::default()).unwrap();
    let text = String::from_utf8(text).unwrap();
    let doc = serde_json::to_value(&report).unwrap();
    let root = &doc["roots"][0]["entry"];
    let rows = root["children"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["path"], ALBUM);
    assert_eq!(rows[0]["tree_modified"]["status"], "known");
    assert_eq!(rows[0]["tree_modified"]["path"], "/Downloads/album/photo");
    assert_eq!(
        rows[0]["tree_modified"]["modified_at"],
        "2026-01-24T12:00:00.000000001Z"
    );
    let status = if gap { "partial" } else { "known" };
    let row = &rows[1];
    assert_eq!(row["path"], ARCHIVE);
    assert_eq!(row["modified_at"], "2026-01-12T12:00:00Z");
    assert_eq!(row["tree_modified"]["modified_at"], "2026-01-30T12:00:00Z");
    assert_eq!(row["tree_modified"]["status"], status);
    assert_eq!(row["tree_modified"]["path"], RECENT);
    assert!(row.get("children").is_none());
    assert!(row.get("age_context").is_none());
    assert_eq!(root["children_omitted"], 2);
    assert_eq!(root["omitted_allocated_bytes"], 250 * MIB);
    assert_eq!(doc["presentation"]["unknown_tree_mtime"], 1);
    assert_eq!(doc["presentation"]["partial_tree_mtime"], 1);
    assert!(text.contains("indeterminate: 1 unknown, 1 partial"));
    let album = text
        .find(
            "album  [tree modified: known 2026-01-24T12:00:00.000000001Z · /Downloads/album/photo]",
        )
        .unwrap();
    let archive = text
        .find(&format!(
            "archive  [tree modified: {status} 2026-01-30T12:00:00Z · {RECENT}]"
        ))
        .unwrap();
    assert!(album < archive);
    assert!(!text.contains("ancient") && !text.contains("absent"));
    let limited = report_for(scan, age, 1);
    assert_eq!(limited.presentation.unknown_tree_mtime, 1);
    assert_eq!(limited.presentation.partial_tree_mtime, 1);
    let root = limited.roots[0].entry.as_ref().unwrap();
    assert_eq!(root.children_omitted, 3);
    assert_eq!(root.omitted_allocated_bytes, 450 * MIB + 4096);
    assert_eq!(root.children.iter().next().unwrap().path, ALBUM);
    let sorted = report::build_scan(
        scan,
        Options {
            depth: 1,
            sort: ReportSort::TreeModified,
            age,
            ..Default::default()
        },
        &Meta::new("test", at(0)),
    );
    assert_eq!(
        sorted.roots[0]
            .entry
            .as_ref()
            .unwrap()
            .children
            .iter()
            .next()
            .unwrap()
            .path,
        ARCHIVE
    );
}

#[test]
fn deep_small_winner_and_partial_counts_agree_before_truncation() {
    for platform in [Platform::Darwin, Platform::Linux] {
        for gap in [false, true] {
            let fs = archive(gap);
            controls(&fs);
            let mut t = setup(&fs, platform, newer());
            let scan = res(&t);
            assert!(explorer(&t).rows.is_empty());
            assert!(explorer(&t).key.tree.is_none());
            let report = report_for(&scan, newer(), 0);
            assert!(report.roots[0].entry.as_ref().unwrap().children.is_empty());
            assert_eq!(report.presentation.unknown_mtime, 1);
            check_tree_report(&scan, gap);
            set_tree(&mut t);
            assert_eq!(t.app().sort.key, SortKey::Size);
            assert_eq!(paths(&t, &explorer(&t).rows), [ALBUM, ARCHIVE]);
            assert_eq!(
                (explorer(&t).unknown_mtime, explorer(&t).partial_mtime),
                (1, 1)
            );
            let times = explorer(&t).key.tree.clone().unwrap();
            let id = node(&t, ARCHIVE);
            let observation = times.get(&scan, id).unwrap();
            assert_eq!(
                observation.status,
                if gap {
                    TreeStatus::Partial
                } else {
                    TreeStatus::Known
                }
            );
            assert_eq!(observation.contributor.unwrap().id(), node(&t, RECENT));
            assert_eq!(details_field(&t, id, "Contributor"), RECENT);
            assert!(details_field(&t, id, "Modified").starts_with("2026-01-12"));
            assert!(details_field(&t, id, "Tree modified").contains("2026-01-30"));

            t.chars("5/>100MiB /a");
            ctrl(&mut t, 't');
            ctrl(&mut t, 'n');
            t.key(KeyCode::Enter);
            assert!(t.settle());
            assert_eq!(t.app().search.age, AgeFilter::default());
            t.chars("f");
            t.key(KeyCode::Tab);
            t.chars("7d");
            t.key(KeyCode::Right);
            t.key(KeyCode::Enter);
            assert!(t.settle());
            assert_eq!(paths(&t, &search_rows(&t).rows), [ALBUM, ARCHIVE]);
            assert_eq!(
                (search_rows(&t).unknown_mtime, search_rows(&t).partial_mtime),
                (1, 1)
            );
            assert_eq!(details_field(&t, id, "Contributor"), RECENT);
            t.chars("sss");
            assert!(t.settle());
            assert_eq!(paths(&t, &search_rows(&t).rows), [ARCHIVE, ALBUM]);
            t.chars("S");
            assert!(t.settle());
            assert_eq!(paths(&t, &search_rows(&t).rows), [ALBUM, ARCHIVE]);
            t.chars("c");
            assert!(t.settle());
            assert_eq!(t.app().search.age, AgeFilter::default());
            assert_eq!(t.app().filter.age, newer().with_source(AgeSource::Tree));
            assert_eq!(t.app().search.input, ">100MiB /a");
            assert_eq!(search_rows(&t).rows.len(), 4);
            assert_eq!(paths(&t, &search_rows(&t).rows)[3], "/Downloads/absent");
            t.chars("S");
            assert!(t.settle());
            assert_eq!(paths(&t, &search_rows(&t).rows)[3], "/Downloads/absent");
            t.chars("2sss");
            assert_eq!(paths(&t, &explorer(&t).rows), [ARCHIVE, ALBUM]);
            assert_eq!(explorer(&t).key.tree.as_ref(), Some(&times));
            t.chars("S");
            assert_eq!(paths(&t, &explorer(&t).rows), [ALBUM, ARCHIVE]);
            t.chars("c");
            assert_eq!(t.app().filter.age, AgeFilter::default());
            assert_eq!(explorer(&t).rows.len(), 4);
            assert_eq!(paths(&t, &explorer(&t).rows)[3], "/Downloads/absent");
            t.chars("S");
            assert_eq!(paths(&t, &explorer(&t).rows)[3], "/Downloads/absent");
            assert!(Arc::ptr_eq(&scan, &res(&t)));
        }
    }
}

#[test]
fn partial_with_only_old_observations_is_indeterminate_in_either_direction() {
    let fs = archive(true);
    fs.remove(RECENT);

    for bounds in [
        newer(),
        AgeFilter::parse(Some("7d"), None).unwrap(),
        range(),
    ] {
        let age = bounds.with_source(AgeSource::Tree);
        let mut t = setup(&fs, Platform::Darwin, age);
        let scan = res(&t);
        assert!(explorer(&t).rows.is_empty());
        assert_eq!(
            (explorer(&t).unknown_mtime, explorer(&t).partial_mtime),
            (0, 1)
        );
        assert!(t.render().contains("0 unknown, 1 partial"));
        let report = report_for(&scan, age, 1);
        let root = report.roots[0].entry.as_ref().unwrap();
        assert!(root.age_context && root.children.is_empty());
        assert_eq!(root.tree_modified.unwrap().status, TreeStatus::Partial);
        assert_eq!(root.tree_modified.unwrap().mtime_ns(), Some(OLD));
        assert_eq!(report.presentation.partial_tree_mtime, 2, "root and child");

        t.chars("5/archive");
        t.key(KeyCode::Enter);
        t.chars("f");
        t.chars(&bounds.older_than().unwrap_or_default());
        t.key(KeyCode::Tab);
        t.chars(&bounds.newer_than().unwrap_or_default());
        t.key(KeyCode::Right);
        t.key(KeyCode::Enter);
        assert!(t.settle());
        assert!(search_rows(&t).rows.is_empty());
        assert_eq!(search_rows(&t).partial_mtime, 1);
    }
}

#[test]
fn drafts_never_replace_rows_until_the_source_and_bounds_are_valid() {
    let fs = archive(false);
    let mut t = setup(&fs, Platform::Linux, newer());
    t.resize(40, 10);
    open_filter_field(&mut t, 7);
    t.key(KeyCode::Right);
    assert!(t.render().contains("[Tree]"));
    golden("tree-form-40x10", &t.render());
    t.key(KeyCode::Esc);
    assert_eq!(t.app().filter.age, newer());
    assert!(explorer(&t).rows.is_empty());
    open_filter_field(&mut t, 7);
    t.key(KeyCode::Right);
    t.chars("7d");
    t.key(KeyCode::Enter);
    assert!(
        t.render()
            .contains("Older duration must be < newer duration")
    );
    assert_eq!(t.app().filter.age, newer());
    assert!(explorer(&t).key.tree.is_none());
    ctrl(&mut t, 'u');
    t.key(KeyCode::Enter);
    assert!(t.app().highlighted().is_none());
    assert!(t.render().contains("Computing tree"));
    assert!(t.settle());
    assert_eq!(highlighted_path(&t), ARCHIVE);
    t.chars("5f7d");
    t.key(KeyCode::Enter);
    assert!(t.settle());
    let previous = search_rows(&t).clone();
    t.chars("f");
    t.key(KeyCode::Right);
    t.key(KeyCode::Tab);
    t.chars("1h");
    t.key(KeyCode::Enter);
    assert_eq!(&previous, search_rows(&t));
    assert_eq!(t.app().search.age.source(), AgeSource::Entry);
    t.key(KeyCode::Esc);
    assert_eq!(&previous, search_rows(&t));
    assert_eq!(t.app().filter.age.source(), AgeSource::Tree);
}

#[test]
fn rejection_of_a_parent_does_not_prune_an_older_child_or_drop_its_mark() {
    let fs = archive(false);
    let mut t = setup(&fs, Platform::Darwin, AgeFilter::default());
    t.chars(" ");
    assert!(t.settle());
    let marks = t.app().selection.clone();
    assert!(marks.set.contains(&node(&t, ARCHIVE)));
    open_filter_field(&mut t, 7);
    t.key(KeyCode::Right);
    t.chars("7d");
    t.key(KeyCode::Enter);
    assert!(t.settle());
    assert!(explorer(&t).rows.is_empty());
    t.chars("5f7d");
    t.key(KeyCode::Right);
    t.key(KeyCode::Enter);
    assert!(t.settle());
    assert_eq!(
        paths(&t, &search_rows(&t).rows),
        ["/Downloads/archive/data"]
    );
    assert_eq!(t.app().selection.set, marks.set);
    assert_eq!(t.app().selection.totals, marks.totals);
    assert_eq!(t.app().selection.local, marks.local);
    t.chars("2c");
    assert!(t.app().is_selected(node(&t, ARCHIVE)));
    assert_eq!(t.app().filter.age, AgeFilter::default());
    assert_eq!(t.app().search.age.source(), AgeSource::Tree);
}

#[test]
fn narrow_and_wide_tree_details_keep_the_full_explanation_reachable() {
    for view in [View::Explorer, View::Search] {
        let fs = archive(true);
        controls(&fs);
        let mut t = setup(&fs, Platform::Darwin, newer().with_source(AgeSource::Tree));

        if view == View::Search {
            t.chars("5/archive");
            t.key(KeyCode::Enter);
            t.chars("f");
            t.key(KeyCode::Tab);
            t.chars("7d");
            t.key(KeyCode::Right);
            t.key(KeyCode::Enter);
            assert!(t.settle());
        } else {
            t.key(KeyCode::End);
        }

        let id = node(&t, ARCHIVE);
        assert_eq!(t.app().highlighted(), Some(id));
        t.resize(40, 10);
        let frame = t.render();
        assert!(
            frame.contains("Tree Age <7d") && frame.contains("≥2026-01-30"),
            "{frame}"
        );

        if view == View::Explorer {
            golden("tree-40x10", &frame);
        } else {
            golden("tree-search-40x10", &frame);
        }

        t.chars("I");

        for (width, height) in [(40, 10), (119, 14), (120, 14), (119, 14), (120, 30)] {
            t.resize(width, height);
            assert_eq!(t.app().mode == Mode::Details, width < 120);
            assert_eq!(t.app().details_focus, width >= 120);
            t.key(KeyCode::Home);
            let mut seen = String::new();
            let (lines, page) = details::line_count(t.app(), id).unwrap();

            for _ in 0..lines.div_ceil(page) {
                seen.push_str(&t.render());
                t.key(KeyCode::PageDown);
            }

            for part in [
                "Age source",
                "Tree modified",
                "partial",
                "Contributor",
                "today.txt",
                "Time coverage",
                "Meaning",
            ] {
                assert!(
                    seen.contains(part),
                    "{width}×{height} missing {part}\n{seen}"
                );
            }

            assert_eq!(t.app().details_scroll, lines.saturating_sub(page));
            let last = t.render();
            assert!(last.contains("delete."), "{last}");
            t.key(KeyCode::End);
            assert_eq!(last, t.render());
            assert_eq!(t.app().highlighted(), Some(id));

            if view == View::Explorer && width == 120 {
                if height == 14 {
                    t.key(KeyCode::PageUp);
                    let evidence = t.render();
                    assert!(
                        evidence.contains("Contributor") && evidence.contains("today.txt"),
                        "{evidence}"
                    );
                    golden("tree-details-120x14", &evidence);
                } else {
                    golden("tree-details-120x30", &last);
                }
            }
        }
    }
}

fn hold_tree_request(t: &mut Harness) -> sweep::tui::query::Query {
    t.chars("ss");
    hold_tree_sort(t)
}

/// Hold the request before dispatch so cancellation and late delivery do
/// not depend on the worker winning a scheduling race.
fn hold_tree_sort(t: &mut Harness) -> sweep::tui::query::Query {
    use ratatui::crossterm::event::KeyEvent;
    use sweep::tui::app::Effect;
    use sweep::tui::query::Spec;

    let msg = Msg::Key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE));
    t.rt.app.update(msg, t.app().clock);
    let mut requests =
        t.rt.app
            .take_effects()
            .into_iter()
            .filter_map(|effect| match effect {
                Effect::Query(q) if matches!(q.spec, Spec::TreeTimes) => Some(q),
                _ => None,
            });
    let request = requests.next().unwrap();
    assert!(requests.next().is_none());
    assert!(t.app().highlighted().is_none());
    assert!(t.render().contains("Computing tree"));
    request
}

fn tree_sort_rows(t: &Harness) -> &[NodeId] {
    if t.app().view == View::Search {
        &search_rows(t).rows
    } else {
        &explorer(t).rows
    }
}

fn pending_album(view: View, keys: &str) -> (Harness, Answer) {
    let fs = archive(false);
    controls(&fs);
    let mut t = setup(&fs, Platform::Linux, AgeFilter::default());
    t.resize(120, 14);

    if view == View::Search {
        t.chars("5/>100MiB /a");
        ctrl(&mut t, 't');
        ctrl(&mut t, 'n');
        t.key(KeyCode::Enter);
    }

    t.chars("ss");
    assert!(t.settle());
    assert_eq!(t.app().view, view);
    assert_eq!(tree_sort_rows(&t)[0], node(&t, ALBUM));
    assert_eq!(highlighted_path(&t), ALBUM);
    t.chars(keys);
    let q = hold_tree_sort(&mut t);
    let answer = Answer {
        generation: q.generation,
        id: q.id,
        output: sweep::tui::query::execute(&q, &|| false).unwrap(),
    };
    (t, answer)
}

fn check_pending_album(t: &mut Harness, notice: &str) {
    assert!(t.app().details && t.app().details_focus);
    assert_eq!(t.app().details_scroll, 1);
    t.key(KeyCode::Home);
    let frame = t.render();
    assert!(frame.contains(notice) && frame.contains(ALBUM), "{frame}");
    assert!(t.app().highlighted().is_none());

    let view = t.app().view;
    let dir = t.app().explorer.dir;
    t.chars(" ");
    t.key(KeyCode::Enter);
    assert!(t.app().selection.set.is_empty());
    assert_eq!(t.app().view, view);
    assert_eq!(t.app().explorer.dir, dir);

    t.key(KeyCode::End);
    let bottom = t.app().details_scroll;
    t.resize(120, 18);
    let (lines, height) = details::line_count(t.app(), node(t, ALBUM)).unwrap();
    assert_eq!(t.app().details_scroll, lines.saturating_sub(height));
    assert!(t.app().details_scroll < bottom);
    t.resize(120, 14);
    t.key(KeyCode::Home);
    t.key(KeyCode::Down);
    assert_eq!(t.app().details_scroll, 1);
}

#[test]
fn pending_tree_sort_keeps_only_details_active_until_the_row_moves() {
    for view in [View::Explorer, View::Search] {
        let (mut t, answer) = pending_album(view, "Ij");
        check_pending_album(&mut t, "Computing tree");
        t.send(Msg::Answer(answer));

        if view == View::Search {
            // The harness only processes the Search answer on the next pump.
            assert!(t.app().search.list.pending.is_some());
            check_pending_album(&mut t, "Searching…");
        }

        assert!(t.settle());
        assert_eq!(paths(&t, &tree_sort_rows(&t)[..2]), [ARCHIVE, ALBUM]);
        assert_eq!(highlighted_path(&t), ALBUM);
        t.key(KeyCode::Down);
        assert_eq!(t.app().details_scroll, 2);
    }
}

#[test]
fn pending_tree_sort_respects_list_focus_and_explicit_dismissal() {
    for view in [View::Explorer, View::Search] {
        let (mut t, answer) = pending_album(view, "i");
        assert!(t.render().contains(ALBUM));
        t.send(Msg::Answer(answer));
        assert!(t.settle());
        assert!(t.app().details && !t.app().details_focus);
        t.key(KeyCode::Down);
        assert_ne!(highlighted_path(&t), ALBUM);

        let (mut t, answer) = pending_album(view, "I");
        t.key(KeyCode::Esc);
        assert!(t.app().details && !t.app().details_focus);
        t.chars("i");
        assert!(!t.app().details);
        t.send(Msg::Answer(answer));
        assert!(t.settle());
        assert_eq!(highlighted_path(&t), ALBUM);
        assert!(!t.app().details && !t.app().details_focus);
    }
}

#[test]
fn pending_tree_sort_cannot_follow_navigation_or_reopen_on_a_stale_answer() {
    for view in [View::Explorer, View::Search] {
        let (mut t, answer) = pending_album(view, "I");
        t.chars("1");
        assert_eq!(t.app().view, View::Overview);
        assert!(!t.app().details_focus);
        t.send(Msg::Answer(answer));
        assert!(t.settle());
        assert_eq!(t.app().view, View::Overview);
        assert!(!t.app().details_focus);

        let (mut t, answer) = pending_album(view, "I");
        t.chars("is");
        assert!(t.settle());
        t.key(KeyCode::Down);
        let current = highlighted_path(&t);
        assert_ne!(current, ALBUM);
        t.send(Msg::Answer(answer));
        assert_eq!(highlighted_path(&t), current);
        assert!(!t.app().details && !t.app().details_focus);
    }
}

#[test]
fn pending_tree_sort_never_transfers_details_to_a_fallback_match() {
    for view in [View::Explorer, View::Search] {
        let (mut t, answer) = pending_album(view, "I");
        t.chars("/");
        ctrl(&mut t, 'u');
        t.chars("archive");
        t.key(KeyCode::Enter);
        t.send(Msg::Answer(answer));
        assert!(t.settle());
        assert_eq!(highlighted_path(&t), ARCHIVE);
        assert!(!t.app().details && !t.app().details_focus);
    }
}

#[test]
fn pending_cancelled_failed_and_foreign_answers_cannot_lend_a_time_or_an_actionable_row() {
    use sweep::tui::query::{QueryFailure, QueryKind, execute};

    let fs = archive(false);
    let mut t = setup(&fs, Platform::Linux, AgeFilter::default());
    let first = hold_tree_request(&mut t);
    assert!(execute(&first, &|| true).is_none());
    let late = execute(&first, &|| false).unwrap();

    let answer = |id, output| {
        Msg::Answer(Answer {
            id,
            generation: first.generation,
            output,
        })
    };

    t.chars(" ");
    assert!(t.app().selection.set.is_empty());
    t.chars("sssI");
    assert_eq!(highlighted_path(&t), ARCHIVE);
    let current = hold_tree_request(&mut t);
    t.send(answer(first.id, late.clone()));
    assert!(t.app().details_focus);
    assert!(t.app().highlighted().is_none());
    let other = setup(&archive(true), Platform::Darwin, AgeFilter::default());
    t.send(answer(
        current.id,
        Output::TreeTimes(TreeTimes::build(&res(&other))),
    ));
    assert!(t.render().contains("Tree modified unavailable"));
    assert!(t.app().highlighted().is_none());
    assert!(!t.app().details && !t.app().details_focus);
    t.chars("sssI");
    let next = hold_tree_request(&mut t);
    assert!(t.app().details_focus);
    let failure = Output::Failed(QueryFailure {
        kind: QueryKind::TreeTimes,
        message: "failure".into(),
    });
    t.send(answer(next.id, failure));
    assert!(t.render().contains("Tree modified unavailable"));
    assert!(!t.app().details && !t.app().details_focus);
    t.chars("sssI");
    let next = hold_tree_request(&mut t);
    assert!(t.app().details_focus);

    // A new scan may reuse exactly the same numeric node IDs.
    fs.set_mtime(RECENT, OLD);
    t.chars("r");
    install_at(&mut t, at(0));
    t.send(answer(next.id, late));
    assert!(!t.app().details && !t.app().details_focus);
    let now = res(&t);
    assert!(!Arc::ptr_eq(&now, &first.result));
    assert_eq!(
        details_field(&t, node(&t, ARCHIVE), "Contributor"),
        "this directory"
    );
    assert!(explorer(&t).key.tree.as_ref().unwrap().belongs_to(&now));
}

#[test]
fn a_search_source_change_invalidates_the_entry_job_before_the_summary_arrives() {
    let fs = archive(true);
    let mut t = setup(&fs, Platform::Linux, AgeFilter::default());
    t.chars("5/archive");
    t.key(KeyCode::Enter);
    let stale = t.app().search.list.pending.unwrap();
    t.chars("f");
    t.key(KeyCode::Tab);
    t.chars("7d");
    t.key(KeyCode::Right);
    t.key(KeyCode::Enter);
    let old = Msg::Answer(Answer {
        id: stale,
        generation: t.app().generation,
        output: Output::Search(Rows::default()),
    });
    t.send(old);
    assert!(t.app().search.list.rows.is_none());
    assert!(t.app().highlighted().is_none());
    assert!(t.render().contains("Computing tree"));
    assert!(t.settle());
    assert_eq!(paths(&t, &search_rows(&t).rows), [ARCHIVE]);
    assert_eq!(details_field(&t, node(&t, ARCHIVE), "Contributor"), RECENT);
    assert!(explorer(&t).key.tree.is_none());
}

#[test]
fn tree_rescans_keep_the_installed_evidence_until_replaced_and_move_both_cutoffs() {
    let fs = archive(false);
    fs.set_mtime(RECENT, START - 7 * DAY + 1);
    let age = newer().with_source(AgeSource::Tree);
    let mut t = setup(&fs, Platform::Linux, age);
    let old = res(&t);
    let times = explorer(&t).key.tree.clone().unwrap();
    t.chars("5f");
    t.key(KeyCode::Tab);
    t.chars("7d");
    t.key(KeyCode::Right);
    t.key(KeyCode::Enter);
    assert!(t.settle());
    let before = paths(&t, &search_rows(&t).rows);
    assert!(before.contains(&ARCHIVE.to_owned()));

    for cancel in [true, false] {
        let mut gate = fs.gate("/Downloads");
        t.chars("r");
        gate.entered.recv_timeout(WAIT).unwrap();

        if cancel {
            ctrl(&mut t, 'c');
        } else {
            t.send(Msg::Driver(DriverEvent::Failed {
                generation: t.app().generation,
                message: "fixture failure".into(),
                interrupted: false,
            }));
        }

        gate.release();
        assert!(t.settle());
        assert!(Arc::ptr_eq(&old, &res(&t)));
        assert_eq!(explorer(&t).key.tree.as_ref(), Some(&times));
        assert_eq!(paths(&t, &search_rows(&t).rows), before);
    }

    t.chars("r");
    install_at(&mut t, at(1));
    assert!(search_rows(&t).rows.is_empty());
    assert!(explorer(&t).rows.is_empty());
    assert!(!times.belongs_to(&res(&t)));
    t.chars("2c");
    set_tree(&mut t);
    let second = explorer(&t).key.tree.clone().unwrap();
    fs.set_mtime(RECENT, TODAY);
    t.chars("R");
    install_at(&mut t, at(1));
    let current = res(&t);
    assert!(!second.belongs_to(&current));
    assert_eq!(current.roots()[0].requested, Path::new(ARCHIVE));
    t.chars("5");
    assert!(t.settle());
    assert_eq!(t.app().search.age, age);
    assert!(paths(&t, &search_rows(&t).rows).contains(&RECENT.to_owned()));
    assert_eq!(details_field(&t, node(&t, ARCHIVE), "Contributor"), RECENT);
}

#[test]
fn details_escape_raw_contributors_and_signed_tree_sort_keeps_unknown_last() {
    let fs = Arc::new(MemFs::new());
    let raw = b"/r/a/\xff\x1b\n";
    fs.mkdir_all("/r/a")
        .file_raw(raw, 1, 1)
        .set_mtime("/r/a", -1)
        .mkdir_all("/r/b")
        .set_mtime("/r/b", i64::MIN)
        .mkdir_all("/r/c")
        .set_mtime("/r/c", -1)
        .mkdir_all("/r/d")
        .set_mtime("/r/d", i64::MAX)
        .mkdir_all("/r/e")
        .set_mtime("/r/e", 0)
        .file("/r/f/time", 1, 1)
        .set_mtime("/r/f", 0)
        .mkdir_all("/r/g")
        .set_mtime("/r/g", -1);
    let mut t = ready(&fs, &["/r"], 100, 24);
    t.chars("sss");
    assert!(t.settle());
    let desc = ["/r/d", "/r/a", "/r/f", "/r/c", "/r/g", "/r/b", "/r/e"];
    let asc = ["/r/b", "/r/c", "/r/g", "/r/a", "/r/f", "/r/d", "/r/e"];
    assert_eq!(paths(&t, &explorer(&t).rows), desc);
    assert_eq!(
        details_field(&t, node(&t, "/r/a"), "Contributor"),
        report::safe(raw)
    );
    assert!(details_field(&t, node(&t, "/r/f"), "Tree modified").contains("partial"));
    assert!(t.render().contains("unknown"));
    t.chars("S");
    assert_eq!(paths(&t, &explorer(&t).rows), asc);
    t.chars("5//r/");
    ctrl(&mut t, 't');
    ctrl(&mut t, 'n');
    t.key(KeyCode::Enter);
    t.chars("sss");
    assert!(t.settle());
    assert_eq!(paths(&t, &search_rows(&t).rows), desc);
    t.chars("S");
    assert!(t.settle());
    assert_eq!(paths(&t, &search_rows(&t).rows), asc);
    t.chars("3sss");
    assert!(t.settle());
    assert_eq!(t.app().files.sort.key, SortKey::Entries);
}

#[test]
fn pending_jumps_clear_only_a_filter_that_actually_hides_the_requested_row() {
    for (target, hidden) in [(ARCHIVE, false), (RECENT, true)] {
        let fs = archive(false);
        let mut t = setup(&fs, Platform::Linux, AgeFilter::default());
        let q = hold_tree_request(&mut t);
        assert!(!t.render().contains("0 hidden"));
        let id = node(&t, target);
        t.rt.app.goto(id);
        assert_eq!(t.app().filter.min_size, 100 * MIB);
        assert!(t.app().highlighted().is_none());
        t.send(Msg::Answer(Answer {
            generation: q.generation,
            id: q.id,
            output: sweep::tui::query::execute(&q, &|| false).unwrap(),
        }));
        assert_eq!(t.app().highlighted(), Some(id));
        assert_eq!(t.app().filter.min_size == 0, hidden);
    }
}
