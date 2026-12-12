# Admission for one reviewed Cargo unit

[Threat model](threat-model.md) · [Pending decisions](decisions.md) · [Authorization](authorization.md)

**Current result on ordinary developer storage — unavailable.**
This document proposes tests for a future contract. No value returned by
today's classifier, assessor, planner or qualifier satisfies that contract
by itself. A user cannot override a blocker.

## Current requirements and proposed treatment

The [policy table](../../../src/policy/table.rs) declares the first two
policy checks for `rust.target`. The [planner](../../../src/plan/mod.rs)
carries assessment preconditions and adds four profile checks. The
[qualifier](../../../src/qualify/mod.rs) consolidates evidence for each.
Apply every row to each original candidate. A contradiction dominates a
gap. A gap never becomes a match because another observation succeeded.

| Existing requirement | What supports it now | What defeats or limits it | Proposed execution rule |
|---|---|---|---|
| `application-stopped` | Policy. Passive inspection leaves this indeterminate. | A distributed build ecosystem has no authoritative stopped application. | A requires exclusive quiescence. C would replace this row only for the initial profile as specified below. |
| `live-identity-revalidated` | Policy. Strong corresponding objects, kinds, ancestry and names over a walk. | Changed object contradicts. Weak birth time, lost binding or unobserved comparison leaves a gap. | Mandatory fresh comparison plus continuous protection of the name-to-object relationship. |
| `no-active-writer` | Planner. Writable FD or confirmed writable shared mapping contradicts. | Read use still blocks the unit. No matching resource never establishes absence. | A requires maintained exclusion. C would replace only this profile's added row. |
| `complete-observation` | Planner. Exact complete observed membership and corresponding metadata, including link counts. | Addition, loss, replacement, kind or metadata change contradicts. An incomplete listing cannot establish missing entries. | Mandatory full preflight and comparison against reviewed remainder before each effect. |
| `no-protected-descendants` | Planner. Equivalent classification, assessment and complete applicable evidence, including registry. | A positive protected assessment contradicts. Unreproduced context, special entry or partial observation leaves a gap. | Mandatory. Also require independent evidence that every member is reproducible. |
| `no-filesystem-boundary` | Planner. Two applicable mount samples, clear statuses, corresponding walk and stable enclosing mounts. | One confirmed boundary vetoes, including on the same device. Unavailable evidence remains uncertain. | Mandatory, including coverage during use. No cross-device override. |

Any other assessment precondition also applies. In particular,
`classification-confirmed` cannot turn an inferred label into a selectable
unit. A changed rule can block the unit even without such a row.
Version-specific evidence requires an established applicable release.
Unimplemented, not evaluated, merely observed or indeterminate mandatory
requirements block. Keep today's `POLICY_VERSION`, output and five-state
qualification vocabulary unchanged.

## Four classes of evidence

| Class | Proposed rule |
|---|---|
| Mandatory established | All identity, scope, provenance, ownership, boundary, observation and applicable policy conditions below. Under A also prove stopped use and writer exclusion continuously. Under C establish both proposed observation predicates and independent scope protection. |
| Mandatory veto | Protected or restrictive evidence, known active use of any kind, detected writer, changed membership or identity, policy drift, crossing, competing authority, conflicting effects, disallowed ownership, revoked coordination or cancellation. Do not drop just the failing candidate. |
| Potentially acceptable uncertainty, pending approval | Under C only, an otherwise valid negative activity screen might miss an idle client, a later reader or concurrent use despite the checks. This permits possible build interruption only where independent controls still preserve data and reviewed scope. No estimate of physical release is required for namespace operations. |
| Unacceptable uncertainty | Weak or conflicting identity, unknown purpose or reproduction, alias or authority gaps, incomplete namespace, unclear policy context, unresolved permissions/storage, weak use association, unavailable or materially incomplete screening, uncontained final names or implicit child effects. No confirmation exception. |

### Mandatory conditions beyond today's report

1. A nonempty exact selection in one current scan and plan. Every handle
   still resolves to one directly observed, recognized, affirmative,
   native `rust.target` whole artifact with local effects. No overlapping
   operation, competing materialization or unresolved attachment. Filters
   and display paths have no authority.
2. Bind a complete immutable manifest of all reviewed directory and file
   entries, project evidence and applicable ancestry. Require stored name
   bytes, parent correspondence, kind, strong object identity and all
   required comparison fields. No link traversal, special nodes, skipped
   members, unavailable status or weak identities. Start with single-link
   regular files only. Any multiple link vetoes this draft, even internal
   links. [E4](experiments.md#e4--cargo-contention) shows how much this can
   cost. A later proposal for internal groups must prove all links remain
   inside the unit and model each decrement and change time.
3. Reproduce exact registry provenance and relevant locations, marker kinds,
   effective labels and assessment using the real classifier and assessor.
   Require evidence of dedicated output purpose and regeneration for every
   member, including arbitrary build-script outputs. A sufficient future
   evidence source would have to account for each binding's origin, changes
   since production and reproducible inputs. **No such source is established
   here.** A name allowlist, owner UID, valid cache tag, empty conflict list
   or blanket user assertion cannot do this. See [E5](experiments.md#e5--qualification-coverage).
4. Establish the [ownership and local filesystem restrictions](threat-model.md#operating-assumptions-and-how-to-check-them)
   and the [native boundary evidence](native-contracts.md#filesystem-and-ownership)
   on the actual operation chain. A component above the scanned anchor
   only has a current binding in 7a. Record and review any additional
   required ancestor evidence before confirmation. Reject unresolved
   ancestry rather than treating current lookup as historical correspondence.
5. Establish a mechanism that prevents effects on substitutes, moved
   parents, unseen arrivals and other storage for the duration required.
   Include implicit filesystem effects. [E2 and E3](experiments.md) show
   where the proposed macOS controls fall short. No path retries, retries
   with reduced flags, permission changes or selection expansion.

## Exact C amendments for discussion

These proposed names describe prospective predicates. Do not reinterpret
`Satisfied` on either existing check or change policy for other profiles.

- Replace the `rust.target` application-stop requirement for this execution
  profile with **`no-relevant-use-observed`**. A completed fresh inventory
  of the selected objects, including directories and all observed aliases,
  must have no strong association for any descriptor, cwd or mapping and no
  unresolved candidate association. Include read-only, unknown-access and
  copy-on-write resources. An association with a weak key is a gap, never
  a clean result.
- Replace the profile's writer-absence row with
  **`writer-screen-completed`**. Require a nonempty, unsaturated, stable
  PID inventory at both ends, stable PID/start-time pairs for in-scope
  queries, completed FD, cwd and region observations, no matching write
  capability, no conflicting approved coordination signal, and no lost,
  malformed, denied or truncated relevant queries. No mandatory lock
  acquisition is implied. Retain separate writer evidence even when the
  first predicate already vetoes use.

With current counters require zero reported gaps and successful coverage
of the inventory. **A more permissive D03 option**, only after a separate
observer review, could tolerate a denied query solely when an independent
enforced boundary proves that actor cannot use or modify any selected
object or parent, including through pre-existing handles. Another UID
alone is insufficient. No such proof exists today. Never infer absence
from a percentage or subtract overlapping coverage counters. All five
[retained intervals](../../performance.md#task-7a1-native-inventory) had
partial coverage. Even perfect reporting of available resources cannot
prevent future access.

Screen once before confirmation, again immediately after it across the
selection and before starting each later unit. Keep the independent
containment mechanism in force and check its continued applicability
before each step. Take the screen before acquiring any new unit-local
descriptors. A future design retaining such descriptors across screens
must account exactly for its own references without excluding an entire
process. Changes in applicable findings invalidate the grant. These checks
cannot promise continuous application availability.

A profile-specific amendment would need separate policy, planning and
qualification reviews with explicit versioning and compatibility tests.
A remains in force. C as specified still admits no demonstrated ordinary
unit, even if D11 were approved in isolation.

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
