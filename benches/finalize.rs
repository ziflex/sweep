//! Cost of the single-threaded finalisation (aggregation and identity-based
//! unique attribution) and of building and serialising the report.

use criterion::{BatchSize, Criterion, Throughput, criterion_group, criterion_main};
use std::path::PathBuf;
use std::time::SystemTime;
use sweep::platform::{Kind, Meta};
use sweep::report::{self, Meta as ReportMeta, Options, TextOptions};
use sweep::storage::{ChildSpec, RootRecord, RootStatus, ScanBuilder, ScanInfo, State};

const FANOUT: usize = 8;
const DEPTH: usize = 4;
const FILES: usize = 10;

fn build() -> (ScanBuilder, sweep::storage::NodeId, u64) {
    build_with(false)
}

/// `mounts`: every 64th directory below the top level is a mount point of
/// another device (a `--cross-devices` scan), so finalisation also builds
/// the filesystem-boundary summary.
fn build_with(mounts: bool) -> (ScanBuilder, sweep::storage::NodeId, u64) {
    let mut b = ScanBuilder::new();
    let dir = Meta {
        kind: Kind::Dir,
        dev: 1,
        ino: 1,
        ..Meta::default()
    };
    let root = b.add_tree(b"/r", &dir, State::Scanned).unwrap();
    let mut ino = 2u64;
    let mut n = 1u64;
    let mut level = vec![root];
    for d in 0..=DEPTH {
        let mut next = Vec::new();
        for &parent in &level {
            let mut metas = Vec::new();
            let subdirs = if d < DEPTH { FANOUT } else { 0 };
            let mut names: Vec<Vec<u8>> =
                (0..subdirs).map(|i| format!("d{i}").into_bytes()).collect();
            names.extend((0..FILES).map(|f| format!("f{f}").into_bytes()));
            for i in 0..names.len() {
                let kind = if i < subdirs { Kind::Dir } else { Kind::File };
                // Every 50th file shares an identity with the previous one
                // (a hard link), exercising unique attribution.
                let id = if kind == Kind::File && ino.is_multiple_of(50) {
                    ino - 1
                } else {
                    ino
                };
                let mount = mounts && d > 0 && kind == Kind::Dir && ino.is_multiple_of(64);
                metas.push(Meta {
                    kind,
                    dev: if mount { 2 } else { 1 },
                    mount_point: mount,
                    ino: id,
                    nlink: 1,
                    size: 1000,
                    allocated: 4096,
                    ..Meta::default()
                });
                ino += 1;
            }
            let specs = names.iter().zip(&metas).map(|(name, m)| ChildSpec {
                name,
                meta: Some(m),
                kind: m.kind,
                state: State::Scanned,
            });
            let first = b.add_children(parent, specs).unwrap();
            n += names.len() as u64;
            next.extend(
                (0..subdirs).map(|i| sweep::storage::NodeId::from_index(first.index() + i)),
            );
        }
        level = next;
    }
    (b, root, n)
}

fn finalize(c: &mut Criterion) {
    let (_, _, n) = build();
    let mut g = c.benchmark_group("finalize");
    g.throughput(Throughput::Elements(n));
    g.bench_function("finish", |bch| {
        bch.iter_batched(
            build,
            |(b, root, _)| {
                let roots = vec![RootRecord {
                    requested: PathBuf::from("/r"),
                    path: Some(PathBuf::from("/r")),
                    status: RootStatus::Scanned,
                    node: Some(root),
                    issue: None,
                }];
                b.finish(roots, ScanInfo::default())
            },
            BatchSize::LargeInput,
        )
    });
    g.bench_function("finish_with_mounts", |bch| {
        bch.iter_batched(
            || build_with(true),
            |(b, root, _)| {
                let roots = vec![RootRecord {
                    requested: PathBuf::from("/r"),
                    path: Some(PathBuf::from("/r")),
                    status: RootStatus::Scanned,
                    node: Some(root),
                    issue: None,
                }];
                b.finish(roots, ScanInfo::default())
            },
            BatchSize::LargeInput,
        )
    });
    let (b, root, _) = build();
    let res = b.finish(
        vec![RootRecord {
            requested: PathBuf::from("/r"),
            path: Some(PathBuf::from("/r")),
            status: RootStatus::Scanned,
            node: Some(root),
            issue: None,
        }],
        ScanInfo::default(),
    );
    let meta = ReportMeta::new("bench", SystemTime::UNIX_EPOCH);
    let options = Options {
        depth: 2,
        top: 20,
        ..Options::default()
    };
    g.bench_function("report_depth2_json", |bch| {
        bch.iter(|| {
            let r = report::build_scan(&res, options, &meta);
            let mut out = Vec::with_capacity(64 << 10);
            report::write_json(&mut out, &r).unwrap();
            out
        })
    });
    g.bench_function("files_top50", |bch| {
        bch.iter(|| {
            report::build_files(
                &res,
                Options {
                    top: 50,
                    min_size: 1,
                    ..Options::default()
                },
                &meta,
            )
        })
    });
    g.finish();

    // Reuse the report to measure the work each renderer repeats below the root.
    let report = report::build_scan(&res, options, &meta);
    repeated_render(c, &report);
}

fn repeated_render(c: &mut Criterion, report: &report::ScanReport<'_>) {
    let mut group = c.benchmark_group("render_depth2");
    group.bench_function("json", |b| {
        b.iter(|| {
            let mut out = Vec::with_capacity(64 << 10);
            report::write_json(&mut out, report).unwrap();
            out
        })
    });
    group.bench_function("text", |b| {
        b.iter(|| {
            let mut out = Vec::with_capacity(64 << 10);
            report::write_scan_text(report, &mut out, &TextOptions::default()).unwrap();
            out
        })
    });
    group.finish();
}

criterion_group!(benches, finalize);
criterion_main!(benches);
