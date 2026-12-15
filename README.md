# sweep

A storage analyzer for developer machines. `sweep` shows where
disk space goes — caches, build artifacts, package-manager stores, Xcode data,
AI-tool state, large files — with honest accounting and explicit statements
about what it could not see.

> **Draft feature in this checkout.** Manual Sweep permanently deletes
> selected entries after interactive confirmation on Apple silicon Macs
> with writable local APFS. The integrated version remains read-only.
> Building this branch enables the draft. Reports, planning and Cargo Review
> stay read-only in both versions. Other Unix systems run the portable tests.
> Native scanning currently requires macOS.

## Install

Requires the Rust toolchain pinned in `rust-toolchain.toml` (rustup installs it
automatically).

```bash
cargo install --locked --git https://github.com/ziflex/sweep sweep
```

or from a checkout:

```bash
cargo build --release        # produces ./target/release/sweep
```

## Usage

```bash
sweep                              # on a terminal: explore the default targets interactively
sweep explore ~/Developer          # explore a directory (scan once, then navigate)
sweep | less                       # redirected: the default-target report (same as `sweep scan`)
sweep scan ~/Developer             # report on a directory
sweep scan ~/Developer ~/.cache    # several; overlapping roots are read once
sweep scan ~/Library/Caches --depth 3 --top 30
sweep scan --min-size 100MB        # hide small entries
sweep scan ~/Developer --sort logical
sweep scan ~/Developer --exclude node_modules   # names/globs match the base name; patterns with '/' match the full path
sweep files ~ --min-size 500MB     # largest files
sweep artifacts ~/Developer        # what the storage is: Rust/Node/JVM/… build output, AI tool state, caches
sweep artifacts --ecosystem rust,node --min-size 100MB --group-by kind
sweep artifacts --unclassified     # where storage that no rule describes sits
sweep plan ~/Developer             # review whole Cargo build directories
sweep plan ~/Developer --json      # measurements, estimates and outstanding requirements
sweep targets                      # list recognized targets and whether they exist
sweep targets --probe              # also ask go/npm/brew for their locations (runs those tools)
sweep disk                         # volume capacity and free space
sweep scan --json                  # machine-readable output
sweep version
```

Bare `sweep` opens the explorer only when stdin and stdout are terminals and
no report option (`--json`, `--depth`, `--top`, `--no-progress`, `--timings`)
is given; otherwise it prints the same report as before. Scripts are
unaffected: redirected output never contains escape sequences.

Sizes are shown in decimal units (1 KB = 1000 B, as Finder does); `--min-size`
accepts `100MB`, `1.5GB`, `64MiB`, … JSON always uses bytes.

### Example

```text
$ sweep scan ~/Library/Caches --depth 1 --top 3
Scanned 495,072 entries in 2.52s (INCOMPLETE - some locations could not be read)

  ALLOCATED     LOGICAL      FILES  LOCATION
 ≥ 101.0 GB   ≥ 99.5 GB    465,393  ~/Library/Caches
    52.3 GB     51.4 GB    248,299    go-build
    37.0 GB     36.8 GB    109,294    JetBrains
     4.0 GB      3.9 GB      4,187    Homebrew
     7.7 GB                           ... 251 more (hidden by --top / --min-size)

 ≥ 101.0 GB   ≥ 99.5 GB    465,393  TOTAL (overlapping locations counted once)
 ≥ 101.0 GB                         of which unique (hard links counted once)

Incomplete scan: 14 locations could not be read. Figures marked ≥ are lower bounds, not zero.
     14  operation not permitted - usually macOS privacy protection; grant Full Disk Access to your terminal to include these
  e.g. ~/Library/Caches/CloudKit: open: operation not permitted
  ...
```

### Interactive explorer

`sweep explore [PATH...]` scans once and opens a keyboard-driven explorer
over the result: overview of the requested locations and volumes, directory
navigation with size bars, three measures (`m`: allocated, logical, unique),
sorting (`s`/`S`), filters (`/`, `f`), whole-scan search (`F`), largest files
(`3`), entry details with the classification evidence (`i`), label
column and filters, an artifacts view (`6`) and a selection (Space) whose totals never double
count. Ctrl+C stops a running scan and lets you browse what was found.
`r` rescans and `?` shows the keymap.

**Manual Sweep (draft)**

1. Press Space to mark files, symlinks or directories. Use `4` to inspect
   the selection. Filters never limit the contents of a selected directory.
2. Press `W` outside Cargo Review to check the selection and read the
   permanent-deletion warning. **Cancel** has focus. Enter or Esc cancels.
3. To proceed, focus **Delete permanently** with → or Tab, then press
   Enter. There is no Trash, undo or rollback. A symlink target stays outside
   the operation unless selected independently.
4. Watch validation and removal. `x` requests a stop after the current
   call. Check the report even if you cancelled. Enter returns to the new
   measurements after refresh. `V` reopens the last report outside Review.

See the [screens and controls](docs/tui.md#manual-sweep) and
[protections and remaining risks](docs/execution.md). Concurrent changes
can cause unexpected permanent loss. Snapshot sizes cannot predict space
released.

### Artifact classification

`sweep artifacts [PATH...]` (and the explorer's *Artifacts* view, key `6`)
says **what** measured storage is: Rust `target/`, Node `node_modules/`,
Gradle and Maven output, Python environments, CMake builds, Xcode
`DerivedData`, Homebrew caches, Playwright browsers, JetBrains caches, Claude
Code and Codex state (sessions, history, config, credentials, plugins, logs,
caches, worktrees), macOS caches and logs, mail, messages, backups, cloud
folders … Every label carries its evidence (registered location, documented
layout, project marker or naming convention) and a confidence (`recognized`,
`inferred`, `ambiguous`); what no rule describes stays **unclassified** and is
reported as such. The groups plus the unclassified storage add up to the scan
total, so nothing is counted twice.

**Recognition is not permission:** a label is never advice. There is no
"safe to delete", "stale" or "reclaimable" anywhere in the output, and nothing
acts on a label. Rules, evidence, sources and limits:
[docs/classification.md](docs/classification.md).

### Cleanup planning

`sweep plan [PATH...]` scans the given paths or your home directory. It
reports recognized Cargo build directories as potential whole-artifact units,
alongside other policy assessments. Reason counts cover the full plan.
Detailed rows prioritize potential units and blocked or excluded Cargo
units. Use `--top 0` to remove the row limit. Scan the project
directory to include its manifest. Estimates account for observed hard
links and leave unresolved cases explicit. Build and writer activity,
live identity, and live contents still require qualification. See
[docs/planning.md](docs/planning.md).

In the terminal explorer, **7 Review** (or `p` from an artifact or its details)
opens read-only cleanup review. Prepare once, inspect candidates and blockers,
select exact units and see selection-local allocation estimates. `D` explains
diagnostics, `V` shows the full selected-unit summary, and Esc returns to
exploration. `x` cancels preparation. In the summary, `L` starts read-only
[live inspection](docs/qualification.md). Review has no deletion action. A completed rescan clears review selection.
Cancelling a rescan keeps the original scan and review.
See [review usage and keybindings](docs/tui.md#interactive-cleanup-review-task-6).

### What the numbers mean

* **Allocated** — what the filesystem reports as allocated (`st_blocks`), the
  figure `du` reports. Sorting defaults to it.
* **Logical** — apparent file length (`ls -l`). Sparse and compressed files
  differ.
* **Unique** — allocated size with each file identity (hard links) counted
  once. It is *not* "exclusive" or "reclaimable" storage.
* **Reclaimable** — *not provided.* APFS clones, snapshots and purgeable space
  make "how much would I free" unknowable from a file walk. See
  [docs/accounting.md](docs/accounting.md).

`≥` means the figure is a **lower bound** because something below it could not
be read. An unreadable directory is never presented as empty.

### Defaults and safety

* Symbolic links are never followed — not inside the tree, and not a requested
  path that is itself a link (it is reported as a link with a warning). A
  directory that is replaced by a link while the scan runs is detected and not
  entered.
* Other filesystems are not entered (`--cross-devices` opts in). APFS volume
  group members and other mount points count as boundaries.
* No other programs are run unless you pass `--probe`; tool locations come from
  environment variables and configuration files
  ([docs/targets.md](docs/targets.md)).
* No elevated privileges are requested. Entries that cannot be read are
  reported and the scan continues.
* Ctrl+C stops a scan with exit status 130. Scan reports can show the partial
  result. The planning command publishes a plan only after it finishes.
  For noninteractive reports a second Ctrl+C terminates immediately.
  During manual Sweep preparation or execution, Ctrl+C requests cancellation.
  Press Ctrl+C while cancellation is pending to quit. After restoring the
  terminal, Sweep waits up to five seconds for a dispatched operation's
  report and warns if the outcome is unknown.
* Diagnostics and progress go to stderr; `--json` output on stdout is always a
  single clean document ([schema](docs/json-output.md)).

### macOS privacy (Full Disk Access)

macOS protects locations such as `~/Library/Messages`, `~/Library/Mail` and
parts of `~/Library/Containers`. Without *Full Disk Access* for your terminal
app, `sweep` reports them as unreadable (`operation not permitted`). Scanning
`~/Library/Containers` / `Group Containers` may also make macOS show an
"access data from other apps" prompt, and reads block until it is answered;
`sweep` shows "Waiting on ..." in its progress line and never answers prompts
for you. Granting Full Disk Access in *System Settings → Privacy & Security*
avoids both. Only metadata (names, sizes, timestamps) is ever read, never file
contents.

## Development

```bash
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets
cargo bench                 # criterion benchmarks
scripts/bench.sh            # Rust vs Go prototype vs du (see docs/performance.md)
```

Documentation: [explorer](docs/tui.md) · [architecture](docs/architecture.md) ·
[accounting](docs/accounting.md) · [targets](docs/targets.md) ·
[JSON output](docs/json-output.md) · [performance](docs/performance.md) ·
[contributor rules](AGENTS.md).

The Go prototype this implementation was qualified against is preserved in
ziflex/sweep#1.

## License

See [LICENSE](LICENSE).
