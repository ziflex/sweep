# Cleanup policy

This document is the authoritative contract of the policy layer
(`src/policy/`). It says what removing a classified artifact would *cost*
and what must be *established first*. It never says that anything may be
removed.

* **Accepted contract**: [Layering](#layering), [Model](#model),
  [Resolution](#resolution), [Invariants](#invariants),
  [Edge cases](#edge-cases), [Registry validation](#registry-validation),
  [Policy inventory](#policy-inventory).
* **Research findings**: [research/codex-storage.md](research/codex-storage.md),
  [research/claude-storage.md](research/claude-storage.md),
  [research/cleanup-qualification.md](research/cleanup-qualification.md),
  sources in [research/sources.md](research/sources.md).
* **Future proposals** (not implemented): [What a planner must add](#what-a-planner-must-add).

## Layering

| Layer | Question | Module | Status |
|---|---|---|---|
| Measurement | What exists, and how much storage does it occupy? | `scanner`, `storage` | implemented |
| Classification | What is it, and what evidence supports the label? | `classify` | implemented |
| **Cleanup policy** | What are the consequences and prerequisites of removal? | `policy` | **this layer** |
| Planning | Which concrete entries should be considered? | — | future (Task 5) |
| Execution | Revalidate, authorize, execute, report. | — | future (Tasks 6–7) |

Each layer consumes the previous one and never reaches back:

* `classify` never imports `policy` (checked by `tests/readonly.rs`).
  Classification labels say what an entry *is*; a `cache` kind is not a
  cleanup claim.
* `policy` reads the immutable `ScanResult`, the `Classification` index and
  its own static table. It performs no filesystem access, starts no process
  or thread, reads no file contents and mutates nothing. `#![forbid(unsafe_code)]`,
  and `tests/readonly.rs` rejects `std::fs`, `std::process`, `std::thread`,
  `std::env`, locks and lazily initialized globals in `src/policy`.
* There is no `sweep plan` or `sweep clean` command, and no CLI, JSON or
  explorer output of policy in this version. The layer is a library.
* Execution must not infer authorization from classification or policy.
  Nothing in an assessment is a permission.

## Model

A **policy** (`policy::Policy`) is declarative Rust data:

| Field | Meaning |
|---|---|
| `id` | Stable identifier (listed in the [inventory](#policy-inventory)). |
| `rules` | Classification rule ids it applies to. **Policies bind to rule ids, never to a kind.** Each rule has at most one policy; most have none. |
| `disposition` | The assessment of the artifact family (below). Never `unknown`. |
| `impacts` | Potential consequences of removal (several). |
| `preconditions` | What must be established, against the live system, before a planner may even propose an operation. |
| `evidence` | Keys into [research/sources.md](research/sources.md), each with its status. |
| `versions` | `stable`, `unstated`, or a `range` of tool releases the evidence was qualified for. |
| `mechanism` | The tool's own supported way: a command, a setting, an app action, or built-in retention. Documentation only; never executed. |
| `granularity` | `whole` (parts are not independent) or `entries` (each child is a unit). |
| `covers` | Rules of nested entries whose consequences the policy already states (a worktree's `.git` and project structure). Validated; never protected content. |
| `explanation` | Human-readable consequences. |

### Disposition

Ordered by restrictiveness (`Disposition::restrictiveness`, explicit):

| Disposition | Meaning |
|---|---|
| `protected` | Sensitive, authoritative or potentially irreplaceable. |
| `retain` | Expected to be preserved during normal cleanup. |
| `unknown` | Insufficient evidence to assess removal. |
| `tool-managed` | The tool has a supported mechanism that should be used instead. |
| `conditional` | Removal requires additional validation (the preconditions). |
| `regenerable` | Can be regenerated under documented conditions. |

`regenerable`, `conditional` and `tool-managed` are *affirmative*: they
describe how removal could be considered, always with preconditions.
`protected` and `retain` are *restrictive*. None of them is a permission.

Deviation from the proposal: `unknown` sits between the restrictive and the
affirmative dispositions, so that combining a qualified policy with an
unqualified label can never yield anything affirmative.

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
`live-identity-revalidated`, `information-loss-acknowledged`, and three
added by this work:

* `complete-observation`: parts of the subtree were unreadable, not scanned
  or skipped; they must be observed before anything is concluded about
  them;
* `classification-confirmed`: the label is inferred, not recognized;
* `layout-verified`: the policy's evidence is a convention only.

Preconditions are distinct from evidence (what the classification and the
policy rest on) and from the disposition. They are requirements for a
future planner, not facts this layer can check: it never inspects
processes, Git state or the live filesystem.

### Evidence

| Status | Meaning |
|---|---|
| `source-confirmed` | Established from applicable source code at a pinned revision. |
| `documented` | Stated by official documentation. |
| `experimentally-observed` | Reproduced in a controlled environment. |
| `conventional` | An established layout convention. |
| `unverified` | Insufficient supporting evidence. |

A source-confirmed *classification* is not a source-confirmed *cleanup
behaviour*: each policy cites the evidence for its consequences, and the
research documents name the code paths.

## Resolution

`Assessor::new(result, classification, registry, tools, cancelled)`
prepares one scan result; `Assessor::assess(entry)` returns an
`Assessment { disposition, impacts, preconditions, mechanism, applied,
reasons }`.

**On demand, sparse.** The assessor stores a few words per *directly
labelled* entry (the classification index is already sparse): the nearest
labelled ancestor, the covering policy, the entry's own contribution and a
fold of everything labelled below it. Nothing is allocated per scanned
entry. Every other entry is resolved when asked by walking to its nearest
labelled ancestor and folding that ancestor's labelled children that lie
below it. Preparation checks cancellation every 4096 labelled entries.

For one entry:

1. **Labels.** `Classification::effective` gives the primary label and
   every complementary or conflicting one (both layers, alternatives).
   No label: `unknown` (`Unclassified`).
2. **Qualification of each label.**
   * No policy for the rule: `unknown` with `unknown-consequences`
     (`NoPolicy`).
   * A restrictive policy (`protected`, `retain`) applies **as declared**,
     whatever the confidence, provenance or inheritance: weak evidence may
     make an assessment more restrictive, never less.
   * An affirmative policy is degraded by everything the evidence does not
     establish, in this order:
     * provenance `anchor-outside-scan` or `location-outside-scan`:
       `unknown` (`Contextual`);
     * confidence `ambiguous` (every conflicting alternative is
       ambiguous): `unknown` (`Ambiguous`);
     * inherited from an ancestor: at least `conditional` (`Inherited`);
       for a `whole` policy add `application-inconsistency`; if the
       provider's own label is not recognized, add
       `classification-confirmed`;
     * direct and `inferred`: at least `conditional` plus
       `classification-confirmed` (`Inferred`);
     * evidence weaker than an observation: at least `conditional` plus
       `layout-verified` (`WeakEvidence`);
     * versions `unstated`, or a `range` whose tool version is not in the
       `ToolContext`: at least `conditional` plus `tool-version-established`
       (`UnknownVersion`); a known version outside the range: `unknown`
       (`VersionOutOfRange`).
3. **Combination.** The most restrictive contribution wins; impacts and
   preconditions are unioned; policies with different dispositions add a
   `Conflict` reason. Nothing is ever lowered.
   * Labels covered by the enclosing policy (`covers`) are stated by that
     policy, which reaches the entry as an inherited label (`Covered`).
   * Inherited *structural* labels (project roots, tool homes) say where
     the entry is, not what it is; they carry no consequences when
     another label describes the entry.
4. **Descendants.** Every labelled entry below contributes its own
   qualified labels (as direct evidence about itself). If the strictest is
   `unknown`, `retain` or `protected`, the entry is at least that
   (`Descendants`, with a count and the first such entry in path order).
   Impacts and preconditions below are unioned in.
5. **The entry itself.** No metadata: at least `unknown`. A placeholder
   the scan did not enter (excluded, other filesystem, already visited): at
   least `unknown` (`NotExamined`). An incomplete subtree (unreadable, not
   scanned or skipped parts): at least `conditional` plus
   `complete-observation` and `no-protected-descendants` (`Incomplete`). A
   mount point: at least `conditional` plus `complete-observation`. A
   symbolic link (`SymbolicLink`) and shared storage (`SharedAllocations`:
   a hard-linked file, or a directory whose unique bytes are below its
   allocated bytes) are reported.
6. **Derived requirements.** Every affirmative result requires
   `live-identity-revalidated`; any loss requires
   `information-loss-acknowledged`; `unknown` always carries
   `unknown-consequences`.
7. **Mechanism** is reported only for an affirmative result whose own
   policies all name the same mechanism.
8. Reasons are sorted by a key independent of node ids and deduplicated.

## Invariants

| # | Invariant | Enforced by |
|---|---|---|
| 1 | Unknown evidence never produces unconditional cleanup eligibility. | No policy → `unknown`; every affirmative result carries `live-identity-revalidated` (step 6); `unknown` sits above every affirmative disposition. Tests P1, P15. |
| 2 | Ambiguous classification cannot silently become affirmative. | Ambiguous labels (and every conflicting alternative) give `unknown`. Test P4. |
| 3 | A parent policy cannot override a protected descendant. | Descendant fold (step 4) with `at_least`; the registry rejects covering a protected policy. Tests P3, P11, `protected_content_always_dominates_every_ancestor`. |
| 4 | A recognized classification does not imply a qualified policy. | Binding is by rule id; most rules have none and resolve to `unknown`. Test P1. |
| 5 | Incomplete observations cannot establish the absence of protected content. | `complete-observation` and `no-protected-descendants` on any incomplete subtree; protected content that *was* observed still wins. Tests P10, P11. |
| 6 | Contextual classification cannot establish that an enclosing artifact is eligible. | Non-observed provenance turns an affirmative policy into `unknown`. Test P7. |
| 7 | Policy resolution cannot create authorization. | There is no permission field; the assessor takes only shared references; every affirmative result has preconditions only a planner can establish. Tests P16 and the invariant sweep. |

Conflicts are resolved conservatively without blocking legitimate future
cleanup: the affirmative policy stays visible in `applied` with its own
contribution, and the reasons say exactly which evidence is missing
(confirm the classification, establish the version, observe the rest), so
a planner can establish it rather than guess.

## Edge cases

| Case | Behaviour |
|---|---|
| Direct vs inherited label | Inherited affirmative → at least `conditional`; restrictive applies as declared. |
| Contextual label (narrow scan) | Affirmative → `unknown`; restrictive applies. |
| Ambiguous / conflicting classification | Affirmative → `unknown`; `Conflict` names the policies. |
| Unknown tool version | `tool-version-established`; out-of-range version → `unknown`. No version detection exists yet: `ToolContext::unknown()` is the only context in production use. |
| Unverified layout | Conventional evidence caps at `conditional` with `layout-verified`; the registry rejects a regenerable policy on it. Inferred rules add `classification-confirmed`. |
| Incomplete scan | `complete-observation` + `no-protected-descendants`, at least `conditional`. |
| Nested artifacts | Each labelled entry below contributes; affirmative ones only add their impacts and preconditions. |
| Protected descendants | Always dominate. |
| Overlapping roots | A nested root's placeholder in the covering tree is skipped, so the covering artifact is incomplete; the nested tree is assessed on its own. Covered and duplicate roots share one entry, so one assessment. |
| Hard links | `SharedAllocations`; the disposition is unchanged (removing one link frees nothing, a sizing matter for the planner). A directory's sharing with paths outside the scan is not visible. |
| Symbolic links | Never followed; classification never labels a link directly, so a link only inherits (at most `conditional`). The assessment describes the link, not its destination. |
| Filesystem boundaries | A mount point adds `complete-observation`; another filesystem's placeholder is `NotExamined`. |
| SQLite auxiliary files | `-wal`, `-shm` and `-journal` siblings carry no rule of their own, so they resolve to `unknown`; database policies state that the files are one unit. |

## Registry validation

`Registry::new` rejects a table where:

* a policy names an unknown rule, binds a rule already bound, repeats an
  id, binds nothing, declares `unknown`, or has no evidence;
* a `regenerable` policy rests on evidence weaker than
  `experimentally-observed`;
* an affirmative policy does not require `live-identity-revalidated`;
* a policy states a loss without requiring `information-loss-acknowledged`;
* a `tool-managed` policy names no mechanism;
* a cover names a protected policy's rule, a rule without a policy that is
  not structural, or a policy whose impacts or preconditions the coverer
  does not include; or a protected policy declares covers.

Unit tests also check that every credentials, mail, messages, backup,
documents and cloud rule is protected, that no session, history, memory,
configuration or workspace rule is regenerable, that every memory rule is
restrictive, that no policy text uses permission vocabulary, and that every
policy and evidence key is documented here and in the source inventory.

## Policy inventory

Rules not listed have no policy and resolve to `unknown`.

| Policy | Disposition | Rules | Impacts | Preconditions | Mechanism | Evidence | Versions |
|---|---|---|---|---|---|---|---|
| `credentials` | protected | `claude.credentials`, `codex.auth`, `rust.cargo-credentials`, `jvm.maven-security` | authentication reset, permanent loss | loss acknowledged | — | `claude-code-docs`, `codex-source`, `credential-files` | stable |
| `ai.user-instructions` | protected | `claude.instructions`, `codex.instructions` | permanent loss | loss acknowledged | — | `claude-code-docs`, `codex-source` | stable |
| `ai.memories` | protected | `claude.auto-memory`, `codex.memories` | permanent loss | loss acknowledged | — | `claude-code-docs`, `codex-source` | unstated |
| `ai.user-extensions` | protected | `claude.skills`, `claude.commands`, `claude.agents`, `codex.skills`, `codex.prompts` | permanent loss | loss acknowledged | — | `claude-code-docs`, `codex-source` | unstated |
| `ai.settings` | protected | `claude.settings`, `claude.global-config`, `claude.config-dir-global-config`, `codex.config`, `claude-desktop.config` | configuration reset, authentication reset, permanent loss | loss acknowledged | — | `claude-code-docs`, `claude-code-experiment`, `codex-source` | unstated |
| `personal-data` | protected | `personal.documents`, `personal.desktop`, `personal.downloads`, `personal.pictures`, `personal.movies`, `personal.music`, `personal.mail`, `personal.messages`, `personal.device-backups`, `cloud.icloud-drive`, `cloud.provider-storage` | permanent loss | loss acknowledged | — | `macos-conventions` | stable |
| `ai.transcripts` | retain | `codex.sessions`, `codex.archived-sessions` | session history loss, permanent loss, application inconsistency | application stopped, loss acknowledged | archive or delete the thread in Codex | `codex-source` | codex 0.174 |
| `ai.prompt-history` | retain | `claude.history`, `codex.history` | session history loss | loss acknowledged | — | `claude-code-docs`, `codex-source` | unstated |
| `claude.user-work` | retain | `claude.plans`, `claude.tasks`, `claude.uploads` | permanent loss | loss acknowledged, no active session | `cleanupPeriodDays` | `claude-code-docs` | claude-code 2.1 |
| `ai.config-backups` | retain | `claude.backups` | recovery checkpoint loss | loss acknowledged | keeps five newest | `claude-code-docs`, `claude-code-experiment` | claude-code 2.1 |
| `codex.state-db` | retain | `codex.state-db` | session history loss, permanent loss, application inconsistency | application stopped, loss acknowledged | — | `codex-source` | codex 0.174 |
| `claude-desktop.web-storage` | retain | `claude-desktop.local-storage`, `claude-desktop.indexeddb` | authentication reset, configuration reset, permanent loss | application stopped, loss acknowledged | — | `electron-convention` | unstated |
| `claude.project-config` | retain | `claude.project-config` | configuration reset | — | — | `claude-code-docs` | unstated |
| `git.repository` | retain | `git.repository` | uncommitted changes loss, permanent loss | loss acknowledged | — | `git-docs` | stable |
| `claude.transcripts` | tool-managed | `claude.sessions` | session history loss, recovery checkpoint loss, permanent loss | no active session, loss acknowledged, identity revalidated | `claude purge <project path>` | `claude-code-docs`, `claude-code-experiment` | claude-code 2.1 |
| `claude.file-history` | tool-managed | `claude.file-history` | recovery checkpoint loss | no active session, loss acknowledged, identity revalidated | `cleanupPeriodDays` | `claude-code-docs` | claude-code 2.1 |
| `claude.legacy` | tool-managed | `claude.legacy-todos`, `claude.legacy-statsig` | permanent loss | loss acknowledged, identity revalidated | retention sweep | `claude-code-docs` | claude-code 2.1 |
| `ai.shell-snapshots` | tool-managed | `claude.shell-snapshots`, `codex.shell-snapshots` | application inconsistency | no active session, identity revalidated | removed on exit / after three days | `claude-code-docs`, `codex-source` | unstated |
| `codex.logs-db` | tool-managed | `codex.logs-db` | permanent loss, application inconsistency | application stopped, loss acknowledged, identity revalidated | ten-day retention | `codex-source` | codex 0.174 |
| `claude.plugins` | tool-managed | `claude.plugins` | network download, configuration reset, application inconsistency | application stopped, identity revalidated | `claude plugin` | `claude-code-docs`, `claude-code-experiment` | claude-code 2.1 |
| `codex.plugins` | tool-managed | `codex.plugins` | network download, application inconsistency | application stopped, identity revalidated | `codex plugin uninstall` | `codex-source` | codex 0.174 |
| `node.npm-cache` | tool-managed | `node.npm-cache` | network download, temporary performance degradation | application stopped, identity revalidated | `npm cache verify` | `npm-docs` | stable |
| `ai.worktrees` | conditional | `claude.project-worktrees`, `codex.worktrees` | uncommitted changes loss, permanent loss, application inconsistency | worktree clean, ownership established, no active session, loss acknowledged, identity revalidated | `git worktree remove` | `claude-code-docs`, `codex-source` | unstated |
| `ai.debug-logs` | conditional | `claude.debug`, `codex.logs` | permanent loss | no active session, loss acknowledged, identity revalidated | — | `claude-code-docs`, `codex-source` | unstated |
| `ai.session-runtime` | conditional | `claude.session-env`, `claude.running-sessions`, `codex.tmp` | application inconsistency | application stopped, no active session, identity revalidated | — | `claude-code-docs`, `codex-source`, `codex-experiment` | unstated |
| `claude.paste-cache` | conditional | `claude.paste-cache` | session history loss | no active session, loss acknowledged, identity revalidated | `cleanupPeriodDays` | `claude-code-docs` | claude-code 2.1 |
| `claude-desktop.web-caches` | conditional | `claude-desktop.cache`, `claude-desktop.code-cache`, `claude-desktop.gpu-cache` | network download, temporary performance degradation | application stopped, identity revalidated, layout verified | — | `electron-convention` | unstated |
| `claude-desktop.logs` | conditional | `claude-desktop.logs`, `claude-desktop.logs-library` | permanent loss | application stopped, loss acknowledged, identity revalidated, layout verified | — | `electron-convention` | unstated |
| `codex.system-skills` | regenerable | `codex.system-skills` | temporary performance degradation | application stopped, identity revalidated | — | `codex-source` | codex 0.174 |
| `codex.caches` | regenerable | `codex.cache`, `codex.models-cache` | network download, temporary performance degradation | application stopped, identity revalidated | — | `codex-source` | codex 0.174 |
| `rust.target` | regenerable | `rust.target` | expensive recomputation | application stopped, identity revalidated | `cargo clean` | `cargo-book` | stable |

`codex 0.174` is the range `0.174.0 ≤ v < 0.175.0`; `claude-code 2.1` is
`2.1.335 ≤ v < 2.2.0`. With an unknown version (always, today) every
version-specific affirmative policy is at least `conditional` with
`tool-version-established`.

Why some hypotheses changed after research:

* **Claude Code transcripts** are `tool-managed`, not `retain`: Claude Code
  removes them itself after `cleanupPeriodDays` (default 30) and offers
  `claude purge`. They still state session-history and checkpoint loss,
  and auto memory inside them (`projects/*/memory`, never swept by the
  tool) is protected, so a scanned `projects` directory with memory is
  `protected` as a whole.
* **Codex transcripts** are `retain`: they are the authoritative thread
  record, the state database indexes them, and Codex deletes threads only
  through its lifecycle-locked delete path.
* **Debug logs** are `conditional`; the Codex log *database* is
  `tool-managed` (built-in ten-day retention).
* **Temporary execution data** is `conditional` (`ai.session-runtime`):
  live sessions depend on it. Shell snapshots are `tool-managed`: both tools
  remove them.
* **Application caches** are `regenerable` only where the source shows how
  they are recreated (Codex caches, bundled skills, Cargo `target`). The
  Claude Desktop browser caches rest on a convention and stay
  `conditional`.
* **Configuration backups** are `retain`: they are the only recovery path
  for `.claude.json`.
* **`git.repository`** is `retain`, not `protected`: a protected policy can
  never be covered, and a linked worktree's `.git` must be coverable by
  the worktree policy.

## Test matrix

| ID | Scenario | Test (`src/policy/tests.rs`) |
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
| P13 | Tool-managed cleanup mechanism | `p13_tool_managed_mechanism` |
| P14 | Deterministic resolution | `p14_resolution_is_deterministic` (and `tests/policy.rs` across worker counts) |
| P15 | Unknown-policy fallback | `p15_unknown_policy_fallback` |
| P16 | No I/O or mutation | `p16_evaluation_performs_no_io_and_no_mutation`, `tests/readonly.rs` |

Each scenario has a negative control.

## Performance

Measured with `benches/policy.rs`; figures and method in
[performance.md](performance.md#cleanup-policy).

## What a planner must add

Future proposals, not contracts (see
[research/cleanup-qualification.md](research/cleanup-qualification.md)):

* establish each precondition against the live system at planning time and
  again immediately before execution (identity `(dev, ino, birth time)`,
  no symbolic-link substitution, no running owner process, clean
  worktree, ownership);
* a version probe filling `ToolContext` (only with `--probe`, AGENTS.md
  principle 10);
* sizing from `unique` bytes, never `allocated` (hard links, APFS clones
  and snapshots free nothing);
* an explicit, reviewed exception to the read-only guard for the first
  mutating module.

## Limitations

* The layer cannot be better than the classification: a moved, unregistered
  tool directory has no labels and is `unknown`.
* `Stats` does not tell excluded, other-filesystem and already-visited
  placeholders apart below an entry; the reason says "incomplete".
* Version ranges are the releases the evidence was read for. Later releases
  are out of range until re-qualified.
* Policies for closed-source applications rest on conventions and stay
  conditional.
