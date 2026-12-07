# Architecture

`sweep` measures where storage goes. This release is **strictly read-only**: it
scans, accounts and reports. Deciding what may be removed, and removing it, are
separate future components that will consume the data described here.

This is the Rust implementation. It keeps the behaviour, CLI and JSON schema of
the Go prototype (ziflex/sweep#1, commit `2d31372`), whose design this document
was ported from, and fixes the prototype's concurrency and race defects
(table at the end).

## Components

One Cargo package: a library with a thin binary.

```
src/main.rs                 signals, real dependencies, exit status (no logic)
src/cli/                    clap commands; scan -> build report -> render; progress line
src/report/                 view model (depth/top/min-size/sort), text + JSON renderers, units
src/storage/                arena builder, immutable ScanResult, aggregation  (no OS code)
src/scanner/                engine (worker pool), coordinator, roots, exclusions, progress
src/targets/                registry of well-known locations, passive resolution, opt-in probes
src/platform/mod.rs         Provider/DirReader traits, Meta, FileId, FsError    (no OS code)
src/platform/attrbuf.rs     safe parser for getattrlistbulk buffers             (no OS code)
src/platform/darwin/        macOS implementation (rustix + libc), volumes, bulk reader
src/platform/localtime.rs   localtime_r for the `files` date column
src/testkit.rs              in-memory Provider with fault injection and gates (tests, benches)
```

Dependency direction: `cli → report → storage ← scanner → platform ← darwin`;
`targets` stands alone. `storage`, `report`, `scanner` and `platform/mod.rs`
contain no operating-system calls and are tested against `testkit::MemFs`.

| Component | Responsibility | Must not |
|---|---|---|
| `platform` | Define how the scanner reads a filesystem: `resolve_root`, `lstat`, `open_dir(path, expected identity)` → `DirReader::read_batch` | contain OS code; expose any mutating operation |
| `platform::darwin` | Implement it with read-only system calls | do anything but read |
| `scanner` | Build the tree concurrently under fixed bounds; honour cancellation | decide what is "junk"; print anything |
| `storage` | Hold the tree, aggregate it, answer queries | touch the filesystem |
| `targets` | Name locations and resolve their paths | read the locations; say whether they are disposable; run tools unless asked |
| `report` | Turn a `ScanResult` into a view model and render it | scan, or truncate the scan |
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
  descriptors are bounded by `workers` no matter how many scans are cancelled
  (`repeated_cancelled_scans_stay_bounded`).
* **Workers** own only the job they execute: one open directory (an
  `OwnedFd`, closed on drop) and the `Listing` they build. They never see the
  tree. Before each job and between batches of 256 entries they check whether
  their scan is still live; a job from a finished scan is skipped.
* **Coordinator.** The calling thread alone owns `ScanBuilder`. For each
  listing it receives it, in one single-threaded step: sorts entries
  bytewise, applies exclusions, the filesystem boundary and directory-identity
  dedupe, appends the children contiguously, marks the directory `scanned`,
  and admits the child directories. It keeps at most two jobs per worker
  outstanding (one running, one queued, so a worker never idles while the
  coordinator processes its previous listing); the rest wait in a LIFO
  frontier of paths — never descriptors, which a job opens only when it runs.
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
  `Progress::stalled` (reads pending ≥ 3 s).
* The CLI exits after the report is printed; a second Ctrl+C exits at once.

### Roots and overlap (identity is authoritative)

1. Each requested root is resolved as a pool job (it can block on network or
   privacy checks): the parent is `realpath`ed and the final component
   `lstat`ed — **never followed**. A final symbolic link is reported as a
   symlink entry with a `symlink_not_followed` warning (the Go prototype
   silently scanned the target).
2. A root with the same `(dev, ino)` as an earlier one is a `duplicate`
   (case variants, NFC/NFD spellings, firmlinks).
3. A root whose ancestor (found by `lstat`ing the resolved path's ancestors)
   has the identity of another root is **nested**: it is not traversed again.
   When the covering traversal admits a directory with that identity, the root
   is bound to it (`covered`). There is **no name matching** at all.
4. Nested roots the covering scan never entered (inside an excluded, other-
   filesystem, unreadable or changed location) are scanned as their own tree
   once the covering traversal is done; the covering node contributes no
   bytes in those cases, so nothing is counted twice.
5. A directory seen twice during traversal (concurrent rename, HFS+ directory
   hard links) becomes `already_visited` with a `changed` warning.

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

### Metadata backends

| Backend | Calls per directory | Notes |
|---|---|---|
| `fstatat` | `getdirentries` + one `fstatat(AT_SYMLINK_NOFOLLOW)` per entry | what `fts`/`du` do |
| `bulk` | `getattrlistbulk` (≈ 64 KiB of entries per call) + one `fstatat` per *directory* entry | directories are re-examined because the kernel reports the covered directory for mount points and the firmlink object (not its target) for firmlinks such as `/usr/local` |

`bulk` is the default (`--metadata-backend fstatat` selects the other, a
hidden diagnostic flag). Both produce identical metadata (except directory link counts, which no
accounting uses) on synthetic fixtures (sparse, compressed, hard links,
symlinks, FIFOs, NFD names, > one buffer of entries) and on `/usr`,
`/Library/Apple` and `/System/Volumes`; see
[performance.md](performance.md#native-api-qualification). Buffer parsing is
safe, bounds-checked Rust in `platform::attrbuf`, tested on synthetic and
truncated buffers on every platform (and under Miri in CI).

## Storage model

An index-based arena (the Go prototype measured 340–410 B per entry with
pointer nodes):

* `Vec<NodeRecord>`: one 88-byte `#[repr(C)]` record per entry — `ino`,
  `logical`, `allocated`, four timestamps (ns), `parent`, `first_child`,
  `child_count` (children are **contiguous** and name-sorted), `name_off`,
  `nlink`, `stats` slot, `name_len`, interned device index, `mode`, packed
  kind/state, flags. A `const` assertion pins the size.
* Names: one byte arena of raw bytes (never assumed UTF-8). A tree root's
  name is its absolute path; paths are rebuilt by walking parents.
* `Stats` only for directories (and nodes with children); issues in parallel
  arrays sorted by node; messages rendered from `errno` at report time.
* `NodeId` is a `u32`: more than 4 Gi entries is an explicit `CapacityError`.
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
| `other_filesystem` | boundary not entered | no (policy) |
| `already_visited` | a directory identity seen before (rename, alias) | no (policy) |

Policy-skipped nodes keep their metadata for display but contribute **no
size**; they count only in `skipped`. A subtree is complete iff it contains no
`unreadable` and no `not_scanned` node; reports print incomplete totals as
lower bounds (`≥`, `lower_bound: true`).

### Aggregation

`finish` runs one single-threaded pass: a preorder over trees sorted by path,
then an identity sort of all non-directory entries by `(dev, ino, birthtime,
preorder position)` — the first sighting in preorder owns the bytes
(`unique_bytes`), independent of the `nlink` observed at scan time — then a
reverse-preorder accumulation of `Stats`. Details and limitations:
[accounting.md](accounting.md).

## Partial scans and errors

Failures never abort a scan. Each is an `Issue` on the node (`op`, class,
`errno`, `warning`). Classes: `permission_denied` (EACCES),
`operation_not_permitted` (EPERM; on macOS usually privacy protection),
`vanished` (ENOENT/ENOTDIR at `lstat`), `changed` (identity mismatch or a
symbolic link appeared: the entry changed while being scanned and was not
followed), `symlink_not_followed` (a requested root is a symbolic link) and
`error`. A file vanishing between listing and `lstat` is a warning. The CLI
exits 0 for permission-limited scans and states the incompleteness in the
report (and on stderr for JSON); 130 for interruption.

## Platform boundaries

macOS code is confined to `platform::darwin` and `platform::localtime`.
Everything else is portable and tested on Linux in CI against `MemFs`, which
injects permission errors, vanishing entries, partial listings, extra
devices, directory aliases, case-insensitive and normalisation-insensitive
lookup, runtime renames and symlink swaps, and **gates** that block a reader
inside `open_dir` until the test releases it (deterministic race tests
without sleeps). On other operating systems the binary prints that only macOS
is supported.

### `unsafe` inventory

All in platform integration; each block has a `SAFETY:` comment; clippy
denies undocumented unsafe blocks and multiple unsafe operations per block.

| Location | Call | Invariant |
|---|---|---|
| `platform/darwin/bulk.rs` | `getattrlistbulk` | valid owned fd; live `attrlist`; buffer pointer/length describe an initialised exclusive allocation; nothing retained |
| `platform/darwin/volumes.rs` (3) | `getfsstat` count; `getfsstat` fill; `Vec::set_len` | buffer capacity ≥ byte size passed; length set to the count the kernel filled (≤ capacity); `statfs` is plain data |
| `platform/localtime.rs` (2) | `mem::zeroed::<tm>`; `localtime_r` | `tm` is plain data (null `tm_zone` valid); both pointers valid for the call |

The bulk buffer parser has no `unsafe` (byte slices and `from_ne_bytes`).

## Technology decisions

| Need | Choice | Why / alternatives |
|---|---|---|
| Concurrency | std threads + `crossbeam-channel` (`select!` over results, cancel, ticker) | Blocking syscalls are the workload; an async runtime (Tokio) adds nothing and cannot interrupt them either. `rayon` cannot abandon blocked tasks; `walkdir`/`jwalk` offer neither identity verification nor abandonment. |
| File system | `rustix` (open/fstat/fstatat/readdir/statfs, safe wrappers); `libc` only for `getattrlistbulk`, `getfsstat`, `localtime_r` | minimal `unsafe` |
| CLI | `clap` (derive) | usage errors exit 2 |
| JSON | `serde`, `serde_json` | output byte-compatible with Go's encoder (U+2028/2029 escaped) |
| Signals | `ctrlc` (SIGINT/SIGTERM) | first cancels, second exits 130 |
| Errors | `thiserror` | |
| In-house, tested | glob matcher (Go `filepath.Match` semantics), base64, RFC 3339, Go `Duration` formatting, `strconv.Quote` | small; avoids `globset`/`chrono`/`base64` |
| Not adopted | `tracing` (no consumer before the TUI), `loom` (the shared protocol is channels plus one atomic flag; every state transition happens on the coordinator thread — nothing custom to model) | revisit with the TUI |
| Read-only guard | clippy `disallowed-methods` (every mutating `std::fs`, `rustix::fs`, `libc` call) denied for all code; fixture-creating tests/examples opt out explicitly at file level | replaces Go's `internal/guard` |

## How future components consume the data

* **TUI.** Keep an `Engine` and run `Engine::spawn_scan`, which returns a
  `ScanHandle` (`cancel`, latest-wins `progress` channel, `join`). Navigate the
  immutable `ScanResult` with `node`, `children`, `stats`, `path`; sorting and
  filtering belong in the view, exactly as `report::build_scan` does it.
* **Classification** is a pure function over node metadata plus the `targets`
  registry; it produces labels and leaves storage unchanged.
* **Cleanup planning** consumes `unique` vs `allocated` (deleting one hard link
  frees nothing) and must revalidate against the live filesystem before acting
  — a `ScanResult` is a snapshot. The clippy read-only guard needs an explicit,
  reviewed exception for the first module that mutates anything.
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
| 7 | Concurrent rename could visit a directory twice | directory identity dedupe (`already_visited` + `changed` warning) | `directory_renamed_during_scan_not_double_counted` |
| 8 | Tool probes ran by default (`go env` may download a toolchain; npm/brew write state) | passive by default; `--probe` opt-in, hardened | `binary_runs_no_tools_without_probe`, `exec_probe_hardening` |
| 9 | Registry lacked `~/.pnpm-store`, `~/.yarn`, `~/Library/Developer` | added (`pkg.pnpm.legacy`, `pkg.yarn.legacy`, `apple.developer`) | `registry_invariants`, `defaults` |
| 10 | Progress line abbreviated `$HOME` without a `/` boundary | boundary-aware abbreviation (also in reports) | `line_is_sanitized_truncated_and_abbreviated`, `home_abbreviation_respects_path_boundaries` |
| 11 | `st_dev`-only boundary: `/System/Volumes/Data` (APFS volume group) shares the system volume's device id, so it was entered | mount table / mount status | `mount_points_are_boundaries` |

## Known limitations

* Directories are opened by absolute path: paths longer than `PATH_MAX`
  (1024 bytes) fail with `ENAMETOOLONG` and are reported `unreadable`
  (never silently skipped). `openat` relative to a parent descriptor would lift
  this but requires holding parent descriptors (bounded-fd design); follow-up.
* The `fstatat` backend's mount table is captured when the provider is
  created; volumes mounted later are still detected by `st_dev`, except
  volume-group members that share it (the bulk backend is unaffected).
* Under concurrent renames or directory aliases, *which* path of a directory
  wins is scheduling-dependent (the bytes are counted once either way).
* Inode reuse during a scan (delete + create) can merge two files' identities
  if the birth times also match; documented in accounting.md.
* In-memory tree: see the bytes-per-entry figures in performance.md.
* `--follow-symlinks` is deferred (usage error).
