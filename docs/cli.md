# Sweep command reference

Run `sweep --help` for the command list and `sweep help COMMAND` or
`sweep COMMAND --help` for one command. `-h` shows short help. Put options
after the command. Paths belong after a command such as `scan` or `explore`.

## Installation

The [source install](../README.md#install-from-source) uses Cargo, a native
linker and the pinned Rust toolchain on both macOS and Linux. If Cargo cannot
find the requested toolchain, check that your `cargo` comes from rustup. If
your shell cannot find `sweep`, put the installation root's `bin` directory
on `PATH`.

From a checkout, use `cargo build --locked --release` to build
`./target/release/sweep` or `cargo install --locked --path .` to install it.
Check the build with `sweep version`.

Use `cargo uninstall sweep-disk` for a Cargo installation. If you chose a custom
root, supply the same `--root DIR` to install and uninstall. Building in the
checkout alone does not install a command on your path.

Sweep is not on crates.io yet. Until this page gives a registry command, do
not install a crate named `sweep-disk` from there. A checkout install already
uses that package name. The command and Rust library are named `sweep`. Only
the CLI is supported as a product.

Before migrating, check `which -a sweep` and `cargo install --list`
(add `--root DIR` for a custom prefix). Match the listed package, source
path or Git URL and its indented `sweep` executable to your earlier
ziflex/sweep checkout. Only if it is that older package registered as
`sweep`, run `cargo uninstall sweep` in the same prefix, then install the
new package. The registry package named `sweep` is unrelated. Leave any
unknown command, manual copy or Homebrew install alone. Use a fresh
`--root DIR` and run `DIR/bin/sweep` if there is a conflict.

A [release archive](../README.md#download-a-release) needs no Rust. There is
one for macOS on Apple silicon and one each for Linux on x86-64 and arm64,
which need glibc 2.35 or later. Download the one for your computer and
`SHA256SUMS`, run the [check for that archive](../README.md#download-a-release)
before you extract it, and stop on anything but `OK`. A plain
`-c SHA256SUMS` fails because the file also lists the archives you did not
download. `INSTALL.txt` installs a manual copy in `~/.local/bin`.

No archive carries a publisher signature. The macOS copy is not signed with a
Developer ID or notarized, so Gatekeeper may block it. If it does, or if a
Linux copy does not run on your system, remove it and use the source install
at the commit that `INSTALL.txt` names. Never weaken security settings to
run it.

The [Homebrew tap](../README.md#homebrew) installs the same archives
once a maintainer [merges its formula PR](release-build.md#homebrew-publication).
Use the source install until the first merge. A pending or closed PR leaves
the previous version in place, and release archives stay available either way.
The tap lives in this repository, so give its URL when you add it:

```sh
brew tap ziflex/sweep https://github.com/ziflex/sweep.git
brew install ziflex/sweep/sweep
```

The formula picks the package for macOS on Apple silicon, Linux on x86-64 or
Linux on arm64. On anything else Homebrew stops before it downloads one, and
it never builds Sweep from source instead. It asks for a C compiler (on macOS,
Apple's command line tools) because the formula has no Homebrew bottle, but
compiles nothing.

On Linux, the program uses your distribution's glibc, which must be 2.35 or
later. [Homebrew's support tiers](https://docs.brew.sh/Support-Tiers#linux)
are a separate matter. They currently ask for glibc 2.39, and on an older
system Homebrew may install a glibc of its own. Sweep does not use that copy.
If the installed program does not start, uninstall it and use the source install.

To upgrade after a merge, run
`brew update && brew upgrade ziflex/sweep/sweep`. Check it with
`brew test ziflex/sweep/sweep` or run `"$(brew --prefix)/bin/sweep" version`.
To remove it, run `brew uninstall ziflex/sweep/sweep`. Optionally remove
the tap with `brew untap ziflex/sweep`.

Homebrew, manual and Cargo copies can coexist on your PATH. List them in the
order the shell tries them with `which -a sweep`, and check the first with
`sweep version`. Remove the manual copy with `rm "$HOME/.local/bin/sweep"`
and the Cargo copy with `cargo uninstall sweep-disk`.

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
root, your home directory, exactly as if you had named `~`.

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
| `--min-size SIZE` | scan, files, artifacts, plan, explore | Filter displayed entries. Files starts at 100 MB, other commands at zero. |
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
