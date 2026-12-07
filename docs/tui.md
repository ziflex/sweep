# Interactive explorer (`sweep explore`)

A keyboard-driven terminal explorer over one scan result, in the spirit of
`ncdu`: scan once, then navigate, sort, filter, search, inspect and select
without touching the filesystem again. It is **read-only** like the rest of
`sweep`: selecting entries marks candidates for later work and changes
nothing on disk.

```bash
sweep                         # on a terminal: explore the default targets
sweep explore                 # same, explicitly
sweep explore ~/Developer ~/.cache
sweep explore ~/Library/Caches --sort logical --min-size 10MB
sweep explore . --exclude node_modules --workers 4
sweep | less                  # not a terminal: the report, as before
sweep --json                  # report options always print the report
```

Bare `sweep` opens the explorer only when **stdin and stdout are both
terminals** (and `TERM` is not `dumb`) and no report-only option is given
(`--json`, `--depth`, `--top`, `--no-progress`, `--timings`). Otherwise it
prints exactly the report it printed before this feature. `sweep explore`
without a terminal exits 1 with:

```text
sweep: 'explore' needs an interactive terminal (stdin and stdout must be a TTY); use 'sweep scan' for a report or 'sweep scan --json' for machine-readable output
```

and writes nothing to stdout. Escape sequences are only ever written to a
terminal, never to redirected output.

Options shared with `scan`: `--exclude`, `--cross-devices`, `--workers`,
`--probe`; `--sort allocated|logical` sets the initial measure and
`--min-size` the initial explorer filter.

## Screens

Captures are the golden renders from `tests/golden/tui-*.txt` (colour
removed; `<t>` replaces wall-clock durations).

Explorer (120×40, trimmed): selection mark, size (`≥` for lower bounds), bar
and percentage of the parent in the active measure, type, name, entry count
and modification date.

```text
 sweep  1 Overview  2 Explorer  3 Largest files  4 Selection  5 Search                          allocated · sort size ↓
 /r  INCOMPLETE
         Size                       % Type  Name                                                        Items Modified
     420.0 MB █████████▍        58.3% dir   cache/                                                          4 2024-01-02
     300.0 MB ██████▋           41.7% dir   apps/                                                           2 2024-01-02
       4.1 KB                    0.0% file  .hidden                                                           2024-01-02
       4.1 KB                    0.0% file  名前.txt                                                          2024-01-02
          0 B                    0.0% dir   empty/                                                          0 2024-01-02
 ↑↓ move · Enter open · ← up · Space select · s/S sort · m measure · / filter · f filters · i details · F search · ? he…
```

Overview: totals, requested locations with their status (covered and
duplicate roots are dimmed and never added), volumes.

```text
 Requested locations (3)  INCOMPLETE
 Scanned 11 entries in <t> · INCOMPLETE: 1 requested location is missing; ≥ marks lower bounds
 Allocated ≥ 720.0 MB · logical ≥ 720.0 MB · unique ≥ 420.0 MB · 7 files · 4 dirs (overlaps counted once)
 Volumes: / 500.0 GB capacity, 200.0 GB available (per volume; APFS volumes share their container's space, never summed)
         Size                       % Location
     720.0 MB ████████████████ 100.0% /r
     420.0 MB █████████▍        58.3% /r/cache  (included in /r)
 !           ? /nope  (missing)
```

Largest files and selection (80×24): `+` marks an entry included through a
selected directory; the second hard link is marked `(link)`.

```text
 Regular files ≥ 100.0 MB (allocated) · 3 files · 720.0 MB · <t>
         Size      % Path
     300.0 MB  41.7% /r/apps/big.bin
+    300.0 MB  41.7% /r/cache/hl (link)
+    120.0 MB  16.7% /r/cache/data
 ● 1 selected · 420.0 MB allocated
```

```text
 Selected entries: candidates only, nothing on disk is changed
 1 selected (0 inside a selected directory, counted once) · logical 420.0 MB · allocated 420.0 MB (per path)
 Unique within the selection 420.0 MB · 300.0 MB also linked from outside it (1 file)
```

Hostile names are quoted and escaped, never interpreted
(`tests/golden/tui-hostile-120x40.txt`):

```text
       4.1 KB ██▎               14.3% file  "\x1b[2Jclear"
       4.1 KB ██▎               14.3% file  "tab\there"
       4.1 KB ██▎               14.3% file  "‮evil.txt"
       4.1 KB ██▎               14.3% file  日本語のファイル名.txt
       4.1 KB ██▎               14.3% file  "\xff\xferaw"
```

Layouts degrade down to 40×10; below that a "terminal too small" message is
shown. Details are a side panel from 120 columns, a modal below.

## Keymap

| Key | Action |
|---|---|
| ↑/k ↓/j · PgUp PgDn ^U ^D · Home/g End/G | move · page · first / last |
| Enter → l | open directory · go to an entry's location (lists) · details of a file |
| ← h Backspace | parent directory (from a top-level location: overview) |
| `[` `]` | previous / next requested location |
| Tab Shift+Tab · `1`–`5` | views: overview, explorer, largest files, selection, search |
| `m` | measure: allocated → logical → unique |
| `s` / `S` | sort key (size, name, modified, entries, type) / reverse |
| `/` | filter the current list by name (live) |
| `f` / `c` | filter form (min size, type, dotfiles, incomplete only) / clear filters |
| `F` | search the whole scan (^T type, ^N name/path, `>100MB` minimum size token) |
| `t` | largest files: size threshold (default 100 MB) |
| Space | select / unselect (any list; advances in the explorer) · `-` removes in the selection view |
| `U` | clear the selection (asks first) |
| `i` | details of the highlighted entry |
| `r` / `R` | rescan the same locations / rescan only the highlighted directory (asks first when something is selected) |
| Ctrl+C | stop a running scan and browse the partial result; again, or when idle: quit |
| `q` | quit (in a dialog: answers/closes it) |
| `?` · Esc | help · close a dialog or leave an input |

Text inputs (`/`, `F`, `t`, the filter form's size field) capture every
printable key, so typing `q`, `j` or `r` there never navigates, quits or
rescans. Pasted text (bracketed paste) goes into the active input as one line
with control characters removed; outside an input it is ignored, so a paste
can never run commands. No key deletes, moves, opens or writes anything.

## Lifecycle

| Phase | Meaning | Ctrl+C |
|---|---|---|
| Initializing | before the first scan request | quit |
| Discovering | resolving default targets (env, config files, `--probe`) on the engine pool | cancel → Failed ("press r") |
| Scanning (resolving / traversing) | `scanner::Phase` from the progress snapshot | cancel → partial result, browsable |
| Scanning (finalizing) | `ScanBuilder::finish`: bounded CPU, not interruptible | message only |
| Cancelling | cancellation sent; the partial result follows promptly | quit at once (exit 130) |
| Browsing | a result is shown; no scan running | quit |
| Failed | no result could be produced (message + `r` retries) | quit |

The progress screen shows entries, directories read, allocated so far (hard
links counted per path), reads in flight and queued, errors, elapsed time,
the current path and stalled reads ("waiting Ns on …", e.g. a privacy
prompt or a slow volume). There is **no percentage**: the size of the tree
is unknown until it has been read. During a rescan the previous result stays
browsable and the progress appears in the status line.

An interrupted or incomplete result is labelled `PARTIAL: interrupted` /
`INCOMPLETE` in the header, and every affected figure carries `≥`.
Unreadable, not-scanned and skipped entries are shown as such, never as
empty.

## Scanner integration

```
input thread ── bounded(64) terminal events ──┐
driver thread ─ bounded(16) lifecycle events ─┤  generation-tagged
driver ──────── bounded(1) progress, latest-wins
query thread ── bounded(8) answers ───────────┤  query-id-tagged
signal token (SIGINT/SIGTERM/SIGHUP) ─────────┤
tick (250 ms, only while a scan runs) ────────┘
        ▼ crossbeam select! on the main thread: blocks when idle
   App::update(msg) → effects (start/cancel scan, query, quit) → draw
```

* **One `Engine` per session**, owned by the driver thread; its fixed pool
  serves every generation, target discovery and volume lookups
  (`Engine::run_blocking`), so nothing filesystem-related runs on the UI
  thread and rendering performs no I/O.
* **Generations.** Each scan request increments a generation number; every
  driver event and progress snapshot carries it, and `App` ignores events of
  a generation it has replaced. A rescan cancels the running generation
  first; its finalization completes on the driver thread. A late result of an
  old generation can never overwrite a newer one
  (`a_replaced_generation_never_overwrites_the_new_one`).
* **Latest-wins progress.** The driver forwards only the newest snapshot; a
  slow frame never builds a backlog.
* **Cancellation** goes through `ScanHandle::cancel`; the scanner contract
  (prompt return, blocked reads abandoned, pessimistic `not_scanned`) makes
  the partial result browsable within milliseconds
  (`cancellation_mid_scan_leaves_a_browsable_partial_result`, with a read
  blocked at a gate).
* **Queries** (global search, largest files, selection-local unique, the
  hard-link index) run on one long-lived worker with a latest-wins mailbox
  per kind; a superseded query stops at its next check and its answer is
  dropped.
* **Navigation never rescans** (`navigation_never_rescans` counts directory
  opens). Listings are rebuilt only when (directory, sort, measure, filter,
  name query, generation) changes; sorting uses precomputed keys, ties by
  name bytes.
* **Rescan reconciliation.** Before a new result is installed, the selected
  entries, the current directory and the highlighted entry are recorded as
  path bytes and resolved in the new result (`tui::locate`: longest tree
  prefix, then one binary search per component). Entries that no longer
  exist are dropped with "N selected entries are not in the new result".

## Measures

| Measure | Meaning |
|---|---|
| Allocated (default) | `st_blocks × 512` per path, like `du`; a hard-linked file counts for every path |
| Logical | apparent length (`st_size`) |
| Unique | allocated with each allocation identity `(dev, ino, birth time)` counted once in the whole scan, owned by its first path in path order |

The measure drives sizes, bars, percentages, size ordering and the minimum
size filter. None of them is "reclaimable" space (see
[accounting.md](accounting.md)).

## Selection contract

* A selection is a set of node ids of the current result, independent of the
  cursor. It can be built from every list (explorer, largest files, search).
* **Effective roots** are selected entries with no selected ancestor.
  Selected descendants of a selected directory are marked `*` but counted
  through the ancestor; unselected descendants show `+` ("included").
* **Logical / allocated** totals sum the effective roots' subtree stats.
  Nothing is counted twice through nesting. Allocated counts hard links per
  path, like `du` and like the explorer.
* **Unique within the selection** is computed for the selection itself, not
  summed from scan-wide `unique` values: the query worker walks the effective
  roots (skipping excluded, other-filesystem and already-visited subtrees),
  adds `allocated` for directories and for entries without metadata, and for
  other entries adds `allocated` once per allocation identity
  `(dev, ino, birth time)` within the selection. This is the scan's own
  attribution rule restricted to the selection, so selecting two hard links
  of one file counts it once even though scan-wide `unique` may attribute it
  elsewhere.
* Two side figures make sharing explicit:
  * **also linked from outside it** — identities that other paths *in the
    scan* also reach (scan-wide path count greater than the count inside the
    selection);
  * **linked from outside the scan** — identities whose observed `nlink`
    exceeds the paths the scan saw (links in locations that were not
    scanned).
* Neither figure, nor the unique total, says what removing the selection
  would free: APFS clones, snapshots and purgeable space are invisible to a
  file walk.
* On rescan the selection is carried over by path (see reconciliation).
* Selecting never touches the filesystem; there is no delete, trash or
  cleanup action.

## Terminal safety and signals

* `TerminalGuard` enables raw mode, the alternate screen, a hidden cursor and
  bracketed paste, and undoes exactly what it enabled — on return, on every
  error path and while unwinding. A chained panic hook restores the terminal
  (writing to stderr) before the panic message is printed.
* Entering the explorer never queries the terminal (no cursor-position
  request), so terminals that do not answer queries work.
* In raw mode Ctrl+C is a key (handled by the phase table above). Signals
  from other processes (SIGINT, SIGTERM, SIGHUP) go through the existing
  `ctrlc` handler: the first ends the session cleanly with exit status 130;
  a second one restores the terminal and exits 130 immediately, even if the
  UI thread is stuck. No other signal handler is installed (crossterm only
  watches SIGWINCH for resizes).
* Not recoverable: SIGKILL and SIGSTOP leave the terminal in raw mode on the
  alternate screen; `reset` or `stty sane` repairs it. Ctrl+Z is not bound
  (raw mode).
* All names and paths pass through `report::safe`: control, bidi and format
  characters and invalid UTF-8 are quoted and escaped, so distinct names stay
  distinct and nothing in a name can drive the terminal. Truncation is
  width-aware and never splits a wide character. Canonically equivalent
  names (NFC `é` and NFD `e◌́`) are distinct entries that look alike; the
  details panel shows their raw name bytes.

## Performance

Synthetic results built with `ScanBuilder` (`benches/tui.rs`), so the
figures isolate the explorer from scanning.

Apple M2 Max, macOS 26.7.3, rustc 1.100.1, release profile; criterion
medians (`cargo bench --bench tui -- --warm-up-time 1 --measurement-time 3`).
Trees: fan-out 10, depth 4 (11,111 directories) with 8 / 44 / 89 files per
directory; every 50th file is a hard link. Wide: one directory with 100,000
files.

**UI thread** (must stay under one 16 ms frame):

| Operation | 100k | 500k | 1M | wide 100k |
|---|---:|---:|---:|---:|
| Enter a directory and go back (listing build + sort) | 0.53 µs | 1.6 µs | 2.5 µs | 2.33 ms |
| Cursor move + full 200×60 frame (`TestBackend`) | 0.29 ms | 0.55 ms | 0.56 ms | 0.58 ms |
| Select + unselect (synchronous totals) | 0.29 µs | 0.28 µs | 0.28 µs | |
| Local filter keystroke (type + delete: 2 listing rebuilds) | | | | 4.43 ms |
| Listing build, by size / name / modified / entries / type | | | | 2.29 / 0.85 / 2.32 / 0.77 / 5.65 ms |
| Listing build, unique measure, by size | | | | 2.45 ms |

**Query worker** (off the UI thread; time until the answer appears):

| Query | 100k | 500k | 1M |
|---|---:|---:|---:|
| Global search, name substring | 0.96 ms | 4.10 ms | 7.92 ms |
| Global search, path substring | 2.33 ms | 12.2 ms | 29.2 ms |
| Largest files (≥ 45 MB) | 0.97 ms | 5.29 ms | 11.6 ms |
| Hard-link index (once per result) | 0.34 ms | 1.94 ms | 3.83 ms |
| Selection-local unique, whole scan selected | 8.74 ms | 47.7 ms | 100 ms |

**Memory.** The result itself is 10 / 46 / 92 MiB for 100k / 500k / 1M
entries (`ScanResult::memory_usage`). The explorer adds one `NodeId` (4 bytes)
per listed row (390 KiB for the 100k-entry directory), per search or
largest-files match, and per selected entry, plus a cursor per visited
directory; selection-local accounting keeps a transient hash map of the
selection's allocation identities.

**Idle.** Release binary in a 160×50 pseudoterminal on a 2,000-entry
fixture, 10 s without input after the scan: 0.000 s CPU (`ps` resolution
10 ms) and 0 bytes written to the terminal. Without a running scan the event
loop blocks in `select!` with no timer.

**Cancellation.** A cancelled generation returns its partial result as soon
as the scanner's coordinator stops (it does not wait for reads blocked in the
kernel; see the cancellation figures in [performance.md](performance.md)).
`cancellation_mid_scan_leaves_a_browsable_partial_result` cancels with a read
blocked at a gate and browses the result.

Every interactive path stays more than 2.5× under the 16 ms frame budget at
1M entries. The slowest UI-thread operation is building a 100,000-row
listing sorted by type (5.7 ms): every key ties, so the order falls back to
name-byte comparisons.

Interactive operations (navigation, cursor move with a full 200×60 frame,
local filter keystrokes, selection toggles) run on the UI thread; whole-scan
queries run on the query worker, so their time is the delay before results
appear while the interface keeps responding.

When idle (no scan running, no input) the event loop blocks in `select!`
without a timer; the 250 ms tick runs only while a scan is in progress.

## Known limitations

* Search results are not capped: a query matching most of a 1M-entry scan
  keeps one `NodeId` (4 bytes) per match; only visible rows are rendered.
* The listing of a directory is rebuilt (and re-sorted) when the sort,
  measure or filter changes; it is not cached per combination.
* Unique figures depend on the scan's first-sighting attribution
  ([accounting.md](accounting.md)); the selection-local figure does not.
* The terminal must support the alternate screen and bracketed paste (all
  common macOS terminals do). Mouse input is not used.
* A result is a snapshot: entries changed after the scan are not reflected
  until `r`.
* The bare-`sweep` pseudoterminal test reads system default targets and is
  `#[ignore]`d; the decision itself is unit-tested.
