# SCOPE.2 · an opt-in full local scan

> A study for [issue #59](https://github.com/ziflex/sweep/issues/59).
> `sweep` has no `--full` option. The prototype is an example program, and
> nothing here changes the default targets, JSON v1 or what can be deleted.

**Decision: narrow, then ship.** A full scan is worth offering for the
internal disks and the volume that holds the home directory. It should list
every other volume it leaves out, and why. "Everything mounted" is not a
useful or safe meaning for the word *full*. The [conditions](#decision)
below must be met first. The most important one is a full scan of a real Mac,
which this study could not run.

- **Scope works without new scanner code.** The scanner already avoids double
  counting between roots, so a full scan is a list of explicit roots. The
  difficult part is choosing them and showing what is missing.
- **Cost is acceptable on the Linux host.** 2.2 million entries took 2.7 s with
  a warm cache and 15 s with a cold one, and used 270 MiB. A refresh needs
  about twice that memory, because the old result stays in use.
- **Nothing useful appears before the end.** Sweep publishes one result when
  the scan completes. On a slow disk with millions of files, that wait is the
  main cost to the user.

## Proposed scope

| Filesystem | Linux | macOS |
|---|---|---|
| Startup filesystem | `/` | `/`, then the rest of its APFS container: Data, Preboot, VM, Update and any volume you added to it |
| Other internal disks | every visible mount of a disk filesystem (ext4, XFS, Btrfs, FAT and similar) | listed, not scanned |
| Home on its own volume | scanned, even on an external disk | scanned, even on an external disk |
| USB, removable, SD card | listed | listed (everything else below `/Volumes`) |
| Network, or shared by a virtual machine's host | listed, home included | listed, home included |
| Automount point | listed, never triggered | listed, never triggered |
| Disk image, snap, simulator runtime | listed. The file that stores it already counts | listed |
| Second mount of the same files | listed with the path that shows them | listed |
| proc, sysfs, tmpfs, devfs | counted as "no disk storage" | counted as "no disk storage" |
| ZFS, overlay, FUSE and unknown types | listed as not qualified | listed as not qualified |

Every listed volume shows its path. Where an ordinary `sweep scan PATH` can
measure it, the prototype says so. A mount it cannot identify is listed, never
guessed.

**Internal disks differ between the systems.** Linux describes the hardware
behind a mount in sysfs. On macOS the prototype sees only device names and
mount points, so it cannot tell a second internal disk from a USB drive and
leaves both out. Apple's
[internal volume property](https://developer.apple.com/documentation/foundation/urlresourcekey)
could close this gap.

If `/` itself does not qualify, as in a container on an overlay, the
prototype says "This is not a full scan" instead of presenting a partial one.

## Coverage examples

These cases are [tests](../../../tests/full_scope.rs), with synthetic mount
tables that run on both systems.

| Machine | Scans | Leaves out |
|---|---|---|
| Linux laptop: separate `/home` and `/boot/efi`, second disk, USB drive, NFS, snap | `/`, `/boot/efi`, `/home`, `/mnt/data` | USB drive (external), NFS and SSHFS (network), autofs (not triggered), snap (image) |
| Linux with Btrfs: `/` is subvolume `@`, `/home` is `@home`, top level at `/mnt/pool` | all three | a second mount of `@home` (same storage) |
| Linux with a bind mount of a directory that `/home` hides | `/`, `/home` and the bind mount, which is the only way to reach those files | bind mounts of visible directories |
| Linux container | `/workspace`, bind-mounted from the host's disk | `/` (overlay, not qualified), single mounted files. Says it is not a full scan |
| Linux with home on NFS | `/` | home (network) |
| Mac: added volume in the startup container, backup drive, SMB share, simulator runtime | `/`, `/System/Volumes/Data` and its siblings, the added volume | backup drive (external), share (network), runtime and `xarts` (another disk or image) |

## How roots are chosen

[`scope.rs`](../../../examples/full_scan/scope.rs) is pure. It turns a mount
table and a few facts into roots and reasons.
[`native.rs`](../../../examples/full_scan/native.rs) supplies them from
`/proc/self/mountinfo` and read-only sysfs files on Linux, and from the
existing volume list on macOS. It runs no command and needs no elevated access.

**Name roots, don't cross devices.** `--cross-devices` would enter network
shares, backup drives and pseudo-filesystems. With explicit roots every
existing mount check stays on, and a mistake in the plan cannot make the
scanner enter another filesystem.

**Overlaps count once.** The scanner identifies directories by device and
inode. On a Mac, `/` reaches user data through firmlinks such as `/Users`.
The Data root then adds only what no firmlink reaches. Starting with `/`
keeps the familiar paths. `MemFs` tests check this shape, and the Linux one,
at 1, 2 and 8 workers.

**`sweep disk` cannot choose the roots.** Its volume list serves capacity, so
it keeps one mount per filesystem. That drops Btrfs `@home` when the top
level is mounted too, and bind mounts that reveal hidden directories. It also
lists snaps and other loop images.

**Ineligible mounts are not touched.** The mount table alone decides which
mount is visible at a path. Only visible mounts of a disk filesystem are
examined further.

## Gaps a full scan must show

| Gap | What happens now |
|---|---|
| Folders the account cannot read | Counted. Totals become lower bounds. On the test host 26 folders were unreadable. |
| Btrfs subvolumes and snapshots without their own mount | No mount table lists them, and the scanner calls the result complete because it did all it was asked. The prototype compares every boundary it met with its plan and lists the ones it cannot explain. **A shipped option needs the same check.** |
| A volume that disappears | See [below](#disappearing-volumes). |
| Files hidden under a mount point | Not reachable, and not reported. |
| Volumes that are not mounted | Not reported. On a Mac this normally includes Recovery. |
| APFS and Btrfs snapshots, purgeable space | Not measured by any Sweep scan. See [accounting](../../accounting.md). |

Known limits of the disk check on Linux:

- iSCSI, NBD, RBD and DRBD are treated as network disks. Network storage with
  a local driver, as in most cloud machines, looks internal. So does a disk on
  Thunderbolt or eSATA that does not call itself removable.
- Only the first device of a multi-device Btrfs filesystem is examined.
- A local disk mounted below a network share needs a lookup through that
  share, which can block if the server is gone.
- A local partition behind an untriggered systemd automount, sometimes used
  for `/boot`, is left out until something mounts it.

### Disappearing volumes

A disposable ext4 volume held the home directory and was detached
(`umount -l`) at six points of a cold scan, two before the scanner reached it
and four while it was reading it.

- Every run finished and kept the other roots' figures.
- The volume's total became a lower bound with the lost folders counted. It
  never looked like an empty volume.
- The prototype compares the mounts after the scan and marked the volume's
  figures as unreliable every time. The scanner alone cannot tell a detached
  volume from unreadable folders.

A disk that is physically pulled was not tested. `MemFs` covers I/O errors and
a root that vanishes.

## Access prompts

Linux shows none. Folders without permission become gaps.

On macOS, expect what `sweep --home` can already cause: prompts for Desktop,
Documents, Downloads and other apps' data, on the terminal's behalf. Apple
documents separate prompts for
[removable](https://developer.apple.com/documentation/bundleresources/information-property-list/nsremovablevolumesusagedescription)
and [network](https://developer.apple.com/documentation/bundleresources/information-property-list/nsnetworkvolumesusagedescription)
volumes. The plan leaves both out and the scanner stops at their mount
points, so they should not appear unless home is on such a volume. **No prompt
was observed or tested for this study.** Full Disk Access may reduce gaps but
must stay optional. See [access errors and prompts](../../accounting.md#access-errors-and-prompts).

The scope and this notice belong before the scan starts. The plan takes 2 ms.

## Measurements

Linux only. [`measure.py`](measure.py) ran the release build as an ordinary
user and [`trials.tsv`](trials.tsv) holds every run. As in the
[gdu comparison](../../performance.md#sweep-and-gdu), a time counts only if
the scan is correct. Entries and unique bytes had to equal those of an
independent `lstat` walk, repeated at the end to show that nothing had changed.

| | |
|---|---|
| Host | Firecracker microVM, x86-64, 4 vCPUs, 15 GiB, virtual disk |
| System | Ubuntu 24.04, Linux 6.18.44, ext4 |
| Full scope | three ext4 filesystems. The *large* case adds a generated tree of 1.8 million entries |
| Home and default targets | generated trees of 252,781 and 28,086 entries, so the ratio between scopes is not typical of a real machine |

Medians, with the range in parentheses. Five warm and three cold runs.

| Case | Scope | Entries | Warm (s) | Cold (s) | Peak memory (MiB) |
|---|---|---:|---:|---:|---:|
| small | default targets | 28,086 | 0.032 (0.029–0.034) | 0.170 (0.152–0.173) | 8 |
| | `--home` | 252,781 | 0.242 (0.229–0.250) | 1.382 (1.357–1.422) | 34 |
| | **full** | 439,891 | 0.423 (0.413–0.435) | 2.361 (2.339–2.514) | 61 |
| large | default targets | 28,086 | 0.049 (0.045–0.054) | 0.192 (0.167–0.244) | 8 |
| | `--home` | 252,781 | 0.368 (0.365–0.382) | 1.492 (1.433–1.569) | 34 |
| | **full** | 2,237,448 | 2.664 (2.660–2.692) | 15.102 (14.750–15.564) | 270 |

| Full scope | small | large |
|---|---:|---:|
| Plan and preview | 2 ms | 2 ms |
| First useful size | end of the scan | end of the scan |
| Ctrl+C to exit, at 10%, 50% and 75% of the scan | 6, 36, 57 ms | 33, 207, 279 ms |
| Longest wait after Ctrl+C | 63 ms | 307 ms |
| Two scans in a row, the first result still held | 0.81 s | 5.30 s |
| Peak memory of that refresh | 130 MiB | 536 MiB |

- **Memory grows with entries,** at about 127 bytes each in the large case. If
  that rate holds, 10 million entries need about 1.2 GiB, and 2.4 GiB during a
  refresh. That size was not measured.
- **A refresh costs a full scan.** After a deletion, the mandatory refresh
  repeats the whole scope, not only the changed folder.
- **Cancellation slows down with the result,** because the partial result is
  still built and reported. It stayed under a third of a second.

Not measured: a Mac, a spinning or network-backed disk, more than 2.2 million
entries, and the explorer itself, which also labels entries and prepares rows.

## Evidence

| Claim | Status |
|---|---|
| Linux selection on real ext4, bind, stacked, tmpfs and file mounts. Totals equal an independent walk | experimentally-observed: `mounts_full_scope_counts_each_filesystem_once`, which CI runs on x86-64 and arm64 |
| An untriggered automount stays untriggered | the same test. It needs systemd, so only CI covers it |
| Btrfs: mounted subvolumes add up without double counting, unmounted ones are missed | experimentally-observed once, on a loop image with a nested subvolume and a snapshot. Bytes equal an independent walk. No automated test uses real Btrfs |
| sysfs rules for USB, SD, iSCSI, encrypted and RAID disks | tested on a synthetic sysfs tree. Only a virtual disk was available as hardware |
| macOS selection rules and firmlink counting | tested on synthetic volumes and `MemFs` |
| macOS plan on a real system: it starts at `/`, includes `/System/Volumes/Data`, and no two roots are the same directory | experimentally-observed on macOS 26.7.3 (25G342), arm64: `native_plan_is_local_and_distinct` in the macOS CI job. This is a hosted virtual Mac and the test scans nothing. External drives, second disks and added volumes have only synthetic tests |
| macOS scan time, memory, gaps and prompts | not measured |

## Decision

**Narrow, then ship.** Offer `--full` with the scope above. Reject the wider
meanings:

- **Every mount** would wait on servers, wake backup drives and report storage
  that is not on this machine.
- **`/` alone** misses a separate home, other internal disks and the hidden
  part of a Mac's Data volume, without saying so.

Defer the option itself until these conditions are met:

1. A scan of a real Mac's startup disk records time, memory, gaps and the
   prompts that appear.
2. The explorer and the reports show what was left out. A total without it
   would look like the whole machine.
3. Boundaries that no mount explains are reported as gaps.

Follow-ups, none of them filed yet:

| Follow-up | Notes |
|---|---|
| Add `--full` to `sweep`, `explore` and `scan` | A fourth case of `Selection` in [`src/cli/mod.rs`](../../../src/cli/mod.rs), exclusive with `--home` and paths. Move the pure rules to a library module and the native facts to `platform`. Deletion rules stay as they are: a larger scan grants nothing. |
| Show skipped volumes | JSON v1 allows [added fields](../../json-output.md#versioning-and-compatibility-rules). Planned roots already appear in `roots`. |
| Measure a full Mac | Condition 1. Also read the internal volume property and decide on second internal disks. |
| Qualify more filesystems | Real Btrfs in CI first, then ZFS and overlay. |
| Show useful sizes sooner | For slow disks and millions of files. This changes the rule that a scan publishes one finished result, so it needs its own design. |

## Reproduce

Preview the plan on any supported machine. This reads no directory.

```sh
cargo run --release --example full_scan
```

Add `--scan` to scan the planned roots. Repeat the measurements only on a
disposable Linux machine, because `measure.py` needs root to drop the cache.

```sh
cargo build --locked --release --bins --examples
sudo python3 docs/research/full-scan/measure.py --bin DIR --home DIR --uid N --case NAME
```

`--bin` is a directory with copies of `sweep` and `full_scan`. `--home` is a
disposable home outside `/tmp` and `/var/tmp`, which are default targets. The
trees came from [`mkfixture`](../../../examples/mkfixture.rs): `tree 8 4 5` in
`.cache` and `tree 8 5 5` in the home, and `tree 8 6 5` elsewhere for the large
case. The runs used a private mount namespace with an empty `/tmp`, because
the script stops if anything it scans changes.
