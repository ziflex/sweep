# Sweep V1 product readiness

**NO-GO for a public production release.** The analyzer is useful today
from source on the tested Apple silicon Mac. Both installation paths work.
The current binary is unsuitable for direct publication, and two user-facing
messages can lead people to misread incomplete results or grant broader
access unnecessarily. Resolve the four P1 items below before V1.

Assessed 2026-12-13 against [main at f66f5182ba67](https://github.com/ziflex/sweep/commit/f66f5182ba6736234152a425879ccd08775b486b).
The assessed package is **0.1.0**. There is no tagged candidate.
The public repository had no GitHub releases or tags at baseline. The
launch criterion assumed here is a verified prebuilt arm64 download for
people without Rust. A source build can be evaluated independently.

| Decision | Basis |
| --- | --- |
| Source installation and evaluation · **GO** | Fresh Git and checkout installations, version, uninstall, six report kinds, all seven explorer views and native inspection worked on macOS 26.7.3. [Verification record](verification.md) |
| Measured performance · **GO for sampled workloads** | 583 ms median scan time for 224,693 synthetic entries, 37.44 MiB median peak RSS. Navigation and search remained responsive. [Method, timings and limits](performance.md) |
| Native download · **NO-GO** | No qualified artifact. The local binary embedded build paths and failed the local distribution assessment. No browser-download launch or older macOS qualification. [Archive trial and proposed pipeline](distribution.md) |
| Cleanup execution · **Deferred** | The product can review and inspect selected units read-only. Execution adds no requirement to this release. [Live evidence limits](../../qualification.md#process-coverage) |

## What ships in the current source

| Surface | Verified scope and owning evidence |
| --- | --- |
| Native application | Rust 2024, MIT © 2026 Tim Voronov. [Manifest](../../../Cargo.toml), [lockfile](../../../Cargo.lock), [license](../../../LICENSE) and [binary](../../../src/main.rs). Product target is macOS arm64. Linux verifies portable modules. Windows is unsupported. No Intel support claim. |
| CLI and reports | [Commands and arguments](../../cli.md) match the [parser and dispatch](../../../src/cli/mod.rs) with help discrepancies recorded below. The JSON envelope stays at 1 for scan, files, artifacts, plan, targets and disk. [Golden checks](../../../tests/report.rs) include prototype compatibility. |
| Explorer | [Seven views](../../tui.md#keymap) from one measured snapshot. Navigation, search, filters, largest files, details and ordinary selection work without rescanning. Explicit rescan and live inspection perform fresh observations. |
| Discovery and classification | [47 registered targets](../../../src/targets/registry.rs) and [181 rules](../../classification.md#rule-inventory), ruleset 4. Environments, supported configuration and optional probes locate tools. Labels carry typed evidence and confidence. Unclassified bytes stay visible. Rule tests enforce documented IDs and sources. |
| Accounting | [Per-path allocation and length, hard-link attribution and uncertainty](../../accounting.md). Selection recomputes sharing within its scope. Neither scan-wide unique bytes nor Review estimates predict physical release. |
| Review | [Policy](../../policy.md), [planning](../../planning.md) and [qualification](../../qualification.md) separate evidence, consequences, estimates and current observations. The only selectable profile covers potential whole Cargo build outputs. Inspecting the full selection rechecks namespace, protection, mounts, registry, relevant root relationships and process use. No execution or authorization surface. |
| Verification and delivery | [CI](../../../.github/workflows/ci.yml) covers macOS arm64, Linux portable tests, Cargo Deny, exact Miri and macOS ASan. No release workflow, prebuilt archive, project changelog or published crate. The [contributor guide](../../../AGENTS.md) covers local verification. |

## Finding register

No open P0 was reproduced in this assessment. The P1 entries describe
specific work needed for a responsible launch. R5–R7 can follow it. The
documentation correction is tracked separately to distinguish what this
change resolves. Reproduction steps use the [isolated workspace](verification.md#repeatable-workspace).

| ID and priority | Component and evidence | User impact | Correction and acceptance |
| --- | --- | --- | --- |
| R1 · P1 | CLI diagnostics. `demo_sweep scan "$h/denied/inside/file" --json` before restoring permissions produces an inaccessible root and warns that **0 locations** could not be read. A missing root also produces the zero count. [CLI finish](../../../src/cli/mod.rs) counts unreadable tree nodes only. | Someone monitoring stderr sees a misleading count even with an incomplete document. Inaccessible roots can exit 0. | Describe unavailable roots separately from unreadable entries or omit the invalid count. Test missing, inaccessible, child-denied, mixed and default-target cases across scan-based commands. Require diagnostics consistent with root status and completeness while retaining schema and exits. |
| R2 · P1 | Access guidance. Induce EPERM using the [restricted default roots](verification.md#repeatable-workspace). The [text hint](../../../src/report/text.rs) advises granting Full Disk Access to include them. These denials were imposed by a separate sandbox. | The instruction implies a remedy that may be ineffective and grants broad access. | Make the explanation conditional, preserve the reason and suggest narrower scope. Test EPERM and EACCES independently. No message should promise that permission changes remove prompts or ensure coverage. |
| R3 · P1 | Release engineering. [Trial binaries](verification.md#installation-and-executable) from both install paths contain the build home prefix. The ZIP preserved it. | Publishing a developer build can disclose local build paths. | Produce releases in a clean environment with path remapping. Check the final binary and archive entries against actual home, checkout and cache paths. Require zero matches and keep debug artifacts separate. |
| R4 · P1 | Native distribution. The [local ZIP](distribution.md#native-archive-trial) retained mode and passed smoke tests, but its executable has an ad hoc signature and `spctl` returned 3. No tested download, supported OS floor or release job exists. | People without Rust lack a verified installation path. A locally runnable binary gives no assurance of first launch after download. | Qualify one signed and notarized archive using the [proposed pipeline](distribution.md#release-pipeline-proposal). Verify a normal download, checksum, launch, scan, uninstall and documented OS range on clean Macs. Record offline behavior and publish no unsupported claim. |
| R5 · P2 | Discoverability. Compare `scan --help` with `scan PATH --json`. Report help describes twice the CPUs capped at 16, while [the engine](../../../src/scanner/mod.rs) caps at 8. `files --probe` accepts an unused flag. [Explorer help](../../../src/tui/views/help.rs) omits live `L` despite the summary footer. | Users misjudge defaults or miss inspection. The new guides provide the correct behavior. | Align help with actual defaults and discovery, show `V` → `L` and cancellation in help, and describe the Review “release” figure as an estimate. Pin help text and test the route on a narrow terminal without changing flags. |
| R6 · P2 | Terminal fallback. Run bare `sweep` with both streams on a `TERM=dumb` PTY under isolation. It chooses the report but emits two ESC sequences for progress on terminal stderr. At 36×9 the explorer clips the minimum-size hint. | Control bytes or incomplete resize advice can confuse users. Redirected streams stayed clean. | Suppress progress control codes for dumb terminals and lead with the minimum size on small displays. PTY tests should show plain output and readable 40×10 guidance at 36×9. |
| R7 · P2 | Contributor verification. With `TMPDIR` in a fresh directory under `/private/tmp`, [the Review PTY test](../../../tests/tui_pty.rs) waits for `/target` in Blocked and times out. The same test passed under Darwin's registered temporary tree. | Custom temporary paths can create an unrelated test failure. | Give the test an explicitly blocked fixture or select the intended category from observed status. Require both temporary layouts to pass while preserving terminal and nonmutation assertions. |
| D1 · P1, corrected here | User documentation. [Baseline README](https://github.com/ziflex/sweep/blob/f66f5182ba6736234152a425879ccd08775b486b/README.md) placed Review after the license, called live checks future work and overstated file-read, permission and output guarantees. | Users could miss the feature, misunderstand configuration access or rely on absent JSON after interruption. | The [new introduction](../../../README.md), [CLI reference](../../cli.md) and canonical guides cover actual behavior. Recheck commands, captures, links, cancellation and synthetic configuration controls when behavior changes. |
| D2 · Deferred | Product scope. [Current profile](../../planning.md#profile-and-scope) and [platform entry point](../../../src/main.rs) restrict eligibility and native scanning. | No deletion, additional cleanup profiles, arbitrary topology support or Linux/Windows product. Analysis remains independently useful. | Keep these limits explicit. Require a separately approved scope and evidence before changing any claim. Leave execution decisions D01–D13 untouched. |

## Ordered V1 backlog

1. **Correct R1 and R2.** Test the human and scripted failure paths together.
   Preserve exit codes, path semantics and existing lower-bound accounting.
2. **Prepare the release build (R3).** Freeze the [CLI and schema commitments](distribution.md#compatibility-and-release-notes),
   record reproducible build inputs and verify path hygiene on the packaged bytes.
3. **Qualify delivery (R4).** Rehearse one native candidate with release notes,
   supported OS evidence and a normal first download. Repeat acceptance on
   the final revision. Require green PR checks and explicit maintainer approval
   for publication.

Reassess GO after these three steps. Keep R5–R7, Homebrew and optional
attestations outside the critical path. No scanner redesign, wider performance
campaign or execution-safety decision is needed for this backlog.
