# AGENTS.md

Guidance for people and coding agents working on `sweep`.

## What this project is

A read-only storage analyzer for developer machines (macOS arm64 first). It
**measures**; later components will classify and clean. Read
[docs/architecture.md](docs/architecture.md) before changing the scanner or the
storage model.

## Architectural principles (do not violate)

1. **Single source of truth.** CLI reports and any future TUI consume the same
   `storage.Result`. Never compute sizes in the presentation layer.
2. **Scan once, explore many times.** Exploration works on the in-memory tree;
   depth/top/min-size are *presentation* options and must never truncate a scan.
3. **Read-only.** Nothing in this repository may create, modify, move or delete
   files in the inspected filesystem. `platform.Provider` has no mutating
   method, and `internal/guard` fails the build if scanner/platform/storage/
   targets/report code calls mutating `os`/`syscall` functions. Adding any
   mutation is a separate, explicitly reviewed feature, not a drive-by.
4. **Explicit uncertainty.** Unreadable, cancelled or skipped data has a `State`
   and counts in `Stats`; totals of incomplete subtrees are lower bounds. Never
   turn "could not read" into zero or "empty".
5. **Bounded resources.** Fixed worker pool, no goroutine-per-directory, no
   unbounded queues of work beyond the traversal frontier, file descriptors ≤
   workers. New concurrency needs a test that bounds it.
6. **Platform isolation.** OS-specific code lives in `internal/platform/darwin`
   (and the build-tagged wiring in `cmd/sweep`). Other packages must stay
   OS-agnostic and testable with `platformtest.MemFS`.
7. **Measurement ≠ policy.** The scanner and the target registry say *what is
   there and how big it is*; they never say *what may be deleted*. No
   "disposable"/"safe" flags in the registry.
8. **Determinism.** Same filesystem → same output regardless of worker count or
   scheduling. Sort children by name; break ties by path.

Do not add a plugin framework, daemon, database or speculative abstraction layers.
Prefer the standard library; the only third-party dependency is Cobra.

## Layout

See the table in docs/architecture.md. Rule of thumb: logic goes in
`scanner`/`storage`/`report`; `cli` only wires; `cmd/sweep` is thin.

## Commands

| Task | Command |
|---|---|
| Build | `make build` |
| Format | `make fmt` (verify: `make fmt-check`) |
| Vet | `make vet` |
| Lint | `make lint` (golangci-lint v2: govet, staticcheck, errcheck, unused, ineffassign, misspell) |
| Tests | `make test` |
| Race detector | `make race` |
| Benchmarks | `make bench`, and `scripts/bench.sh` for the du comparison |
| Everything CI runs | `make ci` |
| Update JSON goldens | `go test ./internal/report -update` (review the diff!) |

## Verification requirements before a change is done

* `make ci` passes locally (gofmt, vet, lint, tests, `-race`, build).
* New behaviour has tests that use `t.TempDir()` or `platformtest.MemFS`. Tests
  must not read the developer's real data or depend on installed tools; the
  `*_darwin_test.go` files create their own fixtures.
* Anything touching traversal, aggregation or cancellation is also checked with
  `go test -race -count=5 ./internal/scanner`.
* Changes to the JSON output follow the versioning rules in
  [docs/json-output.md](docs/json-output.md); update the goldens deliberately.
* Accounting claims must be backed by an experiment or a documented limitation
  in [docs/accounting.md](docs/accounting.md). Do not assert "reclaimable".
* Never put private paths or file contents in docs, tests or commit messages.

## Style

Idiomatic Go, `gofmt -s`, errors wrapped with context, no `panic` outside tests,
no global mutable state, context passed explicitly. Keep comments for the *why*.
