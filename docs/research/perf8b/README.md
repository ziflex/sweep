# PERF.8b · How much does a smaller rescan footprint cost?

**On the 404,001-entry Mac tree, a per-process allocator setting saved a
median 409 MiB at the tenth rescan for a median 16 ms of extra rescan time.**
The single spare buffer pair saved 337 MiB for about 2 ms. Both savings
held across all six orders. The timing changes went in both directions.

**Recommendation** — Keep the default behavior. Offer the allocator
setting as a scoped experiment for Mac users who repeatedly rescan large
unchanged trees. Avoid a portable spare buffer by default. It retained
more memory on the large tree on both Linux hosts, and even on the Mac it held more than
the allocator control.

For example, in a disposable fixture on macOS the command for the stock
release in arm B is

```sh
env MallocLargeCache=0 sweep explore --workers 2 ./sample
```

This launch setting applies to the individual process. The comparison
does not establish a stable platform contract or a general performance
guarantee. Production code, dependencies and CI remain unchanged.
The unknown scan behind [#143](https://github.com/ziflex/sweep/issues/143)
remains unattributed.

## Results

**Stock** uses the release build as shipped. **Setting** runs the same
binary with a platform-specific allocator control. **Reuse** runs the
separate prototype with the default allocator. For each tree and arm,
six fresh processes each completed ten unchanged rescans. Large has
404,001 entries and Long has 101,001. First is the initial scan. R1 and
R10 are the first and tenth rescans.

- **Memory in MiB** is the median across six processes at each checkpoint.
  Peak is the median of each process's highest sampled reading across the
  ten rescans. R10 − R1 is the median of within-process differences.
  The first replacement can use both generations even with reuse.
- **Timing in ms** is the median of the six per-process median rescan
  times. Each percentage compares a session median with stock in the same
  block, then reports the median and range of the six differences as
  percentages of stock. Positive means slower. Differences of column
  medians can give a different answer.
- Busy and idle key times are the nearest-rank 95th percentiles across
  the 60 downward and 60 upward cursor movements, respectively. Timing
  includes the terminal driver. The six blocks are the paired units.
  The 60 individual rescans share six processes.

### macOS arm64

| Tree | Arm | First | R1 | R10 | Peak | R10 − R1 |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Large | Stock | 83.27 | 119.35 | 451.80 | 453.92 | 332.46 |
| Large | Setting | 42.25 | 42.54 | 42.76 | 83.40 | 0.23 |
| Large | Reuse | 83.18 | 119.27 | 115.37 | 122.49 | -3.91 |
| Long | Stock | 39.59 | 58.67 | 227.28 | 227.28 | 168.63 |
| Long | Setting | 23.06 | 23.34 | 23.64 | 41.17 | 0.30 |
| Long | Reuse | 39.57 | 58.65 | 58.86 | 58.88 | 0.23 |

| Tree | Arm | Rescan | Paired time change (range) | Busy key p95 | Idle key p95 |
| --- | --- | ---: | ---: | ---: | ---: |
| Large | Stock | 1149.2 | Reference | 5.86 | 6.74 |
| Large | Setting | 1167.4 | +1.4% (−3.9% to +3.9%) | 8.11 | 9.75 |
| Large | Reuse | 1155.2 | +0.2% (−4.9% to +3.1%) | 6.91 | 9.35 |
| Long | Stock | 714.7 | Reference | 6.95 | 4.84 |
| Long | Setting | 560.2 | −8.7% (−54.3% to +7.3%) | 6.44 | 4.59 |
| Long | Reuse | 731.0 | −3.3% (−12.4% to +20.9%) | 6.60 | 4.88 |

The [Mac samples](macos.tsv) use physical footprint on two hosted Apple M1
virtual machines, one per layout, each with three virtual CPUs and 7 GiB on
macOS 26.7.3 (25G342). The two jobs reported identical executable hashes
for each corresponding build. Both used Rust 1.100.1.

- On large, the setting reduced R10 footprint by **384.50–430.89 MiB**
  across all pairs, with a median relative reduction of **90.5%**.
  Reuse saved **313.30–358.70 MiB** (median **74.8%**). Excluding R1
  changed the paired median time differences to +1.5% and +0.1%.
- All 360 downward movements registered while the rescan status was
  visible. The large-tree busy p95 moved from 5.86 ms to 8.11 ms with the
  setting. The largest idle p95 across the Mac trials was 9.75 ms.
  These are observations of a single navigation command per phase.
- On long, the setting saved a median 203.66 MiB at R10 and reuse saved
  168.38 MiB. Stock session medians ranged from 371 to 1,017 ms. The
  apparent time improvement is too variable to rely on.

### Did reuse actually happen?

Yes. The 36 prototype processes made 324 replacements from R2 through
R10. All 324 started with exactly the two published capacities from two
generations earlier. All 324 finished without capacity changes. The first
view and R1 always started with empty vectors and no spare capacity.

On the large Mac tree, the initial builder grew to 524,288 node slots
and 6,422,528 name bytes (50.125 MiB combined). It published 404,001
nodes and 4,040,049 name bytes (37.76 MiB). The long tree went from
23.25 to 18.59 MiB. Subsequent reuse avoids that growth and trimming.
It also holds storage for two generations between scans. This explains
why keeping a spare can raise the floor even while flattening the curve.

### Does the result transfer to Linux?

On the large tree, **all twelve Linux comparisons** showed higher R10 RSS
with reuse. The paired median increase was 32.81 MiB on Ubuntu and
34.53 MiB on Debian. Peak RSS still fell in the median. On Ubuntu, reuse
was faster in all six blocks on both trees. The fixed glibc control had
lower settled RSS than stock in all 24 Linux pairs.

The [Ubuntu repeat](linux-hosted.tsv) used a four-CPU GitHub runner with
Ubuntu 24.04, glibc 2.39, Linux 7.0.0-1020-azure and ext4. The initial
[Debian trials](linux-cloud.tsv) used Debian 13, glibc 2.41, Linux 6.18.64
and ext4 in a separate cloud workspace. Both used Rust 1.100.1. Timing
on the first Linux host varied widely, so the independent repeat is
reported separately. All Linux tables use RSS.

### Linux x86-64, Ubuntu hosted runner

| Tree | Arm | First | R1 | R10 | Peak | R10 − R1 |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Large | Stock | 49.58 | 63.32 | 72.41 | 113.83 | 9.06 |
| Large | Setting | 46.30 | 46.50 | 46.77 | 95.32 | 0.23 |
| Large | Reuse | 49.59 | 101.11 | 102.28 | 102.28 | 1.24 |
| Long | Stock | 27.04 | 29.74 | 49.12 | 68.93 | 19.39 |
| Long | Setting | 26.25 | 26.39 | 26.77 | 46.57 | 0.34 |
| Long | Reuse | 27.00 | 48.33 | 49.15 | 49.15 | 0.82 |

| Tree | Arm | Rescan | Paired time change (range) | Busy key p95 | Idle key p95 |
| --- | --- | ---: | ---: | ---: | ---: |
| Large | Stock | 401.4 | Reference | 2.74 | 1.74 |
| Large | Setting | 398.8 | −0.4% (−2.3% to +0.5%) | 2.73 | 1.55 |
| Large | Reuse | 386.6 | −2.7% (−6.6% to −1.6%) | 2.96 | 1.57 |
| Long | Stock | 116.7 | Reference | 2.69 | 1.48 |
| Long | Setting | 114.6 | −1.7% (−3.0% to −1.0%) | 2.82 | 1.44 |
| Long | Reuse | 113.7 | −3.3% (−4.9% to −2.4%) | 2.64 | 1.44 |

### Linux x86-64, Debian cloud workspace

| Tree | Arm | First | R1 | R10 | Peak | R10 − R1 |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Large | Stock | 48.45 | 65.31 | 75.71 | 110.49 | 10.41 |
| Large | Setting | 45.25 | 45.46 | 45.73 | 94.32 | 0.26 |
| Large | Reuse | 48.46 | 103.10 | 103.82 | 103.82 | 0.73 |
| Long | Stock | 25.86 | 28.65 | 37.83 | 62.08 | 9.16 |
| Long | Setting | 25.11 | 25.19 | 25.59 | 46.91 | 0.32 |
| Long | Reuse | 25.83 | 47.19 | 47.73 | 47.73 | 0.40 |

| Tree | Arm | Rescan | Paired time change (range) | Busy key p95 | Idle key p95 |
| --- | --- | ---: | ---: | ---: | ---: |
| Large | Stock | 861.1 | Reference | 15.69 | 9.64 |
| Large | Setting | 831.6 | −1.9% (−25.8% to +47.0%) | 13.69 | 11.98 |
| Large | Reuse | 695.6 | −19.7% (−34.4% to +22.1%) | 12.22 | 9.13 |
| Long | Stock | 288.3 | Reference | 15.01 | 12.31 |
| Long | Setting | 214.9 | −31.0% (−60.2% to +81.1%) | 10.60 | 14.22 |
| Long | Reuse | 223.3 | −20.0% (−64.7% to +72.1%) | 14.28 | 17.00 |

## What changed in the experiment

The [PERF.8a measurements](../perf8a/README.md) showed resident pages in
empty malloc regions. This experiment compares settling, the highest
sampled memory use **during** replacement, and the time to interact with
the same tree. There are three arms.

| Arm | Executable | Process setting |
| --- | --- | --- |
| A | Stock release | Default |
| B | Same file as A | macOS `MallocLargeCache=0` or Linux `MALLOC_MMAP_THRESHOLD_=131072` |
| C | Disposable release with [buffer reuse](reuse.patch) | Default |

B changes only the child environment before launch. The Mac and Linux
controls affect different allocator policies. The [earlier Mac study](../perf8a/README.md)
describes why the Mac switch cannot isolate a single mechanism.
The [Linux study](../perf8/README.md) explains the fixed glibc threshold.

### How the prototype works

Each engine gets one slot for a cleared pair of vectors, capped at **48 MiB
combined capacity**. That fits both fixtures after finalization. It is a
research limit, with no claim that it suits all trees. The engine passes
a weak return reference through the builder into the immutable result.
When the last owner drops a result, it can return both vectors. The
prototype skips interrupted or empty results, oversized pairs, a busy or
occupied slot and a missing owner. No thread waits for space. The next
builder takes the pair if available. Finalization still trims both vectors,
and new results get fresh identities.

The slot owns no result, path index, marks or live nodes. Clearing a vector
keeps its backing memory and does not erase its former bytes. A smaller
future scan may initially inherit capacity sized for an older tree.
The 48 MiB bound applies only to a spare pair, separate from live snapshots,
active builders, temporary arrays and allocator overhead.

The prototype records two capacities at each of three points per generation,
up to 32 generations per engine. The trace is emitted after the terminal is
restored, outside timed navigation. Node capacities count 88-byte records.
Name capacities are bytes. The first scan has no predecessor. At R1 the
first result is still displayed while the new one is built. R2 is the first
opportunity to take a spare in this sequence.

### Procedure

The [driver](run.py) uses the [PERF.8 fixture generator](../perf8/measure.py).
Each layout has 100 empty files per directory, plus one root. Large has
400,000 files with 10-byte basenames in 4,000 directories. Long has
100,000 files with 106-byte basenames in 1,000 directories. Each process
has an empty home and one explicit root, two scanner workers, a 140 × 24
pseudoterminal and no color theme. All sessions on a given host and layout
share an unchanged fixture.

After two untimed warm-ups (A and C, two rescans each), six blocks run
`ABC CBA BCA ACB CAB BAC`. Each arm occupies each position twice.
Every letter starts a new process and performs ten direct Explorer rescans.
All three arms share the same terminal workload.

1. On the first Explorer view, allow one second for settling.
2. Time `r` until the visible rescan status has appeared, disappeared and
   the normal Explorer footer has returned. This measures the terminal
   round trip including rendering and parsing. It excludes the settling
   interval. The status time is measured from `r` to sending `j`.
3. Send `j` when the busy status appears. Require the second directory's
   highlight, and record whether the busy status is still visible when
   that happens. After replacement settles for one second, record memory.
   Then time `k` until the original highlight returns.
4. After R10, mark one directory, search for `leaf`, require the full file
   count, accept the search results and quit cleanly. No removal is requested.

Polling uses a 5 ms timeout. Terminal output, parsing and scheduling affect
the actual interval, so brief peaks can be missed. The peak is the highest
sample from R1 through R10, including settling. The memory metric is
`ri_phys_footprint` from `proc_pid_rusage` on macOS and RSS from
`/proc/PID/statm` on Linux. The two metrics are not interchangeable.

## Verification and limits

The three campaigns cover **108 fresh measured processes, 1,080 rescans
and 1,188 memory checkpoints**, excluding warm-ups. Each of the 1,080
downward movements was visible before the busy indicator cleared. The
driver also verified all upward movements and final search counts.

- Each Mac passed three prototype lifecycle tests, 80 scanner tests and
  181 TUI tests. These include a blocked rescan with the old tree still
  usable, cancellation before and during traversal, stale generation
  rejection and selection reconciliation by path and identity.
- The [prototype tests](reuse.patch) hold a reader across replacements,
  verify return after the last owner drops, exercise busy and occupied
  slots, check capacity arithmetic, and rebuild ordered children, totals
  and fresh identities over eight generations.
- The Debian workspace passed the three prototype tests, 80 scanner tests,
  180 TUI tests, formatting, strict Clippy and the release build. Its full
  suite encountered four Unix socket fixture failures at bind time
  (`EPERM`). The full `cargo test --locked --all-targets --no-fail-fast`
  run on Ubuntu with the prototype applied passed, including those fixtures.

The paired ranges describe six blocks per tree on each host. They are
not confidence intervals. These short, warm, unchanged scans do not cover
long sessions, a large-to-small scope change, real user files, interactive
typing or other OS releases. Limit any launch-time experiment to the
affected workload. For an in-process change, the most useful remaining
check is how a large spare behaves when switching to a much smaller root.

## Reproduce the measurements

Use a disposable checkout and the pinned Rust toolchain. The two
[Apple silicon jobs](https://github.com/ziflex/sweep/actions/runs/52647885193)
ran one tree each. The [Ubuntu job](https://github.com/ziflex/sweep/actions/runs/52651703764)
repeats both layouts in sequence on a second Linux host. The measurement
branches preserve the [Mac workflow](https://github.com/ziflex/sweep/blob/2da4e97155d9ddbd013f795ff39c0b679d69dc45/.github/workflows/perf8b-samples.yml)
and [Linux workflow](https://github.com/ziflex/sweep/blob/1a3fadfb16a7be261898823ebfeb55187d936d51/.github/workflows/perf8b-linux.yml).
The study builds from [#147](https://github.com/ziflex/sweep/tree/ff8bf899c39436ef3fdd8901681cbd16b3c6f18e).
The published patch adds eleven blank lines to the patch used on the Mac
and the first Linux host. The Ubuntu run uses the published spacing.

The patch is inert in the repository. Apply it only in the disposable
checkout after copying stock. Allow at least 405,000 free inodes for the
large tree. The driver removes its own temporary fixtures between layouts.
Use a fresh Python environment with `pyte==0.8.2` and `wcwidth==0.9.6`.
The first Linux host used `wcwidth==0.9.5`.

```sh
set -eu
d=docs/research/perf8b
cargo build --release --locked
cp target/release/sweep target/release/stock
git apply --check "$d/reuse.patch"
git apply "$d/reuse.patch"
cargo build --release --locked
cp target/release/sweep target/release/reuse
python3 -B "$d/run.py" long > long.log
python3 -B "$d/run.py" large > large.log
cat long.log large.log | python3 -B "$d/analyze.py" --decode "$(python3 -c 'import sys; print(sys.platform)')" > replay.tsv
python3 -B "$d/analyze.py" replay.tsv
cargo test --locked --lib perf8b
cargo test --locked --test scanner --test tui
```

The [analysis script](analyze.py) accepts plain job logs in long then
large order. It checks record digests, trial order, checkpoint counts,
capacity limits and timing fields. Run it directly on the published
tables to regenerate the summaries without a build.

```sh
d=docs/research/perf8b
python3 -B "$d/analyze.py" "$d/macos.tsv" "$d/linux-cloud.tsv" "$d/linux-hosted.tsv"
```

Cycle 0 is the first view, with zeros for unused timings. Durations are
microseconds. `during` records whether the rescan status was visible at
the downward cursor response. `peak` and `settled` are the platform memory
metric in bytes. `rss` is settled resident size. The six capacity columns
give the pair on checkout, before shrinking, and on publication. Dashes
indicate a stock executable without a capacity trace.
