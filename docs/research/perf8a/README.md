# PERF.8a · Where did Sweep's rescan memory go?

**The growth on these Macs came primarily from empty large allocations
that still had resident pages.** In one process Sweep's physical footprint
rose by 750.16 MiB. The dirty pages that `vmmap` labeled
`MALLOC_LARGE (empty)` grew by about 750.3 MiB. At the same checkpoints
the native heap in use grew by 512 bytes and live Rust bytes were identical.

A second experiment changed only the child process's allocator setting.
**Growth over ten rescans fell by more than 99.7% in all four pairs.**
This finding supports allocator retention as the dominant cause of the
[PERF.8](../perf8/README.md) rescan pattern. The original 976.1 MB sample
in [#143](https://github.com/ziflex/sweep/issues/143) has unknown scope and
phase. We cannot attribute that particular reading or exclude smaller leaks.

Both [native observations](https://github.com/ziflex/sweep/actions/runs/52638472703)
and the [allocator comparison](https://github.com/ziflex/sweep/actions/runs/52638712479)
ran on hosted Apple silicon with macOS 26.7.3 (25G342), Rust 1.100.1,
`pyte` 0.8.2 and `wcwidth` 0.9.6. The study covers 14 fresh processes,
200 rescans, [228 checkpoints](samples.tsv) and [24 VM summaries](regions.tsv).
All deltas use the underlying byte counts unless marked as rounded by `vmmap`.

## Same executable, different allocator setting

Each row is one fresh session in Explorer. A is the default and B sets
`MallocLargeCache=0` only for Sweep. Values are **physical footprint in MiB**.
The last column measures growth within each process because even the first
view changes with the setting.

| Tree | Trial | First | R5 | R10 | R10 − first |
| --- | --- | ---: | ---: | ---: | ---: |
| Large | 1 · A | 83.17 | 267.00 | 313.89 | 230.72 |
| Large | 2 · B | 42.27 | 42.63 | 42.74 | 0.47 |
| Large | 3 · B | 42.14 | 42.53 | 42.63 | 0.48 |
| Large | 4 · A | 83.25 | 276.88 | 450.69 | 367.44 |
| Long | 1 · A | 39.45 | 133.99 | 227.41 | 187.95 |
| Long | 2 · B | 23.08 | 23.50 | 23.58 | 0.50 |
| Long | 3 · B | 23.09 | 23.53 | 23.59 | 0.50 |
| Long | 4 · A | 39.58 | 133.88 | 227.24 | 187.66 |

The **R10 footprint** was 271.16 and 408.06 MiB lower on large, 203.83
and 203.64 MiB lower on long. Those differences include the initial saving.
There are only two pairs per tree. Their spread describes these runs.
The control does not isolate caching from deferred reclamation or estimate
the performance cost of returning pages sooner.

## What remained after twenty rescans?

Each row is one separate session with default allocator settings. R5, R10
and R20 are settled Explorer views. Idle follows R20 by 30 seconds without
input. The maximum covers settled views only. All columns are in MiB.

| Tree and path | First | R5 | R10 | R20 | Idle | Maximum |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Large · release direct | 83.27 | 276.75 | 376.08 | 302.42 | 190.99 | 422.06 |
| Large · diagnostic direct | 83.39 | 277.11 | 411.00 | 346.58 | 346.58 | 453.94 |
| Large · diagnostic Review | 83.30 | 267.38 | 456.63 | 833.46 | 833.46 | 833.46 |
| Long · release direct | 39.53 | 133.81 | 227.36 | 328.66 | 224.83 | 328.66 |
| Long · diagnostic direct | 39.45 | 134.08 | 227.47 | 211.35 | 211.35 | 273.97 |
| Long · diagnostic Review | 40.16 | 134.08 | 209.85 | 180.55 | 180.55 | 234.75 |

- **Explorer alone reproduces the growth.** The release added 219.16 MiB
  on large and 289.13 MiB on long by R20. These work out to 10.96 and
  14.46 MiB per cycle on average, with irregular drops. The two paths
  include different timing and work. Their endpoints cannot quantify a
  separate cost for Review.
- **Idle sometimes helped.** The release shed 111.44 MiB on large and
  103.83 MiB on long during idle. All four diagnostics stayed flat during
  that window. The subsequent pressure call reported zero bytes in every
  diagnostic, and the footprints were unchanged two seconds later.
  We did not establish a plateau or a reliable way to force reclamation.
- **The live heap stayed small.** All 48 diagnostic readings per tree
  matched exactly. Large held 40,425,981 live Rust bytes (100.06 per
  entry), long held 20,031,981 (198.33 per entry). Native bytes in use
  spanned 40,832,192–40,833,920 on large and 20,430,496–20,439,904 on
  long. The release has no in-process instrumentation.

### Evidence from the same process

In the large Review process, the following region sizes are the rounded
`vmmap` readings in MiB. The last column counts empty large regions.
The table distinguishes virtual size from dirty pages.

| Checkpoint | Footprint | Large dirty | Empty large virtual | Empty large dirty | Empty count |
| --- | ---: | ---: | ---: | ---: | ---: |
| First | 83.30 | 37.8 | 50.3 | 37.3 | 7 |
| R5 | 267.38 | 37.8 | 251.2 | 222.6 | 42 |
| R10 | 456.63 | 37.8 | 460.1 | 411.5 | 72 |
| R20 | 833.46 | 37.8 | 871.6 | 787.6 | 130 |
| Idle | 833.46 | 37.8 | 871.6 | 787.6 | 130 |

In the large direct diagnostic at R20, `MALLOC_LARGE (empty)` held
109.7 MiB dirty and `MALLOC_REALLOC (empty)` another 191.1 MiB.
Together they grew by about 263.5 MiB against 263.19 MiB of footprint
growth. On long the corresponding empty regions grew by about 171.3 MiB
directly and 140.9 MiB via Review. The footprints grew by 171.89 and
140.39 MiB respectively.

The native allocator reported 57.77 MiB reserved at the first large view
and 61.77 MiB at R20 on both paths. Long stayed at 42.61 MiB. These
statistics cover a different set of reservations from the VM census.
They miss most of the growth visible in empty regions.

The same pattern runs in reverse. Between R16 and R17 in the large direct
diagnostic, footprint fell from 391.11 to 249.95 MiB. Tag 3 lost 171.70
MiB dirty and tag 6 gained 24.61 MiB. Native bytes in use fell by 80 and
live Rust bytes stayed constant. The tag census includes all regions with
each tag. Its raw counts differ from the tool's accounting and cannot
separate empty from occupied pages. Use `vmmap` for that distinction.

## Recommended next step

[PERF.8b](../perf8b/README.md) measures the latency of the allocator
control and a bounded reuse prototype on macOS and Linux.

Keep the shipping allocator and snapshot ownership unchanged. Benchmark
the cost of reducing large allocation churn before selecting a fix. Start
by tracing the sizes and lifetimes of the [node and name buffers](../../../src/storage/result.rs)
through finalization and replacement. Check whether a bounded reuse
prototype can match the footprint benefit without keeping a second tree
alive. Use the process setting only as an experimental comparison.

Repeat both orders with per-rescan timings, input latency, peak and settled
footprint on macOS and a Linux control. Check that the old view stays
usable while replacement runs, cancellation preserves it, and readers
release superseded generations. Verify ordering, totals and mark identity.
Use deterministic lifecycle tests and keep noisy footprint thresholds out
of unit tests.

## How to reproduce it

Both GitHub Actions jobs use the same [Sweep source](https://github.com/ziflex/sweep/tree/5d4d76f627c0f642b374e05926e9f50d2671a4c9)
and [PERF.8 fixtures](../perf8/measure.py). The research branches preserve the
[exact build and sampling commands](https://github.com/ziflex/sweep/blob/53ca0abb210efe20a4850afad4165eff9973334c/.github/workflows/perf8a-sample.yml)
and [comparison commands](https://github.com/ziflex/sweep/blob/184e048db9e1b959f13f0a8ac4fe530dfcb95d74/.github/workflows/perf8a-control.yml).
The comparison adds an optional child environment setting to the shared
driver. The native study leaves the environment at its default. Neither workflow is
part of the delivery branch.

Each session starts a fresh `sweep explore --workers 2` in a 140 × 24 PTY,
with a private home and one explicit root. The large tree contains 400,000
empty files with 10-byte names in 4,000 directories. The long tree has
100,000 empty files with 106-byte names in 1,000 directories. Both have
100 files per directory. Counts include the extra root. Each job reuses
the same disposable tree within a layout.

- **Direct** presses `r` in Explorer and requires the rescan status to
  appear and disappear. **Review** opens the empty plan with `7`, presses
  `r`, waits for “new scan installed” and returns with `2`. Both wait one
  second at the Explorer screen before sampling. After all measurements
  the driver marks a directory, searches for `leaf`, checks the full
  match count and quits. The fixture stays unchanged through all trials.
- [The main experiment](observe.py) samples the first view, each of 20
  completed rescans and another 30 seconds without input. The stock release
  runs directly in Explorer. A separate diagnostic binary covers both paths.
  The order on long is diagnostic direct, stock, diagnostic Review. On
  large it is stock, diagnostic Review, diagnostic direct.
- [The comparison](compare.py) uses the **same release executable** for
  four direct sessions per layout. Only trials 2 and 3 receive
  `MallocLargeCache=0` in the child environment. Trials 1 and 4 have the
  default environment. Each trial ends measurement at R10. Pair 1 with
  2 and 4 with 3 to reverse the order. There is no global setting change.

### What each reading means

The parent reads resident size and **physical footprint** in bytes with
`proc_pid_rusage`. Footprint is the primary metric. The diagnostic uses
the same PID for all of the following counters at a checkpoint.

1. A [Rust meter](meter.rs) wraps `System` with `stats_alloc` 0.1.10.
   Live bytes are the difference between requested and freed bytes.
   The wrapper includes the diagnostic's own Rust allocations.
2. [Native sampling](native.c) records `malloc_zone_statistics(NULL, …)`
   across zones, including bytes in use, reserved bytes and block count.
   `TASK_VM_INFO` gives another footprint reading. These counters overlap
   and must not be summed. Reserved bytes can include untouched space.
3. `mach_vm_region_recurse` groups top-level leaf regions by
   [VM tag](https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/osfmk/mach/vm_statistics.h).
   The census skips submaps and multiplies page counts by the host page
   size. Mapped size, resident bytes, dirty bytes and process footprint
   measure different things. The samples are sequential, so the process
   can change between readings.
4. At the first view, R5, R10, R20, idle and two seconds after relief the
   parent requests `vmmap -summary` and filters its output. The primary
   footprint precedes these probes. The second footprint follows them.
   The stock release gets only external process readings.

Only after the idle observation does the diagnostic request
`malloc_zone_pressure_relief(NULL, 0)` once. On this row the parent reads
the first footprint before the call and the native counters after it.
A zero return is inconclusive. Apple's published [xzone implementation](https://github.com/apple-oss-distributions/libmalloc/blob/c49dafa25f1efe8607701ae6014a663ad2ee437f/src/xzone_malloc/xzone_malloc.c#L7318)
uses a [fallback that returns zero](https://github.com/apple-oss-distributions/libmalloc/blob/c49dafa25f1efe8607701ae6014a663ad2ee437f/src/malloc_common.c#L161-L165).
Its [environment switch](https://github.com/apple-oss-distributions/libmalloc/blob/c49dafa25f1efe8607701ae6014a663ad2ee437f/src/xzone_malloc/xzone_malloc.c#L8489-L8506)
can change both caching and deferred reclamation across size classes.
This source explains the choice of controls. The exact implementation
on the runner is unverified.

### Check the evidence

From the checkout root, save the plain logs for the two linked jobs as
`native.log` and `control.log`, or capture the output of the commands
above in the same order. Each `PERF8A` line contains a digest and a
compressed aggregate record. The [decoder](decode.py) verifies the digest,
observation order and native requests. With `--table` it also requires both
complete sets of sessions and successful VM summaries.

```sh
d=docs/research/perf8a
cat native.log control.log | python3 "$d/decode.py" > observations.jsonl
cat native.log control.log | python3 "$d/decode.py" --table samples > samples.tsv
cat native.log control.log | python3 "$d/decode.py" --table regions > regions.tsv
cmp samples.tsv "$d/samples.tsv"
cmp regions.tsv "$d/regions.tsv"
```

In [samples.tsv](samples.tsv), a dash denotes an unmeasured or inapplicable
field. Trial numbers identify comparison sessions. Stage 0 is the first
view, `relief` is the call and `after` is the two-second follow-up. Sizes
are bytes. `footprint` and `end_footprint` bracket the probes, `physical`
comes from the child and `live` is the Rust counter. Tag 3 is
`VM_MEMORY_MALLOC_LARGE` and tag 6 is `VM_MEMORY_REALLOC`. The complete
JSON tag arrays hold region count, mapped, resident, dirty, swapped and
reusable bytes. [regions.tsv](regions.tsv) preserves the units and rounding
of the large and realloc rows from `vmmap`.
