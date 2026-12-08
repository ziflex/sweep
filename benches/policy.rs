//! Cleanup-policy assessment on synthetic results built straight from
//! `ScanBuilder` (no filesystem): a developer-machine shaped tree with a
//! monorepo of Node and Rust packages (`node_modules`, `target`), an AI tool
//! home (`~/.claude` with credentials, transcripts and debug logs,
//! `~/.codex` with sessions, a state database and agent worktrees), a Cargo
//! home and plain data, at ~100k, ~400k and ~800k entries, plus a chain of
//! nested agent worktrees.
//!
//! Measured: registry validation, `Assessor::new` (the per-scan preparation
//! proportional to labelled entries), assessing every artifact root of the
//! summary, 1 000 point assessments spread over the result, the nested
//! worktree case, and the memory of the assessor next to the classification
//! index it is derived from. `cargo test --benches` runs every benchmark once
//! on the small input; `cargo bench --bench policy` measures all sizes and
//! prints the figures `docs/performance.md` quotes.

use criterion::{Criterion, criterion_group, criterion_main};
use std::path::PathBuf;
use std::time::Instant;
use sweep::classify::{Locations, Summary, classify};
use sweep::platform::{Kind, Meta};
use sweep::policy::{Assessment, Assessor, Disposition, Reason, Registry, ToolContext};
use sweep::storage::{
    ChildSpec, NodeId, RootRecord, RootStatus, ScanBuilder, ScanInfo, ScanResult, State,
};

const BASE_NS: i64 = 1_700_000_000 * 1_000_000_000;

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
    ClaudeProjects,
    Codex,
    CodexWorktrees,
    CargoHome,
    Plain(u8),
    Mono,
    Pkg,
    /// A Rust crate with agent worktrees inside, recursively.
    Wt(u8),
    WtCfg(u8),
    WtList(u8),
}

struct Shape {
    packages: usize,
    files: usize,
    depth: u8,
    misc: u8,
    mono: usize,
    sessions: usize,
    worktrees: u8,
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
        Dir::Home => vec![
            g(".cargo", Dir::CargoHome),
            g(".claude", Dir::Claude),
            g(".codex", Dir::Codex),
        ],
        Dir::Claude => vec![
            f(".credentials.json"),
            g("debug", Dir::Plain(1)),
            g("file-history", Dir::Plain(s.depth)),
            g("projects", Dir::ClaudeProjects),
            f("settings.json"),
        ],
        Dir::ClaudeProjects => (0..s.sessions)
            .map(|i| (format!("proj{i:04}").into_bytes(), Some(Dir::Plain(0))))
            .collect(),
        Dir::Codex => vec![
            f("AGENTS.md"),
            f("auth.json"),
            f("config.toml"),
            g("sessions", Dir::Plain(s.depth)),
            g("shell_snapshots", Dir::Plain(0)),
            f("state_5.sqlite"),
            g("worktrees", Dir::CodexWorktrees),
        ],
        Dir::CodexWorktrees => (0..4)
            .map(|i| (format!("w{i}").into_bytes(), Some(Dir::Wt(s.worktrees))))
            .collect(),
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
                f(".git"),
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
    };
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

fn build(s: &Shape) -> ScanResult {
    let mut ino = 1;
    let mut b = ScanBuilder::new();
    let r = b
        .add_tree(b"/r", &dir_meta(&mut ino), State::Scanned)
        .unwrap();
    let mut queue = std::collections::VecDeque::from([(r, Dir::Root)]);
    while let Some((parent, d)) = queue.pop_front() {
        let list = kids(d, s);
        if list.is_empty() {
            continue;
        }
        let metas: Vec<Meta> = list
            .iter()
            .enumerate()
            .map(|(i, (_, sub))| match sub {
                Some(_) => dir_meta(&mut ino),
                None => file_meta(&mut ino, 1_000 + (i as u64 * 7919) % 100_000),
            })
            .collect();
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
    b.finish(
        vec![RootRecord {
            requested: PathBuf::from("/r"),
            path: Some(PathBuf::from("/r")),
            status: RootStatus::Scanned,
            node: Some(r),
            issue: None,
        }],
        ScanInfo::default(),
    )
}

fn locations() -> Locations {
    let targets = sweep::targets::resolve(&sweep::targets::Env {
        home: PathBuf::from("/r/home"),
        getenv: &|_| None,
        read_file: &|_| None,
        probe: None,
    });
    Locations::from_targets(std::path::Path::new("/r/home"), &targets)
}

fn full_run() -> bool {
    std::env::args().any(|a| a == "--bench")
}

fn shapes() -> Vec<(&'static str, Shape)> {
    let small = Shape {
        packages: 4,
        files: 6,
        depth: 3,
        misc: 6,
        mono: 1000,
        sessions: 200,
        worktrees: 1,
    };
    if !full_run() {
        return vec![("100k", small)];
    }
    vec![
        ("100k", small),
        (
            "400k",
            Shape {
                packages: 8,
                files: 6,
                depth: 4,
                misc: 7,
                mono: 3000,
                sessions: 1000,
                worktrees: 1,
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
                sessions: 2000,
                worktrees: 1,
            },
        ),
    ]
}

/// The entry at `path`, by walking names from the root.
fn find(res: &ScanResult, path: &str) -> NodeId {
    let mut id = res.trees()[0];
    for name in path.trim_start_matches("/r/").split('/') {
        id = res
            .node(id)
            .children()
            .find(|c| res.node(*c).name_bytes() == name.as_bytes())
            .unwrap_or_else(|| panic!("{path}: no {name}"));
    }
    id
}

fn trees(c: &mut Criterion) {
    let locs = locations();
    let reg = Registry::builtin().unwrap();
    let tools = ToolContext::unknown();
    for (label, shape) in shapes() {
        let res = build(&shape);
        let cls = classify(&res, &locs, 1, &|| false).unwrap();
        let summary = Summary::compute(&res, &cls, &|| false).unwrap();
        let roots: Vec<NodeId> = summary.artifacts().iter().map(|a| a.node).collect();
        let t0 = Instant::now();
        let a = Assessor::new(&res, &cls, &reg, &tools, &|| false).unwrap();
        let prep = t0.elapsed();
        let t1 = Instant::now();
        let all: Vec<Assessment> = roots.iter().map(|n| a.assess(*n)).collect();
        let assess = t1.elapsed();
        let mut by = [0usize; 6];
        for x in &all {
            by[x.disposition.restrictiveness() as usize] += 1;
        }
        let home = a.assess(find(&res, "/r/home"));
        assert_eq!(home.disposition, Disposition::Protected);
        eprintln!(
            "policy/{label}: entries={} labelled={} artifacts={} prepare={prep:?} \
             assess_all={assess:?} assessor={} KiB index={} KiB registry={} B \
             dispositions(regenerable..protected)={by:?} home_reasons={}",
            res.totals().entries(),
            cls.build_stats().matches,
            roots.len(),
            a.memory_usage() >> 10,
            cls.memory_usage().total() >> 10,
            reg.memory_usage(),
            home.reasons.len(),
        );
        drop(all);
        let n = res.len();
        let step = (n / 1000).max(1);
        let probe: Vec<NodeId> = (0..n).step_by(step).map(NodeId::from_index).collect();

        let mut g = c.benchmark_group(format!("policy/{label}"));
        g.sample_size(10);
        g.bench_function("assessor_new", |b| {
            b.iter(|| Assessor::new(&res, &cls, &reg, &tools, &|| false).unwrap())
        });
        g.bench_function("assess_artifacts", |b| {
            b.iter(|| {
                roots
                    .iter()
                    .map(|n| a.assess(*n).reasons.len())
                    .sum::<usize>()
            })
        });
        g.bench_function("assess_point_x1000", |b| {
            b.iter(|| {
                probe
                    .iter()
                    .map(|n| a.assess(*n).reasons.len())
                    .sum::<usize>()
            })
        });
        g.finish();
    }
}

fn registry(c: &mut Criterion) {
    eprintln!(
        "policy: policies={} size_of<Assessment>={} size_of<Reason>={} size_of<Policy>={}",
        Registry::builtin().unwrap().all().len(),
        std::mem::size_of::<Assessment>(),
        std::mem::size_of::<Reason>(),
        std::mem::size_of::<sweep::policy::Policy>(),
    );
    c.bench_function("policy/registry_build", |b| {
        b.iter(|| Registry::builtin().unwrap())
    });
}

/// Agent worktrees nested in agent worktrees: every level is an assessment
/// whose descendants include the levels below.
fn nested_worktrees(c: &mut Criterion) {
    let depth = if full_run() { 6 } else { 3 };
    let shape = Shape {
        packages: 0,
        files: 2,
        depth: 1,
        misc: 0,
        mono: 0,
        sessions: 0,
        worktrees: depth,
    };
    let res = build(&shape);
    let cls = classify(&res, &locations(), 1, &|| false).unwrap();
    let reg = Registry::builtin().unwrap();
    let tools = ToolContext::unknown();
    let a = Assessor::new(&res, &cls, &reg, &tools, &|| false).unwrap();
    let top = find(&res, "/r/home/.codex/worktrees/w0");
    let x = a.assess(top);
    eprintln!(
        "policy/nested_worktrees: depth={depth} entries={} top={:?} reasons={:?}",
        res.len(),
        x.disposition,
        x.reasons
    );
    for r in &x.reasons {
        if let Reason::Descendants { example, .. } = r {
            eprintln!("  strictest below: {}", res.node(*example).path().display());
        }
    }
    let mut g = c.benchmark_group("policy/nested_worktrees");
    g.sample_size(10);
    g.bench_function("assessor_new", |b| {
        b.iter(|| Assessor::new(&res, &cls, &reg, &tools, &|| false).unwrap())
    });
    g.bench_function("assess_top", |b| b.iter(|| a.assess(top)));
    g.finish();
}

criterion_group!(benches, registry, trees, nested_worktrees);
criterion_main!(benches);
