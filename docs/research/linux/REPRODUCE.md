# Reproduce the Linux feasibility study

[Decision and next implementation task](README.md) · [OverlayFS log](overlayfs.txt) · [tmpfs log](tmpfs.txt) · [Explorer comparison](#linux0a-explorer-comparison)

## Original seven tests

Use a normal, non-root Linux account with Git, a C linker, rustup, Python 3.11 or newer, GNU coreutils and `/proc` mounted. The native controls need `openat2`, `statx` with mount IDs, hard links, sparse files, FIFOs, symlinks, ordinary mode enforcement and a writable scratch directory. Use an executable `TMPDIR` for the test program. The initial build needs access to the pinned toolchain and locked crates or a populated cache. Allow several GiB for build products. No Linux installer, privileged mount setup or changes to the checkout are needed.

Run these commands from the repository root with the assessed commit available
locally. Use a fresh sibling worktree so the original sources and tests stay
at the exact revision under study. The runner verifies that revision and a clean
tree before and after. Several checks expect the limitations of **this revision**,
including the unsupported Linux entry point. Future implementations will need
their own acceptance tests.

```sh
git worktree add --detach ../sweep-study-source edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c
(cd ../sweep-study-source && rustup toolchain install)
python3 -u -B docs/research/linux/run.py ../sweep-study-source --checks
```

To run just the experiments, omit `--checks`. To place the fixtures on a second filesystem, choose a writable parent such as `/dev/shm` on hosts where it is tmpfs.

```sh
python3 -u -B docs/research/linux/run.py ../sweep-study-source --fixtures /dev/shm
```

[`run.py`](run.py) defaults to a temporary Cargo target directory. Set `CARGO_TARGET_DIR` to an absolute scratch directory outside either tree to reuse builds. For cached dependencies the runs also work with `CARGO_NET_OFFLINE=true`. Redirect stdout to capture the observations. Cargo diagnostics go to stderr and may include local paths. Both attached logs contain stdout. Compare the assertions and relations between measurements. Physical allocation, directory lengths, mount layout, available attributes, enumeration order and elapsed times can vary.

## Original experiments A–D

- **A · Current product.** Build the unmodified release binary with `cargo build --locked --release`. Redirect its streams and run with a temporary home and working directory, `TERM=dumb` and no tools on PATH. Test the supported version path, the unsupported commands and a byte that cannot be decoded as UTF-8.
- **B1–B4 · Kernel and library behavior.** The [Rust tests](probes.rs) use the checkout's locked safe `rustix` API. Deterministic fixture transitions separate discovery, rename, reopening, lookup and enumeration. The tests change permissions, create links and remove a freshly created empty directory within their own temporary trees. They restore permissions and let the temporary directories clean themselves up. They inspect metadata at `/`, `/tmp`, `/proc`, `/dev` and `/dev/null`, open directory descriptors at `/tmp` and `/proc` and count only the test process's own descriptors through `/proc/self/fd`. No external directory tree is scanned.
- **B5 · Accounting replay.** Ten fixed metadata samples are compared with `fstatat` and inserted under the synthetic name `/case` using the original `ScanBuilder`. GNU `du` measures only this disposable fixture. The probe checks logical length against independent no-follow metadata, both allocation totals against GNU `du`, the duplicate-link row, JSON v1, base64 raw paths and text escaping. It never supplies a Linux provider to Sweep.
- **C1–C2 · Portable controls.** The real CLI runs in process with `MemFs`, counters for configuration and tool queries, and no interactive terminal. C2 injects the same kind and error observed in B4. It also checks denied directory, missing root and pre-cancelled token behavior. No operating system signal is sent to a scanning Linux executable.
- **D · Existing gates.** `--checks` runs formatting, four portable candidate-checker controls, Clippy with all targets and features under `-D warnings`, locked all-target tests and `scripts/miri.py --native-log`. The last command reconciles ordinary test coverage with the [inventory](https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/docs/miri.md). It does not run the Miri interpreter.

Cargo builds `--lib --example mkfixture` with locked dependencies so the test compiler can find the same `tempfile`, `rustix`, `serde_json` and `sweep` libraries via Cargo JSON. The example is never executed. `rustc --test` compiles the external experiments with warnings denied. They run serially for stable descriptor counts. A–D leave the source unpatched. The separate E comparison below patches only a disposable copy.

## Verification record

The following results are from the original study at the reviewed head. See the [follow-up record](#linux0a-explorer-comparison) for the narrower rerun.

The [ordinary run](initial-test.txt) of `cargo test --locked --all-targets` stopped after 419 library passes and one failure at [`src/targets/probe.rs:311`](https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/targets/probe.rs#L303-L319), `descendant_holding_stdout_does_not_pin_the_probe`. That test requires the background PID to disappear within two seconds. The container had `tail` as PID 1 and exited shell and sleep processes remained as zombies. The [test's disappearance check](https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/targets/probe.rs#L240-L250) cannot distinguish an unreaped zombie from a live process.

To control for that condition, [`reap.py`](reap.py) registers itself as a Linux child subreaper for the test process tree only. It waits for adopted children and passes through the command exit status. It never sends signals, edits tests, filters failures or changes the system init. The exact previously failing test passed under this wrapper and the wrapper collected three orphans. The behavior is consistent with the environment explaining the original failure. This does not qualify Linux tool probes.

```sh
study_dir="$PWD/docs/research/linux"
(cd ../sweep-study-source && python3 -B "$study_dir/reap.py" cargo test --locked --lib \
  targets::probe::tests::descendant_holding_stdout_does_not_pin_the_probe -- --exact)
```

Both filesystem runs passed all seven study tests. In the sandbox the root and `/tmp` were separate mounts of the same device and `/dev/null` was a mounted leaf. The tmpfs run used a different mount namespace to access `/dev/shm`. In that namespace the same-device control was explicitly skipped and `/dev/null` shared its parent mount. The difference concerns namespace layout. It cannot be attributed to the filesystem used for temporary files.

The full controlled run passed **663 tests**, with one intentionally ignored [Cargo layout lab](https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/tests/cargo_layouts.rs#L303-L305), 123 benchmark smoke successes and 420 library test IDs verified. No tests were patched. No Darwin execution, macOS PTY, Miri interpreter, ASan, kernel-version sweep, native ext4/XFS/Btrfs qualification, Linux package or throughput comparison was performed. Existing platform-gated integration binaries can register zero tests on Linux. A green portable suite does not demonstrate real Linux traversal.

After all desired runs, including E below, remove the baseline worktree from the repository root.

```sh
git worktree remove ../sweep-study-source
```

## LINUX.0a explorer comparison

**E · 16 December 2026.** [PR #29](https://github.com/ziflex/sweep/pull/29)
was open and ready for review on `codex/linux-feasibility` at
[`b4181f1`](https://github.com/ziflex/sweep/commit/b4181f1a46a98b0eaec0ee6635bd8ba4cc30f0f5).
Its base and `main` matched the assessed product
[`edd8180`](https://github.com/ziflex/sweep/commit/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c).
The intervening commit added research only. No product drift or published
review threads were present at refresh. F1 accepts the existing Python runner
and child subreaper by maintainer decision. [F2](EXPLORER.md) evaluates the
explicit explorer separately.

Use the clean detached worktree from the first section. Run as an ordinary
Linux user from the research branch. In this run the workspace scratch
directory was a sibling of both checkouts. Replace `out` with another
absolute writable directory outside both trees as needed. The pinned
toolchain and locked crates were cached before enabling offline mode.

```sh
set -eu
out="$PWD/../scratch"
mkdir -p "$out"
export TMPDIR="$out" CARGO_TARGET_DIR="$out/target"
study_dir="$PWD/docs/research/linux"
(cd ../sweep-study-source && rustup toolchain install && cargo fetch --locked)
export CARGO_NET_OFFLINE=true
rustfmt --edition 2024 --check docs/research/linux/explorer.rs
python3 -u -B docs/research/linux/run.py ../sweep-study-source > "$out/baseline.txt"
for attempt in 1 2; do
  python3 -u -B docs/research/linux/run.py ../sweep-study-source --explorer > "$out/explorer-$attempt.txt"
done
cmp "$out/explorer-1.txt" "$out/explorer-2.txt"
sha256sum "$out/explorer-1.txt" "$out/explorer-2.txt"
git -C ../sweep-study-source status --porcelain
git -C ../sweep-study-source rev-parse HEAD
git status --short
git diff --check
```

### How to read E

- `--explorer` runs E instead of A–C. The same [runner](run.py) obtains
  locked rlibs through Cargo and compiles the pinned [TUI test source][fixtures]
  with [explorer.rs](explorer.rs) as a child module in scratch storage.
  This reuses private `fixture`, `dev`, `review_fixture` and assertion helpers.
  Only `linux0a::compare` runs. Each arm starts a new process, home, working
  directory and fresh fixtures. The child receives `TERM=dumb`, nonexistent
  PATH, UTC and C locale. Only synthetic clock and home data enter the TUI.
- Run the unmodified checkout, then a local temporary clone at the same
  verified revision. Check and apply [explorer.patch](explorer.patch).
  The only changed file in the clone was `src/tui/driver.rs`. It logs
  `discover` entry with generation, selects the path bypass at compile time
  with `SWEEP_STUDY_DIRECT`, and sends the matching empty volume completion
  after publication. Build first without the switch, then with it. Both
  use a separate target directory from the baseline. Reverse the patch
  and verify a clean clone before disposal. The baseline revision and
  porcelain checks still bracket each successful run.
- Each `calls` line covers one generation. On untouched code, discovery is
  observed via the one `GOPATH` read per [registry snapshot][inputs]. The
  runner independently counts actual `discover` entries in each patched
  arm and requires agreement for each generation. Clean and instrumented
  normal observations must match exactly. `env` counts all registry keys.
  `config` counts callback attempts including absent files. A synthetic
  `.npmrc` supplies a cache value, `CARGO_HOME` points to `/r/tools` and
  omitted inputs are absent. Only the defaults control requests probes.
  Its three callbacks return no answers and cannot start processes.
- `volume` counts calls before mount deduplication. `opens` is the delta in
  successful `MemFs` directory opens. `same` lines and open counts must match
  between normal and bypass. Assert no further calls while browsing or after
  shutdown. Gates and channel waits use the existing ten-second deadline,
  `settle` allows 20 seconds and the runner limits each child to 90 seconds.
  A cancelled rescan also drains the new volume event because the retained
  result already satisfies `settle`.

### Follow-up verification

Recorded on Debian 13 x86-64 GNU/Linux 6.18.64, glibc 2.41, Python 3.12.14,
Rust 1.100.1, Cargo 1.100.1 and GNU coreutils 9.7. Scratch storage was
OverlayFS. E uses `MemFs` throughout. The [stdout record](explorer.txt)
includes the lockfile and patch hashes. Attempts 1 and 2 were byte-identical,
each with SHA-256
`cd1452cb42ee2cf71fbe77496e96cfcc2a05012cb136d9ed2607fb2be5e7ffbb`.
One copy is retained. Compare the assertions on other hosts, since the
environment header may differ.

| Check | Expected | Observed |
| --- | --- | --- |
| Original command without flags | Unsupported Linux binary, B1–B5 and C1–C2 identifiable | Seven passed. Output through the last case matched [the original OverlayFS log](overlayfs.txt) lines 1–48. |
| E, twice | Clean = instrumented normal, five zero counters for explicit bypass, positive defaults, matching accounting and traversal | Both passed. All 12 explicit generations per bypass arm had zero calls in the five categories. Defaults recorded 1 / 26 / 4 / 3 / 1. |
| Display and lifecycle | No pending or stale capacity, retained cancelled result, bounded exit | Passed. [Case observations](EXPLORER.md) also record the ranking defect and gained Review candidate. |
| Source isolation | One driver file in each temporary clone, original checkouts free of experiment changes | Patch reversal and pinned checkout checks passed on both runs. Only research files changed on the PR branch. |

The following affected baseline checks also ran in the assessed worktree.

```sh
(
  cd ../sweep-study-source
  cargo build --locked --release
  cargo fmt --all --check
  cargo clippy --locked --all-targets --all-features -- -D warnings
  python3 -B scripts/test_release_candidate.py
  python3 -B "$study_dir/reap.py" cargo test --locked --test tui --test scanner --test report
  python3 -B "$study_dir/reap.py" cargo test --locked --lib -- classify:: storage:: tui::
)
```

Build, formatting, Clippy and four checker controls passed. Rust passed
98 TUI, 62 scanner, 25 report and 232 selected library tests (417 total).
Both subreaper commands returned 0 and collected zero orphans. The library
filter excluded 188 tests. The unchanged optional `--checks` path includes
[real subprocess tests][processes] and was deliberately omitted for this
follow-up. No fresh full-suite inventory, Miri interpreter, sanitizers,
tmpfs repeat, native Linux traversal, terminal/PTY, macOS, live inspection
or deletion trials were run locally for E. The original seven-test logs and
full verification record above remain separate.

[fixtures]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/tests/tui.rs#L1-L114
[inputs]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/targets/observation.rs#L122-L155
[processes]: https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/targets/probe.rs#L215-L228
