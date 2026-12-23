# Cleanup policy

This document is the authoritative contract of the policy layer
(`src/policy/`). It says what removing a classified artifact would *cost*,
what one removable *unit* is, what removing it *touches*, whether sweep has
an understood approach of its *own*, and what must be *established first*.
It never says that anything may be removed.

* **Accepted contract**: [Layering](#layering),
  [Native-only cleanup](#native-only-cleanup), [Model](#model),
  [Scan identity](#scan-identity), [Resolution](#resolution),
  [Invariants](#invariants), [Edge cases](#edge-cases),
  [Registry validation](#registry-validation),
  [Policy inventory](#policy-inventory).
* **Research findings**: [research/codex-storage.md](research/codex-storage.md),
  [research/claude-storage.md](research/claude-storage.md),
  [research/cleanup-qualification.md](research/cleanup-qualification.md),
  sources in [research/sources.md](research/sources.md).
* **Planning and qualification**: [Planning boundary](#planning-boundary).

## Layering

| Layer | Question | Module | Status |
|---|---|---|---|
| Measurement | What exists, and how much storage does it occupy? | `scanner`, `storage` | implemented |
| Classification | What is it, and what evidence supports the label? | `classify` | implemented |
| **Cleanup policy** | What are the consequences, units, effects and prerequisites of removal, and does sweep have an approach of its own? | `policy` | **this layer** |
| Planning | Which concrete units could be reviewed? | `plan` | implemented for Cargo build output |
| Qualification | Do live observations establish the requirements for this unit? | [qualify](qualification.md) | read-only inspection of selected Cargo units |
| Cargo execution | Revalidate, authorize, execute, report. | — | future work |

The [manual executor](execution.md) is a separate consumer of the scan.
Manual protection rules do not change any disposition, capability, evidence
threshold or live requirement in this policy.

Each layer consumes the previous one and never reaches back:

* `classify` never imports `policy` (checked by `tests/readonly.rs`).
  Classification labels say what an entry *is*; a `cache` kind is not a
  cleanup claim. The same test holds `src/classify` to the purity rules
  below. Its reviewed exceptions are the resolved registry as plain data,
  the registry's static identifiers, the byte view of a name and one
  constant rule table that is built once.
* `policy` reads the immutable `ScanResult`, the `Classification` index and
  its own static table. It performs no filesystem access, starts no process
  or thread, reads no file contents and mutates nothing. `#![forbid(unsafe_code)]`,
  and `tests/readonly.rs` rejects `std::fs`, `std::process`, `std::os`,
  `std::thread`, `std::env`, process spawning, locks and lazily initialized
  globals in `src/policy`.
* `sweep plan` uses the library to describe cleanup units, their effects and
  outstanding requirements in text and JSON.
* Execution must not infer authorization from classification or policy.
  Nothing in an assessment is a permission.

## Native-only cleanup

Sweep owns every cleanup operation. It never
delegates cleanup to an external tool, command or application, directly or
indirectly: not `claude purge`, `codex plugin uninstall`, `git worktree
remove` or `prune`, `cargo clean`, `npm cache clean`, nor an application's
own delete action.

What a tool does by itself is **lifecycle evidence**: research about the
artifact (which effects the tool's own removal has, how it retains or
recreates data). It is recorded on the policy (`Policy::lifecycle`), has no
method and no execution surface, and never appears in an assessment
(`tests/readonly.rs`, `lifecycle_evidence_has_no_execution_surface`). A tool
mechanism is never a reason to consider removal, and never a substitute for
sweep's own qualification: when a tool's own removal edits shared history or
configuration, that is evidence that removing the unit has effects outside
it.

## Model

A **policy** (`policy::Policy`) is declarative Rust data:

| Field | Meaning |
|---|---|
| `id` | Stable identifier (listed in the [inventory](#policy-inventory)). |
| `rules` | Classification rule ids it applies to. **Policies bind to rule ids, never to a kind.** Each rule has at most one policy; most have none. |
| `disposition` | The assessment of the artifact family (below). Never `unknown`. |
| `capability` | Whether sweep has an understood approach of its own (below). Independent of the disposition. |
| `unit` | How the artifact decomposes into independently removable units (below). |
| `effects` | What removing one unit touches (below). |
| `impacts` | Potential consequences of removal (several). |
| `preconditions` | What must be established, against the live system, before a planner may even propose an operation. |
| `evidence` | Keys into [research/sources.md](research/sources.md), each with its status, the claims it establishes, the tool family it speaks about and the releases it applies to. |
| `lifecycle` | What the tool does by itself (research evidence only; [above](#native-only-cleanup)). |
| `covers` | Rules of nested entries whose consequences the policy already states (a linked worktree's gitfile and project structure). Validated; only a collection of qualified members covers, and never protected content. |
| `explanation` | Human-readable consequences. |

Four questions are kept apart, and none of them is the fifth,
*authorization*, which no layer in this version answers:

| Question | Field | Example |
|---|---|---|
| What kind of data is it with respect to removal? | `disposition` | `regenerable` |
| What is one independently removable unit? | `unit` | the whole `target` directory |
| What does removing it touch? | `effects` | the unit's contents only |
| Does sweep have an understood approach of its own? | `capability` | `native` |

### Disposition

Ordered by restrictiveness (`Disposition::restrictiveness`, explicit):

| Disposition | Meaning |
|---|---|
| `protected` | Sensitive, authoritative or potentially irreplaceable. |
| `retain` | Expected to be preserved during normal cleanup. |
| `unknown` | Insufficient evidence to assess removal. |
| `conditional` | Removal requires additional qualification (the preconditions). |
| `regenerable` | Reproducible under established conditions. |

`regenerable` and `conditional` are *affirmative*: they describe how
removal could be considered, always with preconditions. `protected` and
`retain` are *restrictive*. None of them is a permission. `unknown` sits
between the restrictive and the affirmative dispositions, so that combining
a qualified policy with an unqualified label can never yield anything
affirmative. The former `tool-managed` disposition is gone: who would
execute an operation is not a property of the data.

### Capability

| Capability | Meaning |
|---|---|
| `native` | Removal can be expressed as sweep-controlled filesystem operations on a qualified, independently removable unit whose effects stay inside the unit and its companion files. |
| `coordinated` | Removal also requires coordinating application- or repository-specific state outside the unit (an index, a configuration entry, repository metadata, a live session). Sweep would have to understand and perform that coordination itself; it never delegates it. |
| `unsupported` | No sufficiently qualified approach exists. |

`native` describes capability. Policy never grants permission and has no
execution interface. A regenerable artifact can be
`unsupported` (Codex caches: regeneration is established, the removal scope
is not), and a `retain` artifact can be `coordinated` (the Codex state
database). Combination only ever lowers capability.

### Units

`UnitModel`, per policy:

| Model | Unit | Example |
|---|---|---|
| `whole` | The described entry; nothing inside it is removable on its own. | `rust.target` |
| `members` (`regular-file`) | Each regular file directly inside the collection whose name has the researched format (`Names`). Anything else directly inside (a symbolic link, a directory, a file of another name) is not a member. | Codex shell snapshots (`<uuid>.<ns>.sh`) |
| `members` (`directory`) | Each directory directly inside whose name has the researched format. | Claude Code checkpoints (`file-history/<session>`; names not established) |
| `members` (`linked-worktree`) | Each directory inside the collection whose `.git` is a *regular file* carrying an observed, unambiguous `git.repository` label (the outermost one). Hash buckets are not members. | Codex `worktrees/<bucket>/<repo>`, Claude `.claude/worktrees/<name>` |
| `with-companions` | The described file and its siblings named by appending the suffixes. | SQLite `X`, `X-wal`, `X-shm`, `X-journal` |
| `unresolved` | The research does not establish the boundaries. | transcripts, session runtime |

**Membership has three levels**, and a member of a collection satisfies
all three:

| Level | Meaning | Established by | Failure |
|---|---|---|---|
| Structural | The entry has the expected kind, metadata and position (a regular file or directory directly inside; for worktrees, the outermost directory with a typed gitfile). | The scan's typed metadata. | `NotAMember` |
| Artifact | The entry belongs to the tool's artifact family. | `Names::Format`: declarative tokens (`Lit`, `Uuid`, `Digits`, `OneOf`) matched on the stored name bytes, stated by the evidence key `basis` (a `layout` claim of the policy's own evidence for the rule's family); for linked worktrees, the observed, unambiguous `git.repository` label of the gitfile. `Names::Unestablished` when the research names nothing. | `UnrecognizedMember` (a name of another format), `MembershipUnestablished` (no format researched) |
| Qualified cleanup | The membership holds for the established release. | The format's `basis` item qualifies jointly (*Evidence*), in addition to the removal scope. | `MembershipUnqualified` (reason; capability `unsupported`) |

An extension, a position in a directory or a naming convention alone never
establishes membership unless research states that format. Matching never
reads file contents or touches the filesystem. A collection resolves
(`collection`) only when every entry passes the first two levels, so it
never takes in an entry that nothing establishes to be the tool's; a known
member next to unknown entries stays individually assessable. The
collection's native capability uses the same joint membership-format
qualification as each member for the established release. Unknown, weak or
release-mismatched evidence leaves it `unsupported`, and conflicting direct
member classification leaves its unit unresolved. Known members remain
independently assessable; selecting the collection selects none of them.
The registry rejects a native collection whose names are `Unestablished`
(`NativeUnestablishedMembership`) or rest on evidence that can never
qualify (`NativeUnqualifiedMembership`), and a `basis` that is not one of
the policy's own layout items (`MembershipBasisMissing`).

An assessment resolves the unit of one entry (`CleanupUnit`): `file`,
`subtree` (a member), `artifact` (a whole), `with-companions` (with the
companion count), `collection` (with the member count; every entry belongs
to a member and the subtree is fully observed; a collection's capability
applies member by member, the collection directory itself is not a unit),
or `unresolved` with a typed `Boundary`:

| Boundary | When |
|---|---|
| `NoPolicy` | No policy states a unit. |
| `ModelUnresolved` | The policy's model is `unresolved`. |
| `WithinUnit { unit }` | The entry lies inside a unit (an artifact, a member, or the database of a companion file). **Selecting a descendant never selects its enclosing unit.** |
| `NotAMember { collection }` | The entry is, or lies in, something inside a collection that is not a member structurally (a symbolic link among log files, a hash bucket, a repository with a `.git` directory, an entry without metadata). |
| `UnrecognizedMember { collection }` | The entry has a member's kind and position, but its name is not of the researched format (`notes.db` among session logs). |
| `MembershipUnestablished { collection }` | The research does not state what the collection's members are named. |
| `ConflictingModels` | Policies with different models apply. |
| `CrossTree { anchor }` | A unit-defining artifact of another tree encloses the entry (independently scanned nested root). |
| `ConflictingRepresentation { other }` | The same location is observed twice with content. |
| `IrregularCompanion { entry }` | A companion is not a regular file. |
| `Incomplete` | The observation needed to establish the unit is incomplete. |

### Effects

`unit-contents`, `companion-files`, `repository-metadata` (a linked
worktree's administrative entry in its repository), `application-index`
(rows or references that point at the unit), `shared-configuration`,
`shared-history`, `unbounded` (not established). Only `unit-contents` and
`companion-files` are *local*; anything else needs coordination, and an
unresolved unit always adds `unbounded`.

### Impacts

`permanent-information-loss`, `session-history-loss`,
`recovery-checkpoint-loss`, `uncommitted-changes-loss`,
`authentication-reset`, `configuration-reset`, `network-download`,
`expensive-recomputation`, `temporary-performance-degradation`,
`application-inconsistency`, `unknown-consequences`. The first four are
*losses*; any loss requires `information-loss-acknowledged`.

### Preconditions

`application-stopped`, `no-active-session`, `git-worktree-clean`,
`repository-ownership-established`, `no-protected-descendants`,
`required-data-recoverable`, `tool-version-established`,
`live-identity-revalidated`, `information-loss-acknowledged`,
`complete-observation` (parts of the subtree were unreadable, not scanned
or skipped), `classification-confirmed` (the label is inferred) and
`layout-verified` (the policy's evidence is a convention only).

Preconditions are distinct from evidence (what the classification and the
policy rest on) and from the disposition. The [planner](planning.md) carries them into Review.
The policy layer never inspects processes, Git state or the live filesystem.

### Evidence

| Status | Strength | Meaning |
|---|---|---|
| `source-confirmed` | 5 | Established from applicable source code at a pinned revision. |
| `documented` | 4 | Stated by official documentation. |
| `experimentally-observed` | 3 | Reproduced in an experiment whose isolation was established (no network, no credential store, an enforced write boundary, supervised processes). |
| `uncontrolled-observation` | 2 | Observed in an experiment whose isolation was *not* established. Never qualifies a regenerable disposition or a native capability. |
| `conventional` | 1 | An established layout convention. |
| `unverified` | 0 | Insufficient supporting evidence. |

Each item states the **claims** it establishes: `layout` (where something
is), `consequences` (what removing it costs), `regeneration` (how it is
recreated), `removal-scope` (that removing one unit affects only the stated
effects) and `lifecycle` (what the tool does itself). A layout is not a
consequence, and a source-confirmed *classification* is not a
source-confirmed *cleanup behaviour*.

Evidence is **per tool family**: an item names the classify `Ecosystem` it
speaks about (or none, for all), so a policy that spans Claude Code and
Codex qualifies each rule only on its own family's evidence.

**Version applicability** (`Applicability`) is stated, never stretched:

| Applicability | Meaning | Qualifies when |
|---|---|---|
| `Unknown` | Nothing stated. | never (the version is "unknown") |
| `Independent { basis }` | The behaviour does not depend on the release (a long-standing documented contract named by `basis`). | always |
| `Exact { tool, releases }` | Read or observed for exactly these releases (pre-release tag included). | the established release is one of them |
| `Pinned { tool, revision, correspondence }` | Source read at a pinned revision. `Established { releases, basis }`: an authoritative upstream record (a release tag pointing at the revision, a release manifest, build provenance), documented by the evidence key `basis`, establishes that these releases were built from it. `Unestablished`: the research describes the revision only. | established: the release is one of them; unestablished: never (`NoReleaseCorrespondence`) |
| `Range { tool, from, until, basis }` | Documented for `from ≤ v < until` (final releases only); `basis` documents the range. | a final release in the range |

A pre-release is never inside a range and never equal to its final
release: `0.174.0-alpha.17` is neither `0.174.0` nor `0.174.0-alpha.18`.
Matching file names or directory layouts between a source revision and an
installed binary never establish a correspondence.

**Joint qualification** (`policy::evidence`, the one contract registry
validation and resolution share). A claim about a rule is *qualified* only
by an **individual item** that, at the same time:

1. speaks about the rule's tool family,
2. establishes the claim (layout, consequences, regeneration, removal
   scope and lifecycle are separate claims),
3. is at least as strong as required (at least
   `experimentally-observed` for an affirmative disposition, a native
   removal scope and a membership format),
4. comes from the required source, when one is required (a membership
   format's basis), and
5. applies to the established release.

Different claims may rest on different items, but one claim is never
qualified by the strength of one item and the applicability of another:
documented evidence for release A and conventional evidence for release B
qualify nothing for B. When no item qualifies, the diagnosis is computed
over the items that establish the claim: none → *missing*; none strong
enough → *weak* (`WeakEvidence`); otherwise the best state among the
strong items: *unknown* (no release established, or unknown
applicability: `UnknownVersion`), *no correspondence* (a source revision
no release corresponds to: `NoReleaseCorrespondence`), *unqualified* (a
known release outside every strong item: `VersionUnqualified`).

Table validation uses the release-agnostic form: a native capability
needs one strong removal-scope item whose applicability *could* apply to
some release (independent, a non-empty release list, a non-empty range or
an established correspondence); a regenerable disposition needs one strong
regeneration item with stated applicability; and every `basis` (range,
independence, release record) must be one of the policy's own evidence
keys.

## Scan identity

A `ScanResult` carries a `ScanIdentity` created once when the result is
built (an allocation compared by address, kept alive by every holder, so it
can never be reused while anything refers to it). A `Classification`, a
`Summary`, an `Analysis` and an `Assessor` are bound to exactly the result
they were derived from: `belongs_to(result)` compares identities, not entry
counts, root paths or generation numbers. Clones and shared ownership
(`Arc`, `Clone`, `with_timing`) keep the identity. `Assessor::new` rejects a
classification of another result (`AssessError::Mismatch`), and
`Assessor::scan()` exposes the process-local identity the planner binds to.
The planning report is descriptive and carries no serialized scan identity.

## Resolution

`Assessor::new(result, classification, registry, tools, cancelled)`
prepares one scan result; `Assessor::assess(entry)` returns an
`Assessment { disposition, capability, unit, effects, impacts,
preconditions, applied, reasons }`.

**On demand, sparse.** The assessor stores a few words per *directly
labelled* entry (the classification index is already sparse): the nearest
labelled ancestor, the covering policy and its collection, the entry's own
contribution and a fold of everything labelled below it; and, per
*tree*, its attachments (one per scanner-established relationship), its
own fold, the trees directly inside it and whether it lies on a cycle of
that relation. Nothing is allocated per scanned entry.
Every other entry is resolved when asked. Preparation checks cancellation
every 4096 labelled entries.

For one entry:

1. **Labels.** `Classification::effective` gives the primary label and
   every complementary or conflicting one (both layers, alternatives).
   No label (and not a companion file): `unknown` (`Unclassified`).
2. **Unit.** The entry's own direct, uncovered, bound labels define its
   unit ([Units](#units)). Otherwise it is a companion file of a
   `with-companions` sibling (`CompanionOf`, `WithinUnit`), or its place
   relative to the nearest *unit-defining* ancestor (a bound,
   subtree-scoped, uncovered label): a member, inside a unit, inside a
   collection but not a member, or, following **every** tree attachment
   (aliases included, each tree once), inside a unit of another tree
   (`CrossTree`; with several enclosing units, the most restrictive one).
   An entry with a unit of its own inside another unit is at most
   `coordinated` (`EnclosingUnit`).
3. **Qualification of each label.**
   * No policy for the rule: `unknown`, `unsupported`, `unbounded`, with
     `unknown-consequences` (`NoPolicy`).
   * A restrictive policy (`protected`, `retain`) applies **as declared**,
     whatever the confidence, provenance or inheritance; `protected` is
     always `unsupported`, `retain` at most `coordinated`.
   * An affirmative policy is degraded by everything the evidence does not
     establish:
     * provenance `anchor-outside-scan` or `location-outside-scan`:
       `unknown`, `unsupported` (`Contextual`);
     * confidence `ambiguous`: `unknown`, `unsupported` (`Ambiguous`);
     * inherited: at least `conditional` (`Inherited`); unless the entry is
       a qualified member of the label's collection, `unsupported`, and for
       a `whole` policy `application-inconsistency`; a provider that is not
       recognized adds `classification-confirmed` and `unsupported`;
     * direct and `inferred`: at least `conditional`,
       `classification-confirmed`, `unsupported` (`Inferred`);
     * disposition evidence (regeneration for `regenerable`, consequences
       otherwise) weaker than a controlled observation: at least
       `conditional`, `layout-verified`, `unsupported` (`WeakEvidence`);
     * version of that evidence unknown: at least `conditional`,
       `tool-version-established`, `unsupported` (`UnknownVersion`);
       evidence read in source at a revision no release is established to
       correspond to: at least `conditional`, `unsupported`
       (`NoReleaseCorrespondence`); unqualified: `unknown`, `unsupported`
       (`VersionUnqualified`). These are one diagnosis of one joint
       qualification ([Evidence](#evidence));
     * a member label whose name format is not qualified for the
       established release: `unsupported` (`MembershipUnqualified`);
     * `native` additionally needs the removal-scope claim qualified,
       jointly, for the established release.
4. **Combination.** The most restrictive disposition and the least
   supported capability win; effects, impacts and preconditions are
   unioned; policies with different dispositions add a `Conflict` reason.
   Nothing is ever lowered.
   * Labels covered by the enclosing collection's policy (`covers`) are
     stated by that policy (`Covered`). Coverage is hardened: the
     collection label is observed and unambiguous; every covered label is
     observed and unambiguous; the covered entry is, or lies in, a
     qualified member; and a covered label more restrictive than the
     coverer is accepted only as the member's own gitfile.
   * An inherited *structural* label without a policy (project roots, tool
     homes) says where the entry is, not what it is; it carries no
     consequences when something else describes the entry. A structural
     label bound to a policy is never skipped.
5. **Descendants, across trees.** Every labelled entry below contributes
   its own qualified labels, capability and effects. Trees attached at or
   below the entry by any relationship
   ([attachments](architecture.md#nested-roots-and-attachments): the stored
   root path and every recorded alias, on both sides) and every tree
   reachable from them through further attachments contribute their own
   fold **once each** (a visited set: several, equivalent and transitive
   relationships never count a tree twice; `NestedTree` names the first
   directly attached tree). If the strictest is `unknown`, `retain` or
   `protected`, the entry is at least that (`Descendants`, with a count
   and the first such entry in path order). A location independently
   materialized twice (`DuplicateObservation`) makes affected units
   unresolved and capability `unsupported`, whether the covering object is
   a populated directory, an empty directory or a regular file. Skipped
   placeholders defer to the independent scan. Missing metadata or matching
   object identity cannot establish authority across observations; their
   content may have changed. Both roots and their enclosing units include
   restrictive evidence from both materializations. Each physical subtree contributes once across aliases.
   The conflict reaches logically nested trees through every attachment. A
   descendant inherits the conflict without inheriting evidence from its siblings.
   Relationships no consistent scan produces (a
   tree that lies, transitively, inside itself) are reported, never
   resolved: `InconsistentAttachment` (unit unresolved, `unsupported`);
   if the entry's own tree is among them, the whole tree is logically
   below the entry and is folded once instead of its subtree.
6. **Filesystem boundaries.** A cleanup unit never spans filesystems.
   Boundaries below the entry (a directory reported as a mount point, an
   entry on another device than its examined parent, an `other-fs`
   placeholder), in its tree and in every tree logically inside it, plus
   one for each such tree whose attachment crosses into another
   filesystem without a placeholder standing for it (its root is a mount
   point, its device differs from its anchor's, or the directories in
   between were never recorded), give `FilesystemBoundary { count }` and
   `unsupported`. The **disposition is unchanged**: a build directory with
   a mounted filesystem inside it is still regenerable output; sweep's own
   removal of it is not supported. The count comes from the scan
   ([architecture](architecture.md#filesystem-boundaries)), never from a
   filesystem query, and does not depend on `--cross-devices`.
7. **The entry itself.** No metadata: at least `unknown`. A placeholder
   the scan did not enter: at least `unknown` (`NotExamined`). An
   incomplete subtree: at least `conditional` plus `complete-observation`
   and `no-protected-descendants` (`Incomplete`). An incomplete attached tree also
   adds these requirements to its enclosing units, even when the covering
   scan recorded no placeholder. A mount point, or any entry that is itself
   a filesystem boundary: at least `conditional` plus
   `complete-observation` (`MountPoint`). Any of these: `unsupported`. Symbolic
   links (`SymbolicLink`) and shared storage (`SharedAllocations`) are
   reported.
8. **Derived requirements.** Every affirmative result requires
   `live-identity-revalidated`; any loss requires
   `information-loss-acknowledged`; `unknown` carries
   `unknown-consequences`; an unresolved unit adds `unbounded`. Effects
   outside the unit or a `retain` disposition: at least `coordinated`. No
   applied policy, an unresolved unit, a `protected` or `unknown`
   disposition, or an incompletely observed entry: `unsupported`.
9. Reasons are sorted by a key independent of node ids and deduplicated.

## Invariants

| # | Invariant | Enforced by |
|---|---|---|
| 1 | Unknown evidence never produces unconditional cleanup eligibility. | No policy → `unknown`, `unsupported`; every affirmative result carries `live-identity-revalidated`; `unknown` sits above every affirmative disposition. P1, P15. |
| 2 | Ambiguous classification cannot silently become affirmative, or be covered. | Ambiguous labels give `unknown`; coverage requires unambiguous labels. P4, A13. |
| 3 | Protected content dominates every enclosing unit, in its tree and across trees, by every scanner-established relationship. | Descendant and tree folds with `at_least`, over every attachment (aliases on both sides, transitively, each tree once); protected is never covered. P3, P11, A11, A13, B10–B14, reference (with alias respelling) and metamorphic tests. |
| 4 | A recognized classification does not imply a qualified policy. | Binding is by rule id; most rules have none. P1. |
| 5 | Incomplete observations cannot establish the absence of protected content. | `complete-observation`, `no-protected-descendants`, `unsupported` on any incomplete subtree. P10, P11. |
| 6 | Contextual classification cannot qualify an enclosing artifact. | Non-observed provenance turns an affirmative policy into `unknown`. P7. |
| 7 | Policy resolution cannot create authorization. | No permission field or vocabulary; shared references only; every affirmative result has preconditions only a planner can establish. P16. |
| 8 | Disposition, capability, unit and effects are independent, and none is authorization. | Separate fields; the registry accepts `native` only on affirmative dispositions with resolved units and local effects. A1, A2, A16. |
| 9 | Sweep never delegates cleanup. | Lifecycle evidence has no method and never reaches an assessment; no execution surface in `src/policy`. A4, A18. |
| 10 | A descendant never stands for its enclosing unit; an unresolved boundary has no native capability. | `WithinUnit`, `NotAMember`, `CrossTree`; unresolved → `unsupported`. P6, A7, A8, A9, A10. |
| 11 | Every native result is fully qualified. | Affirmative, resolved unit, local effects, direct or member labels only, each claim qualified by one item that is strong, of the family and applicable to the established release (joint), qualified membership, complete observation, no filesystem boundary and no inconsistent attachment. `check_invariants`, A3, A8, A14, A15, B1–B9, B15–B19. |
| 13 | A cleanup unit never spans filesystems. | `FilesystemBoundary` from the scan's boundary counts (mount flag, device change, `other-fs` placeholder) and from nested trees attached across one; disposition unchanged, capability `unsupported`. B15–B20. |
| 12 | Derived data is bound to exactly one scan result, by identity. | `ScanIdentity`; `belongs_to` everywhere; `AssessError::Mismatch`. A5, A6. |

Task 4c regression coverage: C1–C6 exercise collection and member evidence,
unknown releases, unrelated entries and conflicting classifications. C7–C13
exercise populated, empty, file, identity, partial and placeholder observations.
C14–C18 exercise alias and transitive propagation, unrelated units, root order
and protected evidence. These extend the P, A and B cases above.

Conflicts are resolved conservatively without blocking legitimate future
cleanup: the affirmative policy stays visible in `applied` with its own
contribution and capability, and the reasons say exactly which evidence is
missing (confirm the classification, establish the version, observe the
rest), so a planner can establish it rather than guess.

## Edge cases

| Case | Behaviour |
|---|---|
| Direct vs inherited label | Inherited affirmative → at least `conditional`; `unsupported` unless the entry is a qualified member; restrictive applies as declared. |
| Contextual label (narrow scan) | Affirmative → `unknown`; restrictive applies. |
| Ambiguous / conflicting classification | Affirmative → `unknown`; `Conflict` names the policies. |
| Unknown tool version | `tool-version-established`, `unsupported`; an unqualified release → `unknown`. No version detection exists yet: `ToolContext::unknown()` is the only context in production use, so only release-independent evidence (Cargo) is `native` today. |
| Unverified layout | Conventional or uncontrolled evidence caps at `conditional` with `layout-verified`; the registry rejects a regenerable or native policy on it. |
| Incomplete scan | `complete-observation` + `no-protected-descendants`, at least `conditional`, `unsupported`. |
| Nested artifacts | Each labelled entry below contributes; a unit inside a unit is at most `coordinated` (`EnclosingUnit`). |
| Protected descendants | Always dominate, across trees. |
| Nested, covered and duplicate roots | A nested root's tree is attached to the covering tree's placeholder (or its deepest recorded ancestor), by its stored path and by every recorded alias, and folded into every logical ancestor once; covered and duplicate roots are not trees, so nothing is counted twice; aliases resolve through `storage::locate` entry points. |
| Hard links | `SharedAllocations`; the disposition is unchanged (a sizing matter for the planner). |
| Symbolic links | Never followed; a link is never a member; a link only inherits (at most `conditional`). |
| Filesystem boundaries | Any boundary below (mount flag even on the same device, device change, `other-fs` placeholder, a nested tree attached across one) adds `FilesystemBoundary` and `unsupported`, with or without `--cross-devices`; the disposition is unchanged. The boundary entry itself is a `MountPoint` (`complete-observation`); another filesystem's placeholder is also `NotExamined`. |
| Aliases | A tree related to another only through a recorded alias (a requested root matched to it by identity) is attached by that relationship; aliases of the enclosing tree resolve through entry points. Several relationships count a tree once; a cycle is `InconsistentAttachment`. |
| SQLite auxiliary files | `-wal`, `-shm` and `-journal` siblings of a `with-companions` database are `WithinUnit` of it, with its disposition (`CompanionOf`); an irregular companion leaves the database's unit unresolved. |

## Registry validation

`Registry::new` rejects a table where:

* a policy names an unknown rule, binds a rule already bound, repeats an
  id, binds nothing, declares `unknown`, has no evidence or states no
  effects;
* for some rule, no evidence of its family establishes `consequences`;
* a `regenerable` policy lacks, for some rule, one `regeneration` item
  that is at least `experimentally-observed` and states its applicability
  (joint: `WeakRegenerable`);
* an affirmative policy does not require `live-identity-revalidated`; a
  loss is stated without `information-loss-acknowledged`;
* a `native` policy is not affirmative, has an `unresolved` unit model,
  has effects beyond the unit and its companions, or lacks, for some rule,
  one `removal-scope` item that is both at least
  `experimentally-observed` and could apply to some release (joint:
  `NativeWithoutRemovalEvidence`);
* a `native` collection's member names are `Unestablished`
  (`NativeUnestablishedMembership`) or rest on a basis that can never
  qualify (`NativeUnqualifiedMembership`); a member format's `basis` is
  not one of the policy's own `layout` items for the rule's family
  (`MembershipBasisMissing`);
* an applicability `basis` (independence, range, release record) is not
  one of the policy's own evidence keys (`UnknownBasis`);
* a `members` model is bound to an entry-scoped rule, or a
  `with-companions` model to a subtree-scoped rule, without suffixes or
  without the `companion-files` effect;
* a lifecycle item cites a source that is not among the policy's evidence;
* a cover names a protected policy's rule, a rule without a policy that is
  not structural, or a policy whose impacts, preconditions or effects the
  coverer does not include; or the coverer is protected or not a
  `members` collection.

Unit tests also check that every credentials, mail, messages, backup,
documents and cloud rule is protected, that no session, history, memory,
configuration or workspace rule is regenerable, that every memory rule is
restrictive, that no policy or lifecycle text uses permission vocabulary,
and that every policy, evidence key, lifecycle source and applicability
basis is documented here and in the source inventory.

## Policy inventory

Rules not listed have no policy and resolve to `unknown`. The unit column
is the model; members are named in the next column.

| Policy | Disposition | Capability | Unit | Members or companions | Rules | Effects | Impacts | Preconditions | Evidence |
|---|---|---|---|---|---|---|---|---|---|
| `credentials` | protected | unsupported | whole | — | `claude.credentials`, `codex.auth`, `rust.cargo-credentials`, `jvm.maven-security` | unit contents | authentication reset, permanent loss | loss acknowledged | `claude-code-docs`, `codex-source`, `credential-files` |
| `ai.user-instructions` | protected | unsupported | whole | — | `claude.instructions`, `codex.instructions` | unit contents | permanent loss | loss acknowledged | `claude-code-docs`, `codex-source` |
| `ai.memories` | protected | unsupported | whole | — | `claude.auto-memory`, `codex.memories` | unit contents | permanent loss | loss acknowledged | `claude-code-docs`, `codex-source` |
| `ai.user-extensions` | protected | unsupported | unresolved | — | `claude.skills`, `claude.commands`, `claude.agents`, `codex.skills`, `codex.prompts` | unit contents | permanent loss | loss acknowledged | `claude-code-docs`, `codex-source` |
| `ai.settings` | protected | unsupported | whole | — | `claude.settings`, `claude.global-config`, `claude.config-dir-global-config`, `codex.config`, `claude-desktop.config` | unit contents | configuration reset, authentication reset, permanent loss | loss acknowledged | `claude-code-docs`, `claude-code-experiment`, `codex-source` |
| `personal-data` | protected | unsupported | unresolved | — | `personal.documents`, `personal.desktop`, `personal.downloads`, `personal.pictures`, `personal.movies`, `personal.music`, `personal.mail`, `personal.messages`, `personal.device-backups`, `cloud.icloud-drive`, `cloud.provider-storage` | unit contents | permanent loss | loss acknowledged | `macos-conventions` |
| `personal-data.xdg` | protected | unsupported | unresolved | — | `personal.xdg-desktop`, `personal.xdg-download`, `personal.xdg-documents`, `personal.xdg-music`, `personal.xdg-pictures`, `personal.xdg-videos` | unit contents | permanent loss | loss acknowledged | `xdg-user-dirs` (layout), `xdg-user-folders` |
| `ai.transcripts` | retain | coordinated | unresolved | — | `codex.sessions`, `codex.archived-sessions` | unit contents, application index | session history loss, permanent loss, application inconsistency | application stopped, loss acknowledged | `codex-source` |
| `ai.prompt-history` | retain | unsupported | whole | — | `claude.history`, `codex.history` | unit contents | session history loss | loss acknowledged | `claude-code-docs`, `codex-source` |
| `claude.user-work` | retain | unsupported | unresolved | — | `claude.plans`, `claude.tasks`, `claude.uploads` | unit contents, application index | permanent loss | loss acknowledged, no active session | `claude-code-docs` |
| `ai.config-backups` | retain | unsupported | members | regular files `.claude.json.backup.<digits>` (basis `claude-code-experiment`, never qualifies) | `claude.backups` | unit contents | recovery checkpoint loss | loss acknowledged | `claude-code-docs`, `claude-code-experiment` |
| `codex.state-db` | retain | coordinated | with-companions | `-wal`, `-shm`, `-journal` | `codex.state-db` | unit contents, companion files, application index | session history loss, permanent loss, application inconsistency | application stopped, loss acknowledged | `codex-source` |
| `claude-desktop.web-storage` | retain | unsupported | whole | — | `claude-desktop.local-storage`, `claude-desktop.indexeddb` | unit contents | authentication reset, configuration reset, permanent loss | application stopped, loss acknowledged | `electron-convention` |
| `claude.project-config` | retain | unsupported | whole | — | `claude.project-config` | unit contents | configuration reset | — | `claude-code-docs` |
| `git.repository` | retain | unsupported | whole | — | `git.repository` | unit contents | uncommitted changes loss, permanent loss | loss acknowledged | `git-docs` |
| `claude.transcripts` | retain | coordinated | unresolved | — | `claude.sessions` | unit contents, application index, shared history, shared configuration | session history loss, recovery checkpoint loss, permanent loss | no active session, loss acknowledged | `claude-code-docs`, `claude-code-experiment` |
| `claude.file-history` | conditional | coordinated | members | directories, names not established | `claude.file-history` | unit contents, application index | recovery checkpoint loss | no active session, loss acknowledged, identity revalidated | `claude-code-docs` |
| `claude.legacy` | conditional | unsupported | whole | — | `claude.legacy-todos`, `claude.legacy-statsig` | unit contents | permanent loss | loss acknowledged, identity revalidated | `claude-code-docs` |
| `claude.shell-snapshots` | conditional | unsupported | members | regular files, names not established | `claude.shell-snapshots` | unit contents | application inconsistency | no active session, identity revalidated | `claude-code-docs` (with removal scope) |
| `codex.shell-snapshots` | conditional | unsupported | members | regular files `<uuid>.<digits>.(sh\|ps1)`, `<uuid>.(sh\|ps1)` (basis `codex-source`, no release correspondence) | `codex.shell-snapshots` | unit contents | application inconsistency | no active session, identity revalidated | `codex-source` (with removal scope) |
| `codex.logs-db` | conditional | unsupported | with-companions | `-wal`, `-shm`, `-journal` | `codex.logs-db` | unit contents, companion files | permanent loss, application inconsistency | application stopped, loss acknowledged, identity revalidated | `codex-source` |
| `claude.plugins` | retain | coordinated | whole | — | `claude.plugins` | unit contents, shared configuration, application index | network download, configuration reset, application inconsistency, permanent loss | application stopped, loss acknowledged | `claude-code-docs`, `claude-code-experiment` |
| `codex.plugins` | conditional | unsupported | whole | — | `codex.plugins` | unit contents, unbounded | network download, application inconsistency | application stopped, identity revalidated | `codex-source` |
| `node.npm-cache` | conditional | unsupported | whole | — | `node.npm-cache` | unit contents, unbounded | network download, temporary performance degradation | application stopped, identity revalidated | `npm-docs` |
| `ai.worktrees` | conditional | coordinated | members | linked worktrees | `claude.project-worktrees`, `codex.worktrees` | unit contents, repository metadata | uncommitted changes loss, permanent loss, application inconsistency | worktree clean, ownership established, no active session, loss acknowledged, identity revalidated | `claude-code-docs`, `codex-source`, `git-docs` |
| `claude.debug-logs` | conditional | unsupported | members | regular files, names not established | `claude.debug` | unit contents | permanent loss | no active session, loss acknowledged, identity revalidated | `claude-code-docs` (with removal scope) |
| `codex.logs` | conditional | unsupported | whole | — | `codex.logs` | unit contents | permanent loss | application stopped, loss acknowledged, identity revalidated | `codex-source` |
| `ai.session-runtime` | conditional | coordinated | unresolved | — | `claude.session-env`, `claude.running-sessions`, `codex.tmp` | unit contents, application index | application inconsistency | application stopped, no active session, identity revalidated | `claude-code-docs`, `codex-source`, `codex-experiment` |
| `claude.paste-cache` | conditional | coordinated | unresolved | — | `claude.paste-cache` | unit contents, application index | session history loss | no active session, loss acknowledged, identity revalidated | `claude-code-docs` |
| `claude-desktop.web-caches` | conditional | unsupported | whole | — | `claude-desktop.cache`, `claude-desktop.code-cache`, `claude-desktop.gpu-cache` | unit contents | network download, temporary performance degradation | application stopped, identity revalidated, layout verified | `electron-convention` |
| `claude-desktop.logs` | conditional | unsupported | whole | — | `claude-desktop.logs`, `claude-desktop.logs-library` | unit contents | permanent loss | application stopped, loss acknowledged, identity revalidated, layout verified | `electron-convention` |
| `codex.system-skills` | regenerable | unsupported | whole | — | `codex.system-skills` | unit contents | temporary performance degradation | application stopped, identity revalidated | `codex-source` (regeneration, removal scope) |
| `codex.caches` | regenerable | unsupported | whole | — | `codex.cache`, `codex.models-cache` | unit contents | network download, temporary performance degradation | application stopped, identity revalidated | `codex-source` (regeneration) |
| `rust.target` | regenerable | native | whole | — | `rust.target` | unit contents | expensive recomputation | application stopped, identity revalidated | `cargo-book` (regeneration, removal scope) |

**Version applicability.** Claude Code evidence applies to exactly
`claude-code 2.1.335` (`Exact`); Codex source evidence is pinned to commit
`342ed2d` with **no established release correspondence**
(`Pinned { correspondence: Unestablished }`: the `rust-v0.174.0-alpha.17`
tag points at another commit, from which the pinned revision has diverged,
and the snapshot source differs between them; see
[sources](research/sources.md)), so it describes that revision and
qualifies no release (`NoReleaseCorrespondence`); Cargo evidence is
release-independent (`Independent`, basis `cargo-book`); npm, Git,
Electron, macOS and credential-name evidence states no applicability
(`Unknown`). With an unknown version (always, today) every
version-specific affirmative policy is at least `conditional`,
`tool-version-established` and `unsupported`.

**Capability justification.**

* `native` only where research establishes, jointly for the release, the
  disposition, the removal scope and (for a collection) the member names:
  Cargo `target` (the Cargo book documents the directory as build output
  removed as a whole, independently of the release), and only for a
  target with no filesystem boundary inside it. Nothing else qualifies
  today:
  * per-session debug logs and Claude Code shell snapshots: the
    documentation states that the files are removed, but not what they
    are named, so no entry is established to be a member
    (`MembershipUnestablished`);
  * Codex shell snapshots and bundled skills: the removal scope and the
    snapshot names are read in source at a revision no release is
    established to correspond to (`NoReleaseCorrespondence`). The
    mechanisms themselves are exercised with test-only tables
    (`src/policy/tests.rs`).
* `coordinated` where removing a unit touches state outside it that the
  research identifies: transcripts (indexes, shared history and
  configuration), the Codex state database (its own rows and companions),
  checkpoints (referenced by transcripts), linked worktrees (repository
  metadata), plugins (configuration), session runtime and paste cache
  (live sessions, transcripts).
* `unsupported` everywhere else: protected data, closed-source layouts,
  caches whose removal scope is not stated (Codex caches, the npm
  directory, the Codex plugin cache), files appended to by running
  processes without stated removal behaviour (`codex.logs`), and the Codex
  log database (what Codex does when it is missing is not established).

**Linux.** The table is the same on every platform; what differs is
which rules can fire (docs/classification.md, *Platforms*).

* `personal-data.xdg` protects the folders `user-dirs.dirs` names
  (`xdg-user-dirs` for the layout, `xdg-user-folders` for the
  consequences); the macOS `personal-data` rules do not fire on Linux.
* The Linux XDG, temporary-directory and editor rules have no policy and
  resolve to `unknown`. A unit below one of them (a Cargo `target` in a
  project under `/tmp`) is restricted by that context, as below macOS's
  temporary folders.
* `rust.target` keeps `cargo-book` evidence, which is release- and
  platform-independent (the build directory and its removal as a whole);
  the removal-scope experiments behind the Sweep operation were run on
  macOS only. On both systems `plan` describes the snapshot and Review
  offers [live inspection](qualification.md). Neither authorizes removal.
  The separate [manual operation](execution.md) has Darwin and Linux
  adapters. Neither reads a plan or this policy.

**Why the inventory changed (Task 4b).**

* Evidence qualifies jointly, item by item; the Codex source revision has
  no established release correspondence, so `codex.system-skills` is
  `unsupported` (still `regenerable`).
* `ai.shell-snapshots` split into `claude.shell-snapshots` (names not
  established) and `codex.shell-snapshots` (names from the pinned source,
  not qualified for any release); both `unsupported`.
  `claude.debug-logs` is `unsupported` (names not established).
  `ai.config-backups` states the `.claude.json.backup.<digits>` format
  (from an uncontrolled observation: `MembershipUnqualified`).
* No unit spans a filesystem boundary (`FilesystemBoundary`); dispositions
  are unchanged.

**Why the inventory changed (Task 4a).**

* `tool-managed` is gone. Claude Code transcripts, plugins and checkpoints,
  the Codex log database and plugin cache, shell snapshots, legacy
  directories and the npm directory were reassessed on their consequences
  alone: transcripts and plugins are `retain` (authoritative record;
  per-plugin data and configuration references), the rest `conditional`.
* `ai.debug-logs` split into `claude.debug-logs` (documented per-file
  removal) and `codex.logs` (an append-only log with no stated removal
  behaviour).
* `codex.caches` stays `regenerable` (the source refetches the data) but is
  `unsupported`: nothing establishes what else refers to it.
* Versions no longer generalize from one observed release to a minor
  range, and the two tool experiments are `uncontrolled-observation`
  ([research/README.md](research/README.md#experiment-isolation)).
* **`git.repository`** is `retain`, not `protected`: a linked worktree's
  gitfile must be coverable by the worktree policy; a `.git` *directory*
  is never covered.

## Test matrix

For each policy change add a positive and a negative control in
`src/policy/tests.rs`. Check the rule binding, documented policy and source
inventories. Keep the A-series cases, `check_invariants`, the
naive cross-tree reference and metamorphic checks green. Verify worker-count
and root-order determinism with `tests/policy.rs`.

| ID | Scenario | Test (`src/policy/tests.rs` unless stated) |
|---|---|---|
| P1 | Recognized artifact with no qualified policy | `p1_recognized_artifact_without_policy_is_unknown` |
| P2 | Qualified regenerable artifact | `p2_qualified_regenerable_artifact` |
| P3 | Protected credential or configuration artifact | `p3_protected_credentials_and_configuration` |
| P4 | Ambiguous classification | `p4_ambiguous_classification_is_never_affirmative` |
| P5 | Conflicting applicable policies | `p5_conflicting_policies_resolve_conservatively` |
| P6 | Inherited classification with insufficient evidence | `p6_inherited_classification_is_never_regenerable` |
| P7 | Narrow-scan contextual classification | `p7_contextual_labels_never_qualify_the_enclosing_artifact` |
| P8 | Unknown tool version | `p8_unknown_tool_version_requires_establishing_it` |
| P9 | Unverified artifact layout | `p9_unverified_layouts_stay_conditional_or_restrictive` |
| P10 | Incomplete observations | `p10_incomplete_observation_cannot_establish_absence_of_protected_content` |
| P11 | Protected descendant within a potentially regenerable directory | `p11_protected_descendant_inside_a_regenerable_directory` |
| P12 | Conditional worktree policy | `p12_conditional_worktree_policy` |
| P13 | Tool lifecycle is evidence, never an operation | `p13_lifecycle_is_evidence_never_an_operation` |
| P14 | Deterministic resolution | `p14_resolution_is_deterministic` (and `tests/policy.rs` across worker counts) |
| P15 | Unknown-policy fallback | `p15_unknown_policy_fallback` |
| P16 | No I/O or mutation | `p16_evaluation_performs_no_io_and_no_mutation`, `tests/readonly.rs` |

| ID | Scenario (Task 4b) | Test |
|---|---|---|
| B1 | Strong evidence for the established release qualifies | `b1_strong_evidence_for_the_established_release_qualifies` |
| B2 | Strong evidence for release A and weak evidence for B never qualify B | `b2_strong_inapplicable_and_weak_applicable_evidence_do_not_combine` |
| B3 | Applicable evidence for another claim does not qualify the removal scope | `b3_applicable_evidence_for_another_claim_does_not_qualify_removal_scope` |
| B4 | Evidence of another tool family does not qualify | `b4_evidence_of_another_tool_family_does_not_qualify`; registry: `registry_judges_strength_and_applicability_on_the_same_item` |
| B5 | Source without release correspondence qualifies no release | `b5_source_without_release_correspondence_never_qualifies_a_release`, P8 |
| B6 | A member of the researched format, qualified for the release | `b6_a_qualified_member_is_individually_removable` |
| B7 | An arbitrary regular file in a collection is not a member | `b7_an_arbitrary_regular_file_in_a_collection_is_not_a_member` |
| B8 | Misleading names and kinds (suffix, case, short UUID, symlink, directory, no metadata) | `b8_misleading_names_and_kinds_are_not_members` |
| B9 | Known members stay assessable; the collection takes in nothing unknown | `b9_known_members_stay_assessable_but_the_collection_takes_in_nothing_unknown`, `membership_needs_its_format_evidence_qualified_for_the_release`, `every_collection_policy_states_its_member_qualification` |
| B10 | A nested tree related only through its alias dominates its ancestors | `b10_a_nested_tree_related_only_through_its_alias_dominates_its_ancestors` |
| B11 | Aliases on the enclosing side and on both sides | `b11_aliases_on_the_enclosing_side_and_on_both_sides`, `storage::locate::aliases_on_both_sides_give_every_relationship_once` |
| B12 | Several and equivalent relationships count a tree once | `b12_several_relationships_count_each_tree_once`, `metamorphic_alias_order_and_equivalent_spellings_change_nothing` |
| B13 | Transitive and conflicting relationships | `b13_transitive_and_conflicting_relationships` |
| B14 | Cyclic relationships terminate and are reported | `b14_cyclic_relationships_terminate_and_are_reported`, `storage::locate::an_alias_inside_its_own_tree_is_not_a_relationship` |
| B15 | A fully scanned mount inside a build directory (`--cross-devices`) | `tests/policy.rs::b15_a_fully_scanned_mount_inside_a_build_directory_is_never_native` |
| B16 | A same-device mount | `tests/policy.rs::b16_a_same_device_mount_is_a_boundary` |
| B17 | A nested tree attached across a boundary (by path or alias), counted once | `b17_a_nested_tree_attached_across_a_boundary_is_one` |
| B18 | Flag only, device only, both, at depth; native control | `b18_no_native_unit_spans_a_filesystem_boundary` |
| B19 | Aggregation and memory of boundary counts | `b19_boundaries_are_counted_once_and_compactly`, `storage::tests::filesystem_boundaries_need_examined_entries_and_cost_nothing_when_absent`, `tests/scanner.rs::filesystem_boundaries_are_counted_independently_of_workers` |
| B20 | Boundaries come from the result, never from I/O | P16 |


| A1 | Regenerable but unsupported | `a1_a2_disposition_and_capability_are_separate`, P8 (Codex caches) |
| A2 | Native regenerable artifact with `application-stopped` | `a1_a2_disposition_and_capability_are_separate`, P2 |
| A3 | Tool lifecycle effects beyond the unit are never native | `a3_tool_lifecycle_effects_beyond_the_unit_are_never_native` |
| A4 | No tool operation in an assessment | `a4_assessments_carry_no_tool_operation`, `tests/readonly.rs` |
| A5 | Unrelated scan with the same count, same root paths with a different observation, reused generation, different node assignment | `a5_a6_the_assessor_is_bound_to_exactly_one_scan_result`, `tests/policy.rs::a_classification_of_an_identical_scan_is_rejected`, classify `derived_data_is_bound_to_one_scan_result` |
| A6 | Valid sharing and cloning | `a5_a6_the_assessor_is_bound_to_exactly_one_scan_result`, classify `shared_and_cloned_representations_keep_their_binding` |
| A7 | A descendant of a whole artifact is within it | P6 |
| A8 | Collection members and non-members (debug logs, a symbolic link) | B6–B9 |
| A9 | Linked worktrees vs buckets and `.git` directories | `a9_linked_worktrees_are_the_members_not_their_buckets`, P5 |
| A10 | SQLite database and companions | `a10_sqlite_database_and_companions_are_one_unit` |
| A11 | Protected content in a nested root; entries of a nested root inside a unit | `a11_protected_content_in_a_nested_root_dominates_its_logical_ancestors`, `a11_entries_of_a_nested_tree_see_the_enclosing_unit` |
| A12 | Duplicate and covered roots counted once; a location observed twice | `a12_duplicate_and_covered_roots_are_counted_once`, `a12_a_location_observed_twice_with_content_is_unresolved`, `storage::locate` attachment tests |
| A13 | Hardened coverage | `a13_coverage_is_hardened` |
| A14 | Exact pre-release applicability | P8 |
| A15 | Unknown or unqualified version | P8, A8 |
| A16 | Registry rejections (claims, native, units, lifecycle, cover) | `registry_rejects_tables_that_would_weaken_an_invariant` |
| A17 | Determinism across worker counts and root order, including capability, unit and effects | `tests/policy.rs::assessments_do_not_depend_on_workers_or_root_order`, P14, `metamorphic_unrelated_trees_and_root_order_change_nothing` |
| A18 | No execution surface | `tests/readonly.rs::policy_layer_is_pure`, `lifecycle_evidence_has_no_execution_surface` |
| — | Naive reference across trees (an alias-only tree; protected paths respelled through recorded aliases) | `assessments_agree_with_a_naive_reference_across_trees` |
| — | Metamorphic: added protected content never lowers an ancestor | `metamorphic_adding_protected_content_never_lowers_an_ancestor` |

Each scenario has a negative control.

## Performance

Measured with `benches/policy.rs`; figures and method in
[performance.md](performance.md#cleanup-policy).

## Planning boundary

The snapshot planner uses the existing policy table and records its version
(`POLICY_VERSION`). It reports potential units for the `rust.target` policy
and keeps the assessments of other policy-backed artifacts as diagnostics.
Planning independently estimates possible release from selected names and
allocation observations. Its review selections belong to one plan instance.
See [Planning](planning.md).

Review can request [live inspection](qualification.md) of selected Cargo
units. It checks namespace, registry, process and filesystem observations
over a limited interval. Writer exclusion remains unresolved. Review has
no execution interface. [Manual Sweep](execution.md) has an independent
confirmation and protection contract.

## Limitations

* The layer cannot be better than the classification: a moved, unregistered
  tool directory has no labels and is `unknown`.
* `Stats` does not tell excluded, other-filesystem and already-visited
  placeholders apart below an entry; the reason says "incomplete".
* Evidence applies to the releases it was read or observed for. Any other
  release is unqualified until re-qualified.
* Policies for closed-source applications rest on conventions and stay
  conditional and unsupported.
* Coverage does not cross tree boundaries: a worktree scanned as its own
  root is assessed without the worktree policy's coverage (more
  restrictive, never less).
* Bundled skills (`codex.system-skills`) lie inside the protected,
  unresolved `codex.skills` directory; even with a release
  correspondence, no assessment of them would be native
  (`EnclosingUnit`).
* Classification resolves paths through entry points one alias at a
  time: a location spelled through two aliases in sequence (an alias of a
  tree that is itself reached through another alias) is not found, so its
  labels are missing (more `unknown`, never less restrictive). Assessment
  follows such chains (attachments are transitive).
* Inconsistent attachments (a cycle) are reported, not resolved: the
  scanner's identity matching makes them impossible for one consistent
  observation.
* A nested tree whose intermediate directories were never recorded
  (`Below`) is counted as crossing a filesystem boundary: nothing shows
  that it does not.
* Descriptor-relative operations would reduce, not remove, the race
  between a revalidation and a removal
  ([research](research/cleanup-qualification.md)); live revalidation stays
  required.
* A collection's member count and a linked worktree's identification are
  computed on demand per assessment (proportional to the collection's
  entries and the path depth).
* `ScanIdentity` is process-local.

## Live evidence for reviewed Cargo units

The qualifier reuses the built-in assessor on fresh scoped observations.
Policy continues to describe the consequences and requirements for a unit.
No inventory outcome weakens application-stop or writer requirements.
The [qualification contract](qualification.md) describes
the limits of native evidence and the unresolved coordination decision.
