# Sweep and gdu: raw measurements

The evidence behind [the published comparison](../../performance.md#sweep-and-gdu).
[`scripts/bench_gdu.py`](../../../scripts/bench_gdu.py) wrote these files, and they
are unedited. macOS and Linux are separate experiments.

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

Separate short runs on the same day, builds and fixtures explain the differences.
They are medians and are not part of the comparison.

`sweep … --timings`, seven runs after a warm-up, in ms. "Rest" is process start-up,
teardown and everything else outside the scan and the report:

| System | Fixture, mode | Wall | Scan | Report | Rest |
|---|---|---:|---:|---:|---:|
| macOS | `tree`, full tree | 1357.3 | 834.0 | 452.8 | 70.5 |
| macOS | `tree`, summary | 831.4 | 812.0 | 0.0 | 19.3 |
| macOS | `wide`, full tree | 667.3 | 344.7 | 292.0 | 30.5 |
| macOS | `wide`, summary | 365.9 | 353.9 | 0.0 | 12.0 |
| Linux VM | `tree`, full tree | 701.7 | 217.0 | 436.4 | 48.3 |
| Linux VM | `tree`, summary | 251.5 | 238.5 | 0.0 | 13.0 |
| Linux VM | `wide`, full tree | 503.2 | 217.1 | 262.3 | 23.8 |
| Linux VM | `wide`, summary | 225.3 | 219.3 | 0.0 | 6.0 |

gdu's full export with and without `--no-cross`, ten alternating runs after a
warm-up, wall ms:

| System | Fixture | With | Without |
|---|---|---:|---:|
| macOS | `tree` | 1036.7 | 1018.3 |
| macOS | `sparse` | 13.1 | 8.6 |
| Linux VM | `tree` | 188.4 | 176.7 |
| Linux VM | `sparse` | 2.3 | 2.4 |

`strace -f -c` on Linux, one run of each summary command. `tree` here is
`mkfixture tree 8 4 5`, with 4,681 directories and 23,405 files. Counts below
100 are left out, as are thread and memory calls:

| Call | Sweep, tree | gdu, tree | Sweep, deep | gdu, deep |
|---|---:|---:|---:|---:|
| `statx` / `newfstatat` | 32,780 | 28,261 | 1,215 | 810 |
| `openat2` / `openat` | 9,363 | 4,691 | 803 | 411 |
| `getdents64` | 9,362 | 9,362 | 802 | 803 |
| `fstatfs` / `fstat` | 4,681 | 4,683 | 401 | 403 |
| `close` | 9,372 | 4,689 | 813 | 409 |

Voluntary context switches of the summary commands in the Linux VM, from
`wait4(2)`, medians of five runs after a warm-up, on the comparison's fixtures:

| Fixture (directories) | Sweep, 1 worker | Sweep, 4 workers | gdu, `--max-cores 1` | gdu, default |
|---|---:|---:|---:|---:|
| `tree` (37,449) | 74,008 | 21,879 | 1,381 | 1,299 |
| `wide` (1) | 7 | 17 | 986 | 451 |
| `deep` (401) | 807 | 819 | 71 | 406 |

`bench_gdu.py --cores 1 --runs 4 --fixtures tree,deep` in the Linux VM, all
comparisons valid, wall median ms:

| Fixture | Sweep full tree | gdu full tree | Sweep summary | gdu summary |
|---|---:|---:|---:|---:|
| `tree` | 2040.2 | 435.6 | 1585.4 | 320.9 |
| `deep` | 48.0 | 9.4 | 22.5 | 8.2 |
