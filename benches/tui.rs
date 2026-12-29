//! Explorer responsiveness on synthetic results built straight from
//! `ScanBuilder` (no filesystem): trees of ~100k, ~500k and ~1M entries and
//! one directory with 100k children.
//!
//! Interactive paths (navigation, cursor move + frame, local filter,
//! selection totals) should stay under one 60 Hz frame (16 ms). Whole-scan
//! queries (global search, largest files, selection-local unique) run on
//! the query worker, off the UI thread; their time is the delay before the
//! answer appears, never a frozen UI.
//!
//! `cargo test --benches` runs every benchmark once on the small inputs;
//! `cargo bench --bench tui` measures all sizes and prints memory figures.

use criterion::{BatchSize, Criterion, criterion_group, criterion_main};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use sweep::platform::{Kind, Meta};
use sweep::scanner::Exclude;
use sweep::storage::{
    ChildSpec, NodeId, RootRecord, RootStatus, ScanBuilder, ScanInfo, ScanResult, State,
};
use sweep::tui::app::App;
use sweep::tui::driver::DriverEvent;
use sweep::tui::listing::{Listing, ListingKey};
use sweep::tui::query::{self, FilesSpec, SearchSpec, SelectionSpec};
use sweep::tui::state::{Filter, Measure, Sort, SortKey, TypeFilter};
use sweep::tui::{Config, Msg, ScanRequest, Scope, views};
use sweep::tui::{locate, reconcile};

#[path = "tui/tree_time.rs"]
mod tree_time;

const BASE_NS: i64 = 1_700_000_000 * 1_000_000_000;

/// Deterministic pseudo-random sizes and times.
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
}

fn file_meta(rng: &mut Lcg, ino: &mut u64) -> Meta {
    *ino += 1;
    // Every 50th file is a second link to the previous allocation.
    let id = if ino.is_multiple_of(50) {
        *ino - 1
    } else {
        *ino
    };
    let size = rng.next() % 50_000_000;
    Meta {
        kind: Kind::File,
        dev: 1,
        ino: id,
        nlink: if ino.is_multiple_of(50) { 2 } else { 1 },
        size,
        allocated: size.div_ceil(4096) * 4096,
        mtime: BASE_NS + (rng.next() % 1_000_000_000) as i64 * 1_000,
        btime: BASE_NS,
        ..Meta::default()
    }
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

fn finish(b: ScanBuilder, root: NodeId) -> Arc<ScanResult> {
    Arc::new(b.finish(
        vec![RootRecord {
            requested: PathBuf::from("/r"),
            path: Some(PathBuf::from("/r")),
            status: RootStatus::Scanned,
            node: Some(root),
            issue: None,
        }],
        ScanInfo::default(),
    ))
}

/// Fan-out 10, depth 4 (11 111 directories), `files` files per directory.
fn tree(files: usize) -> Arc<ScanResult> {
    const FANOUT: usize = 10;
    const DEPTH: usize = 4;
    let mut rng = Lcg(7);
    let mut ino = 1;
    let mut b = ScanBuilder::new();
    let root = b
        .add_tree(b"/r", &dir_meta(&mut ino), State::Scanned)
        .unwrap();
    let mut level = vec![root];
    for d in 0..=DEPTH {
        let mut next = Vec::new();
        for &parent in &level {
            let subdirs = if d < DEPTH { FANOUT } else { 0 };
            // Names sort subdirectories (d…) before files (f…).
            let mut names: Vec<Vec<u8>> =
                (0..subdirs).map(|i| format!("d{i}").into_bytes()).collect();
            names.extend((0..files).map(|f| {
                let ext = ["dat", "cache", "log", "bin"][f % 4];
                format!("f{f:03}.{ext}").into_bytes()
            }));
            let metas: Vec<Meta> = (0..names.len())
                .map(|i| {
                    if i < subdirs {
                        dir_meta(&mut ino)
                    } else {
                        file_meta(&mut rng, &mut ino)
                    }
                })
                .collect();
            let specs = names.iter().zip(&metas).map(|(name, m)| ChildSpec {
                name,
                meta: Some(m),
                kind: m.kind,
                state: State::Scanned,
            });
            let first = b.add_children(parent, specs).unwrap();
            next.extend((0..subdirs).map(|i| NodeId::from_index(first.index() + i)));
        }
        level = next;
    }
    finish(b, root)
}

/// `/r/wide` with `n` files.
fn wide(n: usize) -> Arc<ScanResult> {
    let mut rng = Lcg(11);
    let mut ino = 1;
    let mut b = ScanBuilder::new();
    let root = b
        .add_tree(b"/r", &dir_meta(&mut ino), State::Scanned)
        .unwrap();
    let wide_meta = dir_meta(&mut ino);
    let first = b
        .add_children(
            root,
            [ChildSpec {
                name: b"wide",
                meta: Some(&wide_meta),
                kind: Kind::Dir,
                state: State::Scanned,
            }],
        )
        .unwrap();
    let names: Vec<Vec<u8>> = (0..n)
        .map(|i| format!("entry-{i:06}.bin").into_bytes())
        .collect();
    let metas: Vec<Meta> = (0..n).map(|_| file_meta(&mut rng, &mut ino)).collect();
    b.add_children(
        first,
        names.iter().zip(&metas).map(|(name, m)| ChildSpec {
            name,
            meta: Some(m),
            kind: Kind::File,
            state: State::Scanned,
        }),
    )
    .unwrap();
    finish(b, root)
}

fn app(res: &Arc<ScanResult>) -> App {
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
            locations: Default::default(),
        }),
        Instant::now(),
    );
    a.take_effects();
    a
}

fn key(a: &mut App, c: KeyCode) {
    a.update(
        Msg::Key(KeyEvent::new(c, KeyModifiers::NONE)),
        Instant::now(),
    );
    a.take_effects();
}

fn never() -> bool {
    false
}

fn full_run() -> bool {
    std::env::args().any(|a| a == "--bench")
}

fn trees(c: &mut Criterion) {
    let sizes: &[(&str, usize)] = if full_run() {
        &[("100k", 8), ("500k", 44), ("1m", 89)]
    } else {
        &[("100k", 8)]
    };
    for &(label, per_dir) in sizes {
        let res = tree(per_dir);
        let entries = res.totals().entries();
        if full_run() {
            eprintln!(
                "tui/{label}: {entries} entries, result {} MiB",
                res.memory_usage().total() >> 20
            );
        }
        let mut g = c.benchmark_group(format!("tui/{label}"));
        g.sample_size(10);

        g.bench_function("enter_and_leave", |bch| {
            let mut a = app(&res);
            bch.iter(|| {
                key(&mut a, KeyCode::Enter);
                key(&mut a, KeyCode::Backspace);
            })
        });
        g.bench_function("cursor_move_and_frame_200x60", |bch| {
            let mut a = app(&res);
            let mut term = Terminal::new(TestBackend::new(200, 60)).unwrap();
            bch.iter(|| {
                key(&mut a, KeyCode::Down);
                term.draw(|f| views::render(f, &a)).unwrap();
            })
        });
        g.bench_function("select_toggle_sync_totals", |bch| {
            let mut a = app(&res);
            bch.iter(|| {
                key(&mut a, KeyCode::Char(' ')); // select d0 (and advance)
                key(&mut a, KeyCode::Up);
                key(&mut a, KeyCode::Char(' ')); // unselect
                key(&mut a, KeyCode::Up);
            })
        });

        let spec = SearchSpec {
            tree: None,
            age: Default::default(),
            text: "f007".into(),
            by_path: false,
            kind: TypeFilter::All,
            min_size: 0,
            measure: Measure::Allocated,
            sort: Sort::default(),
        };
        g.bench_function("global_search_name", |bch| {
            bch.iter(|| query::search(&res, &spec, &never).unwrap())
        });
        let by_path = SearchSpec {
            text: "/d3/d1/".into(),
            by_path: true,
            ..spec.clone()
        };
        g.bench_function("global_search_path", |bch| {
            bch.iter(|| query::search(&res, &by_path, &never).unwrap())
        });
        let files = FilesSpec {
            min_size: 45_000_000,
            measure: Measure::Allocated,
            sort: Sort::default(),
            text: String::new(),
        };
        g.bench_function("largest_files_45mb", |bch| {
            bch.iter(|| query::largest_files(&res, &files, &never).unwrap())
        });
        let all = SelectionSpec {
            roots: res.trees().to_vec(),
        };
        g.bench_function("selection_local_unique_everything", |bch| {
            bch.iter(|| query::selection(&res, &all, &never).unwrap())
        });
        g.bench_function("details_scroll_and_frame_200x60", |bch| {
            let mut a = app(&res);
            key(&mut a, KeyCode::Char('I'));
            let mut term = Terminal::new(TestBackend::new(200, 60)).unwrap();
            bch.iter(|| {
                key(&mut a, KeyCode::Down);
                key(&mut a, KeyCode::Up);
                term.draw(|f| views::render(f, &a)).unwrap();
            })
        });
        g.finish();

        // Carrying a selection across a rescan: an identical second result
        // (every entry kept, the most expensive outcome), against the
        // path-only lookup the explorer did before identities were checked.
        if label == "100k" || full_run() {
            let again = tree(per_dir);
            let mut g = c.benchmark_group(format!("tui/{label}/rescan"));
            g.sample_size(10);
            // 10k selected, then 100k (everything on the ~100k tree).
            for n in [10_000usize, 100_000.min(res.len())] {
                let picked = spread(&res, n);
                let carried = reconcile::capture(&res, picked.iter().copied());
                assert_eq!(
                    reconcile::reconcile(carried.clone(), &res, &again)
                        .kept
                        .len(),
                    n
                );
                g.bench_function(
                    format!("capture_and_reconcile_{}k", n.div_ceil(1000)),
                    |bch| {
                        bch.iter(|| {
                            let c = reconcile::capture(&res, picked.iter().copied());
                            reconcile::reconcile(c, &res, &again)
                        })
                    },
                );
                g.bench_function(format!("path_only_carry_{}k", n.div_ceil(1000)), |bch| {
                    bch.iter(|| {
                        picked
                            .iter()
                            .filter_map(|&id| locate::find(&again, &locate::path_of(&res, id)))
                            .count()
                    })
                });
            }
            g.finish();
        }
    }
}

/// `n` entries spread evenly over the result (directories and files).
fn spread(res: &ScanResult, n: usize) -> Vec<NodeId> {
    let len = res.len();
    assert!(n <= len);
    (0..n).map(|i| NodeId::from_index(i * len / n)).collect()
}

fn wide_dir(c: &mut Criterion) {
    let res = wide(100_000);
    let dir = NodeId::from_index(res.trees()[0].index() + 1);
    assert_eq!(res.node(dir).child_count(), 100_000);
    let mut g = c.benchmark_group("tui/wide100k");
    g.sample_size(10);
    for key_ in [
        SortKey::Size,
        SortKey::Name,
        SortKey::Modified,
        SortKey::Entries,
        SortKey::Kind,
    ] {
        for m in [Measure::Allocated, Measure::Unique] {
            let k = ListingKey {
                tree: None,
                generation: 1,
                dir,
                measure: m,
                sort: Sort {
                    key: key_,
                    desc: true,
                },
                filter: Filter::default(),
                query: String::new(),
                classified: false,
            };
            g.bench_function(format!("listing_{key_:?}_{m:?}").to_lowercase(), |bch| {
                bch.iter_batched(
                    || k.clone(),
                    |k| Listing::build(&res, k, None),
                    BatchSize::SmallInput,
                )
            });
        }
    }
    if full_run() {
        let l = Listing::build(
            &res,
            ListingKey {
                tree: None,
                generation: 1,
                dir,
                measure: Measure::Allocated,
                sort: Sort::default(),
                filter: Filter::default(),
                query: String::new(),
                classified: false,
            },
            None,
        );
        eprintln!(
            "tui/wide100k: listing rows {} KiB (result {} MiB)",
            (l.rows.capacity() * std::mem::size_of::<NodeId>()) >> 10,
            res.memory_usage().total() >> 20
        );
    }
    g.bench_function("open_dir", |bch| {
        let mut a = app(&res); // single root: the explorer shows /r
        bch.iter(|| {
            key(&mut a, KeyCode::Enter); // into wide (100k rows)
            key(&mut a, KeyCode::Backspace);
        })
    });
    g.bench_function("cursor_move_and_frame_200x60", |bch| {
        let mut a = app(&res);
        key(&mut a, KeyCode::Enter);
        let mut term = Terminal::new(TestBackend::new(200, 60)).unwrap();
        bch.iter(|| {
            key(&mut a, KeyCode::PageDown);
            term.draw(|f| views::render(f, &a)).unwrap();
        })
    });
    g.bench_function("local_filter_keystroke", |bch| {
        let mut a = app(&res);
        key(&mut a, KeyCode::Enter);
        key(&mut a, KeyCode::Char('/'));
        bch.iter(|| {
            key(&mut a, KeyCode::Char('7'));
            key(&mut a, KeyCode::Backspace);
        })
    });
    g.finish();
}

criterion_group!(benches, trees, wide_dir, review);
criterion_main!(run);

fn run() {
    if full_run() {
        // Isolate one fixture per process for peak RSS and cold build time.
        if let Ok(case) = std::env::var("SWEEP_TREE_TIME") {
            tree_time::measure(&case, 100_000);
            return;
        }
    } else {
        for case in ["wide-entry", "wide-tree", "deep-entry", "deep-tree"] {
            tree_time::measure(case, 1_000);
        }
    }

    benches();
}

fn review(c: &mut Criterion) {
    use sweep::tui::query::{Answer, Output, Spec};
    use sweep::tui::review::{AccountingRequest, Category, ListSpec, RowsRequest};
    use sweep::{
        classify::{Analysis, Locations},
        plan::Plan,
        scanner::{CancelToken, Engine, ScanOptions},
        testkit::MemFs,
        tui::{DriverEnv, Harness, View},
    };
    let fs = Arc::new(MemFs::new());
    let units = if full_run() { 320 } else { 20 };
    for p in 0..units {
        fs.file(&format!("/r/p{p:04}/Cargo.toml"), 1, 0).file(
            &format!("/r/p{p:04}/target/CACHEDIR.TAG"),
            0,
            0,
        );
        for f in 0..64 {
            let path = format!("/r/p{p:04}/target/o{f:03}");
            fs.file(&path, 8192, 8192)
                .link(&path, &format!("/r/p{:04}/target/l{f:03}", (p + 1) % units));
        }
    }
    for p in 0..if full_run() { 2048 } else { 32 } {
        fs.file(
            &format!("/r/.claude/projects/p{p:04}/memory/MEMORY.md"),
            1024,
            4096,
        );
    }
    let res = Arc::new(
        Engine::new(fs.clone(), 4)
            .scan(
                &ScanOptions::new(vec!["/r".into()]),
                &CancelToken::new(),
                None,
            )
            .unwrap(),
    );
    let loc = Locations {
        platform: Some(sweep::platform::Platform::Darwin),
        home: b"/r".to_vec(),
        targets: vec![(
            "ai.claude.home",
            b"/r/.claude".to_vec(),
            sweep::targets::Source::Default,
        )],
    };
    let analysis = Arc::new(Analysis::compute(&res, &loc, 1, &never).unwrap());
    let make_app = || {
        let mut a = app(&res);
        a.data.as_mut().unwrap().analysis = sweep::tui::app::AnalysisState::Ready(analysis.clone());
        a
    };
    let flush = |a: &mut App| {
        loop {
            let effects = a.take_effects();
            if effects.is_empty() {
                break;
            }
            for effect in effects {
                if let sweep::tui::app::Effect::Query(q) = effect
                    && let Some(output) = query::execute(&q, &never)
                {
                    a.update(
                        Msg::Answer(Answer {
                            id: q.id,
                            generation: q.generation,
                            output,
                        }),
                        Instant::now(),
                    );
                }
            }
        }
    };
    let mut a = make_app();
    a.update(
        Msg::Key(KeyEvent::new(KeyCode::Char('7'), KeyModifiers::NONE)),
        Instant::now(),
    );
    flush(&mut a);
    let plan = a.review.plan.clone().unwrap();
    let mut selected = plan.0.selection();
    selected
        .extend(
            &plan.0,
            plan.0
                .candidates()
                .iter()
                .filter(|c| c.status() == sweep::plan::Status::Potential)
                .map(|c| c.id()),
        )
        .unwrap();
    if full_run() {
        eprintln!(
            "review: entries={} observations={} units={} plan_heap={} presentation_heap={}",
            res.totals().entries(),
            plan.0.assessments_performed(),
            selected.len(),
            plan.0.memory_usage(),
            a.review.presentation_bytes()
        );
    }
    let mut g = c.benchmark_group("tui/review");
    g.sample_size(10);
    g.bench_function("planner_only", |b| {
        b.iter(|| Plan::build_shared(res.clone(), &analysis.classification, &never).unwrap())
    });
    g.bench_function("prepare_and_publish", |b| {
        b.iter_batched(
            make_app,
            |mut a| {
                a.update(
                    Msg::Key(KeyEvent::new(KeyCode::Char('7'), KeyModifiers::NONE)),
                    Instant::now(),
                );
                flush(&mut a);
            },
            BatchSize::SmallInput,
        )
    });
    g.bench_function("cached_return", |b| {
        b.iter(|| {
            key(&mut a, KeyCode::Esc);
            key(&mut a, KeyCode::Char('7'));
        })
    });
    let mut term = Terminal::new(TestBackend::new(200, 60)).unwrap();
    g.bench_function("cursor_and_frame", |b| {
        b.iter(|| {
            key(&mut a, KeyCode::Down);
            term.draw(|f| views::render(f, &a)).unwrap();
        })
    });
    g.bench_function("toggle_input", |b| {
        b.iter(|| {
            key(&mut a, KeyCode::Char(' '));
        })
    });
    let rowq = query::Query {
        projection: Default::default(),
        id: 42,
        generation: 1,
        result: res.clone(),
        spec: Spec::ReviewRows(RowsRequest {
            plan: plan.clone(),
            selection: selected.clone(),
            revision: 1,
            spec: ListSpec {
                category: Category::All,
                text: "p0".into(),
                ..Default::default()
            },
        }),
    };
    g.bench_function("filter_diagnostics", |b| {
        b.iter(|| query::execute(&rowq, &never))
    });
    let aq = query::Query {
        projection: Default::default(),
        id: 43,
        generation: 1,
        result: res.clone(),
        spec: Spec::ReviewAccounting(AccountingRequest {
            plan: plan.clone(),
            selection: selected,
            revision: 1,
        }),
    };
    g.bench_function("hard_link_accounting", |b| {
        b.iter(|| {
            assert!(matches!(
                query::execute(&aq, &never),
                Some(Output::ReviewAccounting(_))
            ));
        })
    });
    let send_key = |a: &mut App, code| {
        a.update(
            Msg::Key(KeyEvent::new(code, KeyModifiers::NONE)),
            Instant::now(),
        );
    };
    let prepared = || {
        let mut a = make_app();
        send_key(&mut a, KeyCode::Char('7'));
        flush(&mut a);
        assert_eq!(a.review.len(), units);
        a
    };
    let mut bulk = prepared();
    key(&mut bulk, KeyCode::Char('A'));
    assert_eq!(bulk.review.selected(), units);
    g.bench_function("add_matching_input", |b| {
        b.iter_batched_ref(
            prepared,
            |a| key(a, KeyCode::Char('A')),
            BatchSize::LargeInput,
        )
    });
    let mut refresh = prepared();
    g.bench_function("same_list_refresh", |b| {
        b.iter(|| {
            send_key(&mut refresh, KeyCode::Char('c'));
            flush(&mut refresh);
        })
    });
    g.bench_function("list_failure_and_recovery", |b| {
        b.iter(|| {
            send_key(&mut refresh, KeyCode::Char('c'));
            let effects = refresh.take_effects();
            let Some(sweep::tui::app::Effect::Query(q)) = effects.first() else {
                panic!("expected a rows request");
            };
            refresh.update(
                Msg::Answer(Answer {
                    id: q.id,
                    generation: q.generation,
                    output: Output::Failed(query::QueryFailure {
                        kind: query::QueryKind::ReviewRows,
                        message: "injected list failure".into(),
                    }),
                }),
                Instant::now(),
            );
            send_key(&mut refresh, KeyCode::Char('c'));
            flush(&mut refresh);
        })
    });
    let mut diagnostics = prepared();
    key(&mut diagnostics, KeyCode::Char('D'));
    diagnostics.update(Msg::Resize(80, 10), Instant::now());
    assert!(diagnostics.review.len() > 1);
    g.bench_function("diagnostic_page_keys", |b| {
        b.iter(|| {
            key(&mut diagnostics, KeyCode::PageDown);
            key(&mut diagnostics, KeyCode::PageUp);
        })
    });
    let mut detail = prepared();
    key(&mut detail, KeyCode::Enter);
    g.bench_function("resize_open_details", |b| {
        b.iter(|| {
            detail.update(Msg::Resize(40, 10), Instant::now());
            detail.update(Msg::Resize(200, 60), Instant::now());
        })
    });
    let replacement = wide(4);
    g.bench_function("rescan_invalidation", |b| {
        b.iter_batched(
            || {
                let mut a = make_app();
                send_key(&mut a, KeyCode::Char('7'));
                let effects = a.take_effects();
                let Some(sweep::tui::app::Effect::Query(q)) = effects.first() else {
                    panic!("expected a preparation request");
                };
                // Hold the same old plan across samples to measure replacement
                // publication and UI invalidation without allocator noise.
                a.update(
                    Msg::Answer(Answer {
                        id: q.id,
                        generation: q.generation,
                        output: Output::Prepared(plan.clone()),
                    }),
                    Instant::now(),
                );
                flush(&mut a);
                key(&mut a, KeyCode::Char('r'));
                a
            },
            |mut a| {
                a.update(
                    Msg::Driver(DriverEvent::Finished {
                        generation: a.generation,
                        result: replacement.clone(),
                        labels: Default::default(),
                        locations: Default::default(),
                    }),
                    Instant::now(),
                );
                assert!(a.review.plan.is_none());
            },
            BatchSize::LargeInput,
        )
    });
    // Includes mailbox, worker scheduling, answer application and list/accounting
    // publication after scanning; classification is already available.
    let env = DriverEnv {
        platform: sweep::platform::Platform::Darwin,
        home: "/r".into(),
        getenv: Arc::new(|_| None),
        read_file: Arc::new(|_, _| Ok(sweep::targets::ConfigRead::absent())),
        probe: Arc::new(|_, _, _| None),
        important_capacity: None,
        volume_of: Arc::new(|_| {
            Err(sweep::platform::FsError::os(
                sweep::platform::SysOp::Lstat,
                libc::ENOENT,
            ))
        }),
    };
    let cfg = Config {
        request: ScanRequest {
            scope: Scope::Paths(vec!["/r".into()]),
            exclude: Exclude::default(),
            exclude_raw: vec![],
            cross_devices: false,
            probe: false,
        },
        measure: Measure::Allocated,
        min_size: 0,
        home: "/r".into(),
        age: Default::default(),
        sort: Default::default(),
        theme: sweep::tui::Theme::Mono,
        platform: sweep::platform::Platform::Darwin,
    };
    let mut h = Harness::new(Engine::new(fs, 4), cfg, env, 200, 60);
    assert!(h.settle());
    h.rt.app.data.as_mut().unwrap().analysis = sweep::tui::app::AnalysisState::Ready(Arc::new(
        Analysis::compute(h.app().result().unwrap(), &loc, 1, &never).unwrap(),
    ));
    g.bench_function("open_existing_scan_end_to_end", |b| {
        b.iter_custom(|n| {
            let mut elapsed = Duration::ZERO;
            for _ in 0..n {
                h.rt.app.review = Default::default();
                h.rt.app.view = View::Explorer;
                let start = Instant::now();
                h.key(KeyCode::Char('7'));
                assert!(h.settle());
                elapsed += start.elapsed();
            }
            elapsed
        })
    });
    g.finish();
}
