<p align="center">
  <a name="sweep"></a>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/brand/exports/horizontal/sweep-horizontal-on-dark-2x.png">
    <source media="(prefers-color-scheme: light)" srcset="assets/brand/exports/horizontal/sweep-horizontal-on-light-2x.png">
    <img src="assets/brand/exports/horizontal/sweep-horizontal-on-light-2x.png" width="364" alt="Sweep">
  </picture>
</p>

<h1 align="center">Explore disk usage on macOS and Linux</h1>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#first-exploration">Quick start</a> ·
  <a href="#common-commands">Commands</a> ·
  <a href="docs/tui.md">Explorer guide</a> ·
  <a href="#optional-permanent-deletion">Deletion safeguards</a>
</p>

Sweep scans your workspace once and lets you browse the results in your
terminal. Find your `node_modules` folders, compare their sizes and open
the largest one. Sweep also recognizes Rust build output, Python environments
and tool caches.

![Sweep in Midnight and Paper showing 8 GB in target, 4.6 GB in node_modules and at least 2.6 GB in cache](docs/screens/theme-narrow.png)

**Scanning, marking and reports are read-only.** Here, `*` marks the 8 GB
`target/` folder for comparison. Only a separately confirmed
[manual Sweep](#optional-permanent-deletion) can delete files.

## Install

Sweep runs on Apple silicon Macs and [Linux with glibc on x86-64 and arm64](docs/cli.md#linux).
Choose Homebrew for a prebuilt binary or Cargo to build locally.
If you already have a `sweep` command, run `which -a sweep` and
[identify its owner](docs/cli.md#installation) before changing it.

### Homebrew

Homebrew installs the [prebuilt release](#download-a-release) for your
platform without a Rust toolchain. It may ask for developer tools.
Include the full URL because the tap lives in this repository.

```sh
brew tap ziflex/sweep https://github.com/ziflex/sweep.git &&
brew install ziflex/sweep/sweep
```

Prebuilt Linux binaries need system glibc 2.35 or later. Homebrew has its
own [host requirements](https://docs.brew.sh/Support-Tiers#linux).

### Cargo

Cargo builds [`sweep-disk` from crates.io](https://crates.io/crates/sweep-disk)
locally. You'll need Rust 1.100 or newer and your system's
[native build tools](#install-from-source).

```sh
cargo install sweep-disk --locked
```

The `sweep-disk` package installs the `sweep` command. The crate named `sweep`
is unrelated.

### Check the installation

```sh
sweep version
```

See the [CLI guide](docs/cli.md#installation) for PATH conflicts, upgrades
and removal. You can also [download and verify an archive](#download-a-release)
or [build the development version](#development-builds).

## First exploration

Try this in any small project. The dot means “scan the current directory.”

```sh
sweep explore .
```

1. **Browse by size.** Explorer opens with the largest entries first.
   Move with ↑ and ↓, open a folder with <kbd>Enter</kbd> and go up with ←.
2. **Find large files.** Press <kbd>3</kbd>. If the list is empty, press
   <kbd>t</kbd>, type `0` and press <kbd>Enter</kbd> to include files below
   the default 100 MB cutoff.
3. **Compare matches.** Press <kbd>F</kbd>, type `README.md` (or `node_modules`
   in a JavaScript workspace) and press <kbd>Enter</kbd>. Mark matches with
   <kbd>Space</kbd>, then press <kbd>4</kbd> to see their combined size.
   A folder and its marked children count only once.

Press <kbd>2</kbd> to return to Explorer, <kbd>?</kbd> for help or
<kbd>q</kbd> to quit. If you're typing in a field, press <kbd>Esc</kbd> first.
To use your terminal's [colors](docs/tui.md#themes), run `sweep explore --no-theme .`.

### Find large, old items

This walkthrough requires Sweep 0.2.0 or later. Check `sweep version`
first. If you have 0.1.0, try a [development build](#development-builds).

1. Press **1** for [Overview](docs/tui.md#what-overview-covers). Check the
   locations and any gaps. A complete scan of default targets can cover
   just part of a disk. Volume usage can't tell you how much went unscanned.
2. Press **O** to [change scope](docs/tui.md#change-scan-scope). Choose
   **Directory…**, enter an absolute project path and check the preview.
   A successful switch clears marks and Review selections. Choose **Scan**
   to continue.
3. In Explorer, press **f**, enter `100MiB` for **Minimum size**, press ↑
   twice to reach **Older than**, enter `30d` and press Enter. The largest
   matches stay first. **Entry** checks a folder's own date, which can stay
   old when a file inside changes.
4. Highlight a folder and press **s** until the sort is **Tree modified**.
   The filter still uses **Entry**. Press **I** and scroll with ↓ to compare
   the folder's own date with the latest modification seen on the folder
   or a scanned descendant. Details names the path that supplied that date.
5. Press **Esc** to return to the list. Open **f**, move to **Older than**,
   press → for **Tree** and press Enter. A recent edit anywhere below a
   folder rules it out. Gaps can also prevent Sweep from proving the whole
   tree is old. Use **s** to return to size order.

A modification date cannot tell you when an item was last used or whether
to delete it. See [modification age](docs/cli.md#modification-age) for
report examples.

<a name="explore-a-scan"></a>

<details>
<summary>More explorer shortcuts</summary>

| Key | Action |
| --- | --- |
| `1` to `7` | Switch between Overview, Explorer, Largest files, Selection, Search, Artifacts and Review. |
| `/` or `f` | Filter the current directory by name or open more filters. |
| `s` or `S` | Change the sort field or reverse the order. |
| `i` / `I` | Inspect the highlighted entry / focus Details to scroll. |
| `O` | [Change scan scope](docs/tui.md#change-scan-scope) and preview the new locations. |
| `O` → **Applications…** | [Compare copies](docs/tui.md#compare-applications) by allocated size. Use `i` for evidence, `C` for caches and Enter to reveal a path. |
| `r` | Rescan the same locations. |

See the [full keyboard reference](docs/tui.md#keymap).

</details>

## Common commands

| Task | Command |
| --- | --- |
| Explore your whole home directory | `sweep --home` |
| Show the ten largest entries in this directory | `sweep scan . --depth 1 --top 10` |
| Find the ten largest files anywhere below it | `sweep files . --min-size 0 --top 10` |
| Compare builds, dependencies and caches | `sweep artifacts . --group-by kind` |
| Check free space on this volume | `sweep disk .` |
| List known locations and see which exist | `sweep targets` |
| Print a JSON report | `sweep scan . --json` |

`--depth`, `--top` and `--min-size` limit what you see. To skip a directory
during the scan, use a command like `sweep scan . --exclude node_modules`.

Run `sweep` without arguments to explore the [default locations](docs/targets.md)
or print a report when output is redirected. This can trigger macOS access
prompts. If those locations don't explain your disk usage, `sweep --home`
[covers your home directory](docs/cli.md#scan-your-home-directory) instead.
Without a path, `files`, `artifacts` and `plan` scan your home directory.

In JSON scan reports, check `scan.complete` even when the command exits successfully.
See the [command reference](docs/cli.md) and [JSON format](docs/json-output.md).

## Read the numbers

- **How much space can I use?** Press `1` for **Overview** or run
  `sweep disk .`. **Free now** is the space the filesystem makes available to
  your account. On macOS, **Estimated for important writes** already includes
  Free now plus space macOS may free. Don't add the figures.
- **What does `≥ 2.6 GB` mean?** Sweep measured at least 2.6 GB but couldn't
  read everything. Press `e` for [Diagnostics](docs/tui.md#scan-diagnostics),
  open **All issues** and press `i` on an issue to see the path and reason.
  Try a narrower scan if access was denied. Press `r` while browsing to rescan.
- **Why do sizes differ?** Press `m` to switch between **Allocated**
  (blocks counted per path), **Logical** (apparent size) and **Unique**
  (hard links counted once across the scan). None of these measures predicts
  [how much space deletion would free](docs/accounting.md).
- **What does a label mean?** Press `6` for **Artifacts**, open a group
  with Enter and press `i` on an entry to see [how Sweep identified it](docs/classification.md).
  A `~` means inferred and a `?` means ambiguous. Labels describe the files
  without recommending deletion.

## Review Cargo build output

Run `sweep plan .` at the root of a Rust project so Sweep can see both
`Cargo.toml` and `target/`. In the explorer, press `7` for **Review**.
Select a build directory from **Potential** with `Space` and press `V`
to see the full selection, including anything hidden by filters.

Press `L` to [check for changes and signs of use](docs/qualification.md)
or `x` to stop checking. Sweep can't rule out other processes writing to the files.
[Planning](docs/planning.md) and Cargo Review are read-only. Review has its
own selection and cannot authorize deletion.

## Optional permanent deletion

> [!WARNING]
> **Manual Sweep bypasses the Trash. There is no backup, rollback or undo.**
> A marked directory includes hidden and filtered entries. Pause builds and
> file syncing before deleting. A concurrent change can cause Sweep to
> delete a different file. Read the [protections](docs/execution.md#hard-protections)
> and [filesystem risks](docs/execution.md#residual-risks) before proceeding.

Use an ordinary account in the native explorer. Deletion requires writable
local APFS on Apple silicon or writable local ext4 without case folding on
Linux. On Linux, you must be a non-root user with no capabilities.
For a writable bind mount, Sweep checks each selected name and its other
visible locations before deleting anything. It stops if a location is
protected, the mapping cannot be verified or the enclosing mount differs
from the scan.
See [Linux operation](docs/execution.md#linux-operation).

<details>
<summary>Review marks, confirm deletion and check the outcome</summary>

1. Mark entries with `Space` outside Cargo Review. Press `4` to check
   the selection and `-` to remove unwanted marks. A symlink mark covers
   only the link itself.
2. Press `W` to review the paths, operation count and warnings. Local
   programs may use [Unix sockets](docs/execution.md#unix-sockets) to
   communicate. Sweep keeps each socket and its enclosing folders.
   When offered, `s` (Review remaining) proposes **all eligible siblings**,
   including hidden items. It also keeps read-only subtrees and their
   parents. Other blockers exclude the entire affected mark. Check the
   new roots, deletion order, sizes and warnings. Cancel to choose fewer
   items by hand.
3. **Cancel** starts focused. Press `Esc` to cancel. To delete permanently,
   use → or `Tab` to focus **Delete**, wait for that focus to appear, then
   press `Enter`.
4. If a folder's timestamps have changed but Sweep still verifies the
   folder and its surroundings, it skips that folder and continues outside
   it. A verified permission denial also leaves the affected branch in
   place. Check the report for skipped paths and reasons. A detected
   replacement of the folder, a failed parent check or an uncertain
   removal still stops the batch.
5. Press `x` to request a stop. An operation in progress may finish.
   Earlier deletions are permanent. An uncertain result can mean an entry
   was deleted even if the report confirms zero removals.

Press `1` in the report to browse while Sweep refreshes. Sizes are
estimates during refresh and hidden if it fails. You can edit unfinished
marks in `4` Selection. Only marks verified at the same path survive
refresh. Check `D` in Selection for dropped marks. Press `V` to reopen
the report or `r` to retry a failed scan. Sweep never retries deletion
automatically. Press `W` to review current contents and confirm again.
See the [manual Sweep walkthrough](docs/tui.md#manual-sweep).

</details>

## Privacy and access

Sweep scans names and metadata locally. It stays on each requested filesystem
by default and doesn't descend through symlinks it finds. **Reports can
contain private paths.** Remove sensitive details before sharing them.

To find tool and user folders, Sweep can read Go, npm, Homebrew and Linux XDG
configuration files up to 1 MiB each. It can follow and recheck symlinks
for those files and keeps only location information. [Discovery](docs/targets.md#configuration-read-contract)
runs no external tools by default. Opting into `--probe` can run Go, npm or
Homebrew, which may have side effects.

Sweep never requests elevated privileges. `Ctrl+C` stops an initial scan
and can leave partial results. See [access limits and prompts](docs/accounting.md#access-errors-and-prompts).

## Install from source

For the [Cargo release](#cargo) or a development build, install the native
build tools for your system.

- **macOS on Apple silicon** — Run `xcode-select --install` if you don't
  already have Xcode or the Command Line Tools.
- **Linux on x86-64 or arm64** — Install your distribution's C build tools
  (on Debian or Ubuntu, run `sudo apt install build-essential`). Sweep needs
  glibc and [Linux 5.8 or later with `openat2` and `statx` mount IDs](docs/cli.md#linux).

Then install Rust and Cargo with [rustup](https://rustup.rs/), open a new
terminal and run the [Cargo command](#cargo). If your shell can't find
`sweep`, try `~/.cargo/bin/sweep version` and add `~/.cargo/bin` to your
`PATH`.

### Development builds

Cargo can install the latest code from `main` without a local checkout.

```sh
cargo install --locked --git https://github.com/ziflex/sweep.git sweep-disk &&
sweep version
```

<details>
<summary>Install from a local checkout with the pinned Rust version</summary>

You'll need Git and rustup. If you've already cloned Sweep, start at
`rustup toolchain install` in the checkout to use the [pinned Rust version](rust-toolchain.toml).

```sh
git clone https://github.com/ziflex/sweep.git &&
cd sweep &&
rustup toolchain install &&
cargo install --locked --path . &&
sweep version
```

</details>

## Download a release

To install without Cargo or Homebrew, choose a
[GitHub Release](https://github.com/ziflex/sweep/releases) with the
archive for your computer and `SHA256SUMS`.

| Your computer | Archive |
| --- | --- |
| Mac with Apple silicon | `sweep-VERSION-aarch64-apple-darwin.zip` |
| Linux on x86-64 with glibc 2.35 or later | `sweep-VERSION-x86_64-unknown-linux-gnu.tar.gz` |
| Linux on arm64 with glibc 2.35 or later | `sweep-VERSION-aarch64-unknown-linux-gnu.tar.gz` |

On Linux, `uname -m` prints `x86_64` or `aarch64` and `getconf GNU_LIBC_VERSION`
prints the glibc version. Linux also needs
[kernel 5.8 or later](docs/cli.md#linux). On older glibc, try a [local Cargo build](#cargo).

<details>
<summary>Verify and install a release archive, or handle a Gatekeeper warning</summary>

Download your archive and `SHA256SUMS` from the same release into one folder.
You don't need the other archives. GitHub's **Source code** archives contain
only source and aren't covered by `SHA256SUMS`. In the download folder, check
the archive before extracting it. Replace `VERSION` with the release's version.

On macOS:

```sh
LC_ALL=C awk -v name=sweep-VERSION-aarch64-apple-darwin.zip '
  length($1) != 64 || $0 !~ /^[0-9a-f]+  [A-Za-z0-9._-]+$/ { bad = 1 }
  $2 == name { rows++; row = $0 }
  END { if (!bad && rows == 1) print row }
' SHA256SUMS | shasum -a 256 -c -
```

On Linux. For arm64, write `aarch64` in place of `x86_64`:

```sh
LC_ALL=C awk -v name=sweep-VERSION-x86_64-unknown-linux-gnu.tar.gz '
  length($1) != 64 || $0 !~ /^[0-9a-f]+  [A-Za-z0-9._-]+$/ { bad = 1 }
  $2 == name { rows++; row = $0 }
  END { if (!bad && rows == 1) print row }
' SHA256SUMS | sha256sum -c -
```

Continue only if the result is the archive's name followed by `: OK`. Otherwise
stop, delete both files and do not extract anything. The checksum detects
changed bytes but comes from the same page and cannot show who published the
archive.

Then extract it on macOS:

```sh
ditto -x -k sweep-VERSION-aarch64-apple-darwin.zip .
```

Or on Linux, again with `aarch64` for arm64:

```sh
tar -xzf sweep-VERSION-x86_64-unknown-linux-gnu.tar.gz
```

Follow `INSTALL.txt` in the extracted folder to install in `~/.local/bin`,
update your PATH, upgrade or roll back. Use `which -a sweep` and
`sweep version` to check which copy runs first. To uninstall the manual copy,
run `rm "$HOME/.local/bin/sweep"`.

No archive carries a publisher signature. The macOS executable has no Apple
Developer ID signature or notarization. If Gatekeeper blocks it, leave
quarantine and security settings intact. Remove the blocked copy and build
from the same revision. Do the same if a Linux build does not run on your
system. Replace `COMMIT` with the full commit ID from the release notes or
`INSTALL.txt`. Run the whole block in a fresh folder. If a step fails, stop
and retry in a new folder.

```sh
git clone https://github.com/ziflex/sweep.git sweep-source &&
cd sweep-source &&
git checkout --detach COMMIT &&
rustup toolchain install &&
cargo install --locked --path .
```

</details>

## Status and contributing

The CLI is the supported product. Its Rust library is internal.

Sweep **0.1.0** offers Cargo builds and release archives for Apple silicon Macs and
[Linux with glibc on x86-64 and arm64](docs/cli.md#linux). Both platforms
offer the explorer, reports and Cargo Review. Manual deletion has
[additional filesystem requirements](#optional-permanent-deletion).
Windows is unsupported.

The [Applications browser](docs/tui.md#compare-applications) in the source
tree is opt-in and read-only. On macOS it checks bundles with XML property
lists. On Linux it can measure a single file named by a desktop entry.
Binary plists and AppImage format detection need separately verified byte
readers. Establishing a whole Linux installation would also require evidence
of its members. [Include caches](docs/tui.md#inspect-a-possible-cache)
is off by default. It can show a possible Godot editor cache on either
platform. Other layouts need documented paths and verifiable declarations.
Only ordinary [manual Sweep](docs/execution.md#confirmation-boundary)
can remove a file you mark. Sweep makes no ownership or uninstall claims.

<details>
<summary>Tested platforms, proposed v1.0 targets and Linux limitations</summary>

macOS arm64 and Linux x86-64 and arm64 are proposed v1.0 targets.
Release commitments depend on qualification. Linux CI runs natively on
both architectures. The same deletion code serves all Linux architectures.
See [tested Linux hosts](docs/execution.md#tested-linux-hosts) and the
[arm64 Linux VM guide](docs/linux-vm.md). Release notes identify tested
macOS versions. Apple's important-write estimate and the Darwin metadata
switch are macOS-specific. Linux reports availability through `statvfs`.

| Linux limitation | What would close the gap |
| --- | --- |
| Prebuilt release archives need glibc 2.35 or later. There are no distribution packages. | Add and verify native distribution packages. Older glibc and musl need their own build and tests. |
| Each scan stays on its starting filesystem. Name each mount explicitly. | Define accounting for procfs and sysfs and verify mount boundaries before enabling cross-device traversal. |
| Deletion requires local ext4. | Verify creation times, mount and subvolume identities and name rules on each additional filesystem. Extend the [safeguards](docs/execution.md#guarding-the-native-operation) and add confined native tests. |
| A folder above the selection that reports a creation time of January 1, 1970 must be on ext4, or deletion stops before removing anything. | Establish how each additional filesystem assigns and reports creation times, then extend the [epoch rule](docs/execution.md#linux) and its confined native tests. |
| Cargo Review's live inspection treats a creation time of January 1, 1970 as missing. Below a folder that reports one, as the root of some virtual machine images does, its identity checks stay indeterminate. Deletion and discovery read the reported value. | Carry the scan's record of a reported epoch into the live observer's root binding and comparisons, as [deletion does](docs/execution.md#linux), and add native observer tests on an epoch fixture. |
| Case folding can make differently spelled names match. | Verify exact names under ext4 folding rules and add native tests. |
| Deletion is refused under a self-bind or where only part of the filesystem is mounted, as in many container workspaces. | Establish the backing path of each view from the mount namespace and add confined native tests. |
| General Linux release with manual deletion | Verify the mount protections, scan-time mount checks and confirmation warnings together on Linux x86-64, Linux arm64 and macOS arm64 before shipping. |

</details>

[Report an issue](https://github.com/ziflex/sweep/issues) with `sweep version`,
your OS version, CPU architecture, terminal and steps to reproduce using sample paths.

[Contributor guidelines](AGENTS.md) · [Architecture](docs/architecture.md) ·
[Policy](docs/policy.md) · [Performance](docs/performance.md) ·
[Release checks](docs/release-build.md)

## License

[MIT](LICENSE) © 2026 Tim Voronov.
