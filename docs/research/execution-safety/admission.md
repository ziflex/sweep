# Selecting and qualifying a V1 operation

[Contract](README.md) · [Pending decisions](decisions.md) · [Authorization](authorization.md)

## Eligibility matrix

“Candidate” means worth qualifying under the proposal. **No row enables
execution today.** Apply every relevant row. One veto rejects the whole
request before confirmation. Later discovery stops all remaining effects.

| Reviewed subject or condition | Manual | Intelligent Cargo | Reason and route to wider support |
|---|---|---|---|
| One ordinary regular file, strong identity, one link, no use detected | First candidate | Never a separate unit | The user can value this file without a producer history. A recommendation needs a qualified independent unit and policy. |
| Empty ordinary directory | Hold for D06d and D08b | Only as part of the whole operation, same hold | E2 defeats an empty check. Need an applicable constraint on implicit child effects or a separate acceptance of that loss. |
| Nonempty ordinary directory | Desired under D08c, including its root | Only the complete recognized artifact | Review every name, even hidden entries. Need the empty-directory gate, every member gate, bounded postorder and validated self-changes. |
| Recognized Cargo output or an enclosed member | Exclude from the initial manual scope | Review the potential whole unit only | Prevent a mode switch from bypassing the unit, use or configuration restrictions. Revisit manual treatment only with an independent boundary and consequences review. |
| Closed internal hard-link group | Defer | Blocks execution pending D05c | Need [group closure and every decrement](purpose.md#internal-link-contract). Reject the entire tree up front if the first nonfinal step is unsupported. |
| External, cross-unit, split, unseen, weak or inconsistent links | Reject | Reject | Other names can survive or change. Need complete alias evidence and an independently defined shared operation. Combining selections confers no closure. |
| Symlink, socket, FIFO, device or unknown kind | Reject, including links themselves | Reject whole unit | Referent, endpoint and service effects differ. Require separate kind-specific contracts. Never follow a link. |
| Protected or retained object, ancestor coverage, descendant or attached tree | Veto | Veto | Preserve restrictive policy even with weak labels. Only a separate evidence-backed policy change could alter it. |
| Known coordinated, companion, conflicting, ambiguous, unsupported managed or unresolved artifact | Veto | Veto | User intent cannot supply coordination or resolve policy scope. Require independent qualification of the missing obligations. |
| Incomplete, changing, skipped or excluded member, missing historical ancestry or parent | Reject | Reject | Rescan with all dependencies observed. Never fill a historical hole with a current walk. Independent verified unrelated gaps may remain. |
| Duplicate request or verified alias of one entry | One effect after exact reconciliation | Same | Preserve all spellings as evidence. Conflicting bindings, competing materializations and unresolved alias chains require a fresh unambiguous review. |
| Overlap, multiple independent selections or mixed modes | Reject the batch | Same for execution | Start with one top-level selection. A multi-unit contract needs joint preflight, interference and partial-result tests. Existing multi-unit Review remains available. |
| Selected mount, crossing, unstable or missing volume evidence | Reject | Reject | Include same-device mounts and both alias samples. Require separately qualified topology and capability evidence. No `--cross-devices` exception. |
| Wrong owner, shared writable ancestry, unknown ACL or unsupported storage | Reject | Reject | Require [deployment evidence](native-contracts.md#deployment-envelope) throughout. No privilege, permission or flag changes. |
| Known use, disputed association, failed inventory or impermissible gap | Reject | Reject | Require fresh evidence under the mode's approved predicates. Never dismiss a positive because coverage is partial. |

## Which limits could change?

The [7b.0a selections](race-inventory.md#representative-selections)
separate four questions. Preserve independent vetoes such as known use,
protected context, weak identity or changed membership for the proposed
product. File companions, multiple links, supported storage and directory
effects need new native evidence. Limiting the first trial to one mark
under one parent simplifies investigation. The longer-term selection
limit is undecided. Private storage remains an independent D07
requirement. Intelligent whole-unit purpose and boundaries require
independent manual design before any managed artifact can be included.
A convenient location never cancels an applicable protection.

## Manual review

A storage selection can supply a suggestion for an explicit new review.
Bind the actual entry, never a path, aggregate row, implicit ancestor or
filtered subset. Refuse multiple marks before presentation can suppress
overlap. A directory review must expose the full lossless manifest, counts,
hidden entries and ordinary contents of unknown value. Confirm the whole
tree explicitly. There is no implicit “all future contents” option.

For the first witness use a private ordinary working directory under the
verified user's home. Select a child with its parent scanned. Exclude the
home itself, system or volume roots, managed and synchronized locations.
Verify home against the account independently of environment strings. Require
the relevant context from home through the parent, including applicable
locations, project markers, immediate sibling evidence, aliases and
attachments. Missing protection context blocks even if the file is a
standalone scan root. A narrower scan must demonstrate equivalent coverage
or require a wider scan. Freshly verify system ancestry above that scope.

Use the [ordinary assessor](../../policy.md#resolution) and classifier over
the original and live context. For this initial manual case allow lack of
an artifact assessment **only** for plain unclassified entries without
applicable artifact, enclosing, companion, coordination or protective
constraints. `Reason::Unclassified` with `Boundary::NoPolicy` retains unknown
consequences, an unresolved policy unit and unsupported capability. Its manual scope comes
from the selected namespace entry and complete manifest. Do not convert
that assessment to native. A labelled object with an unknown policy, a
missing input, opaque context or a conflicting observation is a different
case and blocks. Check every member and restrictive context independently.
A file in a registered protected Downloads location fails this test even
when the user selected it. A personal file in an unclassified working
directory can be explicitly chosen, with irreversible loss disclosed.

## Shared evidence

Use one immutable scan and the [three existing identities](../../architecture.md#three-identities).
Add the exact parent and raw component for each effect, including directories.
Require strong `Node::object_id` with birth time, exact stored spelling, kind,
size, allocation, mode, change and modification times, and applicable link
counts. Cross-check `LinkGroup` and weak peers. Missing fields block. Atime
alone can change on inspection. No byte equality or authorship follows.
Preserve [manual selection accounting](../../tui.md#selection-contract)
and the [Cargo estimate limits](../../accounting.md#cleanup-planning-estimates).

Reuse [registry comparison](../../qualification.md#registry-comparison),
[root context](../../qualification.md#root-context-equivalence) and mount
consolidation. Recheck every dependency and compare typed policy evidence.
Retain positive restrictions from all applicable bindings even on failed
replay. A stable enclosing mount may be context. A mount at or inside the
selection never is. The current [projection](../../../src/qualify/filesystem.rs)
starts from a Cargo directory. A file needs the parent's listing and
exact child binding. Prove the manual projection against a full reference
before trusting it. A successful Cargo projection supplies no such proof.

## Deployment checks

For the proposed manual file, apply the [owner and volume checks](native-contracts.md#deployment-envelope)
to the verified home, mutable chain, parent and leaf. Establish the volume
type and identity, mount options, ownership enforcement, available rights,
effective ACLs, flags, native attribute support and required call semantics.
Use passive registry and classification evidence for protected and cloud
locations. Reject a provider or shared-storage indication, a dataless
object, external modification rights, known export or sync activity and
any missing or uninterpretable mandatory input. Never enable extra access.

These observations cannot inventory arbitrary background synchronization
or previously granted access. D07c asks whether to assume a private
workstation with no undisclosed sharing, **after** the checks above. This
is a separate permanent-loss exposure. Without that decision require
independent exclusion. Neither owner consent nor a quiet process screen
can establish it. Apply the stricter comparator to Cargo.

## Activity for manual review

Use the [known-use veto](#exact-c-amendments-for-discussion) for every
selected object, alias and relevant parent resource. Include other Sweep
sessions. Exempt only individually verified inspection references. A
parent's pathname alone shows no use. A known relevant directory handle
or working directory does. A weak hit or a hit lost during PID identity
validation blocks as uncertainty, without attributing it to a new process.

Require two bounded, nonempty process lists bracketing the resource pass,
a check of PID and start time, and attempts at descriptors, working
directories and vnode mappings. Fail on missing or malformed inventory,
saturation, unsupported classes, unexplained gaps, cancellation or no
complete non-Sweep observation of each class. Record failures privately by
class and cause. Never use a coverage percentage, UID or application name
as clearance. Current [aggregate counters](../../../src/qualify/process.rs)
cannot implement this distinction.

Apply the following [D03 distinction](decisions.md#d03) to each gap.

| Observation | Treatment |
|---|---|
| Validated use or a weak, ambiguous or subsequently lost possible hit | Veto known use. Block unresolved association even when other resources are fully observed. |
| No selected hit in the examined resources | Record the interval and its limitations. A denied query or unobserved PID may hide the only relevant user. |
| Independent evidence rules out association for this specific gap | Document how it covers all affected resources, including aliases and inherited handles. Exempt only the proved irrelevant gap under a reviewed rule. |

**D03b sensitivity analysis, manual only.** Separately model tolerating
individually accounted access denials, vanished processes, descriptor
turnover and new PIDs with no observed association. They remain possible
associations. This would accept exposure to hidden clients even if every
class also has a complete non-Sweep sample. Require D02 and D06 answers.
Unexplained gaps, failed D03a conditions and lost positives still block.
[Current data](manual-feasibility.md#activity-evidence) cannot evaluate
the exception. Keep unlocalized gaps blocking.

Repeat before confirmation, after consumption and before each further
effect under the [manual schedule](authorization.md#execution-discipline).
Stop on a new veto or newly affected class or cause. Never poll for a pass.
No manual exception applies to Cargo.

## Intelligent Cargo review

The following **7a.D.1 alternative C** remains a stricter, unapproved
comparator for Cargo. Preserve the current requirements and [purpose
evidence](purpose.md#candidate-rule), including actual target and build
locations, applicable tool release, workspace and profile scope, lifecycle
and continued exclusive use. The [Cargo Book](https://doc.rust-lang.org/cargo/reference/build-cache.html)
allows split layouts. Current passive registry replay does not establish
Cargo invocation history. Unknown configuration, membership or external
effects block. Never infer continuity from a tag or user confirmation.

### Current requirements and proposed treatment

The [policy table](../../../src/policy/table.rs), [planner](../../../src/plan/mod.rs)
and [qualifier](../../../src/qualify/mod.rs) still govern Review. A retains
strict stop and writer exclusion with per-member provenance. C would amend
two activity predicates for `cargo-build-output` only. A positive
contradiction wins over a gap. A mandatory gap blocks the full selection.

| Current check | Present evidence | Proposed C requirement | Hard stop |
|---|---|---|---|
| `application-stopped` | Passive observation cannot establish shutdown | Replace prospectively with `no-relevant-use-observed` below | Positive use, contention, unresolved candidate association |
| `no-active-writer` | Writable FD or established shared writable mapping contradicts. Quiet remains indeterminate. | Replace prospectively with `writer-screen-completed` below | Known writer or unacceptable coverage gap |
| `live-identity-revalidated` | Strong observations over an interval | Rebind every original ancestor, raw name, kind and allocation at preflight and each effect | Weak, stale, moved, changed or unprotected binding |
| `complete-observation` | Exact membership and comparison fields | Complete manifest, controlled self-deltas, exact remainder | Unexpected, missing, ambiguous or unavailable data |
| `no-protected-descendants` | Equivalent policy replay with sufficient context | Reproduce policy, attachments and registry. Separately establish whole-unit purpose | Protected, conflicting or independently meaningful content, unknown applicability |
| `no-filesystem-boundary` | Applicable samples and directory observations | Recheck enclosing volume, mount and transition evidence through use | Crossing, unstable or unresolved storage, even on the same device |

All other applicable requirements still apply. `classification-confirmed`
cannot promote inferred evidence. Release-specific claims require applicable
versions. No change to `POLICY_VERSION`, the five qualification states,
CLI, JSON, policy or plan is made here.

### Mandatory conditions beyond today's report

1. One nonempty selection in a current scan and plan. Every handle resolves
   to one directly observed, recognized, affirmative, native `rust.target`
   whole artifact with local effects. No competing materialization, overlap,
   unresolved attachment or competing cleanup. Include relevant context
   above the scanned anchor in the actual review.
2. Require the [purpose and membership rule](purpose.md#candidate-rule)
   and its [internal-link conditions](purpose.md#internal-link-contract).
   Unknown evidence remains a blocker. Filters, ownership and confirmation
   cannot manufacture origin or exclusive use.
3. Establish [environment restrictions](threat-model.md#operating-assumptions-and-how-to-check-them),
   [effect limits](native-contracts.md#minimum-contract-for-a-direct-operation)
   and resource budgets *before* offering confirmation. A known inability
   to finish a directory or process a group blocks the entire unit before
   the first file. Stop on loss of these conditions.
4. Require the two screens below and [fresh authorization](authorization.md).
   No bypass, escalation, reduced flags, path retries or salvage of a subset.

## Exact C amendments for discussion

These are prospective **Cargo-only** amendments. The manual screen shares
the known-use rules below and has its own pending D03b gap decision.

**No relevant use observed.** Index every selected object including
directories and aliases by strong identity. Include applicable project and
parent bindings in the interference analysis. An actor need not be named
Cargo. Preserve a positive even when other queries fail. A parent's sole
presence as a path prefix is no positive. Distinguish Sweep's own proven
inspection references individually or release them before sampling.

| Finding | Activity decision | Independent risk |
|---|---|---|
| Writable descriptor or proven shared writable mapping | Veto as a writer | In-flight changes, even through another link |
| Read descriptor, read or copy-on-write mapping | Veto as use, writer status unresolved | Broken reader, mapped executable or retained storage |
| Relevant working directory or directory descriptor | Veto as use | Relative access and later child creation |
| Strong object, ambiguous access or writable sharing | Veto as use | Cannot clear write capability |
| Possible selected object with weak identity or unstable positive | Block as unresolved | Misattribution or missed active client |
| Known competing operation or participating lock conflict | Veto even without a matched file | Partial protocol coverage |
| Quiet interval, idle launcher or later process | No positive observed | Hidden handle, new build or cleanup can still race |

**Writer screen completed.** Require fresh, bounded, nonempty process
enumeration bracketing one shared selection pass. Attempt identity,
descriptor, cwd and mapped-vnode queries for every listed process, bind
results to PID and start time and account for changes in both lists.
Record use and coverage separately. Missing inventory, cancellation,
saturation, malformed records, unexamined classes or ambiguous selected
associations fail the screen. Do not turn absence of a detected writer
into proof of no writer. Use the [existing bounds](../../qualification.md#process-coverage).

### Which gaps can be localized?

A match can be localized by allocation, even after a rename. A denied
query supplies no allocation to compare. The [current aggregates](../../../src/qualify/process.rs)
overlap and cannot establish actor relevance, successful resource classes
or independence. The [five 7a.1 intervals](../../performance.md#task-7a1-native-inventory)
were partial, including cancellation. No coverage percentage is defensible.

A path-based shortcut also fails. In published XNU 12377.1.9
[`proc_listpidspath`](https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/libsyscall/wrappers/libproc/libproc.h#L47-L89)
searches a file or volume. The [comparison](https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/libsyscall/wrappers/libproc/proc_listpidspath.c#L132-L152)
uses device and ordinarily inode, without birth time. The
[process loops](https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/libsyscall/wrappers/libproc/proc_listpidspath.c#L614-L670)
retain matches and can fill the buffer. A directory query misses child-only
references. Repeating per member multiplies work without a coherent instant
or a per-process account of failed queries. These findings apply to the
published revision. No new Darwin probe ran.

| D03 option | Treatment of denial, exit, PID turnover or incomplete resources | What could still happen |
|---|---|---|
| Original zero-gap screen | Reject every gap or changed process set | Even a complete pass misses new users. Excludes all five retained intervals. |
| **Proposed narrow C** | Exempt only a specifically accounted gap proved unable to affect this selection, including inherited handles, mappings, aliases and mutable parents. Otherwise block. | A subsequently launched or newly active client may interfere. Require independent purpose and effect controls. |
| Broader C sensitivity test | Permit individually recorded denials and vanished or new PIDs without a known match, still rejecting all global failures above and any lost positive. Require at least one complete non-Sweep observation of each class. | Even all relevant clients could be hidden. A denied same-user writer can replace a file, write unrelated bytes or lose application state. Reject on ordinary Darwin. |

The narrow exception would require affirmative isolation evidence covering
prior handles as well as future access, or a conclusively irrelevant
observation, such as a failed ancillary query after the applicable resource
was independently resolved outside scope with coverage intact. UID,
process name, a different working directory or an apparent exit alone
does not cover inherited resources. No such exemption follows from today's
denial counters. Even granting **all** blind spots in the broader case
cannot repair E2, E3 or the modified file in E6. Busy refusal, a frozen
manifest, no-follow constraints and immediate rechecks reduce exposure
independently but cannot bound the potential loss to build progress.

### Timing and residual risk

For **historical Cargo C only**, U units cost U + 1 inventories on a
completed nonempty run. Screen before confirmation, again immediately
after it for the entire selection, and before each later unit. The
[manual schedule and current Review](native-contracts.md#scaling-the-operation)
have different counts. Release temporary unit descriptors
before rescreening. At every effect revalidate the affected bindings,
remaining membership, applicable coordination and newly available findings.
Compare evidence classes and exact scope, never raw unrelated PID counts.
Any new veto, stale association or worsening applicable uncertainty stops
the selection. Do not spin until the inventory looks quiet.

Cargo, rustc, scripts, IDEs, agents and nonparticipating cleanup utilities
may start in any gap. A cooperating utility can signal contention but
cannot speak for the rest. Under C only missed consumer interruption,
failed builds and lost disposable work could be considered for acceptance,
with independently enforced scope and data protection. No quantified
probability, maximum outage or guarantee of rebuilding follows. If the
remaining exposure includes an unintended object, a valuable edit or a
new child, **reject C**. The proposed amendments are insufficient today.

## Practical replay limits

[7a.R1](../cleanup-qualification.md#task-7ar1-registry-reconstruction)
added independent, passive registry reconstruction for each inspected unit.
[7a.R2 and R2a](../multi-root-qualification.md) support multiple independently
verified roots, including exact incoming attachments at
observed excluded representations. A gap below an exclusion still blocks.
A narrower project root retains registry and immediate sibling dependencies.

- [Registry comparison](../../qualification.md#registry-comparison) checks
  effective locations, provenance and applicable dependencies. Supported
  npm, Go and Homebrew settings can now match. A known change blocks the
  unit. Tool-derived locations and unresolved reads leave gaps even if
  fallback paths agree.
- [Bounded configuration reads](../../targets.md#configuration-read-contract)
  support linked configuration files, including the standard Darwin
  `/etc` arrangement. Each pass verifies its own bindings. Metadata cannot
  establish continuous byte stability.
- [Original E5](experiments.md#e5--qualification-coverage) found zero
  complete replays in four configuration cases and three stable multi-root
  cases. See the [separate rerun](README.md#verification-after-7ar1)
  and [R2 results](README.md#verification-after-7ar2) for revised controls.
  None of these samples estimates population rates.
- A proposed narrower projection must account for every scanner-established
  alias, root status, attachment, opaque ancestor, marker, relevant sibling
  and registered location. Prove equivalence to full classification and
  policy on adversarial *fixtures*, including independently materialized
  roots and incomplete ancestry. Missing proof keeps replay indeterminate.

See the [read-only prerequisites](implementation-plan.md). Neither
configuration support nor multiple-root support fixes artifact provenance.
