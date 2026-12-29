//! Artifact classification on synthetic results built straight from
//! `ScanBuilder` (no filesystem): a developer-machine shaped tree (a
//! monorepo of Node and Rust packages with `node_modules` and `target`, an
//! AI tool home and plain data) of ~100k, ~500k and ~1M entries, plus one
//! directory with 100k children.
//!
//! Measured: classification time, grouped accounting, the whole `Analysis`
//! the explorer builds, point lookups, the label column of a wide directory,
//! index and result memory, process peak memory (Linux) and the latency of
//! cancellation. `cargo test --benches` runs every benchmark once on the
//! small input; `cargo bench --bench classify` measures all sizes and prints
//! the figures `docs/performance.md` quotes.

use criterion::{BatchSize, Criterion, criterion_group, criterion_main};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use sweep::classify::{
    Analysis, Confidence, Ecosystem, GroupBy, GroupKey, Kind as Role, Locations, Selector, Summary,
    classify,
};
use sweep::platform::{Kind, Meta};
use sweep::scanner::Exclude;
use sweep::storage::{
    ChildSpec, NodeId, RootRecord, RootStatus, ScanBuilder, ScanInfo, ScanResult, State,
};
use sweep::tui::app::{App, Effect};
use sweep::tui::driver::DriverEvent;
use sweep::tui::listing::{Listing, ListingKey};
use sweep::tui::query::{AnalysisHandle, Answer, Output, Spec};
use sweep::tui::state::{Filter, Measure, Sort};
use sweep::tui::{Config, Msg, ScanRequest, Scope, views};

const BASE_NS: i64 = 1_700_000_000 * 1_000_000_000;

/// What a synthetic directory is, which decides its children.
#[derive(Clone, Copy)]
enum Dir {
    Root,
    Work,
    NodePkg,
    RustCrate,
    Target,
    NodeModules,
    Home,
    Claude,
    CargoHome,
    Plain(u8),
    Mono,
    Pkg,
    Wide,
    /// A Rust crate with agent worktrees inside, recursively: many nested
    /// artifact roots of the same groups (workspace in workspace, build
    /// output in each).
    Wt(u8),
    WtCfg(u8),
    WtList(u8),
}

struct Shape {
    packages: usize,
    files: usize,
    depth: u8,
    /// Depth of `misc`, plain data the project walk must look through.
    misc: u8,
    /// Packages of `mono`: a flat monorepo, a marker in every directory.
    mono: usize,
    wide: usize,
}

fn dir_meta(ino: &mut u64) -> Meta {
    *ino += 1;
    Meta {
        kind: Kind::Dir,
        dev: 1,
        ino: *ino,
        allocated: 4096,
        mtime: BASE_NS,
        btime: BASE_NS,
        ..Meta::default()
    }
}

fn file_meta(ino: &mut u64, size: u64) -> Meta {
    *ino += 1;
    Meta {
        kind: Kind::File,
        dev: 1,
        ino: *ino,
        nlink: 1,
        size,
        allocated: size.div_ceil(4096) * 4096,
        mtime: BASE_NS,
        btime: BASE_NS,
        ..Meta::default()
    }
}

fn kids(d: Dir, s: &Shape) -> Vec<(Vec<u8>, Option<Dir>)> {
    let f = |n: &str| (n.as_bytes().to_vec(), None);
    let g = |n: &str, d: Dir| (n.as_bytes().to_vec(), Some(d));
    let mut v = match d {
        Dir::Root => vec![
            g("work", Dir::Work),
            g("home", Dir::Home),
            g("misc", Dir::Plain(s.misc)),
            g("mono", Dir::Mono),
        ],
        Dir::Work => (0..s.packages)
            .map(|i| {
                let kind = if i % 2 == 0 {
                    Dir::NodePkg
                } else {
                    Dir::RustCrate
                };
                (format!("p{i:05}").into_bytes(), Some(kind))
            })
            .collect(),
        Dir::NodePkg => vec![
            g("node_modules", Dir::NodeModules),
            f("package.json"),
            g("src", Dir::Plain(s.depth.saturating_sub(1))),
        ],
        Dir::RustCrate => vec![
            f("Cargo.toml"),
            g("src", Dir::Plain(s.depth.saturating_sub(1))),
            g("target", Dir::Target),
        ],
        Dir::Target => vec![f("CACHEDIR.TAG"), g("debug", Dir::Plain(s.depth))],
        Dir::NodeModules => (0..8)
            .map(|i| (format!("dep{i}").into_bytes(), Some(Dir::Plain(s.depth))))
            .collect(),
        Dir::Home => vec![g(".cargo", Dir::CargoHome), g(".claude", Dir::Claude)],
        Dir::Claude => vec![g("projects", Dir::Plain(s.depth)), f("settings.json")],
        Dir::CargoHome => vec![g("registry", Dir::Plain(s.depth))],
        Dir::Plain(depth) => {
            let mut v: Vec<_> = (0..s.files)
                .map(|i| (format!("f{i:04}.dat").into_bytes(), None))
                .collect();
            if depth > 0 {
                v.extend(
                    (0..4).map(|i| (format!("d{i}").into_bytes(), Some(Dir::Plain(depth - 1)))),
                );
            }
            v
        }
        Dir::Mono => (0..s.mono)
            .map(|i| (format!("pkg{i:06}").into_bytes(), Some(Dir::Pkg)))
            .collect(),
        Dir::Pkg => vec![
            f("package.json"),
            g("src", Dir::Plain(1)),
            g("test", Dir::Plain(0)),
        ],
        Dir::Wt(depth) => {
            let mut v = vec![
                f("Cargo.toml"),
                g("src", Dir::Plain(0)),
                g("target", Dir::Target),
            ];
            if depth > 0 {
                v.push(g(".claude", Dir::WtCfg(depth)));
            }
            v
        }
        Dir::WtCfg(depth) => vec![g("worktrees", Dir::WtList(depth))],
        Dir::WtList(depth) => (0..4)
            .map(|i| (format!("w{i}").into_bytes(), Some(Dir::Wt(depth - 1))))
            .collect(),
        Dir::Wide => (0..s.wide)
            .map(|i| (format!("entry-{i:06}.bin").into_bytes(), None))
            .collect(),
    };
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

fn build(root: Dir, s: &Shape) -> Arc<ScanResult> {
    let mut ino = 1;
    let mut b = ScanBuilder::new();
    let r = b
        .add_tree(b"/r", &dir_meta(&mut ino), State::Scanned)
        .unwrap();
    let mut queue = std::collections::VecDeque::from([(r, root)]);
    while let Some((parent, d)) = queue.pop_front() {
        let list = kids(d, s);
        let metas: Vec<Meta> = list
            .iter()
            .enumerate()
            .map(|(i, (_, sub))| match sub {
                Some(_) => dir_meta(&mut ino),
                None => file_meta(&mut ino, 1_000 + (i as u64 * 7919) % 100_000),
            })
            .collect();
        if list.is_empty() {
            continue;
        }
        let first = b
            .add_children(
                parent,
                list.iter().zip(&metas).map(|((name, sub), m)| ChildSpec {
                    name,
                    meta: Some(m),
                    kind: if sub.is_some() { Kind::Dir } else { Kind::File },
                    state: State::Scanned,
                }),
            )
            .unwrap();
        for (i, (_, sub)) in list.iter().enumerate() {
            if let Some(sub) = sub {
                queue.push_back((NodeId::from_index(first.index() + i), *sub));
            }
        }
    }
    Arc::new(b.finish(
        vec![RootRecord {
            requested: PathBuf::from("/r"),
            path: Some(PathBuf::from("/r")),
            status: RootStatus::Scanned,
            node: Some(r),
            issue: None,
        }],
        ScanInfo::default(),
    ))
}

fn locations() -> Locations {
    Locations {
        platform: Some(sweep::platform::Platform::Darwin),
        home: b"/r/home".to_vec(),
        targets: Vec::new(),
    }
}

fn full_run() -> bool {
    std::env::args().any(|a| a == "--bench")
}

/// Peak resident memory of this process (Linux), in MiB.
fn peak_rss_mib() -> Option<u64> {
    let s = std::fs::read_to_string("/proc/self/status").ok()?;
    let kb = s
        .lines()
        .find_map(|l| l.strip_prefix("VmHWM:"))?
        .trim()
        .trim_end_matches("kB")
        .trim()
        .parse::<u64>()
        .ok()?;
    Some(kb >> 10)
}

/// Time from raising the cancel flag to `classify` returning.
fn cancel_latency(res: &ScanResult, locs: &Locations) -> Duration {
    let flag = AtomicBool::new(false);
    let raised = std::sync::Mutex::new(None::<Instant>);
    let out = std::thread::scope(|sc| {
        sc.spawn(|| {
            std::thread::sleep(Duration::from_millis(2));
            *raised.lock().unwrap() = Some(Instant::now());
            flag.store(true, Ordering::Relaxed);
        });
        let r = classify(res, locs, 1, &|| flag.load(Ordering::Relaxed));
        (r.is_none(), Instant::now())
    });
    match (out.0, *raised.lock().unwrap()) {
        (true, Some(t)) => out.1.duration_since(t),
        // The classification finished before the flag went up.
        _ => Duration::ZERO,
    }
}

fn trees(c: &mut Criterion) {
    let sizes: &[(&str, Shape)] = if full_run() {
        &[
            (
                "100k",
                Shape {
                    packages: 4,
                    files: 6,
                    depth: 3,
                    misc: 6,
                    mono: 1000,
                    wide: 0,
                },
            ),
            (
                "400k",
                Shape {
                    packages: 8,
                    files: 6,
                    depth: 4,
                    misc: 7,
                    mono: 3000,
                    wide: 0,
                },
            ),
            (
                "800k",
                Shape {
                    packages: 16,
                    files: 6,
                    depth: 4,
                    misc: 7,
                    mono: 10000,
                    wide: 0,
                },
            ),
        ]
    } else {
        &[(
            "100k",
            Shape {
                packages: 4,
                files: 6,
                depth: 3,
                misc: 6,
                mono: 1000,
                wide: 0,
            },
        )]
    };
    let locs = locations();
    for (label, shape) in sizes {
        let res = build(Dir::Root, shape);
        let entries = res.totals().entries();
        let t0 = Instant::now();
        let cls = classify(&res, &locs, 1, &|| false).unwrap();
        let t_classify = t0.elapsed();
        // A benchmark of a classifier that labels nothing measures nothing.
        assert!(
            cls.build_stats().matches > 0,
            "the synthetic tree is labelled"
        );
        let t0 = Instant::now();
        let summary = Summary::compute(&res, &cls, &|| false).unwrap();
        let t_summary = t0.elapsed();
        if full_run() {
            let t0 = Instant::now();
            let an = Analysis::compute(&res, &locs, 1, &|| false).unwrap();
            let t_analysis = t0.elapsed();
            let _ = summary.groups(sweep::classify::GroupBy::Ecosystem);
            let t0 = Instant::now();
            let _ = summary.groups(sweep::classify::GroupBy::Ecosystem);
            let t_report = t0.elapsed();
            eprintln!(
                "classify/{label}: {entries} entries · result {} MiB · index {} KiB \
                 ({} labels matched, {} directories examined) · classify {t_classify:?} · summary {t_summary:?} · \
                 analysis {t_analysis:?} · grouped report {t_report:?} · \
                 cancel latency {:?} · peak RSS {} MiB",
                res.memory_usage().total() >> 20,
                cls.memory_usage().total() >> 10,
                cls.build_stats().matches,
                cls.build_stats().directories,
                cancel_latency(&res, &locs),
                peak_rss_mib().map_or("n/a".into(), |m| m.to_string()),
            );
            drop(an);
        }
        let mut g = c.benchmark_group(format!("classify/{label}"));
        g.sample_size(10);
        g.bench_function("classify", |b| {
            b.iter(|| classify(&res, &locs, 1, &|| false).unwrap())
        });
        g.bench_function("summary", |b| {
            b.iter(|| Summary::compute(&res, &cls, &|| false).unwrap())
        });
        g.bench_function("analysis", |b| {
            b.iter(|| Analysis::compute(&res, &locs, 1, &|| false).unwrap())
        });
        g.bench_function("grouped_report", |b| {
            b.iter(|| summary.groups(sweep::classify::GroupBy::Ecosystem))
        });
        // Selector-aware inclusive accounting (computed per report).
        let filtered = Selector {
            ecosystems: Vec::new(),
            kinds: vec![Role::Build, Role::Cache, Role::Session],
        };
        g.bench_function("grouped_report_filtered", |b| {
            b.iter(|| summary.groups_where(GroupBy::Ecosystem, &filtered))
        });
        // The drill-down of the largest confidence group.
        let inferred = GroupKey::Confidence(Confidence::Inferred);
        g.bench_function("contributors_inferred", |b| {
            b.iter(|| summary.contributors(inferred, &Selector::default()))
        });
        // Point lookups: the label of 1 000 nodes spread over the result.
        let n = res.totals().entries();
        let step = (n / 1000).max(1) as usize;
        let probe: Vec<NodeId> = (0..n as usize)
            .step_by(step)
            .map(NodeId::from_index)
            .collect();
        g.bench_function("effective_lookup_x1000", |b| {
            b.iter(|| {
                probe
                    .iter()
                    .filter_map(|id| cls.tag(&res, *id).unwrap())
                    .count()
            })
        });
        g.bench_function("cancel_before_start", |b| {
            b.iter_batched(
                || (),
                |()| classify(&res, &locs, 1, &|| true),
                BatchSize::SmallInput,
            )
        });
        g.finish();
    }
}

fn wide_dir(c: &mut Criterion) {
    let n = if full_run() { 100_000 } else { 2_000 };
    let shape = Shape {
        packages: 0,
        files: 0,
        depth: 0,
        misc: 0,
        mono: 0,
        wide: n,
    };
    // /r/wide holds n files: build it as the root's only child.
    let res = {
        let mut ino = 1;
        let mut b = ScanBuilder::new();
        let r = b
            .add_tree(b"/r", &dir_meta(&mut ino), State::Scanned)
            .unwrap();
        let wm = dir_meta(&mut ino);
        let w = b
            .add_children(
                r,
                [ChildSpec {
                    name: b"wide",
                    meta: Some(&wm),
                    kind: Kind::Dir,
                    state: State::Scanned,
                }],
            )
            .unwrap();
        let list = kids(Dir::Wide, &shape);
        let metas: Vec<Meta> = list.iter().map(|_| file_meta(&mut ino, 5_000)).collect();
        b.add_children(
            w,
            list.iter().zip(&metas).map(|((name, _), m)| ChildSpec {
                name,
                meta: Some(m),
                kind: Kind::File,
                state: State::Scanned,
            }),
        )
        .unwrap();
        Arc::new(b.finish(
            vec![RootRecord {
                requested: PathBuf::from("/r"),
                path: Some(PathBuf::from("/r")),
                status: RootStatus::Scanned,
                node: Some(r),
                issue: None,
            }],
            ScanInfo::default(),
        ))
    };
    let locs = locations();
    let cls = classify(&res, &locs, 1, &|| false).unwrap();
    let dir = sweep::classify::find_node(&res, b"/r/wide").unwrap();
    let mut g = c.benchmark_group("classify/wide");
    g.sample_size(10);
    g.bench_function("classify", |b| {
        b.iter(|| classify(&res, &locs, 1, &|| false).unwrap())
    });
    // The label column of a directory with `n` children (one pass).
    g.bench_function("child_tags", |b| {
        b.iter(|| {
            let mut k = 0usize;
            cls.child_tags(&res, dir, |_, t| k += usize::from(t.is_some()))
                .unwrap();
            k
        })
    });
    g.finish();
}

/// An explorer over `res` whose classification has arrived, the way the
/// runtime delivers it (the query the app asks for is answered by hand).
fn explorer(res: &Arc<ScanResult>, locs: &Locations) -> App {
    let cfg = Config {
        request: ScanRequest {
            scope: Scope::Paths(vec![PathBuf::from("/r")]),
            exclude: Exclude::default(),
            exclude_raw: Vec::new(),
            cross_devices: false,
            probe: false,
        },
        measure: Measure::Allocated,
        min_size: 0,
        home: "/home/u".into(),
        age: Default::default(),
        sort: Default::default(),
        theme: sweep::tui::Theme::Terminal,
        platform: sweep::platform::Platform::Darwin,
    };
    let mut a = App::new(cfg, Instant::now());
    a.update(Msg::Resize(200, 60), Instant::now());
    a.start();
    a.take_effects();
    a.update(
        Msg::Driver(DriverEvent::Finished {
            generation: 1,
            result: res.clone(),
            labels: Arc::new(Vec::new()),
            locations: Arc::new(locs.clone().into()),
        }),
        Instant::now(),
    );
    let q = a
        .take_effects()
        .into_iter()
        .find_map(|e| match e {
            Effect::Query(q) if matches!(q.spec, Spec::Classify(_)) => Some(q),
            _ => None,
        })
        .expect("the explorer asks for the classification");
    let an = Analysis::compute(res, locs, q.generation, &|| false).unwrap();
    a.update(
        Msg::Answer(Answer {
            id: q.id,
            generation: q.generation,
            output: Output::Classified(AnalysisHandle(Arc::new(an))),
        }),
        Instant::now(),
    );
    a.take_effects();
    assert!(a.analysis().is_some(), "the analysis was accepted");
    a
}

fn key(a: &mut App, c: KeyCode) {
    a.update(
        Msg::Key(KeyEvent::new(c, KeyModifiers::NONE)),
        Instant::now(),
    );
    a.take_effects();
}

/// What the interactive paths cost once labels exist: they must stay under a
/// 60 Hz frame (16 ms). Nothing here reads the filesystem or the rules table
/// beyond the precomputed index.
fn explorer_paths(c: &mut Criterion) {
    let shape = if full_run() {
        Shape {
            packages: 16,
            files: 6,
            depth: 4,
            misc: 7,
            mono: 10000,
            wide: 0,
        }
    } else {
        Shape {
            packages: 4,
            files: 6,
            depth: 3,
            misc: 6,
            mono: 1000,
            wide: 0,
        }
    };
    let res = build(Dir::Root, &shape);
    let locs = locations();
    let cls = classify(&res, &locs, 1, &|| false).unwrap();
    let mono = sweep::classify::find_node(&res, b"/r/mono").unwrap();
    let mut g = c.benchmark_group("classify/explorer");
    g.sample_size(10);
    // The listing of the 10k-package directory with the label filters.
    let k = |eco: Option<Ecosystem>, unclassified: bool| ListingKey {
        tree: None,
        generation: 1,
        dir: mono,
        measure: Measure::Allocated,
        sort: Sort::default(),
        filter: Filter {
            ecosystem: eco,
            unclassified,
            ..Filter::default()
        },
        query: String::new(),
        classified: true,
    };
    for (name, eco, un) in [
        ("listing_no_label_filter", None, false),
        ("listing_ecosystem_filter", Some(Ecosystem::Node), false),
        ("listing_unclassified_filter", None, true),
    ] {
        let key = k(eco, un);
        g.bench_function(name, |b| {
            b.iter_batched(
                || key.clone(),
                |key| Listing::build(&res, key, Some(&cls)),
                BatchSize::SmallInput,
            )
        });
    }
    let mut a = explorer(&res, &locs);
    let mut term = Terminal::new(TestBackend::new(200, 60)).unwrap();
    g.bench_function("artifacts_view_frame_200x60", |b| {
        key(&mut a, KeyCode::Char('6'));
        b.iter(|| {
            key(&mut a, KeyCode::Down);
            term.draw(|f| views::render(f, &a)).unwrap();
        })
    });
    g.bench_function("artifacts_regroup", |b| {
        b.iter(|| key(&mut a, KeyCode::Char('g')))
    });
    g.bench_function("artifacts_unclassified_toggle", |b| {
        b.iter(|| key(&mut a, KeyCode::Char('u')))
    });
    let mut a = explorer(&res, &locs);
    g.bench_function("explorer_frame_with_labels_200x60", |b| {
        key(&mut a, KeyCode::Enter); // into /r/work
        b.iter(|| {
            key(&mut a, KeyCode::Down);
            term.draw(|f| views::render(f, &a)).unwrap();
        })
    });
    g.finish();
}

/// Many nested artifact roots: 4-way agent worktrees six levels deep
/// (5 461 crates, each with a build directory), so inclusive accounting
/// follows long chains of enclosing roots in the same group.
fn nested_roots(c: &mut Criterion) {
    let depth = if full_run() { 6 } else { 3 };
    let shape = Shape {
        packages: 0,
        files: 4,
        depth: 1,
        misc: 0,
        mono: 0,
        wide: 0,
    };
    let res = build(Dir::Wt(depth), &shape);
    let locs = locations();
    let cls = classify(&res, &locs, 1, &|| false).unwrap();
    let summary = Summary::compute(&res, &cls, &|| false).unwrap();
    let roots = summary.artifacts().iter().filter(|r| r.primary).count();
    assert!(roots > 100, "nested roots: {roots}");
    if full_run() {
        eprintln!(
            "classify/nested: {} entries · {roots} artifact roots · index {} KiB",
            res.totals().entries(),
            cls.memory_usage().total() >> 10
        );
    }
    let sel = Selector {
        ecosystems: vec![Ecosystem::Claude, Ecosystem::Rust],
        kinds: Vec::new(),
    };
    let mut g = c.benchmark_group("classify/nested");
    g.sample_size(10);
    g.bench_function("classify", |b| {
        b.iter(|| classify(&res, &locs, 1, &|| false).unwrap())
    });
    g.bench_function("summary", |b| {
        b.iter(|| Summary::compute(&res, &cls, &|| false).unwrap())
    });
    g.bench_function("analysis", |b| {
        b.iter(|| Analysis::compute(&res, &locs, 1, &|| false).unwrap())
    });
    for by in GroupBy::ALL {
        g.bench_function(format!("grouped_report_filtered_by_{}", by.as_str()), |b| {
            b.iter(|| summary.groups_where(by, &sel))
        });
    }
    g.bench_function("contributors_inferred", |b| {
        b.iter(|| summary.contributors(GroupKey::Confidence(Confidence::Inferred), &sel))
    });
    g.finish();
}

/// A tree described by file paths below `root`, for the location
/// benchmarks (the shape benchmarks above use no registered locations).
#[derive(Default)]
struct PathTree {
    kids: std::collections::BTreeMap<Vec<u8>, PathTree>,
    file: bool,
}

impl PathTree {
    fn add(&mut self, rel: &str) {
        let mut cur = self;
        let parts: Vec<&str> = rel.split('/').filter(|c| !c.is_empty()).collect();
        for (i, c) in parts.iter().enumerate() {
            cur = cur.kids.entry(c.as_bytes().to_vec()).or_default();
            cur.file = i + 1 == parts.len();
        }
    }
}

/// Builds `tree` as a tree rooted at `root` (a directory unless
/// `root_is_file`), with requested roots `(resolved path, status)` bound to
/// the entries at those paths.
fn path_result(
    root: &[u8],
    root_is_file: bool,
    tree: &PathTree,
    roots: &[(String, RootStatus)],
) -> ScanResult {
    let build = |recs: Vec<RootRecord>| {
        let mut ino = 1;
        let mut b = ScanBuilder::new();
        let m = if root_is_file {
            file_meta(&mut ino, 4096)
        } else {
            dir_meta(&mut ino)
        };
        let r = b.add_tree(root, &m, State::Scanned).unwrap();
        let mut queue = std::collections::VecDeque::from([(r, tree)]);
        while let Some((parent, t)) = queue.pop_front() {
            if t.kids.is_empty() {
                continue;
            }
            let metas: Vec<Meta> = t
                .kids
                .values()
                .map(|k| {
                    if k.file {
                        file_meta(&mut ino, 4096)
                    } else {
                        dir_meta(&mut ino)
                    }
                })
                .collect();
            let first = b
                .add_children(
                    parent,
                    t.kids.iter().zip(&metas).map(|((name, k), m)| ChildSpec {
                        name,
                        meta: Some(m),
                        kind: if k.file { Kind::File } else { Kind::Dir },
                        state: State::Scanned,
                    }),
                )
                .unwrap();
            for (i, k) in t.kids.values().enumerate() {
                queue.push_back((NodeId::from_index(first.index() + i), k));
            }
        }
        b.finish(recs, ScanInfo::default())
    };
    let probe = build(Vec::new());
    let recs = roots
        .iter()
        .map(|(p, st)| RootRecord {
            requested: PathBuf::from(p),
            path: Some(PathBuf::from(p)),
            status: *st,
            node: sweep::classify::find_node(&probe, p.as_bytes()),
            issue: None,
        })
        .collect();
    build(recs)
}

/// Registered locations as target discovery resolves them for `/r/home`.
fn registered_locations() -> Locations {
    let targets = sweep::targets::resolve(&sweep::targets::Env {
        platform: sweep::platform::Platform::Darwin,
        home: PathBuf::from("/r/home"),
        getenv: &|_| None,
        read_file: &|_| None,
        probe: None,
    });
    Locations::from_targets(
        sweep::platform::Platform::Darwin,
        std::path::Path::new("/r/home"),
        &targets,
    )
}

/// Resolution of registered locations: a large home with several tool
/// locations, the same scan with many redundant covered requested roots, a
/// wildcard location (`/private/var/folders/*/*/C`), and narrow file and
/// directory roots.
fn locations_paths(c: &mut Criterion) {
    let (projects, files, crates, apps, shards) = if full_run() {
        (400, 40, 3_000, 800, 40)
    } else {
        (20, 5, 50, 20, 4)
    };
    let mut home = PathTree::default();
    for p in 0..projects {
        for f in 0..files {
            home.add(&format!(".claude/projects/p{p:04}/s{f}.jsonl"));
        }
    }
    for k in 0..crates {
        home.add(&format!(".cargo/registry/src/idx/c{k:05}-1.0.0/src/lib.rs"));
        home.add(&format!(".cargo/registry/src/idx/c{k:05}-1.0.0/Cargo.toml"));
    }
    for a in 0..apps {
        home.add(&format!("Library/Caches/app{a:04}/blob"));
    }
    for d in 0..365 {
        home.add(&format!(
            ".codex/sessions/2026/{:02}/{:02}/r{d}.jsonl",
            d / 31 + 1,
            d % 31 + 1
        ));
    }
    let broad = path_result(
        b"/r/home",
        false,
        &home,
        &[("/r/home".into(), RootStatus::Scanned)],
    );
    // Covered requested roots: every project directory (the shape of
    // `sweep artifacts ~ ~/.claude/projects/p0000 ...`).
    let mut overlapping: Vec<(String, RootStatus)> = vec![("/r/home".into(), RootStatus::Scanned)];
    overlapping.push(("/r/home/.claude/projects".into(), RootStatus::Covered));
    for p in 0..projects {
        overlapping.push((
            format!("/r/home/.claude/projects/p{p:04}"),
            RootStatus::Covered,
        ));
    }
    for k in 0..crates.min(2_000) {
        overlapping.push((
            format!("/r/home/.cargo/registry/src/idx/c{k:05}-1.0.0"),
            RootStatus::Covered,
        ));
    }
    let many = path_result(b"/r/home", false, &home, &overlapping);
    // Wildcard location: shards × users with a `C` and a `T` each.
    let mut vf = PathTree::default();
    for a in 0..shards {
        for b in 0..shards {
            vf.add(&format!("{a:02}/u{b:03}/C/com.app/cache.db"));
            vf.add(&format!("{a:02}/u{b:03}/T/tmp.bin"));
            vf.add(&format!("{a:02}/u{b:03}/0/x"));
        }
    }
    let wild = path_result(
        b"/private/var/folders",
        false,
        &vf,
        &[("/private/var/folders".into(), RootStatus::Scanned)],
    );
    // Narrow roots.
    let mut sess = PathTree::default();
    for f in 0..files {
        sess.add(&format!("s{f}.jsonl"));
    }
    let dir_root = path_result(
        b"/r/home/.claude/projects/p0000",
        false,
        &sess,
        &[("/r/home/.claude/projects/p0000".into(), RootStatus::Scanned)],
    );
    let file_root = path_result(
        b"/r/home/.claude/projects/p0000/s0.jsonl",
        true,
        &PathTree::default(),
        &[(
            "/r/home/.claude/projects/p0000/s0.jsonl".into(),
            RootStatus::Scanned,
        )],
    );
    let locs = registered_locations();
    let mut g = c.benchmark_group("classify/locations");
    g.sample_size(10);
    for (name, res) in [
        ("broad_home", &broad),
        ("overlapping_roots", &many),
        ("wildcard_var_folders", &wild),
        ("narrow_dir_root", &dir_root),
        ("narrow_file_root", &file_root),
    ] {
        let cls = classify(res, &locs, 1, &|| false).unwrap();
        // A benchmark of a classifier that labels nothing measures nothing.
        if name != "narrow_file_root" {
            assert!(cls.build_stats().matches > 0, "{name} is labelled");
        }
        if full_run() {
            println!(
                "classify/locations/{name}: {} entries, {} requested roots, {} labelled, {:?}",
                res.len(),
                res.roots().len(),
                cls.direct_len(),
                cls.build_stats().elapsed
            );
        }
        g.bench_function(name, |b| {
            b.iter(|| classify(res, &locs, 1, &|| false).unwrap())
        });
    }
    g.finish();
}

criterion_group!(
    benches,
    trees,
    wide_dir,
    explorer_paths,
    nested_roots,
    locations_paths
);
criterion_main!(benches);
