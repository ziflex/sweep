# Release build verification

[Readiness decision and findings](README.md) · [Distribution](distribution.md)

Measured on 2026-12-13 at [f66f5182ba67](https://github.com/ziflex/sweep/commit/f66f5182ba6736234152a425879ccd08775b486b).
Apple M2 Max, 96 GiB, APFS, macOS 26.7.3 (25G342), arm64, Rust and Cargo
1.100.1. Results below are firsthand local observations unless marked as
test coverage or historical data. These are engineering walkthroughs.
No first-time-user study, personal workspace or installed application dataset
was used.

## Installation and executable

The [manifest](../../../Cargo.toml) sets `0.1.0`, Rust 2024, `rust-version = "1.100"`, MIT, a library and the default `sweep` binary. The
[toolchain](../../../rust-toolchain.toml) pins 1.100.1 with Clippy and rustfmt.
The release profile uses thin LTO, one codegen unit and line tables.
[Build metadata](../../../build.rs) uses Git HEAD, the commit date and rustc,
with explicit commit and date overrides available. The date describes the
commit. Outside a Git checkout those Git fields can be absent.

Reproduce from the repository root on Apple silicon with rustup on PATH.
Run the snippets in order in a fresh shell. Stop if a step fails. Keep
the executable available for the walkthrough before uninstalling it.

```sh
lab=$(mktemp -d /private/tmp/sweep-check.XXXXXXXX)
mkdir "${lab:?temporary directory required}/home" "$lab/git" "$lab/local"
rustup toolchain install 1.100.1 --profile minimal
CARGO_HOME="$lab/cargo" CARGO_INSTALL_ROOT="$lab/git" \
  cargo +1.100.1 install --locked --git https://github.com/ziflex/sweep sweep
cargo build --locked --release --bin sweep --example mkfixture
cargo install --locked --path . --root "$lab/local"
b="$lab/git/bin/sweep"
"$b" version
"$lab/local/bin/sweep" version
file "$b"
xcrun vtool -show-build "$b"
otool -L "$b"
codesign -dv --verbose=2 "$b"
codesign --verify --strict "$b"
```

The Git command tracks the default branch. For a later replay append
`--rev f66f5182ba6736234152a425879ccd08775b486b` before the package name
and use that checkout for local builds. For fresh toolchain verification,
set `RUSTUP_HOME` to a separate empty directory before installing Rust.
Use `cargo uninstall --root "$lab/git" sweep` and repeat for `"$lab/local"`
when done.

- The Git install started with empty Cargo home and install root, downloaded
  dependencies and completed in 68 s. The checkout install took 52.4 s.
  These single observations include different caches and concurrent work.
  Both produced `sweep 0.1.0 (commit f66f5182ba67, 2026-12-13) rustc 1.100.1 macos/aarch64`.
  Both uninstall tests removed the executable. Cargo warns about PATH.
  The previous README's exact `cargo install --locked --git https://github.com/ziflex/sweep sweep`
  also installed and uninstalled successfully from a third empty root
  with stable resolving to 1.100.1. The explicit toolchain avoids depending
  on the caller's default outside the checkout.
  A clean rustup root also installed the explicit 1.100.1 minimal toolchain.
- The Git binary was 3,926,952 bytes. Checkout build and install were
  3,925,720 bytes each. The Git binary was executable (0755), Mach-O arm64,
  deployment target 11.0, SDK 27.2. Direct dependencies were Apple's
  libSystem, libobjc, Foundation and libiconv. The load command alone cannot
  establish an oldest supported macOS. No older system was exercised.
- Both installed binaries contained the local build home prefix. Check by
  testing membership of its encoded bytes in each executable and logging only
  the boolean. The Git binary also contained the temporary Cargo prefix.
  File paths can remain in compiled code even with limited debug information.
  See [archive checks](distribution.md#native-archive-trial).

## Repeatable workspace

Use a fresh empty directory under `/private/tmp`. The ordinary macOS
per-user temporary directory is itself a registered location with different
policy context. This setup models two Cargo projects sharing an allocation,
a Node.js project and unknown data. Only fixture setup writes files.

```sh
h="${lab:?run the installation first}/home"
p="$h/Developer"
mkdir -p "$p/app/target/debug" "$p/tool/target/debug" "$p/web/node_modules/.bin" \
  "$p/unknown" "$h/Library/Caches/demo" "$h/denied/inside"
touch "$p/app/Cargo.toml" "$p/tool/Cargo.toml" "$p/web/package.json" \
  "$p/app/target/CACHEDIR.TAG" "$p/tool/target/CACHEDIR.TAG" "$h/denied/inside/file"
head -c 800000 /dev/zero > "$p/app/target/debug/product.bin"
head -c 300000 /dev/zero > "$p/tool/target/debug/product.bin"
ln "$p/app/target/debug/product.bin" "$p/tool/target/debug/also.bin"
head -c 18000 /dev/zero > "$p/web/node_modules/payload"
head -c 100 /dev/zero > "$p/unknown/raw"
ln -s "$p/app" "$p/link"
head -c 133 /dev/zero > "$h/Library/Caches/demo/item"
printf 'cache=~/npm\nunrelated=fixture-only\n' > "$h/.npmrc"
chmod 000 "$h/denied/inside"
demo_sweep() {
  env -i HOME="$h" PATH=/usr/bin:/bin TERM=xterm-256color GOENV=off \
    HOMEBREW_CACHE="$h/brew-cache" HOMEBREW_PREFIX="$h/brew" "$b" "$@"
}
demo_sweep scan "$p" --json
demo_sweep scan "$p" "$p/app" "$p" --workers 1
demo_sweep files "$p" --min-size 0 --top 10
demo_sweep artifacts "$p" --group-by kind
demo_sweep plan "$p" --json
demo_sweep scan "$h/denied" --json
demo_sweep explore "$p"
chmod 700 "$h/denied/inside"
```

The shell recipe recreates the layout. The measurement harness used Python
to generate fixed-length payloads and to compare relative names, identities,
modes, link counts, sizes, modification times and file hashes before and
after the unchanged-workspace runs. The comparisons passed. The two drift
controls intentionally change fixture inputs between observations.

**Isolation for default targets.** A synthetic home alone still leaves
absolute system targets. Run bare commands only on a disposable runner or
under verified restrictions. For the local test each child used an empty
environment with the settings above, a fixture working directory and an
executable outside the blocked paths. A temporary macOS sandbox denied
`file-read*` on `/Users`, `/Library/Caches`, `/Library/Logs`,
`/private/var/folders`, `/private/var/tmp`, `/opt/homebrew`,
`/private/etc/homebrew` and a fixture control file. Before scanning, an
allowed fixture lookup succeeded and the control returned EPERM. The four
fixed roots appeared inaccessible. No unrestricted
default-target scan ran locally. Real macOS privacy prompts, cloud hydration,
slow network mounts and privileged mount changes remain unverified.

## CLI and interface observations

The installed Git binary passed 91 CLI invocations including short and long
help, `help COMMAND`, reports, bad inputs and negative controls. Separately,
16 runtime examples from the README and [CLI guide](../../cli.md) passed,
including real PTY launches and the `jq` filter. The independent installation
checks cover the remaining setup commands.

| Scenario | Observed outcome |
| --- | --- |
| Bare launch | A terminal opened Overview. One synthetic cache, four inaccessible roots and 42 absent targets were distinguished. A pipe produced a text report. Bare `--json` selected scan. |
| Explicit and multiple roots | The project tree had 21 entries, 10 files and one symlink. Repeating the root and adding its child kept 21 entries with scanned, covered and duplicate statuses. Default workers were 8, explicit `--workers 1` reported 1. |
| Accounting | The restricted demo reported 1,933,312 allocated and 1,130,496 unique bytes. The 802,816-byte difference was one hard-linked allocation. The child symlink was a link. Requesting the link gave a warning. A request through its parent spelling `link/target` resolved to `app/target`. |
| Discovery | 47 targets. No unrelated synthetic configuration marker appeared in stdout or stderr. Controlled stand-ins recorded zero launches by default and for `files --probe` and explicit `scan --probe`. With applicable `--probe`, `targets` and `artifacts` each queried Go, npm and Homebrew (two Homebrew calls). `plan --probe` returned 2. |
| Reports | All six kinds parsed separately at schema 1 with diagnostics separate. No ESC bytes reached redirected output in the matrix. `disk` returned the APFS volume. Invalid sizes, globs, flags and sort keys returned 2. `version` worked, `--version` returned 2. |
| Incomplete scope | Missing and denied fixtures were exercised across all four scanning reports. Missing returned 1 with a document. Denied traversal returned 0 with `complete: false`, an unreadable child and lower bounds in the scan report. A denied parent during root resolution also demonstrated finding R1. |
| Exclusion | Excluding `web` reduced entries to 16. The normal scan was complete within that scope. `plan` marked it incomplete. Display limits kept totals. |
| Classification and planning | The unfiltered partition reconciled. Ruleset 4 reported 181 rules. Kind, confidence, location, ecosystem, unclassified and size filters worked. Two whole Cargo units were potential, CLI selection was empty. |
| Navigation | Enter and `h` opened and left the largest project. `i` opened details. `m`, `s` and `S` changed measure, key and direction. `/app` hid four entries. `c` cleared the filter. Space and `4` showed the 802.8 KB selection with an outside link. |
| Finding files | `3` initially found no files over 100 MB. `t` then `0` showed ten. `Fproduct` returned two matches. `6` followed by Enter showed recognized build outputs and overlapping subtree sizes. |
| Review | `7` and `D` showed candidate and diagnostic views. Ordinary selection did not select a unit. One unit estimated up to 303.1 KB and the other zero on its own. `A` then `V` showed up to 1.1 MB together because the selection now included both links. |
| Live multi-root | Request `app`, `tool`, `tool/target` and `app` again. `7 A V L` reported two relevant and two separate requests per unit. Registry and root context matched. Both units had insufficient evidence because writers and application stop were indeterminate. |
| Positive use and drift | Holding the tool output open for reading in the test driver blocked that unit and left writers indeterminate. In a separate run, changing the fixture npm cache setting and adding one tool output blocked both units, reported changed registration, and requested a new scan. |
| Cancellation and freshness | `x` during process inspection produced a cancelled report. Repeating `L` during pending work yielded a new completed report. Editing the selection marked previous observations historical. Confirming `r` cleared Review. Interrupting initial traversal left a browsable partial result. Cancelling a large rescan retained the original complete 224,693-entry result. |
| Terminal handling | `explore` without terminal input returned 1 with empty stdout. `TERM=dumb` refused explicit exploration and fell back to a report for bare launch. A 36×9 PTY truncated the size hint. Resizing through 40×10 and 80×24 restored usable listings and details. A 226-character name, Japanese text, tabs, newline and ESC were exercised. APFS rejected the invalid byte fixture, so raw-byte coverage comes from synthetic tests. |

PTY checks used Python's `pty.openpty` and pyte 0.8.2, checking original
terminal attributes after exit and one leave sequence for sessions that
entered the alternate screen. The README capture is the 80×14 Explorer
screen with empty rows omitted. The visible location is synthetic.
No real process arguments, configuration contents or private paths are
published. Interactive pages, footers and help allowed the main navigation
tasks without architectural documentation. Discovering the live action and
interpreting the word “release” in Review required closer reading.

## Additional test coverage

- [Scanner](../../../tests/scanner.rs) and [explorer](../../../tests/tui.rs)
  gated reads exercise stall reporting, continued UI activity, cancellation,
  supersession, historical results and late completions. The actual delay
  of a blocked kernel operation has no measured bound here.
- [PTY tests](../../../tests/tui_pty.rs) exercise signals, panics, blocked
  restoration, rendering and initialization failures, and repeated sessions.
  [Registry](../../../tests/registry.rs), [qualification](../../../tests/qualification.rs)
  and the native process workflow add independent context, process and
  boundary controls. See the [regression map](../../qualification.md#regression-map).
- Local `cargo fmt --all --check`, strict locked Clippy across all targets
  and features, `cargo test --locked --all-targets`, `cargo build --locked --release`
  and `cargo deny check` passed. Ordinary tests used a synthetic home and
  restricted access to local software under `/usr/local`. The successful
  ordinary suite had 654 passes and seven ignored tests excluding re-executed child summaries. It included
  eight [read-only guards](../../../tests/readonly.rs) and bench smoke.
  Cargo Deny 0.22.3 warned about two versions of `syn` and passed all four checks.
  The first PTY run used a nonstandard temporary root. See R7 in the
  [register](README.md#finding-register) for the failure and rerun.
- All five Miri wrapper negative controls passed. The current inventory
  has 360 IDs and selects 305, compared with the historical 294 selected in
  [CI.1](../ci1-miri.md). The [existing gate](../../miri.md) verifies discovery,
  exact execution and full Linux library membership. Hosted conclusions belong
  to the final PR head. No local full interpreter campaign was repeated.
