# Architecture

macOS and Linux are equal product targets. Aim for equivalent workflows,
using each system's APIs, filesystem evidence and terminology. Explain
differences and their resolution in [project status](../README.md#status-and-contributing).

Analysis, discovery, classification, reports, ordinary marking, planning
and Cargo Review (including live inspection) are read-only. Only a confirmed
ordinary selection can reach the [private manual executor](execution.md).
It has two native adapters: macOS on Apple silicon with writable local APFS,
and Linux with writable local ext4 without case folding.

This is the Rust implementation. It keeps the behaviour, CLI and JSON schema of
the Go prototype (ziflex/sweep#1, commit `2d31372`), whose design this document
was ported from, and fixes the prototype's concurrency and race defects
(table at the end).

## Components

One Cargo package: a library with a thin binary.

```
src/main.rs                 signals, real dependencies, exit status (no logic)
src/cli/                    clap commands; scan -> build report -> render; progress line; launches the explorer; probe admission
src/tui/                    interactive explorer: state machine, scan driver, query worker, terminal, views
src/applications/           chosen application locations, scan-bound record reads and portable parsers
src/home.rs                 validated HOME value, tilde expansion and exclusion inputs kept for replay (no OS code)
src/capacity.rs             bounded optional volume estimates for human output
src/report/                 view model (depth/top/min-size/sort), text + JSON renderers, units
src/storage/                arena builder, immutable ScanResult, aggregation, path location (no OS code)
src/scanner/                engine (worker pool), coordinator, roots, exclusions, progress
src/targets/                registry of well-known locations (one table per platform), passive resolution, configuration walk, opt-in probes
src/classify/               artifact classification: rules, engine, per-scan index, grouped accounting (no OS code)
src/policy/                 cleanup policy: static policy table, validated registry, pure assessment (no OS code); read by `sweep plan` and Cargo Review through `plan`
src/plan/                   snapshot cleanup candidates, review selection and allocation estimates
src/qualify/                plan-bound live evidence and scoped classifier/policy replay
src/execute/                private scan-bound manual requests, serial execution and outcomes
src/platform/mod.rs         Provider/DirReader traits, Meta, FileId, FsError, Platform (no OS code)
src/platform/attrbuf.rs     safe parser for getattrlistbulk buffers             (no OS code)
src/platform/mountinfo.rs   strict parser for the Linux mount table              (no OS code)
src/platform/darwin/        macOS implementation (rustix, libc, Core Foundation), volumes, bulk reader
src/platform/linux/         Linux provider (rustix, no unsafe): openat2, statx, getdents64; configuration reads; mounts; live file and /proc process observers
src/platform/procfs.rs      strict parsers for procfs process records (stat, fdinfo, maps, locks)   (no OS code)
src/platform/signals.rs     termination signal listener and explorer resize watch (signal-hook), macOS and Linux
src/platform/localtime.rs   localtime_r for the `files` date column
src/testkit.rs              in-memory Provider with fault injection and gates (tests, benches)
```

### Imports between components

A component names only the components listed for it. The table is the rule:
`components_import_only_what_the_architecture_lists` in `tests/readonly.rs`
reads it and compares it with the product sources in both directions, so an
import that is not listed fails and a listed one that is gone fails too. Add
an edge here, with its reason below, in the change that introduces it.

| Component | Imports |
|---|---|
| `main` | `cli`, `home`, `platform`, `scanner`, `tui` |
| `cli` | `capacity`, `classify`, `home`, `plan`, `platform`, `report`, `scanner`, `storage`, `targets`, `tui` |
| `tui` | `applications`, `capacity`, `classify`, `home`, `plan`, `platform`, `policy`, `qualify`, `report`, `scanner`, `storage`, `targets` |
| `applications` | `platform`, `storage`, `targets` |
| `tui::sweep` | `classify`, `execute`, `platform`, `scanner`, `storage` |
| `report` | `classify`, `plan`, `platform`, `policy`, `storage`, `targets` |
| `capacity` | `platform`, `scanner` |
| `scanner` | `home`, `platform`, `storage` |
| `storage` | `home`, `platform` |
| `targets` | `home`, `platform` |
| `classify` | `platform`, `storage`, `targets` |
| `policy` | `classify`, `platform`, `storage` |
| `plan` | `classify`, `platform`, `policy`, `storage` |
| `qualify` | `classify`, `plan`, `platform`, `policy`, `scanner`, `storage`, `targets` |
| `execute` | `platform`, `scanner`, `storage`, `tui` |
| `home` | none |
| `platform` | none |
| `platform::darwin` | `classify`, `execute`, `home`, `qualify`, `scanner`, `storage`, `targets` |
| `platform::linux` | `classify`, `execute`, `home`, `qualify`, `scanner`, `storage`, `targets` |

A row covers the sources under its path except those of a longer row, so
`tui` is the explorer without `tui::sweep` and `platform` is the portable
part: traits, value types and parsers. What follows from the table:

* Nothing but `tui::sweep` and the two native adapters names `execute`.
  `execute` names `tui` for one type, the confirmation token only
  `tui::sweep` can create ([execution contract](execution.md)).
* The native adapters sit below the portable `platform` types and above the
  components whose native halves they implement: the scanner's provider,
  the configuration reads of `targets`, the observers of `qualify` and the
  removal adapters of `execute`. The portable part imports none of them.
* `applications` checks platform evidence against storage entries and reuses
  the bounded configuration walk from `targets`. Only the explorer requests
  an application comparison. It has no connection to removal or policy.
* `classify` reads `targets` types (registered locations), never the
  filesystem, and never `policy`. `policy` reads `classify`, never the
  reverse.
* `plan` reads `policy` and `classify`. `sweep plan` and Cargo Review reach
  policy through it. `qualify` replays both for the selected plan handles.
* `scanner`, `storage`, `targets`, `classify`, `policy` and `plan` never name
  `report`, `cli` or `tui`. `report` never names `scanner`.
* `home` names no other component. It supplies one validated value.
* `testkit` is test support. No product source names it.

Test portable behavior against `testkit::MemFs` and drive the explorer
through `tui::Harness` on ratatui's `TestBackend`. Keep native integration
at the [platform boundaries](#platform-boundaries).

| Component | Responsibility | Must not |
|---|---|---|
| `platform::Provider` and `DirReader` | Define read-only `resolve_root`, `lstat`, `open_dir(path, expected identity)` and `read_batch` | expose mutation or read regular file contents |
| Darwin and Linux providers and observers | Use native read-only calls, verify capabilities and respect link, mount and automount boundaries | expose removal, invent missing evidence or fall back to weaker checks |
| `qualify` | Collect interval-scoped evidence for selected plan handles | grant permission or transfer evidence to the executor |
| `execute` and private native removal adapters | Consume a confirmed manual request and apply verified serial steps. `platform::darwin::removal` and `platform::linux::removal` implement this role, each bound to its own protection policy. | infer authority, accept a public grant, follow links, modify permissions or delegate |
| `scanner` | Build the tree concurrently under fixed bounds; honour cancellation | decide what is "junk"; print anything |
| `storage` | Hold the tree, aggregate it, answer queries; resolve a path to an entry (`storage::locate`, the only path-to-node contract) | touch the filesystem |
| `targets` | Name locations and resolve their paths | read the locations; say whether they are disposable; run tools unless asked |
| `classify` | Label what a scan contains from locations, layouts, project markers and names; group the scan's own figures by label | read the filesystem, a file's content or a credential; run tools; say what may be deleted; compute sizes of its own |
| `policy` | State the consequences (disposition, impacts) and prerequisites (preconditions) of removing a classified entry, with typed reasons | access the filesystem, processes or Git; authorize anything; bind to a kind instead of a rule id; be reached from `classify` |
| `plan` | Use sparse policy assessments to report whole units, handle review selections and estimate observed allocations | probe, qualify live requirements, start processes, mutate inspected storage or provide an execution surface |
| `report` | Turn a `ScanResult` into a view model and render it | scan, or truncate the scan |
| `tui` | Explore one `ScanResult` at a time: navigation, sorting, filters, search, selection accounting, rescans by generation | compute sizes other than from `stats()` or do I/O while rendering |
| `tui::sweep` | Present an ordinary selection, consume one confirmed request on its worker and retain the report through refresh | accept Review handles or arbitrary paths, call a mutation primitive or supersede a running operation |
| `cli` | Parse flags, run the pipeline, map outcomes to exit codes | contain accounting logic |

## Ownership and lifecycle

```
        ┌──────────── Engine (long-lived) ────────────┐
        │ fixed pool: `workers` OS threads            │
        │ bounded job channel (capacity = workers)    │
        └───────▲──────────────────────────┬──────────┘
          Job   │ (owned: path, expected   │ Msg::Dir (owned listing)
                │  identity, scan handle)  ▼  per-scan unbounded channel
   ┌────────────┴─────────────────────────────────────────┐
   │ Coordinator = the thread that calls Engine::scan     │
   │ owns ScanBuilder, task table, frontier, visited set  │
   │ commit listing + admit children in ONE step          │
   └──────────────────────────┬───────────────────────────┘
                              │ ScanBuilder::finish(self)
                              ▼
                 ScanResult (immutable, Send + Sync)
```

* **Engine.** Owns a fixed pool of worker threads fed by a bounded channel.
  Created once per process (a TUI keeps one across scans). Threads blocked in
  the kernel on behalf of a cancelled scan stay in the pool, so threads and
  open directories stay bounded by `workers` across repeated cancellations
  (`repeated_cancelled_scans_stay_bounded`).
* **Workers** own only the job they execute: one open directory (an
  `OwnedFd`, closed on drop) and the `Listing` they build. On Linux, opening
  that directory briefly holds a second descriptor, the `O_PATH` reference
  that is checked for automounts and identity before `"."` is opened through
  it; it is closed before `open_dir` returns, so descriptors stay ≤ 2 ×
  `workers` (`descriptors_bounded_by_workers`). They never see the
  tree. Before each job and between batches of 256 entries they check whether
  their scan is still live; a job from a finished scan is skipped.
* **Coordinator.** The calling thread alone owns `ScanBuilder`. Keep locks
  and interior mutability out of scan state. For each owned listing it sorts entries
  bytewise, applies exclusions, the filesystem boundary and directory-identity
  dedupe, appends the children contiguously, marks the directory `scanned`,
  and admits the child directories. It keeps at most two jobs per worker
  outstanding (one running, one queued, so a worker never idles while the
  coordinator processes its previous listing); the rest wait in a LIFO
  frontier of paths — never descriptors, which a job opens only when it runs.
  On Linux it polls for at most 50 µs before it blocks for the next listing,
  because blocking and waking can cost more than reading a small directory.
  Failed polls back off, so a shared CPU or slow reads cost almost nothing.
  A provider opts in with `Provider::POLL_LISTINGS`; macOS does not, because
  it was slower there ([measurements](performance.md#listing-hand-over)). The poll
  receives nothing: every event still goes through one `select!`, so ticks and
  cancellation keep their turn
  (`progress_ticks_take_turns_with_waiting_listings`).
  Default `workers` is `min(CPUs, 8)` (measured; see performance.md).
  **Publication and admission are one step**, so the Go prototype's
  publish-before-admit race cannot occur.
* **Pessimistic default.** Every directory is inserted as `not_scanned` and
  becomes `scanned` only when its listing is committed. Whatever the moment of
  cancellation, unfinished work can never be reported as complete
  (`cancellation_at_every_directory_is_coherent` cancels at every directory of
  a tree in turn).
* **Typestate.** `ScanBuilder::finish(self)` consumes the builder, runs the
  aggregation and returns `ScanResult`, which has only `&self` accessors and
  is `Send + Sync` (compile-time assertion). Workers never hold either type.
* **Late results.** Results travel over a channel that belongs to one scan.
  When `scan` returns, the receiver is dropped; a worker finishing later
  fails to send and its listing is dropped. Late results cannot reach any
  result by construction — there is no shared mutable tree to corrupt.

### Scan lifecycle and progress

The CLI runs five phases; only the middle three belong to the scanner and
appear in `Progress::phase`:

| Phase | Where it runs | Work | Cancellation |
|---|---|---|---|
| discovery | `Engine::run_blocking` (one pool task) | target registry: environment, configuration files, `--probe` queries | returns `Interrupted` at once; the CLI exits 130 with "interrupted during target discovery" and prints no report; probes see the token and kill their process group |
| `Resolving` | pool `Root` jobs | `realpath` of the parent, `lstat` of the final component, ancestor identities; for default targets this *is* the existence check | the scan finishes with every unresolved root `not_scanned` |
| `Traversing` | pool `Dir` jobs + coordinator | reading directories | see the cancellation contract below |
| `Finalizing` | coordinator thread | `ScanBuilder::finish` (one CPU pass, no I/O; ≈ 34M entries/s, i.e. ≈ 30 ms per million, performance.md) | **not interrupted**: a cancel arriving now changes nothing; `interrupted` reflects traversal only |
| `Complete` | — | the immutable `ScanResult` exists | Consumers decide whether to publish a [report](json-output.md#exit-codes). |

* `Engine::run_blocking(cancel, f)` runs `f` on the existing fixed pool and
  waits in `select!` on its result and the cancel token. A task blocked in the
  kernel keeps its slot until the kernel returns, exactly like an abandoned
  directory read, so repeated interrupted calls cannot accumulate threads
  (`blocked_pool_task_is_cancellable_and_bounded`). Queueing itself never
  blocks past cancellation (the bounded queue may be full of blocked reads).
  The discovery task may run up to four probes in scoped threads, each bounded
  by its timeout and the token, all joined before the task ends.
* `Engine::resolve(paths, cancel)` resolves paths like scan roots without
  reading any directory (`sweep targets`).
* There is **no synchronous filesystem call on the CLI thread** before the
  scan: the former per-target `lstat` pre-check is gone. Every default target
  becomes a root; `Missing` roots of a default-target run are reported as
  `targets_not_present`, and "nothing to scan" is decided after resolution.
* **Progress contract.** Snapshots are ordered by phase. The last snapshot has
  `phase == Complete` and `done == true` and is sent *after* `finish`, so a
  completion notification always means the result exists.
  `ScanHandle::progress` is latest-wins: a capacity-1 channel whose sender
  replaces an unconsumed snapshot, and which is closed after the final one —
  a consumer that reads nothing until the end still receives the completion
  snapshot, then disconnection (`slow_progress_consumer_sees_completion`).

### Cancellation contract

`CancelToken::cancel` sets a flag and disconnects a wake-up channel, so the
coordinator's `select!` returns immediately. The coordinator then stops
dispatching, leaves every unfinished directory `not_scanned`, drops the
receiver and finishes. No grace period exists (the Go prototype needed 2 s
because workers mutated nodes). Guarantees, precisely:

* `scan` returns a final, immutable `ScanResult` without waiting for any
  worker; measured latency is in [performance.md](performance.md).
* System calls already in progress (`open`, `getdirentries`,
  `getattrlistbulk`, `fstatat`, `realpath`) are **not interruptible**. Their
  thread keeps running until the kernel returns, holding at most one directory
  descriptor and one listing; the output is discarded.
* While such calls are pending, a subsequent scan on the same engine has
  `workers − blocked` threads available; stalls are reported through
  `Progress::stalled` (reads pending ≥ 3 s). A scan that cannot get a
  thread reports the roots the pool accepted and has not answered, and the
  next job the full pool refused, so it never waits behind a blocked pool
  without saying for what. The pool has at most `scanner::MAX_WORKERS`
  (256) threads.
* A second Ctrl+C can terminate report output early.

### Three identities

A path names an *entry*; an entry refers to an *object*; an object owns an
*allocation*. Hard links make the three differ, so they are kept apart:

| Identity | Key | Used for |
|---|---|---|
| directory traversal | `(dev, ino)` of a directory | read each directory once: root dedupe, nested-root detection, `already_visited` |
| namespace entry | a directory: its traversal identity; a non-directory: `(parent directory (dev, ino), stored entry name)`; fallback when the parent cannot be identified: the resolved path | root dedupe and binding of nested file roots |
| allocation | `(dev, ino, birth time)` of a non-directory | `unique_bytes` (accounting.md) |

Consequences: two hard links `a.txt` and `b.txt` requested as roots are two
entries (both `scanned`, two trees, logical and allocated bytes counted for
each) sharing one allocation (`unique_bytes` once). `f` and `./f` name the same
entry (`duplicate`). Linux compares final names byte for byte. On APFS,
`realpath` returned the stored name of a **regular file** even for case
and normalization aliases of a hard link in the
[accounting experiment](accounting.md#hard-links-and-file-identity).
Accept it only if
it resolves to the same identity under the same parent. Otherwise use
the requested name.

### Roots and overlap (identity is authoritative)

1. Each requested root is resolved as a pool job (it can block on network or
   privacy checks): the parent is `realpath`ed and `lstat`ed (the entry's
   parent identity), and the final component `lstat`ed — **never followed**.
   A final symbolic link is reported as a symlink entry with a
   `symlink_not_followed` warning (the Go prototype silently scanned the
   target).
2. A root with the same namespace-entry identity as an earlier one is a
   `duplicate`. Examples include APFS case and normalization aliases and
   directory firmlinks. Distinct hard links are not duplicates. On APFS
   `realpath` can [return a sibling's spelling](accounting.md#hard-links-and-file-identity)
   for a multiply linked FIFO. Apply the same precaution to sockets.
   During a scan, stream the verified parent's
   entries, prefer an exact byte match and otherwise require one equivalent
   name with the same inode. Recheck no-follow metadata and the parent
   stamp. Ambiguity fails root resolution. This extra parent read uses
   constant space in the number of entries and checks cancellation between
   reads. If listing is denied, retain the successful stat with the
   requested spelling and withhold the type evidence for review. Standalone roots
   keep their requested path. `Engine::resolve` never lists the parent.
3. A root whose ancestor (found by `lstat`ing the resolved path's ancestors)
   has the traversal identity of another root is **nested**: it is not
   traversed again. A nested directory root is bound (`covered`) to the
   directory the covering traversal admits with its identity; a nested file
   root is bound to the entry with its stored name in the listing of its
   parent directory — never to another hard link of the same file. There is
   **no fuzzy name matching**: the stored name is exact bytes, and the
   lookup uses the parent identity and the entry's raw bytes.
4. Nested roots the covering scan never entered (inside an excluded, other-
   filesystem, unreadable or changed location, or a file renamed away during
   the scan) are scanned as their own tree once the covering traversal is
   done; the covering node contributes no bytes in those cases, and
   allocation identity keeps `unique_bytes` from counting a renamed file
   twice.
5. A directory seen twice during traversal (concurrent rename, HFS+ directory
   hard links) becomes `already_visited` with a `changed` warning. The skip
   stands only if the path that claimed the identity was read. A directory
   renamed before its read is missing at the old path and skipped at the new
   one, so its contents were counted nowhere. When traversal ends, such a
   second sighting takes the state of the failed claim: `unreadable` with
   a `changed` error, or `not_scanned` after cancellation. Both parents then
   show lower bounds. The second sighting keeps its metadata for display,
   but only the first contributes directory counts and bytes.

### Nested roots and attachments

Arena parents never cross between trees, so a consumer that aggregates
*logical* descendants follows `storage::locate::attachments(result)`.

**Contract.** A tree has one attachment per scanner-established spelling
of its root that places it inside another tree: its stored path and the
resolved path of every requested root the scanner matched to the tree
root by identity (`RootRecord::node`: duplicate spellings, firmlink-style
aliases). Nothing else is a spelling: no path is derived from text, no
name is folded, a requested (unresolved) spelling is never used. Each
attachment states its `Anchor` (`At` the entry of another tree that holds
the spelling's parent directory, `Below` the deepest recorded entry on the
way when intermediate directories were not recorded, or `Detached`), its
`representation` (the entry of another tree at exactly that spelling,
normally an excluded, other-filesystem or already-visited placeholder) and
whether it came from an `alias`. Resolution uses the same `EntryPoints` as
every other lookup (aliases of the *enclosing* tree and covered roots
included), skips entry points inside the tree itself (an alias inside its
own tree is no relationship), and costs (trees + requested roots) × path
depth. Equal relationships (same anchor and representation) are reported
once; a tree no spelling places anywhere has one `Detached` attachment;
output is grouped by tree in tree order, spellings in byte order, so it is
independent of root order and worker count.

**Consumers** must follow every attachment and count each tree once per
aggregate: several relationships of one tree are legitimate (the same
directory reached under two recorded spellings), transitive ones compose
(a tree inside a tree inside a tree), and inconsistent ones (a tree that
lies, transitively, inside itself) are impossible for one consistent
observation and are reported, never resolved. Duplicate and covered roots
are not trees, so following attachments never counts an entry twice. A
independently materialized representation at the same location, including
an empty directory or a regular file, is reported and never merged silently.
An excluded, other-filesystem or already-visited placeholder is not a
second complete observation. Typed kind and device/inode/birth-time identity
can establish disagreement, but matching identity does not prove that two
independent observations are equivalent over time; incomplete metadata
leaves authority unresolved. The cleanup policy keeps each tree's
own fold and the "directly inside" relation between trees (sorted,
deduplicated edges; cycles found once with an iterative Tarjan pass) and
folds every reachable tree into an assessment once (a visited set);
protected content in a nested root dominates every logical ancestor, and
units resolve across trees (`CrossTree`, the most restrictive enclosing
unit over every relationship).

### Scan identity

A `ScanResult` carries a `ScanIdentity`, created once by
`ScanResult::from_builder`: a data-free `Arc` allocation compared by
address (`Arc::ptr_eq`). Every holder keeps the allocation alive, so its
address cannot be reused while anything refers to it; no global counter,
clock or filesystem access is involved (it runs under Miri). `with_timing`
and cloning preserve it. Everything derived from a result
(`Classification`, `Summary`, `Analysis`, `policy::Assessor`, and
plans) records the identity and is accepted only by `belongs_to(result)`:
entry counts, root paths and generation numbers are never treated as
identity (two scans of the same filesystem have equal counts and paths).
Point and child-tag lookups return `ComputeError::Mismatch` before reading
a foreign node or visiting children. The explorer installs a classification
only if it belongs to the result it displays; the CLI report and the summary refuse a mismatch
(`ComputeError::Mismatch`). The identity is process-local.

### Root ancestry and manual removal

Root resolution already examines each ancestor for overlap. Retain the
directory birth times with those identities. Store complete chains that
agree with the resolved parent in a private table per materialized tree,
nearest parent first. Gaps stay unavailable. The 88-byte arena record,
overlap rules, aggregation and report formats are unchanged.

The private executor shares the immutable scan. `Request::prepare_with`
owns normalization and operation order. It records the postorder offset
for entering each directory and retains directory identities for home
protection. Preview uses that exact request and sums stored statistics
for its disjoint roots. Each entry remains
a namespace operation even if its allocation is shared. The private
`authority` module consumes the request and an interactive decision.
Only after checking the whole request against the account home does
the driver enter the first branch. The adapter checks each directory's
immediate names before touching its contents, binds each consumed step
and checks emptiness again at directory removal. It holds at most a
parent, a child and an enumeration descriptor. The synchronous driver owns the
result even after cancellation. Abandonable scanner jobs cannot provide
this guarantee. See [execution](execution.md).

### Identity-verified reads (`platform::darwin`)

* `open(path, O_RDONLY | O_DIRECTORY | O_NOFOLLOW_ANY | O_CLOEXEC)`. Root
  paths are resolved beforehand, so legitimate paths contain no symbolic
  links; `O_NOFOLLOW_ANY` rejects a link inserted into *any* component
  concurrently (`ELOOP` → class `changed`). `O_DIRECTORY` makes reading file
  contents structurally impossible.
* `fstat` on the opened descriptor must return the `(dev, ino)` recorded when
  the directory was discovered; otherwise the directory was replaced and the
  read is refused (`changed`).
* Entries are examined relative to that descriptor (`fstatat` or
  `getattrlistbulk`), so a concurrent rename of an ancestor cannot redirect
  metadata reads.
* **Mount boundaries.** A child is a boundary if its `st_dev` differs from the
  root's **or** it is a mount point. The second test matters on APFS volume
  groups: `/System/Volumes/Data` reports the same `st_dev` as the sealed system
  volume. The `fstatat` backend consults a mount table captured with
  `getfsstat` when the provider is created; the bulk backend uses the kernel's
  `DIR_MNTSTATUS_MNTPOINT`. (Without this, scanning `/System/Volumes` walks
  the entire data volume and reaches the `auto_home` automount — found during
  qualification.)

### Identity-verified reads (`platform::linux`)

LINUX.1a, from the findings of the [Linux study](research/linux/README.md).
The Linux binary uses it for the routes the [platform gate](#platforms-and-routes)
admits.

* **Mandatory capabilities.** `Linux::new` probes `openat2` with
  `RESOLVE_NO_SYMLINKS` and `statx` with `STATX_MNT_ID` (Linux 5.8) on an
  `O_PATH` descriptor of `/`, which needs no read permission. A missing or
  refused call (`ENOSYS`, a seccomp `EPERM`, `EINVAL`/`E2BIG`, a mask without
  the mount ID) fails construction with an error naming the call and the
  requirement. Any other failure (`EACCES` from a security module, `EIO`)
  also fails construction, reported as a check that could not be made rather
  than as an old kernel. There is no fallback: a final-component check misses
  ancestor links (L2).
* **Open.** `openat2(path, O_PATH | O_CLOEXEC, RESOLVE_NO_SYMLINKS)` rejects a
  link in *any* component (`ELOOP`, and `ENOTDIR` for a replaced directory →
  class `changed`). `RESOLVE_NO_XDEV` is never used: an explicit root may lie
  across a mount (L3). `statx(AT_EMPTY_PATH)` on that descriptor must report a
  directory with the recorded `(dev, ino)` (one 64-bit `makedev` encoding) and
  gives its mount ID. Only then is `"."` opened relative to it with `O_RDONLY |
  O_DIRECTORY | O_CLOEXEC`: the same object, never looked up again. `"."` is
  a lookup and needs search permission, so a directory that is readable but
  not searchable is reopened through `/proc/self/fd/N` instead (a jump to the
  object, read permission only; the one open without `RESOLVE_NO_SYMLINKS`)
  and its kind, identity and mount ID are verified again. Without procfs it
  is `permission_denied`.
* **Automount checks before opening a directory.** `AT_NO_AUTOMOUNT` protects examination
  only: any open with `O_DIRECTORY` or an open intent mounts an untriggered
  automount point (systemd `.automount`, autofs maps, NFS referrals), possibly
  blocking on the network. `O_PATH` without `O_DIRECTORY` does not. A
  directory whose `O_PATH` descriptor is on autofs (`fstatfs`) or carries
  `STATX_ATTR_AUTOMOUNT` (set for referrals; autofs does not set it) is not
  opened: it is `unreadable` with class `automount_not_triggered`, as a root
  or during traversal if admitted by the scanner. A listed entry with
  `STATX_ATTR_AUTOMOUNT` is flagged as a mount point and normally skipped
  as `other_filesystem`. Limitation: directories are opened by absolute
  path, so an automounted *ancestor* that expires during a scan is mounted
  again by the kernel when a directory below it is opened. The
  configuration walk (`platform::linux::config`) opens its directory
  prefixes with the same `O_PATH` call and never binds through one on autofs
  or carrying `STATX_ATTR_AUTOMOUNT` ([targets](targets.md#configuration-read-contract)).
* **Listing (L1).** One `getdents64` per refill into a 32 KiB buffer that is
  drained completely before the next call; names wait in an owned queue across
  `read_batch` calls, so no batch limit discards records. End of directory is
  only a zero-length `getdents64`. Any error, including `ENOENT` for a
  directory removed after open (which `rustix::fs::Dir` would report as the
  end), keeps the entries already listed and makes the directory `unreadable`.
  `EINTR` is retried a bounded number of times.
* **Examination.** One `statx(dirfd, name, AT_SYMLINK_NOFOLLOW |
  AT_NO_AUTOMOUNT)` per entry, relative to the verified descriptor. Required
  fields are type, mode, inode, mount ID, size and blocks, for directories
  too (an unreported directory size is not 0); an entry missing one is `unreadable` (`lstat`, `ENOTSUP`)
  without identity or size. Allocation is `stx_blocks × 512`,
  checked. Birth time comes only from `STATX_BTIME`, otherwise it is the weak
  zero sentinel; the change time is never substituted. A failed examination
  keeps only the `d_type` kind.
* **Mount boundaries.** A child whose mount ID differs from the open
  directory's is a mount point, *whatever its kind*: bind mounts keep the
  device number, and a file can be mounted over a name. The device comparison
  of the scanner still applies.

### Live observers (`platform::linux::{live, processes}`)

LINUX.3 implements `qualify::FileObserver` and `qualify::ProcessObserver`
on Linux with the same read-only calls as the provider
([qualification](qualification.md#linux)).

* **Walk.** Each component is opened with `openat2(parent, name, O_PATH |
  O_CLOEXEC, RESOLVE_NO_SYMLINKS)` (equivalent to `O_NOFOLLOW` for one
  component), admitted (not autofs, no `STATX_ATTR_AUTOMOUNT`) and then
  opened as `"."` (`open_admitted`, shared with `Linux::open_dir`, with the
  same `/proc/self/fd` reopen for unsearchable directories). The parent is
  closed before the child's `"."` open: at most two descriptors. An
  automount on the path is `MountCoverage`, never opened.
* **Names.** A child's raw name is confirmed only on a filesystem that
  cannot fold names (a documented `fstatfs` type table) or, for types that
  can (ext4, f2fs, tmpfs), when `FS_IOC_GETFLAGS` on the open parent lacks
  `FS_CASEFOLD_FL`. Anything else is `NamespaceUnconfirmed`. The ioctl reads
  flags only; `tests/readonly.rs` admits no other ioctl.
* **Mounts.** `qualify::MountKey` is portable: Darwin wraps its `fsid`,
  Linux records, per decoded mount point, the stack of mount IDs in
  `/proc/self/mountinfo` order. A boundary needs a signal (a different
  `STATX_MNT_ID`, a reported `STATX_ATTR_MOUNT_ROOT` or another device).
* **Processes.** `/proc` is admitted like a directory and verified as procfs;
  process directories are pinned as `O_PATH` descriptors and their start
  time read before and after (the shared `qualify::process::inventory_indexed`).
  `cwd`, `root` and `fd/<n>` are examined by the one `statx` that follows a
  link (procfs magic links resolve to the object without an open); procfs
  files are read whole through the bounded leaf open of the configuration
  reader (`O_RDONLY | O_NONBLOCK | O_NOCTTY | O_NOFOLLOW`,
  `RESOLVE_NO_SYMLINKS`, `PROC_SUPER_MAGIC` on the descriptor). The record
  parsers live in the portable `platform::procfs` and run under Miri.

### Metadata backends

The two backends below implement Darwin metadata reads. Linux uses the
[`statx` contract](#identity-verified-reads-platformlinux).

| Backend | Calls per directory | Notes |
|---|---|---|
| `fstatat` | `getdirentries` + one `fstatat(AT_SYMLINK_NOFOLLOW)` per entry | what `fts`/`du` do |
| `bulk` | `getattrlistbulk` (≈ 64 KiB of entries per call) + one `fstatat` per *directory* entry | directories are re-examined because the kernel reports the covered directory for mount points and the firmlink object (not its target) for firmlinks such as `/usr/local` |

`bulk` is the default (`--metadata-backend fstatat` selects the other, a
hidden diagnostic flag). A file or directory with a zero birth time from
stat needs one additional named lookup for [epoch evidence](execution.md#epoch-creation-times).
This uses the open parent without enumerating it again.

**Bulk attribute contract.** The kernel reports, per entry, which requested
attributes it actually returned. `platform::attrbuf::check` enforces:

| Group | Attributes | Required for | If missing |
|---|---|---|---|
| traversal | `NAME` | all | the buffer is malformed (backend fallback) |
| traversal | `OBJTYPE` | all | re-examine with `fstatat` |
| traversal | `DIR_MOUNTSTATUS` | directories | mount table decides |
| identity | `DEVID`, `FILEID` | non-directories | re-examine with `fstatat` |
| accounting | `FILE_ALLOCSIZE`, and `FILE_DATALENGTH` or `FILE_TOTALSIZE` | non-directories | re-examine with `fstatat` |
| descriptive | times, `ACCESSMASK`, link count | optional for accounting | stored as 0 when missing, with a separate flag for absent permissions |

The parser validates the name before any re-examination, even when
attributes are missing. The name must be nonempty, follow the fixed
fields, have exactly one terminating NUL and contain no slash. Unknown
attribute layouts and malformed names trigger the existing bulk fallback.
No lookup uses a truncated prefix.

A per-entry error also means re-examination. A value whose bit *was* returned
is trusted even when it is 0 (an empty file), so "missing" and "zero" are
never confused. Re-examination is one descriptor-relative
`fstatat(AT_SYMLINK_NOFOLLOW)`; if it fails the entry gets that error
(`unreadable`) and carries **no identity** — it never enters allocation
accounting with a defaulted `(0, 0)`. Directories are always re-examined
(table above), so the contract applies to their bulk metadata only for
traversal.

**Named pipes and Unix sockets.** A successful bulk record must return
`VFIFO` for a pipe or `VSOCK` for a socket. Direct use for manual review
also requires the common
comparison fields, link count and data length. The existing stat fallback
can supply missing fields for an incomplete record. Conflicting successful
observations leave the entry ineligible. When a later batch triggers a
whole-directory rewind, compare the second observation of an emitted name
with its original row. A failed or missing recheck withholds type evidence
without duplicating the row. Revisited names count toward the reader's
batch limit so that cancellation stays bounded. A directory listing hint
cannot supply this evidence. Darwin stat and Linux `statx` check `S_IFIFO`
or `S_IFSOCK` in the same no-follow observation as the metadata. Linux also
checks the returned type and comparison bits. See [named pipes](execution.md#named-pipes)
and [Unix sockets](execution.md#unix-sockets).

**Explicit Unix epoch.** A flag in the 88-byte record belongs to one
observation of a regular file or directory. The returned mask must cover
the stored name, type, device, file ID, permissions, creation time
`(0, 0)`, modification time and change time. A file also needs data
length and link count. A directory needs an explicit mount status with
the mount point bit clear. Its length and link count have different
meanings across Darwin APIs.

Bulk can establish file evidence in one record. Both readers already
stat directories. When stat reports a zero birth time, the reader,
stat fallback and direct root resolution corroborate it with a no-follow
`getattrlistat` on the verified parent descriptor. A successful bulk
record that contradicts the directory observation prevents the flag.
Missing attributes cannot be filled by combining partial records.
The allocation sort withholds file evidence on conflicting link observations.
Directories stay outside that sort. No lookup or listing runs at preview.

Only [manual removal](execution.md#epoch-creation-times) consumes the
flag. Every binding requires fresh evidence for the entry and all epoch
directories in its enclosing chain, even after an earlier operation
verified the same parent. On macOS an ancestor above the materialized
tree has only an allocation identity and cannot supply that evidence.
The allocation key, `AllocId::weak()` and accounting stay unchanged.

On Linux the flag comes from the `statx` record itself: `STATX_BTIME` in
the returned mask with a creation time of `(0, 0)`, in a record that also
returns the link count and the modification and change times. Files,
symbolic links and directories carry it. The scan also records it for
each directory above a root, beside that chain's allocation identities,
so [removal on Linux](execution.md#linux) can identify those directories.

**Backend fallback.** If `getattrlistbulk` reports that the filesystem cannot
serve it (`ENOTSUP`, `EOPNOTSUPP`, `EINVAL`, `ENOSYS`) or returns a malformed
buffer, the same identity-verified descriptor is rewound and read with
`getdirentries` + `fstatat` for the rest of that directory, skipping names
already emitted, so no entry is duplicated or lost and no second `open` (with
its own race window) is needed. Other errors (`EACCES`, `EIO`, …) are real
read errors: entries listed so far are kept and the directory is
`unreadable`. The state machine is tested against a fake source that injects
missing attributes, errors after N entries and failing fallbacks; on real
systems (`/usr`, `/System/Library/Frameworks`, `/Library`, `/Applications`,
`/dev`, and a fixture of symlinks, FIFOs, sockets and compressed files) no
entry needed re-examination. Both produce identical metadata (except directory link counts, which no
accounting uses) on synthetic fixtures (sparse, compressed, hard links,
symlinks, FIFOs, NFD names, > one buffer of entries) and on `/usr`,
`/Library/Apple` and `/System/Volumes`; see
[performance.md](performance.md#native-api-qualification). Buffer parsing is
safe, bounds-checked Rust in `platform::attrbuf`, tested on synthetic and
truncated buffers on every platform (and under Miri in CI).

### Registry observations

`targets::resolve_observed` runs the static definitions of the platform's
table in `targets/registry.rs` once over captured inputs and the supported
parsers. The platform is a value (`platform::Platform`) passed by the
caller, never the build target, so both tables are testable on every host.
`Resolution` pairs ordinary target values with per-target dependency evidence
in registry order, followed by the platform's context locations (Linux
personal folders from `user-dirs.dirs`), which classification can anchor at
but which are never scanned or listed. `classify::RegistryContext` shares the locations and this
evidence immutably through classification and the plan. Only the values
feed the rules. Neither the scanner nor the policy assessor reads a file
for resolution. Classification from bare `Locations` remains available
without evidence of original discovery.

Discovery runs on the existing engine pool. Live reconstruction uses the
separate qualification worker once per candidate, without a probe, expected
locations or a cross-unit cache. The configuration walk (`targets::walk`,
over the Darwin or Linux metadata calls) holds at most one parent and one
file descriptor at once and releases both before replay. Only this reader
resolves configuration links. Namespace checks
and scanner traversal retain their no-follow contract. See the
[read and privacy limits](targets.md#configuration-read-contract) and
[comparison rules](qualification.md#registry-comparison).

### Application records

The [application browser](tui.md#compare-applications) has a separate,
explicit scope. The driver supplies a passive proposal from the session
home and XDG environment. The user edits up to 64 ordered locations.
On Linux, sources come first in desktop priority order, then any
explicit file directories. An opt-in final **Caches** location has its
own role on both platforms. It supplies neither records nor target files.
With the toggle off, application discovery has its original locations and
reads. Turning it on asks the driver for the session's cache suggestion
without accessing the filesystem. Missing Home or an ignored override
remains visible. A path can only take another role through a new preview
and scan. An edited source order stays fixed. On confirmation the driver
rechecks unedited XDG suggestions and the separate cache proposal, even
after a source edit. The scanner compares resolved path bytes
with the proposal before scheduling a listing. A difference returns a new
preview. A rescan keeps the confirmed locations and stops if a directory
would resolve elsewhere. Ordinary scans keep their existing resolution
rules. No record can supply a root, probe, command or additional scan.

The generation driver borrows the finished arena to enumerate candidates,
parse records and prepare rows. Only direct source children qualify.
The scanner still covers the whole request with its normal boundaries,
exclusions and worker count. A covered root's materialized path must
match the confirmed native spelling. A directory renamed during traversal
cannot carry a source role to its new location.
The job joins an absolute desktop target through the scan's entry points,
checking its exact parent, spelling and kind. A bundle needs the exact
scanned `Contents/Info.plist` and `Contents/MacOS` entries. The join
keeps one measurement per node and every contributing source. Desktop
IDs follow request order even when workers finish in a different order.
After reading the bounded declarations, the driver checks each shared
target once. A failed target observation invalidates all its associations.
Each source record is checked separately.
The [APP.0 cases](research/app0/README.md) explain the limits of those
declarations.

After ordering the installation rows, the driver [matches fixed cache
layouts](../src/applications/discover/caches.rs) to their verified
declarations. It keeps references to each contributing row and source.
Each layout costs one lookup, regardless of the number of copies.
Discovery uses literal child names from the
[source inventory](research/sources.md#application-cache-evidence) below
the confirmed cache root. It follows the scan's own child edges and
checks directory state and filesystem boundaries at each step. A
separately scanned nested root cannot bridge a missing edge. The driver
uses the existing component budget and cancellation checks. Neither a
per-application traversal nor a second scanner is needed.

The native session supplies the [configuration reader's](targets.md#configuration-read-contract)
descriptor operations. The driver sends one path with its expected
directory and file stamps to the fixed pool at a time. A cancelled read
can occupy a worker until the kernel returns. It holds no scan or index.
The application reader permits **zero** links.
It checks the complete ancestry against the scan, including directories
above each tree, birth evidence, conflicts and recorded Linux mount IDs.
It opens only scanned regular metadata leaves, rechecks each descriptor
before and after the bounded read and rebinds the path afterwards.
The measured main file or desktop target gets a metadata check, never a
content read. The reader checks the record again before joining it to the
target. A cache directory gets a metadata-only check through the same
ancestry, identity, mode and mount checks. No cache payload is read.
Its totals, including lower bounds and per-path hard links, come from the
one scan. Missing or inconsistent evidence leaves a gap. These checks
describe a sequence of observations. They confer no authority and cannot
guarantee that a path will stay unchanged.

| Bound per comparison | On reaching the bound |
|---|---|
| 65,536 direct source entries, 2,048 candidate records | Stop collecting candidates and report the limit in Coverage. |
| 1 MiB per record, 16 MiB across attempted reads, 262,144 path components across verified walks | Reject an oversized record. Stop discovery if a shared budget runs out. Each walk also respects the platform path limit and 512 directory steps. |
| XML with up to 16,384 nodes and 32 nested values, desktop entries with up to 8,192 lines of at most 16 KiB | Reject unsupported structure, duplicate keys and ambiguous declarations. Keep only needed fields. |

The driver prepares escaped text and both allocated-size orders. It
publishes one event containing the scan and its index. Installation
requires the active generation, matching locations and [scan identity](#scan-identity).
Cancellation discards the pending comparison. Replacement and removal
projection invalidate it and any temporary Explorer return position.
An ordinary switch or rescan requires a readable location. A successful
mandatory refresh can report every location missing after a removal.
The state machine wraps only the active panel and pages through sources.
Rendering reads prepared rows without queries, I/O or sorting.

Copies share one prepared cache explanation with separate source links.
Cache sizes never feed application totals or ranking. A visit saves the
ordinary Explorer position and filters, then reveals the exact node of
the measured directory. An unavailable candidate has no visit target.
The browser cannot mark a path or request removal. Once the user marks
an entry in Explorer, the existing [manual selection and confirmation
contract](execution.md#confirmation-boundary) applies to every mark.
A projected result has no application index. Only a successful replacement
scan can supply fresh cache measurements.

### Classification (`classify`)

A pure function of two inputs: the immutable `ScanResult` and the resolved
registry (`classify::Locations`: home and each target's path). It reads no
file, runs no process and starts no thread; it works on the in-memory arena by
exact child-name lookups. Output is a `Classification`, a sparse sorted index of
16-byte direct labels bound to exactly one scan result by its
[identity](#scan-identity), plus `Summary`
(grouped accounting folded from the scan's own per-entry figures) and, bundled
for the explorer, `Analysis`. Ownership follows the scan's: built once, shared
immutably (`Arc`), never mutated, dropped with its result. The CLI runs it
after the scan; the explorer runs it on the query thread (`Spec::Classify`,
latest-wins, generation-checked) so the UI thread only ever reads the finished
index. Cancellation is a predicate checked every 4096 units of work.
Evidence is typed (`classify::Expect`: the described entry and every marker,
signature and corroborating child must have scanned metadata of the
documented kind; symbolic links never qualify). Registered locations resolve
through `storage::locate::EntryPoints`, the same contract the explorer's
navigation and rescan reconciliation use (`tui::locate` re-exports it): every
tree and every matched requested root, most specific first, continuing after
a failed descent. Identity and evidence are separate steps: the most specific
entry point to resolve a spelling decides which entry is the location (a
placeholder never supersedes an independently scanned entry), and the
strongest provenance among the entry points that reached that entry decides
how well it was observed, so redundant requested roots never weaken a label.
A location outside the scan that contains a tree root (a regular file or a
directory, never a link or an entry without metadata) gives that root context
with an explicit provenance and at most `inferred`; no entry is invented for
it. Grouped accounting keeps entry-oriented figures
(exclusive, by effective confidence, with their contributors) apart from
root-oriented ones (inclusive, computed per selector).
Behaviour, evidence and the rule inventory: [classification.md](classification.md).
Miri covers the portable engine, index and accounting. Ordinary tests also
verify documentation inventories and the full cancellation workload.

### Cleanup policy (`policy`)

A pure function of the immutable `ScanResult`, its `Classification`, a
validated `policy::Registry` (a static table bound to classification *rule
ids*, checked once by `Registry::new`) and a `ToolContext` (exact tool
releases; always unknown until version detection exists). `Assessor::new` prepares one
scan result in memory proportional to the *directly labelled* entries (the
classification index is already sparse): nearest labelled ancestor, covering
policy, own contribution and a fold of everything labelled below, built
bottom-up without allocation per scanned entry; cancellation is checked
every 4096 labelled entries, and per tree its own fold, its attachments,
the trees directly inside it, a cycle flag and its filesystem-boundary
count follow the [attachments](#nested-roots-and-attachments) (linear in
trees plus attachments; an assessment that reaches nested trees walks
them once each). `Assessor::assess(entry)`
answers on demand with an `Assessment` (disposition, capability, cleanup
unit, effects, impacts, preconditions, the applied policies and sorted typed
reasons). Sweep never delegates cleanup to a tool: tool mechanisms are
research-only lifecycle evidence on the policies and never reach an
assessment. Nothing in it is a permission:
the most restrictive contribution wins, protected descendants always
dominate, weak, inherited, contextual or ambiguous evidence only ever makes
an affirmative policy more conditional, and every affirmative result
requires independent live revalidation. Collection membership-format
qualification uses the same evidence contract
used for individual members. It checks common evidence once per collection
assessment and checks each member's structure and direct classification
without recursively assessing every member. Conflicts follow attachments
through affected enclosing units while restrictive evidence from all views
continues to aggregate. The assessor borrows its
inputs immutably and owns only its own arrays; it has no `unsafe`, no OS
code, no I/O and no interior mutability, and `tests/readonly.rs` rejects
filesystem, process, thread, environment and lock use in `src/policy`.
The planning report consumes these assessments. See the [policy
inventory](policy.md) and [research behind each policy](research/README.md).

### Cleanup planning (`plan`)

The planner binds its candidates and selection to one immutable scan. It
enumerates policy-backed direct labels through a single assessor. Each
entry-level assessment remains with its materialized observation. For
competing views of a directory traversal identity, the planner folds
disposition and requirement sets into a separate assessment with an
unresolved boundary. Policy preserves positive filesystem-boundary
evidence even when other attachments remain unresolved.

Only potential units enter the cached allocation accounting. The plan
also builds typed diagnostic counts across candidates and observations,
independently of report filters. The report ranks rows by profile and
status, then measurement and lossless path, and builds detail only for
displayed rows. See [Planning](planning.md).

### Volume capacity

The disk command and explorer keep the same `platform::Volume` block
counts. The explorer's driver takes the materialized tree roots, skipping
final symlinks, directories still awaiting admission, changed roots and
refused automounts. After `Finished` it calls `volume_of` on the engine pool,
deduplicates by mount and publishes the sorted readings immediately.
Supersession or shutdown stops the driver waiting and prevents the worker
from starting another lookup when a blocked call returns. Ctrl+C during
traversal still permits readings for the partial result.
Explicit `disk` paths follow final links. Neither command adds a scan.

On Linux, `platform::linux::mounts` reads `/proc/self/mountinfo` through a
verified procfs descriptor (at most 8 MiB, rejected rather than truncated)
and parses it with the OS-free `platform::mountinfo`, which rejects a
malformed record, a repeated mount ID or a table without a final newline.
Only the mount source may be empty: the kernel prints the source a mount
was created with, which can be the empty string. Mount points are always
absolute. A root is kept as printed: nsfs prints the namespace, such as
`net:[4026532376]`, for every `ip netns`, Docker or snap namespace file.
Comparing it with a path never matches. A table that is not
procfs's or never parses is `FsError::mount_table` ("the mount table
could not be read reliably"), never an errno.
`volume_of` canonicalizes the path, takes its mount ID from `statx`,
measures with `statvfs` and checks the mount ID again. `volumes` measures
only visible mounts of allowlisted local types with a `/dev/` source and
omits a subtree bind mount when the filesystem's root is mounted visibly.
The disk command's default listing adds mounts at or below `/media`,
`/mnt` and `/run/media/$USER` and skips a device already listed. Linux has
no important-write estimate. See [accounting](accounting.md#free-now-on-linux-rust).

For human display only, `capacity::Estimates` queries the distinct
writable local APFS mounts. A fresh Core Foundation file URL avoids
reusing cached properties. The adapter checks the mount, device, type,
flags and total again after the read. An unusable result drops the
estimate alone. See [accounting](accounting.md#free-now-and-macos-availability-rust)
for the bounds and interpretation. Scan totals, policy, cleanup and
JSON v1 never consume it.

The public property read is synchronous. A blocked call on the scanner
pool could take the sole worker needed for a rescan. Instead the CLI or
session starts at most one serial reader on demand, using the existing
crossbeam channels and cancellation token. A rendezvous channel holds no
backlog. One 500 ms budget covers dispatch and replies for the entire
batch. Cancellation or expiry drops the pending reply receiver. Each
request has its own one-slot reply, so a later scan cannot receive an
old answer. The driver publishes any accepted figures under the same
generation. The app also checks the loaded generation. Dropping the
sender lets the worker exit when the current call returns. The system
call itself may outlast the budget. No joins or replacement readers
can delay teardown or accumulate on retry.

### Explorer session (`tui`)

```
main thread: crossbeam select! over ──┬─ input thread (crossterm poll/read, bounded 64)
  App::update → effects → draw        ├─ driver thread: owns Arc<Engine>; generations:
  (blocks when idle; 250 ms tick      │    discovery (run_blocking) → spawn_scan → volumes
                                      │    optional capacity reader (serial, no queue)
   only while a scan runs)            │    events bounded 16, progress bounded 1 latest-wins
                                      ├─ query thread: search / largest files /
                                      │    selection accounting / classification /
                                      │    review queries / scan diagnostics / tree times
                                      │    (cancellable, latest-wins per kind)
                                      ├─ live Review inspection (read-only)
                                      ├─ manual Sweep (one job, sampled progress, result)
                                      └─ process signal token (signal listener)
```

`tui::app::App` is a pure state machine (messages in, effects out). Its
`update` takes one message and the time, reads no clock and performs no
I/O. The runtime owns every thread, channel and token and writes no state
([who changes the state](tui.md#who-changes-the-state)). Every
driver event carries a generation; events of replaced generations are
ignored. The engine and its pool live for the whole session, so rescans reuse
the same bounded workers. Rendering reads precomputed rows only. Details:
[tui.md](tui.md).

The initial Coverage line reads the traversal counter from the existing
progress snapshot. [Scan Diagnostics](tui.md#scan-diagnostics) requests a
sparse index only when opened. The query uses the displayed scan's issue
records, Overview's requested roots and the current removal projection.
It groups by stored warning status, cause and node ancestry. Paths are
display and sort keys only. A jump uses the exact node in that arena.
The temporary visit moves aside the existing Explorer listing and filters,
leaving selection ownership unchanged. A replacement scan or projection
invalidates the index, pending answer and return position.

#### Interactive Sweep

The native terminal session binds manual Sweep to its provider at setup.
`execute::Native::darwin()` serves the Darwin provider on macOS arm64.
`Native::linux()` serves the Linux provider on Linux, on every
architecture. Each binding pairs a protection policy (`execute::Protection`)
with its own adapter's backend factory. Preparation applies that policy and
records it in the request. The executor refuses a mismatch before it
constructs a backend. A constructed runtime, public harness or other
provider has no native binding. Fixture injection is compiled only for
tests.

The native Darwin session also installs a private read-only [temporary
directory check](execution.md#verified-macos-temporary-directory).
For relative roots the driver captures one working directory on the
blocking pool. It uses the same base for resolution and review and
keeps the requested spelling for display and rescan. For a relevant scan
the driver runs the directory check on that pool after joining the
scanner and before publishing the result. Ctrl+C can abandon that wait
and open a completed first scan without the observation. A late answer
cannot change the published scan. Neither the handler for
`W` nor the reduced review on `s` can call it. A request that depends on
the observation retains it with the exact selection. The Darwin adapter
revalidates it independently after confirmation, including before an
earlier ordinary mark and on a cached parent.

`App` holds display state and a private transition. The runtime keeps
the non-cloneable request. It checks the scan identity, membership
revision and exact marked set at handoff. Selection changes and scan
replacement discard preparation. Only a confirmed job carries a backend
factory. Manual preparation uses the snapshot. Cargo Review can inspect
live evidence separately and has no execution path. The [source guard](../tests/readonly.rs)
confines the executor import to `tui::sweep` and one mutation statement
to each reviewed adapter.

One lazy serial worker takes one job at a time on a capacity-one channel.
Its controller owns the session binding, channels and cancellation token.
Progress and completions reach the state as Sweep events, and the
state keeps the prepared request until a confirmation takes it.
The worker prepares the request from the snapshot, groups blockers, summarizes labels
and wraps preview paths off the UI thread. On confirmation it executes
the reviewed order. An unsuccessful read-only preparation returns
grouped checks or a request-wide failure. A complete partition can start a
fresh preparation after an explicit selection change. Each preparation
has its own binding and completion channel. A temporary reduction keeps
the original marks for guarded cancellation only. The report retains
skipped groups as diagnostic node references outside operation accounting.
The executor records outcomes in reviewed order. A stack isolates a
[verified local denial](execution.md#verified-permission-denials) to its
containing branch and a [verified timestamp change](execution.md#changed-folders)
to the folder itself. Only the native adapter can verify the change.
A kept directory has a read-only verification step
and cannot receive a removal capability. An unsuccessful verification
ends execution. The worker derives progress and receipt counts from the
same outcomes, including calls that both failed and have uncertain effects.
Progress has one replaceable slot, sampled every 100 ms
within a phase. A separate capacity-one channel carries the result.
The report stores the last navigation position as a logical item and
byte offset in its escaped display text. A separate viewport position
can move earlier on resize to fill the last page. Only navigation from
that visible page replaces the saved position. Opening a report resets
both positions. Rendering and navigation wrap only the items needed for
the viewport or move. End works backwards from the final item. No worker
writes to the terminal. A disconnect during execution yields an uncertain
outcome. Cancellation never starts replacement work over a running call.

Dispatch retires the preview and the original marks from before any
reduction. A result must match the frozen scan, revision and exact set
of confirmed marks. The result clears Cargo Review, prepared work,
analysis, volumes and pending query IDs. After sending the
retained receipt, the same worker builds a sparse `tui::sweep::Projection`
from individual confirmed removals, other outcomes and affected ancestor
statistics. The UI shares it with list and selection queries over the
same immutable arena. The projection filters the confirmed marks once,
leaving only unfinished entries outside uncertain effects. The ordinary
selection then owns all edits. It also owns the folders that a reduced
review split, which outlive the review for as long as a mark remains below
them. Neither a retry nor report replay reads the marked set back from the
receipt.
See [the accounting limits](accounting.md#estimates-during-background-refresh).
The report can remain open over any view. Its first rendered frame enables
navigation independently of the scan. Input timestamps also protect retry
and newly enabled controls.

The existing driver starts one refresh of the same request. While the
projection is present, the underlying scan generation stays available for
queries with new IDs. Events from a previous driver generation and answers
without a matching loaded generation and pending query ID are ignored.
The projection itself prevents preparation and dispatch in both the app
and the runtime, even after a scan has stopped.

Only a new, uninterrupted result of the current generation replaces the
arena. Installation reconciles the latest marks, folder, cursor and scroll
before returning to input. Search and Largest Files carry the highlighted
entry into their next answer by path. Labels are computed for the new
scan. The last report retains its own evidence for replay. A cancelled
or failed refresh suspends estimates through any retry. See the
[manual Sweep walkthrough](tui.md#manual-sweep).

#### Terminal ownership

* Exactly one thread owns the terminal: the UI thread that created the
  `terminal::Session`. The session holds a duplicate of the drawing
  terminal's descriptor and a record of the changes applied (raw mode,
  alternate screen, hidden cursor, bracketed paste), each recorded *before*
  it is attempted so a failure part-way is undone too.
* **Restoration lifecycle.** The record lives in one small mutex (never held
  across I/O) with a condvar, together with a phase:
  `Active` (changes pending restoration) → `Restoring` (claimed, in
  progress) → `Restored` | `Failed` (could not complete; not retried, since a
  retry could emit a sequence twice). The first `Session::restore` call
  *claims* restoration and performs it, writing only the undo sequences for
  what was recorded to its own descriptor (never to standard error, no
  standard-stream lock). **Claiming is not completion:** every other caller —
  normal teardown, the owner-thread panic hook, the emergency path — waits
  for the claimant's outcome, and a caller whose wait ends first reports
  `TimedOut`, never success. Later calls get the outcome at once and emit
  nothing.
* **Terminal operations and the claim.** Every terminal operation of the
  owner — each initialisation step of `TerminalGuard::enter` (raw mode,
  alternate screen, hide cursor, bracketed paste, clear) and every frame
  (`Session::output` around `Terminal::draw`, and the final flush) — runs
  inside a bracket that is refused once restoration was claimed and that
  marks the operation as in flight. The claimant first waits for an
  operation already in flight on another thread, so no initialisation step
  or frame (including ratatui's own cursor hiding) can land after the undo
  sequences; it never waits for its own thread (the panic hook firing inside
  an operation). A step refused after a claim makes `enter` fail with
  `Interrupted`; nothing more is applied. The session is registered in the
  `TuiSlot` before its first change; an emergency restoration closes the
  slot, so a session that has not registered yet can no longer register and
  change the terminal while the process exits.
* **Bounded waits, best effort.** Waits for other threads end after
  `RESTORE_WAIT` (1 s). If an operation is still in flight at that point
  (its write is blocked), the claimant writes no sequence (it would queue
  behind the blocked one and make the forced exit unbounded), still restores
  the terminal attributes (`TCSANOW` does not wait for output) and ends
  `Failed`. The restoring thread's own write can still block in the kernel
  (flow control, a stalled pseudoterminal): restoration is best effort, not
  unconditional. A failed or timed-out restoration is recorded as a session
  diagnostic and printed after the explorer returns ("the terminal may not
  be fully restored …; run `reset`").
* The process-wide panic hook is installed by the guard and chained to the
  previous hook. It restores **only** for a panic on the owner thread. A
  panic on another thread while a session is active is recoverable by
  construction (scanner workers, the scan driver and the query worker catch
  their panics and report them as errors or failed answers), so the hook
  leaves the terminal alone and records the message in the session (bounded);
  `cli` prints the messages after restoration. When the guard is dropped the
  previous hook is reinstated.
* `TuiSlot` (created by `main`, shared with the signal listener) holds the
  active session; a second termination signal calls `emergency_restore`
  (which returns only once restoration completed or failed, or after the
  bounded wait). `TuiSlot::on_signal` decides the handler's next step:
  the first signal cancels; a repeated one, or any signal while shutdown
  waits for a Sweep report, restores (bounded) and forces exit 130 with
  the summary nobody else has claimed and the internal errors the session
  recorded, a failed or late restoration among them. Each is taken from
  the session once. The handler closes admission and
  requests cancellation under the same slot lock used to register the
  result receiver before dispatch. The listener checks the slot before
  waking the UI so the first signal cannot force a wait it just started.

#### Process signals

Before CLI dispatch, `platform::signals` (macOS and Linux) registers SIGINT, SIGTERM
and SIGHUP together with [signal-hook's iterator](https://docs.rs/signal-hook/0.3.18/signal_hook/iterator/struct.SignalsInfo.html).
Registration or thread startup failure drops the registrations and the
binary exits 1 before raw mode. Sweep never continues with partial coverage.
signal-hook never restores a previous action, so a dropped listener leaves
the three signals ignored. `cli::SignalListener` is `#[must_use]`, and the
binary holds it until exit.
The low-level handlers flag pending numbers and wake one ordinary thread.
Only that thread runs the CLI callback, including locking, cancellation,
restoration, reporting and forced exit. It remembers whether it already
handled a delivery. Equal pending signals can coalesce. Distinct pending
numbers each count once in unspecified order.

The first delivery cancels the token shared by the scanner and opt-in
probes. An interrupted traversal finalizes a partial report and exits 130.
Discovery can return before a supervisor has signalled its group and
reaped the direct child. Each scoped probe checks both its discovery
token and the process token before and after spawn and during supervision.
The explorer gives each generation its own token so a retry can run while
the previous discovery is winding down.

After dispatch, the binary runs `cli::Probes::shutdown` through the CLI's
shutdown callback. It closes admission under the same short lock used to
acquire a completion sender. It cancels the process token and gives all
admitted supervisors one shared second to finish.
Each holds a sender through reaping. A callback retained by an abandoned
configuration read holds no sender after admission closes. The lock is
never held over a spawn, a wait or a filesystem operation.

The CLI keeps the command status separate from the stdout write result.
It settles the status before shutdown cancels the token, then flushes stdout
after the probe wait. This preserves the [exit code and diagnostics](json-output.md#exit-codes)
when a partial report also fails to reach its destination.

The CLI streams JSON during serialization. For both text and JSON,
`Children::iter` builds each scan entry below a root on demand from the
immutable `ScanResult`. Each pass repeats the filtering and sorting for
visited directories below the roots. The CLI normally renders once, so a
[full-tree report](performance.md#full-tree-json-report) avoids keeping
the document or a second copy of the tree in memory. The explorer reuses
prepared rows across frames and never sorts while drawing.

The listener stays active throughout. Forced exit skips the probe wait
and can interrupt a supervisor before it signals the group, leaving even
an in-group tool and its workers alive. Only the supervisor owns the
unreaped child and can safely signal its group.
On normal teardown, closing the listener wakes its
iterator. The owner waits up to one second for the worker to finish, so
a forced summary can be flushed even when the reporting wait wakes first.
Neither wait joins a thread blocked in the kernel.

Crossterm delivers resize events. Before starting the input thread, each
explorer session also registers a SIGWINCH flag with `signal-hook`. This
flag is independent of the termination listener. It remembers a resize
even when the terminal returns to its original dimensions before the
next key. At the [deletion prompt](execution.md#confirmation-boundary),
the UI reads the size and then consumes the flag before handling a key.
Either a changed size or a pending flag resets the choice to Cancel.
A resize event consumes the flag and always resets the choice itself.
Both ways make the next frame repaint the whole screen. Ratatui would
otherwise send only changed cells to a terminal that has dropped others.

#### Runtime shutdown contract

On quit, a signal, an I/O error or unwinding, `tui::run_session` drops
resources in reverse order. It cancels the runtime, waits up to 1 s
for the input thread to stop, unregisters the resize flag and restores
the terminal. `Runtime::shutdown` is idempotent and also runs on `Drop`.

1. cancel and abort the current generation's token (scan, discovery,
   basic volume lookups on the pool and optional capacity waits);
2. invalidate every query and stop the query worker (its mailbox is
   cleared and its wake channel dropped);
3. drop the command sender and swap the driver's receivers for `never()`;
4. mark the runtime closed: `handle` and `apply_effects` ignore anything
   that still arrives.

In raw mode the first Ctrl+C during manual preparation or execution
requests cancellation. A Ctrl+C press while cancellation is pending
requests ordinary interrupted exit, independently of the signal handler.
Shutdown cancels manual work and closes its mailbox. A second
receiver in `TuiSlot` retains an outstanding execution report until
the UI draws the report at usable dimensions. On early exit or unwinding,
the terminal guard restores first. The session then requests
cancellation and waits (one `select!`, no polling) for the result,
disconnection, a forcing signal or `SHUTDOWN_WAIT` (5 s), and returns a
summary for stderr. On timeout or force the summary reports the outcome
as unknown; the worker, possibly inside a native call, is never joined.
Exactly one of the session and the signal handler claims the summary;
the handler waits (bounded by `RESTORE_WAIT`) for a claimed summary to be
written before exiting.

No thread that may be blocked in a kernel call is joined; the driver, query
and input threads have an `exited` receiver whose sender lives in the thread,
so tests observe their exit without sleeps.

The input thread normally sees its stop flag within one 200 ms `poll` and is
joined once `exited` disconnects, so it stops reading before the guard
restores the terminal. A readable terminal does not guarantee that crossterm's
`read` returns, though. It blocks again after part of an escape sequence. On
macOS it also blocks on a pending key when line mode returns between `poll`
and `read`. The panic hook can cause that, because it restores before
unwinding stops the thread. So can a second signal, which restores and then
ends the process without waiting for this thread. After 1 s
(`input::STOP_WAIT`) the thread is detached and ends with the process. Until
then it can take one more line typed at the terminal, which is dropped.

A disconnected channel yields one `Msg::Lost(component)` and is replaced by
`never()`, so `select!` never spins; the application then shows an explicit
degraded state (tui.md).

#### Selection identity

Selections are node ids of one result. Across a rescan they are carried by
*identity at the same path* (`tui::reconcile`): kind, object identity
`(dev, ino, birth time)` and, for non-directories, the parent directory's
traversal identity (namespace entry). Rename following and transfer to
another hard link are excluded by design; every dropped entry has a reason.
A folder split by a reduced review is carried the same way. A mark stays
only while each such folder around it is matched and still encloses it.

The reason distinguishes the *requested scope* (`ScanResult::roots`: every
requested root with its resolution status) from the *materialized trees*
(what was listed, and whether each listing completed). A requested root that
is missing, inaccessible or was never resolved has no tree, so trees alone
cannot tell "gone" or "not examined" from "outside the scope". Precedence:
found through a tree or a root record matched to an entry (covered and
duplicate roots, aliases resolved by the scanner's identity match) → the
deepest observation (a complete listing or non-directory ancestor: missing;
an unread ancestor: not examined; a root recorded missing only if it lies
deeper than the deepest listed ancestor — a listing that saw it exist
contradicts it, which stays *not examined*) → a covering inaccessible /
unresolved root (not examined) → the requests the entry was reached through
in the old scan, repeated byte for byte (missing; otherwise not examined) →
outside the scope. Containment is by path components on exact bytes; nothing
is folded or inferred from lossy forms. Details: tui.md.

## Storage model

An index-based arena (the Go prototype measured 340–410 B per entry with
pointer nodes):

* `Vec<NodeRecord>`: one 88-byte `#[repr(C)]` record per entry — `ino`,
  `logical`, `allocated`, four timestamps (ns), `parent`, `first_child`,
  `child_count` (children are **contiguous** and name-sorted), `name_off`,
  `nlink`, `stats` slot, `name_len`, interned device index, `mode`, packed
  kind/state, flags. A `const` assertion pins the size.
* Two private values in the kind nibble distinguish a verified FIFO and
  a verified socket. A separate flag withholds both conclusions for
  incomplete or conflicting observations.
  The scanner carries this distinction beside root and listing metadata.
  Existing providers default to no special type evidence. Public `Kind::Other`,
  permission bits, JSON v1, allocation keys and byte totals stay the same.
  Check requested names against listings before applying exclusions or
  coalescing roots. A complete parent listing that omits a requested pipe or socket
  contradicts its earlier lookup. Keep conflicting identities from covered
  roots and reader fallbacks until the allocation pass. If a returned pipe or socket
  identity precedes a failed stat, incomplete record or failed parent check,
  it still constrains surviving links. A missing birth time matches any birth
  for that device and inode for this check alone. An error without returned
  type and identity supplies no such evidence. Check matching observations
  for consistent metadata and link counts. Each distinct excluded name requires a
  link. A placeholder for a separately seeded root represents the same
  name, and a mount can be an alias. Skipped and discarded observations
  add no paths or bytes to the public group. Access time alone can change
  during a read. Mark reconciliation and provisional views keep the
  distinction, including for a surviving hard link.
* Names: one byte arena of raw bytes (never assumed UTF-8). A tree root's
  name is its absolute path; paths are rebuilt by walking parents.
* For a root with complete, matching ancestry, one existing flag bit
  records whether the immediate parent outside the arena reported no
  write bits. This uses the existing ancestor lookup. An unset flag
  includes missing modes and cannot establish permission. Descendants
  use the recorded mode of their parent for [manual review](execution.md#read-only-blocker-collection).
* Before discarding a covered or duplicate root's resolution, compare
  its identity and recorded ancestors with the materialized node and its
  tree's parent chain. On disagreement, retain the root index and the
  number of steps to the highest conflicting ancestor. Record incomplete
  chains separately because their observations cannot be aligned by depth.
  This sparse record preserves conflicts on a shared prefix without new
  I/O, a second chain or a larger entry. Darwin temporary directory
  review and [application discovery](#application-records) consult it.
  The private directory observation holds the
  account-derived path, UID, system link identity, filesystem ID and
  strong prefix identities. The observation, conflict records and
  optional base for relative roots belong to one scan, count toward
  `MemoryUsage::other` and stay out of JSON and diagnostics.
* `Stats` only for directories (and nodes with children); issues in parallel
  arrays sorted by node; messages rendered from `errno` at report time.
* Filesystem boundaries: a `Vec<u32>` aligned with the `Stats` slots, the
  number of boundaries strictly below each directory (saturating),
  allocated only when the scan observed at least one boundary (0 bytes
  otherwise, 4 bytes per directory slot then; reported under `dir_stats`).
  See [Filesystem boundaries](#filesystem-boundaries).
* Linux manual removal uses a private mount ID per opened directory. The
  worker reports it with the listing, including an empty listing. During
  construction the coordinator retains one `(NodeId, u64)` per observation.
  Publication packs the IDs into 8 bytes per statistics slot, allocated
  only if the scan supplied directory IDs. A separate map holds the parent
  ID for each materialized root with complete ancestry and agreeing
  observations at resolution and during the ancestor walk. Missing evidence
  stays unknown. Both allocations count toward `MemoryUsage::other`. No
  extra tree walk, metadata call or per-file field is required. Mount IDs
  do not participate in deduplication, accounting or JSON output.
* `NodeId` is a `u32`: more than 4 Gi entries is an explicit `CapacityError`.
* Link groups: `Vec<(AllocKey, LinkGroup)>` sorted by key, built in the same
  identity sort that attributes `unique_bytes`, only for identities seen
  under more than one path or with `nlink > 1` (`paths`, `nlink_min`,
  `nlink_max`; 40 bytes with the key). `ScanResult::link_group(AllocId)` is a binary
  search. `AllocId` is the one public spelling of the allocation identity.
* Ids are stable within one result. All observable output is ordered by name,
  so results are deterministic regardless of arrival order or worker count
  (`deterministic_across_worker_counts`, `deterministic_across_workers`).

### States

| State | Meaning | Incomplete? |
|---|---|---|
| `scanned` | examined normally | no |
| `unreadable` | open/list/stat failed — size **unknown, not zero** | **yes** |
| `not_scanned` | not reached before cancellation | **yes** |
| `excluded` | matched `--exclude` | no (policy) |
| `other_filesystem` | boundary not entered (a mounted directory, or a mounted non-directory the provider flags) | no (policy) |
| `already_visited` | a directory identity seen before (rename, alias) and read at its first path | no (policy) |

Policy-skipped nodes keep their metadata for display but contribute **no
size**; they count only in `skipped`. A subtree is complete iff it contains no
`unreadable` and no `not_scanned` node; reports print incomplete totals as
lower bounds (`≥`, `lower_bound: true`).

### Aggregation

`finish` runs one single-threaded pass: a preorder over trees sorted by path,
then an identity sort of all non-directory entries by `(dev, ino, birthtime,
preorder position)` — the first sighting in preorder owns the bytes
(`unique_bytes`), independent of the `nlink` observed at scan time — then a
reverse-preorder accumulation of `Stats` (and, in the same loop, of
filesystem-boundary counts). Details and limitations:
[accounting.md](accounting.md).

### Filesystem boundaries

The scanner supports both boundary modes. The [CLI](cli.md#options) currently
offers `--cross-devices` on macOS. Linux mount tests exercise the engine
directly, including the mode the Linux CLI refuses.

An entry is a *filesystem boundary* (`Node::is_fs_boundary`) when the
provider reported it as a mount point (Darwin flags directories only; Linux
flags any kind by mount ID), an entry whose device
differs from its parent's (both examined; an entry without metadata has no
device to compare), or an `other_filesystem` placeholder. Either signal
suffices: the device id alone misses a mount of the same device (a bind or
nullfs-style mount), and the mount flag alone is not reported by every
kernel path. A tree root is a boundary only by its flag or state.
`Node::fs_boundaries_below` is the precomputed count strictly below a
directory, O(1); it is the same with any worker count and with or without
`--cross-devices` (without it, the boundary is the placeholder; with it,
the mounted directory). The result is immutable, so the table is never
invalidated within a result; a rescan builds a new result (and a new
`ScanIdentity`) with its own table. Consumers that need a boundary
*between* trees (a nested root on another filesystem) derive it from the
attachment: the cleanup policy counts one when the nested root is a mount
point, is on another device than its anchor, or is attached `Below`,
unless the representation already stands for the boundary.

Without `--cross-devices`, a mounted **non-directory** (a bind-mounted file,
a device node mounted over a name) is an `other_filesystem` placeholder like a
mounted directory: it contributes no bytes, counts in `skipped` and leaves the
scan complete. With it, the entry is examined and counted. Only a provider
that flags non-directories triggers this rule, so Darwin results do not
change (`mounted_non_directories_are_other_filesystems`).

## Partial scans and errors

Failures never abort a scan. Each is an `Issue` on the node (`op`, class,
`errno`, `warning`). Classes: `permission_denied` (EACCES),
`operation_not_permitted` (EPERM, which has [several possible causes](accounting.md#access-errors-and-prompts)),
`vanished` (ENOENT/ENOTDIR at `lstat`), `changed` (identity mismatch or a
symbolic link appeared: the entry changed while being scanned and was not
followed), `symlink_not_followed` (a requested root is a symbolic link),
`automount_not_triggered` (Linux: a directory that opening would mount; not
entered) and `error`. A file vanishing between listing and `lstat` is a warning. The CLI
exits 0 for permission-limited scans and states the incompleteness in the
report (and on stderr for JSON); 130 for interruption.

## Platform boundaries

Keep native filesystem calls in `platform::darwin` and `platform::linux`.
Both systems use `platform::signals` and the Unix `platform::localtime`.
Select native dependencies at composition points such as `main`, explorer
session setup, live observer selection and the private executor factory.
Pass conventions as data where needed. Keep discovery rules, classification,
accounting, policy and views testable on either host without target checks.
Other operating systems report that Sweep supports macOS and Linux.

Use `MemFs` for permission errors, vanishing entries, partial listings, extra
devices, aliases, case and normalization differences, renames and symlink
swaps. Block readers with gates for deterministic race tests without sleeps.

### Platforms and routes

`platform::Platform` (`Darwin`, `Linux`) names the conventions a run
follows. `main` chooses it and passes it in `cli::Deps`; portable code
receives it as a value and never asks the OS, so each platform's help,
wording and tables are testable on every host and under Miri. Capability
helpers describe current routes. `metadata_backends` and `cross_devices` are
true for Darwin, and `live_inspection` is true for both platforms. Manual
Sweep availability follows the session's native binding, not the platform
value (see [execution](execution.md#confirmation-boundary)).

`cli::run` parses with the same clap definition everywhere and then applies
the route gate (`cli::routes::gate`) before it creates a provider, reads
configuration, discovers targets or touches the terminal. A route the
platform does not offer is a usage error (exit 2, nothing on stdout). On
Linux, the CLI currently refuses `--metadata-backend` and `--cross-devices`
and offers all [commands](cli.md#linux). The Linux explorer installs its
native live inspector and, on an interactive terminal, the Linux removal
binding. Help, stall diagnostics and capacity notes follow platform
conventions. Selection headers and `W` follow the session's binding. [Classification rules](classification.md#platforms)
use `Rule::only` and the run's platform from `classify::Locations` so
platform-specific layouts apply only in the corresponding context.

The provider factory returns `cli::ProviderError`: `Usage` for a rejected
`--metadata-backend` value (exit 2) and `Unavailable` when the kernel lacks
a mandatory interface (`Linux::new` without `openat2` or `STATX_MNT_ID`,
exit 1 with the requirement).

### `unsafe` inventory

Prefer safe Rust on every target. Require a concrete native need and narrow
review before changing an unsafe-code boundary, including Linux's current
module ban. Document each operation's invariants here and in a `// SAFETY:`
comment, and cover it with native tests. Clippy denies undocumented blocks
and multiple unsafe operations per block.

| Location | Call | Invariant |
|---|---|---|
| `platform/darwin/bulk.rs` | `getattrlistbulk` | valid owned fd; live `attrlist`; buffer pointer/length describe an initialised exclusive allocation; nothing retained |
| `platform/darwin/volumes.rs` (3) | `getfsstat` count; `getfsstat` fill; `Vec::set_len` | buffer capacity ≥ byte size passed; length set to the count the kernel filled (≤ capacity); `statfs` is plain data |
| `platform/darwin/pipe_name.rs` (3) | `CFStringCreateWithBytes`, `CFStringCompare`, `CFRelease` | Checked length and live UTF-8 input, default allocator. Compare two non-null owned strings synchronously with only case and canonical equivalence flags. Each owned reference drops once. Used only to disambiguate names for scan grouping. |
| `platform/darwin/capacity.rs` (7) | `CFURLCreateFromFileSystemRepresentation`, exported key, `CFURLCopyResourcePropertyForKey`, `CFGetTypeID`, `CFNumberGetValue`, two `CFRelease` calls | Live absolute path bytes and checked length, process-lifetime key, pointer-sized output, type-checked signed 64-bit conversion. Release each non-null owned Create/Copy result exactly once. |
| `platform/darwin/live.rs` | `fcntl(F_GETPATH)`, `fgetattrlist`, `fsid_t` representation conversion | An owned directory fd stays open for the call. Fixed native buffers have the documented alignment and capacity. Check the returned length, bit and spelling. Darwin fsid consists of two 32-bit words. |
| `platform/darwin/processes.rs` | `proc_listpids`, `proc_pidinfo` (records and FD list), `proc_pidfdinfo`, `MaybeUninit::assume_init` | Byte capacities bound each write. Fixed records use matching integer-only C layouts and zero-initialized storage. Accept full records or whole array elements only. No pointer outlives the call. |
| Darwin process sampler (release PTY tests only) | proc_pidinfo task and descriptor samples | The supervisor samples its own child. Require a full task record and whole descriptor records within a fixed array. Reject saturated samples. |
| `platform/darwin/processes.rs` (test child and observer) | `mmap`, one volatile byte read, `munmap`, `fcntl(F_SETLK/F_GETLK)` | Own 4096-byte fixture files. Check each mapping and keep it valid through the read. Unmap each once. The child locks its fixture and the observer queries the conflict using its own fd and a native flock buffer. |
| `tests/linux_processes.rs` (fixture child only, 2) | `mmap` | Own 4096-byte fixture file opened read-write and a checked result. The shared mapping stays valid until the child exits; nothing reads through it. |
| `tests/cli.rs` (file limit child only) | `signal(SIGXFSZ, SIG_IGN)` | Only the disposable child changes its signal disposition. The ignore setting installs no callback and survives exec. Check the result before starting Sweep. |
| `platform/account.rs` (Darwin and Linux removal) | `getpwuid_r`, account record field and `CStr::from_ptr` | Check the result pointer and status before borrowing the account home from the live buffer. |
| `platform/darwin/attributes.rs` | `getattrlistat` | Live directory descriptor and terminated component, initialized attribute list, fixed writable buffer. Parse the returned length and attribute masks and compare the stored name. |
| `platform/darwin/removal.rs` | `fcntl(F_GETPATH)`, `fsid_t` conversion | Live directory descriptor, fixed output buffer with checked length, two Darwin 32-bit words. |
| `platform/darwin/removal/temporary.rs` | Darwin `mbr_uid_to_uuid` and `getpwuuid_r` declarations and calls, `pw_uid` field | The UUID buffers each hold 16 bytes. The caller owns the record and 64 KiB scratch buffer. Check status, result address and unchanged lookup key before reading the initialized record, with all storage still live. |
| `platform/darwin/removal.rs` (fixture only) | `mkfifo`, `getrusage`, `assume_init` | Fresh sandbox name and full writable record, initialized only after success. |
| `platform/localtime.rs` (2) | `mem::zeroed::<tm>`; `localtime_r` | `tm` is plain data (null `tm_zone` valid); both pointers valid for the call |
| `tests/support/landlock.rs` (Linux removal fixtures, release smoke and marked-folder benchmark only, 6) | `landlock_create_ruleset` (version query and ruleset), `landlock_add_rule`, `OwnedFd::from_raw_fd`, `prctl(PR_SET_NO_NEW_PRIVS)`, `landlock_restrict_self` through `libc::syscall` | Live attribute records of the size passed, with descriptors that stay open for the call. Take ownership only of a new ruleset descriptor. Integer-only `prctl` arguments. The library includes the file only under `cfg(test)`. |
| `tests/support/marked/child.rs` ([PERF.6a](research/perf6a/README.md) only) | `wait4`, `MaybeUninit::assume_init`, Darwin `proc_pidinfo` | One waiter owns the unreaped child. The status and usage outputs are live exclusive storage. Read usage only after the requested PID returns. Descriptor sampling uses an aligned array with an explicit byte bound and rejects partial or saturated records. |

The bulk buffer parser has no `unsafe` (byte slices and `from_ne_bytes`).
The Linux module, including live observers and the removal adapter, uses
safe wrappers and `#![forbid(unsafe_code)]`. So does `execute`. The
[source guard](../tests/readonly.rs) checks this ban and the allowed forms
of opening and examining entries. The Linux process fixture's `mmap` and
the Landlock fixture helper are outside the product. Shared Unix local
time conversion and the shared account lookup are listed separately above.

### Native verification

Use disposable fixtures. Run permission tests as an ordinary user. Keep
both native CI jobs, both sanitizer jobs, Miri and cargo-deny. The
[qualification workflow](../.github/workflows/qualify.yml) runs macOS ASan
nightly, on manual CI runs and on gated release tags. The Linux job
runs natively on x86-64 and arm64 runners with the same steps. The
[CI workflow](../.github/workflows/ci.yml) owns exact selectors, skip checks
and release-binary CLI smoke commands. The smoke checks use the checkout
and read target and volume metadata. A controlled sample checks file sizes,
rankings, labels, plan status and worker determinism that every
architecture must share.

- **macOS arm64** — `cargo test --locked --test darwin` creates its own
  fixtures. The ignored qualification cases (`-- --ignored`) also read
  metadata under `/usr` and `/Library/Apple`. Use the [confined sandbox and
  release PTY procedures](execution.md#reproduction) for actual removal.
- **Linux** — `cargo test --locked --test linux` exercises the native
  provider. Outside fixtures limit it to metadata of `/`, `/proc`,
  `/proc/self` and `/dev/null`, listing its own `/proc/self/fd` and reading
  `/proc/self/mountinfo`. Capacity tests may read `statvfs` figures of listed
  local mounts, never their contents. GNU `du` belongs only in the
  [qualification experiment](research/linux/ext4.md). Removal runs only in
  the [Landlock-confined fixtures](execution.md#linux-confined-fixtures)
  and the [release smoke](execution.md#linux-release-on-a-pseudoterminal),
  as an ordinary user.
- **Linux arm64 on Apple silicon** — A [Lima VM](linux-vm.md) gives a
  native aarch64 guest with its own ext4 disk, systemd automounts and ext4
  casefold. Run the Linux procedures there as on any disposable host.
- **Linux mounts** — Use a disposable host with loop devices, ext4 tools
  and tmpfs. Full coverage needs systemd automounts and ext4 casefold.
  Reserve a fresh absolute `DIR` and its sibling image paths `DIR.ext4`,
  `DIR.fold.ext4` and `DIR.small.ext4` for the [fixture script](../scripts/linux_mounts.sh).
  Never trigger the automount. As in CI, use root only for fixture setup
  and teardown. Run the suite unprivileged and always tear down even after
  a partial setup or failed test.

```sh
(
  set -e
  parent=$(mktemp -d /tmp/sweep-mounts.XXXXXXXX)
  DIR="$parent/mounts"
  trap 'sudo scripts/linux_mounts.sh teardown "$DIR" && rmdir "$parent"' EXIT
  sudo scripts/linux_mounts.sh setup "$DIR" "$(id -u):$(id -g)"
  SWEEP_LINUX_MOUNTS="$DIR" cargo test --locked --test linux -- --ignored --nocapture
  SWEEP_LINUX_MOUNTS="$DIR" SWEEP_REMOVAL_FIXTURES=required \
    cargo test --locked --lib execute::linux_fixtures::mounts -- --nocapture
  SWEEP_LINUX_MOUNTS="$DIR" python3 scripts/linux_mount_change.py
)
```

The [mount transition](execution.md#linux-mount-fixtures) runs last. It
needs noninteractive sudo for setup and teardown of one additional bind.
Use a private lab path without mountinfo escapes. Check for skipped cases.
CI requires the entire suite, including permission
cases, and fails on skips. See [observer fixtures](qualification.md#linux-regression-map)
for process privacy, restricted procfs and live filesystem prerequisites.

### Interpreter qualification

[Portable qualification](miri.md) checks the exact Linux library inventory
against both Miri discovery and the passing ordinary Linux suite. Miri
exercises portable representation, ownership, synchronization and
state transitions, including the parser's borrowed buffer boundary and the
Linux reader's name queue and statx record contract (on a synthetic source).
Darwin calls still require native fixtures and the macOS sanitizer gate;
Linux calls require `tests/linux.rs`, `tests/linux_processes.rs` and the
confined removal fixtures.
Selection belongs to verification tooling and introduces no product
configuration or runtime dependencies.

## Technology decisions

| Need | Choice | Why / alternatives |
|---|---|---|
| Concurrency | std threads + `crossbeam-channel` (`select!` over results, cancel, ticker) | Blocking syscalls are the workload; an async runtime (Tokio) adds nothing and cannot interrupt them either. `rayon` cannot abandon blocked tasks; `walkdir`/`jwalk` offer neither identity verification nor abandonment. |
| File system | `rustix` (open/fstat/fstatat/readdir/statfs, safe wrappers; on Linux `openat2`, `statx` and `RawDir` over `getdents64`; the `thread` feature for the removal adapter's capability check, which adds no crate); `libc` for native interfaces in the unsafe inventory above | minimal `unsafe`, none in the Linux provider or removal adapter. `rustix::fs::Dir` is not used on Linux: it reports a `getdents64` `ENOENT` as the end of the directory (LINUX.0a L1) |
| Important writes | [macOS Core Foundation](release-build.md#evidence) public C API | Direct access to the documented capacity estimate with no shell, Objective-C bridge crate or new Cargo dependency |
| Probe supervision | `rustix` `event` feature (`poll`) and `process` (`waitid(WNOWAIT)`, `kill_process_group`) | one thread multiplexes pipe, deadline and cancellation; no reader thread, no async runtime |
| CLI | `clap` (derive) | usage errors exit 2 |
| XML property lists | `roxmltree` 0.21, default features off | A bounded, borrowed tree preserves element order and duplicate keys for validation. It adds one crate and reuses `memchr`. Only the conventional Apple public plist declaration is stripped as text. DTD processing and external entity resolution stay disabled. |
| JSON | `serde`, `serde_json` | output byte-compatible with Go's encoder (U+2028/2029 escaped), streamed through a custom formatter |
| Signals | `signal-hook` 0.3.18, macOS and Linux, default features off, `iterator` explicit | Reuses Crossterm's existing version and features for safe delivery on one thread. This removes the Apple dispatch backend and its [notice gap](release-build.md#why-the-dispatch-backend-was-removed). The explorer's resize watch uses its `flag` module, which needs no feature. |
| Terminal UI | `ratatui` 0.30 (`default-features = false`, `crossterm` backend) with the `crossterm` it re-exports (no second copy) | immediate-mode rendering with diffing and `TestBackend` for golden tests; no async runtime. Alternatives: `cursive` (retained widgets, own event loop and callbacks — harder to drive from scanner channels and to test), raw `crossterm` (re-implements layout, diffing, width handling). Crossterm uses the same `signal-hook` for SIGWINCH only |
| Terminal input | `crossterm` named directly for its `use-dev-tty` feature | Unlike its name, the feature reads standard input as before, but asks the system each time whether input is waiting (`select` on macOS, `poll` on Linux). The default `mio` source hears of new input once. When a key and a resize arrive together it returns the first and drops the notice of the second, so the key waits for another key or the resize is lost ([upstream issue](https://github.com/crossterm-rs/crossterm/issues/1126), unfixed in 0.29.0). The feature adds `filedescriptor` (MIT) and `thiserror` 1 next to 2. `mio` stays linked but unused. Alternatives: a patched `crossterm` (Git sources are denied), an input parser of our own (crossterm's is private). Drop the feature once a release fixes the default source and `tests/tui_pty.rs` passes without it. |
| Display width | `unicode-width` | width-aware truncation that never splits a wide character (already a ratatui dependency) |
| Licences | `deny.toml` additionally allows `Zlib` | required by `foldhash`, pulled in through `hashbrown` by ratatui's layout solver (`kasuari`) and cache (`lru`); permissive, OSI-approved |
| Pseudoterminal tests | `rustix` dev-features `pty`, `termios` | safe PTY API. The pseudoterminal suites (Apple silicon and Linux) use `vt100` to reconstruct the current screen from fragmented cursor updates. Matching an old prompt anywhere in the byte stream could authorize a test step on the wrong frame. |
| Errors | `thiserror` | |
| In-house, tested | glob matcher (Go `filepath.Match` semantics), base64, RFC 3339, Go `Duration` formatting, `strconv.Quote` | small; avoids `globset`/`chrono`/`base64` |
| Not adopted | `tracing` (the explorer reports through its own state; no log consumer), `loom` (the shared protocols are channels plus atomic flags; scan state transitions happen on the coordinator thread and explorer state on the UI thread — nothing custom to model) | |
| Read-only guard | Clippy denies the [listed calls](../clippy.toml) with one product exception in each private adapter (Darwin and Linux) and narrow fixture allowances. [Source tests](../tests/readonly.rs) check the exceptions, access to the executor through any import, process starts, the single confirmation token and the lint paths that exist on one platform only. | replaces Go's `internal/guard` |
| Linux removal confinement (tests) | Landlock through `libc::syscall` in the test-only `tests/support/landlock.rs` | Needs no privilege, unlike namespaces, and no new crate. ABI 3 (Linux 6.2) is the first that covers truncation. Fixtures skip, or fail when required, on older kernels. |

## How future components consume the data

* **Explorer (implemented, `tui`).** Keeps one `Engine` per session and runs
  `Engine::spawn_scan` per generation; navigates the immutable `ScanResult`
  with `node`, `children`, `child`, `stats`, `path_bytes`; sorting and
  filtering live in `tui::listing`, exactly as `report::build_scan` keeps
  them out of storage. Cargo Review uses plan-bound IDs and selections. Manual Sweep uses
  ordinary storage selection only.
* **Classification** is a pure function over node metadata plus the `targets`
  registry; it produces labels and leaves storage unchanged.
* **Cleanup policy** consumes the scan, the classification and its own
  table, and produces assessments: what removal would cost and what must be
  established first. `sweep plan` and Cargo Review read them through
  `plan`. It never authorizes.
* **Cleanup planning** binds one plan and its review selection to the
  immutable result. It reuses policy and location decisions and caches
  selection-local contributions for observed allocations.
  See [planning.md](planning.md).
* **Live qualification** uses a request-bound worker and native read-only
  observers. It indexes the reviewed `storage::locate` attachments once
  per request. Each candidate gets its own independently observed roots,
  registry, ancestor listings and complete selected namespace. Only
  reviewed relationships guide the scope. Native calls hold no strong
  plan or scan reference. A temporary `ScanBuilder` preserves separate
  trees and excluded representations for canonical classification and
  assessment. No gap in the original ancestry is filled by live discovery.
  See [root context equivalence](qualification.md#root-context-equivalence).
  The worker collects a single process inventory per selection. Each
  unit retains bounded summaries by reason and origin. Both mount samples are scoped to the reviewed
  namespace independently of directory traversal. Local failures preserve
  partial listings and evidence from other bound siblings. The inspector
  evaluates each typed requirement after gathering the evidence. Only a
  complete applicable observation can support a positive result. Reports
  retain representative paths, counts and intervals without descriptors.
  The [qualification contract](qualification.md) records the scope and limits of read-only inspection.
* **History.** `ScanResult` and the JSON report are plain data.

## Go prototype defects and their resolution

| # | Defect (Go `2d31372`) | Resolution | Regression test(s) |
|---|---|---|---|
| 1 | Publish-before-admit race: children published as `scanned` could be orphaned by `abandon` and never read — silent undercount reported as complete | publication and admission are one coordinator step; directories start `not_scanned` | `cancellation_at_every_directory_is_coherent`, `cancelled_before_start` |
| 2 | Abandoned workers mutated nodes after `Scan` returned (data race on a "final" tree) | workers never touch the tree; per-scan channel dropped on return; `ScanResult` immutable | `repeated_cancelled_scans_stay_bounded`, `stalled_reads_are_reported` |
| 3 | Symlink TOCTOU: `os.Open` followed a directory replaced by a symlink after `lstat` | `O_NOFOLLOW_ANY` + `O_DIRECTORY` + `fstat` identity check | `directory_replaced_by_symlink_is_not_followed`, `intermediate_component_replaced_by_symlink`, `directory_identity_change_is_detected` (MemFs), `directory_swapped_for_symlink_is_not_followed`, `directory_replaced_is_detected_by_identity` (real APFS) |
| 4 | Final-symlink roots silently scanned their target | final component never followed; `symlink_not_followed` warning | `root_symlink_is_not_followed`, `symlinks_are_never_followed`, `symlinks_never_followed_and_root_symlink_recorded` |
| 5 | Nested-root fallback matched names (exact, then `EqualFold`) — NFC/NFD or firmlink spellings scanned twice | identity-only binding during traversal | `overlapping_roots_unicode_normalisation_alias`, `overlapping_roots_firmlink_alias`, `nested_file_root_is_covered_not_double_counted`, `case_insensitive_overlap` |
| 6 | Hard-link dedupe keyed on `nlink > 1` at observation: a link created mid-scan double counted | identity-based attribution for every non-directory | `hard_link_created_during_scan_counted_once`, storage `inode_reuse…` |
| 7 | Concurrent rename could visit a directory twice | directory identity dedupe (`already_visited` + `changed` warning); a second sighting whose first path was not read is `unreadable` or `not_scanned` | `directory_renamed_during_scan_not_double_counted`, `directory_renamed_then_cancelled_is_not_scanned_at_its_new_path`, `an_alias_of_a_read_directory_stays_a_policy_skip` |
| 8 | Tool probes ran by default (`go env` may download a toolchain; npm/brew write state) | passive by default; `--probe` opt-in, hardened | `binary_runs_no_tools_without_probe`, `exec_probe_hardening` |
| 9 | Registry lacked `~/.pnpm-store`, `~/.yarn`, `~/Library/Developer` | added (`pkg.pnpm.legacy`, `pkg.yarn.legacy`, `apple.developer`) | `registry_invariants`, `defaults` |
| 10 | Progress line abbreviated `$HOME` without a `/` boundary | boundary-aware abbreviation (also in reports) | `line_is_sanitized_truncated_and_abbreviated`, `home_abbreviation_respects_path_boundaries` |
| 11 | `st_dev`-only boundary: `/System/Volumes/Data` (APFS volume group) shares the system volume's device id, so it was entered | mount table / mount status | `mount_points_are_boundaries` |

## Review findings on the first Rust revision (task 1R.a)

| Finding | Resolution | Regression test(s) |
|---|---|---|
| Hard-link roots deduplicated as one entry; a nested file root bound to any hard link of it | three identities (above) | `requested_hard_links_are_distinct_entries`, `nested_file_root_binds_to_its_own_entry_not_a_hard_link`, `several_hard_links_requested_inside_a_scanned_directory`, `requested_hard_links_on_apfs` |
| Bulk attributes defaulted to 0 when not returned; no fallback for unsupported/malformed bulk enumeration | attribute contract, `fstatat` recovery, in-place backend fallback | `missing_required_attributes_need_stat`, `missing_identities_are_never_defaulted`, `genuine_zero_values_are_accepted`, `unsupported_bulk_falls_back_to_readdir`, `failure_after_partial_enumeration_does_not_duplicate`, `failed_recovery_reports_the_entry_as_unreadable`, `assert_backends_agree` |
| Target discovery and existence checks on the CLI thread (first Ctrl+C ignored on a hung mount); `done` sent before `finish`; first-wins progress | pool tasks for discovery and resolution, phased progress, latest-wins handle | `cancellation_during_target_discovery_is_prompt`, `cancellation_during_root_resolution_is_prompt`, `progress_phases_are_ordered_and_done_is_last`, `slow_progress_consumer_sees_completion` |
| Configuration reads opened FIFOs (blocking) and silently truncated at 1 MiB | descriptor-checked bounded reads (targets.md) | `targets::file::tests::*` |
| Probe reader thread could block forever; output truncated | thread-free supervision, process groups, rejection (targets.md) | `targets::probe::tests::*` |

## Review findings on the interactive explorer (task 2a)

| Finding | Resolution | Regression test(s) |
|---|---|---|
| P1: the panic hook restored the terminal on *any* thread's panic, including recoverable scanner panics, then the explorer kept running in a cooked terminal | session ownership: only owner-thread panics restore; other threads' messages are recorded and printed after restoration | `tui_pty`: `recoverable_provider_panic_keeps_the_interface_and_reports_afterwards`, `panic_on_the_terminal_thread_restores_before_reporting`, `repeated_sessions_restore_each_time_and_the_panic_hook`; `tui`: `a_recoverable_provider_panic_leaves_a_browsable_result` |
| P2: selection sharing used an index of entries with observed `nlink > 1`; a link created mid-scan was split | storage link groups from allocation identity; observed / inferred / uncertain figures | `tui::query::tests::*`, `link_groups_record_every_path_of_a_possibly_shared_identity` |
| P2: selection carried across rescans by path bytes only (moved to a replacement object) | `tui::reconcile` identity check, reasons, `D` list | `unchanged_and_modified_in_place_entries_stay_selected`, `replaced_objects_lose_their_selection`, `unverifiable_identity_is_not_preserved`, `renames_and_other_hard_links_are_never_followed`, `non_utf8_paths_are_carried_by_bytes`, `partial_and_narrower_rescans_explain_what_was_dropped`, `tui::reconcile::tests::*` |
| P2: emergency restore wrote to stderr only when stderr was a terminal | session-owned terminal descriptor | `redirected_stderr_quit_and_signals_restore_the_terminal`, `terminal_initialization_failure_undoes_what_was_done`, `rendering_failure_restores_and_reports`, `concurrent_restores_all_wait_for_completion` |
| P2: dropping the runtime cancelled nothing; a disconnected channel made the loop spin | shutdown contract, `Msg::Lost`, degraded states | `dropping_the_runtime_during_{discovery,a_blocked_scan,follow_up_work,a_query}_*`, `shutdown_is_idempotent_and_late_messages_are_ignored`, `repeated_runtimes_leave_no_threads_behind`, `a_stopped_driver_*`, `a_stopped_query_thread_*`, `a_failing_query_is_shown_and_the_next_one_works` |
| P2 (re-review): `restore` cleared the record before undoing it, so a second signal during a normal restoration exited with the terminal still raw; an initialisation step in flight could land after an emergency restoration | restoration lifecycle (claim ≠ completion), refused/awaited terminal operations, bounded waits, closed slot | `tui::terminal::tests::*`; `tui_pty`: `claimed_restoration_is_not_completion`, `emergency_wait_is_bounded_and_never_reports_success_early`, `concurrent_restores_all_wait_for_completion`, `forced_exit_waits_for_a_restoration_in_progress`, `forced_exit_during_initialization_waits_for_the_step_in_flight`, `forced_exit_with_a_stuck_step_restores_attributes_and_reports_failure`, `panic_while_initializing_restores_without_waiting_for_itself` |
| P3 (re-review): entries under a missing, inaccessible or unresolved requested root were reported "outside the rescanned scope" | reconciliation reads root records and their status with listing precedence | `tui::reconcile::tests::{unavailable_requested_roots_explain_their_entries, partial_resolution_and_narrower_scopes, listings_outrank_root_records, covered_and_duplicate_roots_are_entry_points, requests_map_aliased_roots, containment_respects_component_boundaries, non_utf8_roots_are_matched_by_bytes}`; `tui`: `a_removed_root_is_missing_not_outside_the_scope`, `an_inaccessible_root_is_not_examined`, `cancelling_a_rescan_before_a_root_is_resolved_leaves_it_not_examined`, `a_root_cancelled_mid_traversal_keeps_what_was_listed`, `dropped_entries_under_an_unavailable_root_are_listed_with_the_right_reason` |
| P3: details could not scroll | wrapped, scrollable details with focus (`I`) | `details_scroll_to_the_last_field_in_a_small_terminal`, `details_panel_focus_scrolls_instead_of_moving`, `details_scroll_survives_resizing_between_modal_and_panel`, `details_list_every_error`, `skipped_entries_are_not_shown_as_measured` |

## Known limitations

* On macOS, directories are opened by absolute path. Paths beyond the
  system limit (`PATH_MAX` is 1024 bytes) fail with `ENAMETOOLONG` and
  are reported `unreadable` (never silently skipped). `openat` relative to a parent descriptor would lift
  this but requires holding parent descriptors (bounded-fd design); follow-up.
* The `fstatat` backend's mount table is captured when the provider is
  created; volumes mounted later are still detected by `st_dev`, except
  volume-group members that share it (the bulk backend is unaffected).
* Under concurrent renames or directory aliases, *which* path of a directory
  wins is scheduling-dependent (the bytes are counted once either way).
* A file renamed during a scan can appear under both names (old name in one
  listing, new name in another); `logical`/`allocated` then count it twice,
  `unique_bytes` once (allocation identity).
* The basic `sweep disk` mount and `statfs` (Linux: mount table, `statx`
  and `statvfs`) lookups still run on the CLI thread outside the scan
  lifecycle. Only the optional estimate has
  the [batch timeout](#volume-capacity).
* `ScanResult::finish` is not interruptible (bounded CPU; see the lifecycle
  table).
* Inode reuse during a scan (delete + create) can merge two files' identities
  if the birth times also match; documented in accounting.md.
* In-memory tree: see the bytes-per-entry figures in performance.md.
* Explorer: a thread blocked in a kernel call is abandoned, not joined, at
  shutdown; SIGKILL and SIGSTOP leave the terminal in raw mode; terminal
  restoration is best effort (a blocked terminal write ends it `Failed`
  after a bounded wait, attributes restored, sequences not written); selections
  are not revalidated between scans and are dropped on filesystems without
  birth times (tui.md, *Known limitations*).
* `--follow-symlinks` is deferred (usage error).
* Filesystem boundaries are as complete as the metadata: with the `fstatat`
  backend a volume mounted after the provider was created *and* sharing its
  parent's device id carries no mount flag and is not a boundary.

**Linux provider**

* Directories are opened by absolute path: beyond 4095 bytes `openat2` fails
  with `ENAMETOOLONG` and the directory is `unreadable`
  (`paths_near_the_limit_and_beyond`).
* Names are compared byte for byte. Case-folded ext4 or tmpfs directories
  are not qualified: a requested root's final component is taken as given.
* Without `STATX_BTIME` (procfs, some network and older filesystems) birth
  time is the weak zero sentinel: allocation identity can merge a reused
  inode, `created_at` is omitted and explorer marks are dropped on rescan.
* A btrfs subvolume reports its own device number, so the scanner's device
  comparison is expected to make it an `other_filesystem` boundary in the
  Linux CLI. Reflinked extents and compressed allocation are
  invisible, as clones are on APFS. Neither btrfs nor OverlayFS is qualified
  (an OverlayFS entry may report a lower layer's device).
* `open_dir` verifies `(dev, ino)` only: a same-object remount between
  discovery and reopening is not detected, and concurrent mount changes are
  not isolated.
* A filesystem that omits a required `statx` field makes those entries
  `unreadable` with `ENOTSUP`; nothing is defaulted.

### Interactive review ownership and work (Task 6)

The explorer's `Loaded` owns `Arc<ScanResult>` and `Arc<Analysis>`. Review is
initially unprepared: ordinary exploration submits no planning jobs and retains
no plan inventory. The existing classification is reused. `Plan::build_shared`
shares that same scan allocation through a private borrowed-or-shared owner;
`Plan::build` remains the borrowed CLI API. Neither constructor copies the arena.
The same builder, assessor and accounting implement both paths.

Review owns one `Arc<Plan<'static>>`, one authoritative `plan::Selection`,
presentation options and the current row/detail caches. Candidate handles and
`PlanIdentity` retain only the data-free plan stamp, not a scan. Classification
is needed during construction but is not retained by the plan. A plan retains
its scan until its last owner (review or background work) is dropped.

The query worker keeps the latest request in each of nine slots for search,
largest files, storage selection, classification, plan preparation, review
rows, review accounting, scan diagnostics and tree times. The shared answer
channel holds up to eight results. Requests own immutable `Arc` handles and
selection snapshots. Results carry query IDs and scan binding;
review rows/accounting also carry plan identity and selection revision. Row
state is shared by candidate rendering, inspection and selection. A refresh
can retain rows for the current plan, options and membership. Selected-only
membership also depends on the selection revision. A row failure discards the
presentation and leaves the prepared plan and current selection accounting
available. The row query can be retried against that plan. A hidden count
requires a current row revision. Selection changes immediately remove the
previous aggregate.

Presentation caches contain candidate handles and escaped/wrapped strings, not
copied trees. Only the inspected observation's details are prepared, and renders
read cached rows. CLI ordering and typed diagnostic explanations are shared with
review. Diagnostic category membership and counts use the same planner accessor;
a consolidated-only capability restriction contributes no individual views.

Review owns its page, focused details and scroll offsets. Ordinary details
adapt to the terminal only while the ordinary workspace owns the interaction.
The Review layout supplies the visible candidate and diagnostic row rectangles
and the inner details and summary viewports to both rendering and navigation.

A replacement request asks for confirmation when either selection is nonempty
and cancels pending preparation when it starts. Review can browse the original
snapshot during progress and cancellation. A completed replacement drops the
old plan, Review selection, estimates and caches. A failed or cancelled rescan
retains `Loaded` and its request. The application rejects obsolete driver
results and respects cancellation intent when finalization races with
completion. An initial cancelled scan can still expose its partial result.
Storage-selection reconciliation applies to ordinary entries. Shutdown
closes the query mailbox and channels before terminal restoration.
