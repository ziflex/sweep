# Native live qualification

In the explorer, open Review with `7`, select potential Cargo units, open the summary with `V` and press `L`. An inspection records what Sweep could establish for that selection over a stated interval. Open-file evidence can block a candidate even when its complete directory still matches the scan. A quiet inventory leaves the writer requirement indeterminate.

## Request and result

`qualify::Request::new` resolves every selected handle in the owning plan before I/O. It requires a nonempty selection, potential status, a single observation and the existing Cargo whole-artifact profile. The binding includes the scan and plan identities, caller's selection revision and a distinct process-local request identity. Paths are observation subjects. Each result slot retains its original handle, including on failure, cancellation and supersession. The report has no import, execution or serialization interface.

The inspector starts with the plan’s typed requirements. Each check records its source, state, reason, applicable path, start and elapsed time. The report includes per-unit entry counts and selected process associations, shared process coverage and phase durations. Its wall-clock start and monotonic elapsed times describe an interval. An interval cannot predict how long an observation will hold.

| State | Interpretation |
|---|---|
| Not evaluated | Inspection did not reach this requirement. |
| Observed | The planner can record a descriptive observation. A live check can retain that evidence without strengthening it. |
| Satisfied | The particular requirement held within the documented scope of the observations. |
| Unsatisfied | Evidence contradicts the required condition or the reviewed correspondence. |
| Indeterminate | Coverage, identity strength, context or the native interface leaves the condition unresolved. |

A detected change to the review, a known contradiction, or a strongly associated active resource blocks the candidate. A mount discovered before enumeration contradicts boundary absence and leaves unchecked identities indeterminate. A changed registry alone cannot establish that protected content exists. A weak association, incomplete enumeration or negative process inventory leaves insufficient evidence. A failed inspector, cancellation and supersession have distinct outcomes. All checks would have to be satisfied to report an established unit. Under the current Cargo contract native observation cannot establish every requirement. Original units stay selected. Storage figures belong to the snapshot. A detected change requires a new scan and plan.

## Filesystem and policy evidence

For each unit, walk from the filesystem root with directory-only, read-only, component-relative, no-follow opens. Verify the retained directory identities up to the project and down to each inspected directory. A component above the scanned tree has only a current binding. The first strong observed tree anchor, its observed chain to the project, the reviewed unit, and exact child names establish the comparison scope. An isolated tree without the required project evidence cannot qualify by its basename. Darwin descriptor path spelling checks detect lookup aliases on case-insensitive or normalization-insensitive filesystems. Unconfirmable spelling stays uncertain.

Directory traversal uses device and inode. Namespace comparison of children uses the bound parent and raw stored name. Comparing allocations additionally requires birth time. Hard links retain distinct entries and a shared allocation. Compare kind, logical and allocated size, permission/mode bits, change and modification timestamps, and retained nondirectory link counts. A reported mode of `0000` compares like any other value. Omitted permissions and missing timestamps remain unknown. Atime differences are counted separately because inspection can change atime. Missing required metadata or birth time gives uncertainty. Sweep opens no member file to compare contents. These observations cannot establish byte equality.

Enumerate the complete selected subtree, bracket each enumeration with directory metadata and walk the directories again to check their bindings and change times. A directory listing has room for the reviewed names and one additional name. Growth beyond that bound also establishes a change. Added, missing, replaced, renamed or inaccessible entries never enter the original selection. Symlinks and special nodes receive no-follow metadata inspection only. A matching special node defers policy correspondence. There is no retry to manufacture a stable pass. A file can change after its observation, and changes can occur between a name lookup and the next call.

### Root context equivalence

Qualification is per selected observation. A request can span several
trees. The original plan, selection, membership and release estimate stay
fixed. For each candidate Sweep uses the following evidence.

1. Start with the whole selected directory. Include its project, observed
   ancestors and the immediate entries of each such directory. These
   entries supply typed markers, signatures and sibling evidence. A changed
   sibling can still require a rescan. Listing an ancestor does not establish
   the contents of its other directories.
2. Use the scan's entry points and logical attachments, including aliases.
   Follow incoming anchors and representation parents to their observed
   ancestors. Check both ends of outgoing relationships for competition.
   An exact incoming attachment requires the observed immediate parent
   and its excluded child, strongly identical to the separately observed
   directory. Verify both views, the original exclusion rule, boundary
   evidence and the same relationship in the fresh projection. Preserve
   the placeholder and materialization as distinct nodes.
3. Keep mapped request records, including covered and duplicate records.
   One listing can bind several requests at the same spelling. Independently
   check other resolved spellings before and after traversal. Require strong
   endpoint identity and kind, stable strong parent walks and, for a file,
   the same observed parent and raw entry name. Check alternate unit
   spellings against the applicable mount samples. Never follow a symbolic
   link or infer correspondence from case or Unicode equivalence.
4. Omit an unrelated request only after checking its reviewed relationships,
   possible overlap with the dependency paths and both live samples.
   A separate endpoint must not coincide with a relevant directory, name
   a directory on the walk to the tree, or descend through a selected
   directory. A confirmed absence can also establish separation. Changes
   within such a root need no subtree listing. Inability to bind a possibly
   relevant root leaves uncertainty. A newly competing observation blocks
   correspondence even when the registry is incomplete.
5. Rebuild only from current observations. Replay the ordinary classifier
   and assessor. Compare the unit and inherited providers through strongly
   matched nodes, including inheritance distance, rule order, confidence,
   provenance, policies, roles, contributions, reasons, disposition,
   capability, unit, effects, impacts and preconditions. The advisory
   `SharedAllocations` reason can depend on unique attribution in another
   tree. It is outside this comparison. Link identities, metadata and
   counts remain part of the namespace check.

A missing intermediate ancestor below an exclusion stays missing. A
descriptor walk to an already reviewed tree may detect a conflicting
binding. It cannot supply historical project evidence. Sweep never lists
the gap to infer the missing context. Ambiguous attachments, multiple
incoming relationships to one tree, inconsistent representations and
unverified aliases cannot establish equivalence. Independent materialization
inside the candidate stays restrictive, including with `--cross-devices`.
The selection never grows.

Review distinguishes root context from [registry comparison](#registry-comparison).
It reports included requests, separate and absent observations and attachment
counts. Binding changes, unresolved roots, attachment gaps, competition and
unsupported relationships have separate typed findings. A matched root
context alone establishes no policy requirement. Affirmative absence of
protected descendants requires complete membership, root and registry
correspondence and equivalent policy replay. A known protected descendant,
conflict or drift is retained even when a different check is incomplete.
If a spelling changes binding, replay distinct strongly matched bindings
individually with the canonical classifier and assessor. Each such replay
can establish protection and competition. Only the reviewed projection can
confirm correspondence.
See the [dependency inventory and controls](research/multi-root-qualification.md).

### Registry comparison

Each candidate gets a fresh passive [target resolution](targets.md#path-resolution)
from the current home, registry environment and applicable files. The
observer receives no reviewed answers. It never invokes a tool. Review
shows the result separately from the requirement states.

The CLI and explorer keep their startup observation for scan scope,
rescans and refresh. Exclusion replay uses the original native home prefix
and pattern suffixes. For registry evidence, each candidate gets a new
observation of `HOME` using the same validation rules. The observer never
fills a gap with the session value. Manual Sweep keeps its independent
[account protections](execution.md#hard-protections).

Different absolute homes establish a change. An unset, empty or relative
home on either side makes the comparison incomplete unless an independent
confirmed change takes precedence. Match each retained location with its
own evidence in registry order. Missing home defaults can shift the
positions of other entries without showing that their settings changed.
On Linux, an absolute personal directory equal to the home is disabled.
Losing the home alone cannot show that this setting changed.
Keep prior protective findings when a location is unavailable, even if
the number of entries stays the same.

* **Equivalent** requires the same home, ordered target identities,
  normalized locations, sources, winning variable names, applicable key
  dependencies, selector names and paths, and configuration link positions
  and destinations. A disabled Go file is distinct from a missing file.
  Verified absence and a verified file with no applicable key have the
  same effect for that key. Shadowed inputs and unrelated edits can change.
  A regular file replaced between passes can still establish the same
  settings if each pass verifies its own binding and contents independently.
* **Changed** means a known location or meaningful provenance changed.
  Even a different winning variable yielding the same path counts. This
  blocks the candidate and requires a new scan and plan. A registry
  contradiction alone does not establish a protected descendant.
* **Incomplete** covers missing original evidence, a failed historical
  fallback, tool-derived locations, unresolved environment inputs,
  inaccessible files, unresolved bindings, rejected files or values,
  observed instability and incomplete reads. Equal fallback paths cannot
  fill a gap. Cancellation invalidates applicability. An unstarted check
  remains unobserved.

Compare targets independently. A confirmed change takes precedence over
gaps and the bounded findings retain the other reasons. Replay the
classifier and assessor with confirmed current locations. When locations
are unavailable, retain protective results under the reviewed context as
well. Neither a subset nor reviewed locations can establish a complete
match. Registry equivalence alone establishes no namespace, mount, process
or multi-root requirement. The observation interval is historical. See
[fixture results](research/cleanup-qualification.md#task-7ar1-registry-reconstruction)
and [costs](performance.md#registry-reconstruction).

### Independent observations and consolidation

Sample the mount table at both ends of the filesystem phase. Match the exact
unit or its descendants by raw path components. For example, a mount under
`target-old` has no bearing on `target`. A stable mount above the unit is
ordinary context. An ancestor mount appearing, disappearing or changing fsid
leaves coverage uncertain. Churn elsewhere has no effect. Matching never
adds a path to the walk or to the selection.

For an alternate spelling, use the mount sample from the same round as
its confirmed binding. An alias of the unit or a selected descendant covers
that spelling and paths beneath it. An alias of an ancestor covers the unit's
stored suffix when the reviewed tree establishes that suffix. An ancestor
binding across an attachment can leave the alternate route unresolved.
When a spelling changes binding, each confirmed scope keeps its own
sample. A later binding cannot make an earlier mount applicable. Compare
enclosing mounts when both rounds establish the same scope. A missing
sample or a one-sided scope leaves coverage incomplete. The probes and the
mount tables bracket the inspection and can observe separate instants.

Either sample, a directory mount flag or a parent/child device transition
can disprove boundary absence. This includes same-device mounts, newly
listed children and the final binding check. Keep every positive even if the
walk stops, the mount disappears or another query fails. Satisfying absence
requires two available, nonempty applicable samples, a matching namespace,
clear directory status and stable enclosing mounts. `--cross-devices` gives
no exception. A transient mount can escape both samples.

The qualifier collects observations before evaluating the plan's checks.
For each check an applicable contradiction wins over any number of gaps or
matches. Without a contradiction a gap leaves the check indeterminate.
A check is satisfied only when its own source recorded that its
observation ran to its end: the namespace walk and policy replay for
namespace and policy checks, two readable nonempty mount tables for mount
checks. A source that stopped early without recording a gap reads as
indeterminate (`not examined`), never as a match.
Unreached checks remain unevaluated. A report can retain positive findings
when cancelled or superseded. The outcome still records the interruption.

| Evidence | Contradicted requirement |
|---|---|
| Missing, replaced or different-kind reviewed object | Identity revalidation and complete observation |
| Added entry, changed links, metadata or directory | Complete observation |
| Confirmed mount or device crossing | Filesystem boundary absence |
| Protected content found by the assessor | Absence of protected descendants |
| Changed classification or policy evidence | Classification confirmation where required, plus unit-level drift |

A partial listing retains metadata already obtained. Unseen names cannot
be declared missing. The inspector can continue through independently
verified siblings. It never enters a new or replaced directory, and an
incomplete projection cannot certify policy correspondence. A strong
directory identity still permits a read-only check when a change field is
missing. Both an unavailable field and a confirmed change can be reported.

`Unit::findings` contains one representative per origin and reason variant.
The smallest raw path wins, with errno as a tie-breaker. Counts refer to
observations, including repeated checks of the same entry. Review shows
`count - 1` omitted details. Each origin maps to a check source and its
interval. Boundary checks span the initial through final samples. A check's
primary reason and path summarize the result. Review lists additional
contradictions and source-specific observations below the requirements.
Diagnostic space per unit is bounded by the finite reason and origin sets
and representative path lengths. The temporary projection and allocation
index are released after inspection.

## Process coverage

A single bounded inventory serves every selected unit. The selected allocation index comes from the original units, so a vnode can match after a rename, deletion of a name, or access through a different hard link. Match device, inode and birth time. A match with missing birth time is an unresolved association. Confirm PID and start time before and after each process inspection. Discard its pending associations on exit or reuse.

Each inventory builds one secondary index by device and inode for weak
matches. Linux also uses it to filter descriptor queries and associate
locks. Cancellation during construction discards the partial index and
reports incomplete coverage before any process is inspected.

| Positive association | Effect |
|---|---|
| Writable vnode descriptor or affirmatively shared writable mapping | Writer requirement unsatisfied. |
| Read descriptor, read mapping, copy-on-write mapping, working directory | Known use blocks the candidate. Writer status still indeterminate. |
| Unknown descriptor access or ambiguous writable mapping | Known use blocks. File-write capability remains unresolved. |
| Weak allocation correspondence | Association remains uncertain. |
| No matching resource | Negative only within examined coverage. Both absence of writers and application stop remain indeterminate. |

Passive queries cover listed processes, vnode descriptors, cwd and vnode-backed regions. The kernel may deny queries, suppress resources, reuse an FD or report changing regions. Bounds are 32,768 PID slots, 4,096 FD slots per process and 8,192 regions per process. Saturation, malformed results, a changing PID list and lost processes reduce coverage. Counters describe calls or observations and need not form a partition of the PID list. Only selected associations (up to 64 per unit, reserving a representative of each observed use kind) and coverage counters survive. No process arguments, environment, paths from libproc, memory contents or unrelated identities enter the report. Cargo has no reviewed lock protocol that proves exclusive access.

## Linux

LINUX.3 runs the same request, consolidation and worker with Linux
observers (`platform::linux::live` and `platform::linux::processes`). The
evidence is never stronger than on macOS: process requirements stay at most
indeterminate, so no unit can be established, and the report authorizes
nothing. Linux [manual removal](execution.md) is separate and never reads
this evidence.

### Filesystem evidence on Linux

The walk opens each component with `openat2(parent, name, O_PATH |
O_CLOEXEC, RESOLVE_NO_SYMLINKS)`, admits it like the provider (not autofs,
no `STATX_ATTR_AUTOMOUNT`) and only then opens `"."` read-only as a
directory. Opening a directory by name with `O_DIRECTORY` would trigger an
automount; an automount point on the path is `MountCoverage` and is never
entered. Entries are examined with `statx(AT_SYMLINK_NOFOLLOW |
AT_NO_AUTOMOUNT)` relative to the open directory. A filesystem that does not
report a birth time gives weak identities (`WeakIdentity`), as on Darwin.
So does a birth time reported as zero: live inspection keeps the
conservative rule, unlike [deletion](execution.md#linux), and a selection
below such a directory stays indeterminate
([project status](../README.md#status-and-contributing)).

Linux has no descriptor path spelling query. A stored name is confirmed
when the parent directory cannot fold names:

| Filesystem (`fstatfs` type) | Name confirmation |
|---|---|
| btrfs | Confirmed: names are compared as bytes. |
| ext4, f2fs, tmpfs | Confirmed only when `FS_IOC_GETFLAGS` on the open parent succeeds without `FS_CASEFOLD_FL` (`include/uapi/linux/fs.h`). A casefolded directory is `NamespaceUnconfirmed`. |
| Any other (XFS, whose `ascii-ci` format folds ASCII; network and FUSE filesystems; overlayfs) | `NamespaceUnconfirmed`. |

Mount evidence compares, per mount point, the stack of mount IDs in
`/proc/self/mountinfo` order (`qualify::MountKey`): a stacked mount on an
ancestor is ordinary, a change in the stack between samples is
`MountChanged`. A boundary needs a positive signal: a different
`STATX_MNT_ID`, `STATX_ATTR_MOUNT_ROOT` where the kernel reports that
attribute, or another device. Without a readable signal the boundary is
`MountCoverage`.

### Process coverage on Linux

One bounded pass over `/proc` serves every selected unit. Each process
directory is held as an `O_PATH` descriptor while it is inspected, and its
start time (`stat` field 22) is read before and after; a change or a
vanished process discards its pending associations. Review shows that start
time in the kernel's units, clock ticks after boot (`qualify::process::Start`);
only a pinned process shows a start time.

| Source | Association |
|---|---|
| `fd/<n>` examined with `statx` through the magic link, then `fdinfo/<n>` | Device, inode and birth time of the open object, also for a deleted file. `fdinfo` must name the same inode and mount; its `O_ACCMODE` gives a writable or read descriptor; `O_PATH` and unknown modes are unknown use. A disagreement (a reused number) is incomplete coverage, never an association. |
| `cwd`, `root` | Working directory, process root directory: known use. |
| `maps` | Device and inode without birth time: a weak association whatever the permissions. `map_files` (privileged) is not read. |
| `/proc/locks` | Device and inode of a held lock: a weak, positive-only lock association. The holder PID the kernel reports may be stale or reused and cannot be pinned, so it is shown as not pinned and no start time is read for it; an open file description or remote lock names no process. A missing table adds nothing. |

The bounds are those of Darwin: 32,768 processes, 4,096 descriptors and
8,192 mapping lines per process; every procfs file is read whole within a
size cap and rejected if larger. `EACCES`/`EPERM` count the process as
denied once (the kernel checks access per process), `ESRCH`/`ENOENT` as
lost, bounds, malformed records and a process list that changes during the
pass as incomplete. Coverage is also partial when procfs hides other
users' processes (`hidepid=invisible` or `ptraceable` in the mount's
superblock options) or belongs to a PID namespace other than the initial
one (`ns/pid` inode is not `PROC_PID_INIT_INO`). A procfs that does not
show this process as itself (its own `/proc` descriptor seen through its
PID) is unavailable. Descriptor tables or working directories unshared by
individual threads (`/proc/<pid>/task/*`) are not examined. Nothing reads
`cmdline`, `environ`, memory or `comm`; no command name, link text or procfs
path enters the report.

See the [Linux experiments](research/cleanup-qualification.md#linux3-native-experiments)
and [measurements](performance.md#linux-live-qualification).

## Worker and freshness

The explorer allocates one qualification worker on first request, separate from ordinary queries. It has one waiting request and one latest event. A newer request cancels the previous one and replaces queued work. The UI checks the entire request binding. Selection edits and rescan attempts retire applicability. A failed or cancelled rescan retains the original snapshot selection and labels retained observations historical. A successful replacement clears them. Press `x` to cancel and `Esc` to return to Review. The worker checks cancellation between calls. A blocked syscall can hold its current buffers or descriptor until it returns. Exiting the explorer never waits for it or transfers terminal ownership.

The request holds a weak plan reference. Native calls operate on copied scoped identities and release directory descriptors before returning to orchestration. The traversal needs the currently opened directory and at most one next directory or enumerator descriptor. The scoped arena and allocation index are temporary. Reports retain no filesystem or process descriptors. See [measurements](performance.md#live-qualification) and [Darwin experiments](research/cleanup-qualification.md#task-7a-native-experiments).

## Task 7b decision record — Cargo execution remains open

This historical proposal concerns intelligent Cargo cleanup. The separate
[manual engine](execution.md) cannot consume a qualification report or
initiate an operation from Review.

The [complete native workflow](research/cleanup-qualification.md#task-7a1-complete-native-workflow)
matched all six stable units but left application stop and writer absence
unresolved. Even a known shared mapping exposed ambiguous sharing information.
The maintainer still needs to decide how to establish exclusion and what
residual concurrency risk an execution contract could accept.

1. **At review time** strong anchors, exact names and membership, policy evidence and boundary observations can correspond over an interval. Positive process use can contradict a requirement.
2. **Before an operation** independently reconstruct the selection, obtain explicit authorization for the exact scope, reopen and bind its ancestry, repeat namespace, policy, boundary and coordination checks. Historical reports provide no shortcut.
3. **During recursion** verify the current directory and each parent/name binding, kind, allocation identity, membership and mount evidence immediately before each relevant step. Recheck coordination continuously where its contract requires it.
4. **Descriptor ownership** would move to an executor that keeps the verified root parent and active directory chain live through the corresponding operations. Define depth/resource limits and failure behavior before implementing it.
5. **Drift** must stop the affected operation. Preserve discovered names, mismatches and outstanding work in the outcome. A broader scope needs a new scan, plan and review.
6. **Writers** can start between queries, lose or acquire mappings and be hidden by process visibility. Negative libproc and lock queries cannot guarantee exclusion.
7. **Policy decision** remains with maintainers. Keeping the current writer and application-stop requirements defers execution until a stronger, independently reviewed coordination mechanism can establish them. Changing either requirement needs an explicit policy proposal and review of its consequences.
8. **Residual risk** includes substitution in the final component of a descriptor-relative operation, mutation by another actor, transient mounts, and changes after an inspection. The maintainer must decide what concurrency/coordination guarantees would justify proceeding.
9. **Partial outcomes** must enumerate completed entries, failed or mismatched entries, work never attempted, and uncertainty following interruption. Recovery requires fresh evidence for everything remaining. Snapshot byte estimates cannot certify actual space released.
10. **Read-only guard** would require separate review of a narrowly scoped executor-only exception for specifically audited descriptor-relative mutation. The scanner, qualifier, provider and other modules must retain their current compiler and source guards.

## Regression map

| Scenarios | Evidence |
|---|---|
| Q1–Q3, Q34–Q35 | Request binding, empty/expired/foreign selection, planner selection eligibility, failed checks and unchanged accounting in the portable qualification and planner suites. |
| Q4–Q15, Q20 | Portable changes matrix and APFS fixtures for both scan backends, object/ancestor changes, hard links, marker and enumeration races. |
| Q16–Q19 | Protected registered content through the real classifier and assessor, injected same-device positive/unknown statuses and changing mount tables. Ordinary native directory mount attributes exercised on APFS. |
| Q21–Q27 | Controlled child with FD, cwd, closed-FD mappings and exit, synthetic PID reuse, denial, weak associations and quiet coverage. |
| Q28–Q32, Q36 | Review harness records two different candidate outcomes, historical findings, successful/failed/cancelled rescans, rapid supersession and obsolete results. Four terminal golden files cover progress, results, history and cancellation. |
| Q33, Q37–Q38 | Isolated descriptor census, blocked observer releasing obsolete plan ownership, single-worker supersession, native PTY restoration on exit, compiler and source read-only guards. |
| Fail-closed default | `a_check_is_satisfied_only_after_its_source_completed`: no check of a source is satisfied before that source recorded a completed observation, one source completing does not satisfy another, and an undisturbed inspection still matches. |

Native coverage combines the [original component tests](research/cleanup-qualification.md#task-7a-native-experiments) and [complete workflow](research/cleanup-qualification.md#task-7a1-complete-native-workflow). Privileged mounts and cross-user fixtures remain outside these experiments.

## Linux regression map

Run `cargo test --locked --test linux_processes` as an ordinary user.
Hold resources in re-executed fixture children. Limit whole-system reads to
the [observer's inputs](#process-coverage-on-linux), including process
directory ownership, `stat`, descriptor and mapping identities, `fdinfo` for
reviewed objects and `/proc/locks`. Never inspect command lines, environment,
memory contents or process names. Assert only coverage counters for unrelated
processes. Use the [restricted procfs CI step](../.github/workflows/ci.yml)
on a suitable isolated host for the ignored case. It creates a PID namespace
and, separately, a private mount namespace with `hidepid=invisible`. Both
must report partial coverage. Namespace mounts end with the child processes.

| Cases | Evidence |
|---|---|
| Walk, anchors, drift | `platform::linux::live` tests on `tempfile` fixtures: matched anchors, a replaced directory, a link inserted in the path, growth beyond the reviewed count, missing entries, cancellation and root ancestry; synthetic sources for a child vanishing before its examination and a directory removed during enumeration. These tests, the native cases of `tests/qualification.rs` and the workflow below need a temporary filesystem whose names this observer confirms and that reports birth times (ext4 in CI); elsewhere (XFS, ZFS, overlayfs) they print `skipping:`, and `SWEEP_LIVE_FIXTURES=required`, set in CI, turns such a skip into a failure. |
| Names and mounts | The portable name-confirmation table and mount-key stacks (Miri), boundaries that need a signal, and the ignored mount suite (`scripts/linux_mounts.sh`): a mount inside a unit, a stacked mount on an ancestor and, where the kernel supports it, a casefolded ext4 directory. |
| Process records | Portable procfs parsers (Miri) and the shared inventory algorithm: PID reuse, exit, denial, interruption, weak keys; holders show a start time only when pinned, in their platform's units. |
| Native processes | `tests/linux_processes.rs`: writable and read descriptors, cwd, a deleted open file, a shared mapping (weak only), a lock, exit during inspection, cancellation, the descriptor bound, a non-dumpable process (denied, non-root) and, in CI, a PID namespace and a `hidepid=invisible` procfs (partial). |
| Workflow | `native_workflow_never_establishes_a_unit`: registry replay, five resource kinds on real units, child exit, cancellation and drift; no unit is established and descriptors return to their count. The explorer harness and a pseudoterminal test run `L` on Linux. |

## Task 7a.1 regression map

On `63a8270fcb07ea0251c7d589129b53e67ca64921` the new Q7A-01/02 test returned
`Indeterminate / MountCoverage` after a denied first listing despite identical
positive mount tables. Q7A-08/09 returned `Indeterminate / Added` for identity
when the addition sorted first. The reverse order exposed the replacement.
Both controls now report `Unsatisfied` for the contradicted checks.

| Cases | Reproduction and assertions |
|---|---|
| Q7A-01–07 | Portable mount sequences, failed first listing, raw bytes, ancestors, unrelated changes, same-device flags and device transition on a new entry. |
| Q7A-08–13 | Both name orders, missing metadata, failed sibling with a protected entry, rechecks, partial listing, diagnostic saturation and resource-kind retention. Native bounded enumeration also checks for invented missing names. |
| Q7A-14–15, 25 | Two distinct units and cancellation, one inventory and unchanged totals. The native workflow also compares selected handles and totals on every run. |
| Q7A-16–24 | `q7a_native_workflow` covers direct registry replay, six resource associations, child exit, drift, denial and negative process coverage. |
| Q7A-26 | Review harness and live findings, historical and cancelled screens. |
| Q7A-27–28 | Scanner worker and cross-device matrix, worker replacement and shutdown, native descriptor census, PTY restoration, Clippy and `tests/readonly.rs`. |
