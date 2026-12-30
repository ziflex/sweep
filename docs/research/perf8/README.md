# PERF.8 · What stays in memory after a rescan?

**Sweep's physical footprint grew from 83 to 824 MiB on a hosted Mac
after 20 rescans of the same 404,001 entries.** In a separate instrumented
session on that tree, the Rust allocator reported exactly 40,425,928 live
bytes at the first view and after every rescan. The footprint in that
process still reached 608 MiB. Investigate native memory retention on macOS
before rewriting how Sweep stores scan results.

[Issue #143](https://github.com/ziflex/sweep/issues/143) started with a
976.1 MB Activity Monitor reading. The original build, entry count, tree
shape and scan phase are unknown. We reproduced substantial growth under
controlled conditions. We cannot identify the cause of that individual
reading. All production code, dependencies and CI on the proposed branch
remain unchanged.

## Apple silicon release measurements

The large tree has 400,000 empty files split across 4,000 directories.
The medium tree has 100,000 files in 1,000 directories. Long uses the
medium layout with 106-byte names instead of 10. Wide puts 100,000 files
in a single directory. See the Linux table for all counts.

The [hosted run](https://github.com/ziflex/sweep/actions/runs/52630495459)
used macOS 26.7.3 (25G342), arm64, Rust 1.100.1 and the same release
sources. The research branch adds the sampling harness and a
branch-specific workflow. It is separate from the product PR. We used
`proc_pid_rusage` to sample `ri_phys_footprint` and `ri_resident_size`
separately. These are [the per-trial samples](macos.tsv). Session and
one-shot RSS peaks come from `wait4`. They are separate from the figures
below.

Median **physical footprint**, MiB, three fresh sessions per fixture.
The final column is the median of each trial's highest sampled physical
footprint during the five rescans. Sampling can miss brief peaks.

| Tree | First view | R1 | R2 | R3 | R4 | R5 | R5 range | Rescan peak |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Small | 5.61 | 7.74 | 8.16 | 8.33 | 8.38 | 8.77 | 8.44–9.16 | 8.77 |
| Medium | 18.80 | 29.53 | 31.11 | 31.47 | 31.56 | 31.58 | 31.41–32.33 | 31.58 |
| Large | 83.05 | 119.20 | 158.63 | 198.02 | 237.41 | 276.66 | 229.06–276.95 | 276.66 |
| Wide | 31.63 | 52.19 | 62.47 | 71.64 | 80.88 | 90.08 | 89.94–90.14 | 90.10 |
| Deep | 20.47 | 34.83 | 36.58 | 36.67 | 36.86 | 36.89 | 36.75–38.17 | 36.89 |
| Long | 39.47 | 58.50 | 77.19 | 96.08 | 115.17 | 133.85 | 133.80–133.86 | 133.85 |

On medium and deep, most growth happened during the first two rescans.
Large, wide and long continued growing through the fifth median reading.
The long fixture is particularly informative. Increasing the basename
length by 96 bytes changed the increase from 12.78 MiB to 94.38 MiB across five cycles.
At the fifth reading the three long trials were within 0.07 MiB of one
another. Large showed more variation, including one drop at the fifth cycle.

### Twenty rescans on the Mac

Each row represents **one fresh session**. The instrumented executable
records both the live Rust heap and the footprint of that same process.
All five runs used the same screen gates. Footprints are in MiB.

| Build and tree | First | R5 | R10 | R15 | R20 | Live Rust bytes at each of 21 checkpoints |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Release, large | 83.16 | 276.72 | 409.14 | 631.82 | 823.82 | Unmeasured |
| Diagnostic, large | 83.30 | 277.05 | 447.60 | 429.06 | 453.05 | 40,425,928 |
| Release, long | 39.33 | 133.44 | 227.38 | 320.67 | 413.94 | Unmeasured |
| Diagnostic, long | 39.55 | 134.02 | 227.35 | 320.63 | 368.27 | 20,031,928 |
| Diagnostic, wide | 31.74 | 89.20 | 135.19 | 181.10 | 199.50 | 10,234,318 |

The stock large process added 740.66 MiB overall, averaging 37.03 MiB
per rescan. Its footprint fell during cycle 8 and then rose again.
The diagnostic large process fell from 607.75 to 453.05 MiB between
cycles 19 and 20. These drops and the stable Rust counts argue against
one more live Rust scan tree per generation. The counters cannot tell
whether freed pages remained in malloc zones, another native allocation
grew or a mapping stayed resident. They cannot rule out smaller leaks or
show where the footprint eventually stabilizes. Comparing the two builds
also cannot isolate the effect of instrumentation from run variation.

The [extended run](https://github.com/ziflex/sweep/actions/runs/52632490207)
uses `--cycles 20 --trials 1` with the stock release on large and long.
It also runs a separate diagnostic executable on long, large and wide
with the same cycle and trial counts. See the
[exact Mac build commands](https://github.com/ziflex/sweep/blob/891e0b0c95f5d546ce35a9491e895a60580ce9e8/.github/workflows/perf8-sample.yml).

## Recommended next experiment

[PERF.8a](../perf8a/README.md) follows up on this recommendation with
native heap and VM measurements and a paired release comparison.

Start on macOS with the large and long fixtures. Record native heap bytes
in use and allocated, VM region sizes and physical footprint for the same
PID after each install. Capture `vmmap -summary` and allocator statistics
at the first view, R5, R10, R20 and after an idle window. Repeat directly
from Explorer to remove Review preparation. Compare active allocations,
dirty pages and mapped regions before and after a spontaneous drop.

The large release run leaves roughly 741 MiB of growth to explain. Treat
that as an upper bound on the observed opportunity. Estimate recoverable
bytes only after attributing them to a region. A successful follow-up
should reduce the growth across repeated runs without slowing interaction
or sacrificing the current result during replacement. Keep the production
allocator and snapshot semantics unchanged during attribution.

## Linux release measurements

Three fresh processes per mode and shape. All table values are medians. Memory is in MiB except where
specified. Columns R1–R5 show median RSS back in Explorer after each
unchanged rescan. Session peak includes Review, all rescans, marking and
search. Result bytes per entry cover the scanner's retained result only.

| Tree | Files | Dirs incl. root | Result B/entry | Scan peak | First view | R1 | R2 | R3 | R4 | R5 | Session peak (range) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Small | 10,000 | 101 | 99.1 | 5.43 | 6.82 | 7.50 | 7.99 | 8.00 | 8.01 | 8.02 | 8.65 (8.57–8.85) |
| Medium | 100,000 | 1,001 | 99.0 | 16.59 | 16.44 | 19.77 | 23.16 | 24.13 | 24.30 | 25.16 | 32.98 (32.43–34.27) |
| Large | 400,000 | 4,001 | 99.0 | 53.16 | 48.32 | 62.17 | 69.27 | 69.49 | 69.34 | 54.26 | 106.43 (102.75–107.01) |
| Wide | 100,000 | 2 | 98.0 | 25.92 | 19.06 | 39.42 | 68.42 | 71.15 | 71.43 | 72.45 | 74.44 (73.43–75.34) |
| Deep | 100,000 | 17,001 | 112.7 | 19.00 | 21.41 | 25.48 | 30.73 | 32.03 | 33.59 | 33.76 | 42.99 (42.86–44.33) |
| Long | 100,000 | 1,001 | 194.1 | 25.53 | 25.77 | 28.40 | 33.50 | 42.11 | 47.91 | 43.74 | 61.59 (57.30–67.43) |

The ordinary fixtures put 100 empty files with 10-byte names in each
directory. Wide concentrates all files in one directory. Deep inserts 16
intermediate directories in each branch. Long adds 96 bytes per filename.
The startup controls at first terminal output used 4.49–4.93 MiB.
The large fixture's fifth result ranged from 54.07 to 66.86 MiB across
three trials. RSS can fall or plateau as well as rise.

## Which allocations matter?

1. **The tree dominates live bytes.** At 404,001 entries, the scan result
   reports 40,008,578 bytes, including 35,552,088 for nodes (88 bytes each).
   A separate instrumented session held 40,912,907 live bytes in Explorer.
   Adding 96 bytes to 100,000 basenames raised both the scan result and
   the settled live heap by exactly 9,600,000 bytes. Extra directories also
   carry statistics and mount metadata.
2. **Rescans have real temporary costs.** The [explorer](../../../src/tui/app.rs)
   keeps the previous result available while constructing the replacement.
   The [scanner pool](../../../src/scanner/pool.rs) collects a directory's
   batches into one [Listing](../../../src/platform/mod.rs) before delivery.
   Each raw record is 96 bytes on this build, plus names and spare capacity.
   [Finalization](../../../src/storage/result.rs) also builds traversal order
   and identity vectors. In a separate sampled run, medium reached 16.40 MiB
   live initially and 26.09 MiB during replacement. Wide reached 38.60 MiB
   during replacement. These peaks include multiple allocations.
3. **Settled Rust heap was stable.** For all six diagnostic trees the
   first and every post-rescan Explorer sample agreed byte for byte. The
   20-cycle Review controls confirmed this for medium (10,550,843 bytes) and wide
   (10,231,017). A single folder mark added 144 bytes. Searching every file
   added 4 bytes per match plus 8 bytes in the results view, consistent with
   the [query rows](../../../src/tui/query.rs) holding 32-bit IDs. This
   observation covers one search and one mark. It cannot exclude retention
   in other workflows.
4. **Allocator policy changes RSS.** Three fresh wide runs with only the
   explorer's glibc `MALLOC_MMAP_THRESHOLD_=131072` fixed had a fifth-view
   median of 15.21 MiB (15.20–15.22), down 57.24 MiB from 72.45 (71.45–73.36).
   Median session peak fell from 74.44 to 36.75 MiB. The
   [glibc setting](https://sourceware.org/glibc/manual/latest/html_node/Memory-Allocation-Tunables.html)
   disables dynamic adjustment of the mapping threshold. This supports an
   allocator retention explanation on Linux. The experiment did not
   isolate each allocation site or evaluate throughput costs. Leave the
   production allocator unchanged.

### Does opening Review matter?

A separate control pressed `r` directly in Explorer. Each cycle required
the rescan status to appear and disappear. In the stock release after
20 cycles, medium went from 16.42 to 26.46 MiB RSS and wide from 19.14
to 79.35 MiB. The wide-directory effect also occurs without Review.

With the diagnostic build, the 300 ms reading differed from baseline on
wide cycle 9 (+13,994,670 bytes) and medium cycle 18 (−480 bytes). Both
returned to baseline on the next cycle. Repeating with a one-second
observation window gave identical live bytes at all 20 checkpoints on
each tree. The direct runs used a longer absolute fixture path than the
primary series. Compare changes within each session.

## Can a rescan approach a gigabyte?

Yes, with a deliberately extreme layout. Each row is one Linux run in a
single leaf directory, with the same two-worker setup. All sizes are MiB.

| Files | Name bytes | Scan peak | First view | Session peak | Back in Explorer |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 800,000 | 106 | 324.48 | 165.80 | 582.02 | 280.35 after 6 rescans |
| 1,000,000 | 210 | 603.04 | 304.27 | 987.49 | 412.08 after 5 rescans |

The million-file result itself occupied 298,001,017 bytes. The old result,
new result and full directory listing can overlap. The peak shows that
the magnitude is plausible on Linux. We cannot infer the original Mac's
directory layout or explain its Activity Monitor value from this test.

## Secondary experiment on wide directories

Profile the lifetime of wide directory listings separately.
At 100,000 files with 10-byte basenames, the raw entries and names alone
require at least 10.1 MiB before spare capacity. First measure listing
capacity, destination arena capacity and their overlap at handoff.
A prototype that avoids one full copy of the names could save about
0.95 MiB on that tree and 80.9 MiB on the 800,000-file case while both
buffers coexist. These estimates describe simultaneous buffers. The effect on
session peak remains unknown. Check whether handoff actually sets the high-water mark.

Replay the wide, medium and long cases in alternating order. Require
identical ordering, identities, totals, diagnostics, mark reconciliation,
cancellation and stale-generation rejection. Check scan time, interaction
latency and peak memory together. Add a deterministic lifecycle test
that releases old generations once readers finish. Keep noisy RSS
thresholds out of unit tests. A global allocator change is premature.

## What the numbers cover

The [Linux](linux.tsv) and [Mac](macos.tsv) samples are in bytes. Each row identifies the series, tree,
trial and metric. `scan_peak` and `session_peak` are RSS, and `result_heap` is
the scan result's reported capacity, even on a row that also contains live heap
measurements. The metric column applies from `start` through `results`. Comma
lists follow rescan order. A dash means unmeasured. Compare like columns within
one series. Subtracting samples from separate processes does not give an exact
allocator overhead.

- Used the [release source](https://github.com/ziflex/sweep/tree/5d4d76f627c0f642b374e05926e9f50d2671a4c9)
  on Debian 13 x86-64, Linux 6.18.64, ext4, glibc 2.41, Rust 1.100.1.
  Verified the archive tree against Git. Two workers, one explicit directory,
  empty private home, no probes. Some independent campaigns ran concurrently.
  No timing conclusions or cold-cache claims.
- Each primary trial starts a fresh `scan --depth 0 --timings --no-progress`,
  checks completeness and entry count, then starts a fresh `explore` on
  the same fixture. [A small launcher](peak.c) keeps the Python parent's
  memory out of the one-shot high-water mark. The result breakdown comes
  from [ScanResult::memory_usage](../../../src/storage/result.rs).
- The [PTY driver](measure.py) uses 140 × 24 cells. It waits for Explorer,
  opens read-only Review, waits for the empty plan, sends `r`, requires
  “new scan installed” and returns to Explorer. The prior message disappears
  between cycles. This path includes Review preparation and invalidation.
  It leaves the fixture unchanged. Finally it marks one directory, searches
  for `leaf`, checks the full match count, accepts the results and quits.
  No cleanup command runs.
- On Linux, sample resident pages from `/proc/PID/statm` with a 5 ms poll
  timeout and read `VmHWM` before quit. Sampling and screen parsing can miss
  spikes. Kernel RSS counters can differ slightly. A settled reading here
  means 300 ms after the expected screen appears, with 80 ms for intermediate
  Review and search prompt gates. This is a fixed observation window.
  The separate startup series samples at the first terminal output.
- A separate build wraps Rust's system allocator with `stats_alloc` 0.1.10.
  The [meter](stats.rs) samples requested minus freed bytes every 5 ms.
  These counters exclude non-Rust allocations and allocator slack. Reads
  during concurrent work can straddle updates. Use the settled comparisons
  for retention and treat the sampled peaks as approximate.

## Replay

Use a disposable checkout at the measured revision with this research
directory copied in, Rust 1.100.1, a C compiler and Python 3.12. Use a
fresh virtual environment. The largest default fixture needs about 405,000
free inodes. Run the optional large cases separately with ample space.
The driver creates and removes only its own temporary fixture directories.

```sh
d=docs/research/perf8
python3 -m pip install pyte==0.8.2 wcwidth==0.9.5
cargo build --locked --release
cc -Wall -Wextra -o target/perf8-peak "$d/peak.c"
python3 "$d/measure.py" > main.jsonl
python3 "$d/measure.py" --trials 1 --cycles 1 small medium wide > startup.jsonl
python3 "$d/measure.py" --trials 1 --cycles 20 medium > repeat.jsonl
python3 "$d/measure.py" --direct --cycles 20 --trials 1 wide medium > direct.jsonl
python3 "$d/measure.py" --fixed wide > fixed.jsonl
python3 "$d/measure.py" --trials 1 --cycles 6 stress > stress.jsonl
python3 "$d/measure.py" --trials 1 extreme > extreme.jsonl
```

The optional Linux diagnostic uses the same release library. Run in Bash
with the default Cargo target layout of the pinned toolchain. This creates
a separate executable under `target/` and leaves the shipping allocator,
dependency manifest and lockfile alone.

```bash
set -eu
d=docs/research/perf8
out=$(mktemp -d target/perf8.XXXXXX)
curl -fsSL https://static.crates.io/crates/stats_alloc/stats_alloc-0.1.10.crate -o "$out/stats.crate"
echo "5c0e04424e733e69714ca1bbb9204c1a57f09f5493439520f9f68c132ad25eec  $out/stats.crate" | sha256sum -c -
tar xf "$out/stats.crate" -C "$out"
rustc --crate-type=rlib --crate-name=stats_alloc -O -C embed-bitcode=yes \
    "$out/stats_alloc-0.1.10/src/lib.rs" -o "$out/libstats_alloc.rlib"
sed '/^fn main() -> ExitCode {/a\    meter();' src/main.rs > "$out/perf8diag.rs"
cat "$d/stats.rs" >> "$out/perf8diag.rs"
paths=()
for dir in target/release/build/*/*/out; do paths+=(-L "dependency=$dir"); done
CARGO_PKG_VERSION=0.2.0 SWEEP_BUILD_COMMIT=diagnostic SWEEP_BUILD_DATE=unknown \
    SWEEP_BUILD_RUSTC=1.100.1 rustc --edition 2024 -O -C codegen-units=1 -C lto=thin \
    --extern stats_alloc="$out/libstats_alloc.rlib" --extern sweep=target/release/libsweep.rlib \
    "${paths[@]}" "$out/perf8diag.rs" -o "$out/perf8diag"
run_meter() { python3 "$d/measure.py" --binary "$out/perf8diag" --diagnostic --trials 1 "$@"; }
run_meter > live.jsonl
run_meter --cycles 20 wide medium > live20.jsonl
run_meter --direct --cycles 20 wide medium > directlive.jsonl
run_meter --direct --settle 1 --cycles 20 wide medium > confirm.jsonl
run_meter wide medium > peaks.jsonl
```

The published driver includes the later startup and live peak observations.
The original series have dashes where those fields were not yet collected. The hosted Mac used wcwidth 0.9.6.
