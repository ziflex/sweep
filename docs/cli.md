# Sweep command reference

Run `sweep --help` for the command list and `sweep help COMMAND` or
`sweep COMMAND --help` for one command. `-h` shows short help. Put options
after the command. Paths belong after a command such as `scan` or `explore`.

## Installation

Sweep runs on Apple silicon Macs and [Linux with glibc](#linux) on x86-64
and arm64. Choose [one installation method](../README.md#install).
Run `sweep version` after installing or upgrading.

### Check which copy runs

If you already have a `sweep` command, run `which -a sweep` before changing
anything. This lists copies in PATH order. Check a known copy by running
its full path with `version`. Leave unknown commands alone.

For Cargo, check `cargo install --list` (add `--root DIR` for a custom
prefix). Match the package, source path or Git URL and its indented `sweep`
executable to your installation. Only if you recognize an older
ziflex/sweep checkout registered as `sweep`, run `cargo uninstall sweep`
in that same prefix before migrating. The registry package named `sweep`
is unrelated. If there's a conflict, install into a fresh `--root DIR`
and run `DIR/bin/sweep` directly.

### Cargo

To install or upgrade from [crates.io](https://crates.io/crates/sweep-disk),
use Rust 1.100 or later with Cargo and
[native build tools](../README.md#install-from-source).

```sh
cargo install sweep-disk --locked
```

Cargo builds `sweep-disk` locally and installs the `sweep` executable. The
glibc 2.35 minimum for prebuilt archives doesn't apply to local builds.
Linux still needs [kernel 5.8 or later with `openat2` and `statx` mount IDs](#linux).

If your shell can't find `sweep`, try `~/.cargo/bin/sweep version` and add
the installation root's `bin` directory to `PATH`. To remove the Cargo copy,
run `cargo uninstall sweep-disk`. For a custom prefix, pass the same
`--root DIR` to install, upgrade and uninstall.

For [development builds](../README.md#development-builds) from a checkout,
use rustup for the pinned toolchain. `cargo build --locked --release`
creates `./target/release/sweep` without installing it on your path.
Run `cargo install --locked --path .` to install the checkout.

### Homebrew

Homebrew installs a prebuilt release without Rust. Include the full URL
when adding the tap because it lives in the Sweep repository.

```sh
brew tap ziflex/sweep https://github.com/ziflex/sweep.git &&
brew install ziflex/sweep/sweep
```

Homebrew may ask for a C compiler or Apple's Command Line Tools even though
it doesn't compile Sweep.

The Linux archives require **system glibc 2.35 or later**. Sweep doesn't use
the separate glibc that Homebrew may install.
[Homebrew's Tier 1 Linux support](https://docs.brew.sh/Support-Tiers#linux)
currently requires glibc 2.39 or later.

To upgrade, run `brew update && brew upgrade ziflex/sweep/sweep`.
Check the Homebrew copy with `"$(brew --prefix)/bin/sweep" version` or
`brew test ziflex/sweep/sweep`. To remove it, run
`brew uninstall ziflex/sweep/sweep`. Optionally remove the tap with
`brew untap ziflex/sweep`.

### Release archives

Manual installation needs no Rust. To install or upgrade, download the
archive for your computer and `SHA256SUMS` from the same release. Run the
[check for that archive](../README.md#download-a-release) before extracting
it and stop on anything but `OK`. A plain `-c SHA256SUMS` fails because the
file also lists the archives you did not download. Follow `INSTALL.txt` for
installation, upgrades and rollback. To remove a confirmed manual copy,
run `rm "$HOME/.local/bin/sweep"`.

The archives used by both Homebrew and manual installs lack a publisher
signature. The macOS binary has only an ad hoc signature and lacks Apple
notarization. If Gatekeeper blocks it, leave quarantine and security
settings intact. Remove that copy using its installation method and
[build from the release commit](../README.md#download-a-release). Use the
same fallback if the prebuilt Linux binary doesn't run on your system.

## Choosing a command

| Command | Without paths | Purpose |
| --- | --- | --- |
| `sweep` | Default targets | Interactive explorer when possible, otherwise the scan report |
| `sweep explore [PATH...]` | Default targets | [Browse one scan](tui.md), including Review |
| `sweep scan [PATH...]` | Default targets | Measured directory tree and totals |
| `sweep --home`, `sweep explore --home`, `sweep scan --home` | Home directory | The same three commands over [your whole home](#scan-your-home-directory) |
| `sweep files [PATH...]` | Home directory | Largest measured regular files |
| `sweep artifacts [PATH...]` | Home directory | [Groups, labels and supporting evidence](classification.md) |
| `sweep plan [PATH...]` | Home directory | [Snapshot assessments](planning.md) and potential whole Cargo units |
| `sweep targets` | Takes no paths | [Registered locations](targets.md), sources and presence |
| `sweep disk [PATH...]` | Home volume and external local volumes (Linux: local filesystems under `/media`, `/mnt`, `/run/media/$USER`) | Free now, capacity and usage per volume |
| `sweep version` | Takes no paths | Package version, available build metadata and platform |

### Home and explicit paths

On macOS and Linux, Sweep reads `HOME` once at startup. An unset, empty
or relative value cannot select a scan scope. Bare `sweep`, `targets` and
every command that takes paths but receives none then
[exit 1](json-output.md#exit-codes) before discovery, volume lookup, scanning
or terminal setup. An absolute path keeps its native bytes. A missing or
inaccessible directory follows the usual filesystem rules.

To scan the working directory explicitly, include the dot even when
`HOME` is unavailable.

```sh
sweep files --json --min-size 0 .
```

In a path or `--exclude` pattern, a literal `~` or `~` followed by one or
more slashes requires an absolute home. Quote these arguments to pass them
directly to Sweep. One such argument with no usable home rejects the whole
request, even if the first path is valid. Names like `~project` stay literal.

`'~//'` means the home itself. Both `'~/cache'` and `'~///cache'` mean
the same directory under it. This rule consumes only the slashes immediately
after the tilde. It leaves `..` and other path components alone. In
`--exclude '~/cache/*.log'`, glob syntax applies only to `cache/*.log`.
For example, a home named `dev[1]` matches that exact name and leaves a
sibling named `dev1` alone.

### Scan your home directory

If the default targets do not account for your disk usage, add `--home` to
bare `sweep`, `explore` or `scan`. It replaces the default targets with one
root, your home directory. Naming `~` explicitly scans the same location.
[Overview](tui.md#what-overview-covers) distinguishes **Home** from a
**Selected path**. Press **O** to [switch locations](tui.md#change-scan-scope)
without quitting.

```sh
sweep --home
sweep scan --home --depth 2 --json
```

Bare `sweep --home` still opens the explorer on a terminal and prints the
report otherwise. A scan of home can take much longer than the default
targets and, on macOS, can trigger more access prompts. It keeps the same
filesystem boundaries, exclusions and deletion protections. Default targets
outside your home, such as `/tmp`, are not included.

`--home` cannot be combined with paths, and other commands do not accept
it. Both are usage errors (exit 2). It needs a usable `HOME` as described
above, and a missing home directory is reported like any missing path. If
`HOME` itself is a symbolic link, Sweep reports the link without following
it, as it does for `~`. Name the directory it points to instead.

## Linux

Sweep runs on x86-64 and arm64 Linux with glibc and Linux 5.8 or later: the kernel must
offer `openat2` with `RESOLVE_NO_SYMLINKS` and `statx` with `STATX_MNT_ID`,
or every scanning command exits 1 naming the missing call. No command
deletes. Only the explorer's confirmed [manual Sweep](tui.md#linux) does,
on writable local ext4.

This release offers the [explorer](tui.md#linux) (bare `sweep` on an
interactive terminal, `sweep explore [PATH...]`), default-target reports
(bare `sweep` when output is not an interactive terminal, `sweep scan`
without paths), `sweep targets`,
`sweep scan PATH...`, `sweep files [PATH...]`, `sweep artifacts [PATH...]`
and `sweep plan [PATH...]` (default: your home directory),
`sweep disk [PATH...]`, `sweep version` and help. The default targets are the
[Linux table](targets.md#linux): XDG base directories, package managers,
toolchains, AI tool data, `/tmp` and `/var/tmp`. `--probe` asks `go`, `npm`
and `brew` as on macOS. `artifacts` uses the Linux layouts
([classification](classification.md#platforms)): the `linux` ecosystem
(XDG directories, `/tmp`, `/var/tmp`), editor data below the XDG
directories, and personal folders only where `user-dirs.dirs` names them;
Linux help lists the ecosystems that can occur there.

On both platforms, `sweep plan` only describes potential Cargo units.
To inspect a selection live, press `L` in the explorer's Review summary.
On Linux this reads directory metadata, the mount table and `/proc`
([Linux qualification](qualification.md#linux)).

On Linux, `disk` reports the filesystem holding your home directory plus
local filesystems mounted at or below `/media`, `/mnt` and
`/run/media/$USER`, each device once
([reading it on Linux](#reading-sweep-disk-on-linux)). As on macOS,
`files` accepts `--probe` for compatibility and runs no tool.

Linux rejects `--metadata-backend` and
`--cross-devices` with exit 2. Each scan stays on the filesystem of each
root, so name a mounted filesystem's path to scan it.

## Interactive use

Bare `sweep` requires terminal input **and** output with `TERM` other than
`dumb` to open the explorer. An explicit `--json`, `--top`, `--depth` or
`--no-progress` selects a report. `sweep explore` needs a supported terminal
and exits 1 if it cannot use one. Use at least 40 columns by 10 rows.
The explorer's optional [manual Sweep](tui.md#manual-sweep) requires the
native explorer, ordinary marks and a separate confirmation, on writable
local APFS on Apple silicon or on writable local ext4 on Linux. Reports,
Review and live inspection have no removal command.

Both interactive launch forms use Midnight by default. To use your terminal’s
colors for one session, run `sweep --no-theme` or add `--no-theme` to
`sweep explore`. For terminals or multiplexers without truecolor, use
`export SWEEP_THEME=terminal`. See [themes](tui.md#themes) for all choices
and how `NO_COLOR` takes precedence.

```sh
sweep explore ~/Developer ~/Projects
sweep explore --no-theme ~/Developer
sweep scan ~/Developer --depth 2 --top 20 --sort logical
sweep scan ~/Developer --exclude node_modules --exclude '*.log'
sweep files ~/Developer --min-size 64MiB --top 30
sweep artifacts ~/Developer --ecosystem rust,node --group-by kind
sweep artifacts ~/Developer --unclassified
sweep plan ~/Developer --top 0 --json
sweep disk ~/Developer
sweep targets --json
```

### Reading `sweep disk`

Each mount appears once. **Free now** is the filesystem reading for your
account. The text report may also show Apple's estimate for important
writes on a writable local APFS volume. For example, the [second Data
sample](accounting.md#three-read-only-samples) gives this output.

```text
   FREE NOW        SIZE        USED  USE%  TYPE     MOUNTED ON
   258.9 GB    994.7 GB    735.8 GB   74%  apfs     /System/Volumes/Data
  Estimated for important writes 332.5 GB

Free now shows filesystem space available to your account.
macOS may count purgeable space, like caches it clears automatically.
The estimate includes Free now and space macOS may free. Do not add the two.
APFS volumes in the same container share space. Do not add their figures.
```

If the estimate is unavailable, inconsistent or too slow, the filesystem
figures and explanation remain. `sweep disk --json` skips the estimate.
Its `available_bytes` field still means Free now.

With no paths, `disk` exits 1 with nothing on standard output if it cannot
list the mounted filesystems, even when your home filesystem is readable.
The error names what was being listed. An empty listing still reports the
home filesystem. Explicit paths skip the default listing.

### Reading `sweep disk` on Linux

**Free now** is `statvfs`'s `f_bavail`: what your account can write. Space
reserved for the superuser is in neither Free now nor Used, so the two add
up to less than Size. There is no estimate for important writes. Named
paths are listed per mount point; when two of them are mounts of one
device, or a Btrfs filesystem is listed, the report says so
([details](accounting.md#free-now-on-linux-rust)).

```text
   FREE NOW        SIZE        USED  USE%  TYPE     MOUNTED ON
     3.6 GB      3.8 GB      8.2 KB    0%  ext4     /mnt/data

Free now shows filesystem space available to your account.
Space reserved for the superuser is in neither Free now nor Used.
User and group quotas are not reflected.
```

Multiple paths share one scan. Overlapping trees contribute once to totals.
A missing explicit root is an error. Missing default targets are omitted.
Unreadable locations can leave an incomplete report even on exit 0.

## Options

| Option | Commands | Effect |
| --- | --- | --- |
| `--no-theme` | bare sweep, explore | Use your terminal’s colors instead of Sweep’s theme. Has no effect on reports. |
| `--home` | bare sweep, explore, scan | Use [your home directory](#scan-your-home-directory) instead of the default targets. Takes no paths. |
| `--json` | scan, files, artifacts, plan, targets, disk | Emit [schema v1](json-output.md) on stdout. Bare `sweep --json` uses scan. |
| `--exclude GLOB` | scan, explore, files, artifacts, plan | Skip matching entries during traversal. Repeat for more patterns. |
| `--cross-devices` | Same five on macOS | Enter other filesystems. Review still checks boundaries. |
| `--workers N` | scan, explore, files, artifacts, plan | Concurrent directory reads, at most 256. Omitted or `0` uses the available CPU count clamped to 1–8. A negative or larger value is a usage error (exit 2). |
| `--no-progress` | scan, files, artifacts, plan | Suppress progress on terminal stderr. Progress is already off for `TERM=dumb` and redirected stderr. |
| `--sort allocated` or `--sort logical` | scan, files, artifacts, explore | Order by size or set the explorer's initial measure. Default is allocated. |
| `--sort tree-modified` | bare sweep, scan, explore | Order by latest observed tree modification, newest first. Leaves the age source unchanged. Explorer starts with allocated sizes. |
| `--age-source entry` or `--age-source tree` | bare sweep, scan, explore | Choose the [modification time](#modification-age) used by both age bounds. The default is `entry`. |
| `--min-size SIZE` | scan, files, artifacts, plan, explore | Filter displayed entries. Files starts at 100 MB, other commands at zero. |
| `--older-than AGE` | bare sweep, scan, files, explore | Show entries last modified strictly more than AGE before the scan started. |
| `--newer-than AGE` | bare sweep, scan, files, explore | Show entries last modified strictly after the scan start minus AGE. |
| `--top N` | scan, files, artifacts, plan | Limit rows, per directory for scan. Default 50 for files and 20 elsewhere. `0` shows all. |
| `--depth N` | scan | Levels below each root. Defaults to 1 with paths or `--home` and 0 for default targets. |
| `--probe` | targets, default-target scan, artifacts, explore | Allow [external location queries](targets.md) where applicable. These tools can have side effects. |

Bare `sweep` accepts scan options. For explicit paths or `--home`, `scan`
does not resolve tool locations. `files` accepts `--probe` but uses no discovery.
`artifacts` and `explore` resolve locations even with explicit paths.
`plan` uses passive discovery. Live inspection runs from the
Review summary. The hidden compatibility flag `--no-probe` suppresses
queries even when `--probe` is present.

Exclude patterns without `/` match the entry name. Others match the full
path. Quote globs to prevent shell expansion. `*` and `?` do not cross `/`.
An explicitly requested root remains in scope. Traversal never descends
through a symlink it discovers. `--follow-symlinks` is rejected.

Size inputs accept bytes, decimal units (`100MB`, `1.5GB`) and binary units
(`64MiB`). The scan and files reports apply the size threshold to allocated bytes even with logical sorting.
In the explorer, use `m` to change measures and `t` in Largest files to
set its separate threshold. Depth, size and row limits affect presentation
only. Read [accounting](accounting.md) before comparing unique totals.

`sweep files --min-size 0` includes empty files and files with zero
allocated bytes. If Sweep could list a file but could not read its metadata,
the file stays in the scan tree and issues, outside the ranking. The count
and allocated total include every matching path before `--top`, including
each hard link. Check the scan status even when no measured files match.

For `artifacts`, `--ecosystem` and `--kind` take comma-separated or repeated
values. See `sweep artifacts --help` for the names. `--group-by` accepts
`ecosystem` (default), `kind`, `location` or `confidence`. `--unclassified`
lists locations with unlabeled storage. In `plan` the filters leave the
full diagnostics and estimates intact.

## Modification age

Find the 20 largest downloads of at least 100 MiB last modified more than
30 days ago, inspect a narrower range in a tree, or start Explorer with
the last week's changes.

```sh
sweep files ~/Downloads --older-than 30d --min-size 100MiB --top 20
sweep scan ~/Downloads --older-than 7d --newer-than 30d --depth 2 --json
sweep explore --home --newer-than 1w
```

Use a positive whole number followed by `h` (hours), `d` (24 hours) or
`w` (seven days). With both flags, the older-than duration must be shorter
than the newer-than duration. Equal durations like `1w` and `7d`, reversed
ranges, zero, signs, decimals, compound durations and overflow give exit 2
before discovery or scanning.

Both cutoffs exclude equality. If the scan starts at noon UTC on January 31,
2026, the second example accepts timestamps strictly between noon on
January 1 and noon on January 24 UTC. A future timestamp passes a newer-only
filter. Sweep compares signed nanoseconds. Missing metadata and the zero
timestamp supply no date.

**Entry** uses each entry's own modification time. A directory can look old
even after a file inside it changes. This is the default and the only source
for `files`. An entry without a date cannot match an active Entry filter.

**Tree** uses the latest modification observed on the entry or any scanned
descendant. To keep the largest folders first while finding recent edits,
change the age source and leave size sorting in place.

```sh
sweep explore ~/Downloads --age-source tree --newer-than 7d --min-size 100MiB
sweep scan ~/Downloads --age-source tree --older-than 30d --depth 1 --json
sweep scan ~/Downloads --sort tree-modified --depth 1 --top 20
```

The last command changes the order and shows the evidence. Its age source
remains Entry. Either tree option exposes dates, coverage and contributors
without requiring a bound. Neither option changes bare Sweep's choice of
terminal or report. Other commands reject these options with exit 2.

| Tree evidence | What the date establishes | Effect of age bounds |
| --- | --- | --- |
| Known | Latest modification across the whole observed subtree | Both strict comparisons apply. |
| Partial | A lower bound. An unseen change may be newer. | A date strictly after a newer-only cutoff matches. A date at or after an older-than cutoff rules out a match. Every other case is indeterminate. |
| Unknown | No usable date | Indeterminate for any active bound. |

Only definite matches pass. Counts of indeterminate rows distinguish
unknown times from partial observations before the row limit. For example,
if an unreadable folder has a sibling edited yesterday, their parent can
match `--newer-than 7d`. A month-old observation with the same gap proves
neither that match nor `--older-than 7d`.

An empty, readable directory uses its own time. A symlink contributes only
its own time. A missing date, unread or interrupted listing, vanished name
or skipped entry leaves a gap in its ancestors. Excluded, other-filesystem
and already-visited placeholders contribute no time, even if their own
metadata is available. A filesystem actually traversed contributes normally.
On ties, the entry itself wins, then the first descendant in bytewise
name preorder. Each hard-link path remains a separate observation.

Sweep computes these dates before applying filters or display limits. A
4 KiB file can supply the date of a 200 MiB directory even below `--depth`.
All requested roots remain, with `[context]` on roots and ancestors needed
to reach matches within depth. A rejected parent can have a matching child.
The per-directory row limit still applies. Traversal, totals, issues and
ordinary scan completeness do not change.

To check one project, replace `PROJECT` with its path in both commands.
The first lists large files last modified more than 30 days ago. The
second shows which top-level entries have changes from the past week.
Compare a folder's `modified_at` with `tree_modified.modified_at` and
check `tree_modified.path` for the contributor, even below depth 1.

```sh
sweep files PROJECT --older-than 30d --min-size 100MiB
sweep scan PROJECT --age-source tree --newer-than 7d --depth 1 --json
```

Modification times cannot establish last access, use or whether to delete.
See the [Explorer controls](tui.md#modification-age) and
[JSON evidence](json-output.md#tree-modification-evidence).

## Using reports in scripts

Check both the exit status and the document. For scan-based reports,
inspect `scan.complete`, `scan.interrupted` and the issues. When present,
check root statuses and skipped counts too. Treat paths as potentially
sensitive. Progress and diagnostics go to stderr. Keep it separate from stdout.

If Sweep reports a write or flush failure on stdout, **discard the redirected
file**. It may contain only part of the report, even for a small scan. Sweep
exits 1 if the command otherwise succeeded. An earlier error or interruption
keeps its exit code. A consumer such as `head` can close a pipe early without
an output diagnostic.

See [output and cancellation](json-output.md#exit-codes) for details.
For example, with `jq` installed, this command succeeds only for a complete
schema v1 scan and prints its allocated byte count.

```sh
report=$(sweep scan ~/Developer --json) &&
  printf '%s\n' "$report" | jq -e 'select(.schema_version == 1 and .kind == "scan" and .scan.complete) | .totals.allocated_bytes'
```
