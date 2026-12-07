//! Scanner throughput without filesystem cost (in-memory provider): measures
//! coordination, channel traffic, tree construction and finalisation.

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use std::path::PathBuf;
use std::sync::Arc;
use sweep::scanner::{CancelToken, Engine, ScanOptions};
use sweep::testkit::MemFs;

/// fanout^depth directories with `files` files each (Go benchmark shape).
fn mem_tree(fanout: usize, depth: usize, files: usize) -> (MemFs, u64) {
    fn rec(m: &MemFs, dir: &str, d: usize, fanout: usize, files: usize, n: &mut u64) {
        m.mkdir_all(dir);
        for f in 0..files {
            m.file(&format!("{dir}/f{f}"), 1000, 4096);
            *n += 1;
        }
        if d > 0 {
            for i in 0..fanout {
                *n += 1;
                rec(m, &format!("{dir}/d{i}"), d - 1, fanout, files, n);
            }
        }
    }
    let m = MemFs::new();
    let mut n = 1;
    rec(&m, "/r", depth, fanout, files, &mut n);
    (m, n)
}

fn engine(c: &mut Criterion) {
    let (fs, entries) = mem_tree(6, 4, 8);
    let fs = Arc::new(fs);
    let mut g = c.benchmark_group("engine");
    g.throughput(Throughput::Elements(entries));
    for w in [1usize, 4, 16] {
        let engine = Engine::new(fs.clone(), w);
        let opts = ScanOptions::new(vec![PathBuf::from("/r")]);
        g.bench_with_input(BenchmarkId::new("workers", w), &w, |b, _| {
            b.iter(|| engine.scan(&opts, &CancelToken::new(), None).unwrap())
        });
    }
    g.finish();

    let (fs, _) = mem_tree(5, 4, 6);
    let engine = Engine::new(Arc::new(fs), 8);
    let mut g = c.benchmark_group("overlapping_roots");
    for (name, roots) in [
        ("single", vec!["/r"]),
        (
            "nested",
            vec!["/r", "/r/d0", "/r/d0/d1", "/r/d1/d2/d3", "/r"],
        ),
    ] {
        let opts = ScanOptions::new(roots.into_iter().map(PathBuf::from).collect());
        g.bench_function(name, |b| {
            b.iter(|| engine.scan(&opts, &CancelToken::new(), None).unwrap())
        });
    }
    g.finish();
}

criterion_group!(benches, engine);
criterion_main!(benches);
