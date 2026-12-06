# Performance baseline

Measured on an Apple M2 Max (12 cores), macOS 26, APFS, Go 1.27.4, **warm
filesystem cache** (purging the cache needs root; not done). Wall time and peak
RSS are the best of three runs from `scripts/bench.sh` (`/usr/bin/time -l`).
Only aggregate numbers are recorded; the "representative" directories are
anonymised local directories of the developer who ran the script.

The "bash+du" row is `scripts/baseline.sh`, a **reconstruction** of the original
Bash approach (serial `du -sk` per location): the original script is not in this
repository.

## Scan duration and memory

| Tree | Entries | bash+du | sweep, 1 worker | sweep, 4 workers | sweep, default (16) |
|---|---:|---:|---:|---:|---:|
| Synthetic fixture (8⁵ dirs × 5 files) | 224,694 | 1.04 s / 2 MB | 1.30 s / 76 MB | **0.55 s** / 76 MB | 0.82 s / 82 MB |
| Representative: user caches | 521,832 | 12.89 s / 20 MB | 17.40 s / 213 MB | 4.54 s / 204 MB | **3.09 s** / 218 MB |
| Representative: AI-tool state | 75,651 | 0.45 s / 2 MB | 0.53 s / 34 MB | **0.22 s** / 36 MB | 0.28 s / 41 MB |

Findings:

* **Concurrency pays off.** Bounded concurrent traversal is 2.4–4.2× faster than
  `du` on the representative trees. Sequential `sweep` is 1.25–1.35× *slower*
  than `du`: it issues one `lstat` per entry by path, whereas `du` walks with
  `fts` and relative `fstatat`.
* **Throughput:** ≈ 410k entries/s (synthetic, 4 workers) and ≈ 170k entries/s
  (real caches, 16 workers; deeper paths, more I/O).
* **Memory** is the price of "scan once, explore many": ≈ 340–410 B per entry
  (76 MB for 225k, 213 MB for 522k) against `du`'s constant ~2 MB. Ten million
  entries would need roughly 4 GB.
* More workers are not always better on a small, cache-resident tree (4 beat 16
  on the fixture) but help on trees with real latency (16 beat 4 on the caches).
  The default (`min(2×CPUs, 16)`) favours real-world latency; tune with `--workers`.

In-process benchmarks (`go test -bench . ./internal/scanner`, 8⁴ dirs × 10 files,
≈ 52k entries): 250k entries/s with 1 worker, 434k with 2, 576k with 4, 654k with 8,
646k with 16 — the curve flattens at about 8 workers. The in-memory engine
(`BenchmarkEngine`, no syscalls) processes ≈ 4M entries/s with *no* difference
between 1, 4 and 16 workers, so the traversal bookkeeping (queue, publish lock,
sorting) is not the bottleneck; syscalls are.

## Overlapping roots

Scanning the fixture as one root: 0.81 s. Scanning it as four roots (the root, two
nested directories, and a duplicate): 0.80 s, identical totals. Nested roots add
no traversal; unit tests assert the number of directory reads equals the
single-root scan.

## Open file descriptors

`ListDir` opens and closes inside one call, so descriptors are bounded by the
worker count. Sampled with `lsof` every 20 ms: 12 lines with 1 worker, 22 with 8
workers (the 10 extra ≈ 7 more workers plus transient `lstat`-free reads). A
Go test samples `/dev/fd` during a real scan and asserts at most `workers + 4`
extra descriptors; another asserts at most `workers` concurrent `ListDir` calls.

## Cancellation

SIGINT to exit while scanning the 520k-entry caches: **46 ms** (38 ms in the first
run). When a read blocks inside the kernel (a macOS permission prompt on
`~/Library/Containers`), cancellation completes after the 2 s abandon grace period
with a consistent partial result (observed: exit 130 after 12 s for a 10 s scan
plus 2 s grace).

## Accounting agreement

On the fixture, `du -sk` reports 748,980 KiB and sweep's `unique_bytes` is 748,980
KiB (exact). A Go test repeats the comparison on a fixture with hard links,
symlinks, Unicode names and an empty directory.

## Bottlenecks and follow-ups

1. **Per-entry `lstat`.** Use `getattrlistbulk(2)` behind `Provider.ListDir` (the
   interface already returns metadata with entries) to fetch a directory's
   attributes in one call; expected to remove most of the sequential gap to `du`.
2. **Memory per node** (~340–410 B). Intern timestamps/modes, store names in a
   per-directory arena, or drop `Parent` pointers in favour of indices.
3. **Streaming aggregation** for very large volumes (spill or summarise
   below a depth) if the in-memory tree becomes limiting.
4. **Slow directories.** Directories on File Provider / network mounts and
   privacy-gated locations dominate wall time; they could be scheduled last or
   given a per-directory deadline.
5. **Default worker count** should be revisited once bulk attribute reads land
   (the optimum moves when syscalls get cheaper).
6. Cold-cache numbers are not measured.

Reproduce: `scripts/bench.sh [extra-dir ...]` and `make bench`.
