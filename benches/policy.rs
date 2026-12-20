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
//! worktree case, an artifact 200 levels deep, independently scanned nested
//! roots (excluded placeholders in a covering tree), a result with ~100k
//! labelled entries, repeated interactive assessment of a browsed
//! directory, and the memory of the assessor next to the classification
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
        let mut by = vec![0usize; Disposition::ALL.len()];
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

/// A synthetic entry: a file (`kids: None`) or a directory.
struct N {
    name: String,
    state: State,
    kids: Option<Vec<N>>,
    /// A directory on device `dev` that reports itself as a mount point.
    mount: Option<u64>,
}

fn file(name: &str) -> N {
    N {
        name: name.to_string(),
        state: State::Scanned,
        kids: None,
        mount: None,
    }
}

fn dir(name: &str, kids: Vec<N>) -> N {
    N {
        name: name.to_string(),
        state: State::Scanned,
        kids: Some(kids),
        mount: None,
    }
}

/// A fully scanned mount of another filesystem (`--cross-devices`).
fn mounted(name: &str, dev: u64, kids: Vec<N>) -> N {
    N {
        mount: Some(dev),
        ..dir(name, kids)
    }
}

/// A directory the covering traversal did not enter (no children).
fn placeholder(name: &str, state: State) -> N {
    N {
        name: name.to_string(),
        state,
        kids: Some(Vec::new()),
        mount: None,
    }
}

fn add_kids(b: &mut ScanBuilder, parent: NodeId, kids: &mut [N], ino: &mut u64) {
    if kids.is_empty() {
        return;
    }
    kids.sort_by(|a, b| a.name.cmp(&b.name));
    let metas: Vec<Meta> = kids
        .iter()
        .enumerate()
        .map(|(i, k)| match (&k.kids, k.mount) {
            (Some(_), Some(dev)) => Meta {
                dev,
                mount_point: true,
                ..dir_meta(ino)
            },
            (Some(_), None) => dir_meta(ino),
            (None, _) => file_meta(ino, 1_000 + (i as u64 * 7919) % 100_000),
        })
        .collect();
    let first = b
        .add_children(
            parent,
            kids.iter().zip(&metas).map(|(k, m)| ChildSpec {
                name: k.name.as_bytes(),
                meta: Some(m),
                kind: m.kind,
                state: k.state,
            }),
        )
        .unwrap();
    for (i, k) in kids.iter_mut().enumerate() {
        if k.state == State::Scanned
            && let Some(sub) = k.kids.as_mut()
        {
            add_kids(b, NodeId::from_index(first.index() + i), sub, ino);
        }
    }
}

/// Builds one tree per `(root path, children)`, each a requested root.
fn build_trees(trees: Vec<(&str, Vec<N>)>) -> ScanResult {
    build_trees_with_aliases(trees, &[])
}

/// [`build_trees`] plus requested roots `(resolved path, index of the tree
/// it was matched to)`: aliases the scanner established by identity.
fn build_trees_with_aliases(trees: Vec<(&str, Vec<N>)>, aliases: &[(String, usize)]) -> ScanResult {
    let mut ino = 1;
    let mut b = ScanBuilder::new();
    let mut roots = Vec::new();
    for (path, mut kids) in trees {
        let t = b
            .add_tree(path.as_bytes(), &dir_meta(&mut ino), State::Scanned)
            .unwrap();
        add_kids(&mut b, t, &mut kids, &mut ino);
        roots.push(RootRecord {
            requested: PathBuf::from(path),
            path: Some(PathBuf::from(path)),
            status: RootStatus::Scanned,
            node: Some(t),
            issue: None,
        });
    }
    for (path, k) in aliases {
        let node = roots[*k].node;
        roots.push(RootRecord {
            requested: PathBuf::from(path),
            path: Some(PathBuf::from(path)),
            status: RootStatus::Duplicate,
            node,
            issue: None,
        });
    }
    b.finish(roots, ScanInfo::default())
}

fn files(n: usize) -> Vec<N> {
    (0..n).map(|i| file(&format!("f{i:04}.dat"))).collect()
}

fn rust_crate(name: &str, n: usize) -> N {
    dir(
        name,
        vec![
            file("Cargo.toml"),
            dir("src", files(n)),
            dir("target", vec![file("CACHEDIR.TAG"), dir("debug", files(n))]),
        ],
    )
}

fn home_locations(home: &str) -> Locations {
    let targets = sweep::targets::resolve(&sweep::targets::Env {
        platform: sweep::platform::Platform::Darwin,
        home: PathBuf::from(home),
        getenv: &|_| None,
        read_file: &|_| None,
        probe: None,
    });
    Locations::from_targets(
        sweep::platform::Platform::Darwin,
        std::path::Path::new(home),
        &targets,
    )
}

/// Finds an absolute path through the result's entry points.
fn at(res: &ScanResult, path: &str) -> NodeId {
    sweep::storage::locate::find(res, path.as_bytes()).unwrap_or_else(|| panic!("{path}"))
}

fn prepared(
    c: &mut Criterion,
    group: &str,
    res: &ScanResult,
    locs: &Locations,
    points: &[(&str, NodeId)],
    rounds: usize,
) {
    let cls = classify(res, locs, 1, &|| false).unwrap();
    let reg = Registry::builtin().unwrap();
    let tools = ToolContext::unknown();
    let a = Assessor::new(res, &cls, &reg, &tools, &|| false).unwrap();
    for (name, n) in points {
        let x = a.assess(*n);
        eprintln!(
            "{group}: entries={} labelled={} {name}={:?} reasons={}",
            res.len(),
            cls.direct_len(),
            x.disposition,
            x.reasons.len()
        );
    }
    let mut g = c.benchmark_group(group);
    g.sample_size(10);
    g.bench_function("assessor_new", |b| {
        b.iter(|| Assessor::new(res, &cls, &reg, &tools, &|| false).unwrap())
    });
    g.bench_function(format!("assess_points_x{rounds}"), |b| {
        b.iter(|| {
            (0..rounds)
                .map(|_| {
                    points
                        .iter()
                        .map(|(_, n)| a.assess(*n).reasons.len())
                        .sum::<usize>()
                })
                .sum::<usize>()
        })
    });
    g.finish();
}

/// A Rust crate 200 directories deep, with labelled entries on the way.
fn deep_nesting(c: &mut Criterion) {
    let depth = if full_run() { 200 } else { 20 };
    let mut cur = rust_crate("crate", 8);
    for i in (0..depth).rev() {
        let mut k = files(2);
        k.push(cur);
        if i % 10 == 0 {
            k.push(dir("node_modules", files(2)));
            k.push(file("package.json"));
        }
        cur = dir(&format!("d{i:03}"), k);
    }
    let res = build_trees(vec![("/r", vec![cur])]);
    let mut deep = String::from("/r");
    for i in 0..depth {
        deep.push_str(&format!("/d{i:03}"));
    }
    let points = [
        ("top", at(&res, "/r")),
        ("middle", at(&res, "/r/d000/d001")),
        ("target", at(&res, &format!("{deep}/crate/target"))),
        (
            "leaf",
            at(&res, &format!("{deep}/crate/target/debug/f0000.dat")),
        ),
    ];
    prepared(c, "policy/deep_nesting", &res, &locations(), &points, 1);
}

/// `sweep /h /h/p0 … /h/.claude` with the nested roots excluded from the
/// covering traversal: each nested root is its own tree, and the covering
/// tree holds placeholders for them.
fn nested_roots(c: &mut Criterion) {
    let n = if full_run() { 64 } else { 8 };
    let mut home = vec![
        placeholder(".claude", State::Excluded),
        dir("docs", files(20)),
    ];
    let mut trees = Vec::new();
    for i in 0..n {
        home.push(placeholder(&format!("p{i:02}"), State::Excluded));
    }
    let mut paths = Vec::new();
    for i in 0..n {
        paths.push(format!("/h/p{i:02}"));
    }
    trees.push(("/h", home));
    trees.push((
        "/h/.claude",
        vec![
            file(".credentials.json"),
            dir("debug", files(8)),
            file("settings.json"),
        ],
    ));
    for p in &paths {
        let c = rust_crate("x", 8);
        trees.push((p.as_str(), c.kids.unwrap_or_default()));
    }
    let res = build_trees(trees);
    let mut points = vec![("home", at(&res, "/h")), ("claude", at(&res, "/h/.claude"))];
    points.push(("p00/target", at(&res, "/h/p00/target")));
    points.push(("p00/leaf", at(&res, "/h/p00/target/debug/f0000.dat")));
    prepared(
        c,
        "policy/nested_roots",
        &res,
        &home_locations("/h"),
        &points,
        1,
    );
}

/// ~100k entries with a direct label (Rust crates with `target` and
/// `src`, Node packages with `node_modules`).
fn many_labels(c: &mut Criterion) {
    let crates = if full_run() { 25_000 } else { 1_000 };
    let mut kids = Vec::new();
    for i in 0..crates {
        if i % 2 == 0 {
            kids.push(rust_crate(&format!("c{i:05}"), 0));
        } else {
            kids.push(dir(
                &format!("c{i:05}"),
                vec![file("package.json"), dir("node_modules", files(1))],
            ));
        }
    }
    let res = build_trees(vec![("/r", vec![dir("work", kids)])]);
    let points = [("work", at(&res, "/r/work")), ("top", at(&res, "/r"))];
    prepared(c, "policy/many_labels", &res, &locations(), &points, 1);
}

/// The explorer browsing one directory: every child of `/r/mono` (1 000
/// entries) assessed, ten times over one assessor.
fn interactive(c: &mut Criterion) {
    let shape = Shape {
        packages: 2,
        files: 2,
        depth: 1,
        misc: 1,
        mono: 1000,
        sessions: 10,
        worktrees: 1,
    };
    let res = build(&shape);
    let mono = find(&res, "/r/mono");
    let names: Vec<String> = (0..1000).map(|i| format!("child{i}")).collect();
    let points: Vec<(&str, NodeId)> = res
        .node(mono)
        .children()
        .zip(&names)
        .map(|(c, n)| (n.as_str(), c))
        .collect();
    let mut g = c.benchmark_group("policy/interactive");
    g.sample_size(10);
    let cls = classify(&res, &locations(), 1, &|| false).unwrap();
    let reg = Registry::builtin().unwrap();
    let tools = ToolContext::unknown();
    let a = Assessor::new(&res, &cls, &reg, &tools, &|| false).unwrap();
    g.bench_function("browse_1000_x10", |b| {
        b.iter(|| {
            (0..10)
                .map(|_| {
                    points
                        .iter()
                        .map(|(_, n)| a.assess(*n).reasons.len())
                        .sum::<usize>()
                })
                .sum::<usize>()
        })
    });
    g.finish();
}

/// Nested roots related to the covering tree only through recorded
/// aliases: each `/fw/pNN` tree is also requested as `/h/pNN` (a
/// duplicate root matched by identity), where the covering tree `/h` holds
/// an excluded placeholder; half the nested trees hold credentials.
fn alias_roots(c: &mut Criterion) {
    let n = if full_run() { 64 } else { 8 };
    let mut home = vec![dir("docs", files(20))];
    for i in 0..n {
        home.push(placeholder(&format!("p{i:02}"), State::Excluded));
    }
    let mut trees = vec![("/h", home)];
    let paths: Vec<String> = (0..n).map(|i| format!("/fw/p{i:02}")).collect();
    for (i, p) in paths.iter().enumerate() {
        let mut k = rust_crate("x", 8).kids.unwrap_or_default();
        if i % 2 == 0 {
            k.push(dir(".claude", vec![file(".credentials.json")]));
        }
        trees.push((p.as_str(), k));
    }
    let aliases: Vec<(String, usize)> = (0..n).map(|i| (format!("/h/p{i:02}"), i + 1)).collect();
    let res = build_trees_with_aliases(trees, &aliases);
    let points = [
        ("home", at(&res, "/h")),
        ("p00", at(&res, "/fw/p00")),
        ("p00/target", at(&res, "/fw/p00/target")),
    ];
    prepared(
        c,
        "policy/alias_roots",
        &res,
        &home_locations("/h"),
        &points,
        1,
    );
}

/// One nested tree reachable through several enclosing trees: `/a`, `/b`
/// and `/c` each hold a placeholder at which the tree `/n` is recorded
/// (three aliases), and every enclosing tree also holds many crates.
fn multi_attach(c: &mut Criterion) {
    let n = if full_run() { 400 } else { 40 };
    let mut trees = Vec::new();
    for t in ["/a", "/b", "/c"] {
        let mut k: Vec<N> = (0..n).map(|i| rust_crate(&format!("c{i:03}"), 2)).collect();
        k.push(placeholder("shared", State::Excluded));
        trees.push((t, k));
    }
    trees.push(("/n", vec![dir(".claude", vec![file(".credentials.json")])]));
    let aliases: Vec<(String, usize)> = ["/a/shared", "/b/shared", "/c/shared"]
        .iter()
        .map(|p| (p.to_string(), 3))
        .collect();
    let res = build_trees_with_aliases(trees, &aliases);
    let points = [
        ("a", at(&res, "/a")),
        ("b", at(&res, "/b")),
        ("n", at(&res, "/n")),
        ("a/c000/target", at(&res, "/a/c000/target")),
    ];
    prepared(
        c,
        "policy/multi_attach",
        &res,
        &home_locations("/h"),
        &points,
        1,
    );
}

/// A large work tree scanned with `--cross-devices`: every 50th crate's
/// `target/debug` is a fully scanned mount of another device.
fn boundaries(c: &mut Criterion) {
    let crates = if full_run() { 5_000 } else { 200 };
    let mut kids = Vec::new();
    for i in 0..crates {
        let name = format!("c{i:05}");
        if i % 50 == 0 {
            kids.push(dir(
                &name,
                vec![
                    file("Cargo.toml"),
                    dir("src", files(4)),
                    dir(
                        "target",
                        vec![file("CACHEDIR.TAG"), mounted("debug", 2, files(4))],
                    ),
                ],
            ));
        } else {
            kids.push(rust_crate(&name, 4));
        }
    }
    let res = build_trees(vec![("/r", vec![dir("work", kids)])]);
    let points = [
        ("work", at(&res, "/r/work")),
        ("mounted target", at(&res, "/r/work/c00000/target")),
        ("plain target", at(&res, "/r/work/c00001/target")),
    ];
    prepared(c, "policy/boundaries", &res, &locations(), &points, 100);
}

/// A Claude Code debug directory with many per-session logs and unrelated
/// files mixed in: membership is evaluated for every child.
fn collection_members(c: &mut Criterion) {
    let n = if full_run() { 20_000 } else { 500 };
    let mut logs: Vec<N> = (0..n)
        .map(|i| file(&format!("{:08x}-0000-4000-8000-{:012x}.txt", i, i)))
        .collect();
    for i in 0..n / 20 {
        logs.push(file(&format!("notes{i:04}.db")));
    }
    let res = build_trees(vec![(
        "/r",
        vec![dir("home", vec![dir(".claude", vec![dir("debug", logs)])])],
    )]);
    let points = [
        ("debug", at(&res, "/r/home/.claude/debug")),
        (
            "member",
            at(
                &res,
                "/r/home/.claude/debug/00000000-0000-4000-8000-000000000000.txt",
            ),
        ),
        ("other", at(&res, "/r/home/.claude/debug/notes0000.db")),
    ];
    prepared(
        c,
        "policy/collection_members",
        &res,
        &home_locations("/r/home"),
        &points,
        100,
    );
}

criterion_group!(
    benches,
    registry,
    trees,
    nested_worktrees,
    deep_nesting,
    nested_roots,
    many_labels,
    interactive,
    alias_roots,
    multi_attach,
    boundaries,
    collection_members
);
criterion_main!(benches);
