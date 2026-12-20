# AGENTS.md

Guidance for people and coding agents working on `sweep`.

## What this project is

A storage analyzer for developer machines (macOS arm64 first), written in
Rust. Reports, planning, Cargo Review and live inspection stay read-only.
Only the native Apple silicon explorer on writable local APFS permits
permanent removal, after explicit confirmation of an ordinary
explorer selection. See [docs/execution.md](docs/execution.md)
before changing it.
Read [docs/architecture.md](docs/architecture.md) before changing the scanner,
the storage model or the platform layer.

A Go prototype exists in ziflex/sweep#1 (`feat/storage-analyzer-foundation`). It
is the behavioural reference for CLI and JSON compatibility; do not modify,
merge or delete it from here.

## Architectural principles (do not violate)

1. **Single source of truth.** CLI reports and the explorer (`tui`) consume
   the same immutable `storage::ScanResult`. Never compute sizes in the
   presentation layer; the explorer's views only read precomputed rows and
   never perform filesystem I/O, start threads or sort while rendering.
2. **Scan once, explore many times.** Exploration works on the in-memory arena;
   depth/top/min-size are *presentation* options and must never truncate a scan.
3. **Read-only by default.** Analysis, reports, selection, discovery,
   planning, qualification and Cargo Review leave storage unchanged. `platform::Provider` has no mutating
   method; `clippy.toml` `disallowed-methods` (denied in `Cargo.toml`) rejects
   every mutating `std::fs`/`rustix` call at compile time, and directories are
   opened `O_RDONLY | O_DIRECTORY`. Tests and examples that build fixtures carry
   a narrowly scoped `#[allow(clippy::disallowed_methods)]`. The sole product
   exception is the single descriptor-relative dispatch in the private Darwin
   removal adapter. Require a consumed executor step, keep the source guard
   and test effects only in a verified disposable sandbox. Only `tui::sweep` may bridge
   an explicit, rendered confirmation to the private one-shot issuer.
   Recheck scan identity, selection revision and exact membership. Preserve
   outstanding results across terminal teardown. Never reuse a grant or
   present stale measurements if the mandatory refresh fails.
4. **Explicit uncertainty.** Unreadable, cancelled or skipped data has a
   `State` and counts in `Stats`; totals of incomplete subtrees are lower
   bounds. Never turn "could not read" into zero or "empty".
5. **Ownership, not locks.** The coordinator thread exclusively owns
   `ScanBuilder`; workers send owned listings over a per-scan channel and never
   touch scan state. `ScanBuilder::finish` consumes the builder; `ScanResult` has
   only `&self` accessors. Do not add `Mutex`/`RwLock`/interior mutability to
   scan state.
6. **Bounded resources.** One fixed worker pool per `Engine`, no
   thread-per-directory, open directories ≤ workers (on Linux each worker
   also holds one `O_PATH` descriptor while it opens a directory, so
   descriptors ≤ 2 × workers), the frontier holds paths only. New concurrency needs a test that bounds it.
7. **Platform isolation and `unsafe`.** OS-specific code lives in
   `src/platform/darwin` and `src/platform/linux` (plus
   `src/platform/localtime.rs` and the shared `src/platform/signals.rs`).
   Other modules stay OS-agnostic and testable with `testkit::MemFs`; they
   receive `platform::Platform` as a value and never test the build target. `unsafe` is allowed only in `src/platform/darwin`
   and `localtime.rs` (`src/platform/linux` forbids it and never falls back
   to weaker link or mount checks), one operation per block (`multiple_unsafe_ops_per_block`), each
   with a `// SAFETY:` comment (`undocumented_unsafe_blocks`), and listed in the
   unsafe inventory in architecture.md.
8. **Identity over names — three identities, never conflated.** *Directory
   traversal* identity is `(dev, ino)` (overlap, nested roots, "already
   visited"). *Namespace-entry* identity is a directory's traversal identity or,
   for a non-directory, `(parent directory (dev, ino), stored entry name)`
   (root duplicates, binding of nested file roots: distinct hard links are
   distinct entries). *Allocation* identity is `(dev, ino, birth time)` and is
   the only key for `unique_bytes`. Never compare paths or fold names; never
   follow symbolic links.
9. **Measurement ≠ policy.** The scanner and the target registry say *what is
   there and how big it is*; they never say *what may be deleted*. No
   "disposable"/"safe" flags in the registry.
10. **No process execution by default.** Tool probes run only with `--probe`,
    supervised without helper threads, in their own process group, killed and
    reaped on exit, timeout, oversized output or cancellation.
11. **Determinism.** Same filesystem → same output regardless of worker count or
    scheduling. Sort children by name bytes; break ties by path.
12. **No invented metadata.** A provider never returns `Meta` built from
    attributes the kernel did not report: missing required bulk attributes are
    re-examined with `fstatat`, and an entry that cannot be examined is
    `unreadable` without identity or size (architecture.md, *Bulk attribute
    contract*).
13. **Cancellable lifecycle.** Target discovery, existence checks and root
    resolution run on the engine's pool (`Engine::run_blocking`,
    `Engine::resolve`), never as synchronous filesystem calls on the CLI
    thread. A `done`/`Complete` progress snapshot means the immutable result
    already exists.
14. **Safe configuration reads.** Configuration files go through
    the bounded readers in [target discovery](docs/targets.md#configuration-read-contract). Require regular
    files (checked before opening and on the descriptor), non-blocking
    open, size limits with rejection rather than
    truncation, valid UTF-8, never executed.
15. **One terminal owner.** Only the explorer's UI thread owns the terminal,
    through `tui::terminal::Session`: every terminal change is recorded before
    it is attempted and undone exactly once by `Session::restore` (guard,
    owner-thread panic hook or `TuiSlot::emergency_restore`), on the
    session's own descriptor, never via stdout/stderr locks or a redirected
    stderr. Claiming restoration is not completing it: other callers wait
    for the outcome and never report success early; a claim refuses further
    terminal operations (init steps, frames) and waits for one in flight;
    every wait for another thread is bounded, and an incomplete restoration
    is reported as failed, never as done. A panic on any other thread must not touch the terminal or print
    into the interface; background threads catch their panics and report
    them as errors, and the session keeps their messages for after
    restoration. Every exit path drops the runtime (`Runtime::shutdown`:
    cancel, invalidate, close, ignore late read events) before the guard.
    A dispatched Sweep retains its result outside this guard until displayed
    or for at most the bounded shutdown wait; an unreported native call is
    reported as an unknown outcome, never as cancelled or without effect.
    Never join a thread that may be blocked in a kernel call, and never
    spin on a disconnected channel.
16. **Selections and sharing follow identity.** A selection survives a rescan
    only where the same path still names the same object (kind, allocation
    identity, parent); it is never transferred to a renamed entry or another
    hard link, and every dropped entry has a stated reason derived from both
    the requested roots (with their status) and the materialized trees;
    uncertainty is reported as uncertainty ("not examined"), never as
    "missing" or "outside the scope". Sharing figures
    come from `storage::LinkGroup` (one allocation-identity definition, never
    an `nlink > 1` filter) and keep observed, inferred and uncertain sharing
    apart.

17. **Classification is evidence, not policy.** `classify` labels what a scan
    contains from registered locations, documented layouts, project markers and
    naming conventions, with the evidence and a confidence
    (recognized/inferred/ambiguous); it never reads file contents or
    credentials, never runs `git` or build tools, never traverses again, and
    never says what may be deleted: no "safe", "disposable", "stale" or
    "reclaimable" in rules, reports, JSON or the explorer. Unknown is a
    first-class result (unclassified), never guessed. Grouped figures reuse the
    scan's per-entry accounting: the groups plus the unclassified storage equal
    the scan totals. Every rule is documented in docs/classification.md with its
    source; verification status is stated (`codex-unverified`, observed, ...).
    Evidence is **typed**: a rule's described entry and every marker,
    signature or corroborating child must have scanned metadata of the
    documented kind (never a symbolic link, never an entry without
    metadata); names alone never suffice. Paths resolve to entries only
    through `storage::locate` (every tree and matched requested root, most
    specific first); context from a location outside the scan carries its
    provenance and is at most `inferred`. Inclusive group figures are computed
    for the selection being reported, never precomputed before filtering.
18. **Policy states consequences, never permission.** `policy` assesses
    classified entries (disposition, impacts, preconditions, typed reasons)
    from a static table bound to classification **rule ids**, never to
    kinds; a rule without a policy is `unknown`. It is pure (no filesystem,
    process, Git, thread or environment access) and nothing it returns
    authorizes anything: unknown or ambiguous evidence is never affirmative,
    a protected descendant always dominates its ancestors (in its tree and
    across nested roots, through `storage::locate::attachments`),
    incomplete observation cannot establish the absence of protected
    content, contextual labels never qualify an enclosing artifact, and
    every affirmative result requires live revalidation. Disposition,
    capability (`native`/`coordinated`/`unsupported`), cleanup unit and
    effects are separate, and none of them is authorization; selecting a
    descendant never selects its enclosing unit, and an unresolved unit is
    never `native`. Evidence states its claims, tool family and the exact
    releases it applies to (never generalized from one observed release);
    experiments without established isolation are
    `uncontrolled-observation`. Everything derived from a scan
    (`Classification`, `Summary`, `Analysis`, `Assessor`, `Plan`) is
    bound to exactly one `ScanResult` by `ScanIdentity`, never by counts,
    paths or generation numbers. `classify` never imports `policy`. Every
    policy is documented in docs/policy.md and its evidence in
    docs/research/sources.md, with its status and applicability.
19. **Native-only cleanup.** Sweep owns every cleanup operation it may ever
    perform. It never delegates cleanup to an external tool, command or
    application, directly or indirectly (`claude purge`, `codex plugin
    uninstall`, `git worktree remove`/`prune`, `cargo clean`, `npm cache
    clean`, an application's delete action). What tools do themselves is
    research-only `Lifecycle` evidence: no method, no execution surface,
    never part of an assessment, never recommended in place of sweep's own
    operation.

20. **Planning is snapshot review.** `plan` consumes one immutable scan and
    its classification through the policy assessor. Candidate handles and
    selections belong to one plan instance. The initial profile admits
    complete, directly observed, recognized Cargo whole-artifact units only,
    with no filesystem boundary or competing observation. No live requirement
    is satisfied by scanning. Estimate release using all links to the
    selected allocations, independently of scan-wide unique attribution.
    Report uncertainty, keep filters outside accounting, and publish only a
    finished plan. The output is descriptive and has no execution surface.

21. **Qualification records interval-scoped evidence.** Only inspect explicitly
    selected potential Cargo handles in their owning scan, plan and request.
    Never promote a blocked unit, treat quiet process coverage as absence, or
    reuse a report for execution. Keep native metadata inspection read-only
    and on a bounded worker. Compare full observed ancestry, raw namespace
    names, strong allocation identities, policy context and boundaries.
    Preserve every candidate and incomplete requirement. See
    [docs/qualification.md](docs/qualification.md).

No async runtime, plugin framework, daemon, database or speculative abstraction
layers. New dependencies need a reason recorded in architecture.md and must pass
`cargo deny check`.

## Layout

See the table in docs/architecture.md. Rule of thumb: logic goes in
`scanner`/`storage`/`report`/`targets`/`classify`/`policy`/`plan`; explorer state and interaction go in
`tui` (`tui::app` is pure: messages in, effects out); `cli` only wires;
`main.rs` is thin.

## Commands

The toolchain is pinned in `rust-toolchain.toml`.

| Task | Command |
|---|---|
| Build | `cargo build --locked --release` |
| Isolated arm64 candidate | `python3 -B scripts/release_candidate.py` ([scope and checks](docs/release-build.md)) |
| Local package rehearsal | `python3 -B scripts/release_candidate.py --package DIR` (fresh DIR outside the checkout; [rehearsal](docs/release-build.md#local-package-rehearsal)) |
| Unsigned GitHub release | [Version tag workflow](docs/release-build.md#unsigned-github-release) (draft with ZIP and checksum, manual publication) |
| Third-party notices | `python3 -B scripts/release_candidate.py --check-notices` |
| Format | `cargo fmt` (verify: `cargo fmt --check`) |
| Lint | `cargo clippy --locked --all-targets --all-features -- -D warnings` |
| Tests | `cargo test --locked --all-targets` |
| Darwin long tests | `cargo test --test darwin -- --ignored` (reads `/usr`, `/Library/Apple`; metadata only) |
| Linux provider tests | `cargo test --locked --test linux` (permission cases run only as a non-root user) |
| Linux process observer tests | `cargo test --locked --test linux_processes` (permission cases run only as a non-root user; the restricted-procfs case is ignored and run by CI in a PID namespace and with `hidepid=invisible`) |
| Linux mount suite | `sudo scripts/linux_mounts.sh setup DIR "$(id -u):$(id -g)"`, `SWEEP_LINUX_MOUNTS=DIR cargo test --locked --test linux -- --ignored`, `sudo scripts/linux_mounts.sh teardown DIR` |
| Benchmarks | `cargo bench`; `scripts/bench.sh` for the Go/du comparison |
| Bench smoke | `cargo test --benches` |
| Dependency policy | `cargo deny check` |
| Miri (portable library) | `python3 scripts/miri.py` ([qualification and inventory](docs/miri.md)) |
| Update goldens | `UPDATE_GOLDEN=1 cargo test --test report` / `--test tui` (review the diff!) |
| Explorer pty tests | `cargo test --test tui_pty` and `cargo test --test probe_pty` (macOS arm64 and Linux; `-- --ignored` adds bare `sweep`, which reads system default targets) |
| Linux CLI smoke | the *CLI smoke* step of the `linux` job in `.github/workflows/ci.yml` (release binary on the checkout; `targets` and `disk` read metadata only) |

## Verification requirements before a change is done

* fmt, clippy `-D warnings`, all tests and the release build pass locally.
* Dependency or toolchain changes update `packaging/third-party.toml` and
  keep `--check-notices` green. Review the license files of every new
  crate, and never mark an obligation resolved without its license
  material. Changes to packaging keep `scripts/test_release_archive.py`
  green and its fixtures synthetic: never execute a fixture binary.
* For each new or renamed portable library test, review its invariant and
  update the exact ID in `scripts/miri.txt`. Run `python3 scripts/miri.py --check`
  to compare with Linux Miri discovery. Keep full native workloads and
  explain native-only coverage in the inventory.
* New behaviour has tests that use `tempfile` or `MemFs`. Tests must not read
  the developer's real data or depend on installed tools; `tests/darwin.rs`
  creates its own fixtures (the only exceptions are the `#[ignore]` qualification
  tests that read system directories). `tests/linux.rs` likewise; it reads only
  the metadata of `/`, `/proc`, `/proc/self` and `/dev/null`, lists its own
  `/proc/self/fd` and `/proc/self/mountinfo`, and its ignored mount suite
  uses only the fixtures of `scripts/linux_mounts.sh` (including its systemd
  automount, which no test may trigger). The Linux capacity tests
  (`platform::linux::mounts` and the mount suite) also read the `statvfs`
  figures of the local mounts that table lists, never their contents.
  `tests/linux_processes.rs` holds resources in its own re-executed fixture
  children; its whole-system inventories read only what the observer reads
  (procfs `stat`, descriptor and mapping identities, `fdinfo` of reviewed
  objects, `/proc/locks`, the owner of each `/proc/<pid>`), never
  `cmdline`, `environ`, memory or names, and assert nothing about other
  processes beyond coverage counters. The live observer's native tests
  (`platform::linux::live`, `tests/qualification.rs` and the workflow in
  `tests/linux_processes.rs`) need a temporary filesystem whose names the
  observer confirms and that reports birth times; elsewhere (XFS, ZFS,
  overlayfs) they print `skipping:`. CI sets `SWEEP_LIVE_FIXTURES=required`,
  which turns such a skip into a failure. GNU `du` is used by the
  qualification script only, never by a test.
* Concurrency tests use gates/barriers in `MemFs`, not sleeps.
* Explorer behaviour is tested without a terminal through `tui::Harness`
  (real runtime, `Engine<MemFs>`, ratatui `TestBackend`); never set
  `Deps::interactive` in in-process tests (it would put the developer's
  terminal into raw mode). Terminal handling is tested on a pseudoterminal
  in `tests/tui_pty.rs`; faults (panics, failing writers, several sessions)
  are injected by re-executing the test binary in a child mode
  (`SWEEP_PTY_CHILD`), never by hooks in the product.
* Explorer lifecycle changes keep the shutdown tests in `tests/tui.rs` green
  (runtime dropped while discovery, a scan, follow-up work or a query is
  blocked; stopped driver/query threads; repeated runtimes).
* Rule changes keep `rules_are_documented` / `sources_are_inventoried` green
  (every rule id and source appears in docs/classification.md), carry a
  positive and a negative-control test in `src/classify/tests.rs`, and never
  raise confidence beyond the evidence (name-only evidence is never
  `recognized`). Classification output must stay independent of worker count.
* Policy changes keep `builtin_registry_is_valid_and_binds_existing_rules`,
  `policies_are_documented` and `policy_sources_are_inventoried` green, cite
  evidence with its status (never stronger than the research shows), carry a
  positive and a negative-control test in `src/policy/tests.rs`, and keep the
  invariant tests and `tests/policy.rs` (worker-count and root-order
  determinism) green. Never add a permission field or vocabulary. Keep the
  A-tests of docs/policy.md (*Test matrix*), `check_invariants` (every
  `native` result is affirmative, with a resolved unit, local effects and
  fully qualified evidence), the naive cross-tree reference and the
  metamorphic tests green. A `native` capability needs removal-scope
  evidence of at least `experimentally-observed` with stated applicability;
  never add an execution surface to `src/policy`.
* Anything touching traversal, aggregation or cancellation adds a regression
  test in `tests/scanner.rs` and keeps the worker-count determinism test green.
* Changes to the JSON output follow the versioning rules in
  [docs/json-output.md](docs/json-output.md); update goldens deliberately.
* Accounting claims must be backed by an experiment or a documented limitation
  in [docs/accounting.md](docs/accounting.md). Do not assert "reclaimable".
* Never put private paths or file contents in docs, tests or commit messages.

## Style

Idiomatic Rust 2024, `rustfmt`, errors as typed enums (`thiserror`), no
`unwrap`/`expect`/`panic!` on paths reachable from user input outside tests, no
global mutable state, cancellation passed explicitly. Keep comments for the
*why*.

## Interactive cleanup review

Review prepares `plan` on demand, shares the scan arena through
`Plan::build_shared`, and uses only plan-scoped handles and `plan::Selection`.
Review filters and ordinary storage selection convey no cleanup authority.
Background results require current scan/plan identity and selection revision;
never display an old aggregate for a new selection. A completed rescan clears
review; a cancelled rescan keeps the original loaded result and its review.
Keep review's pure tests in the Miri selector and its runtime tests in the
sanitizer gate. Keep live qualification separate from planning. Preserve its coverage,
read-only guard, terminal exit tests and conservative native API interpretation.
