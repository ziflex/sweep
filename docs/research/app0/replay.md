# Replaying APP.0

Use the [findings](README.md) with the [case tables](results.md).
The native and simulated evidence have different limits.

## Environment

Measured Sweep 0.2.0 at [`7ccfbd88b0349c24b6f77777ed2918d30986b151`](https://github.com/ziflex/sweep/commit/7ccfbd88b0349c24b6f77777ed2918d30986b151)
from a fresh fetch of `origin/main`. Compared with [`717ce07`](https://github.com/ziflex/sweep/commit/717ce07a97401ac7fe2cb6d281abec625fdf27d2),
only `docs/performance.md` and the PERF.8 research directory changed.
The cited storage, execution, classification and configuration contracts
and implementation were unchanged. Both builds used the locked dependencies,
Rust/Cargo 1.100.1 and the existing release profile. The Mac build used
the Git checkout. Linux used a Git archive of that same base and therefore
lacked the embedded Git revision.

| Native fixture host, 2026-12-30 UTC | Filesystem at fixture | Tools |
|---|---|---|
| macOS 26.7.3 (25G342), arm64 | APFS, `df -T apfs` | Python 3.15.3, Apple clang 21.0.0 |
| Ubuntu 26.04.1 LTS, aarch64, Linux 7.0.0-48-generic, glibc 2.43, [dedicated VM](../../linux-vm.md) | Guest ext4, `findmnt -no FSTYPE -T` | Python 3.14.4, GCC 15.2.0 |

Both hosts performed real directory scans, link accounting, permission
checks and metadata reads as ordinary users. Neither ran a discovered
program, a manager, a probe or any removal operation. The inputs are
synthetic. Nothing here qualifies x86-64, another filesystem, real
inventory completeness or a manager integration.

## Offline check

From this research checkout, use Python 3.14 or 3.15 with assertions
enabled. These commands need no machine-specific tools or network.

```sh
set -eu
d=docs/research/app0
fresh=$(mktemp -d)
cp -R "$d" "$fresh/study"
(
  cd "$fresh/study"
  python3 -B tables.py . > ../rebuilt.md
  cmp results.md ../rebuilt.md
  python3 -B controls.py
)
```

The [offline controls](controls.py) redirect one declaration to its
same-name neighbour on each platform and separately corrupt an allocated size. They
also simulate a measured zero, a partially readable bundle and unmeasured
targets. Only scanned regular files can establish a binding.

The following negative control changes one **observed association** in
the scratch copy only. Expect the comparison to reject it specifically.

```sh
(
  cd "$fresh/study"
  python3 -B - <<'PY'
import json
from pathlib import Path
path = Path("macos/cases.jsonl")
rows = list(map(json.loads, path.read_text().splitlines()))
rows[0]["evidence"]["data"]["/home/Library/Caches/Atlas-old"][1] = "org.example.Atlas"
path.write_text("".join(json.dumps(row) + "\n" for row in rows))
PY
  if python3 -B tables.py . > ../wrong.md 2> ../wrong.err; then exit 1; fi
  grep 'association mismatch.*Atlas-old' ../wrong.err
)
```

## Native collection

Use a fresh output directory on the indicated filesystem, a local checkout
with the base commit, cached locked dependencies, the pinned toolchain, a
C compiler and Python. No installation is part of the experiment. Run this
block once per host from the research checkout. On Linux the input checkout
can itself be an archive, in which case transfer the base archive and the
research directory separately and start at the build step.

```sh
set -eu
base=7ccfbd88b0349c24b6f77777ed2918d30986b151
d=docs/research/app0
case $(uname -s) in
  Darwin) host=macos; temp=/private/tmp ;;
  Linux)  host=linux; temp=/var/tmp ;;
  *) exit 1 ;;
esac
work=$(mktemp -d "$temp/app0.XXXXXXXX")
git archive "$base" > "$work/base.tar"
tar -xf "$work/base.tar" -C "$work"
cp -R "$d" "$work/docs/research/"
cd "$work"
cargo build --locked --release --offline
cc -Wall -Wextra -o target/app0-peak docs/research/perf8/peak.c
python3 -B "$d/run.py" "$work/$host"
```

Combine the two new platform output directories under one fresh directory
as `macos/` and `linux/`. Pass that parent to `python3 -B
docs/research/app0/tables.py` from a research checkout. Exact timings, RSS
and filesystem-dependent sizes can vary. The verifier requires the cases,
order, coverage, associations and accounting invariants. Byte-for-byte
table reproduction uses the saved rows above.

## What the harness actually does

1. [Generate](fixtures.py) a fresh private tree for each case, including
   synthetic home, application, data and system roles. Absolute paths in
   the report are **virtual**, relative to that tree. A separate, temporary
   `answers.json` holds expected paths, lengths, file and installation
   identities and data relationships. It is outside every scan root.
   Only the driver checks it after the lookup exits. No machine identity
   values enter the published data.
2. The Atlas, Beacon and renamed primary files are 8,193, 12,289 and
   24,577 bytes. The Mac helper and icon add 313 and 617. Plist sizes
   depend on encoding. Tiles, the hard-linked index, profile, Beacon cache,
   lookalike, shared suite, settings, log and container sample are 5,003,
   137, 10,007, 229, 347, 463, 563, 659 and 769 bytes respectively. They
   are inert padding. `other-writer` changes only the stipulated writer.
   The two histories cannot be distinguished from this evidence.
3. [Run](run.py) the same stock `sweep scan --no-progress --workers 2
   --depth 16 --top 0 --json` with nonempty explicit paths. These are the
   values of `roles` plus a record directory, the Atlas cache, its index
   and the cache again. See `roots` in each first row. The accounting controls
   use separate selections from the same tree. Assert that nothing was
   omitted. The [explicit scan route](../../../src/cli/mod.rs) bypasses
   target discovery. The lookup receives a reduced view of the resulting
   nodes, a handle to the fixture tree, synthetic XDG inputs and any
   prior length observation. It gets no case ID or answer file.
4. [Look up](lookup.py) metadata in an isolated-mode Python child. Only
   measured names can select metadata. Each read starts from the fixture
   descriptor, uses single components, rejects links, checks type and
   length, opens with nonblocking no-follow flags, and compares descriptor
   and leaf stamps around the read. Up to 64 candidates, 16 components
   per path, 1 MiB per record in 64 KiB chunks plus a growth check,
   or at most 11 bytes for an image prefix. Skip a FIFO or link before
   opening the leaf. No configuration, profile, log or preference payload
   is read. The normalized manager file is synthetic metadata.
5. The changed case captures a real length and then writes a shorter
   version **during setup**. The helper observes the discrepancy before
   opening. This exercises stale evidence. Concurrent replacement is untested.
   Oversized is 1,048,577 bytes. The link points outside all roots to
   another generated file. Denial uses mode 000 on owned directories.
   Restoration occurs before a new observation. No edits occur during the
   measurement. The driver restores traversal permission for disposal of
   its own temporary fixtures.
6. For the independent accounting check, walk only the explicit roots
   with `lstat`, retain each path once, compare membership to the full
   view and check logical and allocated bytes at each node. Sum sizes and
   `st_blocks × 512`, including directories. Deduplicate by device and
   inode only within each stable generated tree. Both link
   paths must have the same nonempty scan birth timestamp and link count
   two. Sweep itself uses [birth-aware identity](../../architecture.md#three-identities).
   This check cannot validate inode reuse, aliases, live races or mounts.
   Cache and combined controls call the scanner on exactly those entries.
   They check the accounting rule without exercising a TUI selection.

The child receives a synthetic `HOME`, C locale and UTC, no inherited
application settings or search path. An audit hook checks no-follow
read-only Python opens against the reported path components and rejects
additional enumeration, process starts and sockets during lookup. The
driver uses separate process groups with a 20-second limit per invocation.
This is a check on the helper in controlled fixtures. It cannot observe
all native calls or enforce kernel confinement. Network, credential-store
and write isolation were not all independently established, so these are
[uncontrolled observations](../README.md#experiment-isolation). Use this
harness only with its generated inputs. It lacks production scan identity,
the native configuration walk, adversarial format handling and integrated
cancellation.

## Reading the rows

[Mac cases](macos/cases.jsonl) and [Linux cases](linux/cases.jsonl) each
hold one JSON object per line. `scan` records selected coverage, overlap,
issue counts, link paths and both triples in logical, allocated, unique
order. `scan.measured` retains the underlying scan values for comparison
with the helper. `evidence.payloads` maps paths to logical bytes, allocated bytes
and completeness. `data` prefixes that triple with a role and optional
identifier hint. `refs` maps metadata paths to ID (desktop filename stem on
Linux), display name, format or precedence, and bound path or null.
`reads` gives bytes by file. `opens` includes parent opens. `claims`
retains simulated manager alternatives. `gaps` explains unsupported evidence.
`truth` is the sanitized off-tree association key for the two scored
histories, appended by the driver.

[The verifier](tables.py) compares the observed Atlas decision with
independent case expectations, including every declaration’s source path,
identifier, name, format or precedence and exact target or null.
“One visible” means one path with a matching
declaration, even if another source is inaccessible. “Two paths” includes
a shadowed declaration. “Masked” concerns the launcher. “Unresolved”
withholds identity. “Complete” concerns selected scan coverage only.
Counts include Beacon. The verifier scores paths with no candidate
separately from missed app–path pairs. It does not turn unassigned paths
into negative ownership findings.

## Cost method

[Mac trials](macos/cost.tsv) and [Linux trials](linux/cost.tsv) contain
six alternating pairs per shape after one unreported warm-up. Each pair
uses one unchanged tree and executable. The larger shape adds 30 unrelated
directories with 100 files of 17 bytes each. The driver compares the entire
reduced view, accounting, coverage and root statuses against the warm-up
before accepting timings. Every extra lookup must reproduce the same
facts. All timed scans and lookups reported zero access failures or gaps.

- `scan_ns` measures launcher start through captured JSON on both arms.
  Base stops there for the comparison. Both arms decode for verification.
  Plus adds a helper. `decode_ns` includes reducing the full report,
  `bridge_ns` covers request preparation and response decoding outside
  the helper, `process_ns` includes Python startup, transfer and shutdown,
  and `lookup_ns` is nested inside it, including matching and file reads.
  Full plus is the median of per-run sums of scan, decode, bridge and
  process times. All table columns use medians independently.
- [PERF.8's small launcher](../perf8/peak.c) supplies child peak RSS using
  `wait4`. Convert Linux KiB to bytes. Child peaks are separate, never
  summed. Parent memory, system-wide peak, exact kernel I/O and stock
  scanner syscall counts are unavailable. Read counts are additional
  metadata files consumed by the helper. Zero on base means no helper.
- These warm observations include full JSON output, a research process
  and ordinary host variation. They do not measure a native integrated
  feature, cold caches or the cost of searching an entire system.
