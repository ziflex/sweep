// Loaded only in the disposable release-profile library test build.
// Uses the native suite's existing supervisor, scan, request and adapter.
#[path = "../../tests/support/marked/tree.rs"]
mod marked_tree;

#[test]
fn perf6a_phases() {
    #[cfg(target_os = "macos")]
    const TEST: &str = "execute::fixtures::perf6a_phases";
    #[cfg(target_os = "linux")]
    const TEST: &str = "execute::linux_fixtures::perf6a_phases";

    supervise(TEST, |base| {
        for trial in 1..=3 {
            for name in ["mixed", "wide", "deep", "marks", "small", "large"] {
                let tmp = tempfile::tempdir_in(base).unwrap();
                measure_phases(tmp.path(), marked_tree::Shape::named(name), trial);
            }
        }
    });
}

fn measure_phases(wd: &Path, shape: marked_tree::Shape, trial: usize) {
    use crate::tui::query::{SelectionSpec, selection};
    use std::time::Instant;

    fs::create_dir(wd.join("home")).unwrap();
    shape.build(wd);
    let manifest = marked_tree::Manifest::inspect(wd, shape);
    let root = wd.join("root");
    #[cfg(target_os = "linux")]
    let snapshot = scan(&[&root], 2);
    #[cfg(target_os = "macos")]
    let snapshot = scan(&[&root], Reader::Bulk, 2);
    let targets = shape.roots.iter().map(|p| wd.join(p)).collect::<Vec<_>>();
    let paths = targets.iter().map(|p| p.as_path()).collect::<Vec<_>>();
    let points = snapshot.entry_points();
    let spec = SelectionSpec {
        roots: paths
            .iter()
            .map(|p| points.find(p.as_os_str().as_bytes()).unwrap())
            .collect(),
    };
    let accounting = selection(&snapshot, &spec, &|| false).unwrap();
    assert_eq!(accounting.entries as usize, shape.entries());

    let start = Instant::now();
    let req = request(&snapshot, &paths).unwrap();
    let prepare = start.elapsed();
    let selected = req.selected.clone();
    let count = req.order.len();
    assert_eq!(count, shape.entries());
    let grant = AuthorizedRequest::fixture(req);
    let cancel = CancelToken::new();
    let start = Instant::now();
    let mut adapter = Native::fixture(wd.join("home")).unwrap();
    let report = run(grant, &selected, &mut adapter, &cancel, |_| {});
    let total = start.elapsed();
    assert_eq!(report.stopped, None);
    assert_eq!(report.counts().removed, count);
    assert_eq!(report.attempts().len(), count);
    assert_eq!(adapter.times.files, shape.files);
    assert_eq!(adapter.times.listings, shape.dirs * 2);
    assert_eq!(adapter.times.calls, count);
    manifest.check(wd, true);

    let row = serde_json::json!({
        "shape": shape.name, "trial": trial, "verified": count, "phases": adapter.times,
        "selection_ns": accounting.elapsed.as_nanos(), "prepare_ns": prepare.as_nanos(),
        "executor_ns": total.as_nanos()
    });

    println!("PHASES {row}");
}
