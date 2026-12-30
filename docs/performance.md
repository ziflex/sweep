# Performance

See [Miri qualification](miri.md) and its [CI.1 measurements](research/ci1-miri.md)
for interpreter costs and runner time. The benchmarks below measure the product.

## Regression monitor

The [Performance workflow](../.github/workflows/performance.yml) measures
Criterion time per operation. It runs independently of the CI smoke tests
and the [Sweep and gdu comparison](#sweep-and-gdu).

| Trigger | Measurement | Reference |
|---|---|---|
| Non-draft PR to main touching source, benchmarks, build inputs or the monitor | 15 cases on Linux x86-64 | PR base built and measured on the same runner before the proposed merge |
| Nightly at 06:43 UTC | Full suite on Linux x86-64 and macOS arm64, including native Darwin scans on macOS | Median of up to five recent matching main runs |
| Actions → Performance → Run workflow | Full suite on the selected branch | Same main history as nightly |

Open the job summary for per-case times, changes and possible slowdowns.
The first run establishes a baseline. Later reports show prior medians in
chronological order. A separate job appends completed main
observations to `Linux.jsonl` and `macOS.jsonl` on the `benchmark-history`
branch and updates `Linux.md` and `macOS.md` there. Only scheduled runs and
manual runs on main can write. The repository must allow the job's
`GITHUB_TOKEN` to create and update that branch. Each raw artifact keeps
the inventory, Cargo log and Criterion samples for 14 days. A missing
measurement, invalid estimate or failed command fails that platform.
A completed platform can still publish if the other fails or never gets
a runner. If neither completes, the recording job fails and leaves the
branch unchanged.

Compare only the same OS and runner image family, architecture, CPU model
and count, Rust compiler, measurement settings and benchmark source file.
Each report lists the reference commits. Changing a benchmark file starts
fresh history for that target. Update the [monitor](../scripts/bench_monitor.py)
target list, group mapping and PR selection when changing coverage. Bump
`method` when changing measurement semantics outside those files.

A warning requires a median at least **15% slower**, an increase greater
than three median absolute deviations of the reference medians, and a
lower 95% confidence bound above the median reference upper bound. With
one reference the deviation is zero. Treat a warning as a reason to rerun
and inspect the change. Shared machines vary, and these checks can miss
small, gradual regressions. Timing alone never fails the job.

For a local comparison, run the first command in the base checkout and
the second in the candidate checkout, using fresh output paths on the
same machine. For a full run, omit `--quick` on both sides.

```sh
results=$(mktemp -d)
python3 -B scripts/bench_monitor.py --quick --out "$results/base"
python3 -B scripts/bench_monitor.py --quick --out "$results/current" --base "$results/base/observation.json"
```

The monitor requests 250 ms warm-up, 1 s measurement, 10 samples and
10,000 resamples per case. Criterion may extend measurements and individual
groups can override the sample count. On an M2 Max at `a9299ed`, the
optimized build took 58 s. With binaries built, the 175 macOS cases took
about 4 min 21 s and each 15-case pass took about 29 s including discovery.
These are local estimates. A PR job also builds both revisions.

## Setup

Use `cargo test --locked --benches` for smoke coverage and `cargo bench`
for measurements. The [Go and du comparison](../scripts/bench.sh) below
uses the two macOS metadata backends. The opt-in [gdu comparison](#sweep-and-gdu)
runs on macOS and Linux.

| | |
|---|---|
| Hardware | Apple M2 Max (8 performance + 4 efficiency cores), 96 GB, internal SSD |
| OS / filesystem | macOS 26.7.3 (25G342), APFS |
| Rust | rustc 1.100.1, release profile (`lto = "thin"`, `codegen-units = 1`) |
| Go reference | ziflex/sweep#1 at `2d31372`, built with Go 1.27.4 (`go build -trimpath`) |
| Baseline | `scripts/baseline.sh`: serial `du -sk` per location (the prototype's reconstruction of the original Bash approach) |

Method (`scripts/bench.sh -n 5`): one warm-up run, then **5 runs** of each
case. `scripts/runone.py` measures wall time (monotonic clock), user+system CPU
and peak RSS of the child with `wait4(2)`, and aborts the benchmark if a command
fails. `scripts/stats.py` reports the median, min–max and coefficient of
variation (CV). All runs use a **warm filesystem cache**: purging it needs root,
which was not used, so cold-cache numbers are not measured. Every scan uses
`--depth 0 --no-progress --json`, so output cost is included but small.

Fixtures come from `examples/mkfixture.rs` (deterministic; created in a scratch
directory): **tree** — 8⁵ directories × 5 files, 224,694 entries, the shape of
the prototype's fixture; **deep** — a 400-level chain; **wide** — 200,000 files
in one directory; **hardlink** — 2,000 files × 4 links; **sparse** — 200 × 64 MiB
sparse files. "Real" cases are read-only scans of the developer's
`~/Library/Caches` (495,072 entries, ≈ 101 GB, 14 privacy-protected
directories) and of `~/.claude` + `~/.codex` (76,187 entries). Only aggregate
numbers are recorded.

Unless stated otherwise Rust runs with its defaults (bulk backend, `min(CPUs,
8)` = 8 workers) and Go with its defaults (`min(2×CPUs, 16)` = 16 workers).

## Scan time, CPU and memory (median of 5)

| Case | Implementation | Wall (s) | min–max | CV | CPU (s) | Peak RSS (MB) |
|---|---|---:|---:|---:|---:|---:|
| tree (224,694) | du baseline | 1.221 | 1.214–1.234 | 1% | 1.22 | 1.9 |
| | Go | 0.890 | 0.874–0.905 | 1% | 9.69 | 81.5 |
| | Rust fstatat | 0.591 | 0.585–0.603 | 1% | 4.68 | 36.6 |
| | **Rust bulk (default)** | **0.514** | 0.509–0.518 | 1% | 4.07 | 37.4 |
| wide (200,001) | du baseline | 0.518 | 0.516–0.530 | 1% | 0.52 | 62.9 |
| | Go | 0.542 | 0.541–0.544 | 0% | 0.59 | 101.1 |
| | Rust fstatat | 0.448 | 0.447–0.450 | 0% | 0.45 | 55.1 |
| | **Rust bulk** | **0.285** | 0.284–0.286 | 0% | 0.28 | 55.1 |
| deep (801) | du / Go / Rust fstatat / Rust bulk | 0.033 / 0.037 / 0.035 / 0.034 | | ≤ 3% | | 1.9 / 10.9 / 7.4 / 7.5 |
| hardlink (8,004) | du / Go / Rust fstatat / Rust bulk | 0.020 / 0.019 / 0.014 / **0.008** | | ≤ 9% | | 2.1 / 12.7 / 9.1 / 9.5 |
| sparse (201) | du / Go / Rust fstatat / Rust bulk | 0.006 / 0.005 / 0.005 / 0.005 | | ≤ 6% | | 1.9 / 7.0 / 7.1 / 7.1 |
| `~/Library/Caches` (495,072) | du baseline | 11.827 | 11.19–12.75 | 5% | 3.04 | 20.3 |
| | Go | 3.797 | 2.84–4.49 | 16% | 23.10 | 211.9 |
| | Rust fstatat | 3.438 | 2.66–3.70 | 11% | 11.46 | 116.6 |
| | **Rust bulk (default)** | **1.677** | 1.60–1.95 | 7% | 6.83 | 118.6 |
| AI-tool dirs (76,187) | du baseline | 0.527 | 0.47–0.62 | 12% | 0.53 | 1.9 |
| | Go | 0.279 | 0.275–0.281 | 1% | 2.81 | 41.1 |
| | Rust fstatat | 0.216 | 0.215–0.219 | 1% | 1.70 | 19.4 |
| | **Rust bulk** | **0.189** | 0.188–0.255 | 13% | 1.48 | 21.3 |

Findings:

* On the real cache tree the default Rust build is **2.3× faster than the Go
  prototype** (1.68 s vs 3.80 s; ≈ 295k vs 130k entries/s), **7× faster than
  du**, uses **3.4× less CPU** and **44% less memory**. On the synthetic tree:
  1.7× faster than Go, 2.4× faster than du, 54% less memory.
* `getattrlistbulk` is the main gain on real trees (2.0× over the `fstatat`
  backend on the caches, 1.6× on the 200k-file directory). The rest comes from
  descriptor-relative metadata reads and the better default worker count.
* Small trees are dominated by process start-up (≈ 5 ms); all implementations
  are equal there.
* Variability is highest on the real caches (CV 7–16%) because of other
  activity on the machine; the ranking is the same in every run (Rust bulk's
  slowest run, 1.95 s, beats Go's fastest, 2.84 s).

## Memory per entry

For peak RSS, retained heap and repeated interactive rescans, see the
[PERF.8 memory study](research/perf8/README.md).

`--timings` (hidden flag) reports the result's heap use. Tree fixture: **106
B/entry** in total — node records 88 B (19.8 MB), names 2 B (0.45 MB,
names are short here), directory statistics 16 B averaged over all entries
(3.6 MB), issues 0. `finalize` takes 9 ms for 224,694 entries.

Peak RSS minus the ≈ 7 MB process baseline (which also includes transient
listing buffers and allocator slack): Rust ≈ 140 B/entry (tree) and ≈ 235
B/entry (caches, longer names); Go ≈ 350 B/entry (tree) and ≈ 435 B/entry
(caches), consistent with the 340–410 B the prototype reported. Ten million
entries would need ≈ 1.4–2.4 GB with Rust.

## Full-tree JSON report

`sweep scan ROOT --json --no-progress --depth 100000 --top 0` on the tree
fixture writes about 176 MB. Before, the whole document and a report entry
for every row were built in memory first. Now entries are built and
serialized as they are written. Medians of 11 runs per binary, alternating,
with stdout discarded (min–max in parentheses). Report time comes from
`--timings` in separate runs.

| Host | Version | Wall (ms) | User + system (ms) | Peak RSS (MiB) | Report (ms) |
|---|---|---:|---:|---:|---:|
| M2 Max, APFS | `cab13b9` | 1,556 (1,191–1,990) | 725 + 4,086 | 659 | 419 (415–464) |
| | streamed | 1,413 (1,278–1,720) | 733 + 3,793 | **38** | 409 (398–452) |
| arm64 Linux VM (4 vCPUs), ext4 | `cab13b9` | 658 (620–728) | 550 + 373 | 669 | 404 (398–433) |
| | streamed | 597 (561–672) | 494 + 377 | **42** | 381 (352–427) |

* The document is byte-identical apart from its times.
* Peak RSS now matches a `--depth 0` scan of the same tree (37 and 43 MiB).
  Streaming the text alone left 152 MiB on macOS. The prebuilt entries were
  most of the rest.
* This saves memory, not much time. The macOS wall times overlap and include
  other work on the machine. In a profile of the report phase about 40% of
  the samples were in timestamp formatting (`rfc3339_utc`).

Line breaks and indentation make up 54% of the tree report and 32% of the wide
one. `serde_json`'s `PrettyFormatter` writes an indent one level at a time.
Sweep now writes each line break together with its indent (`GoFormatter` in
`src/report/json.rs`). Same command with `--timings` in every run, warm cache,
15 rounds with both builds in random order. Times are medians (min–max). Ratios
are medians of the per-round ratios with a bootstrap 95% interval.

| Host | Fixture | Report, `442d473` (ms) | Report, one piece (ms) | Report ratio | Wall ratio |
|---|---|---:|---:|---:|---:|
| M2 Max, APFS | tree | 282 (278–287) | 196 (192–203) | 0.69 (0.69–0.70) | 0.90 (0.88–0.93) |
| | wide | 176 (174–178) | 156 (154–161) | 0.89 (0.88–0.91) | 0.97 (0.97–0.98) |
| arm64 Linux VM (4 vCPUs), ext4 | tree | 251 (242–294) | 140 (136–147) | 0.56 (0.49–0.56) | 0.70 (0.66–0.74) |
| | wide | 138 (136–165) | 111 (106–121) | 0.79 (0.73–0.80) | 0.92 (0.91–0.92) |

* Both builds write the same document. Only `generated_at`, `started_at` and
  `duration_ms` differ.
* The gain grows with nesting, because deeper lines have longer indents. The
  wide fixture has one level of files.
* x86-64 and bare-metal Linux were not measured.

## Worker scaling (tree fixture, wall s, median of 5)

| Workers | Rust bulk | Rust fstatat | Go |
|---:|---:|---:|---:|
| 1 | 1.360 | 1.412 | 1.331 |
| 2 | 0.703 | 0.765 | 0.752 |
| 4 | 0.663 | 0.653 | **0.537** |
| 8 | **0.516** | 0.592 | 0.590 |
| 12 | 0.869 | 0.882 | 0.806 |
| 16 | 0.796 | 0.892 | 0.993 |
| 32 | 0.950 | 1.320 | 1.134 |

On `~/Library/Caches` (Rust, median of 5; one outlier series discarded and
repeated): bulk 2.12 s (4 workers), 1.72 s (6), **1.60–1.69 s (8)**, 1.77 s (12),
2.43 s (16); fstatat 3.41 s (8) to 3.82 s (16). Go: 4.05 s (4), 3.47 s (8).

All three implementations are fastest at about 8 workers on this 8-performance-core
machine and slower beyond it (CPU time doubles for the same work, mostly in
the kernel). The
Go prototype's default of 16 is past the optimum; the Rust default is
`min(CPUs, 8)`. With one worker Rust is on par with Go; at 4 workers Go is
faster on this fixture (0.537 vs 0.663 s: its workers push children directly
to a shared queue, while Rust routes every listing through the coordinator);
the 8-worker default does not hit this. Trees with high per-directory latency
(network or cloud mounts, privacy prompts) may benefit from `--workers 16+`.

Before the measurement-driven change to the coordinator (one queued job per
worker in addition to the running one), a single worker waited for the
coordinator after every directory: 1.76 s at 1 worker (25% slower than Go) and
0.93 s at the old default of 16.

## Listing hand-over

Each directory listing passes from a worker to the coordinator. On Linux the
coordinator used to block for nearly every one. It now polls for at most
50 µs first, and failed polls back off (`ListingPoll` in
`src/scanner/coordinator.rs`).

Measured on an ext4 disk in an arm64 Lima VM (4 vCPUs, kernel 7.0, Apple M2
Max host in normal desktop use), warm cache, `--depth 0 --no-progress --json`.
Both builds ran in random order in every round. The ratio is the median of the
per-round wall ratios with a bootstrap 95% interval. Switches are voluntary
context switches (`ru_nvcsw`).

| Fixture | Workers | Rounds | Before (ms) | After (ms) | Ratio | Switches |
|---|---:|---:|---:|---:|---:|---:|
| tree | 4 (default) | 21 | 224.5 | 156.7 | 0.67 (0.63–0.70) | 19,470 → 1,409 |
| tree | 2 | 11 | 671.1 | 211.0 | 0.31 (0.30–0.33) | 41,917 → 451 |
| tree | 1 | 11 | 1,715.8 | 355.2 | 0.21 (0.20–0.24) | 73,987 → 175 |
| deep | 4 (default) | 21 | 24.0 | 11.2 | 0.46 (0.44–0.50) | 822 → 439 |
| deep | 1 | 21 | 23.1 | 5.4 | 0.24 (0.22–0.26) | 807 → 71 |
| wide | 4 (default) | 21 | 250.1 | 254.8 | 1.01 (0.99–1.03) | 17 → 18 |
| tree, pinned to 1 CPU | 1 | 11 | 524.7 | 513.7 | 0.99 (0.98–1.03) | 74,880 → 74,857 |

* **The hand-over was the cost, not the safety checks.** In an experiment
  that read directories on the coordinator thread, tree took 326 ms instead of
  1,838 ms at one worker: about 40 µs per directory. Leaving out the second
  `openat2`, its `close` and `fstatfs` saved another 23 ms, 0.6 µs per
  directory. The checks stay.
* **Rejected: draining every waiting listing per wake-up** changed nothing.
  The coordinator was asleep between listings, not behind on them.
* **Rejected: more queued jobs per worker** helped at one worker (0.2–0.5)
  and barely at the default (0.91–0.98).
* **Rejected: a poll without backoff.** Spinning was 4.6 times slower on one
  CPU. Yielding instead was faster there, but with every CPU busy it took a
  deep chain from 26 ms to 1,027 ms, because each yield gives up a time slice.
  With backoff and four busy loops on the four CPUs, tree took 1.00
  (0.99–1.01) at one worker and 0.78 (0.69–0.87) at the default, and deep
  1.06 (0.96–1.12) at the default.
* **macOS does not poll.** Over 80 rounds of tree at the default of 8 workers
  polling was 3% slower (1.030, 1.014–1.039) and used about 9% more CPU,
  although it was 17% faster at 1 and 4 workers. Without it the same
  comparison gives 1.00 (0.97–1.02).

The wake-up cost depends on the host. A virtual CPU that went idle is
expensive to wake, so expect a smaller gain on bare metal, which was not
measured. Neither was x86-64.

## Overlapping roots

Tree fixture as four roots (the root, two nested directories, and a duplicate):
Rust **0.648 s** vs 0.514 s for the single root, with identical totals; Go
1.036 s. Nested roots add no traversal: they are bound to the covering tree by
identity (`overlapping_roots_traversed_once` asserts the number of directory
reads equals the single-root scan). The ≈ 0.13 s difference (within the run
spread of 0.56–0.70 s) was not investigated further.

## Open file descriptors

Peak `DIR` descriptors (`lsof` every 10 ms, tree fixture): Rust **2 / 4 / 5**
with 1 / 8 / 16 workers; Go 3 / 6 / 15. A directory descriptor is opened and
closed inside one job, so they are bounded by `workers`; queued jobs hold
paths only. `descriptors_bounded_by_workers` (tests/darwin.rs) asserts the bound
on a real scan.

## Cancellation

SIGINT 300 ms into a scan of `~/Library/Caches` (2 workers) until process exit,
5 runs: Rust **1.6, 2.6, 2.2, 4.2, 3.7 ms**; Go 15.0, 15.2, 17.0, 12.8, 7.8 ms.
Every run exited 130 with a valid partial JSON report.

When a read is blocked inside the kernel (privacy prompt, hung mount), Rust
still returns at once: the coordinator stops, marks outstanding directories
`not_scanned` and finishes; the blocked thread finishes later and its result is
dropped. The prototype waited a fixed 2 s grace period in that case.
`cancellation_is_prompt` (tests/darwin.rs), `stalled_reads_are_reported`,
`repeated_cancelled_scans_stay_bounded` and
`cancellation_at_every_directory_is_coherent` (gated MemFs reads in
tests/scanner.rs) cover this deterministically; `binary_sigint_returns_partial_report`
covers the real binary. The second Ctrl+C exits immediately.

## Accounting agreement

`unique_bytes` equals `du -sk` exactly on every fixture (KiB): tree 748,980;
deep 1,600; wide 800,000; hardlink 24,000; sparse 800 — and Go agrees on all of
them. On `~/Library/Caches`, Rust and Go report the same entry count (495,072)
and the same `unique_bytes` (100,951,764,992).

## Native API qualification

| API | Use | Result |
|---|---|---|
| `open(O_DIRECTORY \| O_NOFOLLOW_ANY)` + `fstat` | open a directory and verify its identity | rejects a symbolic link in *any* path component (`ELOOP`), and a replaced directory by `(dev, ino)`; regression tests swap real directories on APFS |
| `fstatat(AT_SYMLINK_NOFOLLOW)` | per-entry metadata (fstatat backend) and directory entries (bulk backend) | identical to `lstat`; descriptor-relative, no path re-resolution |
| `getattrlistbulk(2)` | names + attributes of many entries per call (default backend) | identical metadata to `fstatat` on fixtures (sparse, `ditto --hfsCompression`, hard links, symlinks, FIFO, NFD names, more entries than one buffer) and on `/usr` (165k entries) and `/Library/Apple`, except two documented cases handled by re-stat of directory entries: mount points (the kernel reports the covered directory) and firmlinks such as `/usr/local` (the firmlink object, not its target). Directory link counts differ by definition and are not used. `/usr`: 0.18 s wall / 0.57 s system vs 0.26 s / 0.85 s with fstatat |
| `getfsstat(2)` | mount table (boundaries; `sweep disk`) | needed because `/System/Volumes/Data` has the same `st_dev` as `/` (APFS volume group) |
| `statfs` | `sweep disk`, volume of a path | |
| `localtime_r` | local dates in `sweep files` text | |
| `ATTR_CMNEXT_CLONEID` / `PRIVATESIZE` / `EXT_FLAGS` | clone awareness | declared in the SDK; **not evaluated** (follow-up) |

The buffer parser (`platform::attrbuf`) is safe Rust over a byte slice with
bounds checks on every field and `attrreference_t`; it is unit-tested with
synthetic and truncated buffers on every platform and runs under Miri in CI.

## In-process benchmarks (criterion, `cargo bench`)

| Benchmark | Time | Throughput |
|---|---:|---:|
| `darwin_scan` fstatat, 1 / 8 workers (3.5k-entry APFS fixture) | 17.8 / 6.93 ms | 197k / 507k entries/s |
| `darwin_scan` bulk, 1 / 8 workers | 15.3 / 6.23 ms | 230k / 563k entries/s |
| `engine` (MemFs, no syscalls), 1 / 4 / 16 workers | 13.6 / 7.97 / 8.05 ms | 1.03M / 1.75M / 1.74M entries/s |
| `overlapping_roots` single / nested | 3.76 / 3.76 ms | |
| `finalize/finish` (51k entries) | 1.51 ms | 34M entries/s |
| `finalize/report_depth2_json` | 93 µs | |
| `finalize/files_top50` | 4.13 ms | 12.5M entries/s |

The in-memory engine processes 1–1.75M entries/s and finalization 34M
entries/s, far above the 0.3–0.56M entries/s the kernel delivers: on a warm
cache, syscalls remain the bottleneck.

## Artifact classification (task 3)

`benches/classify.rs` builds developer-machine shaped results straight from
`ScanBuilder` (no filesystem): a Node/Rust monorepo with `node_modules` and
`target`, an AI tool home, a flat monorepo with a marker in every directory,
and plain data the project walk must look through. Linux x86-64 container,
release build, criterion (`--warm-up-time 1 --measurement-time 2`), **not**
the Apple M2 Max of the tables above: absolute numbers on Apple silicon will
differ, the shape of the results should not.

| Entries | Result memory | Classify | Group summary | Whole analysis¹ | Index | Peak RSS² |
|---:|---:|---:|---:|---:|---:|---:|
| 95k (12.7k dirs examined) | 9 MiB | 2.2 ms | 2.8 ms | 8.3 ms | 15 KiB | 16 MiB |
| 380k (44k dirs) | 40 MiB | 7.7 ms | 13.3 ms | 34.7 ms | 47 KiB | 56 MiB |
| 779k (94k dirs) | 82 MiB | 17.1 ms | 29.0 ms | 78.1 ms | 156 KiB | 106 MiB |

¹ classification + grouped accounting + the explorer's artifact and
unclassified lists. ² Whole process, including the synthetic result.

* **Index size** is the sparse list of direct labels (16 B each, ~10k labels
  at 779k entries): it is a rounding error next to the result (0.2%).
* **Lookups**: the label of 1 000 spread nodes costs 80–140 µs (≈ 0.1 µs per
  node, walking to the nearest labelled ancestors); the grouped report folds
  in 2–32 µs; the label column of a 100 000-child directory takes 39 µs
  (`child_tags` resolves inherited labels once).
* **Cancellation**: from raising the flag to `classify` returning, 64–583 µs
  (checked every 4096 units of work); an already cancelled call returns in
  15 µs and never yields a partial index.
* **Explorer** (200×60, 10k-package directory): a frame of the artifacts view
  0.16 ms, the explorer with the label column 0.2 ms, regrouping 16 µs,
  toggling the unclassified list 8 µs; rebuilding a listing with the ecosystem
  or *unclassified* filter 1.0 / 0.7 ms (0.1 ms without) — all far below the
  16 ms frame budget, and all on precomputed data.
* **A finding the first run exposed**: listing a row for every unclassified
  file made the analysis 4.2 s at 2.4M entries (sorting rows by path).
  `unclassified_locations` now never lists rows below 1/4096 of the
  unclassified storage and builds each path once; the same shape is 8–78 ms.
* Determinism and worker-count independence are tests, not measurements
  (`classify::tests`, `tests/cli.rs`).

Reproduce: `cargo bench --bench classify` (`cargo test --benches` runs each
case once on the smallest input).

## Classification hardening (task 3a)

Same benches, before (PR head `d63d0e0`) and after typed evidence,
entry-point location resolution, narrow-scan context, selector-aware
inclusive figures and confidence contributions. **Apple M2 Max, macOS 26.7
arm64**, release build, criterion medians (`--warm-up-time 1
--measurement-time 2`, 10 samples); both builds measured on the same machine
in the same session.

| Case | Before | After | Change |
|---|---:|---:|---:|
| classify, 95k entries | 2.65 ms | 2.96 ms | +11% |
| classify, 380k | 9.10 ms | 10.18 ms | +11% |
| classify, 779k | 19.9 ms | 21.8 ms | +10% |
| group summary, 95k / 380k / 779k | 2.89 / 13.5 / 30.6 ms | 2.88 / 13.8 / 30.9 ms | ±2% |
| whole analysis, 95k / 380k / 779k | 8.8 / 36.3 / 79.1 ms | 9.0 / 35.4 / 80.6 ms | ±2% |
| grouped report (unfiltered), 95k / 380k / 779k | 2.97 / 7.18 / 20.3 µs | 2.16 / 5.77 / 18.3 µs | −10–27% |
| grouped report, `--kind build,cache,session`, 95k / 380k / 779k | — | 2.83 / 7.95 / 25.9 µs | new |
| confidence drill-down (`contributors`, inferred), 95k / 380k / 779k | — | 8.5 / 20.2 / 64.8 µs | new |
| label column, 100 000-child directory | 40.5 µs | 40.0 µs | ±1% |
| wide directory classify | 86.7 µs | 87.6 µs | +1% |
| explorer: artifacts frame 200×60 | 162 µs | 155 µs | −4% |
| explorer: regroup / unclassified toggle | 22.8 / 11.1 µs | 19.8 / 9.9 µs | −11–13% |
| explorer: listing with ecosystem / unclassified filter | 687 / 722 µs | 671 / 661 µs | −2–8% |
| index size, 95k / 380k / 779k | 15 / 47 / 156 KiB | 15 / 47 / 156 KiB | unchanged (16-byte direct labels, provenance in the padding byte) |

New shape, **nested roots** (`classify/nested`): a Rust crate with agent
worktrees four wide and six deep, 188k entries and 19 113 artifact roots,
most of them nested in a root of the same group:

| Case | After |
|---|---:|
| classify | 5.5 ms |
| group summary | 18.6 ms |
| whole analysis | 38.5 ms |
| grouped report with a selector, by ecosystem / kind / location / confidence | 204 / 198 / 205 / 191 µs |
| confidence drill-down (`contributors`) | 134 µs |

* **Investigated: the grouped report.** The first implementation of
  selector-aware inclusive figures was 8–12× slower than before (24 µs at
  95k, 243 µs at 779k): it hashed every artifact root twice and read full
  rows (10× larger than what grouping needs). Grouping now uses dense slots
  per dimension, a compact per-root table (inclusive bytes, enclosing root,
  rule, confidence, primary) and contributor counts folded once per scan;
  it is faster than before although it now recomputes inclusive totals per
  selector.
* **Investigated: classify +10–11%.** Phase timing: location resolution over
  entry points takes 20–30 µs, the rest is the project walk. Disabling the
  typed checks in the walk (the per-directory kind check, the per-marker
  kind and state check) for a measurement did not change the time (10.14 /
  10.43 ms against 10.18 ms at 380k), so the predicates are not the cost; the
  walk's logic is otherwise unchanged and the difference is not explained
  further. It is ≈ 0.3 ms per 100k entries and does not show in the whole
  analysis (±2%), which is what a scan waits for.
* **Cancellation** (single-shot, flag raised from another thread): 0.1–0.9 ms
  on both builds; noisy, as the first run already showed. An already
  cancelled call returns in 13 µs (12–13 µs before).
* Peak RSS is not reported on macOS by the bench harness.

Reproduce: `cargo bench --bench classify` on each commit.

## Interactive explorer

`benches/tui.rs` measures the explorer on synthetic results of 100k, 500k and
1M entries and on a directory with 100,000 children. At 1M entries, moving
the cursor and drawing a full 200×60 frame takes 0.54 ms, entering a
directory 2.5 µs and opening the 100k-child directory 2.2 ms. Whole-scan
queries run off the UI thread (global name search 7.7 ms, selection-local
accounting over everything 46 ms). Idle CPU in a pseudoterminal is 0.000 s
over 10 s. Full tables and method: [tui.md](tui.md#performance).

## Re-run after the explorer hardening (task 2a)

Base `aa94ad4` against the hardened head, same machine and session, release
profile, criterion medians (`--warm-up-time 1 --measurement-time 3`); the
`finish` row is two interleaved base/head runs. Trees as in
[tui.md](tui.md#performance) (every 50th file a hard link).

| Benchmark | Base | Head | Change |
|---|---:|---:|---:|
| `finalize/finish` (51k entries; now also builds link groups) | 1.44 ms | 1.48 ms | +2.6% |
| Cursor move + 200×60 frame, 100k / 500k / 1M / wide | 283 / 539 / 542 / 555 µs | 292 / 539 / 539 / 546 µs | +3% / 0 / −1% / −2% |
| Enter + leave a directory, 100k / 1M | 0.50 / 2.47 µs | 0.52 / 2.47 µs | +4% / 0 |
| Select + unselect, 100k / 1M | 276 / 278 ns | 293 / 284 ns | +6% / +2% |
| Wide 100k: open / filter keystroke / listing by type | 2.22 / 4.32 / 5.41 ms | 2.21 / 4.29 / 5.37 ms | ≈ 0 |
| Global search name, 1M | 7.53 ms | 7.65 ms | +1.5% |
| Largest files, 1M | 10.1 ms | 9.84 ms | −3% |
| Selection accounting, whole scan, 100k / 500k / 1M | 8.33 + 0.34 / 44.6 + 1.87 / 93.9 + 3.75 ms (+ hard-link index) | 3.02 / 20.9 / 46.1 ms | −65% / −55% / −51% |
| Result memory, 500k / 1M | 46 / 92 MiB | 47 / 93 MiB | +1% (link groups) |
| Rescan carry, 10k / ~100k selected, 1M result | (path only) 4.92 / 36.8 ms | 4.94 / 38.4 ms | +0.4% / +4% |
| New: details scroll + frame, 1M | | 0.52 ms | |
| Idle, 10 s in a 160×50 pty (release binaries, 2,000 entries) | 0.000 s CPU, 0 bytes | 0.000 s CPU, 0 bytes | |

The 100k-tree UI figures moved by +3–6% on sub-microsecond to 0.3 ms
operations, within run-to-run variation at that scale; the same operations
are unchanged at 500k and 1M. A first head run showed `finish` at +8%: the
identity sort carried the link count in a nested tuple that padded each
element from 24 to 32 bytes; reading it from the node instead brought it to
+2.6%. Selection accounting got faster because only identities with a link
group (2% of the files here) go through the hash map, instead of every
file.

## Re-run after the correctness hardening (task 1R.a)

Base `7c2e006` against the hardened head, same machine and session, warm
cache, release builds, runs **interleaved** base/head (ABAB) to cancel drift;
5 runs per case after one warm-up each (overlap and single tree: 15 runs,
because both binaries show occasional ≈ 0.7 s outliers on this fixture).
`--depth 0 --no-progress --json`, default workers (8).

| Case | Base wall (s) | Head wall (s) | Base CPU (s) | Head CPU (s) | Base RSS (MB) | Head RSS (MB) |
|---|---:|---:|---:|---:|---:|---:|
| tree, bulk | 0.573 | 0.570 | 4.50 | 4.47 | 35.8 | 36.4 |
| tree, fstatat | 0.603 | 0.588 | 4.76 | 4.64 | 36.2 | 36.0 |
| wide (200k files), bulk | 0.634 | 0.639 | 0.63 | 0.64 | 56.2 | 56.3 |
| hardlink (2000 × 4), bulk | 0.012 | 0.012 | 0.025 | 0.025 | 9.7 | 9.8 |
| tree, single root (15 runs) | 0.522 | 0.519 | 4.10 | 4.10 | 36.2 | 36.1 |
| tree as 4 overlapping roots (15 runs) | 0.520 | 0.526 | 4.11 | 4.15 | 36.5 | 36.1 |
| `~/Library/Caches` (≈ 550k entries) | 3.700 | 3.639 | 7.97 | 8.01 | 129.1 | 132.7 |

All differences are within the run-to-run spread (CV 1–9%); no regression
above the 5% investigation threshold remains. (A first 5-run overlap sample
showed head 0.676 s vs base 0.534 s; both binaries were bimodal with the same
0.53/0.72 s modes, and 15 interleaved runs settled at +1%.) Expected cost of
the changes: one bitmask check per bulk entry; nested-root lookups only for
directories that have nested file roots; one extra progress snapshot per scan.

* **Cancellation** (SIGINT 300 ms into `~/Library/Caches`, 2 workers, 8
  interleaved pairs, ms): base 1.9, 1.9, 3.4, 12.4, 7.0, 7.1, 4.5, 6.4
  (median 5.5); head 11.7, 12.3, 4.4, 5.5, 6.1, 2.8, 4.9, 7.1 (median 5.8).
  Every run exited 130 with a valid partial report.
* **Bulk vs fstatat** (head): identical entry counts and totals (logical,
  allocated, unique, files, dirs, symlinks, others, unreadable) on tree,
  wide, hardlink, `/usr` (165,326 entries), `/Library/Apple` and
  `~/Library/Caches`.
* **Finalization** (`cargo bench --bench finalize`, head): `finish` 1.52 ms
  for 51k entries (34M entries/s, unchanged), so the non-interruptible
  `Finalizing` phase costs ≈ 30 ms per million entries.

## Limitations and follow-ups

1. Cold-cache behaviour is not measured (needs root to purge).
2. The default worker count was chosen on one machine; revisit on other Apple
   silicon configurations and on network volumes.
3. At 4 workers the coordinator hop costs ≈ 20% against Go on the synthetic
   tree; batching small directories into one job would likely remove it.
4. Memory: names are stored once per entry but timestamps take 32 B per
   record; interning or dropping unused timestamps would bring records below
   64 B.
5. Clone-aware accounting via `getattrlistbulk` extended attributes.

Reproduce: `scripts/bench.sh [-n RUNS] [-g GO_BINARY] [extra-dir ...]` and
`cargo bench`.

## Registered-location evidence and narrow scans (task 3b)

New bench group `classify/locations` (`benches/classify.rs`, anchors from the
real target registry for `/r/home`): a 30.7k-entry home with Claude, Cargo,
Codex and `Library/Caches` locations; the same scan with 2 402 redundant
covered requested roots; the `/private/var/folders/*/*/C` wildcard location
(12.8k entries); and a narrow directory root and a narrow regular-file root.
Measured on **Linux x86-64, Xeon 2.30 GHz, 4 vCPU (shared VM, so noisy)**,
release build, criterion medians, 10 samples. Before = the reviewed head
`26835ef`'s engine, after = this change, same session, same benches.

| Case | Before | After | Change |
|---|---:|---:|---:|
| broad home, 30.7k entries | 339.8 µs | 360.2 µs | +6.0% (not significant, p = 0.25) |
| 2 402 overlapping requested roots | 1 073 µs | 1 078 µs | +0.4% |
| wildcard `*/*/C` location, 12.8k entries | 1 740 µs | 1 708 µs | −1.8% |
| narrow directory root, 41 entries | 21.8 µs | 23.2 µs | +6.2% (+1.4 µs; p < 0.05 in one of two runs) |
| narrow file root, 1 entry | 22.4 µs | 22.0 µs | −1.8% |

What changed in cost: the per-rule bookkeeping (a spelling → entry map and an
entry → provenance map, both reused and cleared per rule) replaces global
sets keyed by `(rule, path)` and `(rule, node)`, so nothing is retained across
rules. Entry points are still compared once per rule, the same work as before;
there is no extra traversal and no extra path allocation (the spelled paths
`descend_pattern` already produced are moved into the map). The overlapping
case, which is where the old engine did redundant work for every covered root,
is unchanged.

The narrow cases are dominated by the fixed cost of compiling the rule table
(`Compiled::new`, about 20 µs) that every classification pays; the +1.4 µs on
the directory root is the only difference that reproduced in a second run and
is below anything a user can observe. It was investigated rather than
optimized away: an allocation per rule was found and removed; the remainder is
the added map operations, with no cheaper form that keeps identity and
evidence separate. These are not macOS figures; the macOS comparison belongs
to the hosted benchmark job.

Reproduce: `cargo bench --bench classify -- classify/locations`.

## Cleanup policy

`benches/policy.rs` builds developer-machine shaped results straight from
`ScanBuilder`, like the classification bench, extended with an AI tool home
(`~/.claude` with credentials, transcripts, checkpoints and debug logs;
`~/.codex` with credentials, instructions, sessions, the state database,
shell snapshots and agent worktrees) and classifies them with the real
target registry for `/r/home`. Measured on the **Apple M2 Max** (12 cores),
release build, criterion medians, 10 samples; assessment is single-threaded.

| Entries | Labelled | Index | Assessor memory | `Assessor::new` | Assess every artifact root | 1 000 spread point assessments |
|---:|---:|---:|---:|---:|---:|---:|
| 109k | 1 114 | 17 KiB | 58 KiB | 44 µs | 160 µs | 0.55 ms |
| 438k | 3 124 | 48 KiB | 164 KiB | 123 µs | 439 µs | 1.42 ms |
| 844k | 10 144 | 158 KiB | 534 KiB | 449 µs | 1.51 ms | 2.23 ms |

* **Memory is proportional to labelled entries, not to the scan**: about
  53 bytes per labelled entry (nearest labelled ancestor, cover, own
  contribution, descendant fold and the forest adjacency), about 0.6% of the
  synthetic result at 844k entries (around 88 MiB). `size_of::<Assessment>()` is 88 bytes
  plus its two vectors; `Reason` is 12 bytes; the registry's rule map is
  362 bytes; validating the built-in table of 31 policies takes 4.2 µs.
* **Per assessment**: an artifact root costs 0.14–0.15 µs. An unlabelled
  entry walks to its nearest labelled ancestor and checks that ancestor's
  labelled children for ones below it, so its cost grows with the number of
  labelled siblings (2.2 µs per point at 844k, where the top level holds
  10k labelled packages). A planner assesses artifact roots and selected
  entries, not every scanned entry; assessing all 844k entries this way
  would take about 2 s, which is why the assessor answers on demand
  instead of materializing a column.
* **Nested agent worktrees** (worktrees six levels deep inside worktrees,
  513k entries, 1 365 nested worktree and project labels below the top):
  preparation 6.6 ms; the top worktree's assessment is 0.30 µs, because
  its descendants are already folded. The top is `retain`: the nested
  project `.claude` directories (`claude.project-config`) may hold
  uncommitted local settings, and the worktree policy does not cover them.
* **Cancellation** is checked every 4096 labelled entries during
  preparation; there is no other long-running step.
* Determinism and worker-count independence are tests, not measurements
  (`policy::tests::p14_resolution_is_deterministic`, `tests/policy.rs`).

Reproduce: `cargo bench --bench policy` (`cargo test --benches` runs each
case once on the smallest input and prints the same figures).

### Re-run after native-only cleanup, units and cross-tree resolution (task 4a)

Same machine, method and inputs; criterion medians against the saved
Task 4 baseline (`cargo bench --bench policy -- --save-baseline task4` at
`fa7fa4f`, then `-- --baseline task4`). The bench gained four shapes before
any code change, so every row has a before figure: deep nesting (an
artifact 200 levels down), nested roots (64 excluded placeholders plus
independently scanned `~/.claude` and project trees), many labels (25k
crates, 62 500 labelled entries) and interactive browsing (1 000 points,
ten times over one assessor).

| Case | Before (Task 4) | After (Task 4a) | Change |
|---|---:|---:|---:|
| registry validation (32 policies) | 4.18 µs | 4.51 µs | +7% |
| 100k: `Assessor::new` | 44.9 µs | 55.5 µs | +24% |
| 100k: assess every artifact root | 164 µs | 225 µs | +39% |
| 100k: 1 000 spread points | 558 µs | 650 µs | +14% |
| 400k: `Assessor::new` | 126 µs | 149 µs | +16% |
| 400k: assess every artifact root | 448 µs | 595 µs | +32% |
| 400k: 1 000 spread points | 1.42 ms | 1.54 ms | +7% |
| 800k: `Assessor::new` | 441 µs | 506 µs | +13% |
| 800k: assess every artifact root | 1.55 ms | 2.09 ms | +34% |
| 800k: 1 000 spread points | 2.27 ms | 2.43 ms | +5% |
| nested worktrees: `Assessor::new` | 6.98 ms | 12.6 ms | +78% |
| nested worktrees: assess top | 322 ns | 456 ns | +41% |
| deep nesting: `Assessor::new` | 23.7 µs | 24.2 µs | +2% |
| deep nesting: four points | 2.08 µs | 3.96 µs | +91% |
| nested roots: `Assessor::new` | 7.92 µs | 35.4 µs | +357% |
| nested roots: four points | 0.54 µs | 2.07 µs | +297% |
| many labels: `Assessor::new` | 3.57 ms | 3.91 ms | +8% |
| many labels: two points | 746 µs | 693 µs | −7% |
| interactive: 1 000 points × 10 | 1.31 ms | 1.76 ms | +35% |

Memory: 58 / 164 / 534 KiB before, 63 / 177 / 574 KiB after at
100k / 400k / 844k entries (about 57 bytes per labelled entry: the covering
collection is now recorded too, and the fold carries capability and
effects); per tree, one attachment, fold, conflict bit and rank.
`size_of::<Assessment>()` went from 88 to 72 bytes (no mechanism),
`Reason` stays 12 bytes, `Policy` went from 160 to 128 bytes.

Where the time goes, and why it is accepted:

* **Every assessment resolves a unit** (own labels, a walk to the nearest
  unit-defining ancestor, the companion check for unlabelled files): about
  +0.05 µs per artifact root, +0.1–0.2 µs per point, proportional to the
  path depth. Deep nesting shows it most (200 levels: 1 µs per point).
* **Nested roots** were cheap before because they were ignored: the
  baseline assessed the home as `unknown` although `~/.claude` was
  protected (the F4 defect). Preparing now folds each of the 65 trees
  (35 µs) and an assessment checks only the attachments into its own tree;
  entries of different trees are ordered by the tree's rank in path order
  instead of by allocating their root paths (that alone took the points
  from 8.5 µs to 2.1 µs during this work).
* **Hardened coverage** checks that every covered entry lies in a
  qualified linked worktree (a walk to the collection with a gitfile
  lookup per level): +5.6 ms over 1 365 nested worktree and project labels
  in 513k entries.

The architecture stays sparse: nothing is allocated per scanned entry, and
preparation remains proportional to labelled entries and trees.

### Re-run after evidence, membership, alias and boundary correctness (task 4b)

Criterion medians, `cargo bench --bench policy --bench finalize`, baseline
`bea100a` (the four new workloads added *before* any fix, so every row has
a before figure) saved with `--save-baseline base4b` and the head compared
with `--baseline base4b`, run back to back on an idle machine (Apple
silicon, release profile). Between separate sessions the same binary
drifted by up to ±8% (`files_top50`, which no change touches, moved
3.46 → 4.06 ms between runs), so the first comparison was redone this way
and only differences beyond that are discussed.

| Case | Before (`bea100a`) | After | Change |
|---|---:|---:|---:|
| registry validation (32 → 33 policies) | 4.3 µs | 4.4 µs | +2% |
| 100k: `Assessor::new` / every artifact root / 1 000 points | 52.9 µs / 208 µs / 612 µs | 53.1 µs / 210 µs / 615 µs | 0 / +1% / +1% |
| 400k: same | 142 µs / 571 µs / 1.46 ms | 142 µs / 571 µs / 1.47 ms | 0 / 0 / 0 |
| 800k: same | 483 µs / 1.96 ms / 2.23 ms | 485 µs / 2.01 ms / 2.23 ms | 0 / +2% / 0 |
| nested worktrees: `Assessor::new` / top | 12.0 ms / 438 ns | 12.1 ms / 441 ns | +1% / +1% |
| deep nesting: `Assessor::new` / four points | 21.8 µs / 3.8 µs | 21.9 µs / 3.2 µs | 0 / −15% |
| many labels: `Assessor::new` / two points | 3.66 ms / 676 µs | 3.68 ms / 674 µs | +1% / 0 |
| interactive: 1 000 points × 10 | 1.67 ms | 1.68 ms | +1% |
| nested roots (65 trees): `Assessor::new` / four points | 33.7 µs / 2.0 µs | 38.6 µs / 3.4 µs | +15% / +72% |
| **alias roots** (64 trees related only by alias): `Assessor::new` / three points | 46.2 µs / 570 ns | 76.4 µs / 3.4 µs | +65% / +496% |
| **multi-attachment** (4 trees, 3 alias relationships into one): `Assessor::new` / four points | 182 µs / 13.8 µs | 186 µs / 14.0 µs | +2% / +1% |
| **boundaries** (70k entries, every 50th target mounted): `Assessor::new` / 100 rounds | 831 µs / 6.78 ms | 842 µs / 6.77 ms | +1% / 0 |
| **collection members** (21k files in `debug/`): `Assessor::new` / 100 rounds | 696 ns / 1.70 ms | 920 ns / 56 µs | +32% / −97% |
| `finish` (≈ 51k entries, no boundary) | 1.48 ms | 1.50 ms | +2% |
| `finish` with mounts (every 64th directory) | 1.48 ms | 1.57 ms | +6% |
| report depth 2 (JSON) / files top 50 | 89.6 µs / 3.51 ms | 89.8 µs / 3.54 ms | 0 / +1% |

Memory: the assessor holds 63 / 177 / 574 KiB at 100k / 400k / 844k
entries, as before (nothing per scanned entry, nothing new per labelled
entry). Per tree it now keeps its attachments (one per relationship), its
own fold, its "directly inside" edges, a cycle flag and a boundary count
instead of one attachment, a transitive fold, a conflict bit and a rank.
The scan result gains the boundary table only when a boundary exists:
4 bytes per directory slot (under 0.5 % of the result in the fixtures above), 0 bytes
otherwise.

Where the time goes, and why it is accepted:

* **Alias and nested roots** do more work because they are now correct.
  The baseline assessed the alias-only home as `unknown` (the F3 defect:
  64 aliased trees were ignored). An assessment now walks the trees
  logically below the entry once each (a visited set over 64–65 trees,
  about 0.4–1 µs per point); preparation computes the "directly inside"
  edges and the cycle pass once.
* **Collection members** got faster: the debug collection now stops at
  the first entry that nothing establishes to be a member instead of
  counting 21k structural "members" (the F2 defect).
* **Boundaries** are counted in the existing aggregation loop. While
  measuring, two avoidable costs showed up and were removed before this
  table: `finish` re-read each child's parent record (+7%; the loop
  already holds it, and the builder now records whether any mount flag,
  `other-fs` entry or second device was seen, so a scan without one skips
  the check), and every cross-tree enclosure lookup allocated a visited
  set even with one tree or no attachment (+27% on `assess_artifacts`;
  now a fast path). What remains (+6%) is paid only by scans that contain
  boundaries.
* **Joint evidence qualification and name matching** are not measurable
  on the artifact workloads: both evaluate a few static items per label.

### Task 4c targeted comparison

On the Linux Cloud runner (pinned Rust 1.100.1, Criterion release profile),
the reviewed `4662738` worktree and the corrected branch were measured on the
same machine. These are Criterion point estimates; individual runs varied, so
the collection and alias cases were repeated back to back after the final
change. No unrelated optimization work was repeated.

| Workload | Reviewed | Corrected | Change |
|---|---:|---:|---:|
| Collection members: assessor preparation | 1.01 µs | 0.96 µs | −5% |
| Collection, member and unrelated entry: 100 rounds | 73.3 µs | 80.1 µs | +9% (7 µs total) |
| Alias roots: assessor preparation | 117 µs | 106 µs | −9% |
| Alias roots: three assessments | 5.36 µs | 5.46 µs | +2% |
| Multi-attachment: preparation / four assessments | 373 / 25 µs | 329 / 24 µs | within run variation |

The collection fixture has 20,000 named files and 1,000 unrelated files.
Common format evidence is qualified once per collection assessment; a single
ordered walk of the sparse classification index checks direct member labels.
No per-entry assessor state was added. Observation conflicts add one compact
state per attachment, and ancestry checks run only for conflicting ones.

### PR 5 observation and scan-identity fixes

On macOS arm64, Criterion ran the existing policy workloads against
`4848948` and the corrected checkout in base, candidate, candidate, base
order. Each run used ten samples, a one-second warm-up and two seconds of
measurement. The Miri workers were suspended during these four runs.
Each cell gives the two run medians in microseconds, in execution order
for that revision.

| Operation | `4848948` (µs) | Candidate (µs) |
|---|---:|---:|
| 100k entries, 1,000 points | 1,027 / 639 | 995 / 1,060 |
| 400k entries, 1,000 points | 1,796 / 1,547 | 1,870 / 2,410 |
| 800k entries, 1,000 points | 3,613 / 2,307 | 3,744 / 2,758 |
| Interactive, 1,000 points × 10 | 2,573 / 1,779 | 2,672 / 3,065 |
| Alias roots, prepare | 108 / 79 | 124 / 126 |
| Alias roots, three points | 3.58 / 3.56 | 3.49 / 6.08 |
| Multiple attachments, prepare | 284 / 193 | 211 / 209 |
| Multiple attachments, four points | 23.22 / 14.59 | 21.74 / 14.56 |

The 100k baseline alone varied by a factor of 1.6. The candidate had
higher medians in both runs for 400k points, interactive browsing and
alias preparation. Run-to-run variation limits attribution of those
differences to the code change. The alias and multiple-attachment
fixtures use skipped placeholders. They exercise ordinary attachment
handling.

A separate three-tree fixture exercised the conflict itself. An independently
scanned directory competed with a covering entry, and an excluded placeholder
inside it led to a third tree with a recognized Cargo target. A release-profile
driver timed assessor preparation and three point queries (covering root,
competing root, Cargo target). Each process ran five batches of 20,000 iterations.
The medians across the eight measured batches per revision, after discarding
each process's first batch, were 1.36 → 1.53 µs for preparation and
0.78 → 1.33 µs for all three queries. The target changed from `Native` to
`Unsupported`. Miri ran concurrently with this separate timing.

## Cleanup planning

`cargo bench --locked --bench plan -- --warm-up-time 1 --measurement-time 1 --sample-size 10`
on macOS arm64 (26.7.3, pinned Rust 1.100.1). Fixtures use `MemFs`. Scanning
and classification happen before timing. Build is Criterion's central
estimate from ten samples. Enumeration and initial accounting are medians
of seven internally timed builds. Heap figures count retained planner
capacity and prepared assessor capacity separately. They omit the input
scan, classification, allocator overhead and transient working memory.
A baseline Miri run was active during the measurement.

| Fixture | Entries | Assessments | Potential units | Build | Enumeration / initial accounting | Plan / assessor heap |
|---|---:|---:|---:|---:|---:|---:|
| Plain data | 101,001 | 0 | 0 | 5.5 µs | 5 / <1 µs | 362 B / 0 B |
| Cargo workspace | 83,521 | 320 | 320 | 687 µs | 311 / 364 µs | 207 / 36 KiB |
| Nested units | 529 | 24 | 0 | 55 µs | 47 / <1 µs | 22 / 5 KiB |
| Overlapping roots and aliases | 2,689 | 128 | 128 | 152 µs | 119 / 21 µs | 83 / 15 KiB |
| Hard links crossing units | 20,609 | 32 | 32 | 4.90 ms | 41 / 4,805 µs | 1,302 / 4 KiB |

| Operation | Cargo workspace | Hard links |
|---|---:|---:|
| Select all and clear | 2.27 µs | 0.72 µs |
| Recompute all selected totals | 2.43 µs | 2.58 ms |
| Build report with all rows and selected units | 201 µs | 2.54 ms |
| Render text to a byte buffer | 304 µs | 64 µs |
| Render JSON to a byte buffer | 946 µs | 186 µs |
| Return after cancellation is first observed, median | 13 µs | 5.6 µs |

The empty plan performs zero policy assessments despite the scan size.
The workspace contributes scalar totals for most files. The hard-link
fixture contains 10,240 allocations shared across candidates and 20,480
cached per-candidate link contributions. Re-estimating this selection
folds the cached contributions. It performs no scan walk or policy
assessment. Cancellation timings exclude the work before the predicate
first reports interruption. They exercise stopping in an in-memory build
and do not measure filesystem or stdout latency.

### Competing observations and diagnostic reports (Task 5a)

Compared the reviewed revision `1129b14` with Task 5a on macOS arm64
(26.7.3, Rust 1.100.1). Both runs used matching synthetic fixtures, one
second each of warm-up and measurement, and ten Criterion samples.
The competing fixture has 512 pairs of materialized Cargo observations
in 4,096 entries. The home-style fixture has 2,113 policy assessments in
6,724 entries, including 32 potential units. Scanning and classification
are outside the timings. The limited report has 20 rows. JSON timings
serialize the prepared report to a buffer. Build times use Criterion's
central estimate. Diagnostic aggregation uses the median of seven
internally timed builds.

| Measurement | Reviewed revision | Task 5a |
|---|---:|---:|
| Competing fixture plan build | 4.26 ms | 4.41 ms |
| Competing fixture enumeration | 4.42 ms | 4.38 ms |
| Competing fixture diagnostic aggregation | — | 5 µs |
| Competing fixture retained plan | 817,514 B | 547,274 B |
| Home-style plan build | 2.05 ms | 2.05 ms |
| Home-style diagnostic aggregation | — | 21 µs |
| Home-style retained plan | 1,540,934 B | 1,574,934 B |
| Limited report build | 32.4 µs | 34.0 µs |
| Limited text render | 18.4 µs | 19.3 µs |
| Limited JSON render | 54.5 µs | 57.6 µs |
| Limited JSON size | 57,440 B | 60,247 B |
| Unfiltered report build | 1.76 ms | 1.82 ms |
| Unfiltered JSON render | 6.65 ms | 6.26 ms |
| Unfiltered JSON size | 5,387,258 B | 5,524,721 B |

Retained heap excludes the scan, classification, assessor and transient
allocations. Shorter retained storage for merged candidates and their
observation lists reduced competing-plan memory by 33%. The home-style
plan uses 2.2% more retained heap for observation and diagnostic fields.
The limited JSON takes 3.1 µs more to render and carries 4.9% more bytes
with the summary and additional fields. Aggregation visits the retained
candidates and their evidence without a filesystem walk.

## Interactive cleanup review (Task 6)

Measured on macOS arm64 with pinned Rust 1.100.1, release profile, ten Criterion
samples and one second each of warm-up and measurement. The synthetic review
fixture has 48,386 entries, 2,369 policy-backed assessments and 320 potential
Cargo units, with 20,480 allocations linked across units. Scanning and
classification precede the review timings. `prepare_and_publish` applies query
answers synchronously for attribution of CPU cost; `open_existing_scan_end_to_end`
uses the real query worker, mailbox, answer handling and final publication.

| Operation | Central estimate |
|---|---:|
| Planner only | 10.816 ms |
| Prepare and publish, synchronous query execution | 10.689 ms |
| Open existing scan, real worker and publication | 10.685 ms |
| Return to cached review | 55 ns |
| Cursor movement and 200×60 frame | 307 µs |
| Single-unit toggle input, no wait for the worker | 105 ns |
| Add 320 matching potential units, input processing | 14.5 µs |
| Filter thousands of observations, query CPU | 60.4 µs |
| Full hard-link selection accounting, query CPU | 2.787 ms |

The current plan retains 4,382,182 capacity-accounted heap bytes, and the active
potential-list/detail presentation retains 8,866 bytes. These exclude the shared
scan and analysis, selection B-tree node/allocator overhead and transient worker
allocations. Request snapshots clone selection indices, never scan arenas.
There is still one query thread, now with seven fixed mailbox slots (one pending
request per kind), one active query and the existing eight-answer channel. Rapid
selection changes replace pending work; a gated 200-change regression rejects
old revisions, and shutdown tests observe worker exit and release of the scan.
These bounds and capacity measurements do not claim an incremental peak RSS.

Back-to-back comparison with the accepted Task 5a source tree, using matching
Criterion baselines and the same options:

| Ordinary exploration, review unused | Baseline | Task 6 |
|---|---:|---:|
| Cursor + frame, 100k entries | 290.5 µs | 292.2 µs |
| Cursor + frame, 500k entries | 557.1 µs | 556.6 µs |
| Cursor + frame, 1M entries | 562.8 µs | 560.2 µs |
| Cursor + frame, 100k-child directory | 619.5 µs | 567.5 µs |
| Filter keystroke, 100k-child directory | 4.596 ms | 4.560 ms |

Criterion detected no statistically significant change in these comparisons.
All measured input/frame paths remain below the existing 16 ms budget. Worker
latencies are delays before results appear, not time spent blocking input.
Cancellation is also checked deterministically: preparation changes to Cancelled
immediately, publishes no partial plan, and a released obsolete worker cannot
replace it. Rescan completion races and stale accounting are exercised without
sleeps. Full-process memory peaks and production-scale cancellation latency are
not inferred from this in-memory workload.

Reproduce with `cargo bench --bench tui -- tui/review --warm-up-time 1
--measurement-time 1 --sample-size 10`. Benchmark smoke includes a smaller
fixture. Rendering snapshots and the T6 regression tests document narrow
terminals, uncertainty, diagnostic counts and selection visibility.

### Task 6a targeted review comparison

The comparisons use the same Apple silicon host, Rust 1.100.1 release profile,
and synthetic 48,386-entry fixture as Task 6, with 320 potential units.
Both revisions ran the same benchmark harness. Criterion used ten samples
and one second of warm-up. The refresh rerun, resize, and rescan measurements
used two seconds of measurement. Other cases used one second.

| Review operation | Reviewed revision | Task 6a |
|---|---:|---:|
| Return from ordinary browsing to cached Review | 55.6 ns | 60.4 ns |
| Candidate movement and 200×60 frame | 317.9 µs | 321.7 µs |
| Repeated individual selection, input only | 112.1 ns | 144.7 ns |
| Add 320 matching units, input only | 17.40 µs | 17.95 µs |
| Refresh the same list, including publication | 9.31 µs | 8.99 µs |
| Inject a row failure and publish the retry | 9.52 µs | 9.71 µs |
| Diagnostic Page Down and Page Up | 46.8 ns | 73.7 ns |
| Resize open details down to 40×10 and back to 200×60 | 27.02 µs | 28.50 µs |
| Install a replacement and invalidate Review | 3.63 µs | 1.83 µs |

The selection and diagnostics key paths now check the presented row state
and viewport. The measured differences are about 33 ns and 27 ns per
sampled input, respectively. The frame difference fell within Criterion's
noise threshold. The refresh rerun removed a noisy first estimate, and the
failure/retry comparison detected no change. The rescan measurement
includes state invalidation and replacement publication with a shared old
plan retained by the fixture. It excludes scanning and freeing the last plan
reference.

The plan retained 4,382,182 capacity-accounted bytes in both runs. The
default Review presentation retained 8,866 bytes on the reviewed revision
and 5,120 bytes with Task 6a. Details are prepared when shown. The gated
200-change test still observed only the initial, cancelled, and latest
accounting jobs. The existing mailbox and worker resource bounds apply.

Run the `tui/review` group in `cargo bench --bench tui` to compare releases.
The refresh and failure cases apply query answers synchronously to measure
query and publication cost without worker scheduling variability.

## Live qualification

Apple arm64, macOS 26.7.3. Debug tests measure only fixture data. The filesystem
timer includes building the selected allocation index and walking from the root
for each directory. The policy timer covers construction of the scoped result,
classification and assessment. Process samples below are separate. Wall times
include scheduling noise and concurrent verification.

| Workload | Observed time or bound |
|---|---|
| One Cargo unit, four entries | fstatat snapshot 2.55 ms filesystem and 0.72 ms policy. Bulk snapshot 0.95 ms and 0.20 ms. |
| Three units, 556 entries | 256 wide files, 256 hard links and 32 nested directories. Three consecutive inspections took 41.8–43.7 ms total, including 40.8–42.8 ms filesystem and 0.85–0.96 ms policy. Injected quiet process observer. |
| One controlled native process | 2.30 ms for the cwd, FD and mapped-vnode pass and both process identity samples. |
| 10,000 synthetic inventory records | 5.09 ms including injected denial, exit and reuse. This measures association and coverage bookkeeping only. |
| Memory and descriptors | Standalone debug timing test high-water RSS 5,505,024 bytes (includes fixture, scanner, allocator and test harness). A child counted four process descriptors before and after each of ten inspections. Retained allocator RSS attributable solely to the qualifier was not isolated. |
| Worker and cancellation | One lazy thread, one waiting request and one latest event. A gated worker received only the first and newest of 31 requests. A PTY test exits and restores the terminal with the inspector still blocked. Polling during native child resource enumeration discarded partial associations. Cancellation latency of an in-progress syscall has no guaranteed bound. |

Reproduce with `cargo test --test qualification -- --nocapture` and
`cargo test --lib platform::darwin::processes:: -- --nocapture`.
For RSS, run the built qualification test with `/usr/bin/time -l` and
`--exact timings_for_scoped_workloads --nocapture`.

For ordinary Review, compare the accepted PR #7 tree with this implementation
using `cargo bench --bench tui -- 'tui/review/(cached_return|cursor_and_frame|planner_only)' --quick`.
The fixture contains 48,386 entries, 2,369 observations and 320 units. Central
estimates for planner-only were 10.472 and 10.807 ms, cached return 62.50 and
58.60 ns, and cursor plus frame 319.27 and 323.85 µs respectively. Concurrent
quick-mode samples are a smoke comparison. Entering Review creates no native
inspection worker or process inventory.

### Task 7a.1 native inventory

Apple arm64, macOS 26.7.3, pinned Rust 1.100.1, debug test binary.
One production inventory covered all six selected units in each row.
Times are milliseconds. The filesystem phase includes allocation indexing,
both table samples, the walk and evidence consolidation. Replay includes
finishing the scoped arena, classification and assessment. Denied, lost and
incomplete count observations and can overlap within a process.

| Scenario | Listed | Identified | Denied | Lost | Incomplete | Hits | Filesystem | Replay | Inventory | Total |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Stable | 930 | 582 | 416 | 1 | 99 | 0 | 3.96 | 1.86 | 691.55 | 697.38 |
| Active child | 931 | 583 | 416 | 1 | 99 | 6 | 3.97 | 1.95 | 693.65 | 699.59 |
| Child exit | 931 | 582 | 416 | 2 | 100 | 0 | 4.12 | 1.91 | 689.31 | 695.35 |
| Cancelled | 930 | 0 | 6 | 0 | 2 | 0 | 4.06 | 1.96 | 0.27 | 6.30 |
| Drift | 930 | 582 | 416 | 1 | 99 | 0 | 3.65 | 1.77 | 686.46 | 691.89 |

The measured harness ran directly under `/usr/bin/time -l` with the
[isolated environment](research/cleanup-qualification.md#task-7a1-complete-native-workflow).
Peak RSS was 9,142,272 bytes for the entire test, including fixtures, the
scanner, reports, allocator and harness. Descriptor counts returned to four
after the stable run, child exit and drift. Cancellation was requested on
the eighth process-phase poll. The 0.27 ms includes enumeration up to that
poll. An in-flight kernel call has no guaranteed completion time. All five
samples had partial coverage. The cost and visibility of this busy machine
do not predict another host's inventory.

### Task 7a.1 incremental costs

Matched debug fixture measurements against `63a8270`. Timings are local
observations subject to scheduling noise. The following use injected process
observations, independently of the production inventory above.

| Workload | Reviewed | Corrected |
|---|---:|---:|
| Portable unchanged unit, 1,000 runs, mean | 215.84 µs | 207.11 µs |
| One replacement, 1,000 runs, mean | 214.56 µs | 200.16 µs |
| 4,096 extra unchanged files, 12 runs, mean | 13.26 ms | 12.60 ms |
| 4,097 replacements, 12 runs, mean | 12.91 ms | 12.22 ms |
| Three native units, 556 entries, three runs | 44.41–45.26 ms | 38.48–39.25 ms |
| Rebuild and render two live summaries at 120×30, 200 frames, mean | 1.98 ms | 2.13 ms |

Temporary test instrumentation added sequentially named files to the portable
fixture before planning and changed inode numbers after planning. The Review
measurement invalidated the summary cache, sent a same-size resize and drew a
TestBackend frame. The corrected screen includes sources and omitted counts.
The scoped native workload is `timings_for_scoped_workloads`.

In 100 isolated repetitions, recording 4,097 replacements plus an addition
averaged 262.51 µs and publishing the checks averaged 0.95 µs. One and 4,097
replacements each retained three summaries, using 250 and 253 bytes of vector
and representative path capacity respectively. The small difference reflects
path length. These counts exclude fixed unit and check fields, process hits
and temporary traversal memory. The permanent order and saturation regressions
verify the bound without timing thresholds.

### Linux live qualification

Linux 6.18 x86-64 virtual machine, ext4, pinned Rust 1.100.1, debug test
binaries, run as an unprivileged user. Times are milliseconds from three
runs of `native_workflow_never_establishes_a_unit` (five units, one
production inventory each). Denied counts processes, once each.

| Scenario | Listed | Identified | Denied | Lost | Incomplete | Filesystem | Replay | Inventory | Total |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Stable | 94 | 94 | 92 | 0 | 0 | 7.9–8.5 | 2.3–2.6 | 2.8–26.4 | 13.1–37.2 |
| Active child | 95 | 95 | 92 | 0 | 0 | 7.7–9.7 | 2.4–3.2 | 3.0–3.4 | 13.2–16.4 |
| Child exit | 95 | 94 | 92 | 1 | 1 | 7.6–8.1 | 2.4–2.5 | 3.1–3.3 | 13.3–13.9 |
| Cancelled | 94 | 3 | 3 | 0 | 2 | 7.7–8.0 | 2.4–2.5 | 0.43–0.46 | 10.6–10.9 |
| Drift | 94 | 94 | 92 | 0 | 0 | 7.5–8.5 | 2.4–2.8 | 2.7–2.7 | 12.6–14.2 |

The first inventory of a run includes cold procfs reads. One controlled
process (descriptors, working and root directories, maps, both identity
reads) took 0.28–0.40 ms. `timings_for_scoped_workloads` (three units, 556
entries, injected quiet process observer) took 29.0–30.8 ms total,
27.5–29.1 ms filesystem and 1.4–1.7 ms policy; the whole test binary peaked
at 13,008 KiB RSS. Descriptors returned to four after every workflow run.
As on macOS, these figures describe one host and interval.

## Registry reconstruction

Local macOS 26.7.3 arm64, Rust 1.100.1, test profile, disposable home,
six small Cargo projects under one root. Run
`cargo test --locked --test registry -- --nocapture`. The baseline used
the same fixtures with the original location and observer interfaces at
`6dfeede`, restricting discovery reads to the fixture home. Each cell
shows **registry / whole request** median microseconds over 11 repetitions
for **1 · 3 · 6** selected units in that order. The registry measurement
times a separate loop of N reconstructions. Request timing includes its own
reconstructions, native filesystem checks and policy replay, with process
inventory injected as unavailable to isolate the cost. No timing threshold
is asserted.

| Fixture | File observations/unit, before → after | Live bytes/unit after | Before (µs) | After (µs) |
|---|---|---|---|---|
| absent | 2 → 2 | 0 | 123/984 · 391/3072 · 775/5974 | 227/1134 · 679/3383 · 1378/6883 |
| npm | 2 → 2 | 39 | 127/1002 · 366/3097 · 748/6019 | 251/1157 · 751/3594 · 1461/6924 |
| go | 2 → 2 | 42 | 155/1071 · 449/3134 · 896/6244 | 308/1198 · 943/3705 · 1832/7289 |
| both | 2 → 2 | 81 | 154/1063 · 441/2916 · 910/6134 | 336/1228 · 971/3647 · 1933/7163 |
| large | 2 → 2 | 1048576 | 127/997 · 352/2834 · 706/5918 | 467/1359 · 1271/3962 · 2509/8030 |
| shadow | 1 → 0 | 0 | 99/984 · 280/2756 · 556/5600 | 100/974 · 288/3022 · 583/5736 |
| brew | 4 → 3 | 30 | 166/1064 · 511/3180 · 975/6164 | 326/1244 · 954/3559 · 1890/7046 |

Counts are logical calls to the file observer from the fixture dependencies,
including absent files. Each new observation binds twice on success.
Before, all live reads were metadata only. Multiply calls and bytes by
the number of units per request. For example, six combined units take
12 observations and 486 bytes. All cases fix Homebrew by environment
except **brew**, which supplies the user file. **Shadow** disables Go
and fixes both npm keys by environment. **Large** pads npm with a comment
to the read limit. The original policy check was indeterminate for every
case except **absent**. All seven now establish equivalent registry and
policy evidence. All remain insufficient overall.

The `bounded_fixture_observations` counters measured peak raw buffer
capacities of 0, 65, 1,048,577 and 0 bytes for absent, 64-byte, limit
and fully shadowed npm files respectively. Only one file buffer is live.
Parsed paths, transient bindings and allocations are additional. Median
whole child peak RSS from three fresh `/usr/bin/time -l` runs per case
was 5,242,880 → 5,373,952 bytes for absence, 5,242,880 → 5,455,872
for both and 6,242,304 → 7,274,496 for the limit. These peaks include
startup, discovery, scanning and repeated requests. They are indicative,
not allocator bounds. At most two configuration descriptors overlap by
construction. The complete native workflow counted four descriptors both
before and after inspection.

With real process inventory, one six-unit stable npm run took 1,096.21 ms
(1,086.45 ms inventory), and one with six active associations took
899.47 ms (892.01 ms inventory). Cancellation during inventory took
7.43 ms from request start. These are individual observations with
variable process populations. A deterministic cancellation after
descriptor verification prevented the content read. A gated observer
also left exploration and shutdown responsive. A blocked syscall has no
latency bound.

A fixture changes npm between units one and two. The first retains the
match and the remaining five report drift. Reusing one answer for all six
would lose that observation interval. Reconstruct per candidate and share
only the immutable reviewed context. See the [native controls](research/cleanup-qualification.md#task-7ar1-registry-reconstruction).

## Multi-root qualification

Task 7a.R2, macOS arm64, Rust 1.100.1, unoptimized test builds. Run
`cargo test --locked --test registry -- --nocapture` for the synthetic
home matrix. These are medians of seven inspections using the bulk scan
as the reference. The fixture also runs with fstatat and reversed requests.
No process inventory is included. Times are microseconds per request.

| Case | Requests / trees | Units | Original entries | Relevant requests / attachments per unit | Projected entries per unit | Listings | Context | Native | Finish | Replay | Total | Peak bytes |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| One | 1 / 1 | 1 | 6 | 1 / 0 | 6 | 3 | 14 | 779 | 5 | 340 | 1,301 | 44,551 |
| Disjoint | 2 / 2 | 1 | 7 | 1 / 0 | 6 | 3 | 19 | 1,108 | 4 | 313 | 1,535 | 44,551 |
| Many trees | 65 / 65 | 1 | 70 | 1 / 0 | 6 | 3 | 570 | 6,447 | 11 | 347 | 7,601 | 54,214 |
| Repeated and covered | 65 / 1 | 1 | 6 | 65 / 0 | 6 | 3 | 98 | 722 | 12 | 410 | 1,315 | 66,792 |
| Six projects | 6 / 6 | 6 | 36 | 1 / 0 | 6 | 18 | 165 | 8,074 | 33 | 1,909 | 10,593 | 49,873 |
| Separate 4,096-file tree | 2 / 2 | 1 | 4,103 | 1 / 0 | 6 | 3 | 17 | 1,069 | 3 | 305 | 1,475 | 44,551 |
| Home and nested requests | 4 / 1 | 1 | 4,200 | 4 / 0 | 79 | 5 | 22 | 1,508 | 16 | 462 | 2,162 | 52,363 |
| Exact attachment | 2 / 2 | 1 | 4,201 | 2 / 1 | 80 | 5 | 27 | 1,354 | 25 | 435 | 2,113 | 54,745 |
| Excluded ancestry, incomplete | 2 / 2 | 1 | 4,170 | 2 / 1 | 74 | 4 | 26 | 1,064 | 23 | 425 | 1,851 | 53,858 |

Context combines the request attachment index with per-unit scope
construction. Native sums timed calls to the Darwin file observer,
including registry reconstruction, mount samples, binding probes and
directory rechecks. Finish covers root remapping, arena finalization and
attachment verification. Replay is the rest of the policy interval,
including classifier and assessor construction and comparison. Total
also includes selection indexing, comparing and adding entries while
walking, and publishing the results. Component medians need not add up.

Peak is the maximum rise in outstanding Rust allocation requests during
`Request::inspect` in a separate instrumented run of the same seven
trials. A disposable external test harness wrapped the system allocator,
added successful layout sizes, subtracted released sizes, and reset the
high-water mark to the current count immediately before inspection.
This process-wide measurement excludes the existing scan and plan from
the starting delta. It includes result construction, allocator requests
from the test harness and any concurrent Rust allocations. Stack space,
allocator overhead, native buffers and kernel memory are outside it.
The root summary is 80 inline bytes per unit on this build. The entire
report left a measured net 1,370 bytes for one matched unit, 1,628 for
the gap case and 4,636 for six units. No topology, probe list or projected
arena survives. The isolated census stayed at four descriptors before
and after each request. The descriptor walk holds a parent and one child
at a time. Cancelling during attachment indexing at poll 24 returned in
66 µs (bulk) and 75 µs (fstatat) with zero native observer calls. This
does not bound a blocked system call.

### Comparisons and scaling

For the earlier six-project, single-request fixture, the 11-sample
median total at `0739803` and on R2 was 1,828 → 1,264, 3,562 → 3,887
and 6,303 → 7,602 µs for one, three and six selections with absent
configuration. With both files present the corresponding pairs were
1,184 → 1,540, 3,433 → 4,059 and 6,896 → 8,269 µs. The last case
regressed about 20%. The separately timed registry calls also rose from
1,859 to 2,213 µs in that case. These were separate runs under variable
host load, including interpreter work during R2. They cannot isolate a
causal cost for the new checks. The historical results above still apply
to their original revisions.

The canonical attachment search considers each tree against request
records and covering entry points. With many distinct roots this can be
quadratic in the root count, in addition to path descent. It runs once
for the reviewed forest per request. Each candidate still checks root
relevance, builds entry points and replays the smaller forest. Checking
each spelling against possible claims can also be quadratic. Two live
samples cost path walks per distinct separate or alternate spelling.
No fresh binding or registry answer is reused across units. The projection
cost follows selected entries and immediate children of listed ancestors.
A wide ancestor can still be expensive. The separate large tree had the
same number of listings and projected entries as the empty separate
tree. Increasing the number of trees increased binding work.

In a separate all-target run with native inventory, six quiet units took
2,679 ms (2,654 ms inventory), six active associations took 1,559 ms
(1,492 ms inventory), and a cancelled request returned after 26 ms.
These individual observations had different process populations and
incomplete coverage. See the [fixture scope](research/multi-root-qualification.md).

## Manual removal

The R1, R2 and R3 results below describe the earlier full validation
passes. For current behavior see [UX.4](#ux4-snapshot-review-and-verified-deletion).

Task 7b.R1, Apple silicon, macOS 26.7.3, local APFS, Rust 1.100.1.
The [private executor](execution.md) ran inside the same confined child as
the native regressions. Reproduce with
`cargo test --locked --release --lib execute::fixtures::measure_native -- --exact --ignored --nocapture`.
Each trial builds a fresh disposable tree with one-byte files and a
separate control. The harness checks the control and expected residue
independently. No developer data is a target.

Three trials per shape, medians in milliseconds. The timer starts after
the scan and request preparation. Validation includes fixture home
binding. Effects include per-entry rebinding, native dispatch and
postchecks. Throughput uses total elapsed time. Phase medians need not
sum to the elapsed median.

| Shape | Removed | Validation | Effects | Elapsed (range) | Entries/s | Peak RSS, bytes | Sampled FDs, baseline/peak |
|---|---:|---:|---:|---:|---:|---:|---:|
| Wide, 10,000 files in one directory | 10,002 | 158.62 | 629.55 | 784.20 (760.07–795.59) | 12,754 | 10,452,992 | 4/7 |
| Nested, 100 directories of 100 files below four levels | 10,105 | 169.67 | 652.34 | 823.34 (798.18–857.69) | 12,273 | 11,239,424 | 4/7 |
| Deep, 100 levels and 100 files | 202 | 10.05 | 18.54 | 28.48 (28.46–29.16) | 7,092 | 11,567,104 | 4/6 |
| Cancel halfway through 2,000 files | 1,000 | 31.32 | 63.56 | 94.88 (94.85–95.39) | 10,539 | 11,616,256 | 4/5 |

The process high-water mark from `getrusage` includes fixture setup,
scan and earlier trials in that child. The 1 ms descriptor sampler includes
its own enumeration and can miss short peaks. Descriptor counts returned
to baseline. Each removal repeats no-follow binding and postchecks.
This stage dominates elapsed time. Deep paths add lookup work, while the
wide case avoids repeated parent listings.

Cancellation was requested synchronously at the progress callback after
1,000 removals. Return took 1.46–1.92 µs (median 1.75 µs). All three
trials retained the other 1,000 files. This measures a cooperative
checkpoint only. It gives no latency bound for a blocked syscall or UI.

## Interactive Sweep

Task 7b.R2 draft, Apple silicon, macOS 26.7.3, Rust 1.100.1, local APFS.
Reproduce on a supported host with
`cargo test --locked --release --lib execute::fixtures::measure_interactive -- --exact --ignored --nocapture`.
The [confined native fixture](execution.md#reproduction) drives the
explorer through `Harness` with two scanner workers and bulk metadata.
Each trial selects one directory, checks the separate sibling and verifies
the operation outcome. The initial scan and user dwell time are excluded.
These local observations include concurrent Miri load.

| Shape | Planned | Preview (ms) | Confirmation frame (µs) | Dispatch to report (ms) | Refresh (ms) |
|---|---:|---:|---:|---:|---:|
| Wide, 10,000 files | 10,002 | 162.14 | 75.36 | 832.73 | 0.28 |
| Nested, 100 × 100 files under four levels | 10,105 | 173.57 | 75.38 | 832.42 | 0.30 |
| Wide, cancel on first observed removal phase | 10,002 | 160.38 | 75.84 | 160.00 | 10.67 |

Each cell is a median over three fresh trees. Preview includes
normalization and read-only protection checks. Frame time averages
100 renders to the 120×24 text backend per trial, including copying the
screen. It excludes terminal I/O. Dispatch timing starts after the Enter
event and includes fresh validation, removal and receipt by the UI. For
the two complete shapes it ranged from 827.73–841.52 ms and
813.19–839.76 ms respectively. Refresh measures receipt of the new scan
after the report. The completed trees have only the root and sibling
left. A cancelled operation leaves most of the tree to scan again.
Background volume and classification completion are outside that time.

The cancellation trial sent `x` when the UI first observed the removing
phase. From returning from that key handler to receiving the outcome took
25.75–26.88 µs (median 26.04 µs). The precise stop index depends on
scheduling. This gives no guarantee for a blocked call. Process descriptors
counted via `/dev/fd` were 4 before preview and 4 after settling in all
nine trials. No peak descriptor measurement was made here. The process
high-water RSS reached 16,220,160 bytes including fixture construction,
the scan, retained evidence, the harness and preceding trials.

## Integrated manual Sweep

R3 used the [confined production PTY procedure](execution.md#production-release-on-a-pseudoterminal)
on macOS 26.7.3 arm64, local APFS, Rust 1.100.1. The release executables
were built from R2 `cc1526ff3381` and R3 `3e21deedecd6`. The tests use
a 120×24 PTY, bulk metadata and two scan workers. No interpreter or
sanitizer campaign ran during these measurements. The runs were sequential
on a shared development machine. [Raw trials](research/manual-sweep-trials.tsv)
include both revisions. Zero in the cancellation column denotes a trial
without a stop request.

Each fresh session selected an entire batch directory beside a surviving
control. Each file contains one synthetic byte. Mixed trees distribute
files across nine layouts under Rust target, Go build and module caches,
Node dependencies and output, application caches, photos and hidden notes.
The wide directory has 10,000 files. The deep shape places 100 files below
100 levels. Counts include directories. These are namespace workloads.
They do not model large file contents, running tools or actual space freed.

### Release observations

Three fresh trials per shape, except for 20 cycles in one repeated session.
Times in milliseconds are medians. Execution includes the second validation,
the native calls, checks and presentation of the report. Throughput divides
confirmed operations by that median. The last column gives maximum sampled
RSS and median RSS on returning to the explorer, in MiB.

| R3 workload | Operations | Preview | Execution (range) | Entries/s | Refresh | End key | Peak / return |
|---|---:|---:|---:|---:|---:|---:|---:|
| Mixed small | 135 | 5.17 | 16.91 (16.56–16.97) | 7,983 | 1.41 | 1.08 | 9.59 / 9.59 |
| Mixed medium | 10,134 | 186.05 | 957.74 (949.89–1,011.63) | 10,581 | 1.32 | 1.17 | 11.64 / 11.62 |
| Mixed large | 101,034 | 1,833.45 | 12,204.88 (12,054.30–12,932.84) | 8,278 | 1.23 | 1.31 | 26.78 / 26.59 |
| Wide | 10,001 | 167.49 | 783.89 (767.22–805.81) | 12,758 | 1.08 | 0.60 | 12.75 / 12.66 |
| Deep | 201 | 15.86 | 31.91 (31.82–32.03) | 6,300 | 1.06 | 1.06 | 9.69 / 9.67 |
| Repeated | 501 per cycle | 9.01 | 40.91 (38.78–41.85) | 12,247 | 4.21 | 0.79 | 15.36 / 14.65 |

The supervisor times writes to the PTY through detection on the reconstructed
screen. Preview runs from `W` to the Cancel prompt, execution from confirmed
Enter to the report, refresh from that observation to refreshed status and
End from `G` to the last path. Rendering, scheduling and PTY parsing are
included. Frames can coalesce. The initial scan, confirmation dwell and
background classification completion are excluded. The short refresh after
success only measures the surviving scope. A large surviving tree costs more.

For three separate stops in a 10,001-operation wide tree, the supervisor
sent `x` on seeing the removal phase. The report arrived 0.650–0.686 ms
later (median 0.666 ms). The removed prefixes were 4, 3 and 3 files.
Independent inspection checked every remaining name and the directory.
Refreshing the residue took 11.64–12.23 ms. A running syscall can still
delay a stop. Neither this interval nor a PTY screen update bounds it.

### Retention and scale

The supervisor samples only the child via Darwin process records, at
screen reads and approximately every 5 ms while waiting for output.
Samples cover selection through return, excluding fixture construction
and startup. Short peaks can be missed. The process returned to eight
descriptors in every R3 trial, with a sampled maximum of eleven. It had
seven threads before the first job, eight on return and at most nine
sampled. The serial deletion worker persists between jobs.

In one session the 20 batches of 500 files each were present at startup.
The old report stayed available while the next batch was selected. RSS
on return was 12.73 MiB after cycle 1, 14.62 after 10 and 15.34 after 20.
It rose by about 96 KiB over the final eight cycles. RSS includes allocator
retention and the last report's scan. Separate weak-reference tests checked
each previous report and scan was released on replacement and the worker
was reused and stopped. These finite observations do not prove a permanent
memory ceiling.

The mixed tree grew roughly tenfold between medium and large. Preview
grew 9.85× and execution 12.74×. The executor still reopens and validates
paths per effect, with additional ancestry work on first binding of each
parent. The same throughput drop occurred on R2 (11,222 to 8,000 entries/s).
End navigation now fills the last page and remained below 1.4 ms in these
trials. The pure navigation control also counts formatted items in a
million-item virtual report. No full-report layout is required.

### Follow-up on timing differences

The first R2 to R3 comparison showed a 6% increase in median mixed-medium
execution (903 to 958 ms) and a 33% increase in deep preview (11.93 to
15.86 ms). Neither code path changed its filesystem checks. To isolate
order effects, six more pairs alternated which revision went first, with
one fresh medium and one deep trial per build and pair. The
`paired-mixed` and `paired-deep` rows in the TSV give the observations in
run order. The pair number is the trial ID. To reproduce, use the R3 test
supervisor in separate build directories with each revision's release
executable. Limit the measurement loop to those two shapes and one trial
each, omitting the repeated session. Run R2 first on odd pairs.

| Paired trials, medians in ms | R2 | R3 |
|---|---:|---:|
| Medium preview | 176.70 | 176.95 |
| Medium execution | 870.97 | 870.76 |
| Deep preview | 15.96 | 15.42 |
| Deep execution | 31.73 | 31.92 |
| Medium End key | 0.91 | 0.99 |
| Deep End key | 0.70 | 1.02 |

The initial preview and execution differences did not repeat. End was
consistently slower. It now finds and draws the full last viewport, where
R2 could show a single final operation and omit its continuation. The
extra median time was about 0.32 ms on the deep fixture. The work stays
bounded by the viewport and paths touched. The observed cost does not
justify a report-wide cache or a change to native validation.

## UX.4 snapshot review and verified deletion

On the mixed 10,000-file workload, the first visible confirmation took
**1.952 ms** and the first expected file was absent within **1.102 ms**
of confirmation at the median. Total execution time fell **17.43%**.
Every session confirmed 10,134 removals, including 134 directories.
The control and outside sentinel survived each session.

| Interval, median in ms | Base `edd8180` | Candidate `b8ca168` | Change |
|---|---:|---:|---:|
| W to focused Cancel prompt | 191.528 | 1.952 | −98.98% |
| Enter to first absent name (upper bound) | 189.238 | 1.102 | −99.42% |
| Enter to report, including verification | 1138.992 | 940.503 | −17.43% |
| Report to refreshed status | 0.860 | 0.915 | +0.055 ms |

[All six trials in run order](research/ux4-manual-sweep-trials.tsv)
record integer microseconds. Execution ranged from 1,112.780 to 1,141.306 ms
on base and 817.560 to 1,015.807 ms on the candidate. The first-removal
interval is part of execution. The subsequent refresh still scans the
surviving scope. Only the control remained in the scanned directory,
so the 55 µs increase says little about a large surviving tree. This
change leaves refresh behavior alone.

### Timing method

On 2026-12-17, the same Apple M2 Max with 96 GiB of memory, macOS 26.7.3
and writable local APFS ran three sequential pairs of release builds.
The order was base first, candidate first, then base first. Miri and
sanitizer runs finished before the measurements. The machine was shared
and caches were not purged. These six observations establish the local
difference on this fixture. They give no latency guarantee.

Build both revisions with Rust 1.100.1 and `cargo build --locked --release`.
Use the candidate's `tests/support/release_pty.rs` in both test builds.
The base executable came from an archive of `edd8180` with the commit and
date supplied through `SWEEP_GIT_COMMIT` and `SWEEP_GIT_DATE`. Only the test
harness was copied into that archive after building the executable.
Use the [confined release procedure](execution.md#production-release-on-a-pseudoterminal)
for every trial. Run the following once per side of each pair.

```sh
cargo test --locked --lib tui::sweep::tests::pty::release::measure_mixed_10000 -- --ignored --exact --nocapture --test-threads=1
```

Each session uses a fresh tree across nine layouts, bulk metadata,
two scanner workers and a 120×24 PTY. The supervisor starts the clocks
at the writes of `W` and the deliberate Enter on Delete. It recognizes
the prompt, report and refreshed status on the reconstructed screen.
These times include scheduling, terminal I/O and parsing. Screen updates
can coalesce. Fixture creation, the initial scan and user dwell are excluded.

The supervisor verifies that the first leaf in byte order,
`Documents/.notes/0000/000008-note.txt`, exists just before Enter.
It uses no-follow metadata checks between PTY reads with a 200 µs receive
timeout. Only `ENOENT` stops the first-removal timer. Observation can lag
the actual unlink. A progress frame cannot establish removal. The final
report, absent batch, control, sentinel and terminal restoration are
checked independently of this timing sample.

The regression tests count calls instead of enforcing wall-clock thresholds.
Both review paths issue zero provider reads, backend constructions, live
checks and removals. A two-tree trace places the first removal before
entry into the second tree. The confined 4,096-file test observes 4,096
leaf bindings, eight membership checks and eight emptiness checks.

## PERF.6a marked folders and native removal

Keep the serial executor. On the UX.4 mixed folder (10,134 entries)
Sweep took **839 ms** from confirming Delete to the report on macOS
arm64 APFS and **194 ms** on a Linux arm64 ext4 VM. The median of six
paired ratios against the system `rm -r` was **1.01×** and **4.11×**
respectively. A separate repeat gave **778 ms** and **198 ms** with
paired ratios of **0.99×** and **3.69×**. The tool starts a new process
and omits Sweep's review, live checks, receipt and refresh.

Start with [PERF.6b](https://github.com/ziflex/sweep/issues/124). The
Mac spent about two thirds of diagnostic executor time in `unlinkat`.
Halving the cost of the first stat could save about 5 ms on mixed.
On Linux measure path and allocation costs in live mount verification
first, especially on deep trees. With a small selection and 20,001
survivors, refresh dominated on both hosts. Study that wait separately.

See the [decision, raw trials and replay instructions](research/perf6a/README.md),
[original tables](research/perf6a/tables.md) and
[repeat tables](research/perf6a/replay-tables.md) for variation, phase
budgets and two excluded Mac runs. These are exploratory measurements of
the unchanged executor. The comparison sets no release gate.

## Background refresh

After **661 confirmed removals**, the explorer accepted another mark while
the scanner was still blocked on root resolution. The [terminal captures](tui.md#screenshots)
show the next folder selected at two widths. The 22 seconds in those
captures come from the test clock.

### Time from the displayed report

Each cell gives the median in milliseconds with the minimum and maximum
in parentheses. The [14 observations](research/ux6-background-refresh-trials.tsv)
use integer microseconds. Each of seven pairs ran the gated case first
and then the same workload with no gate.

| Milestone | Blocked until after marking | Unblocked |
|---|---:|---:|
| First Overview frame | 0.088 (0.084–0.137) | 0.101 (0.092–0.106) |
| First mark accepted | 0.178 (0.162–0.232) | 0.210 (0.178–0.218) |
| Gate released after showing the mark | 0.255 (0.239–0.305) | — |
| Fresh scan installed and marks reconciled | 22.602 (21.525–25.995) | 23.187 (21.948–23.941) |

All intervals start when the first report frame has been drawn. The
test presses `1` and renders Overview, then presses Enter, renders the
directory and presses Space. The first mark selects 175 MB of files.
In the gated case, the test also draws the marked row before allowing
root resolution to finish. In the unblocked case, refresh can already
be running while the report is drawn. The last interval ends when the
explorer installs the new scan and reconciles the selection. It excludes
subsequent classification, volume lookup and selection-local accounting.

On 2026-12-18, the release-mode explorer harness used a 100×18 ratatui
`TestBackend`, two scanner workers and `MemFs` on an Apple M2 Max running
macOS 26.7.3 with Rust 1.100.1. The measured `src` tree was
`b9a02b75a6574e459291c840cbfd92eb5d6bd0dd` (`git rev-parse HEAD:src`).
Each trial started with 101,689 nodes. Simulated removal of one directory
and its 660 files left 101,028 nodes, including 25 files of 7 MB each in
the next folder and 100,000 source files in 1,000
directories. The test excludes setup, removal, report construction,
terminal transport, disk latency and human input delay. These observations
describe a synthetic run on a shared machine. They give no latency guarantee.

```sh
cargo test --locked --release --lib tui::sweep::tests::refresh::measure_background_refresh -- --ignored --exact --nocapture --test-threads=1
```

### Ordering and correctness

The [gated regression](../src/tui/sweep/tests/refresh.rs) uses a smaller
version of the same tree. With root resolution still blocked it opens
Overview, browses, marks, unmarks, searches, inspects an entry and replays
the report. Repeated `W` presses leave the new mark in place. The runtime
submits zero new preparations and the removal call count stays at 661.
The original scan and the single automatic refresh each open the root once.

After release, the test verifies the latest search, cursor, scroll and mark.
It compares the installed totals and each path's kind, statistics and
allocation attribution with an independent single-worker scan. A separate
test stops a nested batch at each of eight possible points and compares
visibility and estimated statistics with the subsequent stable scan.
The gate establishes the order of events. Timeouts only bound test waits.

## Native Linux provider (LINUX.1a)

`platform::linux` on an ext4 Firecracker microVM (4 vCPUs, kernel 6.18,
Ubuntu 24.04), measured through the `examples/linux_scan` harness with the
same fixtures and `scripts/runone.py` method as above. The measured revision predates
Linux CLI dispatch. The full record, accounting checks and host
are in [the ext4 qualification](research/linux/ext4.md).

| Case | du -s | 1 worker | 4 workers | 8 workers | Peak RSS at 8 workers |
|---|---:|---:|---:|---:|---:|
| tree (224,693) | 0.544 s | 1.342 s | 0.430 s | **0.345 s** | 28.7 MB |
| wide (200,000) | 0.375 s | 0.351 s | 0.340 s | 0.354 s | 45.1 MB |
| deep (800) | 0.004 s | 0.026 s | 0.023 s | 0.025 s | ≤ 11.2 MB |
| hardlink (8,004) | 0.011 s | 0.012 s | 0.008 s | 0.008 s | ≤ 11.2 MB |
| sparse (200) | 0.002 s | 0.002 s | 0.003 s | 0.003 s | ≤ 11.2 MB |

* Per directory the provider makes one `openat2(O_PATH)`, one
  `statx(AT_EMPTY_PATH)` for kind, identity and mount ID, one `fstatfs`
  (automount check), one `openat2(".")`, one `getdents64` per 32 KiB of
  names and one `statx` per entry. There is no bulk attribute call on Linux.
  The figures above were measured with the earlier open sequence (`openat2`,
  `fstat`, `statx`): one call more per directory now, against one `statx`
  per entry.
* On tree, 8 workers are 3.9× faster than one and 1.6× faster than `du -s`.
  A single directory is listed by one worker, so wide does not scale.
* On Linux a child's `ru_maxrss` includes the peak of the process image it
  replaced at `exec`. Measurements therefore go through the small
  `runone.py` process, whose own 11.2 MB is the floor.
* The VM is shared: the `du -s` median on tree varied from 0.37 to 0.54 s
  between complete runs. The comparison with the APFS figures above is not
  like for like (other hardware, filesystem and kernel).

## Sweep and gdu

[`scripts/bench_gdu.py`](../scripts/bench_gdu.py) compares the Sweep CLI with
[gdu](https://github.com/dundee/gdu) v6.0.0 on macOS and Linux. It is opt-in:
builds, tests and CI never need gdu, and CI runs only the harness's
[controls](../scripts/test_bench_gdu.py), with stand-in tools and no timing
thresholds. The two platforms below are separate experiments on different
systems. Do not compare their times with each other.

### Reproducing the comparison

You need Python 3.11 or newer, the [pinned toolchain](../rust-toolchain.toml)
and a gdu binary for the machine's own architecture. Get gdu from its
[v6.0.0 release](https://github.com/dundee/gdu/releases/tag/v6.0.0) and check the
archive before extracting it:

| Archive | SHA-256 of the archive | SHA-256 of the binary |
|---|---|---|
| `gdu_darwin_arm64.tgz` | `7c149764a74b7d153a0d192109fa6d35162ccaaa517e5661816949ff1c1b1933` | `7fa9771dc823537c6629edbea8d311be09d468f2b03afe80a077bd0b7276a069` |
| `gdu_linux_arm64.tgz` | `27c15cf3a7c6d85076e948f02db914501302a91f41e57ea54a7627479900d217` | `265a02888c25092238a38598c5c90369ee5a434fc70fe2e6e81ea2e2d24b3197` |
| `gdu_linux_amd64.tgz` | `a65ac69f50eba435e3a095e1e83a6749e1c90674773c471887050bee9ea21e66` | not run here |

Then, on either system:

```sh
python3 scripts/bench_gdu.py --gdu PATH/TO/gdu --gdu-sha256 BINARY_SHA256
```

This builds Sweep and the fixtures' generator, runs both modes on all five
fixtures and writes `record.json`, `trials.tsv` and `summary.md` to a new
directory under `bench-out/`. A full run takes a few minutes. Close other work
first. `--smoke` checks the setup in seconds on tiny trees, and its figures are
not measurements. `--work DIR` puts the fixtures on another filesystem: on
Linux, choose one that is not tmpfs. `--cores N` caps both tools.

The harness creates its fixtures in a fresh directory and removes them. It has
no option to scan existing data. It refuses to start if gdu's digest or
architecture is wrong, or if `/etc/gdu.yaml` exists, because gdu always loads
that file.

### Commands and fixtures

Both tools get the same resolved root, a scrubbed environment and an empty home.

| Mode | Sweep | gdu |
|---|---|---|
| Full tree | `scan ROOT --json --no-progress --depth 100000 --top 0` | `--config-file /dev/null --no-cross --no-progress --output-file - ROOT` |
| Summary | `scan ROOT --json --no-progress --depth 0` | `--config-file /dev/null --no-cross --no-progress --non-interactive --no-color --no-prefix --summarize ROOT` |

`--no-cross` gives gdu the boundary Sweep has by default. The fixtures and sizes
are those of [Setup](#setup).

Each fixture and mode starts with one recorded warm-up per tool. Ten rounds
follow, and the tool that goes first alternates. [`runone.py`](../scripts/runone.py)
measures wall time, user+system CPU and peak RSS of the tool's process and any
children it waited for. The tables give medians of the ten timed runs.

### Which runs count

A time is reported only if every run of both tools, warm-ups included, agreed
with an independent `lstat` walk of the fixture:

* **Full tree** — the same paths and kinds, the same allocation for every file,
  the same unique allocated bytes, and no incomplete or error marks.
* **Summary** — the same unique allocated bytes. Sweep's entry counts are
  checked too. gdu's summary prints no counts, so its coverage rests on the
  total and on the full-tree check of the same fixture.
* **Both** — exit status 0, nothing on stderr, and an unchanged fixture
  afterwards.

The first run that fails makes the comparison **invalid**. The report then shows
the reason in place of the figures, `trials.tsv` keeps the rows, and the harness
exits 1. Fixtures left out with `--fixtures` are listed as skipped. Checking each
run matters because a gdu export that could not read a directory exits 0 and
prints nothing: only a `read_error` mark inside the JSON shows the gap.

### macOS results

| | |
|---|---|
| Hardware | Apple M2 Max (8 performance + 4 efficiency cores), 96 GiB, internal SSD, AC power |
| OS / filesystem | macOS 26.7.3, APFS |
| Sweep | commit `442d473`, `cargo build --locked --release`, rustc 1.100.1, 8 workers (default) |
| gdu | v6.0.0, official `darwin_arm64` build, `GOMAXPROCS` chosen by Go (default) |
| Conditions | 2026-12-22, warm cache, load average 3.1 before the run and 5.2 after. An unrelated low-priority process kept one core busy |

Full tree:

| Fixture (entries) | Tool | Wall median (ms) | min–max (ms) | CV | CPU (ms) | Peak RSS (MiB) | Output (bytes) |
|---|---|---:|---:|---:|---:|---:|---:|
| tree (224,694) | sweep | 1018.7 | 1002.5–1598.4 | 16% | 5960.2 | 37.6 | 181,855,541 |
| tree (224,694) | gdu | 1085.7 | 948.3–1302.7 | 12% | 11237.6 | 109.9 | 13,647,618 |
| wide (200,001) | sweep | 516.2 | 513.5–520.1 | 0% | 513.1 | 60.9 | 108,335,335 |
| wide (200,001) | gdu | 427.2 | 418.1–437.9 | 2% | 508.6 | 102.0 | 12,400,237 |
| deep (801) | sweep | 52.4 | 51.6–53.3 | 1% | 53.4 | 9.2 | 10,379,819 |
| deep (801) | gdu | 41.8 | 40.8–53.3 | 8% | 41.2 | 19.6 | 55,398 |
| hardlink (8,005) | sweep | 19.6 | 18.9–20.9 | 3% | 31.6 | 10.9 | 5,016,753 |
| hardlink (8,005) | gdu | 20.0 | 18.4–20.9 | 4% | 34.8 | 25.5 | 748,122 |
| sparse (201) | sweep | 5.8 | 5.6–6.3 | 4% | 4.9 | 8.3 | 110,430 |
| sparse (201) | gdu | 12.2 | 11.7–13.5 | 4% | 10.1 | 17.8 | 13,328 |

Summary:

| Fixture (entries) | Tool | Wall median (ms) | min–max (ms) | CV | CPU (ms) | Peak RSS (MiB) | Output (bytes) |
|---|---|---:|---:|---:|---:|---:|---:|
| tree (224,694) | sweep | 695.5 | 667.0–792.8 | 6% | 5521.2 | 37.6 | 1,727 |
| tree (224,694) | gdu | 1059.8 | 814.1–2030.5 | 28% | 11550.8 | 35.7 | 15 |
| wide (200,001) | sweep | 327.2 | 321.4–332.1 | 1% | 325.6 | 57.6 | 1,696 |
| wide (200,001) | gdu | 373.5 | 362.9–385.4 | 2% | 402.1 | 84.8 | 15 |
| deep (801) | sweep | 36.6 | 36.0–37.6 | 1% | 37.8 | 8.4 | 1,699 |
| deep (801) | gdu | 41.1 | 40.5–42.0 | 1% | 40.5 | 18.6 | 15 |
| hardlink (8,005) | sweep | 10.8 | 9.7–12.6 | 6% | 22.9 | 10.8 | 1,723 |
| hardlink (8,005) | gdu | 17.6 | 15.7–18.7 | 5% | 32.1 | 22.4 | 19 |
| sparse (201) | sweep | 5.8 | 5.7–6.1 | 2% | 4.9 | 8.2 | 1,691 |
| sparse (201) | gdu | 12.2 | 11.6–12.8 | 4% | 10.2 | 17.6 | 17 |

This is the first and only complete run of this build, and no Rust build ran beside
it. The machine was quieter than for the [first run](#change-since-the-first-run) but
not idle. That shows most in `tree`, the only fixture that keeps more than about two
cores busy: its CV reaches 28%. For the full tree, the ranges of the two tools overlap
on `tree` and `hardlink`, where Sweep was faster in 6 and 7 of 10 rounds. Treat both as
ties. They also touch on `deep`, because of one slow gdu run: gdu was faster in the other 9. An older Sweep build measured the `tree` summary scan at 0.51 s with a CV of 1%
([above](#scan-time-cpu-and-memory-median-of-5)), so these `tree` times include the cost
of a busy machine.

### Linux arm64 VM results

| | |
|---|---|
| Hardware | 4 virtual CPUs and 8 GiB on the Mac above, under Apple's Virtualization framework |
| OS / filesystem | Ubuntu 26.04.1 LTS, kernel 7.0.0-48, ext4 |
| Sweep | commit `442d473`, `cargo build --locked --release`, rustc 1.100.1, 4 workers (default) |
| gdu | v6.0.0, official `linux_arm64` build, `GOMAXPROCS` chosen by Go (default) |
| Conditions | 2026-12-22, warm cache, VM otherwise idle. The same unrelated process kept one core of the Mac busy |

Full tree:

| Fixture (entries) | Tool | Wall median (ms) | min–max (ms) | CV | CPU (ms) | Peak RSS (MiB) | Output (bytes) |
|---|---|---:|---:|---:|---:|---:|---:|
| tree (224,694) | sweep | 418.8 | 400.5–455.0 | 5% | 767.3 | 42.5 | 179,646,298 |
| tree (224,694) | gdu | 178.5 | 168.3–183.3 | 3% | 503.7 | 95.4 | 14,134,453 |
| wide (200,001) | sweep | 389.0 | 382.3–409.5 | 2% | 389.3 | 60.9 | 106,336,680 |
| wide (200,001) | gdu | 281.0 | 271.3–302.1 | 3% | 363.1 | 88.0 | 12,400,243 |
| deep (801) | sweep | 28.3 | 22.9–36.3 | 14% | 36.5 | 15.2 | 10,372,868 |
| deep (801) | gdu | 11.5 | 10.9–12.8 | 7% | 13.6 | 14.8 | 60,736 |
| hardlink (8,005) | sweep | 12.6 | 11.8–14.2 | 6% | 17.5 | 15.6 | 4,936,372 |
| hardlink (8,005) | gdu | 11.7 | 11.0–12.7 | 5% | 21.2 | 19.3 | 732,193 |
| sparse (201) | sweep | 1.7 | 1.5–2.1 | 12% | 2.1 | 14.6 | 108,473 |
| sparse (201) | gdu | 3.3 | 2.9–3.9 | 8% | 3.4 | 12.9 | 13,331 |

Summary:

| Fixture (entries) | Tool | Wall median (ms) | min–max (ms) | CV | CPU (ms) | Peak RSS (MiB) | Output (bytes) |
|---|---|---:|---:|---:|---:|---:|---:|
| tree (224,694) | sweep | 130.2 | 124.5–135.2 | 2% | 469.0 | 43.2 | 1,695 |
| tree (224,694) | gdu | 107.3 | 95.9–112.6 | 4% | 368.6 | 19.4 | 15 |
| wide (200,001) | sweep | 229.7 | 223.8–236.0 | 2% | 229.9 | 60.0 | 1,664 |
| wide (200,001) | gdu | 220.1 | 212.9–226.0 | 2% | 260.1 | 65.6 | 15 |
| deep (801) | sweep | 9.4 | 7.9–10.4 | 10% | 17.4 | 14.6 | 1,668 |
| deep (801) | gdu | 10.9 | 10.1–12.8 | 9% | 12.9 | 13.7 | 15 |
| hardlink (8,005) | sweep | 4.3 | 3.9–5.1 | 10% | 8.7 | 15.4 | 1,689 |
| hardlink (8,005) | gdu | 6.8 | 6.0–7.4 | 7% | 13.8 | 16.1 | 19 |
| sparse (201) | sweep | 1.6 | 1.3–1.7 | 7% | 1.8 | 14.5 | 1,657 |
| sparse (201) | gdu | 3.3 | 2.8–3.8 | 10% | 3.4 | 12.8 | 17 |

On Linux a child's peak RSS includes the process image it replaced, here 12.6 MiB,
so a smaller peak would be hidden. Every figure above is higher.

### Accounting agreement

All 440 runs, 220 per system with warm-ups, passed the checks above. On each
fixture, both tools in both modes reported exactly the reference's unique allocated
bytes:

| Fixture | Entries, root included | macOS, APFS (bytes) | Linux, ext4 (bytes) |
|---|---:|---:|---:|
| tree | 224,694 | 766,955,520 | 920,346,624 |
| wide | 200,001 | 819,200,000 | 823,738,368 |
| deep | 801 | 1,638,400 | 3,280,896 |
| hardlink | 8,005 | 24,576,000 | 24,743,936 |
| sparse | 201 | 819,200 | 823,296 |

The systems differ because ext4 allocates blocks for directories and APFS
reports none. This is agreement on synthetic trees with one filesystem, readable
directories and no clones. [Accounting](accounting.md) covers the harder cases.

### What explains the differences

* **Full-tree output is still Sweep's weaker mode.** On Linux gdu was 2.3× faster on
  `tree`, 2.5× on `deep` and 1.4× on `wide`. On macOS it was 1.2× faster on `wide` and
  1.3× on `deep`. `hardlink` is close on both systems, `tree` is a tie on macOS, and Sweep
  was about twice as fast on `sparse`. The two reports are not equal work. Sweep writes
  indented JSON with a full path and timestamps for every entry, 7–13× as many bytes
  as gdu's compact export, and over 170× on `deep`, where each path repeats up to
  400 levels. In a separate run with Sweep's `--timings`, writing the report took 316 of
  1,049 ms on `tree` on macOS and 282 of 418 ms on Linux.
* **The report no longer costs memory.** Sweep [streams it](#full-tree-json-report), so a
  full tree peaks about as low as a summary: 38 MiB on `tree` on macOS, against 110 MiB
  for gdu. Sweep's full-tree peak is lower than gdu's on every fixture on macOS, and on
  `tree`, `wide` and `hardlink` on Linux.
* **For summaries, Sweep leads on macOS and the tools are close on Linux.** Sweep was faster
  on all five fixtures on macOS, by 1.1–2.1×. On Linux it was faster on `hardlink`
  (1.6×), `sparse` (2.1×) and `deep` (1.2×, with overlapping ranges), while gdu was 1.2×
  faster on `tree` and 1.04× on `wide`, where the ranges overlap. The work differs here too:
  gdu keeps only totals in this mode, and Sweep always builds its full tree.
* **Handing over directories is no longer the main cost on Linux.** The coordinator now
  [polls briefly](#listing-hand-over) before it blocks. On `tree` with one worker,
  voluntary context switches fell from 74,008 to 75. With `--cores 1`, the `tree` summary
  took 309 ms against gdu's 324 ms, where it used to take 1,585 ms. That is not one core for
  Sweep: `--workers 1` leaves the coordinator on a thread of its own, and the scan
  used 602 ms of CPU against 328 ms.
* **What remains on Linux is only partly explained.** On a 28,086-entry tree, `strace`
  counted 65,558 file calls for Sweep and 51,654 for gdu: three more per directory. They
  are the second `openat2`, its `close` and the `fstatfs` behind the
  [identity and automount checks](architecture.md#identity-verified-reads-platformlinux).
  They were [measured](#listing-hand-over) at about 0.6 µs per directory, or some 23 ms of
  work on `tree` in all. Four workers share that, so it explains only part of the 23 ms
  between the two `tree` summaries. For the full tree, writing the report alone takes
  longer than the whole gap.
* **Small fixtures mostly measure process start-up.** On macOS gdu runs
  `/sbin/mount` when given `--no-cross`. Without that flag its median on
  `sparse` fell from 12.5 to 8.4 ms, still above Sweep's.

### Change since the first run

The first run measured Sweep `9b80440` on 2026-12-21 with the same gdu binary,
fixtures and machine. This table gives Sweep's median wall time divided by gdu's, before
and after. Below 1, Sweep is faster:

| Fixture | macOS, full tree | macOS, summary | Linux VM, full tree | Linux VM, summary |
|---|---:|---:|---:|---:|
| tree | 1.09 → 0.94 | 0.81 → 0.66 | 3.56 → 2.35 | 1.89 → 1.21 |
| wide | 1.48 → 1.21 | 0.87 → 0.88 | 1.90 → 1.38 | 1.08 → 1.04 |
| deep | 1.28 → 1.25 | 0.88 → 0.89 | 4.06 → 2.46 | 2.43 → 0.86 |
| hardlink | 1.24 → 0.98 | 0.61 → 0.61 | 1.73 → 1.08 | 0.70 → 0.63 |
| sparse | 0.49 → 0.48 | 0.50 → 0.48 | 0.57 → 0.53 | 0.47 → 0.48 |

gdu did not change, yet its own medians moved by −12% to +3% on macOS and
−6% to +6% in the VM. That is the drift between two runs on different days.
Use the ratios, not the times, to compare the two runs: the Mac was busier in the first
one, and the VM's kernel has been updated since. On `tree` on macOS the noise is too large
to say how much of the change is Sweep's.

Between the two builds, Sweep started to [stream the JSON report](#full-tree-json-report),
format its timestamps faster and [poll for listings on Linux](#listing-hand-over). This
comparison does not separate them. The linked sections measure two of them alone. The
full-tree peak on `tree` fell from 683 to 38 MiB on macOS and from 686 to 43 MiB on Linux.

### Limits of this comparison

* Each system was measured once per build. Repeat the run before relying on a small
  difference.
* Every run has a warm cache. Cold-cache times are not measured.
* The fixtures are synthetic. They isolate shapes and do not represent a
  developer's disk, so no single ratio describes either tool.
* The default concurrency settings are not equivalent. Sweep's `--workers` counts
  scanner threads. gdu's `--max-cores` sets Go's `GOMAXPROCS`, and gdu may run more
  directory walkers than that.
* The Linux figures come from a VM, not bare metal. x86-64 Linux has not
  been measured, although the harness supports it.
* These are command-line runs on an explicit root. They say nothing about how
  responsive either interactive interface is, nor about what each tool scans
  by default: `sweep scan` starts from known locations and gdu from the
  current directory.

The [raw measurements](research/gdu/README.md) hold every run of both builds, the exact
commands and the full environment records.

## Tree modification time

[Tree modified](cli.md#modification-age) costs one optional table per
snapshot. A reverse pass over the arena visits every node and child edge
once. A pass over the attached issues accounts for vanished names without
child nodes. The cost is linear in nodes plus issues. Each slot holds a
coverage tag and, where available, the winning node ID. Lookup is constant
time. The table holds no paths or copies of the scan. Details and report
output reconstruct each requested path. Serializing many long contributor
paths can therefore dominate the fold.

Explorer and Search build the table on the query worker when first needed,
then share it until a replacement scan or removal projection invalidates it.
Reversing order or changing a bound reuses the same evidence. A report
builds one table when either `--age-source tree` or `--sort tree-modified`
is requested. The pre-existing age visibility table costs another four
bytes per node only with active report bounds. It never shortens the fold.

For [#61](https://github.com/ziflex/sweep/issues/61), keep ordinary
`scan --depth 0` without age bounds or tree options eligible for a future
summary experiment. It pays no tree time pass or table today. An explicit
tree option at depth zero still reports the winner, path and coverage from
the entire subtree. Keep that case on the full snapshot until an alternative
can reproduce these, including ties, gaps, nested roots and age counts.
Traversal and scanner dispatch are unchanged.

### Release comparison

Measured on 2026-12-29 with Rust 1.100.1 and the release settings above,
against [e1e34f3e8604](https://github.com/ziflex/sweep/commit/e1e34f3e86049c38c40fc417bbf0774273e815f6).
Both systems used the same Apple M2 Max host. macOS 26.7.3 ran natively
on arm64. Linux 7.0.0-48-generic ran in the [Ubuntu arm64 VM](linux-vm.md)
with four virtual CPUs and 8 GiB. The fixtures use `ScanBuilder` in memory.
These are post-scan costs. Linux x86-64 and physical Linux hardware were
not measured.

Each cell is the median of 12 separate processes per case after one
discarded warm-up, rotating and reversing base, off and on. **Base** and
**off** use entry Modified and Entry bounds. **On** uses Tree modified and
Tree bounds. The cold column times the first table build on an installed
result. A dash means no build and zero retained table bytes. **Sort** runs
a name-mode Search over all nodes, newest first. **Filter** runs Search
with only `--newer-than 1d` and stable traversal order. **Listing** sorts
the wide directory's immediate children. Each warm measurement follows an
untimed run and checks the entire ordered result against it. **Depth 0**
builds and writes the root-only JSON report without bounds, after dropping
the interactive table. It includes a fresh fold on each Tree report. The
harness compares the output bytes against a warm-up and verifies the deep
winner. RSS is the child process high-water mark from `wait4`, including
fixture construction, query scratch space and validation.

| Host | Shape | Build | Cold (ms) | Sort (ms) | Filter (ms) | Listing (ms) | Depth 0 (µs) | Peak RSS (MiB) |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| macOS | Wide | Base | — | 3.074 | 1.635 | 2.505 | 3.19 | 39.92 |
| macOS | Wide | Off | — | 3.208 | 1.665 | 2.644 | 5.79 | 39.95 |
| macOS | Wide | On | 0.414 | 3.240 | 1.805 | 2.724 | 412.73 | 39.69 |
| macOS | Deep | Base | — | 1.332 | 1.252 | — | 3.48 | 27.95 |
| macOS | Deep | Off | — | 1.437 | 1.326 | — | 5.42 | 28.03 |
| macOS | Deep | On | 0.432 | 1.462 | 1.451 | — | 1100.69 | 28.39 |
| Linux | Wide | Base | — | 3.331 | 1.695 | 2.650 | 2.29 | 30.63 |
| Linux | Wide | Off | — | 3.485 | 1.759 | 2.741 | 2.21 | 31.03 |
| Linux | Wide | On | 0.472 | 3.726 | 1.980 | 2.860 | 445.00 | 31.00 |
| Linux | Deep | Base | — | 1.473 | 1.330 | — | 2.31 | 25.90 |
| Linux | Deep | Off | — | 1.477 | 1.352 | — | 2.35 | 25.89 |
| Linux | Deep | On | 0.522 | 1.523 | 1.440 | — | 1474.58 | 26.36 |

- **Wide** has a root, a directory and 100,000 files (100,002 nodes).
  The fixed cutoff selects 46,553 files. Tree also includes both ancestors.
  The table retains 800,016 bytes.
- **Deep** has a root and a 100,000-directory chain (100,001 nodes).
  Timestamps increase by 1 ns per level. Every node passes the filter.
  Entry sorting reverses the chain and Tree keeps preorder on ties.
  The table retains 800,008 bytes. The one emitted path to the deepest
  contributor expands the report from 1,299 to 201,469 bytes.

The table capacities above exclude the fixed shared header. They measure
retention directly. Fixture construction can set peak RSS before any
table is allocated. Entry-only warm times rose by up to about 8% in this
run, with no new whole-tree pass. The few-microsecond depth-zero control
varies with allocation and timing noise. None of these timings is a gate.

### Repeating the measurement

Build [the TUI harness](../benches/tui.rs) with
`cargo build --locked --release --bench tui --message-format=json`. Take the
`executable` for the `tui` bench from the compiler artifacts. Each invocation
of the binary prints one JSON record with nanoseconds, byte counts and
match counts.

```sh
for case in wide-entry wide-tree deep-entry deep-tree; do
    SWEEP_TREE_TIME="$case" "$bench" --bench
done
```

For the base build, use the base library and its original `benches/tui.rs`.
Copy the module declaration, `criterion_main!(run)`, `run` and the
[measurement module](../benches/tui/tree_time.rs) from this revision.
Remove just the `"tree"` arm in `measure` and the two `tree:` initializers
absent from the base types. Run only the two `entry` cases. Normal
`cargo test --locked --bench tui` exercises all four candidate cases on
smaller inputs.
