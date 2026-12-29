//! Whole-subtree evidence is independent of report reachability and limits.

use super::*;
use sweep::report::{AgeFilter, AgeSource, TreeStatus, TreeTimes};
use sweep::scanner::Exclude;

fn tree_options() -> Options {
    Options {
        age: AgeFilter::default().with_source(AgeSource::Tree),
        depth: 2,
        ..Default::default()
    }
}

fn read(scan: &ScanResult, options: Options) -> serde_json::Value {
    serde_json::from_str(&json(&report::build_scan(scan, options, &meta()))).unwrap()
}

#[test]
fn tree_ties_use_preorder_across_workers_and_preserve_raw_path_bytes() {
    let fs = Arc::new(MemFs::new());
    fs.mkdir_all("/r/a/deep")
        .file_raw(b"/r/a/deep/\xff\x1b", 1, 1)
        .file("/r/b/file", 1, 1)
        .link("/r/b/file", "/r/b/link")
        .set_mtime("/r", -5)
        .set_mtime("/r/a", -4)
        .set_mtime("/r/a/deep", -3)
        .mkdir_all("/r/empty")
        .set_mtime("/r/empty", i64::MIN);
    let params = ScanOptions::new(vec!["/r".into(), "/r/a".into(), "/r".into()]);
    let raw = b"/r/a/deep/\xff\x1b";
    let mut reference = None;

    for workers in [1, 2, 8] {
        let scan = Engine::new(fs.clone(), workers)
            .scan(&params, &CancelToken::new(), None)
            .unwrap()
            .with_timing(now(), Duration::ZERO);
        let options = Options {
            sort: SortKey::TreeModified,
            ..tree_options()
        };
        let doc = read(&scan, options);
        let roots = &doc["roots"];
        assert_eq!(roots[1]["status"], "covered");
        assert_eq!(roots[2]["status"], "duplicate");

        for root in roots.as_array().unwrap() {
            let evidence = &root["entry"]["tree_modified"];
            assert_eq!(evidence["status"], "known");
            assert_eq!(evidence["path"], report::json_string(raw));
            assert_eq!(evidence["path_b64"], report::b64(raw));
        }

        let children = &roots[0]["entry"]["children"];
        let b = &children[1];
        assert_eq!(b["tree_modified"]["path"], "/r/b", "self wins a tie");
        assert_eq!(b["children"][0]["tree_modified"]["path"], "/r/b/file");
        assert_eq!(b["children"][1]["tree_modified"]["path"], "/r/b/link");
        let empty = &children[2];
        assert_eq!(empty["tree_modified"]["path"], "/r/empty");
        assert_eq!(empty["tree_modified"]["modified_at"], empty["modified_at"]);
        let text = text_scan(&report::build_scan(&scan, options, &meta()), None);
        assert!(!text.contains('\x1b'));
        assert!(text.contains(&report::safe(raw)));

        if let Some(expected) = &reference {
            assert_eq!(roots, expected);
        } else {
            reference = Some(roots.clone());
        }
    }
}

#[test]
fn physical_trees_do_not_borrow_from_skipped_entries_separate_roots_or_link_targets() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/skip/recent", 1, 1)
        .mount("/r/volume", 2)
        .file("/r/volume/item", 3, 3)
        .file("/outside/file", 1, 1)
        .symlink("/r/link", "/outside/file")
        .mkdir_all("/r/dir")
        .link("/r/dir", "/r/visited")
        .set_mtime("/r", 1)
        .set_mtime("/r/dir", 2)
        .set_mtime("/r/link", 3)
        .set_mtime("/r/skip", 4)
        .set_mtime("/r/volume", 5)
        .set_mtime("/r/volume/item", 6)
        .set_mtime("/r/skip/recent", 7)
        .set_mtime("/outside/file", 8);
    let mut params = ScanOptions::new(vec!["/r".into(), "/r/skip".into()]);
    params.exclude = Exclude::new(&["skip"]).unwrap();
    let engine = Engine::new(fs.clone(), 4);

    for cross in [false, true] {
        params.cross_devices = cross;
        let scan = engine.scan(&params, &CancelToken::new(), None).unwrap();
        let before = *scan.totals();
        assert!(before.complete());
        assert_eq!(before.skipped, if cross { 2 } else { 3 });
        let doc = read(&scan, tree_options());
        let root = &doc["roots"][0]["entry"];
        let expected = if cross { "/r/volume/item" } else { "/r/link" };
        assert_eq!(root["tree_modified"]["status"], "partial");
        assert_eq!(root["tree_modified"]["path"], expected);
        assert_eq!(
            doc["roots"][1]["entry"]["tree_modified"]["path"],
            "/r/skip/recent"
        );
        assert_eq!(doc["scan"]["complete"], true);
        assert_eq!(doc["totals"]["skipped"], before.skipped);
        assert_eq!(doc["totals"]["allocated_bytes"], before.allocated);
        let children = root["children"].as_array().unwrap();

        for child in children {
            let time = &child["tree_modified"];
            assert!(child.get("modified_at").is_some());

            if child["state"] == "scanned" {
                assert_eq!(time["status"], "known");
            } else {
                assert_eq!(*time, serde_json::json!({"status": "unknown"}));
            }
        }

        assert_eq!(*scan.totals(), before);
    }

    assert!(!fs.opened().iter().any(|p| p.starts_with(b"/outside")));
}

#[test]
fn tree_gaps_are_local_and_do_not_erase_observations() {
    let fs = MemFs::new();
    fs.file("/r/no-own/child", 3, 3)
        .set_mtime("/r/no-own", 0)
        .file("/r/blocked/missing", 8, 8)
        .fail_lstat("/r/blocked/missing", libc::EACCES)
        .file("/r/vanished/gone", 8, 8)
        .vanish_on_lstat("/r/vanished/gone")
        .file("/r/stopped/hidden", 1, 1)
        .fail_open("/r/stopped", libc::EACCES)
        .set_mtime("/r/stopped", i64::MAX)
        .mkdir_all("/r/zero")
        .set_mtime("/r/zero", 0)
        .mkdir_all("/r/complete");
    let scan = scan_fs(fs, &["/r"]);
    let index = TreeTimes::build(&scan);

    let observation = |path: &str| {
        let id = scan.entry_points().find(path.as_bytes()).unwrap();
        index.get(&scan, id).unwrap()
    };

    for path in ["/r", "/r/no-own", "/r/blocked", "/r/vanished", "/r/stopped"] {
        assert_eq!(observation(path).status, TreeStatus::Partial, "{path}");
    }

    for path in ["/r/zero", "/r/blocked/missing"] {
        assert_eq!(observation(path).status, TreeStatus::Unknown);
        assert!(observation(path).contributor.is_none());
    }

    assert_eq!(observation("/r/complete").status, TreeStatus::Known);
    assert_eq!(
        observation("/r/no-own").contributor.unwrap().name_bytes(),
        b"child"
    );
    assert_eq!(observation("/r").mtime_ns(), Some(i64::MAX));
}

#[test]
fn rejected_tree_keeps_matching_descendants_only_at_reachable_depths() {
    let fs = MemFs::new();
    fs.file("/r/mixed/new", 50, 50)
        .set_mtime("/r/mixed/new", i64::MAX)
        .file("/r/mixed/old", 200, 200)
        .set_mtime("/r/mixed/old", 1)
        .set_mtime("/r/mixed", 1)
        .set_mtime("/r", 1);
    let scan = scan_fs(fs, &["/r", "/r/mixed", "/r/missing"]);
    let options = Options {
        age: AgeFilter::parse(Some("7d"), None)
            .unwrap()
            .with_source(AgeSource::Tree),
        min_size: 100,
        ..tree_options()
    };
    let doc = read(&scan, options);
    let root = &doc["roots"][0]["entry"];
    let mixed = &root["children"][0];
    assert_eq!(root["age_context"], true);
    assert_eq!(mixed["age_context"], true);
    assert_eq!(mixed["modified_at"], "1970-01-01T00:00:00.000000001Z");
    assert_eq!(mixed["tree_modified"]["path"], "/r/mixed/new");
    assert_eq!(mixed["children_omitted"], 1);
    assert_eq!(mixed["omitted_allocated_bytes"], 50);
    assert_eq!(mixed["children"][0]["name"], "old");
    assert!(mixed["children"][0].get("age_context").is_none());
    assert_eq!(doc["roots"][2]["status"], "missing");
    let shallow = read(
        &scan,
        Options {
            depth: 1,
            ..options
        },
    );
    assert!(shallow["roots"][0]["entry"].get("children").is_none());
    assert_eq!(shallow["roots"][0]["entry"]["omitted_allocated_bytes"], 250);
    assert_eq!(shallow["roots"][1]["entry"]["children"][0]["name"], "old");
    let zero = read(
        &scan,
        Options {
            depth: 0,
            ..options
        },
    );
    assert_eq!(
        zero["roots"][0]["entry"]["tree_modified"]["path"],
        "/r/mixed/new"
    );
    assert_eq!(zero["totals"], doc["totals"]);
}
