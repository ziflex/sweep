# PERF.6a · Removing marked folders

**Keep the serial executor. Start with [PERF.6b](https://github.com/ziflex/sweep/issues/124).**
On this Mac, the native removal calls took most of the time. Combining
the first two metadata reads has little room to help. In the Linux VM,
checking files before removal took most of the time, especially verifying
mount paths in a deep tree. Measure path work there before changing it.

For the mixed folder with **10,134 entries**, each row summarizes six
alternating pairs on one host and revision. The last two columns use
paired times. The small Mac difference changed sign. The Linux gap
remained over 140 ms at the median in both runs.

| Host | Enter to report | Enter to fresh results | System `rm -r` | Sweep / rm | Sweep − rm (range) |
|---|---:|---:|---:|---:|---:|
| macOS arm64, APFS · original | 839.08 ms | 839.85 ms | 829.84 ms | 1.01× | +9.42 ms (−134.99 to +120.97) |
| macOS arm64, APFS · repeat | 778.11 ms | 778.83 ms | 789.81 ms | 0.99× | −4.36 ms (−162.56 to +63.78) |
| Linux arm64 VM, ext4 · original | 193.89 ms | 194.49 ms | 46.26 ms | 4.11× | +147.22 ms (+136.16 to +150.76) |
| Linux arm64 VM, ext4 · repeat | 197.63 ms | 198.38 ms | 53.22 ms | 3.69× | +143.72 ms (+140.44 to +147.50) |

See the [original tables](tables.md) and [repeat tables](replay-tables.md)
for all six workloads, variation, throughput, CPU, memory, descriptor
samples and phase times. The [repeat](#repeating-the-schedule-after-review)
used the same product with revised test supervision.
[Rebuild both sets of tables offline](#reproducing-the-tables-without-running-removal)
or [repeat the confined comparison](#repeating-the-confined-measurement).

## Where the wait occurs

In the original comparison, mixed selection settled in 0.60 ms on macOS
and 1.01 ms on Linux.
The Cancel-focused confirmation appeared in 0.64 and 0.95 ms respectively.
After Enter, the observed leaf was already gone by 1.03 and 0.84 ms.
Almost all the wait followed the first observed effect and preceded the report. Fresh
results followed within another 0.78 and 0.64 ms at the median. No
primary report and refreshed status arrived in the same PTY read.

Separate release-profile tests break down the mixed executor time.
The percentages are medians of three within-run fractions. Rounding
and independent medians can leave totals slightly different from 100%.

| Work inside the executor | macOS | Linux |
|---|---:|---:|
| Ordinary file checks before dispatch, including the parent | 25.8% | 60.8% |
| Directory membership and emptiness | 1.2% | 4.9% |
| Native `unlinkat` calls | 66.1% | 20.5% |
| Post-call observation and reconciliation | 5.2% | 11.0% |
| Remaining work | 1.6% | 2.7% |

The older 729.52 ms in [#123](https://github.com/ziflex/sweep/issues/123)
measured checks alone on a busy Mac. These tests include real removal.
Neither the earlier figure nor a comparison between hosts estimates the
effect of any code change.

### Which experiment to run first

For a sensitivity estimate, multiply median Enter-to-report time by the
median fraction of the diagnostic executor spent in the phase, then by
the fraction saved. This assumes the shares carry over to the release
session, all other costs stay fixed and any extra work fits the stated
budget. It can overstate the opportunity because the release interval
also includes UI and reporting. **No faster variant was measured.**

* **macOS.** Sweep took longer in three of six mixed pairs. On wide
  folders its median ratio was 0.88×, on four independent marks 0.99×
  and on the deep tree 1.36×. In the mixed executor, the first exact-name
  and metadata check accounted for 3.8%, including 1.3% in the separate
  stat. Test one complete observation for eligible ordinary files while
  retaining the final no-follow check. If richer attributes cost half the
  stat they replace, the saving would be **5.35 ms**. Even zero added
  cost buys only **10.70 ms** under this model. Erasing the entire initial
  check would save 31.49 ms and lose required evidence. Doubling throughput
  requires 419.54 ms. With `unlinkat` unchanged even eliminating all other
  work would give only about 1.51×.
* **Linux.** All six mixed pairs favored the system tool. The median
  ratios for wide, four marks and deep were 3.66×, 3.99× and 12.30×.
  The initial `statx` check accounts for just 2.1% on mixed, a 4.11 ms
  budget for that whole check. Keep that metadata path. Start with the
  path and allocation measurements in PERF.6b. A [separate timer](linux-mounts.jsonl)
  found the mount watch and path verification took 19.6% of executor time
  on mixed, 15.9% on wide and **66.8% on deep**. The
  [visibility walk](../../../src/execute/mount_paths.rs) builds and looks
  up successive path prefixes for the reviewed name and projected names.
  Separate component copying, allocation, prefix hashing and watch costs
  before choosing a change. A 10% reduction in that whole phase would
  save about **3.8 ms on mixed** and **45.3 ms on deep**. Doubling would
  require 96.95 and 338.83 ms respectively. Preserve every live mount,
  alias and protection check.

Keep the full parent, ancestry, membership, final entry and post-call
checks, cancellation points, order and receipts. Compare changes one at
a time on these fixtures. Keep a change only for a repeatable improvement
from Enter to report without material regression elsewhere.

[Parent reuse](https://github.com/ziflex/sweep/issues/125) needs independent
proof of equivalent fresh lookup and qualification. Opening and checking
the parent rose from 18.2% on mixed to 40.0% on deep on macOS. On Linux
the corresponding shares were 22.3% and 10.2%. Making that phase 10%
cheaper would save 15.26 and 36.77 ms on macOS, 4.33 and 6.92 ms on Linux.
These figures say nothing about whether retaining a handle can safely
deliver that saving. [Parallel work](https://github.com/ziflex/sweep/issues/126)
needs a separate evaluation of cancellation, stop order and partial effects.
This serial comparison gives no estimate of parallel speedup.

### When refresh matters more

Hold the selection at 100 files and one folder. Increase the surviving
files from 11 to 20,001, including the control. Each column below is a
separate median in milliseconds.

| Host | Enter to report | Report to fresh | Enter to fresh |
|---|---:|---:|---:|
| macOS | 7.67 → 6.72 | 0.99 → 20.86 | 8.77 → 27.46 |
| Linux | 2.94 → 2.75 | 0.42 → 15.17 | 3.42 → 17.99 |

On the larger surviving scope the median fraction of the wait after the
report was 76% on macOS and 85% on Linux. For this case investigate
rescan, result installation and mark reconciliation separately. Keep
the mandatory refresh and stale-data protections.

**Variation.** Order may matter. With Sweep first and then with the
tool first, the mixed median ratios were 0.99× and 1.04× on macOS,
4.18× and 3.86× on Linux. Deep ratios were 1.22× and 1.45× on macOS,
12.69× and 11.76× on Linux. Each split has only three observations.
Shapes always ran in the same order. Even the short reference processes
varied widely (0.94–3.40 ms for Linux small). The tool has no refresh.
Use Sweep's own intervals to study the surviving scope. Treat all these
differences as exploratory.

## What was measured

For [#123](https://github.com/ziflex/sweep/issues/123), the main comparison is
**Enter on Delete to the first complete Sweep report** against **invoking
the system `rm -r` through observed exit**. Both must remove exactly the
same names. The reference includes process startup. It omits selection
review, live guard checks, receipts and refresh. The paired ratio
cannot establish an attainable Sweep speedup.

### Revision and hosts

The branch base and product reference are
[`2907cc69f1909741ad9c4ebfef2bec74cf558a98`](https://github.com/ziflex/sweep/commit/2907cc69f1909741ad9c4ebfef2bec74cf558a98),
including [#122](https://github.com/ziflex/sweep/pull/122). The original comparisons
used [`fd4665cee5092f5dac918353995f84aa0eafd0ed`](https://github.com/ziflex/sweep/commit/fd4665cee5092f5dac918353995f84aa0eafd0ed).
After a test harness correction we measured
[`a2bdca8e8db5c94cc6a44c93293f8f0c1d3110ef`](https://github.com/ziflex/sweep/commit/a2bdca8e8db5c94cc6a44c93293f8f0c1d3110ef)
separately. Both changes from the reference are confined to `tests/` and
`scripts/perf6a/`. All three have the same `src` tree,
`9825091be4bae8a7fec6f7d83108933d0408dffb`.
The later commits publishing this research are outside the measurement.

| Identity | SHA-256 |
|---|---|
| Original harness diff | `fc501756f91492ec448cd4e791ab0f5e50bbce02ef911cffa8f1cad51ab8c13d` |
| Separate native timer patch | `d5a72d33fc3308ca7e01abe40d5eb76e2f46b13ea9775a3ab46956bd1915299d` |
| Additional Linux mount timer patch | `a5d3a0875e51a84543e6cbd978090eacf4c4c948ae1795276df28f0428a578a0` |
| Original macOS release | `a3ea25ae5db31a597b9e90964bbf318f0d93003194b4ae1f4c5c208ce3eb4246` |
| Original Linux release | `8f740b2c7e88dacfb21ea7c91f717d2186551e7a5838fe57dbfff919c3cdb0cc` |
| Repeat harness diff | `04918a655a49b6146baab26cfb896bd29bd4044142c94eea64c64aa74ada4201` |
| Repeat macOS release | `b582af1a3d629e36e3151e741f748877b47dbf002ed61233e36ba7da836dbfad` |
| Repeat Linux release | `9d96030af5961aaff5816ef48f8b65c8c62bf10c622fcf242469b4be4f914865` |

* **macOS** ran natively on an Apple M2 Max, 12 logical CPUs and 96 GiB,
  macOS 26.7.3 (25G342), Darwin 25.6.0 arm64. The lab used writable local
  APFS under `/private/tmp`. The OS build identifies `/bin/rm`.
* **Linux** ran in a Lima Apple Virtualization VM on the same host,
  four virtual CPUs and 8 GiB, Ubuntu 26.04.1 LTS, 7.0.0-48-generic aarch64.
  The lab used writable local ext4 without case folding under `/var/tmp`,
  Landlock ABI 8 and `/usr/bin/rm` resolving to `/usr/bin/gnurm`
  (GNU coreutils 9.7).
* Both used Rust 1.100.1. The headers also record Cargo, Python, actual
  guest memory, tool and test executable hashes, and the SHA-256 of
  `workload.rs` followed by `marked/tree.rs`. Paths, OS SDK and build
  metadata can change binary digests on a rebuild.

The original included runs were serial on 2026-12-29 UTC. Linux ran 19:09–19:12,
then macOS 19:12–19:18. No other builds or test jobs appeared in host
checks around the comparisons. The physical one-minute load was 2.88
before Linux, 1.90 just after its primary legs and 2.24 before macOS.
The guest started at 0.00. Before the repeat we found an idle debug
explorer left by an earlier Linux PTY preflight. It showed 0.0% CPU then.
After verifying its executable and working directory belonged to the
disposable checkout, we stopped it. Its CPU usage during the original
comparison is unknown. Five- and fifteen-minute averages retain earlier
activity. These are warm, local observations on a shared machine.
Six pairs per shape leave substantial uncertainty.

**Excluded run.** A build began after the [first macOS capture](macos-excluded.jsonl)
started at 18:28 UTC. At 18:30:50 at least eight linkers were active, with
a one-minute load of 250.09. The idle-host condition failed. The complete
capture, including all warm-ups, 36 pairs and diagnostics, stays separate.
One appended disposition records the observation and SHA-256 of the
unmodified bytes preceding it. The summarizer checks that digest and
validates the capture, then omits every speed statistic from it. The later
macOS run repeated the full schedule. No individual pairs were replaced.

### Repeating the schedule after review

The original captures passed all the independent success checks. Review
found that the harness could stop on a bad receipt or child exit before
checking every survivor. It could also reap an unexpectedly exited
launcher before stopping its process group. The repeat changes failure
handling, including how the owner observes child exit. It keeps the same
workload, timing boundaries, schedule and verification requirements.

The [owner](../../../tests/support/marked/process.rs) now observes the
leader without reaping it. On abnormal exit it signals the private group
while the leader still reserves its ID. It then reaps the leader and bounds
pipe collection. The driver lets the supervisor handle an interrupt and
finish its [independent checks](../../../tests/support/marked/audit.rs).
The failed-leg record retains fixed check names, success, failure or
unknown for recorded checks, and available exit codes (negative for a
signal). If setup stopped before the manifest, effects are unknown.
A forced kill of the supervisor or machine failure can still interrupt
recording. An incomplete file cannot qualify.

Before repeating, we fixed the same six primary pairs per shape, same
warm-ups and order, with Linux first, then macOS. The same whole-run
exclusions apply. A separate CTest job appeared during the
[first Mac repeat](macos-replay-excluded.jsonl), including the first
four-mark pair at 19:58:48 UTC. As before, the complete capture is retained
and excluded with an appended disposition and digest. We repeated the
whole Mac schedule after the host was clear. Neither platform pools
revisions or ratio samples.

[The macOS records](macos-replay.jsonl) and [Linux records](linux-replay.jsonl)
produce [separate tables](replay-tables.md).

The accepted repeat ran on the same machines on 2026-12-29 UTC. Linux
ran 19:53–19:56 and macOS 20:03–20:09. The physical host's one-minute
load was 6.19 before Linux and 5.67 before macOS. No competing build or
test appeared in the checks around either accepted repeat. The guest's
one-minute load was 0.04 at the first control.

The main conclusions held. On mixed, macOS again had three slower
Sweep pairs. Native calls took 66.9% of diagnostic executor time.
Halving the first stat would save **4.73 ms** in the same model.
On Linux all six mixed pairs favored the tool. Ordinary file checks
accounted for 56.8% on mixed and 85.2% on deep. The supplemental mount
timer applies only to the original revision. The deep paired ratios fell
to 1.18× on macOS and 9.92× on Linux even though Sweep's median times
increased on both hosts. This illustrates why the absolute time also
matters. With 20,001 survivors, the tail after the report was 78% and
87% of the wait respectively.

### Work and order fixed before timing

[One generator](../../../tests/support/workload.rs) supplies the
[UX.4 layouts](../../performance.md#ux4-snapshot-review-and-verified-deletion).
Each [shape](../../../tests/support/marked/tree.rs) has regular one-byte
files (`x`), 0644 files, 0755 directories, and one unmarked `control`.
The two remainder cases add one-byte `s` files alongside the selected
folder. There is no random seed. Counts include all selected directories.

| Order | Shape | Selected roots | Files | Directories | Removed | Surviving files |
|---:|---|---|---:|---:|---:|---:|
| 1 | mixed | `batch`, nine developer layouts | 10,000 | 134 | 10,134 | 1 |
| 2 | wide | `batch`, siblings | 10,000 | 1 | 10,001 | 1 |
| 3 | deep | `batch` then 100 nested `d` directories, all files at the bottom | 10,000 | 101 | 10,101 | 1 |
| 4 | marks | `batch0` through `batch3`, 2,500 siblings each | 10,000 | 4 | 10,004 | 1 |
| 5 | small | `batch`, 10 extra survivors | 100 | 1 | 101 | 11 |
| 6 | large | same selection, 20,000 extra survivors | 100 | 1 | 101 | 20,001 |

[The schedule](../../../scripts/perf6a/protocol.py) starts with one separate
link-control pair. For each row run one Sweep-first warm-up pair, then six
measured pairs with `rm` first on 1, 3 and 5. A Sweep-first descriptor
pair per shape and three native diagnostic passes through the six shapes
follow **all** primary trials. No overlap, warm-up pooling, outlier trimming
or timing threshold. A failed leg stops the campaign. Keep the file and its
failure reason and exclude the whole incomplete campaign. Smoke checks
and development fixture checks never contribute to the reported pairs.

### What the harness verifies

[The supervisor](../../../tests/marked_folders.rs) creates a private disposable
lab per leg, a synthetic home, an outside sentinel and a PTY. Its
[fixed child](../../../tests/support/marked/child.rs) proves the write boundary
before creating the selected tree. Both legs have the same writable subtree
and terminal access. macOS uses a deny-by-default sandbox with only the
reference leg also allowing the literal system utility. Linux uses the
[existing Landlock helper](../../../tests/support/landlock.rs), which leaves
reads and execution open. Require outside creation and sentinel write
denial and successful inside creation. Only the fresh lab is cleaned up.
See the [native confinement contract](../../execution.md#reproduction).

Both legs run the actual release `sweep explore --workers 2 root` on a
120×24 PTY. Both scan and mark the same names, show settled Selection,
open the actual confirmation and inspect the Cancel focus, root list and
entry count. The Sweep leg deliberately moves focus and observes Delete
before Enter. On the reference twin the explorer cancels, quits and must
exit successfully. A supervisor signal and successful explorer exit are
both required before invoking the system utility once, with `-r`, all
selected roots as separate arguments, a cleared environment and null input.
No shell or caller-supplied path.

The supervisor reads the full manifest last on both twins, including
the selected names, types, file contents and modes. This warms both
twins after the initial scan. Caches are never purged. Cancellation,
process exit, PTY state and program startup still differ. After exit the
owner independently requires absence of every root by no-follow lookup,
exact survivor listings, file identities, link counts, modes and contents,
intact home and sentinel and restored terminal. The complete receipt must
agree with the verified removal count and show zero failures, uncertainty
and unattempted entries.

The separate link pair exercises a hidden file, a hard link to the
surviving control and a symlink to it. Linux also exercises a non-UTF-8
name. The native suites independently cover overlapping marks, changed
folder continuation, replacement, cancellation, denials, partial receipts,
replay and refreshed marks. Those intentionally different outcomes have
no throughput comparison.

### Reading the records

Each [macOS](macos.jsonl) or [Linux](linux.jsonl) JSON Lines file contains
one header, 98 legs in the declared order, the separate timer patch digest,
18 diagnostic rows and a completion marker. A leg joins by pair ID, shape,
order and side within its file. Start times are UTC. Load is the one-,
five- and fifteen-minute average at leg start, measured inside the guest
on Linux. Monotonic elapsed fields use integer nanoseconds. The
[tables](tables.md) use milliseconds. Each range spans every primary
observation. For each complete pair compute Sweep time divided by tool time,
Sweep time minus tool time, and verified entries divided by each elapsed
time in seconds. Then take medians. Do not divide aggregated medians.

* [PTY observations](../../../tests/support/marked/terminal.rs) include
  scheduling, terminal transport and parsing. Selection runs from sending
  the marks and Selection key to visible settled accounting. Review runs
  from `W` to the Cancel-focused frame. Setup, scan, dwell, manifest checks
  and focus changes are outside the removal interval.
* First absence is **inside** execution. The supervisor confirms the
  predetermined first leaf exists just before Enter, then uses no-follow
  metadata probes between PTY reads with a 200 µs receive timeout until
  `ENOENT`. The table includes probe counts. This upper bound can lag the
  native call and the probes can perturb Sweep.
* The observer consumes each complete draw even across split or coalesced
  reads. It records Enter to report, report to refreshed status, and Enter
  to refreshed status directly. A same-read flag includes a first report
  that is already fresh. Refresh can start before the report is visible.
  The observed tail cannot recover exact rescan cost.
* Invocation spans immediately before spawn through `wait4` for that PID.
  Only the reference uses this as its principal interval. User and system
  CPU (µs in the records) and peak RSS (bytes, converted from KiB on Linux)
  cover each child's whole lifetime. Sweep includes startup, initial scan,
  UI, execution, refresh and exit. The reference excludes the cancelled
  explorer. Neither includes fixture construction or the supervisor.
  Separate descriptor runs poll the child about every millisecond with
  `proc_pidinfo` or `/proc/<pid>/fd`. Report the largest observed count
  and sample count. Brief peaks may be missed. Zero samples means unknown.
* [Separate diagnostics](../../../scripts/perf6a/profile_native.py) unpack
  the measured revision to a temporary tree and apply
  [test timers](../../../scripts/perf6a/timers.patch) there only. The
  [release-profile library test](../../../scripts/perf6a/native.rs) uses
  the existing confined native fixtures, a synthetic account, real adapter
  and calls, fixture authorization, and no progress UI. The original
  checkout and its release binary stay untouched. Accounting uses the
  selection query's own timer. Preparation includes mark lookup, capture
  and request preparation. Executor spans adapter construction through
  return of the report.
* Within a diagnostic run, `binding` covers ordinary file checks before
  dispatch. `members` covers membership and emptiness, `unlinkat` the
  descriptor-relative calls, and `returned` the resulting observation and
  reconciliation. Other is the same-run residual, including traversal,
  directory checks outside listings, report work and instrumentation.
  The nested file times cover path creation and protection, parent open
  and qualification, initial entry checks, parent recheck and final stat.
  On macOS `first_stat` is **within** `checked_entry`. Keep the final
  observation separate. The fixture checks one binding per ordinary file,
  two listings per directory and one dispatch per entry.
* Test-build hooks, synthetic accounts, clocks and work outside the
  executor make these phase shares estimates. Rendering, scheduling,
  allocations and internal tool phases are not independently timed.
  Subtracting a library test from a PTY trial would not isolate them.
  Also, the [Mac](../../../src/execute/fixtures.rs) and
  [Linux](../../../src/execute/linux_fixtures.rs) supervisors create a
  temporary child of `writable` and the diagnostic creates another
  beneath it. The PTY uses `writable/root`. These two extra components
  can change the cost of prefix-sensitive work, including Linux mount
  verification. The selected names under `root` are identical.
* In the first Linux diagnostics, much of the deep file-check time fell
  outside the nested timers. At 19:21–19:23 UTC the same VM ran three
  more passes per shape. The [additional timer](../../../scripts/perf6a/mount-timer.patch)
  measures `mount_paths()?.verify(…)` once per ordinary file. This checks
  the live watch and verifies paths against the process mount mapping.
  It leaves 5.00 ms of the deep binding time outside the nested timers
  at the median. Keep these passes separate from the earlier diagnostics.

## Reproducing the tables without running removal

Use Python 3.11 or later from the repository root at the publication
revision. The tests use generated records, including incomplete pairs,
duplicate IDs, wrong counts and shapes, failed controls, impossible
intervals, overlapping timers and asymmetric pairs.

```sh
python3 -B scripts/perf6a/test_summary.py
data=docs/research/perf6a
python3 -B scripts/perf6a/summary.py "$data/macos.jsonl" "$data/linux.jsonl" \
  "$data/linux-mounts.jsonl" "$data/macos-excluded.jsonl" |
  diff -u "$data/tables.md" -
python3 -B scripts/perf6a/summary.py "$data/macos-replay.jsonl" "$data/linux-replay.jsonl" \
  "$data/macos-replay-excluded.jsonl" "$data/macos-smoke-stopped.jsonl" |
  diff -u "$data/replay-tables.md" -
```

## Repeating the confined measurement

Only run on an eligible, idle machine as an ordinary user. Follow
[the macOS](../../execution.md#reproduction) or
[Linux prerequisites](../../execution.md#linux-confined-fixtures).
Require matching real and effective IDs, no elevation and the filesystems
listed above. Linux needs Landlock ABI ≥3, no capabilities, procfs,
`systemd-detect-virt` and the fixed ext4 lab parent. macOS needs Apple
silicon and `sandbox-exec`. Keep other builds and timing jobs idle on
both host and guest. Leave the checkout and default target directory
alone until the run finishes. Never widen a failed grant.

Start at the published branch on each host with its Git history. The
commands below reproduce the corrected repeat. The original
`fd4665c` measurements used the same commands at that earlier revision.
Use the corrected supervisor for new work. Use Git, Python 3.11+, tar,
the pinned Rust toolchain and the locked dependencies. The worktree
name below must be unused. Keep the checkout outside registered temp
locations like `/var/tmp` so the Linux live-inspection test can select its
synthetic Cargo projects. Prefer a short absolute checkout path (41 bytes
on the Linux host here) to keep an existing 120-column live-inspection test's
expected text on one line. The removal lab still uses `/var/tmp`.

```sh
base=2907cc69f1909741ad9c4ebfef2bec74cf558a98
measured=a2bdca8e8db5c94cc6a44c93293f8f0c1d3110ef
publication=$PWD
git worktree add --detach ../sweep-perf6a "$measured"
cd ../sweep-perf6a
git status --porcelain
git diff --name-only "$base" HEAD
git diff --binary --full-index --no-renames --no-color --no-ext-diff "$base" HEAD |
  python3 -c 'import hashlib,sys; print(hashlib.sha256(sys.stdin.buffer.read()).hexdigest())'
cargo build --locked --release
```

On macOS run the following.

```sh
python3 -B scripts/perf6a/run.py --smoke
python3 -B scripts/perf6a/run.py
```

On Linux use the same commands with the required environment.

```sh
export TMPDIR=/var/tmp SWEEP_REMOVAL_FIXTURES=required
python3 -B scripts/perf6a/run.py --smoke
python3 -B scripts/perf6a/run.py
```

[The runner](../../../scripts/perf6a/run.py) accepts only the optional
`--smoke` flag for a separate two-leg correctness check. It builds the
release-profile harness and runs `cargo build --locked --release` last,
checks the clean test-only delta, applies the
[freshness and embedded-commit checks](../../../tests/support/release_binary.rs)
and rechecks the revision and executable hashes at completion. Every run
prints a new `target/perf6a-…/trials.jsonl` path. Keep each file separately.
Pass the full file to the publication checkout's `summary.py`. A stopped
file reports its exclusion.
An interrupted file without a final record cannot produce measurements.
There are no CI timing jobs or thresholds.

After the campaigns, repeat the supplemental Linux diagnostic from the
publication checkout. The driver added in
[`68e993e`](https://github.com/ziflex/sweep/commit/68e993ed434f3d77fe77526e8d19860b3be37cf6)
applies both patches to a fresh archive of `fd4665c` in a temporary
directory. It prints a separate `target/perf6a-…/mounts.jsonl` path.

```sh
(cd "$publication" && SWEEP_REMOVAL_FIXTURES=required TMPDIR=/var/tmp \
  python3 -B scripts/perf6a/profile_native.py --mount-timer)
```

## Independent correctness gates

From the measured worktree after the release build, with the same Linux
environment where applicable, run the following separately from timing.

```sh
cargo test --locked --test marked_folders
cargo test --locked --release --test marked_folders
cargo test --locked --test readonly
cargo test --locked --lib tui::sweep::tests::refresh
# macOS
cargo test --locked --lib execute::fixtures:: -- --nocapture --test-threads=1
cargo test --locked --lib tui::sweep::tests::pty::release::smoke -- --ignored --exact
# Linux
cargo test --locked --lib execute::linux_fixtures -- --nocapture --test-threads=1
cargo test --locked --test linux_sweep_pty -- --ignored --exact release_smoke --nocapture
```

On both platforms the original three harness checks and the two added
checks for incomplete legs and process retirement passed at the repeat
revision. The latter exercise a mismatched survivor, a failed receipt,
normal completion, a launcher exiting while a harmless writer retains
stderr and an interrupt. Both hosts also passed 25 read-only and 38
refresh-filter tests. On macOS, the measurement-only refresh test stayed
ignored. macOS logged 17 confined native completions, with its two
native timing tests ignored. Linux logged 14 Landlock-confined completions. Its 18
reported passes also include four early returns without local privileged
mount labs or the mount-change controller. See the
[separate mount procedure](../../execution.md#linux-mount-fixtures).
Both original release PTY smokes ran by exact name. The Linux smoke
confirmed actual removals.

**Preflight history.** Before the timing campaign, a Linux smoke at
`04a15d6` stopped at the header check because Ubuntu resolves the fixed
system entry point to `gnurm`. Zero legs started. The measured revision
records both names, checks the alias and still invokes only `/usr/bin/rm`.
A separate live-inspection test rejected a project inside a registered
temporary location. Moving the checkout outside it restored selection.
A longer checkout path then wrapped the expected PTY text. The original
assertion passed in a shorter checkout. No product, policy, confinement
or test expectation changed. These development checks contribute no
observations to the tables.

After the first review, the [macOS smoke](macos-smoke-stopped.jsonl) at
`c9e087d` stopped on the first control. The receipt, removed roots, survivors,
sentinel and terminal all passed. That harness reported an unknown
launcher exit and flagged the explorer when group shutdown returned an
error. A harmless, already exited leader reproduced Darwin's `EPERM` for
signalling an empty group even with exit status zero. The corrected
harness requires a zero exit, a completion record emitted after child
reaping and EOF for normal cleanup. It retains group shutdown for
abnormal exits and records the launcher status independently. The Linux
smoke passed at `c9e087d`. Neither host began timed trials there.
