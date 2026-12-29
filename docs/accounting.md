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
| `unique_bytes` | allocated, each file identity once | Each non-directory allocation identity (device, inode, birth time) counts once across the scan. |
| reclaimable | — | **Not provided.** Requires knowing clone sharing, snapshots and whether anything else references the data. |

Directory inodes' own blocks are included (as `du` does). Symbolic links count
their own tiny allocation, not their target. Excluded, other-filesystem and
already-visited entries contribute nothing.

`unique_bytes` is **not** "physically exclusive" or "reclaimable" storage: it
only removes hard-link double counting inside the scanned roots. Clones,
snapshots, compression and links from outside the scan (below) all make the
bytes freed by a deletion differ from it.

## Free now and macOS availability (Rust)

**Free now** is the space the filesystem currently makes available to your
account. macOS can show more *available* storage because it may count
purgeable space, such as cached data it can clear automatically.
[Disk Utility explains the distinction](https://support.apple.com/guide/disk-utility/get-detailed-information-about-a-disk-dskutl1005/mac).
For example, Sweep showed **265.2 GB free now** on Data and macOS Storage
showed **339.44 GB available** on Macintosh HD. Both capacities round to
994.7 GB. The displays were rounded differently and read at different
times. How much of the roughly 74.24 GB gap was purgeable is unknown.
Sweep never estimates purgeable bytes by subtracting capacity readings.

* Darwin reads `statfs` for the containing volume. Free now is
  `f_bavail × f_bsize`, capacity is `f_blocks × f_bsize`, and used stays
  `(f_blocks − f_bfree) × f_bsize` with saturating arithmetic. Reserved
  blocks can make used plus Free now differ from capacity. The comparison
  with `df` below covers its **Available** column only.
* **Estimated for important writes** is Apple's estimate for user-requested
  or essential data. It includes Free now and space macOS may make available
  on demand. **Do not add the figures.** The estimate can change and does
  not guarantee a write, reproduce Finder or Storage, or predict the effect
  of a Sweep. [Apple distinguishes important and opportunistic writes](https://developer.apple.com/documentation/foundation/checking-volume-storage-capacity).
* APFS volumes can draw on the same container. Read each mount separately,
  never sum their capacities or free space. Scanned paths, hard links, file
  rankings and unreadable directories affect the scan totals and their
  **≥** markers independently of these volume readings.

### Three read-only samples

One Apple silicon Mac (Mac14,6, macOS 26.7.3 build 25G342, Darwin 25.6.0,
arm64), 2026-12-19 UTC. The same non-root helper ran once inside the
development sandbox and twice in ordinary user processes outside it.
Each invocation had a six-second alarm and an eight-second outer timeout.
For each mount it read `statfs` and queried a fresh directory `NSURL` for
`volumeTotalCapacityKey`, `volumeAvailableCapacityKey`,
`volumeAvailableCapacityForImportantUsageKey` and
`volumeAvailableCapacityForOpportunisticUsageKey`. Then
`df -kP / /System/Volumes/Data` ran once per round. No files were scanned,
allocated to create pressure, purged or removed for this comparison.

System was `/` (`/dev/disk3s1s1`, read-only) and Data was
`/System/Volumes/Data` (`/dev/disk3s5`, writable). Both were local APFS.
All three sources gave 994662584320 bytes total on each mount
(242837545 filesystem blocks of 4096 bytes). Times mark the start of each
mount read. The last five columns are bytes, including `df` counts × 1024.

| Round | UTC | Mount | `f_bavail` = `f_bfree` (blocks) | Free now | `df` available | Ordinary | Important | Opportunistic |
|---|---|---|---:|---:|---:|---:|---:|---:|
| 1 sandbox | 00:36:25.075 | System | 63197468 | 258856828928 | 258856828928 | 258856828928 | 0 | 0 |
| 1 sandbox | 00:36:25.101 | Data | 63197468 | 258856828928 | 258856828928 | 258856828928 | 0 | 0 |
| 2 ordinary | 00:36:29.619 | System | 63197191 | 258855694336 | 258855690240 | 258855690240 | 332514689342 | 296942159842 |
| 2 ordinary | 00:36:29.659 | Data | 63197190 | 258855690240 | 258855690240 | 258855690240 | 332514689342 | 296942159842 |
| 3 ordinary | 00:36:41.219 | System | 63196925 | 258854604800 | 258854522880 | 258854604800 | 332513603902 | 296941062114 |
| 3 ordinary | 00:36:41.247 | Data | 63196921 | 258854588416 | 258854522880 | 258854588416 | 332513521982 | 296940992482 |

`df` finished by 00:36:25.118, 00:36:29.675 and 00:36:41.263. The reads
were sequential. Ordinary availability, `df` and Free now agreed within
20 filesystem blocks. The helper checked failure, missing value and numeric
value separately. Every key returned a number. Both usage-specific zeros
in the sandbox were genuine numeric responses despite 258.9 GB free.
The context difference repeated across the two mounts. Its cause and the
concurrent Storage panel value were unverified.

**Decision.** In both ordinary runs important writes rounded to 332.5 GB
and opportunistic writes to 296.9 GB. Only the former answers the question
about writing essential data. Sweep queries its
[public Core Foundation equivalent](https://developer.apple.com/documentation/corefoundation/kcfurlvolumeavailablecapacityforimportantusagekey)
once per distinct writable local APFS mount in human reports. It must
exceed Free now even at display precision and stay within capacity.
Missing, invalid, failed, late or inconsistent readings leave the explanation
and the original Free now value, including a genuine **0 B**. A failed
filesystem lookup supplies no number. No source here directly measured
purgeable bytes. Other machines, OS releases and filesystem types were
outside this comparison.

## Free now on Linux (Rust)

On Linux, `sweep disk` reads the mount table (`/proc/self/mountinfo`) and
`statvfs(3)`. A path's filesystem is the mount that `statx` reports for it
(`STATX_MNT_ID`), so a stacked mount resolves to the visible one and a bind
mount to its own record. The mount ID is checked again after `statvfs`, and
a change is an error rather than another mount's figures.

* Size is `f_blocks × f_frsize`, Used `(f_blocks − f_bfree) × f_frsize` and
  Free now `f_bavail × f_frsize`, all saturating. These are the figures
  `df` prints.
* **Reserved space.** `f_bavail` is what an unprivileged process may
  allocate. ext4 subtracts the blocks reserved for the superuser (`mkfs.ext4
  -m`, 5% by default) and its own reserved clusters (2% of the blocks or
  4096 clusters, whichever is smaller) from `f_bfree`
  (`ext4_statfs` and `ext4_set_resv_clusters` in `fs/ext4/super.c`, Linux
  v6.18 at `f7b88edb52c8`). That space is in neither Free now nor Used, so
  Used plus Free now is less than Size. A process running as root may write
  more than Free now.
* **Size is the filesystem's figure, not the device's.** With the default
  `bsddf` mount option ext4 leaves its metadata overhead out of `f_blocks`.
* **Quotas.** User and group quotas are not reflected: Sweep does not query
  them, and a write can fail before Free now is used up. ext4 caps the
  figures of a directory that inherits a project quota (`PROJINHERIT`) to
  that quota's limit (`ext4_statfs_project`, same source), so a named
  directory can report less than its filesystem's root.
* **One filesystem, several mounts.** Bind mounts and Btrfs subvolumes of
  one device report the same space. **Never add their figures.** Without
  paths, `sweep disk` lists each device once: the listing omits a bind mount
  of a subtree when the filesystem's root is mounted visibly, and the CLI
  skips a further mount of a device already listed. Named paths are listed
  per mount point, and the text report then says that mounts of one device
  share space.
* **Copy-on-write filesystems.** On Btrfs, free space depends on the data
  and metadata profiles, unallocated space, snapshots and compression;
  `statvfs` gives an estimate, and the text report says so when a Btrfs
  mount is listed. This is a documented limitation: no Btrfs fixture was
  measured.
* `local` is true for an allowlisted local filesystem type (ext2/3/4, XFS,
  Btrfs, bcachefs, F2FS, JFS, ReiserFS, NILFS2, FAT, exFAT, NTFS, HFS/HFS+,
  UDF, ISO 9660, SquashFS, EROFS, ZFS, tmpfs, ramfs). Network, FUSE,
  overlay and unknown types are not local. The default listing measures
  only local mounts with a `/dev/` source, so it never touches a network
  share or an automount point.
* Linux has no estimate for important writes.
* A mount table that is not procfs's, or that does not parse after three
  reads, fails the reading with "the mount table could not be read
  reliably" rather than attributing a figure to a mount it may not
  describe. A mount created with an empty source is an ordinary record
  (its `device` is empty).

### A Linux sample

A Linux 6.18 x86-64 virtual machine, 2026-12-20 UTC: a 4 GiB loop image
formatted by `mkfs.ext4` with defaults (1048576 blocks of 4096 bytes, 52325
reserved for the superuser according to `tune2fs -l`) and mounted without
options. Nothing was written to it beyond the empty filesystem.

| Source | Size | Used | Free now / Available |
|---|---:|---:|---:|
| `statvfs` (blocks of 4096 bytes) | 932522 | 932522 − 932520 = 2 | `f_bavail` 876099 (`f_bfree` 932520) |
| `sweep disk --json` (bytes) | 3819610112 | 8192 | 3588501504 |
| `df -B1` (bytes) | 3819610112 | 8192 | 3588501504 |

`f_bfree − f_bavail` is 56421 blocks: the 52325 reserved blocks plus 4096
reserved clusters (the image's 2% exceeds 4096). Size is 116054 blocks
below the image's block count, the metadata overhead. In CI, the ignored
mount suite (`mounts_capacity_of_the_loop_image`) asserts Used plus Free
now below Size on its 64 MiB ext4 fixture, identical figures for a bind
mount, and that only the image's root mount is listed;
`mounts_stacked_mount_resolves_to_the_visible_one` resolves a path below a
tmpfs stacked on a bind mount to the tmpfs.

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
  scan and can only *under*-count. A normalized Unix epoch can repeat
  across extractions. [Manual removal](execution.md#epoch-creation-times)
  checks explicit timestamps independently. Accounting keeps a zero
  birth time weak even when the provider reported it explicitly.
* **Hard links requested as roots (Rust, 1R.a).** Each requested path is a
  namespace *entry*; two hard links `a.txt` and `b.txt` passed as roots are
  two scanned roots, not a root and its `duplicate`. `logical_bytes` and
  `allocated_bytes` count both entries (they describe what is listed);
  `unique_bytes` counts the shared allocation once, owned by the first root
  in path order. Before 1R.a the second link was a `duplicate`, so the totals
  showed half the logical and allocated bytes the entries actually list.
  Aliases of *the same* entry remain `duplicate`. Case and normalization
  variants can be aliases on APFS. Linux uses exact name bytes. A file
  root nested in another root binds to its own directory entry, never to
  a sibling hard link.
* **Experiment: `realpath` and hard links (APFS, macOS 26).** The entry name
  stored for a file root comes from `realpath`. With hard links `a.txt` and
  `b.txt` in one directory, `realpath` of `a.txt`, `b.txt`, `B.TXT` and of
  NFD spellings returned the directory entry's own stored name of the link
  that was looked up (`B.TXT` → `b.txt`), never the sibling's. No link-count
  guard is therefore needed; the result is still accepted only if it has the
  same identity and the same parent as the requested path (otherwise the
  requested name is used, a race guard).
* **FIFO hard links on APFS.** In a confined fixture with two names for
  one FIFO, `realpath` of the second name returned the first. A named
  `ATTR_CMN_NAME` lookup also reported another link's name across
  directories. For a multiply linked FIFO the Darwin provider identifies
  the actual directory entry in a verified parent. Exact bytes take
  precedence. Case and [normalization aliases](https://developer.apple.com/library/archive/documentation/FileManagement/Conceptual/APFS_Guide/FAQ/FAQ.html)
  need one unambiguous match among the names of that inode. Only a scan
  performs this extra directory read. `Engine::resolve` retains the
  requested component. If the scan can stat a known name but cannot read
  the directory, it keeps the `other` row and reported link count with
  the requested spelling. That observation cannot authorize removal.
  The [Darwin tests](../src/execute/fixtures.rs) check duplicate and covered
  roots without adding extra paths to the link count. Only the exact
  reviewed name can pass the [manual check](execution.md#named-pipes).
  [Shared native tests](../tests/support/pipes.rs) cover a case-only
  rename and the surviving link.
* `nlink` is reported for non-directories only **(Rust)**: directory link
  counts mean different things per filesystem and metadata backend (APFS
  `st_nlink` is 2 + entries; `ATTR_DIR_LINKCOUNT` is 1) and are not used.

## Grouped accounting (classification) (Rust, 3a)

`sweep artifacts` and the explorer's artifacts view group the scan's own
per-entry figures by label ([classification.md](classification.md#grouped-storage-accounting)).
Two kinds of figure, never mixed:

* **Entry-oriented (exclusive).** Each entry's own bytes are in exactly one
  group, by the label and the *effective* confidence of that entry (an
  inherited label is at most `inferred`). Groups plus unclassified storage
  equal the scan totals; `unique_bytes` keep the scan's attribution (first
  path of an identity in the scan). The **contributors** of a group are the
  labelled entries whose descendants provide these bytes; their attributed
  figures add up to the group exactly. A recognized directory can contribute
  to the `inferred` group (its contents), so "recognized roots" and "bytes
  attributed as recognized" are different numbers.
* **Root-oriented (inclusive).** The subtree size of an artifact root. A
  group's inclusive total is **computed per report**: it sums the roots that
  take part in it (selected by `--ecosystem`/`--kind`; structural roots only
  when their kind is selected) without a participating ancestor in the same
  group. Filtering never makes a selected root disappear behind an
  unselected ancestor (`--kind session` counts `~/.claude/projects` although
  `~/.claude` is not selected), and nesting never counts a subtree twice
  within a group. Inclusive figures of different groups overlap and are
  never added; they keep hard links per path (like `du`) and are lower
  bounds when the subtree is incomplete.

**Contextual providers (narrow scans).** When a scan is rooted inside a
registered location (`~/.claude/projects/p1/session.jsonl`), the root carries
the location's label as *context* (`provenance: location-outside-scan`,
[classification.md](classification.md#registered-locations-and-narrow-scans)).
Its figures are the observed storage of the materialized root only: the file's
own bytes, or the scanned subtree. They do not claim the enclosing artifact
was measured, so nothing here is "the size of the sessions". The entries are
still in exactly one group (`inferred` at most), groups plus unclassified
storage still equal the scan totals, hard links keep the scan's first-path
attribution, and an unreadable or cancelled root stays a lower bound.
Redundant requested roots (covered by another root) add no entries and no
bytes and do not change any figure.

Tests: `src/classify/tests.rs` (`file_only_scans_account_only_for_observed_storage`,
`mixed_narrow_and_broad_trees_reconcile_and_agree`, `an_unselected_ancestor_does_not_hide_a_selected_descendant`,
`filtered_inclusive_figures_keep_hard_links_and_uncertainty`,
`every_consumer_agrees_with_effective_on_every_entry`,
`confidence_contributions_of_inferred_ambiguous_and_nested_roots`).

## Selection accounting (explorer)

The explorer's selection ([tui.md](tui.md#selection-contract)) reports:

* **logical / allocated** — sums over the *effective roots* (selected entries
  with no selected ancestor), so nesting never counts anything twice.
  Allocated counts each hard link per path, like `du`.
* **unique within the selection** — the attribution rule above applied to the
  selection alone: each allocation identity `(dev, ino, birth time)` inside
  the selected subtrees is counted once; directories add their own
  allocation. It is computed by walking the selection, never by summing
  scan-wide `unique_bytes` (which depend on where the identity's first path
  lies in the whole scan).

### One allocation identity, compact link groups (Rust, 2a)

`storage` defines the allocation identity once (`AllocId`: device, inode,
birth time of a non-directory with metadata; directories, policy-skipped
entries and entries without metadata have none). `ScanBuilder::finish`
already sorts every identity for `unique_bytes`; the same pass records a
`LinkGroup { paths, nlink_min, nlink_max }` for each identity that was seen
under more than one path **or** reported a link count above 1. Files seen
once with `nlink == 1` (the vast majority) cost nothing; the groups are a
sorted vector searched by binary search.

The explorer's former hard-link index kept only entries whose *observed*
`nlink` was above 1. A file seen first with `nlink == 1` and then, after a
link was created mid-scan, under a second path with `nlink == 2` was split:
the first path was missing from the index, so the second looked shared with
something outside the scan and the selection reported no sharing inside it
(reproduced on the reviewed revision: `shared_in_scan = 0`,
`outside_scan = 1`). Link groups are built from identities, not link counts,
so every observed path is in its group regardless of `nlink`.

### Observed, inferred and uncertain sharing

For each identity in the selection that has a link group, with `k` paths
inside the selection and `paths` in the whole scan:

| Condition | Reported as | Kind of statement |
|---|---|---|
| birth time 0 (unavailable or explicitly the Unix epoch) | *sharing uncertain* only | inode reuse cannot be told apart, so nothing else is claimed |
| `paths > k` | *also linked from outside it* | **observed**: the scan saw the other paths |
| `nlink_min ≠ nlink_max`, or `nlink_max < paths` | *sharing uncertain* | the link count changed during the scan, or more paths than links (a link removed or renamed while scanning) |
| else `nlink_max > paths` | *has N more links not observed by this scan* | **inferred** from the kernel's consistently reported link count |

The observed figure is independent of the last two rows: an identity can be
both observed-shared and uncertain (a link created mid-scan whose other path
is outside the selection). The uncertain and inferred rows exclude each other.

* "Not observed by this scan" does not say *where* the other links are: outside
  the requested roots, in an unreadable or not-scanned directory, or in a
  policy-skipped subtree. When the scan is incomplete or interrupted the
  explorer adds "(perhaps in unread parts)".
* Entries without metadata have no identity: they are counted as *without
  metadata (size unknown)* and the figures that include them are lower bounds.
* Identities without a link group (seen once, `nlink == 1`) are unshared as
  far as the scan can tell.

None of these figures is "what removing the selection would free", and
**unique allocation is never called reclaimable**: the hard-link figures
bound only what the scan observed or the kernel reported at the time, links
can be created or removed after the scan, and APFS clones, snapshots and
purgeable space (below) are invisible to a file walk.

Tests: `tui::query::tests::*` (both links at `nlink` 2; `nlink` 1 then 2 in
both orders; a link removed during the scan; external links; inconsistent
counts; no metadata; inode reuse with a different birth time; birth time 0;
a whole-scan selection) and `storage::tests::link_groups_record_every_path_of_a_possibly_shared_identity`.

## Estimates during background refresh

After a manual Sweep, the explorer can display the previous snapshot
adjusted for confirmed removals until the new measurements arrive. The
header identifies these figures as estimates. Nothing here measures a
change in free space. A path can reappear and an unattempted name can
already be gone.

* Hide only entries with a confirmed removal, including those after a
  [verified denial](execution.md#verified-permission-denials). Failed,
  skipped, kept, uncertain and unattempted names stay visible. A removed
  directory already includes its children, so subtract its stored subtree
  statistics once. Use the highest removed subtrees whose parent remains
  visible. Collect the surviving ancestor chains up to their first shared
  directory and combine changes children-first. Each affected directory
  propagates its total change once. For example, removing
  the 3 MB file from a folder containing 3 MB and 7 MB files leaves an
  estimated 7 MB of file data plus the folder's own allocation.
* Each materialized tree contributes once, independent of duplicate or
  covered requests. A tree root contributes its subtree statistics.
  A non-root also contributes its own entry to its ancestors' counts.
  A skipped row for a separately scanned root contributes only to the
  skipped count. Removing the root also removes that count when the row
  identifies the same directory, even under an alias. For other entries,
  the parent identity, raw entry name, kind and object must all match.
  A selection containing a skipped entry with no measurement shows
  unavailable sizes during refresh.
* Logical and allocated sizes still count each name. Removing one hard
  link keeps other names visible. If a removal or uncertainty could change
  attribution among observed names, scan-wide unique figures are pending.
  The explorer temporarily uses allocated size when unique is unavailable.
  It restores unique after refresh unless you change measures with `m`.
  The selection walk skips removed subtrees and counts each selected allocation
  once. Sharing claims await the next scan.
* A call with uncertain effects hides the affected size and ancestor
  totals. An unavailable receipt hides all estimates. Stopping or failing
  refresh hides measurements through retry. Existing search and filter
  thresholds are user inputs. The next usable scan supplies all replacement
  figures, including any recreated paths.

## Cleanup planning estimates

The planning layer reports the scan's logical, allocated and attributed
unique sizes. When independent observations compete for one unit, sizes
remain attached to their materialized observations. Each view can carry
its own lower bound from incomplete observation. A conflict establishes
neither a consolidated bound nor a contribution to release estimates.

The separate estimate starts from the union of the selected
whole units and uses the same allocation identity as `LinkGroup`. An
allocation contributes its allocated bytes once when the selection includes
all observed names and their link counts and allocation observations agree.
A surviving scanned link prevents a contribution. A consistent link count
above the number of observed paths is evidence of unobserved links, with
their locations unknown.

A weak identity, a mix of sightings with and without a birth time for one
inode, link-count disagreement, or discrepancy in selected observations of
one allocation prevents a precise estimate. The report distinguishes
observed surviving links, inferred unobserved links, and indeterminate
allocations or entries. It publishes a supported subtotal in all cases and
an optional bound on observed file allocations when those facts support one.
Changing the selected units can change an allocation's eligibility even if
the scan assigned its unique bytes to another unit.

The estimate excludes directory allocations and does not include
unobservable filesystem metadata. `st_blocks` measures allocated bytes for
compressed and sparse files as reported by the filesystem. APFS clones and
snapshots can keep blocks referenced, and a non-atomic scan cannot establish
the current link set. The estimate describes a snapshot, with physical
savings unknown. See [Planning](planning.md#measurements-and-qualification).

## Concurrent change

A scan is not a snapshot. **(Rust)** guarantees while the tree changes:

* A directory replaced by a symbolic link, or whose path gains a symbolic link
  in any component, is **not followed** (`O_NOFOLLOW_ANY`); it is reported with
  class `changed`.
* A directory replaced by another directory (different identity) is not read
  (`changed`).
* A directory renamed to a place the scan reaches again is read once; the
  second sighting is `already_visited` with a `changed` warning.
* A directory renamed before the scan read it is found at its new path and
  missing at the old one. It was read nowhere. Both paths are `unreadable`
  (`not_scanned` after cancellation) and both parents show lower bounds.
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

A sparse file can report a logical size close to the largest 64-bit value,
and two of them add up to more than the type holds. **(Rust)** byte totals
saturate at 2⁶⁴ − 1 instead of wrapping to a small number
(`byte_totals_saturate_instead_of_wrapping`). **Limitation:** a saturated
total is a lower bound that is not marked as one. No real volume stores
that much, so only logical totals of sparse or synthetic files can reach it.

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
* **Snapshots and purgeable space.** Snapshots can retain blocks after a path
  disappears. A walk can find a cache file without knowing whether macOS
  will clear it. See [Free now and macOS availability](#free-now-and-macos-availability-rust).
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

## Access errors and prompts

**Try a narrower scan first.** Choose a directory you can inspect and
check root statuses, issues and lower bounds. A lookup can succeed even
when a later directory read fails. On macOS 26 we observed this with
`~/Library/Messages` and some entries under `~/Library/Caches`.

* `operation_not_permitted` (EPERM) can reflect privacy controls, a sandbox
  or other operating system restrictions. The error does not identify
  which restriction applied.
* `permission_denied` (EACCES) can reflect file access rules or missing
  search permission on a parent directory.

macOS may pause access for a consent prompt. Full Disk Access is broad,
may help with some protected locations and cannot guarantee access or
suppress every prompt. Sweep never answers prompts, elevates privileges or
changes permissions. During traversal, Ctrl+C stops dispatching work.
A blocked system call may continue while the scanner finalizes its partial
result. See [cancellation](architecture.md#cancellation-contract) and
[command-specific output](json-output.md#exit-codes).

## Linux provider (LINUX.1a)

On [Linux](cli.md#linux), Sweep examines each listed entry with
`statx(AT_SYMLINK_NOFOLLOW | AT_NO_AUTOMOUNT)` relative to its verified
parent descriptor. Only fields marked as returned by the kernel count.

| Figure | Source | When the kernel does not return it |
|---|---|---|
| Logical | `stx_size` | required for every kind, directories included: the entry is `unreadable` (`lstat`, `ENOTSUP`) and the totals around it are lower bounds |
| Allocated | `stx_blocks × 512`, overflow-checked | as logical |
| Identity | `stx_ino` and the full 64-bit device `makedev(stx_dev_major, stx_dev_minor)` | required: the entry is `unreadable` (`lstat`, `ENOTSUP`) without size |
| Birth time | `stx_btime`, only with `STATX_BTIME` | the weak zero sentinel; `created_at` is omitted; the change time is never used |
| Mount | `stx_mnt_id`, compared with the open directory's | required |

* **Agreement on ext4.** On the [qualification fixtures](research/linux/ext4.md)
  `unique_bytes` equals `du -s -B1`, `allocated_bytes` equals
  `du -s -B1 --count-links`, and `logical_bytes` and every entry count
  equal an independent `lstat` walk. GNU coreutils 9.4 `du --apparent-size`
  omits directory lengths; the difference is exactly their sum. The LINUX.0a
  [B5 experiment](research/linux/README.md#accounting-evidence) found the
  same on OverlayFS and tmpfs.
* **Birth times.** ext4 and tmpfs report them; procfs does not. Without one,
  allocation identity is `(dev, ino, 0)`: an inode freed and reused during a
  scan can merge two files, as with the epoch sentinel on Darwin.
* **Shared and compressed extents.** `statx` reports neither reflinks (btrfs,
  XFS, `cp --reflink`) nor compression: like APFS clones, shared extents
  **overcount physical usage**. Neither filesystem is qualified.
* **Automounts.** The provider checks an `O_PATH` descriptor before opening
  the directory. An untriggered automount or referral found at this check
  is `unreadable` with class `automount_not_triggered`, even as a root.
  Mount it first, then scan its path. See the [expired ancestor limitation](architecture.md#identity-verified-reads-platformlinux).
* **Mounted entries.** A bind mount keeps the device number, so mounts are
  recognized by mount ID. The Linux CLI rejects `--cross-devices`. A mounted
  directory or file encountered during traversal is `other_filesystem`,
  contributes no bytes and counts in `skipped`. Name the mounted path as a
  separate root to measure it. Linux mount tests also exercise the scanner's
  cross-device mode directly. In that mode a file bind-mounted inside the
  tree counts once per name in `allocated_bytes` and once in `unique_bytes`.

## Long paths

Directories are opened by absolute path, so a directory whose path exceeds
`PATH_MAX` (1024 bytes on macOS; 4095 bytes on Linux, where `openat2` is
used) cannot be opened (`ENAMETOOLONG`). It is reported `unreadable` with
class `error` — the totals become lower bounds, nothing is silently skipped.

Interactive cleanup review uses these exact planner estimates. The selected-unit
summary includes filtered-out units. It clears an obsolete aggregate as soon as
the selection changes and publishes only a result for the current plan and
selection revision. Per-row estimates describe each unit alone and are not
additive when links span units. Review does not remeasure or revalidate storage.
