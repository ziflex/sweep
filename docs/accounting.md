# Storage accounting

`sweep` reports what the filesystem tells it. It does **not** claim to know how
much space deleting something would free.

Provenance: ported from the Go prototype's `docs/accounting.md` (ziflex/sweep#1,
`2d31372`). The APFS experiments below were run for the prototype on the same
development machine (APFS, macOS 26); the Rust implementation reads the same
fields, and its tests repeat the `du` agreement, sparse, compressed, hard-link
and privacy cases on real APFS fixtures (`tests/darwin.rs`). Changes in the Rust
implementation are marked **(Rust)**.

## Measurements

| Name (JSON) | Source | Meaning |
|---|---|---|
| `logical_bytes` | `st_size` (`ATTR_FILE_DATALENGTH` with the bulk backend) | Apparent length of files (what `ls -l` shows). |
| `allocated_bytes` | `st_blocks × 512` (`ATTR_FILE_ALLOCSIZE`) | Storage the filesystem reports as allocated to the files, per path. Matches `du` per-path semantics. |
| `unique_bytes` | allocated, each file identity once | Like `du -sk` over the whole scan: each `(dev, ino)` of a non-directory entry is counted once. |
| reclaimable | — | **Not provided.** Requires knowing clone sharing, snapshots and whether anything else references the data. |

Directory inodes' own blocks are included (as `du` does). Symbolic links count
their own tiny allocation, not their target. Excluded, other-filesystem and
already-visited entries contribute nothing.

`unique_bytes` is **not** "physically exclusive" or "reclaimable" storage: it
only removes hard-link double counting inside the scanned roots. Clones,
snapshots, compression and links from outside the scan (below) all make the
bytes freed by a deletion differ from it.

## Hard links and file identity

Every non-directory entry is attributed by identity **(Rust)**: after the scan,
all entries are sorted by `(device, inode, birth time, traversal position)` and
the first sighting in sorted traversal order owns the bytes; later paths add 0
to `unique_bytes` and show `duplicate_link` in `sweep files`.

* The Go prototype only considered files whose `nlink > 1` *at the moment
  they were observed*; a hard link created during the scan was counted twice.
  Identity-based attribution does not depend on the observed link count.
* Totals never inflate, including when roots overlap or share hard links.
* A subtree's `unique_bytes` can be smaller than if it were scanned alone (its
  link partner lives elsewhere in the scan). `allocated_bytes` has no such
  dependence.
* Links with partners **outside** the scanned roots cannot be detected:
  deleting such a file frees nothing even though `unique_bytes` counts it.
* **Inode reuse during a scan.** If a file is deleted and its inode number is
  reused by a new file while the scan runs, two different files could share
  `(dev, ino)`. Birth time is part of the key, so they are merged only if the
  birth times are also equal (same nanosecond); the effect is limited to that
  scan and can only *under*-count.
* **Hard links requested as roots (Rust, 1R.a).** Each requested path is a
  namespace *entry*; two hard links `a.txt` and `b.txt` passed as roots are
  two scanned roots, not a root and its `duplicate`. `logical_bytes` and
  `allocated_bytes` count both entries (they describe what is listed);
  `unique_bytes` counts the shared allocation once, owned by the first root
  in path order. Before 1R.a the second link was a `duplicate`, so the totals
  showed half the logical and allocated bytes the entries actually list.
  Aliases of *the same* entry (`./a.txt`, a case variant, an NFD spelling)
  remain `duplicate`. A file root nested in another root binds to its own
  directory entry, never to a sibling hard link.
* **Experiment: `realpath` and hard links (APFS, macOS 26).** The entry name
  stored for a file root comes from `realpath`. With hard links `a.txt` and
  `b.txt` in one directory, `realpath` of `a.txt`, `b.txt`, `B.TXT` and of
  NFD spellings returned the directory entry's own stored name of the link
  that was looked up (`B.TXT` → `b.txt`), never the sibling's. No link-count
  guard is therefore needed; the result is still accepted only if it has the
  same identity and the same parent as the requested path (otherwise the
  requested name is used, a race guard).
* `nlink` is reported for non-directories only **(Rust)**: directory link
  counts mean different things per filesystem and metadata backend (APFS
  `st_nlink` is 2 + entries; `ATTR_DIR_LINKCOUNT` is 1) and are not used.

## Selection accounting (explorer)

The explorer's selection ([tui.md](tui.md#selection-contract)) reports:

* **logical / allocated** — sums over the *effective roots* (selected entries
  with no selected ancestor), so nesting never counts anything twice.
  Allocated counts each hard link per path, like `du`.
* **unique within the selection** — the attribution rule above applied to the
  selection alone: each allocation identity `(dev, ino, birth time)` inside
  the selected subtrees is counted once; directories and entries without
  metadata add their own allocation. It is computed by walking the selection,
  never by summing scan-wide `unique_bytes` (which depend on where the
  identity's first path lies in the whole scan).
* **also linked from outside it** — identities that paths elsewhere in the
  scan share with the selection, and **linked from outside the scan** —
  identities whose observed `nlink` exceeds the paths the scan saw.

None of these figures is "what removing the selection would free": the
hard-link figures bound only what the scan could see, and APFS clones,
snapshots and purgeable space (below) are invisible to a file walk.

## Concurrent change

A scan is not a snapshot. **(Rust)** guarantees while the tree changes:

* A directory replaced by a symbolic link, or whose path gains a symbolic link
  in any component, is **not followed** (`O_NOFOLLOW_ANY`); it is reported with
  class `changed`.
* A directory replaced by another directory (different identity) is not read
  (`changed`).
* A directory renamed to a place the scan reaches again is read once; the
  second sighting is `already_visited` with a `changed` warning.
* Entries that vanish between listing and examination are warnings.
* A file renamed while the scan runs may be listed under both its old and new
  name (in different directories' listings). `logical_bytes` and
  `allocated_bytes` then include it twice; `unique_bytes` does not (same
  allocation identity).
* Metadata is never invented: a bulk entry whose identity or sizes the kernel
  did not return is re-examined with `fstatat`, and if that fails the entry
  is `unreadable` with no size and no identity (architecture.md, *Bulk
  attribute contract*).
* Directories never reached because of cancellation are `not_scanned`, never
  "empty"; totals are then lower bounds.

## Sparse files

`st_size` is the full length, `st_blocks` only what is stored. Experiment: a
100 MiB file created with `truncate` plus one byte written in the middle
reports `st_size = 104857600`, `st_blocks = 32` (16 KiB); `du` agrees. `sweep`
shows 16 KiB allocated and 100 MiB logical (`sparse_file` test; the sparse
benchmark fixture: 200 × 64 MiB files, `du -sk` and `unique_bytes` agree).

## APFS behaviour that a file walk cannot see

Experiments run read-only against scratch files (`cp -c`, `ditto
--hfsCompression`, `stat`, `du`, `df`):

* **Clones (`cp -c`).** A 20 MB file and its clone each report `st_blocks =
  39064` (≈ 20 MB); `du -sk` of the directory reports both in full although the
  data is stored once. Allocated/unique **overcount physical usage** whenever
  clones exist (common for `cp -c`, Time Machine, Xcode/Simulator data, some
  package managers). Deleting one clone frees only its private changes.
  The macOS SDK (`<sys/attr.h>`) declares `ATTR_CMNEXT_CLONEID`,
  `ATTR_CMNEXT_CLONE_REFCNT`, `ATTR_CMNEXT_EXT_FLAGS` and
  `ATTR_CMNEXT_PRIVATESIZE`; the bulk backend is the natural place to read
  them. They are **not read and not evaluated** in this release (follow-up:
  measure whether they identify shared blocks reliably before using them).
* **Transparent compression.** A compressible 20 MB file copied with `ditto
  --hfsCompression` reports `st_size = 20000000` but `st_blocks = 336`
  (`compressed` flag), `du` 168 KiB. `logical_bytes` is the *uncompressed*
  size, `allocated_bytes` the stored size. Both backends report the same values
  (`bulk_backend_matches_fstatat_on_fixture` includes such a file).
* **Cloud-only (File Provider) files.** Dataless placeholders under
  `~/Library/CloudStorage` / iCloud report a logical size with little or no
  allocation; they are not on disk. Listing such directories can trigger
  network enumeration and be slow.
* **Snapshots and purgeable space.** Local APFS snapshots and purgeable caches
  hold blocks that no file walk attributes to a path. Free space from `sweep
  disk` is `statfs` available space for an unprivileged process; Finder may
  report more because it adds purgeable space. A volume group shares its
  container, so `df` of one volume is not "the sum of its files".
* **Firmlinks / volume groups.** `/Users`, `/usr/local` and other paths are
  firmlinks into the Data volume; the firmlinked path and
  `/System/Volumes/Data/...` have the same `(dev, ino)` through `lstat`, which
  is what overlap detection uses. `getattrlistbulk` reports the firmlink object
  itself (a different inode on the system volume); the bulk backend therefore
  re-examines directory entries with `fstatat` **(Rust)**.
* **Filesystem boundaries.** `st_dev` differs between most volumes, but
  **not** between members of the boot volume group: `/System/Volumes/Data`
  reports the system volume's device id. The Go prototype therefore entered
  the data volume when scanning `/System/Volumes`; the Rust implementation
  also treats mount points as boundaries (mount table / `DIR_MNTSTATUS_MNTPOINT`)
  **(Rust)**. A boundary directory is listed as `other_filesystem` and not
  entered unless `--cross-devices` is given.

## Privacy restrictions (Full Disk Access / TCC)

Observed on macOS 26 as an unprivileged process:

* `lstat` of a protected directory succeeds, but opening it fails with `EPERM`
  (`Operation not permitted`), e.g. `~/Library/Messages` and several Apple
  entries under `~/Library/Caches`. `EPERM` (privacy) is reported separately
  from `EACCES` (classic permissions).
* Such a directory is `unreadable`, never "empty": ancestors show `≥` totals and
  the report states the scan is incomplete.
* Reading some locations (notably `~/Library/Containers` and `Group Containers`
  on recent macOS) can **block** while macOS evaluates or prompts for consent.
  Granting *Full Disk Access* to the terminal application avoids prompts and
  `EPERM`. `sweep` never requests elevated privileges and never answers
  prompts. Ctrl+C returns a consistent partial result immediately **(Rust;
  the prototype waited a 2 s grace period)**; the blocked system call itself
  finishes in the background (see the cancellation contract in
  architecture.md).

## Long paths

Directories are opened by absolute path, so a directory whose path exceeds
`PATH_MAX` (1024 bytes on macOS) cannot be opened (`ENAMETOOLONG`). It is
reported `unreadable` with class `error` — the totals become lower bounds,
nothing is silently skipped.
