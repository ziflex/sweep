# Cleanup qualification (research)

What a future cleanup planner (Task 5) and executor (Tasks 6–7) would have
to establish **against the live system** before proposing or performing
any removal. The original research below predates implementation. Numbered principles
refer to the [earlier contributor guide](https://github.com/ziflex/sweep/blob/288e893a5474d1bf2bf2a7ba1fb52e832f935ae5/AGENTS.md).
The [Task 7a experiments](#task-7a-native-experiments) record the supported subset. The policy layer ([../policy.md](../policy.md))
names these requirements as *preconditions*; this document says how each
could be established and how far the answer can be trusted.

Every technique is classed:

* **reliable**: the answer is authoritative at the moment it is obtained;
* **advisory**: useful evidence that can be wrong (false negatives or
  positives) and must never be the only guard;
* **racy**: correct when obtained, but the state can change before an
  action uses it; it needs revalidation immediately before acting and a
  design that tolerates the change.

Nothing observed by a scan is reliable at execution time. The scan is a
snapshot, so every precondition is at best racy and has to be checked
again, on the same object, right before acting.

## Processes and open resources (macOS)

Preconditions: `application-stopped`, `no-active-session`.

| Technique | What it tells | Class | Notes |
|---|---|---|---|
| `proc_listpids` + `proc_pidpath` (libproc) | Running processes and their executable paths. | racy | Processes start and exit at any time; pids are reused. Only the current user's processes are fully visible without privileges. |
| `proc_pidinfo(PROC_PIDTBSDINFO)` start time | Distinguishes a reused pid from the process seen earlier: compare `(pid, start time)`. | reliable for identity | The pair, not the pid, identifies a process. Audit tokens (`audit_token_t`, with a pid version) are the kernel's own identity for this. |
| `proc_pidinfo(PROC_PIDLISTFDS)` + `proc_pidfdinfo(PROC_PIDFDVNODEPATHINFO)` | Open files of a process, with paths and vnode identity. | racy, partial | Misses memory-mapped files without an open descriptor, files opened after the check, and other users' processes. Paths may be stale after renames; compare `(dev, ino)` instead. |
| `proc_pidinfo(PROC_PIDREGIONPATHINFO)` | Memory-mapped files (SQLite WAL index `-shm`, mapped databases). | racy, partial | Needed in addition to descriptors for databases. |
| `lsof` | The same information, by running a process. | advisory | Slow, needs process execution (AGENTS.md principle 10), output format is not a contract, and it can miss mapped files depending on flags. |
| `flock`/`fcntl` lock probing (`F_GETLK`, non-blocking `flock`) | Whether a tool holds an advisory lock (Codex `thread-writer-locks/*`, `tmp/arg0-*/.lock`, `.tmp/*.lock`). | advisory | Requires opening the lock file (read-only is enough for `F_GETLK`), and only covers tools that lock. An unlocked file says nothing about tools that do not. Probing with `flock` *takes* the lock briefly and can disturb the owner, so prefer `F_GETLK`. |
| Tool records of live sessions (Claude Code `sessions/<pid>.json`, Codex writer locks) | Which sessions the tool believes are running. | advisory | Stale after a crash. Combine with process identity: a record naming `(pid, start time)` of a live process is strong evidence; a dead pid is not proof of absence. |
| `NSRunningApplication` / LaunchServices | Whether an application bundle (Claude Desktop, Codex desktop) is running. | racy | Requires AppKit; only for GUI applications. The helper processes of Electron apps (renderer, GPU, utility) belong to the same application. |
| `launchctl print` / launchd job lists | Agents that will restart a tool (login items, background services). | advisory | A stopped application may be relaunched by an agent or the user at any time. |
| TCC (privacy) limits | Some directories (Mail, Messages, other apps' containers) are not readable without Full Disk Access. | — | A permission failure is "not examined", never "absent" (AGENTS.md principle 4). |

Conclusion: "no process uses this" cannot be *established*. It can only be
made unlikely. A planner should combine the tool's own session records,
process identity `(pid, start time)`, open descriptors and mapped regions,
and lock probes, and treat any positive signal as blocking. The tools' own
mechanisms (`claude purge`, Codex thread delete, `codex plugin uninstall`)
take the tools' own locks; that is evidence of what coordination removal
needs (lifecycle evidence), not something sweep would run: sweep never
delegates cleanup (AGENTS.md principle 19), so a unit whose removal needs a
tool's locks or index updates is `coordinated` until sweep itself can
perform that coordination.

## Git worktrees

Preconditions: `git-worktree-clean`, `repository-ownership-established`,
`no-active-session`, `information-loss-acknowledged`.

Experiment (key `git-docs` for the documented behaviour; observations made
with Git 2.56.1 in a disposable repository created for the purpose):

| Observation | Consequence |
|---|---|
| A linked worktree has a `.git` **file** (`gitdir: <repo>/.git/worktrees/<id>`); the main repository keeps `HEAD`, `index`, `logs`, `refs`, `gitdir`, `commondir` under `.git/worktrees/<id>/`. | The worktree directory is not self-contained: removing it outside Git leaves administrative entries behind (`git worktree list` marks them `prunable`; `git worktree prune` removes them). |
| `git worktree list --porcelain` reports `worktree`, `HEAD`, `branch` or `detached`, `locked <reason>`, `prunable <reason>`. | The machine-readable source for ownership, branch and lock state. |
| `git worktree remove` refuses modified or untracked files. | Necessary, not sufficient. |
| `git worktree remove` **succeeds when the only extra content is ignored files**, and deletes them. | Ignored files (local configuration, `.env`, generated data) are lost silently. Codex's own removal refuses in that case ([codex-storage.md](codex-storage.md#worktrees)); Claude Code documents that ignored files do not count as work. |
| A **clean detached** worktree with a local commit is removed without complaint; afterwards no branch contains the commit, no reflog entry is left, and `git fsck --unreachable` lists it (it disappears at the next garbage collection). | "Clean" is not "nothing to lose". Commits must be reachable from a branch that survives, or pushed. |
| A branch with unpushed commits survives the removal of its worktree. | Removal does not lose those commits, but the branch remains, and its commits are not backed up anywhere else. |
| A locked worktree cannot be removed (`cannot remove a locked working tree`). | The lock is the owner's explicit intent and must be honoured. |

What a planner must establish, all of it racy:

1. **Identity**: the directory is a *linked* worktree of a repository the
   planner can identify. The `.git` file points into
   `<repo>/.git/worktrees/<id>`, whose `gitdir` points back (both
   directions must match). The repository is identified by its common
   directory's `(dev, ino)`, not its path.
2. **Ownership**: the tool that created it (Codex `codex-thread.json` in the
   worktree's Git metadata; Claude Code's `.claude/worktrees/<name>` and
   branch `worktree-<name>`; Claude Desktop's `git-worktrees.json`,
   unverified) and whether its owning thread or session still exists.
3. **State**: no modified, staged, untracked *or ignored* files
   (`git status --porcelain --ignored`); no stash entries referring to it;
   HEAD reachable from a branch that is not removed with it; not `locked`.
4. **No active session** using it as its working directory (process
   current directories via `proc_pidinfo(PROC_PIDVNODEPATHINFO)`; tool
   session records).
5. **Coordination with the repository**: removing the worktree directory
   leaves `<repo>/.git/worktrees/<id>` behind, so a linked worktree is a
   `coordinated` unit (effect `repository-metadata`). `git worktree remove`
   and `prune` are lifecycle evidence of what that coordination involves;
   sweep never runs them. A future native approach would have to update the
   repository's administrative entry itself, after revalidating 1–4.

Running `git` is process execution, and cleanup through it would be
delegation: both are outside `sweep` (AGENTS.md principles 10 and 19).
Reading the Git metadata files directly (for 1–3) is possible but must
then handle every format Git supports (packed refs, reftable, alternate
object stores).

## Filesystem

Preconditions: `live-identity-revalidated`, `no-protected-descendants`,
`complete-observation`.

| Concern | Technique | Class |
|---|---|---|
| The entry is still the scanned object | Compare `(dev, ino, birth time)` (the scan's allocation identity, AGENTS.md principle 8) and kind, from `fstat` on a descriptor opened without following links. | reliable at that instant, then racy |
| Rename or replacement between check and action | Act through descriptors: open the parent with `O_DIRECTORY \| O_NOFOLLOW`, verify it, then `openat`/`unlinkat` relative to that descriptor; never re-resolve a path. | **reduces, does not eliminate** the race: the parent descriptor stays bound to the verified directory, but `unlinkat(parent, name)` still resolves `name` at the moment of the call, so the entry can be replaced between its identity check and the removal (and a directory's contents can change while it is being emptied). Live revalidation immediately before each step remains required, and a mismatch must stop the operation. |
| Symbolic-link substitution | `O_NOFOLLOW` on every component (or `openat` walking one component at a time with `O_NOFOLLOW`); a link where a directory was scanned is a changed object. | reliable with descriptor walks |
| New content since the scan | A recursive action must walk again and revalidate each entry; anything new is unclassified and therefore `unknown`. | racy, needs a policy decision |
| Hard links | Removing one name frees nothing while other links exist (`nlink`), and the other names keep the data. The scan's `unique` bytes and `LinkGroup` say what is shared within the scope; sharing outside the scope is invisible. | advisory for sizing |
| APFS clones | Cloned files share blocks; removing one frees only its unshared blocks. Not observable through `stat`. | advisory |
| APFS snapshots and Time Machine local snapshots | Blocks referenced by a snapshot are not freed until the snapshot is deleted. | advisory |
| Mount points and other filesystems | A removal must not cross into another filesystem. Comparing `dev` with the parent is **not sufficient**: a mount of the same device (bind or nullfs-style mounts, a volume mounted twice) keeps the device id, and APFS volume-group members can share it. Combine the mount status the kernel reports for each directory (`ATTR_DIR_MOUNTSTATUS`, or the mount table for the `fstatat` backend) with the device comparison, and treat either as a boundary. The scan records both (`Node::is_fs_boundary`, `Node::fs_boundaries_below`); the policy never assigns `native` to a unit with a boundary inside (`FilesystemBoundary`). | reliable for what the kernel reports at that instant; a mount made after the check is a live-revalidation concern |
| Active writers | A file being written can be recreated or extended during removal (logs, WAL files). | racy; see processes above |
| SQLite databases | `X`, `X-wal`, `X-shm` (and `X-journal`) are one unit and must never be split. With the database open, removal is unsafe. A database whose rows other data refers to is `coordinated` (effect `application-index`); sweep never uses the tool's mechanism instead. | reliable as a rule |
| Partial removal | A recursive removal can fail halfway (permissions, `EBUSY`, new entries). The result must report what was removed and what remains, never success. | — |
| Moving to Trash | Keeps data recoverable but does not free space until emptied, and Trash on another volume differs. | — |

## Prerequisites for future qualification and execution

[Task 5](../planning.md) implements snapshot planning. The live checks
below apply to future qualification and execution.

1. **Live revalidation**: a descriptor-based walk that re-establishes the
   scanned identity of every entry a plan names, and of every ancestor,
   immediately before acting.
2. **Process and lock inspection**: a supervised, read-only module
   (`platform::darwin`) for process identity, open descriptors, mapped
   regions, current directories and lock probes, returning advisory
   evidence with explicit uncertainty.
3. **Git worktree qualification**: linked-worktree identity, ownership
   records per tool, and state including ignored files and unreachable
   commits, from a complete, read-only metadata reader (never `git`
   execution for cleanup).
4. **Version detection**: filling `policy::ToolContext` (today always
   unknown) with exact releases, pre-release tags included, only with
   `--probe`; until then every version-specific affirmative policy is at
   least `conditional` and `unsupported`.
5. **Live qualification tied to the plan and unit**: evidence of which
   outstanding conditions have been established and how. Snapshot sizing
   stays based on selected allocation observations as documented in
   [accounting.md](../accounting.md#cleanup-planning-estimates).
6. **A reviewed exception to the read-only guard** (AGENTS.md principle 3,
   `clippy.toml`) for exactly one mutating module, with descriptor-relative
   operations only, dry-run by default and explicit confirmation.
   Descriptor-relative operations narrow the window for path
   substitution but do not close it (the final component is still
   resolved by `unlinkat`), so every step revalidates identity and stops
   on a mismatch, and no unit crosses a filesystem boundary.
7. **Native-only**: sweep performs every operation itself, on `native`
   units first; `coordinated` units need sweep's own implementation of the
   coordination (index, configuration or repository metadata updates)
   before they can be planned. Tool mechanisms are lifecycle evidence and
   are never run or recommended in place of sweep's own operation.

## Task 7a native experiments

Observed on macOS 26.7.3 (25G342), Apple arm64, SDK 27.2. The tests construct
disposable Cargo layouts and inspect a controlled child. The process fixture
uses the system PID list only to confirm that the child is listed. It reads
resources for the child alone. Reproduce with `cargo test --test qualification
-- --nocapture` and `cargo test --lib platform::darwin::processes:: -- --nocapture`.

| Interface | Contract and observed result |
|---|---|
| `openat`, `fstatat`, `fstat`, `F_GETPATH` | Component no-follow directory opens and exact spelling checks worked from either snapshot backend. Same-path replacement, renamed directories, symlink substitution, changed marker, changed link count and inaccessible directories produced restrictive outcomes. A controlled change between directory observations was detected. |
| `fgetattrlist(ATTR_DIR_MOUNTSTATUS)`, `getfsstat` | Accept a directory status only if the call succeeds, the output is 28 bytes and the returned directory bitmap contains the requested bit. Ordinary fixture directories returned clear status. Compare fresh mount-point bytes and fsid before/after. Positive same-device and changing mounts were injected. No privileged mount or APFS volume-group change was performed. |
| `proc_listpids`, `PROC_PIDTBSDINFO` | The list returns bytes, including PID slots. The child appeared in the list. Full BSD records returned the child's PID and nonzero start time. A child exited between samples and its pending findings were discarded. Reuse and cross-user denial were injected. |
| `PROC_PIDLISTFDS`, `PROC_PIDFDVNODEINFO` | Check integral array lengths and require a complete vnode FD record (176 bytes). Kernel FREAD/FWRITE bits distinguished held read-only and writable fixtures. A live writable fd matched the selected allocation through a hard link after a rename. |
| `PROC_PIDVNODEPATHINFO` | The cwd vnode matched the selected directory by allocation identity. Embedded path fields are discarded. |
| `PROC_PIDREGIONPATHINFO` | A 96-byte region in a 1272-byte result supplies protection, flags, share mode, address, length and vnode. Advance by checked address plus size. The observed end of iteration yielded EINVAL. With FD closed a read mapping matched. A private writable fixture returned COW (mode 1), flags 0. A shared writable fixture returned private (mode 2), flags 0. Consequently those latter fields alone cannot prove a file writer. Both cases retain blocking use. The affirmative shared-writer combination was not observed on this host. |
| POSIX record locks | A child held a write lock on its own file. Parent `F_GETLK` returned 0, F_WRLCK and that child's PID. This covers a conflicting POSIX record lock only. Opening and closing a descriptor can disturb one's own process-associated locks. The production qualifier performs no lock probes or acquisitions. |

The ARM64 C record sizes were checked against the installed SDK headers.
Buffer saturation, denied calls, short records and missing identities remain
coverage gaps. The fixtures do not establish completeness for another user,
sandbox, OS release or filesystem. Comparing list endpoints misses processes
that start and exit between them. The scoped filesystem walk is not atomic.
[Apple XNU libproc implementation](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/kern/proc_info.c)
and [proc_info records](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/sys/proc_info.h).

## Task 7a.1 complete native workflow

Historical results at `6dfeede`, before the registry change below.
Observed on Apple arm64, macOS 26.7.3. Reproduce with
`cargo test --locked --lib q7a_native_workflow -- --nocapture`.
The test re-executes the test binary with a cleared environment and a
temporary registry home. The usual Darwin temporary directory lies under
a registered system-storage path. Using that location yielded no selectable
units. A disposable directory under `/private/tmp` avoids that classification
without changing any rule. Six Cargo projects in one scan each have a
manifest, a corroborated target directory and a nested output file.

The snapshot uses passive `targets::resolve` with the production environment
and configuration reader. The live observer independently resolves the
registry with metadata-only configuration checks. `GOENV=off` removes the
Go file dependency. A nonempty fixture-local `HOMEBREW_CACHE` determines the
only key served by either brew.env file. The resolver now skips those
shadowed reads. This also avoids a no-follow walk through Darwin's `/etc`
symlink. A present fixture npmrc made live replay uncertain in the negative
control. No tool probe or real home configuration was used.

The bulk scanner, classifier, policy-backed shared plan, selection and
request feed the same native entry point as Review. Every run uses both
`Live` and `Processes`. The first unchanged observation matched identity,
membership, boundary and policy evidence on all six units. There were zero
relevant associations. Writer absence and application stop stayed
indeterminate. The fixture accepts incidental positive use and records it
without retrying. Selection handles and snapshot totals survived every run.

A pipe-gated child held one resource per unit. Five file resources were
accessed through hard links outside the scan. The inventory associated them
by allocation identity. The remaining unit held the working directory.

| Resource | Observed result |
|---|---|
| Writable descriptor | Blocked, writer requirement unsatisfied |
| Read descriptor, cwd and read mapping | Each blocked, writer indeterminate |
| Private writable mapping with FD closed | Copy-on-write use, blocked |
| Shared writable mapping with FD closed | Writable use with unresolved sharing, blocked, writer indeterminate |

The child exited through its control pipe after PID enumeration and before
the first process lookup. The inventory reported loss and published no
association for the exited child. A separate controlled poll cancelled
inventory partway through. Removing a manifest changed policy evidence.
Adding a name, replacing an allocation, changing metadata and denying a
directory read each retained the applicable finding. Permissions were
restored inside the disposable fixture.

[Production inventory timings and coverage](../performance.md#task-7a1-native-inventory)
describe one host and one interval. Denials, lost resources and incomplete
responses limit every negative result. An affirmative shared-writer signal
was unavailable for the shared mapping. Same-device mount transitions,
precise order permutations and PID reuse remain synthetic controls.
The experiment used no privileged mounts or cross-user fixtures.

## LINUX.3 native experiments

Observed on a Linux 6.18 x86-64 virtual machine, ext4 with birth times on a
virtio disk, pinned Rust 1.100.1, debug test binaries. Every case ran as an
unprivileged user created for the run, and again as root where noted.
Fixtures live in fresh temporary directories; the fixture processes are the
test binary re-executed in a child mode. Reproduce with
`cargo test --locked --test linux_processes -- --nocapture`,
`cargo test --locked --lib platform::linux:: -- --nocapture` and the
ignored mount suite (`scripts/linux_mounts.sh`).

| Interface | Contract and observed result |
|---|---|
| `openat2(O_PATH, RESOLVE_NO_SYMLINKS)`, `statx`, `"."` open | Component walks matched anchors; a replaced directory was `Replaced`, a link inserted in the path a kind change, growth beyond the reviewed count `IncompleteWalk`. A child removed between `getdents64` and `statx` changed the directory; a directory removed during enumeration surfaced `ENOENT` and never matched. An unsearchable directory was denied for the unprivileged user. |
| `fstatfs`, `FS_IOC_GETFLAGS` | ext4 directories without `FS_CASEFOLD_FL` confirmed their names. The casefold fixture needs a kernel with Unicode support; this kernel lacked it, so the casefolded case was not observed here and is left to the ignored suite where the fixture can be built. |
| `/proc/self/mountinfo`, `STATX_MNT_ID`, `STATX_ATTR_MOUNT_ROOT` | A loop-mounted ext4 inside a unit was a boundary; the unit's own tree was not. A mount stacked on an ancestor gave a two-ID stack and no change. |
| `/proc/<pid>/stat` | Field 22 after the last `)` gave a nonzero start time for every examined process. A reaped child turned the second read into `ENOENT` through the held directory: lost, nothing published. |
| `fd/<n>` with `statx`, `fdinfo/<n>` | The magic link resolved to the open object with its birth time, also for a file unlinked while open. `fdinfo` reported `flags`, `mnt_id` and `ino` matching the examination; `O_ACCMODE` separated read-only, write-only and read-write descriptors. |
| `cwd`, `root` | The working directory matched the selected directory by allocation identity. |
| `maps` | A shared read-write mapping with its descriptor closed appeared with device and inode only and stayed a weak association; the unit stayed insufficient, not blocked. |
| `/proc/locks` | A shared `flock` on a hard link outside the unit appeared with the holder's PID and was reported as a weak lock association, alongside the read descriptor that held it. |
| Denial | A non-dumpable child of the same user refused `cwd`, `fd` and `maps` (`EACCES`): denied. As the unprivileged user, 92 of 94 listed processes belonged to root and were denied once each; as root, the kernel still refused the records of a few processes. |
| PID namespace, `hidepid` | In a new PID namespace with its own procfs, one process was listed and coverage was partial. A procfs mounted `hidepid=invisible` also made coverage partial. With a new PID namespace but the parent's procfs, the self-check failed and coverage was unavailable. These cases need root to set up and run in CI. |

The native workflow resolved the fixture registry twice (snapshot and live
replay) with equal locations, scanned five Cargo projects, planned, selected
and inspected them through `tui::live::native`. All unchanged units matched
identity, membership, boundary and policy evidence and were insufficient:
writer absence and application stop stayed indeterminate. A fixture child
held a working directory, a read descriptor, a writable descriptor, a shared
mapping and a lock, each through names outside the units; the units were
blocked, blocked, blocked with the writer requirement unsatisfied,
insufficient (weak), and blocked by the read descriptor. Exit during the
inventory, cancellation and drift (removed manifest, added name, replaced
allocation, changed metadata, denied directory) behaved as on macOS. No
unit was established in any run, and the descriptor count returned to its
initial value. The system temporary directory is a registered location, so
the fixture home lives in Cargo's per-target temporary directory.

Limitations: one kernel, one filesystem and one interval. Thread-level
descriptor tables, other PID namespaces' processes and processes hidden by
`hidepid` are not examined; an exited lock holder or a lock taken between
reads is not detected. See [timings](../performance.md#linux-live-qualification).

## Task 7a.R1 registry reconstruction

The [E5 coverage experiments](https://github.com/ziflex/sweep/blob/980ec94902134ff4c0736e792eb406194fb30fad/docs/research/execution-safety/experiments.md#e5--qualification-coverage)
motivated these isolated controls. On local macOS 26.7.3 arm64,
`cargo test --locked --test registry -- --nocapture` ran the bulk
scanner, registry, classifier, policy-backed plan, selection, request and
Darwin filesystem observer in children with cleared environments and
temporary homes. The [measurements](../performance.md#registry-reconstruction)
compare the same seven stable cases against the metadata-only observer.
Supported Go, npm, combined and user Homebrew files and fully shadowed
settings now permit policy correspondence. Process coverage was deliberately
unavailable in this matrix.

A linked npm file matched until the destination changed, even though
both destinations supplied the same answer. Replacing an ordinary file
between passes with the same answers plus an unrelated synthetic token
preserved equivalence without exposing the token. Invalid UTF-8 left
a gap. Independent Go drift still blocked that request. Environment
drift blocked, a simulated historical tool answer stayed unresolved,
duplicate requested roots prevented complete replay and cancellation
preserved selection accounting.

Darwin configuration tests checked the actual `/etc` alias using metadata
only. They routed the registry's system brew path to a disposable alias
with a regular file and verified the XDG user override skipped that read.
No host brew configuration was used. Hooks covered replacement, rebinding,
growth, truncation, observable equal-length edits and cancellation.
These controls have the [ordinary-edit limitations](../targets.md#configuration-read-contract).

`cargo test --locked --lib q7a_native_workflow -- --nocapture` now runs
with supported npm settings and the real process observer. Six known
associations still blocked all six units. Zero matches on the initial
pass and incomplete process coverage established neither writer absence
nor application stop. No registry result authorizes an operation.
