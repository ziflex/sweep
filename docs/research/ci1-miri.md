# CI.1 · Portable Miri measurements

The single-job gate reduced interpreter time by **45.5%** and selected
**15 more tests**. The largest savings came from eliminating repeated searches
through embedded documentation, exercising the first real cancellation
checkpoint with fewer nodes and avoiding repeated registry validation in
policy fixtures. [How to run and maintain the gate](../miri.md).

## Paired results

| Measurement | Main | CI.1 | Change |
|---|---:|---:|---:|
| Selected / passed | 279 / 279 | 294 / 294 | +15 |
| Interpreter suite, s | 5,361.56 | 2,922.12 | −45.5% |
| Sum of individual interpreter timings, s | 5,320.85 | 2,879.39 | −45.9% |
| Host time between suite start and finish, s | 3,066.37 | 1,390.85 | −54.6% |
| Qualification wall time, s | 3,086.71 | 1,412.03 | −54.3% |
| Aggregate execution, single local runner, min | 51.45 | 23.53 | −27.91 |
| Warm sysroot setup, s | 0.105 | 0.099 | −0.006 |
| Cargo test-profile compilation, s | 6.76 | 6.48 | −0.28 |
| Interpreter launch through discovery, s | — | 9.75 | +9.75 |
| Execution launch through suite start, s | 13.23 | 4.27 | −8.96 |
| Remaining process and wrapper overhead, s | 0.24 | 0.58 | +0.34 |

One complete run per revision on macOS 26.7.3 arm64, Linux
`x86_64-unknown-linux-gnu` target, rustc 1.102.0-nightly and Miri
`d25cb07212941b71917f49611ea55e2472ac2f40`. Both used the same installed
toolchain, cached sysroot and dependencies, fresh Cargo target directories,
locked offline builds, incremental compilation off and default Miri checks,
isolation and scheduling. No installation or queue time was charged locally.
The runs were sequential. Focused probes and native checks overlapped parts
of the baseline, so host load and scheduling can affect wall time. The paired
interpreter result is the primary comparison.

Libtest measured each test body with `--report-time`. The suite clock includes
harness and scheduling work (40.71 and 42.73 seconds beyond the sums).
These are interpreted clock readings. Host monotonic measurements span setup
through successful process exit, including discovery on CI.1. Launch covers
Cargo's unit-test launch message through discovery completion or suite start,
including filter processing. Compilation uses Cargo's reported durations, two
invocations on CI.1. Polling, OS scheduling and wrapper time cannot be
individually isolated in this measurement. Aggregate local time counts one
occupied runner, excluding exploratory probes, native jobs and waiting in a
queue. It is not a GitHub billing figure.

The [main job](https://github.com/ziflex/sweep/actions/runs/48900955954/job/150391556713)
on Linux used nightly `e25a27c33`. Its 279 IDs matched exactly. It reported
5,350.41 interpreter seconds, 13.98 seconds building the sysroot and 16.72
seconds compiling tests. About 4,561 seconds of runner wall time elapsed
between suite messages. Hosted setup, provisioning and machine speed differ.
The PR records the independent hosted result. No individual cost below is
derived from adjacent log timestamps.

## Coverage decisions

The [inventory](../../scripts/miri.txt) maps each exact module and test ID
to its invariant and family. [Per-test measurements](ci1-miri.tsv) are frozen
observations, never input to CI. A dash indicates no execution in that run.
The original 348 Linux library tests remain in ordinary CI, alongside the new
fixture. The baseline selected 279, with no match for the explorer's
`tui::locate::` re-export. Eight location tests actually live in storage.

* **A.** Retain the parser's slice and offset controls, compact representations,
  complete sparse index fixture, all 24 root permutations, cross-tree oracle,
  scan and plan binding, cancellation at every planner poll, Review and the full
  portable live-evidence matrices. The largest remaining families are live
  replay, unit resolution and classification context. Dropping those cases to
  reach 50% would remove distinct evidence combinations, ordering and
  cancellation points. Parallelism would leave aggregate interpreted work.
* **B.** Both cancellation fixtures invoke the same production classifier,
  summary and unclassified-location functions. The original remains mandatory
  natively. The reduced fixture uses 4,094 empty directories and two with
  files. Including the root, the walk processes 4,095 entries before popping
  its first pending directory. Both fixtures assert immediate classifier
  cancellation, successful classification through at least 4,096 directories,
  cancellation on exactly visit 4,096 with entries outstanding, and both
  consumers returning cancellation errors. A tiny tree would miss this poll.
  Independent focused costs were 519.83 and 248.81 interpreter seconds.
* **B.** The B18 mount matrix and C7–C13 competing views reuse one assessor per
  immutable scan. The six mount variations, no-mount control, stoppable and
  ordinary calls, every path and all six competing-view cases remain. Before
  fixture reuse these took 257.21 seconds in isolation. With per-scan reuse
  they took 58.89. The policy test helper also clones a validated immutable
  built-in template, giving each caller its own lookup vector. A fresh
  constructor is compared against the copy for **every** binding, including
  unbound rules. Invalid and custom tables still go through the real constructor.
  No scan or assessment is cached.
* **C.** Four documentation tests search Markdown for published identifiers,
  sources and row fields. Three vocabulary tests search static descriptions
  for prohibited words. Their unique assertions concern text consistency.
  Typed descriptors, registry binding, malformed tables, versions and bitsets
  remain under Miri. A4 scans derived Debug output for lifecycle descriptions
  and forbidden terms. Its complete rich scan, built-in registry, Claude
  release and per-node assessments also run in
  `metamorphic_unrelated_trees_and_root_order_change_nothing`.
  The native gate checks every one of these eight passes.
* Of the 69 previously unselected tests, 23 now run under Miri. They cover
  query indexing and worker ownership, pipe-backed restoration, configuration
  parsing and simulated parallel probes. The 20 query and restoration tests
  also passed with seed 42. The other 46 retain explicit ordinary or platform
  rationales. Native coverage includes all 349 IDs. Darwin-only library tests
  and native integrations remain outside Linux discovery.

## Alternatives

| Approach | Work and wall-time implications | Coverage and maintenance |
|---|---|---|
| Unchanged filters | 5,320.85 s of test bodies | Substring selection misses new modules and accepts stale filters. |
| Fixture changes alone | About 4,594 s of bodies using the paired deltas for retained cases and the replacement | Preserves control paths but still interprets document and vocabulary inventories. |
| Exact selection alone | About 3,606 s of bodies retaining the full cancellation case, removing C and adding 23 tests | Checks membership and improves diagnosis but repeats fixture setup. |
| Two disjoint Linux shards | Greedy longest-first assignment models 2,660.42 s per side on main, 1,439.70 s on CI.1 | Assumes immediate parallel scheduling. Both slots occupied, duplicate setup, aggregate failure handling required. |
| Exact selection and fixture changes | Measured 2,879.39 s of bodies, one runner | One required result with a failing ID or discovery difference. No shard bookkeeping. |

Estimates exclude harness overhead. Selection alone subtracts 1,725.38 s of C
tests and adds 10.98 s of new coverage. Fixture changes alone apply the other
measured differences, including normal timing variation. Shard values model
interpreted work, not observed wall time. Assign each ID once to the lighter
bin in descending time order. This does not reduce total work and can delay
other jobs under a two-task limit. No shards were introduced.

## Family measurements

Each row sums the named family's individual interpreter seconds. Counts cover
passed tests only. All cases use portable library code under Linux. Scan and
policy cases use in-memory fixtures, qualification uses injected observations,
and worker and restoration cases use channels, threads or pipes.

| Family | Fixture and work | Before n | Before s | After n | After s |
|---|---|---:|---:|---:|---:|
| `representation` | Sentinel and enum tables, round trips over each variant | 3 | 0.132 | 3 | 0.132 |
| `rule-table` | Enumerate rules, anchors, types and unique IDs | 3 | 3.619 | 3 | 3.633 |
| `rule-docs` | Two rule-table passes over 111,599 bytes of Markdown | 2 | 1490.111 | 0 | — |
| `vocabulary` | Nested forbidden-word searches over rules, enums and policies | 3 | 30.273 | 0 | — |
| `context` | Nested trees and aliases, including all 24 four-root permutations | 25 | 328.951 | 25 | 329.095 |
| `evidence` | Small synthetic layouts, missing metadata and wrong-kind controls | 33 | 159.813 | 33 | 159.772 |
| `identity` | Repeated builds, cloned handles and per-node lookups | 10 | 123.308 | 10 | 123.287 |
| `raw-names` | Short byte paths and malformed name components | 4 | 13.962 | 4 | 13.956 |
| `accounting` | Grouped walks, filters, hard links and a 50-file tail | 20 | 123.619 | 20 | 123.679 |
| `scale` | 5,000 directories with a file each, 10,001 nodes | 1 | 519.804 | 0 | — |
| `checkpoint` | 4,094 empty directories and two pending subtrees, 4,099 nodes | 0 | — | 1 | 248.780 |
| `sparse` | 200 filler paths and a project in one arena | 1 | 20.309 | 1 | 20.320 |
| `handles` | Plan-scoped selections, cancellation at every poll and weak lifetimes | 4 | 115.725 | 4 | 115.687 |
| `planning` | Small Cargo trees, competing observations and link permutations | 13 | 153.043 | 13 | 152.950 |
| `attrbuf` | Synthetic records, five truncations and corrupt references | 9 | 1.383 | 9 | 1.383 |
| `errors` | Small errno tables and raw directory entries | 4 | 0.198 | 4 | 0.198 |
| `policy-model` | Short byte names, releases, ordered sets and bitsets | 4 | 0.345 | 4 | 0.346 |
| `registry` | Complete bindings, applicability and invalid table controls | 10 | 71.960 | 10 | 63.365 |
| `assessor` | Mismatched scans, cancellation and before/after snapshots | 3 | 56.484 | 3 | 50.043 |
| `relationships` | Nested trees, multiple attachments, cycles and boundary folds | 17 | 339.866 | 17 | 229.271 |
| `repeated-assessment` | Six mount variants plus control and six placeholder cases | 2 | 257.079 | 2 | 54.405 |
| `reference` | Every-node reference comparisons and transformed forests | 5 | 267.961 | 5 | 252.803 |
| `units` | Small trees, member name matrices and synthetic rule tables | 27 | 512.622 | 27 | 400.035 |
| `debug-text` | Per-entry Debug strings searched for lifecycle text and six terms | 1 | 100.010 | 0 | — |
| `policy-docs` | Policy and source table scans over 59,922 and 6,137 bytes | 2 | 104.990 | 0 | — |
| `live-binding` | Expired references and independent candidate cancellation | 2 | 36.833 | 2 | 36.807 |
| `live-replay` | Injected changes, mount sequences, writer and coverage matrices | 12 | 405.891 | 12 | 405.905 |
| `saturation` | 128 observations in both orders and 80 process IDs | 2 | 22.350 | 2 | 22.359 |
| `formatting` | Byte strings, sizes, timestamps and duration boundaries | 6 | 1.321 | 6 | 1.321 |
| `glob` | Pattern tables with invalid patterns and raw names | 4 | 1.211 | 4 | 1.211 |
| `locate` | Small overlapping trees with aliases, gaps and chained roots | 8 | 3.335 | 8 | 3.334 |
| `arena` | Compact layout, byte offsets, sorted children and hard-link groups | 9 | 1.513 | 9 | 1.514 |
| `listing` | Small directory rows sorted across keys and filters | 4 | 0.874 | 4 | 0.873 |
| `reconcile` | Old and replacement scans with missing, moved and aliased entries | 13 | 5.931 | 13 | 5.933 |
| `review` | Shared plans, competing views, cancelled and foreign requests | 5 | 43.515 | 5 | 43.504 |
| `text` | Width, folding, clipping, wrapping, escaping and numeric cases | 8 | 2.506 | 8 | 2.505 |
| `query-index` | Small path stacks and synthetic link groups with changed counts | 0 | — | 12 | 2.792 |
| `query-worker` | One worker, channel handoff, failure, shutdown and supersession | 0 | — | 3 | 1.322 |
| `restoration` | Pipe-backed sessions, concurrent claims and bounded waits | 0 | — | 5 | 0.398 |
| `target-input` | Synthetic config maps and parallel callbacks with no external tool | 0 | — | 3 | 6.473 |

## Reproduction

Use separate checkouts of `ed76d07b2ef1aab261fe421da2df96a64709dd04` and
CI.1, and record `rustc +nightly -Vv` and `cargo +nightly miri --version`.
Set a distinct fresh `CARGO_TARGET_DIR` for each, `CARGO_INCREMENTAL=0`,
`CARGO_NET_OFFLINE=true` after fetching dependencies, and prepare the same
target with `cargo +nightly miri setup --target x86_64-unknown-linux-gnu`.
For main, take the arguments after `miri test --lib --` from that revision's
workflow and append them to the following invocation.

```sh
cargo +nightly miri test --locked --lib --target x86_64-unknown-linux-gnu -- \
  -Z unstable-options --report-time --format=json "${filters[@]}"
```

On CI.1 use `python3 -u scripts/miri.py`. Capture successful JSON test events
by exact name and take the final suite event separately. Check both process
exit and complete ID coverage. Use a host monotonic timer for wall time.
For a focused repeat use `--exact` followed by full names instead of the
baseline filters. Focused runs have their own startup and never replace the
required suite.
