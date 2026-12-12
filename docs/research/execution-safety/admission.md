# Admission for one reviewed Cargo unit

[Threat model](threat-model.md) · [Pending decisions](decisions.md) · [Authorization](authorization.md)

**Proposed C, pending D01–D13. No demonstrated admission.**
Change the *question* about activity to what was observed and what could
be missed. Change the purpose test to whether loss of the whole unit
is justified. Keep the effect restricted to the exact reviewed bindings.
Neither change grants permission to remove an unreviewed object.

## Current requirements and proposed treatment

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

Screen before confirmation, again immediately after it for the entire
selection, and before each later unit. Release temporary unit descriptors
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

[Live registry reconstruction](../../../src/platform/darwin/live.rs)
checks presence without opening configuration. [Projection](../../../src/qualify/filesystem.rs)
requires a single original requested root and independent registry
equivalence. It compares even immediate siblings along the lineage.
A stable single home root can work given reproducible context. A narrower
project root reduces sibling exposure but does not remove registry
dependencies. No change to presentation limits can fix either problem.

- [Target resolution](../../../src/targets/config.rs) consults the npm
  user file, applicable Go file and unshadowed Homebrew files. Darwin's
  `/etc` alias can obstruct the metadata-only walk even with no user file.
  A probe-derived location cannot be silently replaced by a default.
  E5 found zero complete replays in four configuration cases and three
  stable multi-root cases. These scenarios cannot estimate failure
  rates in the developer population.
- [Bounded config reads](../../../src/targets/file.rs) already enforce
  regular-file identity, nonblocking open, a byte limit and UTF-8. They
  follow config symlinks intentionally and discovery collapses errors to
  fallback. They do not independently prove unchanged bytes through
  replay. A separate reviewed observer could preserve typed absence,
  rejection and drift, reproduce only applicable keys and compare effective
  locations without retaining secrets. It must address linked configs,
  concurrent in-place changes and privacy before reading any new data.
- A proposed narrower projection must account for every scanner-established
  alias, root status, attachment, opaque ancestor, marker, relevant sibling
  and registered location. Prove equivalence to full classification and
  policy on adversarial *fixtures*, including independently materialized
  roots and incomplete ancestry. Missing proof keeps replay indeterminate.

See the [read-only prerequisites](implementation-plan.md). Neither
configuration support nor multiple-root support fixes artifact provenance.
