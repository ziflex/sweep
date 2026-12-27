# SCOPE.2 · an opt-in full local scan

> A study for [issue #59](https://github.com/ziflex/sweep/issues/59).
> `sweep` has no `--full` option. The prototype is an example program, and
> nothing here changes the default targets, JSON v1 or what can be deleted.

**The decision to ship is pending.** The study recommends a narrow meaning
for *full*: the internal disks, plus the volume that holds the home directory
where the system can verify its disk. Every other volume is listed with the
reason it was left out. [Four conditions](#before-shipping) are open. Two of
them matter most: the scanner cannot yet confirm that a root is still the
planned filesystem, and nobody has run a full scan on a real Mac.

- **The scanner needs a new check.** It avoids double counting between
  explicit roots, so a list of roots is enough to measure a full scan. But it
  takes paths, and measures whatever a path means when it opens it. The
  prototype notices a replaced volume only afterwards.
- **Cost is acceptable on the Linux host.** 2.2 million entries took 2.8 s with
  a warm cache and 16 s with a cold one, and used 271 MiB. A refresh needs
  about twice that memory, because the old result stays in use.
- **Nothing useful appears before the end.** Sweep publishes one result when
  the scan completes. On a slow disk with millions of files, that wait is the
  main cost to the user.

## Proposed scope

| Filesystem | Linux | macOS |
|---|---|---|
| Startup filesystem | `/` | `/`, then the rest of its APFS container: Data, Preboot, VM, Update and any volume you added to it |
| Other internal disks | every visible mount of a disk filesystem (ext4, XFS, Btrfs, FAT and similar) | listed, not scanned |
| Home on its own disk | scanned if the disk is internal or verified as external | listed, with a warning that home is missing |
| USB, removable, SD card | listed | listed (everything else below `/Volumes`) |
| A disk it cannot identify | listed, even if it holds `/` or home | listed, even if it holds `/` or home |
| Network, or shared by a virtual machine's host | listed, home included | listed, home included |
| Automount point | listed, never triggered | listed, never triggered |
| Disk image, snap, simulator runtime | listed. The file that stores it already counts | listed |
| Second mount of the same files | listed with the path that shows them | listed |
| proc, sysfs, tmpfs, devfs | counted as "no disk storage" | counted as "no disk storage" |
| ZFS, overlay, FUSE and unknown types | listed as not qualified | listed as not qualified |

Every listed volume shows its path. Where an ordinary `sweep scan PATH` can
measure it, the prototype says so. A mount it cannot identify is listed, never
guessed.

**The disk decides first.** Holding home or the running system excuses a disk
from one rule only, that external disks are left out. It never admits a
network disk, an image or a disk that could not be identified. The search for
home obeys the same decision, so it does not enter such a disk either.

**Internal disks differ between the systems.** Linux describes the hardware
behind a mount in sysfs. On macOS the prototype sees only device names and
mount points. It cannot tell a second internal disk, a USB drive and a mounted
disk image apart, so it leaves all of them out, home included. Apple's
[internal volume property](https://developer.apple.com/documentation/foundation/urlresourcekey)
could close this gap.

If `/` itself does not qualify, as in a container on an overlay, the
prototype says "This is not a full scan" instead of presenting a partial one.
It also announces a home that is left out or could not be looked up, and
mounts that could not be examined.

## Coverage examples

These cases are [tests](../../../tests/full_scope.rs), with synthetic mount
tables that run on both systems.

| Machine | Scans | Leaves out |
|---|---|---|
| Linux laptop: separate `/home` and `/boot/efi`, second disk, USB drive, NFS, snap | `/`, `/boot/efi`, `/home`, `/mnt/data` | USB drive (external), NFS and SSHFS (network), autofs (not triggered), snap (image) |
| Linux with Btrfs: `/` is subvolume `@`, `/home` is `@home`, top level at `/mnt/pool` | all three | a second mount of `@home` (same storage) |
| Linux with a bind mount of a directory that `/home` hides | `/`, `/home` and the bind mount, which is the only way to reach those files | bind mounts of visible directories |
| Linux container | `/workspace`, bind-mounted from the host's disk | `/` (overlay, not qualified), single mounted files. Says it is not a full scan |
| Linux with home on NFS | `/` | home (network), with a warning |
| Linux with a directory of `/` bind-mounted at `/home` | `/` and `/home`. The bytes count once, at the path that was read first | |
| Linux with `HOME` on a network block device, a disk image or a disk it cannot identify | `/` | that disk. Nothing on it is looked up, and the plan says that home is not known |
| Linux with `HOME` below an untriggered automount | `/` | the automount, still untriggered. Says that home is not known |
| Mac with `HOME` at `/volumes/remote/u` and a share at `/Volumes/Remote` | `/` and its siblings | the share. Nothing on it is looked up if the volume ignores case |
| Mac: added volume in the startup container, backup drive, SMB share, simulator runtime | `/`, `/System/Volumes/Data` and its siblings, the added volume | share (network), backup drive, runtime and `xarts` (another disk or image) |

## How roots are chosen

[`scope.rs`](../../../examples/full_scan/scope.rs) is pure. It turns a mount
table and a few facts into roots and reasons.
[`native.rs`](../../../examples/full_scan/native.rs) supplies them from
`/proc/self/mountinfo` and read-only sysfs files on Linux, and from the
existing volume list on macOS. It runs no command and needs no elevated access.

**Name roots, don't cross devices.** `--cross-devices` would enter network
shares, backup drives and pseudo-filesystems. With explicit roots every
existing mount check stays on, so the scan does not leave the filesystem it
finds at a root. It does not check that this is the planned filesystem. That
is the [open condition](#before-shipping).

**Overlaps count once.** The scanner identifies directories by device and
inode. On a Mac, `/` reaches user data through firmlinks such as `/Users`.
The Data root then adds only what no firmlink reaches. Starting with `/`
keeps the familiar paths. `MemFs` tests check this shape, and the Linux one,
at 1, 2 and 8 workers.

**`sweep disk` cannot choose the roots.** Its volume list serves capacity, so
it keeps one mount per filesystem. That drops Btrfs `@home` when the top
level is mounted too, and bind mounts that reveal hidden directories. It also
lists snaps and other loop images.

**Excluded mounts are not looked into.** The mount table decides which mount
is visible at a path, and the filesystem type and the disk decide whether it
qualifies. Only a mount that passes both is examined, to tell a directory
from a mounted file and to record which directory it is. If that examination
fails, the plan names the error and the other roots proceed.

**One answer about each disk.** On Linux the
[plan](../../../examples/full_scan/plan.rs) reads the mount table once and
asks about each disk once. The search for home and the choice of roots share
that answer. The next plan starts afresh, because the disk behind a mount can
change. Any gap in the evidence, such as one member of an array that cannot be
read, makes the whole disk unknown.

**Home is found without triggering anything.** Resolving `HOME` the usual way
mounts an automount on its path. The prototype reads the mounts first, then
follows [`home.rs`](../../../examples/full_scan/home.rs) one component and one
link at a time. Before each lookup, `/` included, it asks whether the plan
could go there. If not, the search stops, home gets no exception, and the plan
says where and why.

| Next on the way to home | Linux | macOS |
|---|---|---|
| Automount or server | stops | stops, under any of its names |
| Network block device, disk image, unknown disk or unqualified type | stops | the volume list does not say. A local volume is looked up, and the plan then leaves it out |
| Verified external disk | passes, because home may be on it | cannot be verified, so as above |
| Memory, such as `/run`, where drives are mounted | passes | passes |
| `/` of an unqualified type, as in a container | passes. Every process already uses it | passes |

On Linux the search steps between open `O_PATH` descriptors, which never
trigger a mount. The kernel also refuses to cross into a mount that the table
did not list at that point.

**A Mac path has more than one spelling.** Most volumes find `/Volumes/Remote`
as `/volumes/remote`, and a firmlinked directory also exists below
`/System/Volumes/Data`. [`names.rs`](../../../examples/full_scan/names.rs)
compares each component by the rule of the directory that holds it, for both
firmlink spellings:

- Names that differ only in ASCII case are the same where the volume ignores
  case, and different where it does not.
- If the volume does not state its rule, the search stops with "may be another
  name for". It also stops if one of the names is not plain ASCII and their
  plain letters do not tell them apart. A home next to a share with a similar
  accented name can therefore stay unknown.
- `/.vol` reaches a file by number, whatever volume it is on. The search never
  enters it.

These lookups go by path and hold nothing in place. A mount that appears
between the volume list and a lookup is not noticed on macOS.

## Gaps a full scan must show

| Gap | What happens now |
|---|---|
| Folders the account cannot read | Counted. Totals become lower bounds. On the test host 27 folders were unreadable. |
| Btrfs subvolumes and snapshots without their own mount | No mount table lists them, and the scanner calls the result complete because it did all it was asked. The prototype lists every boundary that neither a mount nor a measured directory explains. **A shipped option needs the same check.** |
| The same subvolume at a second path | Not a gap if the same result lists that directory as read, by the scanner's own device and inode. An unreadable directory or a matching path is not enough. |
| A mount that cannot be examined | Listed with the error. The preview says that what it holds is not known. |
| A volume that disappears or is replaced | Its figures are discarded and there is no total. See [below](#replaced-and-lost-volumes). |
| Files hidden under a mount point | Not reachable, and not reported. |
| Volumes that are not mounted | Not reported. On a Mac this normally includes Recovery. |
| APFS and Btrfs snapshots, purgeable space | Not measured by any Sweep scan. See [accounting](../../accounting.md). |

Known limits of the disk check on Linux:

- iSCSI, NBD, RBD and DRBD are treated as network disks. Network storage with
  a local driver, as in most cloud machines, looks internal. So does a disk on
  Thunderbolt or eSATA that does not call itself removable.
- Only the first device of a multi-device Btrfs filesystem is examined. That
  device is looked up below `/dev` only. A name that leads elsewhere, or none,
  leaves the disk unknown.
- A local disk mounted below a network share needs a lookup through that
  share, which can block if the server is gone.
- A local partition behind an untriggered systemd automount, sometimes used
  for `/boot`, is left out until something mounts it.

### Replaced and lost volumes

A plan describes one moment. The prototype records the device, inode, birth
time and mount of each planned root and checks them for every pass:

- **Before a pass** it plans again. A root that changed or cannot be confirmed
  is withheld, so it is not read at all.
- **After a pass** it plans once more, and compares each directory the scanner
  read with the planned one. That also catches a volume that was swapped in
  and out again.
- **Any difference** discards that root's figures. The program prints no
  total, reports the other roots as "at least", and exits with 1.

**An alias is not a change.** Two planned mounts can show one directory. The
scanner reads it once and calls the other root *covered* or *duplicate*. That
word alone is not accepted. The mount and the directory must be the planned
ones before and after the pass, and the same result must hold that directory
as read. The root then has no figures of its own. The report and the evidence
name the path where its bytes are counted. A root that the scanner did read
separately keeps its figures.

If the directory was not read, for example because it is unreadable, the root
is *uncertain*. Nothing says that it changed, but there is no total and the
exit code is 1. The sum over the other roots counts each directory once,
whatever the order of the roots.

**This is detection, not protection.** Between the check and the scanner's own
lookup a replacement still gets in, and its content is read. A
[test](../../../tests/full_scope/passes.rs) holds that window open: the
scanner alone reports 65,536 foreign bytes in a result it calls complete, and
the prototype rejects them afterwards. The same window exists for an alias.
After the lookup the scanner verifies the device and inode of each directory it
opens. The comparison cannot see a replacement that repeats every recorded
number. Filesystems without birth times, such as FAT, make that more likely.

**Observed on the Linux host.** A volume of 224,694 entries was detached
(`umount -l`) or covered by another volume during 20 cold scans, at 5% to 94%
of the usual duration. It was a bind mount whose source was hidden, because
the plan leaves out loop images.

- All 20 runs discarded the volume and exited with 1. Two undisturbed runs
  exited with 0.
- In 14 runs the scanner had not opened the volume yet. It refused the root and
  counted nothing in it. Five runs lost it while reading, one afterwards.
- Two refreshes were disturbed as well. When the volume went during the second
  pass, the first kept its figures. When it was covered as the first pass
  ended, that pass was rejected and the second withheld the root.

No trial hit the window before the scanner's lookup, which lasts milliseconds.
Only the synthetic test covers it.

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
points, so they should not appear. **No prompt was observed or tested for this
study.** Full Disk Access may reduce gaps but must stay optional. See [access errors and prompts](../../accounting.md#access-errors-and-prompts).

The scope and this notice belong before the scan starts. The plan takes 2 ms.

## Measurements

Linux only. [`measure.py`](measure.py) ran the release build as an ordinary
user and [`trials.tsv`](trials.tsv) holds every run. As in the
[gdu comparison](../../performance.md#sweep-and-gdu), a time counts only if
the scan is correct:

- The roots of each scope were fixed before Sweep first ran. The plan had to
  name exactly the three filesystems of the machine.
- Every scan, and both passes of every refresh, had to match an independent
  `lstat` walk in root outcomes, entries, unique bytes and unreadable folders.
  For the refreshes of this run the harness had a
  [gap](#refreshes-measured-again).
- Every root had to remain the same directory of the same mount around each
  run, and the walk was repeated at the end.

One violation discards the whole run. Both cases passed at the first attempt.
Interrupted runs are measured separately and never count as scans.

| | |
|---|---|
| Host | Firecracker microVM, x86-64, 4 vCPUs, 15 GiB, virtual disk |
| System | Ubuntu 24.04, Linux 6.18.44, ext4 |
| Build | release build and harness of commit `1598770`, run on 2026-12-24 |
| Full scope | three ext4 filesystems. The *large* case adds a generated tree of 1.8 million entries |
| Home and default targets | generated trees of 252,781 and 28,086 entries, so the ratio between scopes is not typical of a real machine |

Medians, with the range in parentheses. Five warm and three cold runs.

| Case | Scope | Entries | Warm (s) | Cold (s) | Peak memory (MiB) |
|---|---|---:|---:|---:|---:|
| small | default targets | 28,086 | 0.035 (0.031–0.035) | 0.194 (0.181–0.206) | 9 |
| | `--home` | 252,781 | 0.223 (0.217–0.239) | 1.514 (1.454–1.628) | 35 |
| | **full** | 447,184 | 0.436 (0.425–0.440) | 2.692 (2.691–2.934) | 63 |
| large | default targets | 28,086 | 0.045 (0.043–0.053) | 0.193 (0.168–0.220) | 9 |
| | `--home` | 252,781 | 0.365 (0.355–0.378) | 1.576 (1.533–1.858) | 34 |
| | **full** | 2,244,743 | 2.752 (2.723–2.819) | 15.954 (15.447–16.389) | 271 |

| Full scope | small | large |
|---|---:|---:|
| Plan and preview | 2 ms | 2 ms |
| First useful size | end of the scan | end of the scan |
| Ctrl+C to exit, at 10%, 50% and 75% of the scan | 6, 42, 66 ms | 43, 229, 325 ms |
| Longest wait after Ctrl+C | 72 ms | 335 ms |
| Two scans in a row, the first result still held | 0.84 s | 5.37 s |
| Peak memory of that refresh | 124 MiB | 546 MiB |

- **Memory grows with entries,** at about 127 bytes each in the large case. If
  that rate holds, 10 million entries need about 1.2 GiB, and 2.4 GiB during a
  refresh. That size was not measured.
- **A refresh costs a full scan.** After a deletion, the mandatory refresh
  repeats the whole scope, not only the changed folder.
- **Cancellation slows down with the result,** because the partial result is
  still built and reported. The longest wait was 0.34 s here, and 0.48 s in the
  second run below.

These rows replace the ones published with `b8b17ca`. That harness took its
expected roots from Sweep's own first scan and never checked a refresh, so its
figures are withdrawn. They remain in the history as old data.

### Refreshes measured again

The harness of `1598770` sorted the records of a refresh by path without
checking that each path appears once. A wrong record followed by a correct one
would have passed. **No wrong figure was found.** But only the rows above were
kept, not the evidence behind them, so for their two refresh lines they cannot
show that each root was reported once. Entries, bytes and unreadable folders of
both passes did match the walk.

The harness now rejects a repeated path in the plan, the first pass and the
second pass, each on its own. The warm runs were repeated with it, on another
virtual machine of the same kind, with the build and harness of `25ca3ff` on
2026-12-24. Scans ran as an ordinary user, and the cache was not dropped, so
there are no new cold runs. Both cases passed at the first attempt.
[`trials-refresh.tsv`](trials-refresh.tsv) holds every run.

| Medians of five warm runs, range in parentheses | small | large |
|---|---:|---:|
| Entries in the full scope | 442,703 | 2,240,261 |
| One full scan | 0.55 s (0.53–0.56) | 3.90 s (3.74–3.97) |
| Two scans in a row, the first result still held | 1.11 s (1.00–1.15) | 7.56 s (7.36–7.77) |
| Peak memory of that refresh | 125 MiB | 532 MiB |

This machine was slower, so compare its refresh with its own scan. Both runs
support the same statements: a refresh takes about twice the time of a scan,
and about twice its memory while the first result is held.

Not measured: a Mac, a spinning or network-backed disk, more than 2.2 million
entries, and the explorer itself, which also labels entries and prepares rows.

## Evidence

**Synthetic tests** run in CI on both systems, without a real disk or mount:

| Claim | Test |
|---|---|
| Linux and macOS selection rules, in either order of the mount table | [`full_scope.rs`](../../../tests/full_scope.rs) |
| A network disk, an image or an unknown disk is left out, even if it holds `/` or home | `linux_disk_decides_before_the_home_and_startup_exception` |
| The search for home looks at nothing below an automount or a server, on either system | [`home.rs`](../../../tests/full_scope/home.rs) |
| On Linux it looks at nothing on a disk that the plan refuses, in a preview and around both passes. Verified external homes are still found | [`guard.rs`](../../../tests/full_scope/guard.rs) |
| On macOS it stops at every spelling of a protected mount, and still reaches a local home next to one | [`spelling.rs`](../../../tests/full_scope/spelling.rs) |
| A replaced, lost or unconfirmed root is noticed, before, during and between passes | [`passes.rs`](../../../tests/full_scope/passes.rs) |
| An interruption in either pass is visible and exits with 130 | the same file |
| A measured alias is no gap, a sibling subvolume is, at 1, 2 and 8 workers | the same file |
| A verified alias counts once, in one scan and in both passes, at 1, 2 and 8 workers. A replaced, lost, swapped or unread one is rejected | [`alias.rs`](../../../tests/full_scope/alias.rs) |
| Firmlinks and bind mounts count once | `MemFs` cases in `full_scope.rs` |
| sysfs rules for USB, SD, iSCSI, NBD, loop, encrypted and RAID disks. An unreadable or unresolved member makes the disk unknown | a synthetic sysfs tree |
| The harness rejects an incorrect run, and a path listed twice in any part of a refresh | [`test_measure.py`](test_measure.py), with stand-in programs, on Linux only |

**Hosted native checks** run in CI on real systems:

| Claim | Status |
|---|---|
| Linux selection on real ext4, bind, stacked, tmpfs and file mounts. Totals equal an independent walk | experimentally-observed on x86-64 and arm64: `mounts_full_scope_counts_each_filesystem_once` |
| The preview and `--print0` leave a systemd automount inactive with `HOME` at it, below it or linked into it | experimentally-observed on x86-64 and arm64: `linux_previews_leave_an_automount_inactive`. The mount table is the same before and after. The lookup that the first prototype made then mounts the point |
| With `HOME` at, below or linked into a mounted disk image, the preview and `--print0` name the image as the place where the search stopped | experimentally-observed on x86-64 and arm64: `linux_previews_do_not_enter_a_disk_image` |
| The real volume list and name rules of a Mac stop the search at an automount under four spellings: both firmlink paths, each in small and in capital letters. Lookups are simulated | experimentally-observed on macOS 26.7.3 (25G342), arm64: `macos_native_names_and_volumes_stop_the_walk`. The runner lists one automount, at `/System/Volumes/Data/home`, no server, and a volume that ignores case |
| macOS plan on a real system: it starts at `/`, includes `/System/Volumes/Data`, and no two roots are the same directory | experimentally-observed on macOS 26.7.3 (25G342), arm64: `native_plan_is_local_and_distinct`. This is a hosted virtual Mac and the test scans nothing |

**Observed once** on the Linux host above, a virtual machine:

| Claim | Status |
|---|---|
| Times, memory and cancellation | experimentally-observed, see [Measurements](#measurements) |
| A real mount that is detached or covered is noticed | experimentally-observed, see [Replaced and lost volumes](#replaced-and-lost-volumes) |
| A real bind mount at `/home` of a directory below `/` counts once, in one scan and in both passes, and exits with 0. The build of the last review withheld the total and exited with 1 | experimentally-observed as an ordinary user in a private mount namespace, on the second virtual machine |
| The search for home makes no system call for a path at or below a mounted disk image. The build of the last review made two | experimentally-observed in a system call trace, on the second virtual machine |
| Btrfs: mounted subvolumes add up without double counting, unmounted ones are missed | experimentally-observed once with the first prototype (`b8b17ca`), on a loop image with a nested subvolume and a snapshot. Bytes equal an independent walk. No automated test uses real Btrfs |

**Pending.** Nothing here was checked on physical hardware:

- a full scan of a real Mac: time, memory, gaps and prompts
- automounts and servers on macOS. The hosted Mac lists its real volumes and
  states its real name rules, but the lookups in that test are simulated. How a
  live automount behaves was not observed
- Linux with real USB, SD, network and multi-device disks

## Decision

**Pending.** The scope above is the proposal. Two wider meanings are rejected:

- **Every mount** would wait on servers, wake backup drives and report storage
  that is not on this machine.
- **`/` alone** misses a separate home, other internal disks and the hidden
  part of a Mac's Data volume, without saying so.

### Before shipping

All of these are open:

1. **The scanner verifies each planned root before it reads it.** See the
   requirement below.
2. A scan of a real Mac's startup disk records time, memory, gaps and the
   prompts that appear.
3. The explorer and the reports show what was left out. A total without it
   would look like the whole machine.
4. Boundaries that neither a mount nor a measured directory explains are
   reported as gaps.

**Requirement for root admission.** Checks around a scan cannot close the
window between them and the scanner's own lookup, however often they run. Each
planned root must therefore carry its expected mount and directory identity
into the scan:

- The scanner, or its provider, opens the root without triggering an
  automount. It compares the mount and the directory **on that open
  descriptor**, and lists entries only through the same descriptor.
- On a mismatch it reads nothing. The root is reported as changed, never as
  empty or missing, and the result is incomplete.
- **If either identity is unavailable, the root is refused** and disclosed the
  same way. There is no fallback to the path. An ordinary `sweep scan PATH`
  remains possible, because it promises nothing about the volume.
- Numbers can be reused after an unmount. The design must hold the planned
  mount open from the plan to the scan, or say which reuse it cannot detect.
- A test replaces the root inside the window and proves that not one foreign
  entry is read. It covers an alias as well as a root of its own.

The interface, the macOS equivalent of a mount ID and the implementation are a
separate task. This study changes nothing in `src/`.

Follow-ups, none of them filed yet:

| Follow-up | Notes |
|---|---|
| Verify planned roots at admission | Condition 1. Extends `resolve_root` and `open_dir` in [`Provider`](../../../src/platform/mod.rs), which today verify a directory against the scanner's own lookup. |
| Add `--full` to `sweep`, `explore` and `scan` | A fourth case of `Selection` in [`src/cli/mod.rs`](../../../src/cli/mod.rs), exclusive with `--home` and paths. Move the pure rules to a library module and the native facts to `platform`. Deletion rules stay as they are: a larger scan grants nothing. |
| Show skipped volumes | JSON v1 allows [added fields](../../json-output.md#versioning-and-compatibility-rules). Planned roots already appear in `roots`. |
| Measure a full Mac | Condition 2. Also read the internal volume property and decide on second internal disks and a home outside the startup disk. |
| Qualify more filesystems | Real Btrfs in CI first, then ZFS and overlay. |
| Show useful sizes sooner | For slow disks and millions of files. This changes the rule that a scan publishes one finished result, so it needs its own design. |

## Reproduce

Preview the plan on any supported machine. This reads no directory.

```sh
cargo run --release --example full_scan
```

Add `--scan` to scan the planned roots, or `--rescan` to scan them twice. Exit
code 1 means that a root changed or something failed, 130 that a pass was
interrupted. `--evidence` prints exact figures as JSON. It exists for this
study and is no part of Sweep's output.

The synthetic tests need no preparation:

```sh
cargo test --locked --test full_scope --example full_scan
python3 docs/research/full-scan/test_measure.py
```

Two cases in `home_walk` are ignored by default, because they run the built
program on the [mount fixtures](../../architecture.md#native-verification).
`linux_previews_do_not_enter_a_disk_image` needs loop devices.
`linux_previews_leave_an_automount_inactive` needs systemd too. Its automount is
at `DIR.auto/home`, beside the fixture's disk image, because the search does not
enter that image. CI runs both on both Linux architectures and fails if either
is skipped.

Repeat the measurements only on a disposable Linux machine, because
`measure.py` needs root to drop the cache.

```sh
cargo build --locked --release --bins --examples
sudo python3 docs/research/full-scan/measure.py --bin DIR --home DIR --uid N --case NAME \
  --root / --root PATH
```

`--warm-only` skips the cold runs and leaves the cache alone. The script still
needs root to run the scans as the account `N`.

Give one `--root` for every filesystem that the full scope should cover on
that machine. Take them from what you mounted, not from the preview. If the
plan differs, nothing is measured.

`--bin` is a directory with copies of `sweep` and `full_scan`. `--home` is a
disposable home outside `/tmp` and `/var/tmp`, which are default targets. The
trees came from [`mkfixture`](../../../examples/mkfixture.rs): `tree 8 4 5` in
`.cache` and `tree 8 5 5` in the home, and `tree 8 6 5` elsewhere for the large
case. The runs used a private mount namespace with an empty `/tmp`, because
the script stops if anything it scans changes.
