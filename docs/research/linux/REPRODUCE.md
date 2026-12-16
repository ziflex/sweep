# Reproduce the Linux feasibility study

[Decision and next implementation task](README.md) · [OverlayFS log](overlayfs.txt) · [tmpfs log](tmpfs.txt)

## Run the study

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

## What is being tested

- **A · Current product.** Build the unmodified release binary with `cargo build --locked --release`. Redirect its streams and run with a temporary home and working directory, `TERM=dumb` and no tools on PATH. Test the supported version path, the unsupported commands and a byte that cannot be decoded as UTF-8.
- **B1–B4 · Kernel and library behavior.** The [Rust tests](probes.rs) use the checkout's locked safe `rustix` API. Deterministic fixture transitions separate discovery, rename, reopening, lookup and enumeration. The tests change permissions, create links and remove a freshly created empty directory within their own temporary trees. They restore permissions and let the temporary directories clean themselves up. They inspect metadata at `/`, `/tmp`, `/proc`, `/dev` and `/dev/null`, open directory descriptors at `/tmp` and `/proc` and count only the test process's own descriptors through `/proc/self/fd`. No external directory tree is scanned.
- **B5 · Accounting replay.** Ten fixed metadata samples are compared with `fstatat` and inserted under the synthetic name `/case` using the original `ScanBuilder`. GNU `du` measures only this disposable fixture. The probe checks logical length against independent no-follow metadata, both allocation totals against GNU `du`, the duplicate-link row, JSON v1, base64 raw paths and text escaping. It never supplies a Linux provider to Sweep.
- **C1–C2 · Portable controls.** The real CLI runs in process with `MemFs`, counters for configuration and tool queries, and no interactive terminal. C2 injects the same kind and error observed in B4. It also checks denied directory, missing root and pre-cancelled token behavior. No operating system signal is sent to a scanning Linux executable.
- **D · Existing gates.** `--checks` runs formatting, four portable candidate-checker controls, Clippy with all targets and features under `-D warnings`, locked all-target tests and `scripts/miri.py --native-log`. The last command reconciles ordinary test coverage with the [inventory](https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/docs/miri.md). It does not run the Miri interpreter.

Cargo builds `--lib --example mkfixture` with locked dependencies so the test compiler can find the same `tempfile`, `rustix`, `serde_json` and `sweep` libraries via Cargo JSON. The example is never executed. `rustc --test` compiles the external experiments with warnings denied. They run serially for stable descriptor counts. There is no platform implementation, dependency edit, applied patch, installation or release artifact.

## Verification record

The [ordinary run](initial-test.txt) of `cargo test --locked --all-targets` stopped after 419 library passes and one failure at [`src/targets/probe.rs:311`](https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/targets/probe.rs#L303-L319), `descendant_holding_stdout_does_not_pin_the_probe`. That test requires the background PID to disappear within two seconds. The container had `tail` as PID 1 and exited shell and sleep processes remained as zombies. The [test's disappearance check](https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/src/targets/probe.rs#L240-L250) cannot distinguish an unreaped zombie from a live process.

To control for that condition, [`reap.py`](reap.py) registers itself as a Linux child subreaper for the test process tree only. It waits for adopted children and passes through the command exit status. It never sends signals, edits tests, filters failures or changes the system init. The exact previously failing test passed under this wrapper and the wrapper collected three orphans. The behavior is consistent with the environment explaining the original failure. This does not qualify Linux tool probes.

```sh
study_dir="$PWD/docs/research/linux"
(cd ../sweep-study-source && python3 -B "$study_dir/reap.py" cargo test --locked --lib \
  targets::probe::tests::descendant_holding_stdout_does_not_pin_the_probe -- --exact)
```

Both filesystem runs passed all seven study tests. In the sandbox the root and `/tmp` were separate mounts of the same device and `/dev/null` was a mounted leaf. The tmpfs run used a different mount namespace to access `/dev/shm`. In that namespace the same-device control was explicitly skipped and `/dev/null` shared its parent mount. The difference concerns namespace layout. It cannot be attributed to the filesystem used for temporary files.

The full controlled run passed **663 tests**, with one intentionally ignored [Cargo layout lab](https://github.com/ziflex/sweep/blob/edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c/tests/cargo_layouts.rs#L303-L305), 123 benchmark smoke successes and 420 library test IDs verified. No tests were patched. No Darwin execution, macOS PTY, Miri interpreter, ASan, kernel-version sweep, native ext4/XFS/Btrfs qualification, Linux package or throughput comparison was performed. Existing platform-gated integration binaries can register zero tests on Linux. A green portable suite does not demonstrate real Linux traversal.

After the optional checks, remove the temporary worktree from the repository root.

```sh
git worktree remove ../sweep-study-source
```
