# Storage accounting

`sweep` reports what the filesystem tells it. It does **not** claim to know how
much space deleting something would free.

## Measurements

| Name (JSON) | Source | Meaning |
|---|---|---|
| `logical_bytes` | `st_size` | Apparent length of files (what `ls -l` shows). |
| `allocated_bytes` | `st_blocks × 512` | Storage the filesystem reports as allocated to the files, per path. Matches `du` per-path semantics. |
| `unique_bytes` | allocated, hard links once | Like `du -sk` over the whole scan: each `(dev, ino)` of a multi-link regular file is counted once. |
| reclaimable | — | **Not provided.** Requires knowing clone sharing, snapshots and whether anything else references the data. |

Directory inodes' own blocks are included (as `du` does). Symbolic links count
their own tiny allocation, not their target. Excluded, other-filesystem and
already-visited entries contribute nothing.

## Hard links

A file with link count > 1 is attributed to the first path in sorted traversal
order; later paths add 0 to `unique_bytes` (and show `duplicate_link` in
`sweep files`). Consequences:

* Totals never inflate, including when roots overlap or share hard links.
* A subtree's `unique_bytes` can be smaller than if it were scanned alone
  (its link partner lives elsewhere in the scan). `allocated_bytes` has no such
  dependence.
* Links with partners **outside** the scanned roots cannot be detected: deleting
  such a file frees nothing even though `unique_bytes` counts it.

## Sparse files

`st_size` is the full length, `st_blocks` only what is stored. Experiment on this
repository's development machine (APFS, macOS 26): a 100 MiB file created with
`truncate` plus one byte written in the middle reports `st_size = 104857600`,
`st_blocks = 32` (16 KiB); `du` agrees. `sweep` shows the 16 KiB as allocated and
100 MiB as logical.

## APFS behaviour that a file walk cannot see

Experiments run read-only against scratch files (`cp -c`, `ditto
--hfsCompression`, `stat`, `du`, `df`):

* **Clones (`cp -c`).** A 20 MB file and its clone each report `st_blocks =
  39064` (≈ 20 MB); `du -sk` of the directory reports both in full (39064 KiB
  total) although the data is stored once. Allocated/unique **overcount physical
  usage** whenever clones exist (common for `cp -c`, Time Machine, Xcode/Simulator
  data, some package managers). Deleting one clone frees only its private
  changes. `sweep` does not currently detect clones; the clone identifier exposed
  through `getattrlist` (`ATTR_CMNEXT_CLONEID`) is a candidate for later work.
* **Transparent compression.** A compressible 20 MB file copied with
  `ditto --hfsCompression` reports `st_size = 20000000` but `st_blocks = 336`
  (flag `compressed`), `du` 168 KiB. `logical_bytes` is the *uncompressed* size,
  `allocated_bytes` the stored size. Comparing the two over a tree therefore
  shows compression savings, not waste.
* **Cloud-only (File Provider) files.** Dataless placeholders under
  `~/Library/CloudStorage` / iCloud report a logical size with little or no
  allocation; they are not on disk. Listing such directories can trigger network
  enumeration and be slow.
* **Snapshots and purgeable space.** Local APFS snapshots (one exists on `/`
  here: the sealed system snapshot) and purgeable caches hold blocks that no
  file walk attributes to a path. Free space from `sweep disk` is `statfs`
  available space for an unprivileged process; Finder may report more because it
  adds purgeable space. Space used by a volume group is shared across the
  container, so `df` of one volume is not "the sum of its files".
* **Firmlinks / volume groups.** `/Users` and other paths are firmlinks into the
  Data volume; paths under `/System/Volumes/Data/...` and the firmlinked names
  have the same `(dev, ino)`, which is what overlap detection uses.
* **Filesystem boundaries.** `st_dev` differs between volumes (and between the
  sealed system volume and Data). By default a directory on another device is
  listed as `other_filesystem` and not entered; `--cross-devices` changes that.

## Privacy restrictions (Full Disk Access / TCC)

Observed on macOS 26 as an unprivileged process:

* `lstat` of a protected directory succeeds, but opening it fails with `EPERM`
  (`Operation not permitted`), e.g. `~/Library/Messages` and several Apple
  entries under `~/Library/Caches` (Safari, HomeKit, Music, CloudKit, …).
  `EPERM` (privacy) is reported separately from `EACCES` (classic permissions).
* Such a directory is `unreadable`, never "empty": ancestors show `≥` totals and
  the report states the scan is incomplete.
* Reading some locations (notably `~/Library/Containers` and `Group Containers`
  on recent macOS) can **block** while macOS evaluates or prompts for consent
  ("access data from other apps"). Granting *Full Disk Access* to the terminal
  application avoids prompts and `EPERM`. `sweep` never requests elevated
  privileges and never answers prompts; Ctrl+C abandons blocked reads after ~2 s.
