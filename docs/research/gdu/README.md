# Sweep and gdu: raw measurements

The evidence behind [the published comparison](../../performance.md#sweep-and-gdu).
[`scripts/bench_gdu.py`](../../../scripts/bench_gdu.py) wrote these files, and they
are unedited. macOS and Linux are separate experiments. The files beside this one
measure Sweep `442d473` on 2026-12-22. [9b80440](9b80440) holds the same four files
for the first run, of Sweep `9b80440` on 2026-12-21.

| File | Content |
|---|---|
| [macos-arm64.json](macos-arm64.json), [linux-arm64-vm.json](linux-arm64-vm.json) | `record.json`: host, resource limits, both builds with SHA-256, concurrency, environment, exact commands, fixtures and the verdict on each comparison. |
| [macos-arm64.tsv](macos-arm64.tsv), [linux-arm64-vm.tsv](linux-arm64-vm.tsv) | `trials.tsv`: every run in the order it was made, with warm-ups marked. |

`wall_s`, `user_s` and `system_s` are seconds. `peak_rss_bytes`, `output_bytes`
and `unique_bytes` are bytes. `round` 0 is the warm-up, and `position` says which
tool went first in a round. `$SWEEP`, `$GDU` and `$WORK` replace local paths.

To rebuild the medians, take the rows with `phase` set to `trial`, group them by
fixture, mode and tool, and take the median of each column. CPU is the median of
`user_s + system_s`.

## Supporting diagnostics

Separate short runs on the same day as the current files, with the same builds and
fixtures, explain the differences. They are medians and are not part of the comparison.

`sweep … --timings`, seven runs after a warm-up, in ms. "Rest" is process start-up,
teardown and everything else outside the scan and the report:

| System | Fixture, mode | Wall | Scan | Report | Rest |
|---|---|---:|---:|---:|---:|
| macOS | `tree`, full tree | 1048.8 | 714.4 | 316.3 | 18.2 |
| macOS | `tree`, summary | 739.4 | 721.9 | 0.0 | 17.6 |
| macOS | `wide`, full tree | 622.2 | 422.2 | 184.9 | 15.2 |
| macOS | `wide`, summary | 434.0 | 422.3 | 0.0 | 11.7 |
| Linux VM | `tree`, full tree | 418.3 | 123.8 | 281.5 | 12.9 |
| Linux VM | `tree`, summary | 135.4 | 122.9 | 0.0 | 12.5 |
| Linux VM | `wide`, full tree | 386.4 | 222.2 | 157.6 | 6.7 |
| Linux VM | `wide`, summary | 222.6 | 217.2 | 0.0 | 5.3 |

On macOS, `wide` ran slower here than in the comparison, where its full tree took
516 ms, probably because of other work on the machine. Use those rows for
proportions only.

gdu's full export with and without `--no-cross`, ten alternating runs after a
warm-up, wall ms:

| System | Fixture | With | Without |
|---|---|---:|---:|
| macOS | `tree` | 1144.6 | 1239.7 |
| macOS | `sparse` | 12.5 | 8.4 |
| Linux VM | `tree` | 180.2 | 167.7 |
| Linux VM | `sparse` | 2.5 | 2.3 |

`strace -f -c` on Linux, one run of each summary command. `tree` here is
`mkfixture tree 8 4 5`, with 4,681 directories and 23,405 files. Counts below
100 are left out, as are thread and memory calls:

| Call | Sweep, tree | gdu, tree | Sweep, deep | gdu, deep |
|---|---:|---:|---:|---:|
| `statx` / `newfstatat` | 32,780 | 28,228 | 1,215 | 812 |
| `openat2` / `openat` | 9,363 | 4,691 | 803 | 411 |
| `getdents64` | 9,362 | 9,363 | 802 | 802 |
| `fstatfs` / `fstat` | 4,681 | 4,683 | 401 | 403 |
| `close` | 9,372 | 4,689 | 812 | 409 |

Voluntary context switches of the summary commands in the Linux VM, from
`wait4(2)`, medians of five runs after a warm-up, on the comparison's fixtures:

| Fixture (directories) | Sweep, 1 worker | Sweep, 4 workers | gdu, `--max-cores 1` | gdu, default |
|---|---:|---:|---:|---:|
| `tree` (37,449) | 75 | 1,027 | 1,345 | 1,260 |
| `wide` (1) | 7 | 14 | 1,001 | 541 |
| `deep` (401) | 72 | 399 | 70 | 391 |

`bench_gdu.py --cores 1 --runs 4 --fixtures tree,deep` in the Linux VM, all
comparisons valid, wall median ms:

| Fixture | Sweep full tree | gdu full tree | Sweep summary | gdu summary |
|---|---:|---:|---:|---:|
| `tree` | 613.6 | 456.1 | 308.6 | 323.9 |
| `deep` | 24.7 | 9.4 | 7.9 | 8.7 |

The same measurements of the first build, `9b80440`, gave 74,008 voluntary switches for
Sweep on `tree` with one worker, and 1,585.4 ms for its summary against 320.9 ms for gdu.
