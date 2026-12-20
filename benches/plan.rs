//! Cleanup planning on finalized in-memory scan results. No real paths are read.

use criterion::{Criterion, criterion_group, criterion_main};
use std::cell::Cell;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};
use sweep::classify::{Classification, Locations, classify};
use sweep::plan::{Error, Plan, Status};
use sweep::platform::{Kind, Meta as EntryMeta};
use sweep::report::{self, Meta, PlanOptions, TextOptions};
use sweep::scanner::{CancelToken, Engine, Exclude, ScanOptions};
use sweep::storage::{ChildSpec, NodeId, ScanBuilder, ScanInfo, ScanResult, State};
use sweep::targets::Source;
use sweep::testkit::MemFs;

fn cargo(fs: &MemFs, project: &str, files: usize) {
    fs.file(&format!("{project}/Cargo.toml"), 48, 64).file(
        &format!("{project}/target/CACHEDIR.TAG"),
        64,
        0,
    );
    for i in 0..files {
        fs.file(&format!("{project}/target/debug/o{i:05}"), 64_000, 65_536);
    }
}

fn scan(fs: MemFs, paths: Vec<PathBuf>, exclude: &[String]) -> (ScanResult, Classification) {
    let mut options = ScanOptions::new(paths);
    options.exclude = Exclude::new(exclude).unwrap();
    let res = Engine::new(fs, 4)
        .scan(&options, &CancelToken::new(), None)
        .unwrap();
    let locations = Locations::from_targets(sweep::platform::Platform::Darwin, Path::new("/"), &[]);
    let cls = classify(&res, &locations, 0, &|| false).unwrap();
    (res, cls)
}

fn benchmark_group(c: &mut Criterion) {
    let bench = std::env::args().any(|a| a == "--bench");
    let scale = if bench { 1 } else { 16 };

    let fs = MemFs::new();
    for d in 0..1000 / scale {
        for f in 0..100 {
            fs.file(&format!("/plain/d{d}/f{f}"), 1024, 4096);
        }
    }
    measure(
        c,
        "no_candidates",
        scan(fs, vec!["/plain".into()], &[]),
        false,
    );

    let fs = MemFs::new();
    for p in 0..320 / scale {
        cargo(&fs, &format!("/work/p{p:04}"), 256);
    }
    measure(c, "workspace", scan(fs, vec!["/work".into()], &[]), true);

    let fs = MemFs::new();
    let mut roots = vec![PathBuf::from("/nested")];
    let mut project = "/nested".to_string();
    for _ in 0..(24 / scale).max(2) {
        cargo(&fs, &project, 16);
        project.push_str("/target/nested");
        fs.mkdir_all(&project);
        roots.push(PathBuf::from(&project));
    }
    measure(
        c,
        "nested_units",
        scan(fs, roots, &["nested".into()]),
        false,
    );

    let fs = MemFs::new();
    let mut roots = vec![PathBuf::from("/alias-work")];
    for p in 0..128 / scale {
        let project = format!("/alias-work/p{p:04}");
        cargo(&fs, &project, 16);
        let alias = format!("/other/p{p:04}");
        fs.link(&project, &alias);
        roots.extend([PathBuf::from(&project), PathBuf::from(&alias)]);
    }
    measure(c, "aliases", scan(fs, roots, &[]), false);

    let fs = MemFs::new();
    for p in 0..32 / scale {
        cargo(&fs, &format!("/links/p{p:04}"), 0);
    }
    let n = 32 / scale;
    for p in 0..n {
        for f in 0..320 {
            let path = format!("/links/p{p:04}/target/source{f:05}");
            let other = (p + 1) % n;
            fs.file(&path, 8192, 8192)
                .link(&path, &format!("/links/p{other:04}/target/shared{f:05}"));
        }
    }
    measure(c, "hard_links", scan(fs, vec!["/links".into()], &[]), true);

    measure(c, "competing", competing((512 / scale).max(2)), false);
    let fs = MemFs::new();
    for project in 0..(2048 / scale) {
        fs.file(
            &format!("/home/.claude/projects/p{project:04}/memory/MEMORY.md"),
            65_536,
            65_536,
        );
    }
    for project in 0..(64 / scale) {
        let path = format!("/home/work/p{project:04}");
        cargo(&fs, &path, 8);
        if project % 2 == 0 {
            fs.mount_same_device(&format!("{path}/target/debug"));
        }
    }
    let (home, _) = scan(fs, vec!["/home".into()], &[]);
    let loc = Locations {
        platform: Some(sweep::platform::Platform::Darwin),
        home: b"/home".to_vec(),
        targets: vec![("ai.claude.home", b"/home/.claude".to_vec(), Source::Default)],
    };
    let cls = classify(&home, &loc, 0, &|| false).unwrap();
    measure(c, "home_diagnostics", (home, cls), false);
}

fn competing(pairs: usize) -> (ScanResult, Classification) {
    fn metadata(ino: u64, kind: Kind, allocated: u64) -> EntryMeta {
        EntryMeta {
            kind,
            ino,
            dev: 1,
            btime: 1,
            nlink: 1,
            size: allocated,
            allocated,
            ..EntryMeta::default()
        }
    }
    fn child<'a>(name: &'a [u8], meta: &'a EntryMeta) -> ChildSpec<'a> {
        ChildSpec {
            name,
            meta: Some(meta),
            kind: meta.kind,
            state: State::Scanned,
        }
    }
    // The coordinator normally visits each directory identity only once.
    // Construct the finalized competing views directly to time planning.
    let mut builder = ScanBuilder::new();
    for pair in 0..pairs as u64 {
        for view in 0..2 {
            let ino = 10_000 + 4 * (2 * pair + view);
            let project = format!("/views/p{pair:04}-{view}");
            let root = builder
                .add_tree(
                    project.as_bytes(),
                    &metadata(ino, Kind::Dir, 0),
                    State::Scanned,
                )
                .unwrap();
            let first = builder
                .add_children(
                    root,
                    [
                        child(b"Cargo.toml", &metadata(ino + 1, Kind::File, 1024)),
                        child(b"target", &metadata(pair + 2, Kind::Dir, 0)),
                    ],
                )
                .unwrap();
            builder
                .add_children(
                    NodeId::from_index(first.index() + 1),
                    [child(b"CACHEDIR.TAG", &metadata(ino + 2, Kind::File, view))],
                )
                .unwrap();
        }
    }
    let scan = builder.finish(Vec::new(), ScanInfo::default());
    let loc = Locations::from_targets(sweep::platform::Platform::Darwin, Path::new("/"), &[]);
    let cls = classify(&scan, &loc, 0, &|| false).unwrap();
    (scan, cls)
}

fn measure(
    c: &mut Criterion,
    name: &str,
    (scan, cls): (ScanResult, Classification),
    selection: bool,
) {
    let mut group = c.benchmark_group(format!("plan/{name}"));
    let stop = || false;
    let plan = Plan::build(&scan, &cls, &stop).unwrap();
    if name == "competing" {
        assert_eq!(plan.counts().blocked * 2, plan.assessments_performed());
    } else if name == "home_diagnostics" {
        assert!(plan.counts().blocked > 100);
    }
    let mut phases = Vec::new();
    for _ in 0..7 {
        phases.push(Plan::build(&scan, &cls, &stop).unwrap().timings());
    }
    let median = |mut samples: Vec<Duration>| {
        samples.sort_unstable();
        samples[samples.len() / 2].as_micros()
    };
    eprintln!(
        "plan/{name}: entries={} labels={} assessments={} potential={} plan_heap={} assessor_heap={} enum_us={} accounting_us={}",
        scan.len(),
        cls.direct_len(),
        plan.assessments_performed(),
        plan.counts().potential,
        plan.memory_usage(),
        plan.assessor_bytes(),
        median(phases.iter().map(|t| t.enumeration).collect()),
        median(phases.iter().map(|t| t.initial_accounting).collect()),
    );
    if matches!(name, "competing" | "home_diagnostics") {
        eprintln!(
            "plan/{name}: diagnostic_buckets={} diagnostic_us={}",
            plan.diagnostic_summaries().len(),
            median(phases.iter().map(|t| t.diagnostics).collect()),
        );
    }
    group.bench_function("build", |b| {
        b.iter(|| black_box(Plan::build(black_box(&scan), black_box(&cls), &stop).unwrap()))
    });
    if name == "home_diagnostics" {
        let selection = plan.selection();
        let meta = Meta::new("bench", SystemTime::UNIX_EPOCH);
        for (label, top) in [("limited", 20), ("full", 0)] {
            let opts = PlanOptions { top, min_size: 0 };
            group.bench_function(format!("{label}_report"), |b| {
                b.iter(|| {
                    black_box(report::build_plan(&plan, &selection, opts, &meta, &stop).unwrap())
                })
            });
            let report = report::build_plan(&plan, &selection, opts, &meta, &stop).unwrap();
            let mut sample = Vec::new();
            report::write_json(&mut sample, &report).unwrap();
            eprintln!("plan/{name}/{label}: json_bytes={}", sample.len());
            group.bench_function(format!("{label}_json"), |b| {
                b.iter(|| {
                    let mut out = Vec::new();
                    report::write_json(&mut out, &report).unwrap();
                    black_box(out)
                })
            });
            if top != 0 {
                group.bench_function("limited_text", |b| {
                    b.iter(|| {
                        let mut out = Vec::new();
                        report::write_plan_text(&report, &mut out, &TextOptions::default())
                            .unwrap();
                        black_box(out)
                    })
                });
            }
        }
    }
    if selection {
        let ids: Vec<_> = plan
            .candidates()
            .iter()
            .filter(|i| i.status() == Status::Potential)
            .map(|i| i.id())
            .collect();
        assert!(!ids.is_empty());
        let mut selection = plan.selection();
        group.bench_function("select_all_clear", |b| {
            b.iter(|| {
                selection
                    .replace(&plan, black_box(ids.iter().copied()))
                    .unwrap();
                black_box(&selection);
                selection.clear();
            })
        });
        selection.replace(&plan, ids).unwrap();
        group.bench_function("selection_totals", |b| {
            b.iter(|| black_box(selection.totals(black_box(&plan), &stop).unwrap()))
        });
        let cancel_at = mid_build_poll(&scan, &cls);
        let mut cancellation_delays = Vec::new();
        for _ in 0..7 {
            cancellation_delays.push(interrupted_build(&scan, &cls, cancel_at));
        }
        eprintln!(
            "plan/{name}: cancellation after poll {cancel_at}, median return delay {} ns",
            median_ns(cancellation_delays)
        );
        group.bench_function("interrupt", |b| {
            b.iter(|| black_box(interrupted_build(&scan, &cls, cancel_at)))
        });

        let meta = Meta::new("bench", SystemTime::UNIX_EPOCH);
        let options = PlanOptions {
            top: 0,
            min_size: 0,
        };
        group.bench_function("report", |b| {
            b.iter(|| {
                black_box(report::build_plan(&plan, &selection, options, &meta, &stop).unwrap())
            })
        });
        let report = report::build_plan(&plan, &selection, options, &meta, &stop).unwrap();
        group.bench_function("text", |b| {
            b.iter(|| {
                let mut out = Vec::new();
                report::write_plan_text(&report, &mut out, &TextOptions::default()).unwrap();
                black_box(out)
            })
        });
        group.bench_function("json", |b| {
            b.iter(|| {
                let mut out = Vec::new();
                report::write_json(&mut out, &report).unwrap();
                black_box(out)
            })
        });
    }
    group.finish();
}

fn mid_build_poll(scan: &ScanResult, cls: &Classification) -> usize {
    let polls = Cell::new(0);
    Plan::build(scan, cls, &|| {
        polls.set(polls.get() + 1);
        false
    })
    .unwrap();
    // Inject cancellation well into a real build without a timer or a thread.
    (polls.get() / 2).max(1)
}

fn interrupted_build(scan: &ScanResult, cls: &Classification, cancel_at: usize) -> Duration {
    let polls = Cell::new(0);
    let raised = Cell::new(None);
    let result = Plan::build(scan, cls, &|| {
        polls.set(polls.get() + 1);
        if polls.get() == cancel_at {
            raised.set(Some(Instant::now()));
            true
        } else {
            false
        }
    });
    assert!(matches!(result, Err(Error::Cancelled)));
    raised.get().unwrap().elapsed()
}

fn median_ns(mut samples: Vec<Duration>) -> u128 {
    samples.sort_unstable();
    samples[samples.len() / 2].as_nanos()
}

criterion_group!(benches, benchmark_group);
criterion_main!(benches);
