# Sweep on Linux · Scope decision

> Historical assessment at `edd8180ac1b1`. The scope and release
> recommendations below predate Linux discovery, file rankings and live
> Cargo inspection. See [current targets](../../../README.md#status-and-contributing)
> and [Linux commands](../../cli.md#linux).

**INCLUDE Option B in the first post-v1.0.0 Linux source preview.** Pair
`sweep scan PATH…` (text and JSON v1) with a limited read-only
`sweep explore PATH…`. A developer can start at `.`, find build output,
compare marks and refresh them without knowing the directory names up front.
The [paired experiment](EXPLORER.md) did this with zero discovery, registry
environment, configuration, probe or volume calls. It used the portable
explorer with synthetic storage. Native Linux traversal and terminal behavior
still need qualification.

**Keep Linux out of v1.0.0's supported platforms.** Retain the current Linux
verification job and the Apple silicon macOS release plan. The evidence warrants
engineering work. The current binary cannot produce a Linux scan.

**Next task · Linux directory provider and native contract tests.** Keep the Linux
scan command disabled until the real scanner passes the
[acceptance criteria](#next-implementation-task).

Assessed 16 December 2026 on
[`ziflex/sweep` main at `edd8180ac1b1`][ziflex-sweep-main-at-edd8180ac1b1], package
0.1.0. [Reproduction guide](REPRODUCE.md) · [OverlayFS observations](overlayfs.txt)
· [tmpfs observations](tmpfs.txt).

## The smallest useful product

The proposed first audience is an ordinary user building from source on
`x86_64-unknown-linux-gnu` and measuring named, case-sensitive local trees with
stable mounts. The experiments ran on one Debian 13 host with Linux 6.18.64 and
glibc 2.41. Qualify a real ext4 host next. No minimum distro or kernel version has
been established. Network, FUSE, pseudo and case-folded filesystems, musl and other
architectures remain outside the proposed support claim.

| Surface | First Linux scope | Reason |
| --- | --- | --- |
| `version`, help, `scan PATH…` | Include text and JSON v1. Require at least one explicit path. Keep existing worker, exclusion, sort, depth, top, minimum-size and progress semantics. | [Explicit paths bypass discovery][explicit-paths-bypass-discovery]. A single scan serves both formats. Multiple roots already have overlap rules. |
| `explore PATH…` on a capable terminal | Include Overview, Explorer, Selection, Search, details, scan-only Artifacts, sorting, filtering, marking and both rescans. Require explicit paths. Show unavailable volumes and limited label context. | The [current driver][explorer] runs discovery. A small [disposable change](explorer.patch) bypassed it for paths. Require the [UI and terminal gates](EXPLORER.md#release-gates-for-option-b) before exposure. |
| `files PATH…` and Largest Files | Defer both. Re-enable independently after measured-row tests and corrections. | L4 affects two separate queries. Neither is necessary for directory comparison. |
| Bare invocation, implicit roots, `targets`, `--probe`, `artifacts`, `plan` | Defer. Give a clear usage error before any automatic scan or configuration read. | Explicit `artifacts` and `plan` still call discovery. Some [Go configuration lookup][go-configuration-lookup] uses XDG, but [defaults][defaults] include Apple Library, Homebrew and macOS locations. A Linux registry and verified configuration reader need separate evidence. |
| `disk`, `--cross-devices` and Darwin metadata backends | Defer. Skip discovered mount boundaries by default. | [Volume selection][volume-selection] looks under `/Volumes`. [Disk notes][disk-notes] assume APFS. Mount IDs help traversal but cannot establish capacity, locality, sharing or availability. |
| Cargo Review, live inspection and manual deletion | Exclude. Preserve the private Darwin execution boundary. | Review can gain a potential unit inside a dependency cache. [Live inspection][live-inspection] returns unavailable on Linux. [Manual dispatch][manual-dispatch] requires the native Darwin provider and [the executor][the-executor] requires macOS arm64. |

Keep `--follow-symlinks` unavailable. Treat unsupported commands and flags as usage
errors with exit 2, an explanation on stderr and no report. Retain
[existing scan outcomes][existing-scan-outcomes] for supported requests. A
permission-limited scan can exit 0 with incomplete status and lower bounds. A
missing explicit root exits 1. Cancellation during traversal returns a finalized
partial result and 130. Finalization itself runs to completion.

## Why this boundary works

In the unmodified release build, `version` returned 0. Help, bare invocation and
all seven non-version subcommands exercised returned 1 and empty stdout. A raw
`0xff` in an argument caused a panic and exit 101. The
[non-macOS entry point][non-macos-entry-point] collects Unicode strings before
checking the command. The shared CLI accepted a byte-preserving argument and
returned the correct `path_b64` in control C1.

For `scan .` the reusable path starts at [`cli::run_scan`][cli-run-scan]. The
[pool][pool] resolves roots, records ancestor identities and reads batches through
[`Provider` and `DirReader`][provider-and-dirreader]. The
[coordinator][coordinator] alone sorts names, admits children, records errors and
enforces exclusions, filesystem boundaries and identity deduplication.
[Finalization][finalization] assigns unique allocation in deterministic order. Only
then do [report builders][report-builders] apply display options. The provider
needs no second walker, size calculation, policy decision or new worker pool.

Control C1 used the shared CLI with `MemFs` and injected counters. Explicit `scan`
and `files` made zero configuration calls. `artifacts` and `plan` each made four
with an empty synthetic environment. All four made zero tool calls. A nested hard
link, repeated root, same-device mount skip and absent birth time yielded
equivalent scan documents at 1, 4 and 8 workers after removing timing and worker
fields. These controls establish the portable behavior independently of the Linux
filesystem experiments.

## Findings that determine the scope

### L1 · Directory enumeration can silently lose measurements · provider requirement

On both filesystems, removing an empty test directory after opening it gave
`ENOENT` from `rustix::fs::RawDir`. `Dir::read` returned end of directory. The
[locked Rust backend][locked-rust-backend] translates this error to end of input.
The [coordinator][coordinator-19] treats a finished listing with no error as
scanned.

A second control deliberately discarded an 8 KiB `RawDir` buffer at the
[256-entry boundary][256-entry-boundary]. **83 of 513 names disappeared** on each
filesystem. Draining each 4 KiB refill preserved all 513 distinct names and used
one directory descriptor. Use a reader that surfaces errors and preserves unread
records across calls. Exercise both small batch limits and the current default.
Preserve entries already observed on mid-listing failure and mark the directory
incomplete. These are tests of implementation choices. Sweep has no Linux reader
today.

### L2 · A final-component check misses ancestor links · provider requirement

In B1 a renamed ancestor was replaced with a symlink back to the same object.
`O_NOFOLLOW` accepted the path and the expected device and inode still matched.
[`openat2`][openat2] with `RESOLVE_NO_SYMLINKS` returned `ELOOP`. A real directory
replacement passed the link check but failed the descriptor identity comparison.
The previously opened descriptor continued to identify the original child.

Resolve requested parent components first, retain a final symlink as a leaf with a
warning and never descend through discovered links. For traversal, use read-only
directory opens with all-component link rejection, close-on-exec and descriptor
identity verification. Read child metadata relative to that descriptor with no
final follow. Reject unavailable mandatory capabilities explicitly. A fallback to
final-component-only checks would violate the
[provider contract][provider-contract].

### L3 · A device number cannot identify every mount · provider requirement

In the sandbox, `/` and `/tmp` shared a device but had different
[`statx` mount IDs][statx-mount-ids]. `RESOLVE_NO_XDEV` returned `EXDEV` when
opening the absolute path even though `/tmp` was a valid explicit root. The mount
namespace used for the tmpfs run had no boundary there. Compare descriptor and
child mount IDs and keep the existing device check. Set `Meta.mount_point` for
directory crossings, preserve the right to name a mount as a root and surface
missing boundary evidence as incomplete. Avoid applying `NO_XDEV` from `/` to every
absolute request.

B2 also saw a mounted non-directory at `/dev/null` in the sandbox using metadata
only. [Admission][admission] checks mounts only for directories. A Linux provider
must surface unsupported mounted leaves as unmeasured with an issue or add a tested
skip rule before claiming complete same-filesystem coverage. The present `open_dir`
expectation carries only device and inode. Same-object remounts between discovery
and reopening remain unqualified. Do not promise isolation from concurrent mount
changes.

### L4 · Missing sizes can look like real zeroes · affects two file rankings

B4 listed a regular filename in a directory with mode `0400`, but metadata lookup
returned `EACCES` without directory search permission. Replaying that failure
through the shared CLI in C2 marked the `scan` entry `unreadable` and the total a
lower bound. Both commands reported incompleteness and an issue.
[`files --min-size 0`][files-min-size-0] also included the four-byte fixture as a
row with two zero sizes and no row status. Require measured metadata for
size-ranked rows or explicitly represent uncertainty. Test a genuinely empty file
alongside the denied entry, including matched counts and top limits. Preserve the
issue and incomplete flag.

The [independent explorer check](EXPLORER.md#missing-measurements) found that
Largest Files also admits an unmeasured regular entry. Its row carries a
warning, while its count still includes that entry. Keep the CLI reporting fix
separate. Require explicit unknown sizes on retained browsing rows.

### L5 · Release wiring is missing · blocks user exposure

The [Linux CI job][linux-ci-job] builds the unsupported binary and tests portable
code. [Binary integration tests][binary-integration-tests] and
[signal wiring][signal-wiring] are macOS-specific. Add a narrow Linux dispatch path
using `args_os` and shared parsing, Linux-accurate [help][help] and
[stall diagnostics][stall-diagnostics]. Gate unsupported routes before creating
dependencies or reading configuration. Exercise the built executable under
interruption and redirection. Portable tests alone cannot clear this gate.

## Accounting evidence

Experiment B5 compared `statx` and `fstatat` for a fixed directory and its nine
children, then replayed the observed metadata through Sweep's existing
`ScanBuilder` and both report renderers. It covered two hard links, a sparse file,
a non-UTF-8 name, an escape byte, three symlinks and a FIFO. No Linux `Provider` or
recursive scan was built.

| Bytes | OverlayFS | tmpfs | Independent reference |
| --- | ---: | ---: | --- |
| Logical | 16,793,327 | 16,789,451 | Sum of ten no-follow lengths |
| Per-path allocation | 32,768 | 28,672 | `du -s -B1 --count-links` |
| Unique allocation | 24,576 | 20,480 | `du -s -B1` |
| GNU apparent size with links counted | 16,789,231 | 16,789,231 | `du -s -B1 --apparent-size --count-links` |

GNU coreutils 9.7 omitted the directory’s own apparent length. Sweep included
exactly 4,096 bytes on OverlayFS and 220 on tmpfs. Keep
[Sweep's accounting][sweep-s-accounting]. The 16 MiB sparse file used 4,096
reported bytes. The second hard link added 8,192 per-path bytes without increasing
unique allocation. None of these figures predicts space freed.

Keep three identities separate under [the existing rules][the-existing-rules].
Traverse directories by device and inode. Distinguish non-directory entries by
their parent identity and exact stored name bytes. Attribute non-directory
allocations once per device, inode and birth time, irrespective of link count. Use
`stx_blocks × 512`, full device encoding, checked conversions and returned field
masks. Both fixtures reported birth time on all ten objects. The `/proc` control
omitted it. Use the [weak zero sentinel][weak-zero-sentinel] when unavailable and
omit `created_at`. Inode reuse can then merge different files. Never substitute
change time or fabricate a required field.

## Next implementation task

**Build and qualify a read-only `platform::linux` provider behind the existing scanner interface, with Linux scan dispatch still disabled.**
This is the proposed next change. No part of that provider was added here.

1. **Keep platform code local.** Add a Linux-only sibling of Darwin for
   `resolve_root`, `lstat`, `open_dir` and `read_batch`. Align
   [project guidance][project-guidance] and [architecture][architecture] with that
   boundary. The experiments used the locked `rustix 1.1.6` safe API. No new
   dependency or application `unsafe` was needed for them. Extend
   [read-only checks][read-only-checks] without widening the single Darwin
   exception.
2. **Pass a real `Engine` integration suite.** Run as an ordinary user on a named
   ext4 host and repeat on the two fixture types where available. Include
   case-distinct names, raw bytes, duplicate and nested roots, hard links, sparse
   files, symlink swaps, replacement, FIFO, unreadable and vanished names, missing
   masks, denied system calls, same-device mounts, mounted leaves and an explicit
   root across a boundary. Require measured totals, counts and issue classes to
   reconcile. Require no traversal of skipped entries, file content reads or writes
   by the provider.
3. **Prove bounded operation.** Exercise batches of 1, 256 and partial final
   batches, long names, an error after a partial listing, 1/4/8 workers, gated
   cancellation and repeated scans. Verify stable normalized reports, no dropped or
   duplicated names, at most one directory descriptor per worker, no leaks and no
   late changes to finalized results. Keep
   [scanner regressions][scanner-regressions], JSON goldens, portable CI, the Miri
   inventory and macOS checks intact.

Only after those tests pass, wire the Linux `scan` route separately. Require real
binary tests for help, invalid flags, no default-root discovery, no tool calls,
signals, stdout/stderr separation, partial results and non-UTF-8 arguments. A
failed provider gate leaves the current Linux verification role unchanged.

## v1.0.0 assessment

Both sets of seven study checks passed. The unmodified all-target suite initially
stopped on a process-reaping test in this container. Under a child subreaper, 663
tests passed, one isolated lab stayed ignored and the native inventory check
verified 420 library tests. Formatting, Clippy, four candidate-checker controls and
the locked release build passed.
[The verification record](REPRODUCE.md#verification-record) separates these results
from untested native behavior.

Keep the supported product on Apple silicon macOS for v1.0.0.
[Current status][current-status] promises portable Linux checks.
[Candidate verification][candidate-verification] checks arm64 Mach-O, dSYM handling
and a confined APFS smoke test. The separate
[distribution rehearsal at `3318498`][distribution-rehearsal-at-3318498] also
targets Apple silicon. It was consulted for context and was not part of the tested
revision. No v1 tag was present at inspection.

Continuing verification alone costs the least but leaves developers without a Linux
report. The explicit scanner adds one platform adapter, a bounded CLI surface and a
native test matrix. Full parity adds separate discovery, volume, terminal, process
and deletion contracts without improving this first measurement. Revisit source
support after the provider and CLI gates pass and a supported host range has been
tested and documented. Binary distribution additionally needs an ELF runtime and
libc compatibility policy, packaged-byte checks, notices and clean install and
uninstall trials. None of those gates should delay the Mac release. This assessment
makes no judgment about overall Mac release readiness.

[ziflex-sweep-main-at-edd8180ac1b1]: https://github.com/ziflex/sweep/commit/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c
[explicit-paths-bypass-discovery]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/cli/mod.rs#L729-L803
[go-configuration-lookup]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/targets/config.rs#L102-L118
[defaults]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/targets/registry.rs#L86-L188
[volume-selection]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/cli/mod.rs#L1159-L1198
[disk-notes]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/report/mod.rs#L405-L409
[explorer]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/tui/driver.rs#L268-L357
[live-inspection]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/tui/live.rs#L29-L44
[manual-dispatch]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/tui/sweep/worker.rs#L282-L293
[the-executor]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/execute/mod.rs#L658-L661
[existing-scan-outcomes]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/cli/mod.rs#L849-L900
[non-macos-entry-point]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/main.rs#L110-L126
[cli-run-scan]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/cli/mod.rs#L729-L803
[pool]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/scanner/pool.rs#L346-L418
[provider-and-dirreader]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/platform/mod.rs#L403-L449
[coordinator]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/scanner/coordinator.rs#L529-L715
[finalization]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/storage/result.rs#L243-L310
[report-builders]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/report/mod.rs#L686-L741
[locked-rust-backend]: https://docs.rs/crate/rustix/1.1.6/source/src/backend/linux_raw/fs/dir.rs
[coordinator-19]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/scanner/coordinator.rs#L700-L715
[256-entry-boundary]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/scanner/mod.rs#L46-L49
[openat2]: https://man7.org/linux/man-pages/man2/openat2.2.html
[provider-contract]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/platform/mod.rs#L412-L422
[statx-mount-ids]: https://man7.org/linux/man-pages/man2/statx.2.html
[admission]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/scanner/coordinator.rs#L614-L635
[files-min-size-0]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/report/mod.rs#L751-L770
[linux-ci-job]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/.github/workflows/ci.yml#L88-L107
[binary-integration-tests]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/tests/cli.rs#L892-L991
[signal-wiring]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/Cargo.toml#L33-L39
[help]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/cli/mod.rs#L101-L121
[stall-diagnostics]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/cli/progress.rs#L45-L57
[sweep-s-accounting]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/docs/accounting.md#measurements
[the-existing-rules]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/AGENTS.md#L58-L65
[weak-zero-sentinel]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/storage/result.rs#L140-L157
[project-guidance]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/AGENTS.md#L41-L83
[architecture]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/docs/architecture.md#platform-boundaries
[read-only-checks]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/tests/readonly.rs#L143-L209
[scanner-regressions]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/tests/scanner.rs
[current-status]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/README.md#L143-L151
[candidate-verification]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/docs/release-build.md#L1-L39
[distribution-rehearsal-at-3318498]: https://github.com/ziflex/sweep/blob/3318498dd15b23adafb593258ad6aafd93437a0f/docs/release-build.md#L88-L118
