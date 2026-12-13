# E6 — Genuine Cargo layouts and qualification replay

[Recommendation](README.md) · [E1–E5 on Darwin](experiments.md) · [Admission](admission.md)

**Zero demonstrated executable units.** Four ordinary layouts pass a
useful preliminary structure and link screen. A fifth, deliberately
modified before review, passes the same screen. Even granting the four
clean cases perfect provenance and a quiet machine for the sake of
comparison, the independent Darwin substitution and directory failures
still apply. The fixture's isolation and knowledge of how it was built
are never inputs to an admission decision.

## Method and limits

Run `bash tests/cargo_layout_lab.sh` from a reviewed checkout on Linux
x86-64 with Docker, GNU tar, Python 3 and the pinned Rust toolchain.
The [supervisor](../../../tests/cargo_layout_lab.sh) builds the
[ignored reader](../../../tests/cargo_layouts.rs) first. Only that
executable goes through stdin into a fresh container. The image is pinned
by digest. It receives no repository, host mounts, credentials or sockets.
The container runs without network or capabilities, with a read-only root,
private scratch tmpfs, an unprivileged UID, a PID cap and an init process.
The script checks the empty scratch mount, loopback-only network and
write restrictions, clears the build environment, sets fresh home, temp
and Cargo directories and waits for each offline build in its own session.
The elapsed budget stops new cases between builds. It cannot interrupt a
blocked call. A failed setup, build, observation or assertion invalidates
the run. Never substitute a developer project or a redirected home.

Experimentally observed on Linux x86-64, kernel 6.18.64, tmpfs, Debian
trixie image, Cargo 1.100.1 (`3acc79c0c`), rustc 1.100.1 (`20ddd0171`).
Ten independent synthetic, dependency-free library layouts, no build
scripts, no package downloads, one build job. All builds finished before
review. The workspace has two members. The two configuration variations
use `build.target-dir` and `build.build-dir`, also exercised in the
[pinned Cargo tests](https://github.com/rust-lang/cargo/blob/3acc79c0c841844675bc53a605922dbfc441e750/tests/testsuite/build_dir.rs#L15-L54).
No cleanup operation was run. This supplements E4. It establishes no
Darwin layout frequency, OS semantics, population rate or regeneration
guarantee.

The original reader captured names and no-follow metadata twice, built an arena
with `ScanBuilder`, ran the real classifier, shared plan and selection,
and replayed the second capture through `Request::inspect` for potential
units. It modeled a single project root, clear mount status, equivalent
empty location registry and a quiet inventory. These are **injected
controls**. Neither the Darwin scanner nor live OS visibility, owner or
registry checks ran here. See [E5](experiments.md#e5--qualification-coverage)
for the original Darwin replay constraints.

Under [7a.R1](../../qualification.md#registry-comparison), the reader
independently resolves a synthetic home with no environment overrides
and simulated absent configuration files at review and inspection.
The stable control requires an equivalent registry. Withholding the
live observation must yield an incomplete registry and indeterminate
protected-descendant absence. These remain injected controls. The tables
below retain the [original run](https://github.com/ziflex/sweep/tree/980ec94902134ff4c0736e792eb406194fb30fad/tests).

## Observations

Files count regular names. Groups count distinct device, inode and
nanosecond birth time triples. Multi counts groups with several names
inside that output. Gap counts groups where the output's names disagree
with link counts or scan-wide `LinkGroup` coverage. T and I denote regular
`CACHEDIR.TAG` and `.rustc_info.json`. Shape requires both with only
ordinary debug or release directories beside them, a deliberately narrow
top-level filter for these fixtures. Potential counts whole units.

| Case and output | Files | Groups | Multi | Gap | Markers | Shape | Potential |
|---|---:|---:|---:|---:|---|---|---:|
| Debug | 21 | 19 | 2 | 0 | T I | yes | 1 |
| Release | 15 | 14 | 1 | 0 | T I | yes | 1 |
| Debug then release together | 34 | 31 | 3 | 0 | T I | yes | 1 |
| Workspace debug | 37 | 33 | 4 | 0 | T I | yes | 1 |
| Alternate `other` | 21 | 19 | 2 | 0 | T I | yes | 0 |
| Split `target` | 5 | 5 | 0 | 1 | T | no | 1 |
| Same split build, `intermediate` | 17 | 16 | 1 | 1 | T I | yes | 0 |
| Personal file before build | 21 | 19 | 2 | 0 | I | no | 1 |
| Generated dependency file overwritten before review | 21 | 19 | 2 | 0 | T I | yes | 1 |
| Alias outside output | 21 | 19 | 2 | 1 | T I | yes | 1 |
| Independent project before build | 22 | 20 | 2 | 0 | I | no | 1 |

Both halves of the split have **the same** discrepant allocation.
The planner reported one observed surviving allocation for that selection
and one for the external alias control. Neither another directory nor a
second selection can silently complete a unit. An alternate output can have
both markers without the required project-relative binding.

Nine selections satisfied all four non-process comparisons in the model.
All nine retained two indeterminate process checks and an insufficient
outcome. A pre-existing directory with unrelated material lacked the tag
in these trials. E5 separately shows why requiring a valid tag cannot
solve the problem. The modified case overwrote a regular single-link
dependency file at its original length, keeping its generated name.
Its new timestamps were already part of review. No timestamp forgery
or collision was needed. There was no earlier trusted record to compare.

### What relaxing the rules buys

Count one candidate per project layout, never the split intermediate
directory as a second candidate. These are successive filters applied to
the observed rows, not probabilities or implementation results.

| Filter | Remaining cases | Interpretation |
|---|---:|---|
| Current potential unit | 9 of 10 | Alternate location excluded |
| Also require narrow shape | 6 | Personal file, nested project and split target excluded |
| Also require observed internal closure | 5 | External alias excluded |
| Instead require only single-link files after shape | 0 | Excludes all four ordinary builds as well as the modified case |
| Require independent continuity of purpose on the five | 0 demonstrated | Four ordinary cases and the pre-review overwrite cannot be distinguished by those filters |

The most permissive counterfactual would let prior designation establish
purpose, tolerate unlocalized process gaps and rely on last-check flags.
Even if all five had a valid prior designation, the overwrite could follow
designation and precede review. Removing the continuity requirement would
admit that risk. Independently, a closed substitute or a late child could
still disappear. This alternative trades away preservation and exact
scope, even with *no* detected use. Reject it under D05 and D06.

## Paired controls

On debug, a second unchanged capture passed the four checks. Injecting
one addition, disappearance, replacement, link increase or change-time
difference at a time blocked the unit with the corresponding finding.
Withholding registry evidence left protected-descendant absence
indeterminate. A denied query alone left the outcome insufficient.
With that denial still present, the following injected associations
exercised the actual qualifier on the generated unit.

| Association | Outcome | Writer absence |
|---|---|---|
| Writable descriptor, shared writable mapping | Blocked | Unsatisfied |
| Read descriptor, cwd, unresolved writable mapping | Blocked | Indeterminate |
| Weak match | Insufficient | Indeterminate |

A real read descriptor was held and matched by identity for the reader
control. Its reporting was injected too. Use [7a.1](../cleanup-qualification.md#task-7a1-complete-native-workflow)
for actual process detection. No observation proves continued inactivity.

## Applying the alternatives

These are engineering evaluations of the same cases, without running
destructive operations. A failing early gate does not hide later gaps.

| Proposal | First exclusion on ordinary debug, release, combined and workspace | Other decisive evidence |
|---|---|---|
| A | No independently established per-member history | All four also fail single-link-only. E4 and 7a.1 cannot establish exclusion. |
| B | No closed set of participating clients or whole-tree lock | Split output shares an allocation across boundaries. E4 shows another profile progressing. Purpose and E2/E3 remain open. |
| C | Four pass shape and internal counts, none has independent continuity of purpose | Modified passes both too. Owner, registry, activity coverage and effect-time protections remain unproved. E2/E3 independently defeat checks alone. |
| D | Moving the source has no expected-object comparison | Every layout still needs purpose, private destination, later admission and recovery rules. E3 preserves existing access. |
| E | No independently selectable file under whole-unit policy | Even a separately approved single-link subset could remove a substitute. Leaving directories avoids E2's directory call only. |
| F | Review admits nine potential units | All remain insufficient for execution. No operation is offered. |

Across A–E the alternate location lacks a current unit. The split and
external alias fail internal closure. The personal and nested controls
fail the narrow filter. The modified control defeats reliance on shape
and review alone. A known use or observed change vetoes C independently.
A missing registry proof blocks even a genuinely idle build. Transporting
the laboratory's exclusive environment into an ordinary workstation claim
would invalidate the comparison.
