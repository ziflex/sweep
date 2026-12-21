# Working on Sweep

Sweep is a local storage analyzer for developer machines. **macOS and Linux
are equal product targets.** Aim for equivalent workflows using each system's
native APIs, checks and terminology. Record a gap's reason and what would
close it in [project status](README.md#status-and-contributing). Keep proposed
targets separate from tested support and published packages.

## What can change storage

Scanning, reports, marks, discovery, classification, policy, planning and
Cargo Review are read-only. Providers and live observers have no mutation
API. Measuring or recognizing an artifact grants no permission. Only manual
Sweep can delete, and Sweep owns the operation. Never delegate cleanup to
a command, tool or application.

Two private native adapters can dispatch removal: the macOS arm64
explorer on writable local APFS and the Linux explorer on writable local
ext4 without case folding. Each session binds its protection policy to
its own adapter. Another adapter or filesystem needs its own narrowly
reviewed [guard changes](docs/execution.md#guarding-the-native-operation)
and disposable confined native tests. Read the
[execution contract](docs/execution.md) before changing this path.

- Only `tui::sweep` can request one-shot authorization from the private
  issuer. For ordinary marks, require a rendered prompt with Cancel
  selected, a deliberate focus change and Enter after Delete is shown
  as focused. Bind the request to the current scan, selection revision
  and exact membership. Preserve root, home and system protections.
  Verify live ancestry, identity, membership and filesystem boundaries
  before effects. Each consumed step allows at most one descriptor-relative
  call.
- Respect cancellation. Retain outstanding results through terminal teardown,
  distinguish partial and unknown effects, and require refresh after execution.
  Never present stale figures as current or reuse a grant.
- **Cargo Review cannot authorize deletion on either OS.** [Plans](docs/planning.md)
  describe one snapshot. Keep handles within their plan. [Live evidence](docs/qualification.md)
  covers only the requested selection and observation interval. Quiet process
  checks cannot prove absence. Reject stale results after selection or scan changes.

## Where to work

Start with the [component map](docs/architecture.md#components). Keep
`main` and `cli` thin and `tui::app` pure (messages in, effects out).

- **Scanning and reports** — Before changing the scanner or storage, read
  [ownership and lifecycle](docs/architecture.md#ownership-and-lifecycle)
  and the [storage model](docs/architecture.md#storage-model). One coordinator
  owns mutable scan state. Publish one immutable result before reporting
  completion. Bound work and resources, propagate cancellation and keep results
  deterministic across schedules and worker counts for the same observation.
  Browse, sort and filter in memory. Display limits never curtail traversal.
  Rendering reads prepared rows without I/O, sorting or starting workers.
- **Identity and accounting** — Distinguish [traversal, namespace and allocation](docs/architecture.md#three-identities).
  Never descend through discovered symlinks or bypass mount checks. Preserve
  missing metadata as unknown and incomplete totals as lower bounds. Revalidate
  marks by path and identity on rescan, explain drops and disclose uncertain
  sharing. Back [accounting](docs/accounting.md) claims with experiments or
  documented limitations. Never promise reclaimable bytes.
- **Platform and discovery** — Isolate native calls, select implementations at
  [composition points](docs/architecture.md#platform-boundaries) and keep shared
  logic portable. Preserve Linux's [`O_PATH` checks](docs/architecture.md#identity-verified-reads-platformlinux)
  before opening a directory. Prefer safe Rust on both systems. Follow the
  [unsafe inventory](docs/architecture.md#unsafe-inventory). Use bounded,
  non-executing [configuration reads](docs/targets.md#configuration-read-contract)
  of verified regular files. Supervise and bound opt-in `--probe` queries.
  External tools can have side effects.
- **Classification and policy** — [Labels](docs/classification.md#adding-or-changing-a-rule)
  require typed evidence and provenance. [Policy](docs/policy.md) states
  consequences and prerequisites. Protected descendants restrict their
  ancestors, including across nested roots. Uncertainty cannot establish safety.
  Keep both layers pure. Document rules and [sources](docs/research/sources.md)
  with status and applicability. Test determinism and include positive and
  negative controls.
- **Explorer** — Keep one [terminal owner](docs/tui.md#terminal-safety-and-signals)
  and bounded restoration on every exit. Follow the [selection](docs/tui.md#selection-contract)
  and [Review rescan](docs/tui.md#rescan-behavior) contracts. Separate explicit
  rescans, live inspection and mandatory post-operation refresh.

## Checks by change

Use the [pinned toolchain](rust-toolchain.toml). For prose and comments,
check links and anchors, run `git diff --check` and review the full diff for
behavior changes. A docs edit needs no local privileged fixtures, benchmarks
or release rehearsal. For code, run the affected suites first, then the
routine checks on a suitable host.

```sh
cargo fmt --all --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-targets
cargo build --locked --release
```

Keep all [CI jobs](.github/workflows/ci.yml) and required test discovery
intact. Report skips, pending checks and host limitations. Test new behavior
with `MemFs` or disposable fixtures. Synchronize with gates or barriers.
Tests must never rely on developer data, installed tools or sleeps. Keep
private paths and file contents out of docs, tests and commit messages.

| When changing | Required coverage and procedures |
|---|---|
| Traversal, aggregation, cancellation or concurrency | Add [scanner regressions](tests/scanner.rs), including worker determinism and bounds on new concurrency. See [benchmarks](docs/performance.md#setup) for performance work. |
| Native platform code | Follow [host and fixture procedures](docs/architecture.md#native-verification), including Linux mount teardown. |
| Output and explorer | Follow [JSON compatibility](docs/json-output.md#versioning-and-compatibility-rules), review golden diffs and use [harness and PTY checks](docs/tui.md#testing-the-explorer). |
| Policy | Keep the [policy test matrix](docs/policy.md#test-matrix) and [evidence requirements](docs/policy.md#evidence) intact. |
| Live inspection | Run [observer tests](docs/qualification.md#regression-map) and follow the [Linux process and filesystem prerequisites](docs/qualification.md#linux-regression-map). |
| Manual removal or its guards | Run `cargo test --locked --test readonly`. Test effects only in a [verified disposable sandbox](docs/execution.md#reproduction). |
| New or renamed portable library tests | Review each invariant, update exact IDs and native-only rationales in the [Miri inventory](docs/miri.md#changing-tests) and run `python3 scripts/miri.py --check`. Preserve full native and sanitizer coverage. |
| Dependencies or toolchain | Justify new dependencies in [architecture](docs/architecture.md#technology-decisions), run `cargo deny check`, review licenses, then update and check [third-party notices](docs/release-build.md#third-party-notices). Resolve obligations only with the license material. |
| Packaging or release | Follow [candidate verification](docs/release-build.md), [local rehearsal](docs/release-build.md#local-package-rehearsal), [archive controls](docs/release-build.md#archive-contract) and the [release workflow](docs/release-build.md#unsigned-github-release) when applicable. |

## Rust conventions

Before submitting Rust changes, make a [readability pass](docs/rust-style.md).
Read from the caller's entry point, check declaration order and paragraph
breaks, and explain exceptions. Run `python3 scripts/style.py` alongside
strict Clippy. After `git fetch origin main`, run
`./scripts/style-spacing.sh check --base origin/main`. The
[spacing script](scripts/style-spacing.sh) installs the pinned CLI under
`target/` on first use. Missing blank lines at changed boundaries block PRs.
The Clippy style audit, A001 and full-tree spacing findings stay advisory.

Use Rust 2024, rustfmt, typed errors (`thiserror`) and explicit cancellation.
No global mutable state. Never use `unwrap`, `expect` or `panic!` on paths
reachable from user input outside tests. Explain why in comments.
Keep Sweep synchronous, local and dependency-conscious. No async runtime,
daemon, database, plugin framework or speculative abstraction layers.

The [Go prototype in PR #1](https://github.com/ziflex/sweep/pull/1) is the
CLI and JSON compatibility reference. Do not modify, merge or delete it.
