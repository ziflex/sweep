# Sweep

Find out which projects, build outputs and tool caches take up space on macOS or Linux.
Sweep scans in parallel, then lets you explore the results in your terminal.
Jump from a large directory to the files inside it, see why Sweep recognizes an
artifact and compare storage across projects without scanning again.

Reports, marking and Cargo Review are read-only. The explorer also offers
[permanent deletion](#optional-permanent-deletion) with explicit
confirmation: on Apple silicon with writable local APFS, and on Linux with
writable local ext4.

## Install from source

Install [rustup](https://rustup.rs/) on your PATH and a native linker.
On an Apple silicon Mac, use Apple's command line developer tools or Xcode.
On [x86-64 or arm64 Linux with glibc](docs/cli.md#linux), use your distribution's
C build tools. Scanning needs Linux 5.8 or later with `openat2` and
`statx` mount IDs.

From the root of a [Sweep checkout](https://github.com/ziflex/sweep),
install with the
[pinned Rust toolchain](rust-toolchain.toml) and locked dependencies.
In the checkout, rustup and Cargo read the pin from that file.

```sh
rustup toolchain install &&
cargo install --locked --path . &&
sweep version
```

`sweep version` reports the rustc release that built it. It should match
the pin. Cargo normally installs into `~/.cargo/bin`. See the
[CLI guide](docs/cli.md#installation) for PATH, local builds and uninstall.

## Download for Apple silicon

When a [GitHub Release](https://github.com/ziflex/sweep/releases) lists
`sweep-VERSION-aarch64-apple-darwin.zip` and `SHA256SUMS`, you can install
Sweep without Rust. Download both files from the same release into one
folder. The **Source code** archives that GitHub adds to every release
hold only the source. They need the source install above, and
`SHA256SUMS` does not cover them.

Check the ZIP before you extract or open it. In that folder, run:

```sh
shasum -a 256 -c SHA256SUMS
```

Continue only if it prints the ZIP name followed by `: OK`. On any other
result, stop. Delete both files and do not extract anything. The checksum
detects damaged or changed bytes. It comes from the same page as the ZIP,
so it cannot show who published them.

Then extract the ZIP with `ditto -x -k` as the release notes show, and
follow `INSTALL.txt` in the extracted folder. It installs a copy in
`~/.local/bin`, puts it on your PATH and covers upgrade, rollback and
uninstall (`rm "$HOME/.local/bin/sweep"`).

The download is not signed with an Apple Developer ID and not notarized.
macOS Gatekeeper may refuse to open it. Do not remove the quarantine
attribute or change security settings to get around it. Instead, remove
the blocked copy and use the source install at the same revision. The
release notes and `INSTALL.txt` give the full SHA to use in place of
`COMMIT`. Run the whole block in a folder where `sweep-source` does
not already exist. If a step fails, stop and use a fresh folder for a retry.

```sh
git clone https://github.com/ziflex/sweep.git sweep-source &&
cd sweep-source &&
git checkout --detach COMMIT &&
rustup toolchain install &&
cargo install --locked --path .
```

To see which copy runs first, list every `sweep` on your PATH and check
the commit that `sweep version` reports:

```sh
which -a sweep
sweep version
```

## First exploration

Choose a small project directory and run these commands there. The first
prints a report. The second opens a keyboard-driven view in Midnight.

```sh
sweep scan . --depth 1 --top 10
sweep explore .
```

Run `sweep explore --no-theme .` or `sweep --no-theme` to use your
terminal’s background and ANSI colors. If your terminal or multiplexer
lacks truecolor support, use `export SWEEP_THEME=terminal` to make that
choice stick. See [themes](docs/tui.md#themes) for Paper and Mono.

Use the arrows and Enter to explore. Press `i` for details, Esc to go back
and `q` to quit. No marks or confirmation are needed. Bare `sweep` explores
a broader set of default locations on a capable terminal and can trigger
macOS access prompts. See the [command reference](docs/cli.md) for default
roots, filters, reports and exit codes.

## Explore a scan

| View | Try this |
| --- | --- |
| **1** Overview | Compare requested locations, volumes and incomplete results. |
| **2** Explorer | Move with the arrows, open with Enter, go up with ←. Use `s` to change sort order and `S` to reverse it. |
| **3** Largest files | Press `t` to change the 100 MB threshold. Enter `0` to include small files. |
| **4** Selection | Mark entries with Space and compare totals. A folder and its selected children count once. |
| **5** Search | Press `F` to search across the scan. Use `/` to filter a directory or `f` for more filters. |
| **6** Artifacts | Open a group, inspect its sources, or press `u` to find unclassified storage. |
| **7** Review | Inspect potential Cargo build directories and what might prevent their cleanup. |

If **Coverage** reports unreadable entries, press `e` while browsing to
open [Diagnostics](docs/tui.md#scan-diagnostics). Choose a cause, use `f`
to narrow by requested location, or open **All issues**. Press `i` for
the full path and reason, Enter to visit a recorded entry and Esc to
return. These steps use the scan already in memory.

Sweep recognizes layouts such as Rust `target`, Node.js `node_modules` and
Python environments. Details (`i`) show the evidence behind a label. A `~`
marks an inference and a `?` marks ambiguity. Entries without enough evidence
stay unclassified.

Use `m` to switch measurements, `r` to rescan, `?` for help and Esc to go back.
The [explorer guide](docs/tui.md) covers all controls.

## Read the numbers

**Free now** in Overview and `sweep disk` is what the filesystem makes
available to your account. macOS may also count space it can free
automatically, such as caches. **Estimated for important writes**, when
shown, already includes Free now. Don't add them. Press **?** in Overview
for the full mount paths. See how Sweep measures capacity on
[macOS](docs/accounting.md#free-now-and-macos-availability-rust) and
[Linux](docs/accounting.md#free-now-on-linux-rust).

The scan measures the paths you chose separately.

- **Allocated** counts the blocks reported for each path. Hard links can count the same file more than once.
- **Logical** measures apparent length. A sparse file can look much larger than its allocation.
- **Unique** counts a hard-linked allocation once across the scan. It cannot predict how much space deletion would free. Links outside the scan, reflinks, APFS clones, snapshots and purgeable space complicate that estimate.

A **≥** marks a lower bound. If Sweep cannot examine part of a tree, the
measured total may be smaller than the actual total. See [storage accounting](docs/accounting.md).

## Review Cargo build output

Run `sweep plan .` at a project root for a snapshot report. Include the project
directory so Sweep can see both the manifest and evidence inside `target`.
Only recognized, fully observed whole Cargo units can be selected in Review.

In the explorer, press **7**, select a potential unit with **Space**, then
press **V**. Review has its own selection. The estimate bounds observed file
allocation across the selection, including units hidden by filters. Physical
space released is unknown.

Press **L** in the summary to inspect the selection live. Sweep checks the
current entries, tool locations and their sources, relevant roots and aliases,
protected content and filesystem boundaries. It checks process resources for
use of the selected files and directories. A change can require a new scan.
An open file can block a unit. Even if Sweep observes no use, it cannot
rule out writers or confirm that an application has stopped.

Press `x` to cancel inspection. Results describe the observation interval
and never authorize deletion. See [planning](docs/planning.md) and
[live inspection](docs/qualification.md).

## Optional permanent deletion

Manual Sweep is available only in the native explorer under an ordinary
account, on one of these:

- Apple silicon, writable local APFS;
- Linux on any architecture, writable local ext4 without case folding, as
  a user that is not root and holds no capabilities.

It uses ordinary marks. Cargo Review selections and live observations
cannot start it.

1. Mark entries with Space. Open `4` to check them and remove unwanted
   marks with `-`. **A directory includes hidden and filtered descendants.**
   A symlink mark covers the link itself. Nested marks count once.
2. Outside Review, press `W` to review the loaded scan. Check the roots,
   operation count and warnings. If **Nothing deleted** offers `s`
   **Review remaining**, press it to exclude whole blocked groups, including
   marks inside them. Both reviews use only the snapshot. Scroll to
   **Details** for all paths with repeated reasons. **Cancel** starts
   focused. Enter or Esc cancels and restores the original marks.
3. **Deletion bypasses Trash. There is no backup, rollback or undo.**
   Read the [protections](docs/execution.md#hard-protections) and
   [filesystem risks](docs/execution.md#residual-risks). Pause builds and sync
   before deleting. A concurrent change can cause unintended loss.
   After confirmation Sweep checks the account and home, then verifies
   each entry as it goes. A later failure leaves
   earlier deletions in place. To proceed, use → or Tab to focus
   **Delete**, wait for that focus to appear, then press Enter.
   Resizing resets the choice.
4. Press `x` to request a stop. A running call may still finish. Read the
   report for confirmed removals, failures, uncertain effects and unattempted
   entries. A stop can leave partial changes. An uncertain result can mean an entry was deleted even with zero confirmed removals.
5. **Keep browsing.** As soon as the report appears, press `1` or Enter
   for Overview, or Esc to go back. Sweep clears the old batch and
   refreshes the same locations in the background. Search and mark the
   next batch with Space. Confirmed removals disappear and sizes are
   estimates. Press `V` to revisit the report without losing marks.
6. When refresh finishes, check the marks that survived and press `W`
   for a new review. Cleanup never starts automatically. If refresh stops or
   fails, keep browsing with sizes hidden. Press `r` to retry, or restart
   Sweep if the scanner stopped.

See the [manual Sweep walkthrough](docs/tui.md#manual-sweep) for screens,
cancellation and shutdown behavior.

## Privacy and access

- Scanning and classification use names and metadata. Sweep resolves parent components of requested paths, reports a final symlink as a link and does not descend through links it encounters. It stays on the same filesystem by default.
- To locate tools and personal folders, Sweep can read supported Go, npm, Homebrew and Linux XDG configuration files up to 1 MiB each. For these files it can follow and recheck symbolic links. It uses only location settings. Sweep drops the file buffers after parsing and retains no unrelated settings. Reports can include sensitive paths.
- Sweep runs no external tools by default. Optional `--probe` queries can run Go, npm or Homebrew, which may have side effects. [Target discovery](docs/targets.md) describes the limits.
- Try a narrower scan if access is denied. Permissions, sandboxes and Linux security policies can limit coverage. macOS privacy controls can also pause a scan for consent. See [access limits](docs/accounting.md#access-errors-and-prompts). Sweep never requests elevated privileges. Ctrl+C can stop a scan and leave partial results.

## Status and contributing

Sweep **0.1.0** targets macOS and Linux equally. Both offer source builds,
target discovery, scanning, file rankings, artifact reports, planning, disk
capacity, the interactive explorer with read-only Cargo inspection, and
confirmed manual Sweep. See the
[Linux requirements and command differences](docs/cli.md#linux).
Windows is unsupported.

Manual Sweep on Linux supports writable local ext4 without case folding.
It refuses mount roots, cross-mount entries, read-only mounts and the
[protected system paths](docs/execution.md#hard-protections). For a writable
bind, Sweep checks the selected name and its other visible locations. It
stops if a location is protected, the mapping cannot be verified or the
enclosing mount differs from the scan. See [Linux operation](docs/execution.md#linux-operation).
One implementation serves every Linux architecture. Its confined native
tests have run on the hosts listed under
[tested Linux hosts](docs/execution.md#tested-linux-hosts). CI runs them on
x86-64 and arm64.

**Proposed v1.0 targets** are macOS arm64 and Linux x86-64 and arm64.
Release commitments depend on qualification. Current documentation covers
Apple silicon and Linux with glibc on x86-64 and arm64. Linux CI runs natively
on both architectures. To try arm64 Linux on an Apple silicon Mac, use a
[Linux VM](docs/linux-vm.md). The [download](#download-for-apple-silicon),
when provided, is for Apple silicon. Release notes name the macOS versions tested.

| Open Linux work | What would close the gap |
|---|---|
| Packages | The release workflow builds an Apple silicon ZIP. Provide and verify Linux packaging, license notices and install checks for each distributed target. |
| Cross-device traversal | Define accounting for pseudo-filesystems such as procfs and sysfs and verify boundary behavior before enabling the flag. For now, name each mounted filesystem explicitly. |
| Manual deletion on other filesystems | Linux deletion requires ext4. To add btrfs, XFS or another filesystem, qualify its creation times, mount and subvolume identities and name rules natively, extend the adapter's qualification and the [execution safeguards](docs/execution.md#guarding-the-native-operation), and add confined fixtures for it. |
| Case-folded ext4 directories | Sweep refuses them because a deleted name could match a differently spelled entry. Supporting them needs exact-name verification through the filesystem's folding rules and native casefold fixtures. |
| General Linux release with manual deletion | Verify the mount protections, scan-time mount checks and confirmation warnings together on Linux x86-64, Linux arm64 and macOS arm64 before shipping. |

Apple's important-write capacity estimate and the Darwin metadata switch
are specific to macOS. Linux reports filesystem availability through `statvfs`.

- **Using Sweep** · [CLI](docs/cli.md) · [Explorer](docs/tui.md) · [Classification](docs/classification.md) · [JSON reports](docs/json-output.md)
- **Contributing** · [Project guidelines](AGENTS.md) · [Architecture](docs/architecture.md) · [Policy](docs/policy.md) · [Performance](docs/performance.md) · [Candidate verification](docs/release-build.md) · [Linux arm64 VM](docs/linux-vm.md)

[Report an issue](https://github.com/ziflex/sweep/issues) with `sweep version`,
your OS version, CPU architecture, terminal and steps to reproduce. Use sample paths and
remove private data from reports and captures.

## License

[MIT](LICENSE) © 2026 Tim Voronov.
