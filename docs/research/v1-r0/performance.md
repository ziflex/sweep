# Performance readiness

[Assessment](README.md) · [Test host and isolation](verification.md)

**No performance blocker demonstrated.** The installed release handled the
generated workspaces below. Users should still expect memory to grow with
entry count and live inspection to take longer than an in-memory search.
These measurements do not predict cold-cache, remote or cloud performance.

## Product runs

Each row is one warm-up followed by five serial runs on the same fixtures
with default bulk metadata and eight workers. Times are milliseconds. Reported
scan time comes from `scan.duration_ms`. Wall time includes process startup,
report generation and output to a temporary file. RSS is whole-child peak
resident memory in MiB. Figures are medians with observed ranges.

| Input | Reported entries | Scan ms | Wall ms | Peak MiB |
| --- | ---: | ---: | ---: | ---: |
| Branching workspace | 224,693 | 583 (571–589) | 601.87 (589.15–608.32) | 37.44 (35.73–38.17) |
| 400 nested directories | 800 | 33 (33–34) | 41.24 (40.79–41.35) | 8.33 (8.25–8.39) |
| Small files in one directory | 200,000 | 636 (619–641) | 648.12 (630.87–652.77) | 54.89 (54.83–55.52) |
| 2,000 files, four names each | 8,004 | 14 (14–16) | 22.19 (21.30–23.50) | 10.34 (10.08–10.62) |
| Multiple roots with overlaps | 232,697 | 544 (534–619) | 561.77 (553.60–639.02) | 39.83 (38.72–40.73) |
| Cargo project, artifacts report | 224,696 | 576 (565–586) | 611.17 (600.00–620.52) | 37.81 (36.97–39.09) |
| Workspace plus denied subtree | 224,694 | 585 (577–595) | 607.37 (599.66–618.61) | 37.30 (36.56–38.66) |

The artifacts report recorded **15 ms** for classification and grouping
in all five runs. The denied case had `scan.complete = false`. The other
cases completed. Counts exclude root directories. Small wall-time differences
between shapes do not establish a speedup. The Git-installed binary measured
3.75 MiB. [Executable measurements](verification.md#installation-and-executable)
give exact byte sizes.

## Method and replay

Use the [fixture environment](verification.md#repeatable-workspace), a fresh
scratch directory on APFS and the release [generator](../../../examples/mkfixture.rs).
Reapply the fixture-only denial before timing. Use the same short base path
to keep the deep case below Darwin's path length limit.

```sh
mk=./target/release/examples/mkfixture
fx="${lab:?set up the fixture environment first}/bench"
mkdir -p "$fx/cargo"
"$mk" tree "$fx/tree" 8 5 5
"$mk" deep "$fx/deep" 400
"$mk" wide "$fx/wide" 200000
"$mk" hardlink "$fx/links" 2000 4
"$mk" tree "$fx/cargo/target" 8 5 5
touch "$fx/cargo/Cargo.toml" "$fx/cargo/target/CACHEDIR.TAG"
chmod 000 "${h:?fixture home required}/denied/inside"
demo_sweep scan "$fx/tree" --depth 0 --no-progress --json
demo_sweep scan "$fx/tree" "$fx/tree/d0" "$fx/links" "$fx/links" --depth 0 --no-progress --json
demo_sweep artifacts "$fx/cargo" --no-progress --json
demo_sweep scan "$fx/tree" "$h/denied" --depth 0 --no-progress --json
chmod 700 "$h/denied/inside"
```

Repeat the first scan substituting `deep`, `wide` and `links`. The harness
used Python `perf_counter` around spawn through `wait4` and divided Darwin
`ru_maxrss` by 1,048,576. Verify status and parse the JSON after stopping the
timer. The [existing timing helper](../../../scripts/runone.py) gives a
close alternative for wall time and peak RSS with discarded output. Do not
run the broad comparison script against a real home for this exercise.

## Interaction and cancellation

A 120×32 pseudoterminal on the completed branching tree used one warm-up and
five trials per key. A monotonic timer ran from writing the key until the
decoded screen showed the result. Enter on `d0` took **1.81 ms** (1.80–1.93).
Searching for `z` from an empty search input until the zero-match response
took **3.71 ms** (3.63–3.79). Return to the root and clear the query between
trials. This includes the test driver's decoding cost and excludes real
terminal painting. [Earlier controlled explorer tests](../../performance.md#interactive-explorer)
cover million-entry results and wide lists independently.

On the generated Cargo project, send SIGINT 100 ms after launch with one
worker, `--no-progress --json` and captured streams. All interrupted runs
exited 130. The delay targets traversal and does not guarantee a phase on
another machine. Verify the interrupted flag or diagnostic. From signal
to process exit and drained output, the five measured runs after warm-up gave the following results.

| Command | Median ms | Range ms | Stdout |
| --- | ---: | ---: | --- |
| `scan` | 1.57 | 1.49–1.64 | Partial JSON |
| `files` | 1.57 | 1.49–1.68 | Partial JSON |
| `artifacts` | 1.53 | 1.47–1.55 | Empty, interruption reported during classification |
| `plan` | 1.44 | 1.43–1.51 | Empty, interruption reported during scanning |

One completed two-unit, four-request inspection reported 0.923 s with
partial process coverage. A separate cancellation reported a 0.057 s
**observation interval**. That is the total elapsed inspection time,
including work before the keypress. Process populations vary. See the
[registry](../../performance.md#registry-reconstruction) and
[multi-root](../../performance.md#multi-root-qualification) measurements
for isolated component costs. No latency guarantee extends to blocked
system calls or scan finalization.
