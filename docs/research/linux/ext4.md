# LINUX.1a · ext4 qualification of the Linux provider

> Historical qualification of the provider before CLI integration.
> The dispatch limitations below describe that revision. See [current Linux
> commands](../../cli.md#linux).

**Status: the provider passes on one ext4 host.** `platform::linux` measured
every fixture exactly like an independent `lstat` walk and GNU du. It
produced the same report at 1, 4 and 8 workers, left the fixtures unchanged
and passed its native contract suite as an unprivileged user, including the
mount suite. The `sweep` binary still refuses every command on Linux. LINUX.1b
wires `scan PATH…` once this record is reviewed. One determinism check failed
once and has not recurred (see [Q4](#q4--one-unreproduced-worker-count-difference)).

The raw record is [ext4.txt](ext4.txt), produced by [qualify.py](qualify.py).
The provider's design is in [architecture](../../architecture.md#identity-verified-reads-platformlinux).
The study it answers is [the Linux feasibility study](README.md).

## Host

| Item | Value |
|---|---|
| Machine | Firecracker microVM, x86_64, 4 vCPUs, 15 GiB |
| Distribution | Ubuntu 24.04.5 LTS, glibc 2.39 |
| Kernel | 6.18.44 |
| Filesystem | ext4 root on a virtio disk (`relatime`, `delalloc`, `discard`, `nobarrier`) |
| Birth time | ext4 and tmpfs report `STATX_BTIME`; procfs does not |
| Rust | 1.100.1 (pinned), release profile; nightly 2026-12-18 for Miri and ASan |
| Reference | GNU coreutils 9.4 `du`, used by `qualify.py` only |
| User | uid 65534 through `setpriv` for the qualification and the native suite; root only to prepare mount fixtures |

## Method

`examples/linux_scan` is a qualification harness, not product code. It runs
`Engine<Linux>` on its arguments and prints `report::build_scan` JSON v1.
`qualify.py` creates every fixture in a fresh work directory on the
filesystem under test and removes it afterwards:

* **objects**: files of 0, 1, 4095, 4096, 4097 bytes and 1 MiB; one file with
  three hard links in two directories; a 16 MiB sparse file with one written
  byte; a FIFO and a Unix socket; links to a file, a directory, itself and
  `/proc`; raw names (`0xff`, an escape byte, `Case`/`case`, 255 bytes); an
  empty directory and a 20-level chain;
* `examples/mkfixture` **tree** (8⁵ directories × 5 files), **wide** (200,000
  files in one directory), **deep** (400 levels), **hardlink** (2,000 files ×
  4 links) and **sparse** (200 × 64 MiB).

Each fixture's totals are compared with a Python `lstat` walk (per-path sums,
unique sums by `(dev, ino)`, entry counts), with `du -s -B1` (unique),
`du -s -B1 --count-links` (per path) and `du -s -B1 --apparent-size
--count-links`. The normalized reports at 1, 4 and 8 workers must be equal.
The fixtures' names, modes, inodes, sizes, mtimes and ctimes must be unchanged
after every scan. Timing uses `scripts/runone.py` (`wait4`) after one warm-up.

## Results

### Q1 · Accounting agrees exactly

| Fixture | Entries | Logical | Per-path allocation | Unique allocation |
|---|---:|---:|---:|---:|
| objects | 46 | 17,965,357 | 1,224,704 | 1,208,320 |
| tree | 224,693 | 154,327,329 | 920,346,624 | 920,346,624 |
| wide | 200,000 | 4,619,584 | 823,619,584 | 823,619,584 |
| deep | 800 | 1,642,896 | 3,280,896 | 3,280,896 |
| hardlink | 8,004 | 80,151,552 | 98,467,840 | 24,739,840 |
| sparse | 200 | 13,421,776,896 | 823,296 | 823,296 |

Logical bytes, per-path allocation and every entry count equal the `lstat`
walk. Per-path allocation equals `du --count-links`. Unique allocation equals
the walk's `(dev, ino)` sum and `du -s -B1`. All six scans were complete,
without warnings or errors. The 16 MiB sparse object used 4,096 bytes, and
the two extra hard links added per-path bytes but not unique bytes.

### Q2 · GNU du omits directory lengths from apparent size

`du --apparent-size` was lower than Sweep's logical total by exactly the sum
of the directories' `st_size` on every fixture (102,400 bytes on objects,
153,391,104 on tree). This repeats the study's B5 finding with coreutils 9.7.
Sweep keeps counting directory lengths ([accounting](../../accounting.md#linux-provider-linux1a)).

### Q3 · Birth times and determinism

ext4 and tmpfs returned `STATX_BTIME`; `/proc` did not, and the native suite
checks that a procfs root has no `created_at`. In the recorded run, the reports
at 1, 4 and 8 workers were identical on all six fixtures. The fixtures were
unchanged after every scan.

### Q4 · One unreproduced worker-count difference

In one of fourteen complete qualification runs (the second), the three
`tree` reports at 1, 4 and 8 workers were not all equal. In the same run the
8-worker accounting check still matched the `lstat` walk and du. That run did
not record which field differed: `qualify.py` now prints the first differing
field. Nothing reproduced it afterwards:

* the twelve later complete runs passed;
* 50 iterations of a fresh `tree` fixture, each scanned at 8, 1, 4 and 8
  workers, matched, 25 of them under a concurrent `dd … conv=fsync` writer;
* 36 scans during a forced `sync` of fresh fixtures matched;
* about 1.5 million `lstat` calls during writeback saw no transient
  `st_blocks` value.

The cause is unknown. One candidate is a kernel-side transient: with
`delalloc`, ext4 reports reserved and allocated blocks through two counters
that writeback updates in separate steps. It is **not confirmed**. The scanner's
own determinism is covered by `deterministic_across_workers` in
`tests/linux.rs` and by the portable worker-count tests. Treat a recurrence
with its printed field as a blocker for LINUX.1b.

LINUX.1b gate: six further complete runs (`--runs 1`, unprivileged, a fresh
loop-mounted ext4 image with the `tree` fixture's inode count, kernel 6.18,
December 2026) matched at 1, 4 and 8 workers on all six fixtures (36 of 36),
with every accounting and read-only check passing. Q4 did not recur.

### Q5 · Native suite, Miri and ASan

| Check | Result |
|---|---|
| `tests/linux.rs` as uid 65534, mount fixtures prepared | 25 of 25 passed, including the permission and mount cases |
| `tests/linux.rs` as root | 22 passed and 3 ignored; the 2 permission cases skip with a message |
| Mount suite as root | 3 of 3 |
| Mutations | No `RESOLVE_NO_SYMLINKS`: the ancestor-link test fails. Discarding buffered names: the batching tests fail. Flagging only directory mount points: the mount suite fails. The read-only guard rejects `NO_XDEV`, a statx without `AT_NO_AUTOMOUNT`, `unsafe` and `mkdirat` |
| Miri | 15 new category-A tests pass, about 28 s; the inventory matches discovery (480 IDs) and the native run (480 passes) |
| ASan (nightly, as root) | library 480, `tests/linux.rs` 22, `tests/scanner.rs` 67: no reports |
| Full suite (`cargo test --locked --all-targets`) | 763 passed, 0 failed |

### Q6 · Timing

Warm cache, median of 5, from the recorded run. The VM is shared and noisy:
across thirteen complete runs the `du -s` median on tree ranged from 0.37 to
0.54 s. Peak RSS cannot be
measured below the measuring process's 11.2 MB.

| Case | du -s | 1 worker | 4 workers | 8 workers | Peak RSS at 8 workers |
|---|---:|---:|---:|---:|---:|
| tree (224,693) | 0.544 s | 1.342 s | 0.430 s | **0.345 s** | 28.7 MB |
| wide (200,000) | 0.375 s | 0.351 s | 0.340 s | 0.354 s | 45.1 MB |
| deep (800) | 0.004 s | 0.026 s | 0.023 s | 0.025 s | ≤ 11.2 MB |
| hardlink (8,004) | 0.011 s | 0.012 s | 0.008 s | 0.008 s | ≤ 11.2 MB |
| sparse (200) | 0.002 s | 0.002 s | 0.003 s | 0.003 s | ≤ 11.2 MB |

Eight workers scanned the tree 1.6× faster than `du -s` and 3.9× faster than
one worker. A single directory is listed by one worker, so wide does not scale.
Deep is a chain of single-entry directories; its time is dominated by start-up
and one `openat2`, `fstat` and `statx` per level.

## Not qualified

* Other filesystems: btrfs (subvolumes, reflinks), XFS, OverlayFS (studied in
  B5 by replaying metadata only), NFS, FUSE and case-folded directories.
* Other kernels and targets: only 6.18 was observed against the 5.8 API
  floor; no aarch64 Linux and no 32-bit target.
* Restricted environments: a seccomp profile or container that refuses
  `openat2` or `statx` makes `Linux::new` fail. That path is unit-tested, not
  observed.
* The GitHub `ubuntu-latest` runner: the CI steps for the mount suite and
  ASan exist but have not run yet.
