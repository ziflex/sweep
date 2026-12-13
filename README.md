# Sweep

Find out which projects, build outputs and tool caches take up space on your Mac.
Sweep scans in parallel, then lets you explore the results in your terminal.
Jump from a large directory to the files inside it, see why Sweep recognizes an
artifact and compare storage across projects without scanning again.

**Sweep is read-only.** No command or key deletes, moves or changes your files.

## Install from source

Sweep is a native Rust application for **macOS on Apple silicon**. You need
Apple's Command Line Tools (or Xcode), [rustup](https://rustup.rs/) and Cargo
on your `PATH`. The declared Rust minimum is 1.100. These commands use
the project's pinned toolchain.

```sh
rustup toolchain install 1.100.1 --profile minimal
cargo +1.100.1 install --locked --git https://github.com/ziflex/sweep sweep
sweep version
```

This builds the current default branch. Cargo normally installs the executable
in `~/.cargo/bin`. For a local checkout, run `cargo build --locked --release`
and use `./target/release/sweep`. See [installation and removal](docs/cli.md#installation).

## Quick start

Run `sweep` in a terminal to discover common developer storage, including
package stores, Xcode data, application support folders and caches. To start
with your own projects, replace `~/Developer` below with a directory you use.

```sh
sweep explore ~/Developer
```

Press **3** to find large files, **6** to see storage by ecosystem, or **i**
to inspect an entry. Press **q** to quit. For a report you can read or script,
try these commands.

```sh
sweep scan ~/Developer --depth 1 --top 10
sweep files ~/Developer --min-size 0 --top 10
sweep artifacts ~/Developer
sweep scan ~/Developer --json
```

Piping bare `sweep` prints a report on the default targets. Use
[the command reference](docs/cli.md) for filters, multiple roots and exit codes.

## Explore a scan

```text
 sweep  1  Explorer  3  4  5  6  7                      allocated · sort size ↓
 ~/Developer
         Size                 % Type  Label            Name
       1.1 MB █████▊      57.2% dir   rust/project~    tool/
     802.8 KB ████▏       41.5% dir   rust/project~    app/
      20.5 KB ▏            1.1% dir   node/project~    web/
       4.1 KB              0.2% dir                    unknown/
          0 B              0.0% link                   link
 ↑↓ move · Enter open · ← up · Space select · s/S sort · m measure · / filter ·…
```

*Terminal capture from a generated workspace, with colour and blank rows removed.*

| View | Try this |
| --- | --- |
| **1** Overview | Compare requested locations, volumes and incomplete results. |
| **2** Explorer | Move with the arrows, open with Enter, go up with ←. Use `s` to change sort order and `S` to reverse it. |
| **3** Largest files | Press `t` to change the 100 MB threshold. Enter `0` to include small files. |
| **4** Selection | Mark entries with Space and compare totals. A folder and its selected children count once. |
| **5** Search | Press `F` to search across the scan. Use `/` to filter a directory or `f` for more filters. |
| **6** Artifacts | Open a group, inspect its sources, or press `u` to find unclassified storage. |
| **7** Review | Inspect potential Cargo build directories and what might prevent their cleanup. |

Sweep recognizes layouts such as Rust `target`, Node.js `node_modules` and
Python environments. Details (`i`) show the evidence behind a label. A `~`
marks an inference and a `?` marks ambiguity. Entries without enough evidence
stay unclassified.

Use `m` to switch measurements, `r` to rescan, `?` for help and Esc to go back.
The [explorer guide](docs/tui.md) covers all controls.

## Read the numbers

- **Allocated** counts the blocks reported for each path. Hard links can count the same file more than once.
- **Logical** measures apparent length. A sparse file can look much larger than its allocation.
- **Unique** counts a hard-linked allocation once across the scan. It cannot predict how much space deletion would free. Links outside the scan, APFS clones, snapshots and purgeable space complicate that estimate.

A **≥** marks a lower bound. If Sweep cannot examine part of a tree, the
measured total may be smaller than the actual total. See [storage accounting](docs/accounting.md).

## Review Cargo build output

Run `sweep plan ~/Developer` for a snapshot report. Include the project
directory so Sweep can see both the manifest and evidence inside `target`.
Only recognized, fully observed whole Cargo units can become candidates.

In the explorer, press **7**, select a potential unit with **Space**, then
press **V**. Review has its own selection. The estimate considers all
observed hard links across the selected units, including units hidden by filters.

Press **L** in the summary to inspect the selection live. Sweep checks the
current entries, tool locations and their sources, relevant roots and aliases,
protected content and filesystem boundaries. It checks process resources for
use of the selected files and directories. A change can require a new scan.
An open file can block a unit. Even if Sweep observes no use, it cannot
rule out writers or confirm that an application has stopped.

Press `x` to cancel inspection. Results describe the observation interval
and never authorize deletion. See [planning](docs/planning.md) and
[live inspection](docs/qualification.md).

## Privacy and access

- Scanning and classification use names and metadata. Sweep resolves parent components of requested paths, reports a final symlink as a link and does not descend through links it encounters. It stays on the same filesystem by default.
- To locate tools, Sweep can read supported Go, npm and Homebrew configuration files up to 1 MiB each. For these files it can follow and recheck symbolic links. It uses only location settings. Sweep drops the file buffers after parsing and retains no unrelated settings. Reports can include sensitive paths.
- Sweep runs no external tools by default. Optional `--probe` queries can run Go, npm or Homebrew, which may have side effects. [Target discovery](docs/targets.md) describes the limits.
- macOS can deny access or pause for consent. Full Disk Access may help with some locations. Prompts and permission errors can still occur. Sweep never requests elevated privileges. Ctrl+C can stop a scan and leave partial results.

## Status and contributing

Sweep is at **0.1.0**. Prebuilt distribution is planned. macOS on Apple
silicon is the current product target. Linux runs portable verification only.
Windows is unsupported. Broader platform support is future work.

- **Using Sweep** · [CLI](docs/cli.md) · [Explorer](docs/tui.md) · [Classification](docs/classification.md) · [JSON reports](docs/json-output.md)
- **Contributing** · [Project guidelines](AGENTS.md) · [Architecture](docs/architecture.md) · [Policy](docs/policy.md) · [Performance](docs/performance.md)

[Report an issue](https://github.com/ziflex/sweep/issues) with `sweep version`,
your macOS version, terminal and steps to reproduce. Use sample paths and
remove private data from reports and captures.

## License

[MIT](LICENSE) © 2026 Tim Voronov.
