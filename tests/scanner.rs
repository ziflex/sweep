//! Scanner behaviour against the in-memory provider: the Go prototype's
//! scanner tests, ported, plus regression tests for every correctness
//! finding of the Rust rewrite. Concurrency tests synchronise with gates
//! (a reader blocks inside `open_dir` until released), not with sleeps.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use sweep::platform::{ErrClass, Kind};
use sweep::scanner::{CancelToken, Engine, Exclude, Phase, Progress, ScanError, ScanOptions};
use sweep::storage::{NodeId, RootStatus, ScanResult, State, Stats};
use sweep::testkit::MemFs;

#[path = "support/driver.rs"]
mod driver;

fn opts(roots: &[&str]) -> ScanOptions {
    ScanOptions::new(roots.iter().map(PathBuf::from).collect())
}

fn run(fs: MemFs, roots: &[&str], workers: usize) -> ScanResult {
    Engine::new(fs, workers)
        .scan(&opts(roots), &CancelToken::new(), None)
        .unwrap()
}

fn run_with(engine: &Engine<MemFs>, o: &ScanOptions) -> ScanResult {
    engine.scan(o, &CancelToken::new(), None).unwrap()
}

/// Node at `path` (exact, bytewise), searching every tree.
fn find(r: &ScanResult, path: &str) -> NodeId {
    let mut found = None;
    for &t in r.trees() {
        r.walk(t, |n| {
            if n.path() == *path {
                found = Some(n.id());
            }
            true
        });
    }
    found.unwrap_or_else(|| panic!("{path} not in result"))
}

fn stats(r: &ScanResult, path: &str) -> Stats {
    r.node(find(r, path)).stats()
}

/// Canonical text form of everything observable about a result.
fn dump(r: &ScanResult) -> String {
    let mut out = String::new();
    for &t in r.trees() {
        r.walk(t, |n| {
            let s = n.stats();
            out.push_str(&format!(
                "{} {} {} {} {} {} {:?} {:?}\n",
                n.path().display(),
                n.kind().as_str(),
                n.state().as_str(),
                n.counted(),
                n.logical(),
                n.allocated(),
                s,
                n.issues()
                    .iter()
                    .map(|i| (i.op, i.err.class, i.warning))
                    .collect::<Vec<_>>()
            ));
            true
        });
    }
    out.push_str(&format!(
        "{:?} interrupted={}\n",
        r.totals(),
        r.info().interrupted
    ));
    for root in r.roots() {
        out.push_str(&format!(
            "{:?} {:?} {:?}\n",
            root.requested,
            root.status,
            root.node.map(|n| r.node(n).path())
        ));
    }
    out
}

fn sample_fs() -> MemFs {
    let fs = MemFs::new();
    fs.mkdir_all("/data/empty");
    fs.file("/data/a.txt", 100, 4096);
    fs.file("/data/.hidden", 10, 4096);
    fs.file("/data/sub/deep/b.bin", 5000, 8192);
    fs.file("/data/sub/c.txt", 1, 4096);
    fs.file("/data/ünï cödé/file with spaces.txt", 7, 4096);
    fs.file("/data/日本語/ファイル", 3, 4096);
    fs
}

#[test]
fn read_only_modes_do_not_change_coverage_or_explicit_roots() {
    for workers in [1, 4] {
        let fs = MemFs::new();
        fs.file("/data/archive/item", 23, 4096)
            .set_mode("/data/archive", 0o555)
            .set_mode("/data/archive/item", 0o444);
        let engine = Engine::new(fs, workers);

        for roots in [&["/data"][..], &["/data/archive/item"][..]] {
            let scan = run_with(&engine, &opts(roots));
            let item = scan.node(find(&scan, "/data/archive/item"));
            assert_eq!(item.mode(), 0o444);
            assert_eq!(item.state(), State::Scanned);
            assert_eq!(scan.totals().logical, 23);
            assert!(scan.issues_in_order().is_empty());

            if roots[0] == "/data" {
                assert_eq!(scan.totals().files, 1);
                assert_eq!(scan.node(item.parent().unwrap()).mode(), 0o555);
            } else {
                // Per-kind counters count descendants of a root.
                assert_eq!(scan.totals().files, 0);
                assert!(item.parent().is_none());
            }
        }
    }
}

#[test]
fn nested_aggregation() {
    let r = run(sample_fs(), &["/data"], 4);
    let s = stats(&r, "/data");
    assert_eq!((s.files, s.dirs), (6, 5));
    assert_eq!(s.logical, 5121);
    assert_eq!(s.allocated, 5 * 4096 + 8192);
    assert_eq!(s.unique, s.allocated);
    let sub = stats(&r, "/data/sub");
    assert_eq!((sub.files, sub.dirs, sub.allocated), (2, 1, 12288));
    let empty = stats(&r, "/data/empty");
    assert_eq!(empty.entries(), 0);
    assert!(empty.complete());
    for p in [
        "/data/.hidden",
        "/data/ünï cödé/file with spaces.txt",
        "/data/日本語/ファイル",
    ] {
        find(&r, p);
    }
    assert!(r.complete());
    assert_eq!(*r.totals(), s);
}

#[test]
fn children_are_sorted_bytewise() {
    let r = run(sample_fs(), &["/data"], 3);
    let root = r.node(find(&r, "/data"));
    let names: Vec<Vec<u8>> = root
        .children()
        .map(|c| r.node(c).name_bytes().to_vec())
        .collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(names, sorted);
    assert_eq!(
        root.child(b"sub").map(|c| r.node(c).path()),
        Some(PathBuf::from("/data/sub"))
    );
    assert_eq!(root.child(b"SUB"), None);
}

fn rich_fs() -> MemFs {
    let fs = sample_fs();
    fs.file("/data/sub/h1", 50, 4096);
    fs.link("/data/sub/h1", "/data/h2");
    fs.link("/data/sub/h1", "/data/empty/h3");
    fs.mkdir_all("/data/node_modules/x");
    fs.file("/data/node_modules/x/f", 1, 4096);
    fs.mkdir_all("/data/locked");
    fs.fail_open("/data/locked", libc::EACCES);
    fs.symlink("/data/link", "/data/sub");
    for i in 0..40 {
        fs.file(&format!("/data/wide/f{i:03}"), i, 4096);
    }
    fs
}

#[test]
fn fifo_roots_and_links_remain_other_across_worker_counts() {
    special_roots_and_links(MemFs::fifo);
}

#[test]
fn socket_roots_and_links_remain_other_across_worker_counts() {
    special_roots_and_links(MemFs::socket);
}

fn special_roots_and_links(create: for<'a> fn(&'a MemFs, &str) -> &'a MemFs) {
    let roots = ["/data", "/data/a/channel", "/data/a/channel", "/direct"];

    let scan = |workers| {
        let fs = MemFs::new();
        fs.mkdir_all("/data/a");
        create(&fs, "/data/a/channel");
        fs.link("/data/a/channel", "/data/b/input.c")
            .file("/data/fifo", 8, 512);
        create(&fs, "/direct");

        run(fs, &roots, workers)
    };

    let reference = scan(1);
    let records = reference.roots();
    let channel = reference.node(find(&reference, "/data/a/channel"));
    assert_eq!(records[1].status, RootStatus::Covered);
    assert_eq!(records[2].status, RootStatus::Duplicate);
    assert_eq!(records[1].node, Some(channel.id()));
    assert_eq!(records[2].node, records[1].node);
    assert_eq!(channel.kind(), Kind::Other);
    assert_eq!(channel.link_group().unwrap().paths, 2);
    assert_eq!(
        channel.object_id(),
        reference
            .node(find(&reference, "/data/b/input.c"))
            .object_id()
    );
    assert_eq!(
        reference.node(find(&reference, "/direct")).kind(),
        Kind::Other
    );
    assert_eq!(
        reference.node(find(&reference, "/data/fifo")).kind(),
        Kind::File
    );
    assert_eq!(reference.totals().others, 2);
    assert_eq!(reference.totals().files, 1);
    assert_eq!(reference.totals().errors, 0);

    for workers in [2, 8] {
        assert_eq!(dump(&reference), dump(&scan(workers)));
    }
}

#[test]
fn deterministic_across_worker_counts() {
    let mut o = opts(&["/data"]);
    o.exclude = Exclude::new(&["node_modules"]).unwrap();
    let reference = dump(&run_with(&Engine::new(rich_fs(), 1), &o));
    for workers in [1, 2, 3, 8, 32] {
        let engine = Engine::new(rich_fs(), workers);
        for _ in 0..3 {
            let got = dump(&run_with(&engine, &o));
            assert_eq!(got, reference, "workers={workers}");
        }
    }
}

/// The coordinator polls briefly for the next listing before it blocks.
/// Whether polls succeed depends on the schedule: a chain delivers one
/// listing at a time, and a gated read leaves nothing to receive. Neither
/// may show in the result.
#[test]
fn deterministic_whether_listings_arrive_at_once_or_late() {
    let tree = || {
        let fs = Arc::new(rich_fs());
        let mut chain = String::from("/data/chain");

        for level in 0..40 {
            chain.push_str("/d");
            fs.file(&format!("{chain}/f"), level, 4096);
        }

        fs
    };

    let o = opts(&["/data"]);
    let fs = tree();
    let reference = dump(
        &Engine::new(fs.clone(), 1)
            .scan(&o, &CancelToken::new(), None)
            .unwrap(),
    );
    let reads = fs.opened().len();

    for workers in [1, 2, 3, 8, 32] {
        let engine = Engine::new(tree(), workers);
        let got = engine.scan(&o, &CancelToken::new(), None).unwrap();
        assert_eq!(dump(&got), reference, "workers={workers}");

        let fs = tree();
        let mut gate = fs.gate("/data/wide");
        let engine = Arc::new(Engine::new(fs.clone(), workers));
        let handle = engine.spawn_scan(o.clone());
        gate.entered.recv().unwrap();

        if workers > 1 {
            // Once every other directory is read, the coordinator waits for
            // the gated one alone.
            let deadline = Instant::now() + Duration::from_secs(10);
            while fs.opened().len() + 1 < reads {
                assert!(Instant::now() < deadline, "workers={workers}");
                std::thread::yield_now();
            }
        }

        gate.release();
        let got = handle.join().unwrap();
        assert_eq!(dump(&got), reference, "gated, workers={workers}");
    }
}

#[test]
fn hard_links_counted_once_first_path_owns() {
    let fs = MemFs::new();
    fs.file("/r/a", 1000, 4096);
    fs.link("/r/a", "/r/b");
    fs.link("/r/a", "/r/sub/c");
    fs.file("/r/single", 10, 4096);
    let r = run(fs, &["/r"], 4);
    let s = stats(&r, "/r");
    assert_eq!(s.allocated, 4 * 4096);
    assert_eq!(s.unique, 2 * 4096);
    assert_eq!(s.logical, 3010);
    assert!(r.node(find(&r, "/r/a")).counted());
    assert!(!r.node(find(&r, "/r/b")).counted());
    assert_eq!(stats(&r, "/r/b").unique, 0);
    assert_eq!(r.node(find(&r, "/r/a")).nlink(), 3);
}

#[test]
fn sparse_file_sizes_as_reported() {
    let fs = MemFs::new();
    fs.file("/r/sparse", 1 << 30, 4096);
    let r = run(fs, &["/r"], 2);
    let n = r.node(find(&r, "/r/sparse"));
    assert_eq!((n.logical(), n.allocated()), (1 << 30, 4096));
}

#[test]
fn symlinks_are_never_followed() {
    let fs = MemFs::new();
    fs.file("/r/real/f", 1, 4096);
    fs.symlink("/r/l1", "/r/real");
    fs.symlink("/r/l2", "/outside");
    fs.file("/outside/big", 1, 1 << 20);
    let r = run(fs, &["/r"], 2);
    let s = stats(&r, "/r");
    assert_eq!((s.files, s.symlinks), (1, 2));
    assert_eq!(r.node(find(&r, "/r/l1")).child_count(), 0);
    assert!(s.allocated < 1 << 20);
}

#[test]
fn missing_and_inaccessible_roots() {
    let fs = sample_fs();
    fs.mkdir_all("/private");
    fs.fail_lstat("/private", libc::EPERM);
    let r = run(fs, &["/nope", "/private", "/data"], 2);
    let roots = r.roots();
    assert_eq!(roots[0].status, RootStatus::Missing);
    assert!(roots[0].node.is_none());
    assert_eq!(roots[0].issue.unwrap().class(), ErrClass::Vanished);
    assert_eq!(roots[1].status, RootStatus::Inaccessible);
    assert_eq!(roots[1].issue.unwrap().class(), ErrClass::Privacy);
    assert_eq!(roots[2].status, RootStatus::Scanned);
    assert!(!r.complete());
}

#[test]
fn unreadable_directories_are_not_empty() {
    let fs = MemFs::new();
    fs.file("/r/ok/f", 1, 4096);
    fs.file("/r/denied/f", 1, 4096);
    fs.file("/r/private/f", 1, 4096);
    fs.fail_open("/r/denied", libc::EACCES);
    fs.fail_open("/r/private", libc::EPERM);
    let r = run(fs, &["/r"], 3);
    let d = r.node(find(&r, "/r/denied"));
    assert_eq!(d.state(), State::Unreadable);
    assert_eq!(d.issues()[0].class(), ErrClass::Permission);
    assert_eq!(
        r.node(find(&r, "/r/private")).issues()[0].class(),
        ErrClass::Privacy
    );
    let s = stats(&r, "/r");
    assert_eq!(s.unreadable, 2);
    assert!(!s.complete());
    assert!(!r.complete());
    assert!(stats(&r, "/r/ok").complete());
    assert_eq!(r.issue_count(), 2);
}

#[test]
fn vanished_entry_is_a_warning() {
    let fs = MemFs::new();
    fs.file("/r/keep", 1, 4096);
    fs.file("/r/gone", 1, 4096);
    fs.vanish_on_lstat("/r/gone");
    let r = run(fs, &["/r"], 2);
    let s = stats(&r, "/r");
    assert_eq!((s.files, s.warnings, s.errors), (1, 1, 0));
    assert!(r.complete());
}

#[test]
fn lstat_failure_keeps_entry_as_unreadable() {
    let fs = MemFs::new();
    fs.file("/r/a-denied", 4, 4096)
        .file("/r/z-empty", 0, 0)
        .fail_lstat("/r/a-denied", libc::EACCES);
    let r = run(fs, &["/r"], 2);
    let n = r.node(find(&r, "/r/a-denied"));
    assert_eq!(n.state(), State::Unreadable);
    assert_eq!(n.kind(), Kind::File); // from d_type
    assert!(!n.has_meta());
    assert_eq!(r.issue_count(), 1);
    assert_eq!(n.issues()[0].class(), ErrClass::Permission);
    let empty = r.node(find(&r, "/r/z-empty"));
    assert!(empty.has_meta());
    assert_eq!((empty.logical(), empty.allocated()), (0, 0));
    assert!(!r.complete());
}

#[test]
fn partial_listing_keeps_entries_read_before_failure() {
    let fs = MemFs::new();
    for i in 0..5 {
        fs.file(&format!("/r/d/f{i}"), 1, 4096);
    }
    fs.fail_listing_after("/r/d", 2, libc::EIO);
    let r = run(fs, &["/r"], 2);
    let d = r.node(find(&r, "/r/d"));
    assert_eq!(d.state(), State::Unreadable);
    assert_eq!(d.child_count(), 2);
    assert_eq!(d.issues()[0].class(), ErrClass::Other);
}

#[test]
fn filesystem_boundary() {
    let make = || {
        let fs = MemFs::new();
        fs.file("/r/f", 1, 4096);
        fs.mount("/r/mnt", 9);
        fs.file("/r/mnt/g", 1, 4096);
        fs
    };
    let r = run(make(), &["/r"], 2);
    let m = r.node(find(&r, "/r/mnt"));
    assert_eq!(m.state(), State::OtherFs);
    assert_eq!(m.child_count(), 0);
    let s = stats(&r, "/r");
    assert_eq!((s.files, s.skipped), (1, 1));
    assert!(r.complete());
    let mut o = opts(&["/r"]);
    o.cross_devices = true;
    let r = run_with(&Engine::new(make(), 2), &o);
    let s = stats(&r, "/r");
    assert_eq!((s.files, s.skipped), (2, 0));
}

/// LINUX.1a: admission checked mounts for directories only, but a
/// non-directory can be mounted too (a bind-mounted file, a mounted
/// `/dev/null`). It is another filesystem's object: skipped like a mount
/// point directory unless `--cross-devices`, never measured as local.
#[test]
fn mounted_non_directories_are_other_filesystems() {
    let make = || {
        let fs = MemFs::new();
        fs.file("/r/f", 10, 4096);
        // Same device as its parent (a bind mount within one filesystem)
        // and another device (a mounted device node).
        fs.mount_leaf("/r/same", 0, 100, 8192);
        fs.mount_leaf("/r/sub/other", 7, 1000, 16384);
        fs
    };
    let mut seen: Option<String> = None;
    for workers in [1, 2, 8] {
        let r = run(make(), &["/r"], workers);
        for p in ["/r/same", "/r/sub/other"] {
            let n = r.node(find(&r, p));
            assert_eq!(n.state(), State::OtherFs, "{p}");
            assert_eq!(n.kind(), Kind::File, "{p}");
            assert!(n.mount_point(), "{p}");
            assert!(n.is_fs_boundary(), "{p}");
            assert_eq!(n.stats().allocated, 0, "{p} contributes no size");
        }
        let s = stats(&r, "/r");
        assert_eq!((s.files, s.skipped), (1, 2));
        assert_eq!((s.logical, s.allocated, s.unique), (10, 4096, 4096));
        assert_eq!(r.node(find(&r, "/r")).fs_boundaries_below(), 2);
        assert!(r.complete(), "a skipped boundary is policy, not a gap");
        let d = dump(&r);
        match &seen {
            None => seen = Some(d),
            Some(s) => assert_eq!(s, &d, "workers {workers}"),
        }
    }

    let mut o = opts(&["/r"]);
    o.cross_devices = true;
    let r = run_with(&Engine::new(make(), 2), &o);
    for p in ["/r/same", "/r/sub/other"] {
        assert_eq!(r.node(find(&r, p)).state(), State::Scanned, "{p}");
    }
    let s = stats(&r, "/r");
    assert_eq!((s.files, s.skipped), (3, 0));
    assert_eq!(s.logical, 1110);
    assert_eq!(s.allocated, 4096 + 8192 + 16384);
}

#[test]
fn exclusions() {
    let fs = MemFs::new();
    fs.file("/r/main.go", 1, 4096);
    fs.file("/r/node_modules/a/b", 1, 4096);
    fs.file("/r/sub/node_modules/c", 1, 4096);
    fs.file("/r/build/out", 1, 4096);
    fs.file("/r/sub/build/keep", 1, 4096);
    fs.file("/r/x.log", 1, 4096);
    let engine = Engine::new(fs, 2);
    let mut o = opts(&["/r"]);
    o.exclude = Exclude::new(&["node_modules", "/r/build", "*.log"]).unwrap();
    let r = run_with(&engine, &o);
    for p in [
        "/r/node_modules",
        "/r/sub/node_modules",
        "/r/build",
        "/r/x.log",
    ] {
        let n = r.node(find(&r, p));
        assert_eq!(n.state(), State::Excluded, "{p}");
        assert_eq!(n.child_count(), 0);
    }
    let s = stats(&r, "/r");
    assert_eq!(s.files, 2); // main.go, sub/build/keep
    assert_eq!(s.skipped, 4);
    assert!(r.complete());
    // An explicitly requested root is never excluded.
    let mut o2 = opts(&["/r/node_modules"]);
    o2.exclude = o.exclude.clone();
    let r = run_with(&engine, &o2);
    assert_eq!(r.totals().files, 1);
    assert!(Exclude::new(&["["]).is_err());
}

#[test]
fn overlapping_roots_traversed_once() {
    let single_fs = sample_fs();
    let single_stats = single_fs.stats.clone();
    let single = run(single_fs, &["/data"], 4);
    let single_opens = single_stats.opens.load(std::sync::atomic::Ordering::SeqCst);

    let fs = sample_fs();
    let st = fs.stats.clone();
    let r = run(
        fs,
        &[
            "/data/sub",
            "/data",
            "/data/sub/deep",
            "/data/",
            "/data/./sub",
        ],
        4,
    );
    assert_eq!(
        st.opens.load(std::sync::atomic::Ordering::SeqCst),
        single_opens
    );
    assert_eq!(r.trees().len(), 1);
    assert_eq!(r.totals(), single.totals());
    let statuses: Vec<RootStatus> = r.roots().iter().map(|x| x.status).collect();
    assert_eq!(
        statuses,
        vec![
            RootStatus::Covered,
            RootStatus::Scanned,
            RootStatus::Covered,
            RootStatus::Duplicate,
            RootStatus::Duplicate
        ]
    );
    assert_eq!(
        r.node(r.roots()[0].node.unwrap()).path(),
        PathBuf::from("/data/sub")
    );
    assert_eq!(r.roots()[4].node, r.roots()[0].node);
}

#[test]
fn changing_ancestor_birth_does_not_duplicate_nested_traversal_or_totals() {
    for workers in [1, 3] {
        let fs = Arc::new(MemFs::new());
        fs.file("/data/parent/tree/file", 12, 16)
            .set_btime("/data/parent", 1);
        let mut gate = fs.gate("/data");
        let source = fs.clone();
        let scan = std::thread::spawn(move || {
            Engine::new(source, workers)
                .scan(
                    &opts(&["/data", "/data/parent/tree", "/data/parent/tree"]),
                    &CancelToken::new(),
                    None,
                )
                .unwrap()
        });
        gate.entered.recv_timeout(Duration::from_secs(10)).unwrap();
        fs.set_btime("/data/parent", 2);
        gate.release();
        let r = scan.join().unwrap();

        assert_eq!(r.trees().len(), 1);
        assert_eq!(r.roots()[1].status, RootStatus::Covered);
        assert_eq!(r.roots()[2].status, RootStatus::Duplicate);
        assert_eq!(r.roots()[1].node, r.roots()[2].node);
        assert_eq!(r.node(find(&r, "/data/parent")).btime_ns(), 2);
        assert_eq!(r.totals().files, 1);
        assert_eq!(r.totals().logical, 12);
        assert_eq!(fs.stats.opens.load(std::sync::atomic::Ordering::SeqCst), 3);
    }
}

#[test]
fn overlapping_roots_case_insensitive() {
    let fs = sample_fs().case_insensitive();
    let r = run(fs, &["/data", "/DATA/SUB"], 2);
    assert_eq!(r.trees().len(), 1);
    assert_eq!(r.roots()[1].status, RootStatus::Covered);
    assert_eq!(r.totals(), run(sample_fs(), &["/data"], 2).totals());
}

/// Regression (Go defect 5): the prototype found nested roots by name and
/// fell back to a separate tree on a miss, counting the bytes twice when the
/// requested spelling differed only by Unicode normalisation.
#[test]
fn overlapping_roots_unicode_normalisation_alias() {
    let make = || {
        let fs = MemFs::new().normalization_insensitive();
        fs.file("/data/caf\u{e9}/big", 1, 1_000_000);
        fs.file("/data/other", 1, 4096);
        fs
    };
    let r = run(make(), &["/data", "/data/cafe\u{301}"], 2);
    assert_eq!(r.trees().len(), 1, "{}", dump(&r));
    assert_eq!(r.roots()[1].status, RootStatus::Covered);
    assert_eq!(r.totals(), run(make(), &["/data"], 2).totals());
}

/// Firmlink-like alias: the same directory identity under two absolute
/// paths. Requested twice, it is one root; nested under an alias, covered.
#[test]
fn overlapping_roots_firmlink_alias() {
    let fs = MemFs::new();
    fs.file("/System/Volumes/Data/Users/u/f", 1, 4096);
    fs.mkdir_all("/Users");
    fs.link("/System/Volumes/Data/Users/u", "/Users/u");
    let r = run(
        fs,
        &["/Users/u", "/System/Volumes/Data/Users/u", "/Users/u/."],
        2,
    );
    let st: Vec<_> = r.roots().iter().map(|x| x.status).collect();
    assert_eq!(
        st,
        vec![
            RootStatus::Scanned,
            RootStatus::Duplicate,
            RootStatus::Duplicate
        ]
    );
    assert_eq!(r.totals().files, 1);
}

#[test]
fn nested_root_not_reached_gets_own_tree() {
    let fs = MemFs::new();
    fs.file("/r/a", 1, 4096);
    fs.file("/r/skip/b", 1, 4096);
    fs.file("/r/skip/deeper/c", 1, 4096);
    let engine = Engine::new(fs, 2);
    let mut o = opts(&["/r", "/r/skip", "/r/skip/deeper"]);
    o.exclude = Exclude::new(&["/r/skip"]).unwrap();
    let r = run_with(&engine, &o);
    let st: Vec<_> = r.roots().iter().map(|x| x.status).collect();
    assert_eq!(
        st,
        vec![
            RootStatus::Scanned,
            RootStatus::Scanned,
            RootStatus::Covered
        ]
    );
    assert_eq!(r.trees().len(), 2);
    assert_eq!(r.totals().files, 3);
    assert_eq!(r.totals().allocated, 3 * 4096);
}

#[test]
fn nested_root_across_filesystem_boundary() {
    let fs = MemFs::new();
    fs.file("/r/f", 1, 4096);
    fs.mount("/r/mnt", 7);
    fs.file("/r/mnt/g", 1, 4096);
    let r = run(fs, &["/r", "/r/mnt"], 2);
    assert_eq!(r.roots()[1].status, RootStatus::Scanned);
    assert_eq!(r.totals().files, 2);
    assert_eq!(r.trees().len(), 2);
}

#[test]
fn nested_file_root_is_covered_not_double_counted() {
    let fs = MemFs::new();
    fs.file("/r/big", 1, 1_000_000);
    let r = run(fs, &["/r", "/r/big"], 2);
    assert_eq!(r.roots()[1].status, RootStatus::Covered);
    assert_eq!(r.totals().allocated, 1_000_000);
}

#[test]
fn hard_links_across_roots() {
    let fs = MemFs::new();
    fs.file("/a/f", 1, 4096);
    fs.mkdir_all("/b");
    fs.link("/a/f", "/b/g");
    let r = run(fs, &["/a", "/b"], 2);
    assert_eq!(r.totals().allocated, 8192);
    assert_eq!(r.totals().unique, 4096);
}

/// Regression (Go defect 6): identity, not the observed link count, decides
/// unique attribution. The first sighting reports nlink=1, the link is
/// created before the second sighting.
#[test]
fn hard_link_created_during_scan_counted_once() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/z/f", 1, 4096);
    fs.mkdir_all("/r/a");
    // Workers=1 and LIFO admission: /r/z is read before /r/a.
    let mut gate = fs.gate("/r/a");
    let fs2 = fs.clone();
    let t = std::thread::spawn(move || {
        let engine = Engine::new(fs2, 1);
        engine
            .scan(&opts(&["/r"]), &CancelToken::new(), None)
            .unwrap()
    });
    gate.entered.recv().unwrap();
    fs.link("/r/z/f", "/r/a/g");
    gate.release();
    let r = t.join().unwrap();
    assert_eq!(
        r.node(find(&r, "/r/z/f")).nlink(),
        1,
        "first sighting saw one link"
    );
    assert_eq!(r.totals().allocated, 8192);
    assert_eq!(r.totals().unique, 4096);
}

/// Regression (Go defect 7): a directory renamed during the scan from a
/// not-yet-read location into a read one is not counted twice.
#[test]
fn directory_renamed_during_scan_not_double_counted() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/b/sub/f1", 1, 100_000);
    fs.file("/r/b/sub/f2", 1, 100_000);
    fs.modify("/r/b/sub", 4096);
    fs.mkdir_all("/r/a");
    // One worker holds /r/a before listing it; the other lists /r/b (sub is
    // admitted) and holds /r/b/sub. Independent of dispatch order.
    let mut gate_a = fs.gate("/r/a");
    let mut gate_sub = fs.gate("/r/b/sub");
    let fs2 = fs.clone();
    let t = std::thread::spawn(move || {
        Engine::new(fs2, 2)
            .scan(&opts(&["/r"]), &CancelToken::new(), None)
            .unwrap()
    });
    gate_a.entered.recv().unwrap();
    gate_sub.entered.recv().unwrap();
    // Move sub under /r/a before /r/a is listed.
    fs.rename("/r/b/sub", "/r/a/sub");
    gate_a.release();
    gate_sub.release();
    let r = t.join().unwrap();
    assert_eq!(r.totals().allocated, 4096, "{}", dump(&r));
    assert_eq!(r.totals().unique, 4096);
    assert_eq!(r.totals().logical, 4096);
    assert_eq!(r.totals().dirs, 3);
    let moved = r.node(find(&r, "/r/a/sub"));
    // Skipped as already claimed, then the claim could not be read. The
    // contents were counted nowhere, so the new location says so as well.
    assert_eq!(moved.state(), State::Unreadable, "{}", dump(&r));
    assert_eq!(moved.allocated(), 4096); // still available for display
    assert!(!moved.counted());
    assert_eq!(moved.stats().allocated, 0);
    assert!(moved.issues()[0].warning);
    assert!(moved.issues().iter().any(|i| !i.warning));
    // The old location vanished before it was read: explicit, not silent.
    assert_eq!(r.node(find(&r, "/r/b/sub")).state(), State::Unreadable);
    assert!(!r.complete());
    // Neither parent presents its total as exact.
    assert!(!stats(&r, "/r/a").complete());
    assert!(!stats(&r, "/r/b").complete());

    // Consumers walking individual nodes must agree with the scan.
    let cls = sweep::classify::classify(&r, &Default::default(), 1, &|| false).unwrap();
    let summary = sweep::classify::Summary::compute(&r, &cls, &|| false).unwrap();
    assert_eq!(summary.unclassified().allocated, 4096);
    assert_eq!(summary.unclassified().incomplete, 2);

    let selection = sweep::tui::query::SelectionSpec {
        roots: r.trees().to_vec(),
    };
    let selected = sweep::tui::query::selection(&r, &selection, &|| false).unwrap();
    assert_eq!(selected.unique, 4096);
}

/// The same race ended by cancellation: the claim is never read, so the
/// directory found at its new path is unread work, not a policy skip.
#[test]
fn directory_renamed_then_cancelled_is_not_scanned_at_its_new_path() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/b/sub/f1", 1, 100_000);
    fs.file("/r/a/later/f", 1, 4096);
    fs.modify("/r/b/sub", 4096);
    let mut gate_a = fs.gate("/r/a");
    let gate_sub = fs.gate("/r/b/sub");
    // Entered only after the listing of /r/a was committed.
    let gate_later = fs.gate("/r/a/later");
    let engine = Arc::new(Engine::new(fs.clone(), 2));
    let handle = engine.spawn_scan(opts(&["/r"]));
    gate_a.entered.recv().unwrap();
    gate_sub.entered.recv().unwrap();
    fs.rename("/r/b/sub", "/r/a/sub");
    gate_a.release();
    gate_later.entered.recv().unwrap();
    handle.cancel();
    let r = handle.join().unwrap();
    assert!(r.info().interrupted);
    assert_eq!(
        r.node(find(&r, "/r/a/sub")).state(),
        State::NotScanned,
        "{}",
        dump(&r)
    );
    assert_eq!(r.node(find(&r, "/r/b/sub")).state(), State::NotScanned);
    assert_eq!(r.totals().allocated, 4096);
    assert_eq!(r.totals().unique, 4096);
    assert_eq!(r.totals().not_scanned, 3);
    assert!(!stats(&r, "/r/a").complete());
    drop((gate_sub, gate_later));
}

/// All three names occur in one sorted listing. Only the first owns the
/// directory and its partial contents, but all three lack full coverage.
#[test]
fn every_alias_inherits_a_partial_directory_read() {
    for workers in [1, 4] {
        let fs = MemFs::new();
        fs.file("/r/a/one", 1, 4096)
            .file("/r/a/two", 1, 4096)
            .link("/r/a", "/r/b")
            .link("/r/a", "/r/c")
            .fail_listing_after("/r/a", 1, libc::EIO);
        fs.modify("/r/a", 512);

        let r = run(fs, &["/r"], workers);
        let owner = r.node(find(&r, "/r/a"));
        assert_eq!(owner.state(), State::Unreadable);
        assert_eq!(owner.child_count(), 1);

        for path in ["/r/b", "/r/c"] {
            let alias = r.node(find(&r, path));
            assert_eq!(alias.state(), State::Unreadable);
            assert_eq!(alias.stats().allocated, 0);
            assert!(!alias.counted());
        }

        let totals = r.totals();
        assert_eq!((totals.dirs, totals.files, totals.unreadable), (1, 1, 3));
        assert_eq!((totals.allocated, totals.unique), (4608, 4608));
        assert!(!r.complete());
    }
}

/// Control for the tests above: when the path that claimed a directory
/// was read, the second path stays a policy skip and every total is exact.
/// Which of two paths reads a shared directory follows the order their
/// parents were listed in. The totals do not.
#[test]
fn an_alias_of_a_read_directory_stays_a_policy_skip() {
    for workers in [1, 2, 8] {
        let fs = MemFs::new();
        fs.file("/r/x/d/f", 1, 4096);
        fs.mkdir_all("/r/y");
        fs.link("/r/x/d", "/r/y/d");
        let r = run(fs, &["/r"], workers);
        let states = [
            r.node(find(&r, "/r/x/d")).state(),
            r.node(find(&r, "/r/y/d")).state(),
        ];
        assert!(
            states == [State::Scanned, State::AlreadyVisited]
                || states == [State::AlreadyVisited, State::Scanned],
            "{}",
            dump(&r)
        );
        assert!(r.complete());
        assert_eq!(r.totals().files, 1);
        assert_eq!(r.totals().allocated, 4096);
        assert_eq!(r.totals().skipped, 1);
        assert_eq!(r.totals().warnings, 1);
        assert_eq!(r.totals().errors, 0);
    }
}

/// Regression (Go defect 3): a directory replaced by a symbolic link between
/// discovery and reading is not traversed at the link's destination.
#[test]
fn directory_replaced_by_symlink_is_not_followed() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/a/f", 1, 4096);
    fs.file("/outside/huge", 1, 1 << 30);
    let mut gate = fs.gate("/r/a");
    let fs2 = fs.clone();
    let t = std::thread::spawn(move || {
        Engine::new(fs2, 2)
            .scan(&opts(&["/r"]), &CancelToken::new(), None)
            .unwrap()
    });
    gate.entered.recv().unwrap();
    fs.replace_with_symlink("/r/a", "/outside");
    gate.release();
    let r = t.join().unwrap();
    let a = r.node(find(&r, "/r/a"));
    assert_eq!(a.state(), State::Unreadable);
    assert_eq!(a.issues()[0].class(), ErrClass::Changed);
    assert!(r.totals().allocated < 1 << 30);
    assert!(!fs.opened().iter().any(|p| p.starts_with(b"/outside")));
}

/// An intermediate component replaced by a symlink is rejected too.
#[test]
fn intermediate_component_replaced_by_symlink() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/a/b/f", 1, 4096);
    fs.file("/elsewhere/b/huge", 1, 1 << 30);
    let mut gate = fs.gate("/r/a/b");
    let fs2 = fs.clone();
    let t = std::thread::spawn(move || {
        Engine::new(fs2, 2)
            .scan(&opts(&["/r"]), &CancelToken::new(), None)
            .unwrap()
    });
    gate.entered.recv().unwrap();
    fs.replace_with_symlink("/r/a", "/elsewhere");
    gate.release();
    let r = t.join().unwrap();
    assert_eq!(
        r.node(find(&r, "/r/a/b")).issues()[0].class(),
        ErrClass::Changed
    );
    assert!(r.totals().allocated < 1 << 30);
}

#[test]
fn directory_identity_change_is_detected() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/a/f", 1, 4096);
    let mut gate = fs.gate("/r/a");
    let fs2 = fs.clone();
    let t = std::thread::spawn(move || {
        Engine::new(fs2, 2)
            .scan(&opts(&["/r"]), &CancelToken::new(), None)
            .unwrap()
    });
    gate.entered.recv().unwrap();
    fs.replace_dir("/r/a");
    gate.release();
    let r = t.join().unwrap();
    let a = r.node(find(&r, "/r/a"));
    assert_eq!(a.state(), State::Unreadable);
    assert_eq!(a.issues()[0].class(), ErrClass::Changed);
}

/// Regression (Go defect 4): a requested final symlink is recorded as a
/// symlink, not silently replaced by a scan of its destination.
#[test]
fn root_symlink_is_not_followed() {
    let fs = MemFs::new();
    fs.file("/target/big", 1, 1 << 20);
    fs.symlink("/r/link", "/target");
    let r = run(fs, &["/r/link"], 2);
    let root = &r.roots()[0];
    assert_eq!(root.status, RootStatus::Scanned);
    let n = r.node(root.node.unwrap());
    assert_eq!(n.kind(), Kind::Symlink);
    assert_eq!(n.issues()[0].class(), ErrClass::SymlinkNotFollowed);
    assert!(n.issues()[0].warning);
    assert_eq!(r.totals().allocated, 0);
    assert!(r.complete());
}

#[test]
fn ordinary_interactive_scans_keep_requested_aliases_without_a_preview() {
    for workers in [1, 4] {
        let fs = MemFs::new();
        fs.file("/data/sub/item", 1, 4096)
            .symlink("/alias", "/data");
        let engine = Arc::new(Engine::new(fs, workers));
        let result = engine
            .spawn_scan(opts(&["/alias/sub", "/data/sub", "/data"]))
            .join()
            .unwrap();
        assert_eq!(result.roots()[0].requested, PathBuf::from("/alias/sub"));
        assert_eq!(result.roots()[0].node, result.roots()[1].node);
        assert_eq!(result.totals().allocated, 4096);
        assert_eq!(engine.provider().opened().len(), 2);
    }
}

#[test]
fn root_with_symlinked_parent_is_resolved() {
    let fs = MemFs::new();
    fs.file("/data/sub/f", 1, 4096);
    fs.symlink("/alias", "/data");
    let r = run(fs, &["/alias/sub"], 2);
    assert_eq!(r.roots()[0].path, Some(PathBuf::from("/data/sub")));
    assert_eq!(r.totals().files, 1);
}

#[test]
fn root_is_a_file() {
    let fs = MemFs::new();
    fs.file("/r/f", 3, 4096);
    let r = run(fs, &["/r/f"], 2);
    let n = r.node(r.trees()[0]);
    assert_eq!((n.kind(), n.allocated()), (Kind::File, 4096));
    assert!(r.complete());
}

#[test]
fn non_utf8_names_round_trip() {
    let fs = MemFs::new();
    fs.mkdir_all("/r");
    fs.file_raw(b"/r/bad\xff\xfename", 1, 4096);
    let r = run(fs, &["/r"], 2);
    let root = r.node(r.trees()[0]);
    let c = r.node(root.children().next().unwrap());
    assert_eq!(c.name_bytes(), b"bad\xff\xfename");
    let mut p = Vec::new();
    c.path_bytes(&mut p);
    assert_eq!(p, b"/r/bad\xff\xfename");
}

#[test]
fn bounded_concurrency() {
    for workers in [1, 3, 8] {
        let fs = MemFs::new();
        for d in 0..20 {
            for f in 0..25 {
                fs.file(&format!("/r/d{d}/f{f}"), 1, 4096);
            }
        }
        let st = fs.stats.clone();
        let r = run(fs, &["/r"], workers);
        assert!(st.open_max.load(std::sync::atomic::Ordering::SeqCst) <= workers);
        assert_eq!(r.totals().files, 500);
    }
}

/// `--workers` is refused above the limit before an engine exists. A caller
/// of the library that asks for more gets the limit, never an abort.
#[test]
fn the_pool_never_exceeds_its_limit() {
    use sweep::scanner::MAX_WORKERS;

    let fs = MemFs::new();
    fs.file("/r/d/f", 1, 4096);
    let engine = Engine::new(fs, usize::MAX);
    assert_eq!(engine.workers(), MAX_WORKERS);
    assert_eq!(engine.live_threads(), MAX_WORKERS);
    let r = run_with(&engine, &opts(&["/r"]));
    assert!(r.complete());
    assert_eq!(r.info().workers, MAX_WORKERS);
    assert_eq!(Engine::new(MemFs::new(), 0).workers(), 1);
}

/// Two sparse files can each report a logical size close to the largest
/// value. Their sum stays at that value instead of wrapping to a small one.
#[test]
fn byte_totals_saturate_instead_of_wrapping() {
    let mut dumps = Vec::new();

    for workers in [1, 4] {
        let fs = MemFs::new();
        fs.file("/r/a/sparse", u64::MAX - 10, 4096);
        fs.file("/r/b/sparse", u64::MAX - 10, 8192);
        let r = run(fs, &["/r"], workers);
        assert!(r.complete());
        assert_eq!(stats(&r, "/r/a").logical, u64::MAX - 10);
        assert_eq!(stats(&r, "/r").logical, u64::MAX);
        assert_eq!(r.totals().logical, u64::MAX);
        // Figures that fit are still exact.
        assert_eq!(r.totals().allocated, 12_288);
        dumps.push(dump(&r));
    }

    assert_eq!(dumps[0], dumps[1]);
}

#[test]
fn large_hard_link_totals_saturate_in_reports_and_classification() {
    use sweep::{classify, report};

    for workers in [1, 4] {
        let fs = MemFs::new();
        fs.file("/r/a", 1 << 62, 1 << 62)
            .link("/r/a", "/r/b")
            .link("/r/a", "/r/c")
            .link("/r/a", "/r/d");
        let r = run(fs, &["/r"], workers);
        assert_eq!(r.totals().allocated, u64::MAX);
        assert_eq!(r.totals().unique, 1 << 62);

        let meta = report::Meta::new("test", std::time::UNIX_EPOCH);
        let files = report::build_files(&r, report::Options::default(), &meta);
        assert_eq!(files.matched.count, 4);
        assert_eq!(files.matched.allocated_bytes, u64::MAX);

        let cls = classify::classify(&r, &Default::default(), 1, &|| false).unwrap();
        let rows = classify::unclassified_locations(&r, &cls, 0, &|| false).unwrap();
        assert_eq!(rows[0].node, r.trees()[0]);
        assert_eq!(rows[0].unclassified_allocated, u64::MAX);
    }
}

#[test]
fn progress_reports_final_snapshot() {
    let engine = Engine::new(sample_fs(), 2);
    let mut last = Progress::default();
    let mut cb = |p: &Progress| last = p.clone();
    engine
        .scan(&opts(&["/data"]), &CancelToken::new(), Some(&mut cb))
        .unwrap();
    assert!(last.done);
    assert_eq!(last.entries, 11);
    assert_eq!(last.dirs_read, 6);
}

#[test]
fn cancelled_before_start() {
    let engine = Engine::new(sample_fs(), 2);
    let token = CancelToken::new();
    token.cancel();
    let r = engine.scan(&opts(&["/data"]), &token, None).unwrap();
    assert!(r.info().interrupted);
    assert!(!r.complete());
    assert_eq!(r.roots()[0].status, RootStatus::NotScanned);
}

/// The binary shares a process token with work on the pool. A cancellation
/// from another thread must wake both waiters while both reads remain held.
#[test]
fn shared_interrupt_wakes_scan_and_discovery() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/held/data", 1, 4096);
    let gate = fs.gate("/r/held");
    let engine = Engine::new(fs, 2);
    let cancel = CancelToken::new();
    let signal = cancel.clone();
    let wait = Duration::from_secs(5);
    let (entered, ready) = crossbeam_channel::bounded(1);
    let (release, held) = crossbeam_channel::bounded::<()>(0);
    let (done, result) = crossbeam_channel::bounded(1);
    std::thread::scope(|scope| {
        let mut gate = gate;
        scope.spawn(|| {
            done.send(engine.scan(&opts(&["/r"]), &cancel, None))
                .unwrap()
        });
        gate.entered.recv_timeout(wait).unwrap();
        let discovery = scope.spawn(|| {
            engine.run_blocking(&cancel, move || {
                entered.send(()).unwrap();
                held.recv_timeout(wait)
            })
        });
        ready.recv_timeout(wait).unwrap();
        signal.cancel();
        let partial = result.recv_timeout(wait).unwrap().unwrap();
        assert!(partial.info().interrupted && !partial.complete());
        assert_eq!(
            partial.node(find(&partial, "/r/held")).state(),
            State::NotScanned
        );
        assert!(matches!(
            discovery.join().unwrap(),
            Err(ScanError::Interrupted)
        ));
        assert_eq!(engine.busy_threads(), 2);
        drop(release);
        gate.release();
    });
}

fn wide_tree(fs: &MemFs) {
    for d in 0..30 {
        for f in 0..5 {
            fs.file(&format!("/r/d{d:02}/f{f}"), 1, 4096);
        }
    }
}

/// Regression (Go defects 1 and 2): cancellation at the moment a given
/// directory is being read. Whatever the moment, every directory reported
/// `scanned` was really listed, every other one is `not_scanned`
/// (never silently complete), and nothing changes after the scan returned.
#[test]
fn cancellation_at_every_directory_is_coherent() {
    for d in [0, 7, 15, 29] {
        let fs = Arc::new(MemFs::new());
        wide_tree(&fs);
        let gated = format!("/r/d{d:02}");
        let mut gate = fs.gate(&gated);
        let engine = Arc::new(Engine::new(fs.clone(), 3));
        let handle = engine.spawn_scan(opts(&["/r"]));
        gate.entered.recv().unwrap();
        handle.cancel();
        let t0 = Instant::now();
        let r = handle.join().unwrap();
        assert!(
            t0.elapsed() < Duration::from_secs(2),
            "cancellation must not wait for blocked reads"
        );
        assert!(r.info().interrupted);
        assert!(!r.complete());
        let before = dump(&r);

        let opened: Vec<PathBuf> = fs
            .opened()
            .into_iter()
            .map(|p| PathBuf::from(std::ffi::OsString::from(String::from_utf8(p).unwrap())))
            .collect();
        let mut scanned = 0;
        r.walk(r.trees()[0], |n| {
            if n.is_dir() {
                match n.state() {
                    State::Scanned => {
                        assert!(
                            opened.contains(&n.path()),
                            "{} scanned but never read",
                            n.path().display()
                        );
                        scanned += 1;
                    }
                    State::NotScanned => {}
                    s => panic!("unexpected state {s:?}"),
                }
            }
            true
        });
        let gated_node = r.node(find(&r, &gated));
        assert_eq!(gated_node.state(), State::NotScanned);
        assert_eq!(r.totals().not_scanned as usize + scanned, 31);

        // Let the blocked read finish: its late result must be discarded.
        gate.release();
        let deadline = Instant::now() + Duration::from_secs(5);
        while engine.busy_threads() > 0 && Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert_eq!(dump(&r), before);
        // The engine is still healthy.
        let again = engine
            .scan(&opts(&["/r"]), &CancelToken::new(), None)
            .unwrap();
        assert!(again.complete());
        assert_eq!(again.totals().files, 150);
    }
}

/// Repeated cancelled scans while a read is permanently blocked: threads,
/// descriptors and queued work stay bounded by the pool size.
#[test]
fn repeated_cancelled_scans_stay_bounded() {
    let fs = Arc::new(MemFs::new());
    wide_tree(&fs);
    fs.file("/r/stuck/f", 1, 4096);
    let mut gate = fs.gate("/r/stuck");
    let workers = 2;
    let engine = Arc::new(Engine::new(fs.clone(), workers));
    for i in 0..40 {
        let handle = engine.spawn_scan(opts(&["/r"]));
        // Cancel once the stuck read is reached, or right away when every
        // thread is already blocked by earlier scans.
        let _ = gate
            .entered
            .recv_timeout(Duration::from_millis(if i < workers { 2000 } else { 5 }));
        handle.cancel();
        let r = handle.join().unwrap();
        assert!(r.info().interrupted || r.complete());
        assert_eq!(engine.live_threads(), workers);
        assert!(engine.busy_threads() <= workers);
        assert!(fs.stats.open_now.load(std::sync::atomic::Ordering::SeqCst) <= workers);
    }
    gate.release();
    let r = engine
        .scan(&opts(&["/r"]), &CancelToken::new(), None)
        .unwrap();
    assert!(r.complete(), "{}", dump(&r));
    assert_eq!(r.totals().files, 151);
    assert_eq!(engine.live_threads(), workers);
}

#[test]
fn stalled_reads_are_reported() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/slow/f", 1, 4096);
    let mut gate = fs.gate("/r/slow");
    let engine = Engine::new(fs.clone(), 2);
    let mut o = opts(&["/r"]);
    o.progress_interval = Duration::from_millis(5);
    o.stall_threshold = Duration::from_millis(20);
    let mut seen = None;
    let mut cb = |p: &Progress| {
        if seen.is_none()
            && let Some(s) = p.stalled.first()
        {
            seen = Some(s.path.clone());
            gate.release();
        }
    };
    let r = engine.scan(&o, &CancelToken::new(), Some(&mut cb)).unwrap();
    assert_eq!(seen, Some(PathBuf::from("/r/slow")));
    assert!(r.complete());
}

/// A scan that cannot get a thread says what it waits for. Every thread is
/// held by a read of a cancelled scan, as a privacy prompt or a hung mount
/// holds it. The next scan gets its first roots into the queue and has the
/// next one refused, and reports all of them instead of an empty list.
#[test]
fn a_scan_behind_a_blocked_pool_reports_what_it_waits_for() {
    for workers in [1, 2, 4] {
        let fs = Arc::new(MemFs::new());
        fs.file("/held/f", 1, 4096);
        let roots: Vec<String> = (0..=workers).map(|i| format!("/r{i}")).collect();

        for root in &roots {
            fs.file(&format!("{root}/f"), 1, 4096);
        }

        let mut gate = fs.gate("/held");
        let engine = Arc::new(Engine::new(fs.clone(), workers));

        for _ in 0..workers {
            let abandoned = engine.spawn_scan(opts(&["/held"]));
            gate.entered.recv().unwrap();
            abandoned.cancel();
            assert!(abandoned.join().unwrap().info().interrupted);
        }

        assert_eq!(engine.busy_threads(), workers);
        let names: Vec<&str> = roots.iter().map(String::as_str).collect();
        let mut o = opts(&names);
        o.progress_interval = Duration::from_millis(1);
        o.stall_threshold = Duration::ZERO;
        let expected: Vec<PathBuf> = roots.iter().map(PathBuf::from).collect();
        let mut seen = None;

        let mut cb = |p: &Progress| {
            if seen.is_some() {
                return;
            }

            let mut waiting: Vec<PathBuf> = p.stalled.iter().map(|s| s.path.clone()).collect();
            waiting.sort();

            // Give up rather than hang when the report never comes.
            if waiting == expected || p.elapsed > Duration::from_secs(20) {
                assert_eq!(p.phase, Phase::Resolving);
                seen = Some(waiting);
                gate.release();
            }
        };

        let r = engine.scan(&o, &CancelToken::new(), Some(&mut cb)).unwrap();
        assert_eq!(seen, Some(expected), "{workers} workers");
        assert!(r.complete(), "{}", dump(&r));
        assert_eq!(r.totals().files, workers as u64 + 1);
    }
}

#[test]
fn deep_tree_does_not_overflow() {
    let fs = MemFs::new();
    let mut p = String::from("/r");
    for _ in 0..3000 {
        p.push_str("/d");
    }
    fs.file(&format!("{p}/f"), 1, 4096);
    let r = run(fs, &["/r"], 4);
    assert_eq!(r.totals().dirs, 3000);
    assert_eq!(r.totals().files, 1);
}

// ---------------------------------------------- namespace vs allocation identity

/// Status and bound path of every requested root.
fn root_view(r: &ScanResult) -> Vec<(RootStatus, Option<PathBuf>)> {
    r.roots()
        .iter()
        .map(|x| (x.status, x.node.map(|n| r.node(n).path())))
        .collect()
}

fn hard_link_pair() -> MemFs {
    let fs = MemFs::new();
    fs.file("/d/a.txt", 8, 4096);
    fs.link("/d/a.txt", "/d/b.txt");
    fs
}

/// Regression (review 1R.a): two hard links are two namespace entries. Both
/// are represented; their shared allocation is unique once.
#[test]
fn requested_hard_links_are_distinct_entries() {
    for order in [["/d/a.txt", "/d/b.txt"], ["/d/b.txt", "/d/a.txt"]] {
        let r = run(hard_link_pair(), &order, 2);
        assert_eq!(
            root_view(&r),
            vec![
                (RootStatus::Scanned, Some(PathBuf::from(order[0]))),
                (RootStatus::Scanned, Some(PathBuf::from(order[1]))),
            ],
            "{}",
            dump(&r)
        );
        assert_eq!(r.trees().len(), 2);
        let t = r.totals();
        assert_eq!((t.logical, t.allocated, t.unique), (16, 8192, 4096));
        // Deterministic owner, independent of request order: first in
        // preorder over trees sorted by path.
        assert!(r.node(find(&r, "/d/a.txt")).counted());
        assert!(!r.node(find(&r, "/d/b.txt")).counted());
    }
}

/// Alias spellings of one entry are one entry.
#[test]
fn repeated_aliases_of_one_file_are_duplicates() {
    let fs = MemFs::new().case_insensitive().normalization_insensitive();
    fs.file("/d/caf\u{e9}.txt", 8, 4096);
    fs.link("/d/caf\u{e9}.txt", "/d/other.txt");
    let r = run(
        fs,
        &[
            "/d/caf\u{e9}.txt",
            "/d/./caf\u{e9}.txt",
            "/d/CAF\u{e9}.TXT",
            "/d/cafe\u{301}.txt",
            "/d/other.txt",
        ],
        2,
    );
    let st: Vec<_> = r.roots().iter().map(|x| x.status).collect();
    assert_eq!(
        st,
        vec![
            RootStatus::Scanned,
            RootStatus::Duplicate,
            RootStatus::Duplicate,
            RootStatus::Duplicate,
            RootStatus::Scanned,
        ],
        "{}",
        dump(&r)
    );
    assert_eq!(r.roots()[3].node, r.roots()[0].node);
    let t = r.totals();
    assert_eq!((t.logical, t.allocated, t.unique), (16, 8192, 4096));
}

/// Regression (review 1R.a): a nested file root was bound to *any* listing
/// entry with its inode — here the sibling hard link `/r/a`.
#[test]
fn nested_file_root_binds_to_its_own_entry_not_a_hard_link() {
    let fs = MemFs::new();
    fs.file("/r/a", 8, 4096);
    fs.link("/r/a", "/r/sub/b");
    let single = run(
        {
            let fs = MemFs::new();
            fs.file("/r/a", 8, 4096);
            fs.link("/r/a", "/r/sub/b");
            fs
        },
        &["/r"],
        2,
    );
    let r = run(fs, &["/r", "/r/sub/b"], 2);
    assert_eq!(
        root_view(&r),
        vec![
            (RootStatus::Scanned, Some(PathBuf::from("/r"))),
            (RootStatus::Covered, Some(PathBuf::from("/r/sub/b"))),
        ]
    );
    assert_eq!(r.totals(), single.totals());
}

#[test]
fn several_hard_links_requested_inside_a_scanned_directory() {
    let make = || {
        let fs = MemFs::new();
        fs.file("/r/a", 8, 4096);
        fs.link("/r/a", "/r/b");
        fs.link("/r/a", "/r/c");
        fs
    };
    let r = run(make(), &["/r/c", "/r", "/r/a", "/r/b"], 3);
    assert_eq!(
        root_view(&r),
        vec![
            (RootStatus::Covered, Some(PathBuf::from("/r/c"))),
            (RootStatus::Scanned, Some(PathBuf::from("/r"))),
            (RootStatus::Covered, Some(PathBuf::from("/r/a"))),
            (RootStatus::Covered, Some(PathBuf::from("/r/b"))),
        ]
    );
    assert_eq!(r.trees().len(), 1);
    assert_eq!(r.totals(), run(make(), &["/r"], 3).totals());
    let t = r.totals();
    assert_eq!((t.logical, t.allocated, t.unique), (24, 3 * 4096, 4096));
}

/// An explicit file root outside a scanned directory that holds another
/// link to it: two entries, one allocation.
#[test]
fn explicit_file_root_and_hard_link_inside_scanned_directory() {
    let fs = MemFs::new();
    fs.file("/r/x", 8, 4096);
    fs.file("/r/y", 1, 4096);
    fs.link("/r/x", "/other/x2");
    let r = run(fs, &["/other/x2", "/r"], 2);
    assert_eq!(
        root_view(&r),
        vec![
            (RootStatus::Scanned, Some(PathBuf::from("/other/x2"))),
            (RootStatus::Scanned, Some(PathBuf::from("/r"))),
        ]
    );
    let t = r.totals();
    assert_eq!((t.allocated, t.unique), (3 * 4096, 2 * 4096));
    assert!(
        r.node(find(&r, "/other/x2")).counted(),
        "first in path order"
    );
}

/// Directory identity still decides directory roots and traversal: an
/// explicit root inside an excluded directory gets its own tree, a nested
/// file root inside it too, and nothing is counted twice.
#[test]
fn nested_file_root_inside_excluded_directory_gets_own_tree() {
    let fs = MemFs::new();
    fs.file("/r/a", 1, 4096);
    fs.file("/r/skip/f", 1, 4096);
    fs.link("/r/skip/f", "/r/skip/g");
    let engine = Engine::new(fs, 2);
    let mut o = opts(&["/r", "/r/skip/f", "/r/skip/g"]);
    o.exclude = Exclude::new(&["/r/skip"]).unwrap();
    let r = run_with(&engine, &o);
    assert_eq!(
        root_view(&r),
        vec![
            (RootStatus::Scanned, Some(PathBuf::from("/r"))),
            (RootStatus::Scanned, Some(PathBuf::from("/r/skip/f"))),
            (RootStatus::Scanned, Some(PathBuf::from("/r/skip/g"))),
        ]
    );
    assert_eq!(
        (r.totals().allocated, r.totals().unique),
        (3 * 4096, 2 * 4096)
    );
}

/// A nested file root renamed away before its directory is listed is seeded
/// as its own tree; the allocation it shares with its new name is not
/// counted twice in `unique`.
#[test]
fn nested_file_root_renamed_during_scan_not_double_counted() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/sub/f", 1, 100_000);
    let mut gate = fs.gate("/r/sub");
    let fs2 = fs.clone();
    let t = std::thread::spawn(move || {
        Engine::new(fs2, 2)
            .scan(&opts(&["/r", "/r/sub/f"]), &CancelToken::new(), None)
            .unwrap()
    });
    gate.entered.recv().unwrap();
    fs.rename("/r/sub/f", "/r/sub/g");
    gate.release();
    let r = t.join().unwrap();
    assert_eq!(r.roots()[1].status, RootStatus::Scanned, "{}", dump(&r));
    assert_eq!(r.totals().unique, 100_000, "{}", dump(&r));
}

/// Resolution sees the nested directory, then its name disappears before
/// the covering listing. Its separate unreadable tree still limits the unit.
#[test]
fn vanished_nested_directory_limits_policy_for_its_complete_covering_listing() {
    use sweep::classify::{Locations, classify};
    use sweep::policy::{Assessor, Capability, Reason, Registry, ToolContext};

    for workers in [1, 4] {
        let fs = Arc::new(MemFs::new());
        fs.file("/r/Cargo.toml", 1, 1)
            .file("/r/target/CACHEDIR.TAG", 1, 1)
            .mkdir_all("/r/target/nested");
        let mut gate = fs.gate("/r/target");
        let provider = Arc::clone(&fs);
        let scan = std::thread::spawn(move || {
            Engine::new(provider, workers)
                .scan(
                    &opts(&["/r", "/r/target/nested"]),
                    &CancelToken::new(),
                    None,
                )
                .unwrap()
        });
        gate.entered.recv().unwrap();
        fs.remove("/r/target/nested");
        gate.release();
        let res = scan.join().unwrap();
        let target = find(&res, "/r/target");
        assert!(res.node(target).stats().complete());
        assert!(res.node(target).child(b"nested").is_none());
        assert_eq!(
            res.node(find(&res, "/r/target/nested")).state(),
            State::Unreadable
        );
        let cls = classify(&res, &Locations::default(), 1, &|| false).unwrap();
        let reg = Registry::builtin().unwrap();
        let tools = ToolContext::unknown();
        let assessment = Assessor::new(&res, &cls, &reg, &tools, &|| false)
            .unwrap()
            .assess(target);
        assert_eq!(assessment.capability, Capability::Unsupported);
        assert!(assessment.reasons.contains(&Reason::Incomplete));
    }
}

#[test]
fn identity_semantics_are_worker_count_independent() {
    let make = || {
        let fs = rich_fs();
        fs.file("/h/a", 8, 4096);
        fs.link("/h/a", "/h/b");
        fs.link("/h/a", "/h/sub/c");
        fs
    };
    let roots = ["/h/sub/c", "/h/b", "/h", "/h/a", "/h/./a"];
    let base = dump(&run(make(), &roots, 1));
    for w in [2, 3, 8] {
        assert_eq!(dump(&run(make(), &roots, w)), base, "workers={w}");
    }
}

// ------------------------------------------------- lifecycle and progress

/// Completion is reported after finalization, in phase order, exactly once.
#[test]
fn progress_phases_are_ordered_and_done_is_last() {
    let engine = Engine::new(sample_fs(), 2);
    let mut o = opts(&["/data"]);
    o.progress_interval = Duration::from_millis(1);
    let mut seen: Vec<Progress> = Vec::new();
    let mut cb = |p: &Progress| seen.push(p.clone());
    let r = engine.scan(&o, &CancelToken::new(), Some(&mut cb)).unwrap();
    let phases: Vec<Phase> = seen.iter().map(|p| p.phase).collect();
    assert!(phases.windows(2).all(|w| w[0] <= w[1]), "{phases:?}");
    assert_eq!(
        &phases[phases.len() - 2..],
        &[Phase::Finalizing, Phase::Complete]
    );
    assert_eq!(seen.iter().filter(|p| p.done).count(), 1);
    let last = seen.last().unwrap();
    assert!(last.done && last.phase == Phase::Complete);
    assert_eq!(last.entries, r.totals().entries());
}

/// Listings that are ready to receive must not starve the progress ticks.
/// The ticker is always due here, and each snapshot holds the coordinator
/// until every outstanding directory was opened. Nearly all their listings
/// are then waiting, so a coordinator that drained them first would commit
/// that many before the next snapshot.
#[test]
fn progress_ticks_take_turns_with_waiting_listings() {
    const WORKERS: usize = 8;
    let fs = Arc::new(MemFs::new());

    for d in 0..400 {
        fs.file(&format!("/r/d{d}/f"), 1, 4096);
    }

    let mut o = opts(&["/r"]);
    o.progress_interval = Duration::from_nanos(1);

    let mut held_at = None;
    let mut committed = Vec::new();

    let mut cb = |p: &Progress| {
        if let Some(dirs_read) = held_at.take() {
            committed.push(p.dirs_read - dirs_read);
        }

        if p.phase != Phase::Traversing || p.in_flight < WORKERS {
            return;
        }

        let deadline = Instant::now() + Duration::from_secs(10);

        while fs.opened().len() < p.dirs_read as usize + p.in_flight {
            assert!(Instant::now() < deadline, "outstanding reads never ran");
            std::thread::yield_now();
        }

        held_at = Some(p.dirs_read);
    };

    let r = Engine::new(fs.clone(), WORKERS)
        .scan(&o, &CancelToken::new(), Some(&mut cb))
        .unwrap();
    assert!(r.complete());

    // A tick wins about half of the turns, so four listings in a row are rare.
    let prompt = committed
        .iter()
        .filter(|&&n| n < WORKERS as u64 / 2)
        .count();
    assert!(prompt > committed.len() / 2, "{committed:?}");
}

/// Cancellation that arrives while the result is being finalized does not
/// change it: the traversal was complete, so is the result.
#[test]
fn cancellation_during_finalization_keeps_a_complete_result() {
    let engine = Engine::new(sample_fs(), 2);
    let token = CancelToken::new();
    let t2 = token.clone();
    let mut cb = |p: &Progress| {
        if p.phase == Phase::Finalizing {
            t2.cancel();
        }
    };
    let r = engine
        .scan(&opts(&["/data"]), &token, Some(&mut cb))
        .unwrap();
    assert!(token.is_cancelled());
    assert!(!r.info().interrupted);
    assert!(r.complete());
    assert_eq!(dump(&r), dump(&run(sample_fs(), &["/data"], 2)));
}

/// A root whose resolution blocks (hung mount) does not delay cancellation.
#[test]
fn cancellation_during_root_resolution_is_prompt() {
    let fs = Arc::new(sample_fs());
    let mut gate = fs.gate_resolve("/data");
    let engine = Arc::new(Engine::new(fs.clone(), 2));
    let handle = engine.spawn_scan(opts(&["/data"]));
    gate.entered.recv().unwrap();
    let t = Instant::now();
    handle.cancel();
    let r = handle.join().unwrap();
    assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
    assert!(r.info().interrupted);
    assert_eq!(r.roots()[0].status, RootStatus::NotScanned);
    assert!(r.trees().is_empty());
    gate.release();
    // The engine is still usable once the blocked call returns.
    let r = engine
        .scan(&opts(&["/data"]), &CancelToken::new(), None)
        .unwrap();
    assert!(r.complete());
}

/// `ScanHandle` progress is latest-wins: a consumer that reads nothing until
/// the scan is over still finds the final `done` snapshot, then the end.
#[test]
fn slow_progress_consumer_sees_completion() {
    let engine = Arc::new(Engine::new(rich_fs(), 2));
    let mut o = opts(&["/"]);
    o.progress_interval = Duration::from_millis(1);
    let handle = engine.spawn_scan(o);
    let rx = handle.progress().clone();
    let r = handle.join().unwrap();
    let p = rx.recv().expect("final snapshot");
    assert!(p.done, "{p:?}");
    assert_eq!(p.phase, Phase::Complete);
    assert_eq!(p.entries, r.totals().entries());
    assert!(rx.recv().is_err(), "disconnected after the final snapshot");
}

/// A pool task (target discovery) blocked in the kernel does not delay
/// cancellation, and repeated interrupted tasks keep the pool bounded.
#[test]
fn blocked_pool_task_is_cancellable_and_bounded() {
    let workers = 2;
    let engine = Engine::new(sample_fs(), workers);
    let (release_tx, release_rx) = crossbeam_channel::bounded::<()>(0);
    for _ in 0..10 {
        let token = CancelToken::new();
        let (entered_tx, entered_rx) = crossbeam_channel::bounded::<()>(1);
        let rel = release_rx.clone();
        let t2 = token.clone();
        let waiter = std::thread::spawn(move || {
            // Cancel once the task is running, or after a moment when every
            // pool thread is already blocked and the task cannot start.
            let _ = entered_rx.recv_timeout(Duration::from_millis(50));
            t2.cancel();
        });
        let t = Instant::now();
        let r = engine.run_blocking(&token, move || {
            let _ = entered_tx.send(());
            let _ = rel.recv(); // blocks until released
            42
        });
        assert!(matches!(r, Err(ScanError::Interrupted)), "{r:?}");
        assert!(t.elapsed() < Duration::from_secs(2));
        waiter.join().unwrap();
        assert_eq!(engine.live_threads(), workers);
        assert!(engine.busy_threads() <= workers);
    }
    drop(release_tx);
    let token = CancelToken::new();
    assert_eq!(engine.run_blocking(&token, || 7).unwrap(), 7);
    assert!(run_with(&engine, &opts(&["/data"])).complete());
}

#[test]
fn resolve_without_traversal_and_cancellation() {
    let fs = Arc::new(sample_fs());
    let engine = Engine::new(fs.clone(), 2);
    let paths: Vec<PathBuf> = ["/data", "/missing", "/data/a.txt"]
        .iter()
        .map(PathBuf::from)
        .collect();
    let r = engine.resolve(&paths, &CancelToken::new()).unwrap();
    assert!(r[0].is_ok() && r[2].is_ok());
    assert_eq!(r[1].as_ref().unwrap_err().class, ErrClass::Vanished);
    assert!(fs.opened().is_empty(), "no directory is read");

    let mut gate = fs.gate_resolve("/missing");
    let token = CancelToken::new();
    let t2 = token.clone();
    let entered = gate.entered.clone();
    let c = std::thread::spawn(move || {
        entered.recv().unwrap();
        t2.cancel();
    });
    assert!(matches!(
        engine.resolve(&paths, &token),
        Err(ScanError::Interrupted)
    ));
    c.join().unwrap();
    gate.release();
}

/// A partial result is finalized and internally consistent: every
/// directory's statistics are the sum of its children's.
#[test]
fn interrupted_result_is_finalized_and_consistent() {
    let fs = Arc::new(MemFs::new());
    wide_tree(&fs);
    fs.file("/r/stuck/f", 1, 4096);
    let mut gate = fs.gate("/r/stuck");
    let engine = Arc::new(Engine::new(fs.clone(), 2));
    let handle = engine.spawn_scan(opts(&["/r"]));
    gate.entered.recv().unwrap();
    handle.cancel();
    let r = handle.join().unwrap();
    gate.release();
    assert!(r.info().interrupted);
    let mut checked = 0;
    for &t in r.trees() {
        r.walk(t, |n| {
            if n.is_dir() {
                let mut sum = 0;
                for c in n.children() {
                    sum += r.node(c).stats().allocated;
                }
                assert_eq!(
                    n.stats().allocated,
                    sum + n.allocated(),
                    "{}",
                    n.path().display()
                );
                checked += 1;
            }
            true
        });
    }
    assert!(checked > 0);
    let st = r.node(find(&r, "/r/stuck")).state();
    assert_ne!(st, State::Scanned, "unfinished work is never complete");
}

/// Filesystem boundaries (mount flag, device change, `other-fs`
/// placeholder) are counted per directory when the result is built, the
/// same with any worker count, with and without `--cross-devices`.
#[test]
fn filesystem_boundaries_are_counted_independently_of_workers() {
    let make = || {
        let fs = MemFs::new();
        fs.file("/r/a/f", 1, 4096);
        fs.mount("/r/a/m", 9);
        fs.file("/r/a/m/g", 1, 4096);
        fs.mount_same_device("/r/b/bind");
        fs.file("/r/b/bind/h", 1, 4096);
        fs.file("/r/c/plain", 1, 4096);
        fs
    };
    let counts = |r: &ScanResult| {
        ["/r", "/r/a", "/r/b", "/r/c", "/r/a/m", "/r/b/bind"]
            .map(|p| {
                let n = r.node(find(r, p));
                (n.fs_boundaries_below(), n.is_fs_boundary())
            })
            .to_vec()
    };
    for cross in [false, true] {
        let mut seen = None;
        for workers in [1, 2, 8] {
            let mut o = ScanOptions::new(vec![PathBuf::from("/r")]);
            o.cross_devices = cross;
            let r = Engine::new(Arc::new(make()), workers)
                .scan(&o, &CancelToken::new(), None)
                .unwrap();
            let c = counts(&r);
            assert_eq!(
                c,
                vec![
                    (2, false),
                    (1, false),
                    (1, false),
                    (0, false),
                    (0, true),
                    (0, true)
                ],
                "cross {cross}, workers {workers}"
            );
            match &seen {
                None => seen = Some(c),
                Some(s) => assert_eq!(s, &c),
            }
        }
    }
}

#[test]
fn explicit_epoch_preserves_weak_identity_and_hard_link_accounting() {
    for workers in [1, 4] {
        let fs = MemFs::new();
        fs.file("/r/archive/a", 50, 4096)
            .link("/r/archive/a", "/r/b")
            .reported_epoch("/r/archive/a")
            .file("/r/c", 50, 4096)
            .set_btime("/r/c", 0);
        let scan = run(fs, &["/r"], workers);
        let a = scan.node(find(&scan, "/r/archive/a"));
        let b = scan.node(find(&scan, "/r/b"));
        let c = scan.node(find(&scan, "/r/c"));
        assert_eq!((a.mtime_ns(), a.btime_ns()), (0, 0));
        assert!(a.alloc_id().unwrap().weak());
        assert!(c.alloc_id().unwrap().weak());
        assert_eq!(a.alloc_id(), b.alloc_id());
        assert_ne!(a.alloc_id(), c.alloc_id());
        assert_eq!(a.link_group().unwrap().paths, 2);
        assert_eq!(scan.totals().allocated - scan.totals().unique, 4096);
    }
}

#[test]
fn verified_epoch_directories_keep_traversal_and_accounting_identity() {
    let mut observations = Vec::new();
    for workers in [1, 4] {
        let fs = MemFs::new();
        fs.file("/r/archive/nested/a", 50, 4096)
            .link("/r/archive/nested/a", "/r/b")
            .reported_epoch("/r/archive")
            .reported_epoch("/r/archive/nested");
        let reads = fs.stats.clone();
        let scan = run(fs, &["/r", "/r/archive"], workers);
        assert_eq!(scan.roots()[1].status, RootStatus::Covered);
        assert_eq!(reads.opens.load(std::sync::atomic::Ordering::SeqCst), 3);
        for path in ["/r/archive", "/r/archive/nested"] {
            let dir = scan.node(find(&scan, path));
            assert!(dir.object_id().unwrap().weak());
            assert_eq!(dir.alloc_id(), None);
            assert_eq!(dir.link_group(), None);
        }
        assert_eq!(scan.totals().allocated - scan.totals().unique, 4096);
        observations.push(dump(&scan));
    }
    assert_eq!(observations[0], observations[1]);
}

#[test]
fn birth_time_gaps_are_explicit_without_merging_allocations() {
    let fs = MemFs::new();
    fs.file("/r/weak", 50, 4096)
        .link("/r/weak", "/r/strong")
        .set_btime("/r/weak", 0)
        .file("/r/other", 60, 8192);
    fs.reuse_inode("/r/strong", 4096);
    fs.set_nlink("/r/weak", 1);
    let scan = run(fs, &["/r"], 4);
    let weak = scan.node(find(&scan, "/r/weak"));
    let strong = scan.node(find(&scan, "/r/strong"));
    let other = scan.node(find(&scan, "/r/other"));
    assert_ne!(weak.alloc_id(), strong.alloc_id());
    assert!(weak.has_weak_allocation_peer());
    assert!(strong.has_weak_allocation_peer());
    assert!(!other.has_weak_allocation_peer());
    assert_eq!(weak.link_group(), None);
    assert_eq!(strong.link_group(), None);
    assert_eq!(scan.totals().unique, scan.totals().allocated);
}

#[test]
fn cancelling_a_followup_scan_cannot_change_the_original_immutable_result() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/a/f", 10, 4096);
    let engine = Arc::new(Engine::new(fs.clone(), 2));
    let o = opts(&["/r"]);
    let original = engine.scan(&o, &CancelToken::new(), None).unwrap();
    let identity = original.identity().clone();
    let measured = original.totals();
    let mut gate = fs.gate("/r/a");
    let h = engine.spawn_scan(o.clone());
    gate.entered.recv_timeout(Duration::from_secs(5)).unwrap();
    h.cancel();
    let partial = h.join().unwrap();
    assert!(partial.info().interrupted);
    assert_ne!(partial.identity(), &identity);
    assert_eq!(original.identity(), &identity);
    assert_eq!(original.totals(), measured);
    gate.release();
    let next = engine.scan(&o, &CancelToken::new(), None).unwrap();
    assert_eq!(next.totals(), measured);
}

#[test]
fn repeated_cancellation_during_a_blocked_refresh_preserves_the_reviewed_scan() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/sub/keep", 12, 4096).file("/r/gone", 10, 4096);
    let engine = Arc::new(Engine::new(fs.clone(), 1));
    let options = opts(&["/r"]);
    let reviewed = engine.scan(&options, &CancelToken::new(), None).unwrap();
    let original = reviewed.totals();
    fs.remove("/r/gone");
    let mut gate = fs.gate("/r/sub");
    let refresh = engine.spawn_scan(options.clone());
    gate.entered.recv_timeout(Duration::from_secs(5)).unwrap();
    refresh.cancel();
    refresh.cancel();
    let partial = refresh.join().unwrap();
    assert!(partial.info().interrupted);
    assert_ne!(partial.identity(), reviewed.identity());
    assert_eq!(
        partial.node(find(&partial, "/r/sub")).state(),
        State::NotScanned
    );
    gate.release();
    let fresh = engine.scan(&options, &CancelToken::new(), None).unwrap();
    assert_eq!(fresh.totals().logical, 12);
    assert_eq!(reviewed.totals(), original);
    assert_eq!(stats(&reviewed, "/r/gone").logical, 10);
}

#[test]
fn cancelled_refresh_then_retry_measures_survivors_and_keeps_old_evidence() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/unlinked", 4096, 4096)
        .link("/r/unlinked", "/r/keep")
        .file("/r/sub/removed", 25, 50);
    let engine = Arc::new(Engine::new(fs.clone(), 2));
    let o = opts(&["/r"]);
    let reviewed = engine.scan(&o, &CancelToken::new(), None).unwrap();
    let measured = reviewed.totals();
    fs.remove("/r/unlinked");
    fs.remove("/r/sub/removed");
    fs.set_nlink("/r/keep", 1);
    let mut gate = fs.gate("/r/sub");
    let job = engine.spawn_scan(o.clone());
    gate.entered.recv_timeout(Duration::from_secs(5)).unwrap();
    job.cancel();
    let interrupted = job.join().unwrap();
    assert!(interrupted.info().interrupted);
    gate.release();

    let current = engine.scan(&o, &CancelToken::new(), None).unwrap();
    assert!(!current.info().interrupted);
    assert_ne!(current.identity(), interrupted.identity());
    assert_ne!(current.identity(), reviewed.identity());
    assert_eq!(reviewed.totals(), measured);
    assert_eq!(current.totals().logical, 4096);
    assert_eq!(current.totals().unique, 4096);
    assert_eq!(stats(&reviewed, "/r/sub/removed").logical, 25);
    assert_eq!(current.node(find(&current, "/r/sub")).child_count(), 0);
}

#[test]
fn retry_after_cancelled_root_resolution_counts_recreated_entries_once() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/a/item", 3, 3)
        .file("/r/a/keep", 7, 7)
        .link("/r/a/item", "/r/link");
    let engine = Arc::new(Engine::new(fs.clone(), 2));
    let scope = opts(&["/r", "/r/a", "/r/a"]);
    let old = engine.scan(&scope, &CancelToken::new(), None).unwrap();
    let old_id = old.node(find(&old, "/r/a/item")).alloc_id();
    assert_eq!((old.totals().allocated, old.totals().unique), (13, 10));

    fs.remove("/r/a/item");
    fs.set_nlink("/r/link", 1);
    let mut gate = fs.gate_resolve("/r");
    let refresh = engine.spawn_scan(scope.clone());
    gate.entered.recv_timeout(Duration::from_secs(5)).unwrap();
    refresh.cancel();
    let partial = refresh.join().unwrap();
    assert!(partial.info().interrupted);
    fs.file("/r/a/item", 11, 11);
    gate.release();

    let fresh = engine.scan(&scope, &CancelToken::new(), None).unwrap();
    assert!(!fresh.info().interrupted);
    assert_ne!(fresh.identity(), partial.identity());
    assert_ne!(fresh.node(find(&fresh, "/r/a/item")).alloc_id(), old_id);
    assert_eq!(fresh.node(find(&fresh, "/r/link")).alloc_id(), old_id);
    assert_eq!(stats(&fresh, "/r/a").allocated, 18);
    assert_eq!((fresh.totals().allocated, fresh.totals().unique), (21, 21));
    assert_eq!(stats(&old, "/r/a").allocated, 10);
}

#[test]
fn live_mount_findings_are_independent_of_scan_workers_and_cross_devices() {
    use std::sync::atomic::Ordering;
    use sweep::{
        classify::{Locations, classify},
        plan::{Plan, QualificationState, Requirement, Status},
        qualify::*,
        storage::AllocId,
    };
    struct Denied;
    impl FileObserver for Denied {
        fn mounts(&self) -> Result<Mounts, i32> {
            Ok(Mounts::from([
                ("/".into(), MountKey::fsid([1, 1])),
                ("/r/target/debug".into(), MountKey::fsid([1, 1])),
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
            Err(Reason::Unreadable(libc::EACCES))
        }
    }
    impl ProcessObserver for Denied {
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
    for (workers, cross) in [(1, false), (1, true), (4, false), (4, true)] {
        let fs = Arc::new(MemFs::new());
        fs.file("/r/Cargo.toml", 1, 1)
            .file("/r/target/CACHEDIR.TAG", 1, 1)
            .file("/r/target/debug/out", 1, 1);
        let mut options = opts(&["/r"]);
        options.cross_devices = cross;
        let scan = Arc::new(
            Engine::new(fs.clone(), workers)
                .scan(&options, &CancelToken::new(), None)
                .unwrap(),
        );
        let before = dump(&scan);
        let opened = fs.opened();
        let labels = classify(&scan, &Locations::default(), 0, &|| false).unwrap();
        let plan = Arc::new(Plan::build_shared(scan.clone(), &labels, &|| false).unwrap());
        let mut selection = plan.selection();
        let c = plan
            .candidates()
            .iter()
            .find(|c| c.status() == Status::Potential)
            .unwrap();
        selection.select(&plan, c.id()).unwrap();
        let report = Request::new(&plan, &selection, 1).unwrap().inspect(
            &Denied,
            &Denied,
            &|| false,
            &|_| {},
        );
        let unit = &report.units()[0];
        assert_eq!(unit.outcome, Outcome::Blocked);
        assert!(
            unit.checks
                .iter()
                .any(|c| c.requirement == Requirement::FilesystemBoundaryAbsent
                    && c.state == QualificationState::Unsatisfied)
        );
        assert_eq!(dump(&scan), before);
        assert_eq!(fs.opened(), opened);
        assert!(fs.stats.open_max.load(Ordering::SeqCst) <= workers);
        assert_eq!(fs.stats.open_now.load(Ordering::SeqCst), 0);
    }
}

#[test]
fn superseded_volume_loop_releases_the_only_worker_before_another_lookup() {
    use std::path::Path;
    use sweep::platform::Volume;
    use sweep::tui::driver::DriverEvent;

    let fs = MemFs::new();
    fs.mkdir_all("/a").mkdir_all("/b").mkdir_all("/new");
    let engine = Arc::new(Engine::new(fs, 1));
    let (record, calls) = crossbeam_channel::unbounded();
    let (release, gate) = crossbeam_channel::bounded(0);
    let wait = Duration::from_secs(10);
    let driver = driver::spawn(
        engine.clone(),
        Arc::new(move |p| {
            record.send(p.to_path_buf()).unwrap();
            if p == Path::new("/a") {
                gate.recv_timeout(wait).unwrap();
            }
            Ok(Volume {
                mount_point: p.to_path_buf(),
                ..Default::default()
            })
        }),
    );
    let old = driver::start(1, &[Path::new("/a"), Path::new("/b")]);
    assert!(driver.start(old.clone()));
    assert!(matches!(
        driver::next(&driver),
        DriverEvent::Discovered { roots: 2, .. }
    ));
    assert!(matches!(
        driver::next(&driver),
        DriverEvent::Finished { generation: 1, .. }
    ));
    assert_eq!(calls.recv_timeout(wait).unwrap(), Path::new("/a"));
    // Runtime::apply_effects aborts the previous generation before Start.
    old.cancel.cancel();
    old.abort.cancel();
    assert!(driver.start(driver::start(2, &[Path::new("/new")])));
    release.send_timeout((), wait).unwrap();
    assert!(matches!(
        driver::next(&driver),
        DriverEvent::Discovered { generation: 2, .. }
    ));
    assert!(
        matches!(driver::next(&driver), DriverEvent::Finished { generation: 2, result, .. } if result.complete())
    );
    let event = driver::next(&driver);
    let DriverEvent::Volumes {
        generation: 2,
        volumes,
    } = event
    else {
        panic!("unexpected event: {event:?}");
    };
    assert_eq!(volumes.len(), 1);
    assert_eq!(volumes[0].mount_point, Path::new("/new"));
    // The new scan could only run after the old pool task completed.
    assert_eq!(calls.try_iter().collect::<Vec<_>>(), [Path::new("/new")]);
    assert_eq!(engine.live_threads(), 1);
}

#[test]
fn cancelled_registry_read_releases_worker_without_observing_more_files() {
    use sweep::targets::{ConfigRead, resolve_observed};
    let engine = Engine::new(sample_fs(), 1);
    let token = CancelToken::new();
    let stop = token.clone();
    let (enter, entered) = crossbeam_channel::bounded(1);
    let (release, gate) = crossbeam_channel::bounded(0);
    let (done, result) = crossbeam_channel::bounded(1);
    let t = token.clone();
    let waiter = std::thread::spawn(move || {
        entered.recv_timeout(Duration::from_secs(5)).unwrap();
        t.cancel();
    });
    let task = engine.run_blocking(&token, move || {
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let _ = resolve_observed(
            sweep::platform::Platform::Darwin,
            "/fixture".into(),
            &|_| None,
            &|_, _| {
                assert_eq!(calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed), 0);
                enter.send(()).unwrap();
                gate.recv_timeout(Duration::from_secs(5)).unwrap();
                Ok(ConfigRead::absent())
            },
            Some(&|_, _| {
                calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                None
            }),
            &|| stop.is_cancelled(),
        );
        done.send(calls.into_inner()).unwrap();
    });
    assert!(matches!(task, Err(ScanError::Interrupted)));
    waiter.join().unwrap();
    release.send(()).unwrap();
    assert_eq!(
        result.recv_timeout(Duration::from_secs(5)).unwrap(),
        1,
        "the late read must not start more reads or any probe"
    );
    assert!(run_with(&engine, &opts(&["/data"])).complete());
}

#[test]
fn blocked_root_probe_does_not_retain_the_reviewed_forest() {
    use sweep::{
        classify::{Locations, classify},
        plan::{Plan, Status},
        qualify::*,
        storage::AllocId,
    };
    struct Blocked(
        crossbeam_channel::Sender<()>,
        crossbeam_channel::Receiver<()>,
    );
    impl FileObserver for Blocked {
        fn mounts(&self) -> Result<Mounts, i32> {
            Ok(Mounts::from([("/".into(), MountKey::fsid([1, 1]))]))
        }
        fn root_binding(
            &self,
            path: &std::path::Path,
            _: &dyn Fn() -> bool,
        ) -> Result<RootBinding, Reason> {
            if path == std::path::Path::new("/r") {
                return Err(Reason::RootUnresolved);
            }
            assert_eq!(path, std::path::Path::new("/other"));
            self.0.send(()).unwrap();
            self.1.recv().unwrap();
            Err(Reason::Missing)
        }
        fn directory(
            &self,
            _: &std::path::Path,
            _: &[(PathBuf, AllocId)],
            _: Option<usize>,
            _: bool,
            _: &dyn Fn() -> bool,
        ) -> Result<Directory, Reason> {
            panic!("expired before listing")
        }
    }
    impl ProcessObserver for Blocked {
        fn observe(
            &self,
            _: &Index,
            _: &dyn Fn() -> bool,
            _: &mut dyn FnMut(usize, ResourceUse),
        ) -> Coverage {
            panic!("expired before inventory")
        }
    }
    let fs = MemFs::new();
    fs.file("/r/Cargo.toml", 1, 1)
        .file("/r/target/CACHEDIR.TAG", 1, 1)
        .file("/r/target/debug/out", 1, 1)
        .mkdir_all("/other");
    let engine = Engine::new(fs, 2);
    let scan = Arc::new(run_with(&engine, &opts(&["/r", "/other", "/r/target"])));
    let weak = Arc::downgrade(&scan);
    let labels = classify(&scan, &Locations::default(), 0, &|| false).unwrap();
    let plan = Arc::new(Plan::build_shared(scan, &labels, &|| false).unwrap());
    let mut selection = plan.selection();
    let c = plan
        .candidates()
        .iter()
        .find(|c| c.status() == Status::Potential)
        .unwrap();
    selection.select(&plan, c.id()).unwrap();
    let req = Request::new(&plan, &selection, 1).unwrap();
    let (enter, entered) = crossbeam_channel::bounded(1);
    let (release, gate) = crossbeam_channel::bounded(0);
    let worker = std::thread::spawn(move || {
        let observer = Blocked(enter, gate);
        req.inspect(&observer, &observer, &|| false, &|_| {})
    });
    entered.recv_timeout(Duration::from_secs(5)).unwrap();
    drop(plan);
    assert!(weak.upgrade().is_none());
    release.send(()).unwrap();
    assert_eq!(
        worker.join().unwrap().units()[0].outcome,
        Outcome::Superseded
    );

    // An independent observation within the artifact cannot be admitted
    // to a request. The cross-device scan option never overrides the planner.
    for cross in [true, false] {
        let mut o = opts(&["/r", "/r/target/debug"]);
        o.exclude = Exclude::new(&["debug"]).unwrap();
        o.cross_devices = cross;
        let scan = Arc::new(run_with(&engine, &o));
        assert_eq!(scan.trees().len(), 2);
        let labels = classify(&scan, &Locations::default(), 0, &|| false).unwrap();
        let plan = Plan::build_shared(scan, &labels, &|| false).unwrap();
        let candidate = plan
            .candidates()
            .iter()
            .find(|c| {
                c.single_observation().is_some_and(|v| {
                    plan.scan().node(v.assessment.node).path() == std::path::Path::new("/r/target")
                })
            })
            .unwrap();
        assert_ne!(candidate.status(), Status::Potential);
        assert!(plan.selection().select(&plan, candidate.id()).is_err());
    }
}

#[test]
fn direct_root_ancestry_preserves_namespace_and_missing_parent_observations() {
    for workers in [1, 4] {
        let fs = MemFs::new();
        fs.file("/base/a", 9, 512).link("/base/a", "/base/b");
        let r = run(fs, &["/base/b", "/base/a", "/base/a"], workers);
        assert_eq!(r.trees().len(), 2);
        assert_eq!(r.roots()[2].status, RootStatus::Duplicate);
        assert_eq!(r.totals().unique, 512);
        let fs = MemFs::new();
        fs.file("/base/a", 9, 512).fail_lstat("/base", libc::EACCES);
        let r = run(fs, &["/base/a"], workers);
        assert_eq!(r.roots()[0].status, RootStatus::Scanned);
        assert_eq!(r.totals().unique, 512);
    }
}

#[test]
fn root_mount_evidence_is_optional_consistent_and_schedule_independent() {
    use std::path::Path;
    use sweep::platform::{FileId, FsError, Meta, Provider, Resolved};

    struct Mounted(MemFs, Option<u64>);
    impl Provider for Mounted {
        type Dir = <MemFs as Provider>::Dir;
        fn resolve_root(&self, path: &Path) -> Result<Resolved, FsError> {
            self.0.resolve_root(path)
        }
        fn resolve_root_with_mount(&self, path: &Path) -> Result<(Resolved, Option<u64>), FsError> {
            self.resolve_root(path).map(|r| (r, Some(123)))
        }
        fn lstat(&self, path: &Path) -> Result<Meta, FsError> {
            self.0.lstat(path)
        }
        fn lstat_with_mount(&self, path: &Path) -> Result<(Meta, Option<u64>), FsError> {
            self.lstat(path).map(|m| (m, self.1))
        }
        fn open_dir(&self, path: &Path, expect: FileId) -> Result<Self::Dir, FsError> {
            self.0.open_dir(path, expect)
        }
    }

    let roots = ["/data/sub", "/data/sub/c.txt", "/data/a.txt"];
    let baseline = run(sample_fs(), &roots, 1);
    for workers in [1, 4] {
        for observed in [None, Some(123), Some(456)] {
            let fs = Arc::new(Mounted(sample_fs(), observed));
            let engine = Engine::new(fs, workers);
            let stop = CancelToken::new();
            stop.cancel();
            let interrupted = engine.scan(&opts(&roots), &stop, None).unwrap();
            assert!(interrupted.info().interrupted);
            let result = engine
                .scan(&opts(&roots), &CancelToken::new(), None)
                .unwrap();
            assert_eq!(dump(&result), dump(&baseline));
            let added = result.memory_usage().other - baseline.memory_usage().other;
            assert_eq!(added > 0, observed == Some(123));
            assert!(added <= 128);
        }
    }
}

#[test]
fn ordinary_library_globs_do_not_expand_tilde_or_reinterpret_escaped_prefixes() {
    for workers in [1, 4] {
        let fs = MemFs::new();
        fs.file("/r/dev[1]/cache/a.log", 1, 1)
            .file("/r/dev1/cache/a.log", 2, 2)
            .file("/r/~project", 3, 3);
        let mut options = opts(&["/r"]);
        options.exclude =
            Exclude::new(&["~/cache/*.log", r"/r/dev\[1\]/cache/*.log", "~project"]).unwrap();
        let result = run_with(&Engine::new(fs, workers), &options);
        assert_eq!(
            result.node(find(&result, "/r/dev[1]/cache/a.log")).state(),
            State::Excluded
        );
        assert_eq!(
            result.node(find(&result, "/r/~project")).state(),
            State::Excluded
        );
        assert_eq!(result.totals().files, 1);
        assert_eq!(result.totals().allocated, 2);
    }
}
