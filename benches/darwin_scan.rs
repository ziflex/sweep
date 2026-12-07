//! Real-filesystem scan of a temporary fixture (8^3 directories × 5 files),
//! comparing the two metadata backends. macOS only.
#![allow(clippy::disallowed_methods)] // creates its own fixture

#[cfg(target_os = "macos")]
mod imp {
    use criterion::{BenchmarkId, Criterion, Throughput};
    use std::path::{Path, PathBuf};
    use sweep::platform::darwin::{Backend, Darwin};
    use sweep::scanner::{CancelToken, Engine, ScanOptions};

    fn tree(p: &Path, depth: usize, n: &mut u64) {
        std::fs::create_dir_all(p).unwrap();
        *n += 1;
        for f in 0..5 {
            std::fs::write(p.join(format!("f{f}")), b"sweep").unwrap();
            *n += 1;
        }
        if depth > 0 {
            for i in 0..8 {
                tree(&p.join(format!("d{i}")), depth - 1, n);
            }
        }
    }

    pub fn bench(c: &mut Criterion) {
        let dir = tempfile::tempdir().unwrap();
        let root: PathBuf = std::fs::canonicalize(dir.path()).unwrap().join("t");
        let mut n = 0;
        tree(&root, 3, &mut n);
        let mut g = c.benchmark_group("darwin_scan");
        g.throughput(Throughput::Elements(n));
        g.sample_size(20);
        for backend in [Backend::Fstatat, Backend::Bulk] {
            for w in [1usize, 8] {
                let engine = Engine::new(Darwin::new(backend), w);
                let opts = ScanOptions::new(vec![root.clone()]);
                g.bench_with_input(BenchmarkId::new(format!("{backend:?}"), w), &w, |b, _| {
                    b.iter(|| engine.scan(&opts, &CancelToken::new(), None).unwrap())
                });
            }
        }
        g.finish();
    }
}

#[cfg(target_os = "macos")]
criterion::criterion_group!(benches, imp::bench);
#[cfg(target_os = "macos")]
criterion::criterion_main!(benches);

#[cfg(not(target_os = "macos"))]
fn main() {}
