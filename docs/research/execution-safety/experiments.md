# Reproducing the evidence

[Summary](README.md) · [API analysis](native-contracts.md) · [Admission](admission.md)

Task 7a.D, 2026-12-11. Apple arm64, local APFS, macOS 26.7.3 (25G342),
Darwin 25.6.0, XNU 12377.161.15.701.48, SDK 27.2. Rust 1.100.1
(`20ddd0171`), Cargo 1.100.1 (`3acc79c0c`), Python 3.15.2.
Sweep baseline `ed76d07b2ef1aab261fe421da2df96a64709dd04`.
These are controlled examples on one build. They provide counterexamples
to universal claims. They establish neither population probabilities nor
guarantees on other releases and leave Cargo policy evidence unchanged.

## Reproduction and isolation

Use the pinned Rust toolchain, macOS, Python 3.13+ with assertions and
`sandbox-exec`. Run from a clean checkout with the default Cargo target
directory. Build the test, then give its exact executable to the supervisor.

```sh
test_exe=$(cargo test --locked --test execution_safety --no-run --message-format=json |
  python3 -c 'import json, sys
for line in sys.stdin:
    item = json.loads(line)
    if item.get("target", {}).get("name") == "execution_safety" and item.get("executable"):
        print(item["executable"])')
python3 -I -B tests/execution_lab.py "$test_exe"
```

The [Rust probes](../../../tests/execution_safety.rs) are ignored by default.
The [supervisor](../../../tests/execution_lab.py) makes a new temporary tree
under `/private/tmp`. The host's ordinary temporary location can itself fall
under a registered storage rule. Each Rust test creates its own subdirectory.
The supervisor prepares the synthetic package and holds the locks used for
Cargo contention trials.
Children have a cleared environment with scratch HOME, TMPDIR and CARGO_HOME,
a pinned toolchain, separate process groups and captured pipes. The native
test re-execs itself for registry scenarios. No fixture path comes from a
project argument. Remove nothing outside the temporary tree.

The child sandbox denies by default, allows the runtime, test binary,
toolchain, loader support and required system files, and grants data writes
only in the fixture plus the null device. It allows metadata queries and
process creation. No network, credential-store data or Keychain service
access is granted. Early trials failed at loader startup and then at system
OpenSSL configuration lookup. The final profile imports Apple's loader rules
and permits that single system TLS configuration. Cargo ran offline on a
dependency-free library with no build script. No external cleanup ran.
Failure to apply the profile invalidates the run. Do not substitute a
redirected home alone. The supervisor releases a contended lock on a pipe
event, exit or deadline and waits for the child. No process is suspended or
terminated. A hung kernel call can still delay exit.

The following tables retain the successful run's observations. Fixed
interleavings deliberately place one change in each gap. No timing lottery,
host inventory or real configuration is needed for these probes.

## E1 — Name removal

Each cell is `unlinkat` errno, 0 for success. Each trial has a fresh parent
descriptor and one final name. Directory trials also pass `AT_REMOVEDIR`.
The flag values come from SDK `sys/fcntl.h`. The harness forwards the
bits through rustix 1.1.6. [API limits](native-contracts.md) apply.

| Flags | Closed | Read FD | Write FD | Two links | Final symlink | Open empty directory |
|---|---:|---:|---:|---:|---:|---:|
| None | 0 | 0 | 0 | 0 | 0 | 0 |
| `AT_NODELETEBUSY` 0x4000 | 0 | 16 | 16 | 0 | 0 | 0 |
| `AT_UNIQUE` 0x8000 | 0 | 0 | 0 | 107 | 0 | 0 |
| `AT_SYMLINK_NOFOLLOW_ANY` 0x0800 | 0 | 0 | 0 | 0 | 0 | 0 |
| `AT_RESOLVE_BENEATH` 0x2000 | 0 | 0 | 0 | 0 | 0 | 0 |
| All four 0xe800 | 0 | 16 | 16 | 107 | 0 | 0 |

16 is `EBUSY`, 107 is `ENOTCAPABLE`. The symlink referent and the other
hard-link name survived. No-follow rejected a symlink in an intermediate
component with `ELOOP` (62). The real-directory control succeeded.
Plain removal left an open file descriptor with zero links.

For each read, private copy and shared writable mapping of a 4 KiB file,
the Python child disabled descriptor tracking, closed the initial FD,
checked its own FD table for aliases and touched the mapping. Busy refusal
returned 16 in all three cases. Both writable views remained usable. The
same flag succeeded after each unmap. This does not specify how every VM
reference, unobserved region or other filesystem behaves.

## E2 — A directory can remove an unreviewed child

After observing an empty directory, insert just one ordinary one-byte file,
then remove the directory relative to its parent. Repeat with and without
0xe800. The payload carries no AppleDouble structure.

| New name | Plain directory call | With 0xe800 | Independent check |
|---|---|---|---|
| `late` | `ENOTEMPTY` (66) | 66 | Child remained |
| `._._late` | 66 | 66 | Child remained |
| `._late` | Success | Success | Child disappeared |
| `._open` | Success | Success | Held descriptor now had zero links |
| `._linked` | Success | Success | Other name's link count fell to one |

The observed exception matches the [conditional XNU path](native-contracts.md#directory-removal).
A test that only adds `late` misses it. Filtering out existing `._` names
would still miss arrivals after the last listing. Busy and hard-link
protections applied to the directory call did not carry through to the
implicit child effect. This is an independent blocker for exact membership.

## E3 — Binding, relocation and interruption

- Hold an open file, record its inode, move its name aside and create a
  different closed regular file at the reviewed name. The new inode differs
  while the old descriptor is live. The 0xe800 call succeeded, removing the
  replacement. The original inode survived under the other name and accepted
  another write. No inode recycling was needed.
- Exclusive rename to an occupied directory returned `EEXIST`. Moving the
  unit to an unused sibling succeeded. Recreate the old directory and one
  child name. A retained writable descriptor changed the moved file. A call
  through the old directory descriptor removed a child in the moved tree
  and left the recreated child intact.
- After the first removal, setting Sweep's cancellation token before the
  second call left the second name in place with its changed bytes. An
  independent empty directory was removable. A late ordinary entry stopped
  directory removal with 66. These demonstrate separate effects and a
  cooperative stop point. No crash durability or syscall interruption was
  simulated.

## E4 — Cargo contention

On independent opens of one lock file, the second exclusive try returned
`WouldBlock`. A normal write still succeeded. Renaming the lock and creating
another at the original name allowed a second exclusive lock on a different
inode. The old object stayed contended until unlock.

Next, a real `cargo check` generated both `CACHEDIR.TAG` and
`.rustc_info.json`. After initial check and later build, the supervisor
held one existing debug lock at a time using exclusive nonblocking `flock`.
Each cell records a Cargo `Blocking` event before release. A negative
control had to finish successfully with the debug lock still held.

| Debug lock | check | check --release | build | build --release |
|---|---|---|---|---|
| `.cargo-build-lock` | yes | no | yes | no |
| `.cargo-lock` | yes | no | yes | no |
| `.cargo-artifact-lock` | absent | absent | yes | no |

Immediately after check, 2 of 16 non-directory names reported multiple
links. After the debug and release check trials and initial debug build
the figure was 6 of 43. At both stops every link count equaled the
in-tree count grouped by device, inode and Python's floating-point birth
time. This is a diagnostic on an idle fixture, with less precision than
Sweep's object comparison. A single-link-only rule would exclude this
entire unit even though the fixture showed no external link discrepancy.

Ten invocations with held locks completed, five after a contention event.
The missing file was never manufactured for check. These observations test
conflict with an exclusive holder. The [source](alternatives.md#cargo-locking)
distinguishes shared and exclusive modes. No old toolchain, package cleanup,
multi-target, alternate layout or network filesystem experiment was run.

## E5 — Qualification coverage

Each scenario has its own synthetic home. The native bulk scanner, classifier,
assessor, shared plan, request and Darwin `Live` observer run normally.
An explicitly unavailable process observer isolates filesystem and policy
replay. Neither process requirement succeeded. The controlled baseline has
a fixed Homebrew cache, absent Go and npm files, an empty regular manifest
and tag, and a regular output below `target/debug`. The two personal-file cases
also use a valid library manifest, an empty source file and the standard
cache-tag signature. These are synthetic trees independent of E4. The ordinary-default
control omits the Homebrew override and models an absent system brew file
during discovery without reading it. The live observer still performs its
normal metadata-only check.

| Scenarios | Count | Potential units | All four non-process checks satisfied | Result |
|---|---:|---:|---:|---|
| Home root, project root | 2 | 2 | 2 | Insufficient process evidence |
| Default brew lookup, npmrc, Go env file, both files | 4 | 4 | 0 | Context incomplete |
| Injected tool provenance | 1 | 1 | 0 | Context incomplete |
| Disjoint, covered and duplicate requested roots | 3 | 3 | 0 | Context incomplete |
| Changed environment location | 1 | 1 | 0 | Blocked by policy drift |
| Bare target, registered Codex home containing protected auth marker | 2 | 0 | — | No request |
| Unrelated personal file already present | 1 | 1 | 1 | Indistinguishable from ordinary members to these checks |
| Matching symlink | 1 | 1 | 0 | Special entry |
| Same personal file added after review, new home sibling | 2 | 2 | 0 | Blocked by observed change |

Of 17 deliberate scenarios, 15 reached inspection, three passed identity,
complete observation, boundary and protected-descendant checks together,
and none established all six. Eight had unresolved context without injected
drift or special entries. The late additions made completeness unsatisfied
and the other three checks indeterminate. The tool and environment cases
inject snapshot inputs, never a subprocess probe. All three multiple-root
cases had one potential candidate. A covered root is sufficient to trigger
the current conservative rule. This is a sensitivity study, with no
population sampling and no estimate of developer prevalence.

For process coverage use the retained [Task 7a.1 observations](../cleanup-qualification.md#task-7a1-complete-native-workflow).
No privileged mount, real cross-user access, adversarial workload, power
failure, APFS snapshot manipulation, network storage, filesystem fault
injection or measured physical release is claimed here.
