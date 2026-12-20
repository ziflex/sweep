# LINUX.0a · Can the Linux preview include the explorer?

> Historical comparison of experimental scopes. The original recommendations
> below predate the [native Linux explorer](../../tui.md#linux) and do not set
> [current release targets](../../../README.md#status-and-contributing).

**INCLUDE Option B** alongside explicit-path scan in the first post-v1.0.0
source preview. A developer can find a large build directory, compare marks
across projects and see the effect of rebuilding without another walk for
each question. Keep `files` deferred. Keep v1.0.0 on Apple silicon macOS.

The current Linux executable still rejects `sweep explore .`. This is a scope
recommendation based on the [portable experiment](explorer.rs), subject to
[native scanner qualification](README.md#next-implementation-task) and the
[explorer gates](#release-gates-for-option-b) below.

[Observed output](explorer.txt) · [Replay](REPRODUCE.md#linux0a-explorer-comparison) · [Research patch](explorer.patch)

## What the developer gets

Offer `sweep explore PATH…` only on a capable terminal. Keep the existing
numbers for **1 Overview, 2 Explorer, 4 Selection, 5 Search and 6 Artifacts**.
Keep navigation, sorting, measures, filters, details, marks and both rescans.
Show `Volumes: unavailable`. Describe labels as scan-only and warn that cached
projects can look like independent builds. Leave **3 Largest Files** and
**7 Review** out, along with live inspection and deletion.

In the `dot` case the harness received literal `.`, which resolves to the
synthetic filesystem root. Enter twice followed the largest directories to
`/r/app/target`. Space marked it. `F` found `node_modules`, Enter ended input
and Space marked the second path. `4` showed **450,504,096 allocated bytes**.
After an in-place change to the synthetic build file, `r` and confirmation
kept both marks and showed **50,504,096 bytes**. Both modes opened 12
directories on each scan and zero more while browsing. This workflow used
neither file ranking nor cleanup planning.

## Which work actually disappears

1. The [Linux entry point][main] exits before shared parsing. Trace the
   [shared dispatch][dispatch] and [launch][launch] separately. Launch validates
   options and terminal capability, builds an engine, expands named paths
   into `Scope::Paths` and supplies `DriverEnv`. No paths selects
   `Scope::Defaults`. Home expansion, `TERM`, `NO_COLOR` and `SWEEP_THEME`
   are distinct from registry environment reads. The experiment starts at
   the harness boundary without enabling interactive CLI dependencies.
2. The [driver][driver] always calls `discover` on the normal path. It runs
   [registry resolution][registry] on the pool even when the paths already
   determine the roots. Explicit scans discard target roots and labels but
   keep the registry context. Interruption fails the generation. Other
   discovery errors can leave explicit paths with empty context **after**
   discovery was attempted. Defaults require success.
3. The experiment selects explicit paths **before** that call and supplies
   empty labels and `RegistryContext::default()`. It retains cancellation,
   the `Discovered` root-count event, the real scan and `Finished`. The event
   name alone cannot count discovery. Defaults still take the normal route.
4. Normally `Finished` precedes a second pool task that queries every
   materialized tree, then deduplicates mounts. A gate held that callback
   while the scan was browsable and Overview showed `looking up…`. The
   bypass sends `Volumes` with an empty vector for the same generation and
   returns without scheduling that task. [Settlement][settle] requires
   `Some`. [Overview][overview] renders `Some([])` as unavailable. Tests
   checked the state and frame after each installation, after a stale
   nonempty volume event and after cancellation.

| Per generation | Discovery | Registry env | Config | Fake probe | Volume | Directory opens |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Normal `.` initial / ordinary rescan, each | 1 | 26 | 4 | 0 | 1 | 12 |
| Bypass `.` initial / ordinary rescan, each | 0 | 0 | 0 | 0 | 0 | 12 |
| Normal two explicit roots | 1 | 26 | 4 | 0 | 2 | 3 |
| Bypass two explicit roots | 0 | 0 | 0 | 0 | 0 | 3 |
| Normal narrowed rescan | 1 | 26 | 4 | 0 | 1 | 4 |
| Bypass narrowed rescan | 0 | 0 | 0 | 0 | 0 | 4 |
| Defaults with injected probes, either build | 1 | 26 | 4 | 3 | 1 | 1 |

The [full trace](explorer.txt) includes cancellation and shutdown. All
explicit bypass generations avoided the five callbacks. A fresh clean build
matched the instrumented normal control. The experiment measures call counts
and semantics, with no inference about Linux latency or real mount costs.

## What stayed comparable

- **Browse and selection.** In `browse`, navigation, name sort in both
  directions, a measure cycle, case-insensitive search for `DEEP`, details
  and Largest Files reused the same result and five directory opens. Both
  modes reported logical / allocated / unique bytes of
  720,018,000 / 720,035,584 / 420,032,256 with no issues. Largest Files showed
  both links. The scan assigned 300,003,328 bytes to `apps/big.bin` and zero
  to `cache/hl`. Selecting the latter alone counted the full allocation locally
  and identified the other link outside. Marking both still counted it once.
  Adding `apps` gave three marks, one nested, 600,018,944 allocated and
  300,015,616 unique within the selection. These are [attributions][accounting],
  never an estimate of freed space.
- **Replacement.** Ordinary rescan retained a modified file with strong
  identity. A replacement dropped as `Replaced` and a file without birth
  time as `Unverifiable`. The dropped list gave both reasons. Confirmed `R`
  narrowed to `/r/app` and dropped the other project as `OutsideScope`.
  Removing and restoring `CACHEDIR.TAG` changed `rust.target` from recognized
  to inferred and back. Old classification with the current query ID,
  an old scan during replacement and stale capacity all failed to overwrite
  current state. Missing birth time on Linux will limit mark retention.
- **Cancellation.** With resolution gated and the marked file removed from
  the fixture, Ctrl+C discarded generation 4. The test drained its actual
  volume completion before checking the retained generation 3 scan, analysis,
  scope and visible mark. Another blocked rescan exited on `q`. Driver and
  query threads disconnected before the gate opened. Repeated shutdown left
  counters unchanged. This tests [runtime teardown][shutdown], without
  claiming that a blocked kernel call can be joined or interrupted.

## Classification without tool locations

The [classifier][opaque] stops project discovery inside registered opaque
subtrees. Removing the registry loses that boundary as well as its labels.
The following are effective labels from the `labels` case. All direct evidence
was observed in the scan. Unknown means no matching rule.

| Entry under `/r` | Normal | Bypass |
| --- | --- | --- |
| `app` / `app/target` with Cargo manifest and cache tag | `project.rust` inferred / `rust.target` recognized, direct | Same |
| `web` / `web/node_modules` with package manifest | `project.node` inferred / `node.node-modules` inferred, direct | Same |
| `lone/target` | Unknown | Unknown |
| `tools`, synthetic `CARGO_HOME` | `rust.cargo-home` recognized, direct registration | Unknown |
| `tools/registry` | `rust.registry` recognized, direct layout | Unknown |
| `tools/registry/pkg` with Cargo manifest | `rust.registry` inferred, inherited one level | `project.rust` inferred, direct |
| `tools/registry/pkg/target` with cache tag | `rust.registry` inferred, inherited two levels | `rust.target` recognized, direct |

[Exclusive groups][groups] plus unclassified bytes reconciled for every
grouping, including a link crossing the group boundary. Each cell below is
logical / allocated / unique in bytes.

| Mode | Grouped | Unclassified | Scan |
| --- | --- | --- | --- |
| Normal | 452,620,138 / 452,646,304 / 452,646,304 | 451,000,200 / 451,011,136 / 1,008,192 | 903,620,338 / 903,657,440 / 453,654,496 |
| Bypass | 452,620,120 / 452,638,112 / 452,638,112 | 451,000,218 / 451,019,328 / 1,016,384 | 903,620,338 / 903,657,440 / 453,654,496 |

**The strongest contrary evidence** is that the nested target also went
from absent in Cargo Review to a potential unit. The plan went from one
potential unit to two. A recognized layout says nothing about project
ownership. Preserve descriptive evidence and grouping with a visible warning,
keep Review off, and never infer an opaque tool location from its name.

## Missing measurements

**L4 reaches Largest Files independently.** The [query][largest] checks
regular kind, threshold and path, with no metadata requirement. The existing
100 MB threshold hid both controls. Entering `t`, `0`, Enter returned the
genuine empty file and the four-byte regular entry with denied metadata.
Both modes reported one permission issue, incomplete totals and two query
rows summing to zero.

| Surface | Observed at zero |
| --- | --- |
| Largest Files | `2 files · 0 B`, no global `INCOMPLETE` tag. [Shared rows][rows] showed `! ≥ 0 B` for denied and `0 B` for empty. |
| Details | [Size unavailable][details] for denied, allocated `0 B` for empty. |
| Other views | Overview and Explorer flagged incompleteness. Explorer and Search still showed the denied size as `≥ 0 B`. Selection reported a mark without metadata and unknown size. |

A lower-bound glyph helps distinguish the rows but cannot justify a ranked
match. Disable Largest Files until its query requires measured files, with
tests for zero, positive thresholds, counts, totals, both links, issues and
incomplete results. Independently require the retained row renderer to print
`unknown` for an unmeasured leaf, keep measured zeroes and directory lower
bounds, and show incomplete coverage in Search. The separate [CLI L4
correction](README.md#l4--missing-sizes-can-look-like-real-zeroes--affects-two-file-rankings)
must also cover top limits and JSON. No reporting code changed here.

## Release gates for Option B

The driver experiment intentionally left the existing UI intact. A visible
offer, an internal request and a native action are different observations.

| Action | Offer and dispatch in the harness | Minimum preview guard |
| --- | --- | --- |
| Read-only Cargo Review | Header and help list Review. Tab from Artifacts, `7` and `p` opened a real plan. The dedicated fixture produced two potential and one blocked unit, with two Review selections independent of one ordinary mark. No live request until `L`. | Defer because of the extra cache candidate and cleanup-oriented workflow. Filter header, cycling in both directions, numeric shortcuts and [contextual entry][context] including details. Guard [plan preparation][prepare] before query dispatch. |
| Live inspection | Summary offered `L`. One press sent one [worker request][inspect] to a counted stub. The [native Linux branch][live] returns unavailable. | Hide the hint and help, reject `L` before submission and keep the native backend disconnected. Hiding Review alone leaves a latent route. |
| Manual deletion | Selection said unavailable, footer omitted `W`, help still advertised permanent deletion. [`W` returned early][manual] even with a mark. No preparation or execution. [Native enablement][enable] requires a Darwin provider on macOS arm64. | Retain that boundary. Remove deletion/report instructions and reject shortcuts before preparation. No factory, issuer, executor or new confirmation path. |

Use one list of available views for [cycling and switching][switch], header,
help and direct shortcuts. Skip 3 and 7 without renumbering, guard the file
query too, and test narrow layouts. Reject bare invocation, zero paths,
`--probe` and unsupported flags before preparing dependencies. Keep the
bypass on every rescan. Replace the [macOS privacy prompt][progress], APFS
clone note and Apple silicon deletion message with Linux-appropriate
slow-storage, sharing and read-only guidance. Remove default-target examples
from Linux help. The APFS container note is unreachable with unavailable
volumes and would need changing for Option C.

**Smallest native terminal suite.** Adapt the [macOS PTY cases][pty] after
binary dispatch exists. Reuse the [bounded PTY helper][helper] with a
temporary project, empty tool path and synthetic home. The [manifest][manifest]
restricts signal handling to macOS and the screen parser to macOS arm64.
Separate portable PTY primitives from those assumptions and Darwin fixtures.

1. Start `explore .`, wait for a fixture name and changed terminal modes,
   mark it, exercise `3`, `7`, `p`, `L` and `W`, check help and cycling.
   Require no restricted page, prepared request or mutation. Quit with `q`
   and exit 0. Pair screen checks with harness dispatch counters.
2. Send raw Ctrl+C at a known idle frame and expect exit 130. Cover active
   cancellation with a gated child and then `q`. Send SIGTERM separately
   and expect 130. On each exit verify termios, cursor, alternate screen
   and bracketed paste, with bounded waits.
3. Reuse the [redirected stderr cases][redirect] for quit and SIGTERM.
   Test piped stdin, piped stdout and `TERM=dumb` separately. Explicit
   exploration must fail before terminal setup with a useful diagnostic,
   no report and no escape bytes in redirected streams.

No real terminal, native Linux filesystem provider or OS signal delivery was
exercised by this harness. Linux PTY restoration remains a release gate.

## Four scopes, one set of prerequisites

All four need the [read-only provider and contract tests](README.md#next-implementation-task),
ext4 qualification, byte-preserving CLI dispatch, Linux help, unsupported
route guards, cancellation, redirected streams and real binary tests.
Effort below estimates incremental work after the provider. Confidence refers
to feasibility on the evidence available today. A and B each add to scan
independently. C extends B.

| Scope | Developer value | Incremental work by module | Effort / confidence | Verification gap and ongoing cost | Independent cuts |
| --- | --- | --- | --- | --- | --- |
| Scan only | One-shot directory totals, scripting and JSON v1 | `main` and `cli` routing, signals and diagnostics. Reuse scanner and report. | Small / high | Native text/JSON agreement, partial exits and byte paths. Maintain binary and schema tests. | Everything interactive and all ranking can wait. |
| A · add `files PATH…` | Rank individual files for scripts | `cli` and `report` measured-row eligibility, counts, limits and JSON regressions | Small / high after L4 | Denied vs empty, sorting, links, threshold and top limits. Maintain a second report contract. | Ship independently of B. Its fix cannot qualify the TUI query. |
| B · add `explore PATH…` | Compare nested and linked paths, investigate across projects, retain marks after rebuilds | `cli` launch, `tui::driver` bypass, `app` and views for capabilities, uncertainty and label scope, session signals and PTY tests | Medium / high for portable workflow, medium for release | Real PTYs, weak identities, cancellation with slow I/O, label interpretation. Maintain key routing, terminal recovery and platform-specific screens. | Remove ranking, Review, live and deletion now. Artifacts and label filters can be hidden together if context misleads. Scan can ship alone. |
| C · add bare invocation, defaults, registered labels and capacity | Machine-wide orientation without known roots | `main`/`cli` defaults, `targets` Linux registry and bounded config readers, `classify` provenance, platform mount and capacity queries, Overview and disk copy | Large / low | Distro and XDG layouts, config safety, mount namespaces, quotas and shared space. Maintain registry evidence and filesystem-specific reporting. | Gate defaults, registered context and capacity separately. Probes and all execution remain outside. |

**Why include B now?** Scan alone can show large siblings. It cannot keep a
cross-directory selection, explain link sharing within it and compare a
second snapshot without asking the developer to reconstruct that comparison.
The most expensive uncertainty specific to B is terminal safety. If the PTY
suite fails, action guards leak requests, or unmeasured rows still imply
measured zeroes, ship scan alone. If users interpret cache labels as cleanup
recommendations, withhold labels and Artifacts first. Revisit the entire
explorer if users can solve the task just as easily with scan.

**One next task.** Build and qualify the Linux directory provider with
dispatch disabled, using the [existing acceptance criteria](README.md#next-implementation-task).
No terminal or discovery work is required for that task.

**Early-user check.** After the gates pass, recruit four source builders
across Debian/Ubuntu and Fedora, including Cargo and Node projects. Record
distro/version, architecture, project filesystem and whether birth time is
available. Start with qualified x86-64 glibc local ext4 systems. Record other
combinations separately as unqualified. Alternate which command comes first.
Ask each person to find a large build, compare two paths, rebuild independently
and explain the rescan and any lost marks. Record time, errors, interpretation
of unknown sizes and cache labels, and whether read-only browsing solved the
problem. Collect no personal paths. Reconsider B if most prefer scan or
need automatic discovery to finish.

[main]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/main.rs#L110-L126
[dispatch]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/cli/mod.rs#L402-L445
[launch]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/cli/mod.rs#L597-L678
[driver]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/tui/driver.rs#L268-L394
[registry]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/targets/observation.rs#L124-L201
[settle]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/tui/mod.rs#L626-L657
[overview]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/tui/views/overview.rs#L226-L248
[accounting]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/docs/accounting.md#selection-accounting-explorer
[shutdown]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/tui/mod.rs#L196-L211
[opaque]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/classify/engine.rs#L533-L557
[groups]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/docs/accounting.md#grouped-accounting-classification-rust-3a
[largest]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/tui/query.rs#L488-L513
[rows]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/tui/views/explorer.rs#L148-L177
[details]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/tui/views/details.rs#L176-L192
[context]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/tui/app.rs#L1164-L1176
[prepare]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/tui/review.rs#L484-L531
[inspect]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/tui/mod.rs#L252-L266
[live]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/tui/live.rs#L29-L44
[manual]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/tui/sweep.rs#L725-L765
[enable]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/tui/sweep/worker.rs#L282-L290
[switch]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/tui/app.rs#L1705-L1755
[progress]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/tui/views/progress.rs#L127-L138
[pty]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/tests/tui_pty.rs#L50-L139
[helper]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/tests/support/pty.rs#L97-L177
[manifest]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/Cargo.toml#L33-L45
[redirect]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/tests/tui_pty.rs#L816-L862
