# Architecture

`sweep` measures where storage goes. This release is **strictly read-only**: it
scans, accounts and reports. Deciding what may be removed, and removing it, are
separate future components that will consume the data described here.

## Components

```
cmd/sweep            wiring only: signals, version, build-tagged platform choice
internal/cli         Cobra commands; scan -> build report -> render
internal/report      view model (depth/top/min-size/sort), text + JSON renderers
internal/storage     Node/Stats/Result model, aggregation, queries   (no OS code)
internal/scanner     traversal engine: roots, worker pool, exclusions, progress
internal/targets     registry of well-known locations + path resolution
internal/platform    Provider interface + types + error classification (no OS code)
internal/platform/darwin       syscall-based macOS implementation
internal/platform/platformtest in-memory Provider with fault injection (tests)
internal/guard       repo-wide invariants checked by tests (read-only guarantee)
```

Dependency direction: `cli → report → storage ← scanner → platform ← darwin`.
`targets` stands alone. `storage`, `report` and `platform` contain no operating
system calls, so they are portable and trivially testable.

| Component | Responsibility | Must not |
|---|---|---|
| `platform` | Define how the scanner reads a filesystem (`Lstat`, `Stat`, `ListDir`, `Canonical`, `Volume(s)`) | contain OS code; expose any mutating operation |
| `darwin` | Implement it with `syscall` (lstat, open+getdirentries, statfs, getfsstat) | do anything but read |
| `scanner` | Build the tree concurrently under bounds; honour cancellation | decide what is "junk"; print anything |
| `storage` | Hold the tree, aggregate it, answer queries | touch the filesystem |
| `targets` | Name locations and resolve their paths | read the locations; say whether they are disposable |
| `report` | Turn a `storage.Result` into a view model and render it | scan, sort the underlying tree, or truncate the scan |
| `cli` | Parse flags, run the pipeline, map outcomes to exit codes | contain accounting logic |

## Filesystem entry model

`storage.Node` (one per entry, `internal/storage/node.go`):

| Field | Meaning |
|---|---|
| `Name`, `Path()` | base name (tree root: absolute path); path is derived through `Parent` |
| `Kind` | file, dir, symlink, other |
| `Logical` | apparent size (`st_size`) |
| `Allocated` | filesystem-reported allocation (`st_blocks × 512`) |
| `ID{Dev,Ino}`, `Nlink` | file identity and hard-link count |
| `ModTime`, `AccessTime`, `ChangeTime`, `BirthTime` | Unix ns; `BirthTime == 0` means "unavailable" |
| `Parent`, `Children` | tree links; children are sorted by name (bytewise) |
| `State` | what the scanner did with the node (see below) |
| `Issues` | errors and warnings attached to the node |
| `Subtree()` | aggregated `Stats` for directories |

`Stats` (subtree): `Files, Dirs, Symlinks, Others` (descendants), `Logical`,
`Allocated`, `Unique` (all include the node itself), and the uncertainty counters
`Unreadable, NotScanned, Skipped, Warnings, Errors`.

`State` makes uncertainty explicit:

| State | Meaning | Counts as incomplete? |
|---|---|---|
| `scanned` | examined normally | no |
| `unreadable` | listing/stat failed (EACCES, EPERM, I/O) — size is **unknown, not zero** | **yes** |
| `not_scanned` | scan was cancelled before reaching it | **yes** |
| `excluded` | matched `--exclude` | no (policy) |
| `other_filesystem` | mount point not entered | no (policy) |
| `already_visited` | followed symlink whose target is already in the scan | no (policy) |

Policy-skipped nodes keep their own metadata for display but contribute **no
size** and are not counted as files/dirs, only in `Skipped`. A subtree is
`Complete()` iff it contains no `unreadable` and no `not_scanned` node. Reports
print incomplete totals as lower bounds (`≥`) and JSON sets `lower_bound: true`.

`storage.Result` is the single source of truth: the requested roots
(`RootRef`: requested path, resolved path, status, node), the distinct
top-level trees, total `Stats`, timing and the `Interrupted` flag.

## Scanning and aggregation

1. **Resolve roots.** Each requested path is made absolute with symlinks
   resolved (`Provider.Canonical`) and `lstat`ed. Missing → `RootMissing`;
   access refused → `RootInaccessible`. Neither is silently dropped.
2. **Detect overlap by identity.** Roots with the same `(dev, ino)` are
   duplicates. For every other root the ancestors are `lstat`ed and compared
   against the other roots' identities; a hit means the root is nested. Identity
   (not string prefix) keeps this right on case-insensitive APFS and across
   firmlinks.
3. **Traverse** the top-level roots with one worker pool. A nested root is not
   traversed again: it is looked up in the covering tree (`storage.Find`,
   exact name then case-insensitive, verified by `FileID`). If the covering scan
   never entered it (excluded, other filesystem...) it gets a tree of its own.
   Bytes are therefore counted once and no directory is read twice.
4. **Optional symlink following** (`--follow-symlinks`) runs after the tree is
   built, sequentially in path order: a link to a directory already in the
   scan becomes `already_visited`; otherwise the target is scanned beneath the
   link. Doing it after the concurrent phase keeps the outcome deterministic.
5. **Finalize** (`storage.Finalize`): one single-threaded post-order pass over
   the sorted trees computes `Stats` and hard-link attribution (below). Because
   it runs after traversal and trees are sorted, results do not depend on
   goroutine scheduling — tests assert identical output for 1…32 workers.

## Concurrency model

* A fixed pool of `Workers` goroutines (default `min(2×GOMAXPROCS, 16)`) pulls
  directory tasks from a LIFO stack guarded by a mutex and condition variable
  (termination = pending counter reaches zero). LIFO keeps the frontier at
  roughly depth × fan-out instead of tree width.
* `ListDir` opens, reads and closes within one call, so **open descriptors ≤
  workers**. There is no goroutine per directory and no unbounded channel.
* A directory node is written only by the worker that owns its task, and only
  when it *publishes* its result under the engine mutex. Nodes need no locks.
* **Cancellation.** The context is checked per directory and between batches of
  256 entries inside `ListDir`. A read blocked in the kernel (a macOS permission
  prompt, a hung network or File Provider mount) cannot be interrupted, so after
  cancellation the scan waits `AbandonAfter` (2 s) and then *abandons*
  stragglers: their directories become `not_scanned`, queued work is marked
  likewise, and a late result is discarded at publish time. The caller gets a
  consistent partial result promptly. Reads pending ≥ 3 s are surfaced in
  `Progress.Stalled` so the CLI can say "waiting on X".
* **Progress** is a callback fed from atomic counters by one ticker goroutine; the
  scanner knows nothing about terminals.

## Storage accounting semantics

| Measure | Definition |
|---|---|
| Logical | sum of `st_size` |
| Allocated | sum of `st_blocks × 512`; each *path* counted (like `ls`/per-path views) |
| Unique | Allocated, but each `(dev, ino)` of a multi-link regular file counted once per scan, attributed to the first path in sorted traversal order |
| Reclaimable | **not computed** — policy, and not knowable from a file walk |

`Unique` equals `du -sk` for a tree (verified by tests and the benchmark script).
Details and APFS limitations: [accounting.md](accounting.md).

## Partial scans and errors

Failures never abort a scan. Each is an `Issue` on the node (`op`, class, message,
`warning` flag). Classes: `permission_denied` (EACCES), `operation_not_permitted`
(EPERM — on macOS usually privacy protection / Full Disk Access),
`vanished` (ENOENT/ENOTDIR), `error` (other). A file that disappears between
`readdir` and `lstat` is a *warning* (it no longer exists), not incompleteness.
The CLI exits 0 for permission-limited scans (expected on macOS) and states the
incompleteness in the report and, for JSON, on stderr; 130 for interruption.

## Platform boundaries

macOS-specific behaviour is confined to `internal/platform/darwin`
(`Stat_t` fields, `statfs`, `getfsstat`, mount flags) and is chosen in
`cmd/sweep/platform_*.go` by build tag. Everything else is portable Go and is
tested against `platformtest.MemFS`, which also injects permission errors,
vanishing files, extra devices and slow directories. A non-macOS stub exists only
so the module compiles; Linux and Windows are not supported.

`Provider.ListDir` returns entries *with* metadata so a future implementation
can use `getattrlistbulk(2)` (one syscall per directory instead of one `lstat`
per entry) without touching the scanner.

## How future components consume the data

* **TUI.** Run the scanner once, keep the `*storage.Result`, and navigate with
  `Node.Children`, `Subtree()` and `Path()`. Directory exploration never touches
  the disk again (scan once, explore many times). Sorting/filtering belongs in
  the view layer exactly as `report.BuildScan` does it (`report.Options`).
  Progress can drive a live view through the same `OnProgress` callback.
* **Classification.** A classifier is a pure function over `Node` metadata
  (`Path`, `Kind`, sizes, timestamps, `ID`, `Nlink`) plus the `targets` registry.
  It must produce *labels* and leave `storage` unchanged.
* **Cleanup planning.** A planner consumes classified nodes and the `Unique`
  vs `Allocated` distinction (deleting one hard link frees nothing). It must
  revalidate against the live filesystem before acting, because a `Result` is a
  snapshot. The read-only guard test (`internal/guard`) will need an explicit,
  reviewed exception for the first package that mutates anything.
* **History.** `Result` is plain data: serialising it (or its JSON report) is
  enough to build snapshots later; no scanner change is needed.

## Decisions and rationale

| Decision | Why |
|---|---|
| Whole tree in memory | "Scan once, explore many". Cost ≈ 300–400 B/entry (measured, see [performance.md](performance.md)); an arena/columnar layout is the known next step for very large volumes. |
| Aggregation after traversal | Deterministic hard-link attribution and results independent of scheduling; one cheap O(N) pass. |
| Identity-based root overlap | String prefixes fail on case-insensitive APFS, firmlinks and `/tmp` → `/private/tmp`. |
| `Provider` interface in `platform`, implementations beside it | One real boundary for tests (fault injection) and for the future bulk-stat optimisation. Not a plugin framework. |
| `syscall` instead of `golang.org/x/sys` | Everything needed is in the standard library for darwin/arm64; fewer dependencies. |
| Decimal (SI) display units | Matches Finder and `du -H`; IEC (`MiB`) accepted on input; JSON uses bytes. |
| Unique ≠ per-directory exact | Attribution is scan-global; a subtree may show less `Unique` than if scanned alone. Documented rather than hidden. |
| Abandon blocked reads after cancellation | Real macOS behaviour (privacy prompts, cloud mounts) otherwise makes Ctrl+C hang. |
| Tool probes (`go env`, `npm config get cache`, `brew`) for target paths | Authoritative locations; bounded, parallel, skippable with `--no-probe`. yarn/pnpm are not probed because corepack shims may download tools. |
| Skipped nodes contribute no size | A pattern like `*.log` must mean "do not count them". |

## Known limitations

* In-memory tree: very large volumes (tens of millions of entries) need GBs of RAM.
* One `lstat` per entry; slower than `du` when run sequentially (see performance).
* Allocated size overcounts APFS clones and cannot see snapshots or purgeable
  space; compressed and cloud-only files report small allocation
  ([accounting.md](accounting.md)).
* macOS privacy protection can make locations unreadable without Full Disk Access;
  some reads may block until the user answers a system prompt.
* Hard-link detection only sees links inside the scanned roots.
* Case-insensitive name matching in `Find` is a heuristic verified by file
  identity; exotic Unicode normalisation differences fall back to a separate scan
  (correct, just not deduplicated by lookup).
* Maven `localRepository` overrides in `settings.xml` are not detected.
