# Portable Miri qualification

Keep a PR in draft while iterating. [CI](../.github/workflows/ci.yml) runs
**Miri (discovery only)** on draft PRs. It checks the selector and reconciles
the inventory with Miri's test list without executing the suite. Both Linux
jobs still check the inventory against passing native tests.

Marking a PR **Ready for review** starts fresh CI even without a new commit.
**Miri (pure modules)** runs the full suite then and whenever a ready PR
opens, reopens or receives a push. Pushes to `main`, nightly and manual CI runs also
use the full suite. The [formula-only exception](release-build.md#what-automation-checks)
still applies to PRs.

Before merging, check the full result on the latest revision. To enforce
this in branch rules, require **Miri (pure modules)**. The draft check has
a separate name so it cannot satisfy that requirement.

## Running locally

Use Python 3 and rustup with the pinned stable toolchain and a nightly that
supplies Miri and rust-src. The command targets Linux even from macOS.
CI uses one [dated nightly](release-build.md#pinned-actions-and-toolchains).
To reproduce its result exactly, install that toolchain and set
`SWEEP_NIGHTLY` to its name. The script then uses it instead of `nightly`.

```sh
rustup toolchain install nightly --profile minimal --component miri,rust-src
cargo +nightly miri setup --target x86_64-unknown-linux-gnu
python3 -B scripts/test_miri.py
python3 scripts/miri.py --check
python3 scripts/miri.py
```

The last command includes discovery. Use `--check` alone for a quick membership
check. Full runs emit libtest JSON events including interpreter timings. Keep
Miri isolation and its normal checking defaults enabled.

## Changing tests

[The inventory](../scripts/miri.txt) is the only selection policy. Each paragraph
starts with a category, a family name and its rationale, followed by one exact
Linux library test ID per line. Add or rename the ID in the same change as the
test. Inspect what the test actually exercises. For a new ownership, borrowing,
indexing, parsing, synchronization or state transition invariant, start with A.

| Category | Review decision |
|---|---|
| A | Run the complete safety-relevant case under Miri. |
| B | Run the safety-relevant case with cheaper setup or an equivalent boundary fixture. Preserve ordinary workloads and check both success and failure paths. |
| C | An ordinary consistency assertion has no distinct interpreter-sensitive invariant. Document the reason and any overlapping Miri test. |
| native | A native-only workload, platform requirement or previously unselected ordinary test. Record its limitation or corresponding portable coverage. |

Discovery must match the full inventory, including C and native. Execution
passes the A and B IDs to one `--exact` invocation. Every ID must start and
pass exactly once. A failed process, ignored test, missing or extra result,
truncated stream or unsuccessful suite fails the job. No shard or optional
aggregate can hide a missing run. The existing Linux job checks the same
inventory against one complete passing library suite from its unfiltered
`cargo test --locked --all-targets` output. Bash pipefail preserves Cargo's exit
status. Keep all native, Darwin, sanitizer and read-only checks in place.

This gate covers Linux **library** tests. Review integration, binary and
platform-specific additions separately. Real files, subprocesses and terminal
sessions require native execution. Isolated probes rejected `localtime_r`,
the scanner fixture's realtime clock and opening the device used for a failed
write. Miri does cover synthetic bulk records, including borrowed names and
malformed offsets. It cannot qualify the Darwin system calls themselves.
The Linux provider's listing buffer and statx record contract run under Miri
through a synthetic directory source; its `openat2`, `statx` and `getdents64`
calls are qualified natively by `tests/linux.rs` and the mount suite.
The default scheduler exercises a subset of possible interleavings. Keep
gated concurrency tests and native ASan coverage.

Nightly libtest's JSON interface is unstable. On a format change, inspect both
discovery and execution, adjust the parser and add a negative control.
Do not remove membership or completion checks to accommodate a new toolchain.

## CI.1 evidence

The [measurement record](research/ci1-miri.md) maps the inventory to observed
costs, explains the exclusions and controls, and compares single-job and
parallel alternatives. Historical measurements never drive selection.
