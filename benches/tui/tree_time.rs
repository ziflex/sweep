//! Single-process samples for comparing the same immutable results across
//! revisions. See docs/performance.md for the interleaved run protocol.

use super::*;
use std::time::UNIX_EPOCH;
use sweep::report::{self, AgeFilter, Options};

/// An increasing timestamp down a single chain makes the deepest entry
/// the winner for every directory. The paths would be quadratic to cache.
fn chain(n: usize) -> Arc<ScanResult> {
    let mut b = ScanBuilder::new();
    let mut ino = 1;
    let root = b
        .add_tree(b"/r", &dir_meta(&mut ino), State::Scanned)
        .unwrap();
    let mut parent = root;

    for depth in 1..=n {
        let mut meta = dir_meta(&mut ino);
        meta.mtime += depth as i64;
        parent = b
            .add_children(
                parent,
                [ChildSpec {
                    name: b"d",
                    kind: meta.kind,
                    meta: Some(&meta),
                    state: State::Scanned,
                }],
            )
            .unwrap();
    }

    finish(b, root)
}

fn timed<T>(run: impl FnOnce() -> T) -> (u128, T) {
    let start = Instant::now();
    let result = run();
    (start.elapsed().as_nanos(), result)
}

/// Exercise the actual whole-scan Search query. Check the complete ordered
/// output against the warm-up outside the timer.
fn warm(scan: &ScanResult, spec: &SearchSpec) -> (u128, usize) {
    let query = || query::search(scan, spec, &never).unwrap().rows;
    let expected = query();
    let (elapsed, rows) = timed(query);
    assert_eq!(rows, expected);
    (elapsed, rows.len())
}

pub(super) fn measure(case: &str, n: usize) {
    let (shape, mode) = case.split_once('-').unwrap();

    let (res, offset) = match shape {
        "wide" => (wide(n), 500_000_000_000),
        "deep" => (chain(n), -1),
        _ => panic!("expected wide or deep"),
    };

    let reference =
        UNIX_EPOCH + Duration::from_nanos((BASE_NS + 86_400_000_000_000 + offset) as u64);
    let scan = Arc::into_inner(res)
        .unwrap()
        .with_timing(reference, Duration::ZERO);
    let mut sort = SearchSpec {
        tree: None,
        age: AgeFilter::default(),
        text: String::new(),
        by_path: false,
        kind: TypeFilter::All,
        min_size: 0,
        measure: Measure::Allocated,
        sort: Sort {
            key: SortKey::Modified,
            desc: true,
        },
    };
    let mut filter = SearchSpec {
        age: AgeFilter::parse(None, Some("1d")).unwrap(),
        sort: Sort {
            key: SortKey::Name,
            desc: false,
        },
        ..sort.clone()
    };
    let mut options = Options::default();

    let (build_ns, table_bytes) = match mode {
        "entry" => (0, 0),
        "tree" => {
            use sweep::report::{AgeSource, TreeTimes};

            let (elapsed, times) = timed(|| TreeTimes::build(&scan));
            assert_eq!(times.table_bytes(), scan.len() * 8);
            sort.sort.key = SortKey::TreeModified;
            sort.tree = Some(times.clone());
            filter.age = filter.age.with_source(AgeSource::Tree);
            filter.tree = Some(times.clone());
            options.age = options.age.with_source(AgeSource::Tree);
            (elapsed, times.table_bytes())
        }
        _ => panic!("expected entry or tree"),
    };

    let (sort_ns, sorted) = warm(&scan, &sort);
    assert_eq!(sorted, scan.len());
    let (filter_ns, matched) = warm(&scan, &filter);
    assert!(matched > 0);

    // Measure the synchronous directory listing separately from Search.
    let listing_ns = if shape == "wide" {
        let key = ListingKey {
            tree: sort.tree.clone(),
            generation: 1,
            dir: NodeId::from_index(1),
            measure: Measure::Allocated,
            sort: sort.sort,
            filter: Filter::default(),
            query: String::new(),
            classified: false,
        };
        let listing = || Listing::build(&scan, key.clone(), None).rows;
        let previous = listing();
        let (ns, rows) = timed(listing);
        assert_eq!(rows, previous);
        assert_eq!(rows.len(), n);
        Some(ns)
    } else {
        None
    };

    // No retained interactive table when measuring the report. Include
    // serializing the entire winner path, even at depth zero.
    drop((sort, filter));
    let meta = report::Meta::new("bench", reference);

    let json = || {
        let mut bytes = Vec::new();
        report::write_json(&mut bytes, &report::build_scan(&scan, options, &meta)).unwrap();
        bytes
    };

    let previous = json();
    let (depth_zero_ns, bytes) = timed(json);
    assert_eq!(bytes, previous);
    let doc: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let root = &doc["roots"][0]["entry"];
    assert!(root.get("children").is_none());
    assert_eq!(root.get("tree_modified").is_some(), mode == "tree");

    if shape == "deep" && mode == "tree" {
        assert_eq!(
            root["tree_modified"]["path"],
            format!("/r{}", "/d".repeat(n))
        );
    }

    println!(
        "{}",
        serde_json::json!({
            "case": case, "nodes": scan.len(), "table_bytes": table_bytes,
            "build_ns": build_ns, "sort_ns": sort_ns, "filter_ns": filter_ns,
            "matched": matched, "listing_ns": listing_ns, "depth_zero_ns": depth_zero_ns,
            "json_bytes": bytes.len()
        })
    );
}
