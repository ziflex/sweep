# Development artifact classification

`sweep` measures storage. The classification layer says **what** the measured
storage is, as far as the evidence in the scan supports, and how sure it is. It
never says what may be deleted.

> **Recognition is not permission.** Nothing in this layer, the CLI output, the
> JSON or the explorer says that something is safe to delete, disposable,
> stale, unused or reclaimable. There is no such field, no cleanup suggestion,
> no age-based judgement and no command that acts on a label. A label tells you
> what a directory most likely *is*. Only you can decide whether you need it. See
> [accounting.md](accounting.md) for why even "reclaimable" cannot be derived
> from sizes.
>
> **Boundary with cleanup policy.** The policy layer ([policy.md](policy.md))
> consumes these labels by *rule id* and states the consequences and
> prerequisites of removal; it never feeds back into classification
> (`classify` does not import `policy`), a label's kind or confidence is never
> a cleanup claim, and a recognized label without a qualified policy resolves
> to `unknown`.

## Contents

1. [Design in one page](#design-in-one-page)
2. [Dimensions](#dimensions)
3. [Evidence and confidence](#evidence-and-confidence)
4. [Typed evidence](#typed-evidence)
5. [Registered locations and narrow scans](#registered-locations-and-narrow-scans)
6. [Precedence, layers and inheritance](#precedence-layers-and-inheritance)
7. [Project recognition](#project-recognition)
8. [Grouped storage accounting](#grouped-storage-accounting)
9. [Unclassified storage](#unclassified-storage)
10. [Uncertainty: what stays unknown](#uncertainty-what-stays-unknown)
11. [Command line: `sweep artifacts`](#command-line-sweep-artifacts)
12. [Explorer](#explorer)
13. [JSON](#json)
14. [Safety contract](#safety-contract)
15. [Adding or changing a rule](#adding-or-changing-a-rule)
16. [Rule inventory](#rule-inventory)
17. [Platforms](#platforms)
18. [Source and evidence inventory](#source-and-evidence-inventory)
19. [Known limitations](#known-limitations)

## Design in one page

* **Input.** The immutable `storage::ScanResult` and the resolved target
  registry (`classify::Locations`: the home directory and each registered
  target's resolved path). Nothing else: the engine does not list
  directories, read files, run tools (`git`, `cargo`, `npm`, ...) or touch the
  filesystem in any way. Project structure is found by exact child-name
  lookups in the in-memory tree (binary search over the name-sorted
  children), so "is there a `Cargo.toml` beside this `target`?" costs no I/O.
  Evidence is **typed**: a `Cargo.toml` must be a regular file whose metadata
  the scan read, a `CMakeFiles` a directory ([Typed evidence](#typed-evidence)).
* **Locations** resolve through the storage layer's one path contract
  (`storage::locate`): every tree and every requested root the scanner
  matched, most specific first, so overlapping and nested roots, recorded
  aliases and narrow scans rooted inside a registered location all resolve
  the same way ([Registered locations and narrow scans](#registered-locations-and-narrow-scans)).
* **Output.** A `classify::Classification`: a sparse, sorted list of the
  entries that carry a *direct* label (16 bytes each), valid for exactly one
  scan result (it records the generation it was built for). Every other entry
  is resolved by walking to its nearest labelled ancestors; the answer for an
  entry is a `classify::Effective` (a primary label and complementary ones,
  each with its evidence).
* **Independent of the storage model.** It refers to entries by `NodeId`. The
  scanner, the arena and the JSON of the existing commands are unchanged.
* **Deterministic.** The result depends only on the scan result, the locations
  and the rule table, never on worker count, scheduling, hash order or the
  order in which rules matched. Rules are compiled Rust data in a fixed
  order; ties are broken by that order. A test builds the same tree in two
  insertion orders and compares every label.
* **Cancellable.** `classify` and `Summary::compute` take a cancellation
  predicate (checked every 4096 directories or entries) and stop when it
  fires (`classify` returns `None`, `Summary::compute`
  `ComputeError::Cancelled`); no partial index is ever returned.
* **Bound to one scan result.** A `Classification` records the
  `ScanIdentity` of the result it was built from
  ([architecture.md](architecture.md#scan-identity)); `Summary`,
  `unclassified_locations`, `Analysis`, the `artifacts` report, the
  explorer and the policy assessor accept it only for that same result
  (`belongs_to`), and refuse any other with `ComputeError::Mismatch` (or
  `AssessError::Mismatch`), whatever its entry count, root paths or
  generation. Clones and shared (`Arc`) copies keep the binding.
* **No plugins, no database, no async, no scripting.** Adding a rule means
  adding a line to `src/classify/rules/` (see
  [Adding or changing a rule](#adding-or-changing-a-rule)).

Module map (`src/classify/`):

| Module | Role |
|---|---|
| `model` | The vocabulary: `Ecosystem`, `Kind`, `Confidence`, `Basis`, `Scope`, `Layer`, `Marker`, `Place`, `Rule`. Pure data. |
| `rules` | The rule tables (`ai`, `dev`, `macos`, `project`). Pure data plus the tests that keep this document complete. |
| `engine` | `classify()`: registered-location resolution over the result's entry points, one preorder walk over the scan's directories for project structure, conflict resolution. |
| `index` | `Classification`: the sparse index, `effective()` (labels and evidence of any entry), `primary()`. |
| `summary` | `Summary::compute()`: grouped accounting (`groups_where`, selector-aware inclusive figures, `contributors`); `unclassified_locations()`. |

## Dimensions

A label is not one string. Each rule states, separately:

| Dimension | Values | Meaning |
|---|---|---|
| **Ecosystem** (tool) | `codex`, `claude`, `rust`, `go`, `node`, `jvm`, `python`, `cpp`, `apple`, `homebrew`, `testing`, `ide`, `git`, `macos`, `personal`, `cloud`, `generic` | Whose artifact it is. |
| **Kind** (artifact kind) | `build`, `cache`, `dependency`, `toolchain`, `log`, `session`, `history`, `config`, `credentials`, `memory`, `plugin`, `temp`, `output`, `workspace`, `state`, `app-data`, `backup`, `mail`, `messages`, `cloud`, `documents`, `project`, `source`, `repository`, `platform`, `home` | What role it plays. Kinds name roles, never advice. |
| **Basis** (evidence) | `registered-location`, `layout`, `project-marker`, `naming-convention` | Which kind of evidence matched. |
| **Confidence** | `recognized`, `inferred`, `ambiguous` | How strongly the evidence supports the label (below). |
| **Scope** | `entry`, `subtree` | Whether the label describes only the matched entry (a file such as `settings.json`) or everything below it (a directory such as `projects/`). |
| **Via** | `direct`, `inherited` (from which ancestor, how many levels up) | Whether a rule matched this very entry. |
| **Provenance** | `observed`, `anchor-outside-scan`, `location-outside-scan` | Whether the registered location behind a label was itself in the scan ([narrow scans](#registered-locations-and-narrow-scans)). |

`unclassified` is a first-class outcome, not an error: an entry no rule
describes has no label and is reported as such.

## Evidence and confidence

Evidence sources, strongest first (the `Basis` order):

1. **Registered location** (`registered-location`): the entry *is* the
   resolved path of a target in the registry (`~/.cargo`, `~/.claude`, ...).
   The path came from the environment, a configuration file or the built-in
   default (see [targets.md](targets.md)); it is evidence about where the tool
   keeps its data, not about the entry's contents.
2. **Layout within a registered location** (`layout`): a documented child of a
   registered location (`~/.cargo/registry`, `~/.claude/projects`), or a
   directory carrying the tool's own signature entries (the file
   `pyvenv.cfg`; the file `CMakeCache.txt` and the directory `CMakeFiles`),
   each of the documented kind ([Typed evidence](#typed-evidence)). Their
   contents are never read.
3. **Project marker** (`project-marker`): a conventional entry beside a
   project marker file (`target` beside `Cargo.toml`).
4. **Naming convention** (`naming-convention`): a name defined by a tool or a
   standard that users do not usually pick (`__pycache__`, `.pytest_cache`).
   Only ever `inferred` or `ambiguous`.

Confidence is derived from the evidence, never from the name alone:

| Confidence | When |
|---|---|
| `recognized` | The location is registered and was observed with its anchor, or the layout is documented by the tool (verified against its documentation or source; see the [source inventory](#source-and-evidence-inventory)), or the tool's own signature entries are present with the documented kinds (a `CACHEDIR.TAG` *file* in a `target` beside a `Cargo.toml` *file*). |
| `inferred` | A project marker or a naming convention supports it (`target` beside `Cargo.toml`), or the label is **inherited** from an ancestor, or the registered anchor or location lies outside the scan ([narrow scans](#registered-locations-and-narrow-scans)). An inherited label is never stronger than `inferred`: it says nothing about the entry itself. Layouts whose evidence was not verified (`codex-unverified`, `electron-convention`) are capped at `inferred`. Missing or wrongly typed corroboration never raises a label to `recognized`. |
| `ambiguous` | The evidence is weak or conflicting: a name that is specific to one tool but has no project marker (`node_modules` without `package.json`), or two equally specific rules of different ecosystems or kinds match (`target` beside both `Cargo.toml` and `pom.xml`). All conflicting rules are kept as alternatives, reported next to the primary one; the primary is the first in rule order, deterministically. |

What is **never** evidence, alone or in combination:

* a file extension, a modification time, an access time or an age;
* a generic word: `target`, `build`, `dist`, `out`, `cache`, `tmp`, `logs`,
  `bin`, `coverage` and `.cache` are not classified without a project marker
  or a registered location (tests pin each of them);
* the content of any file. Names are compared as bytes, exactly: no UTF-8
  conversion, no Unicode normalisation, no case folding. Names that merely
  contain a marker (`Cargo.toml.bak`, `cargo.toml`) are not markers.

## Typed evidence

A name is not evidence on its own: the scan must also have established what
kind of entry it is. Every rule says which kind of entry it **describes**
(`Rule::entry`), and every marker, signature entry and corroborating child
says which kind it must be (`Expect`). Two predicates apply them:

| Predicate | Used for | Holds when |
|---|---|---|
| `Expect::describes` | the entry a rule labels (a registered location, a `target` beside a marker, a named or signature directory, a project root) | the entry's metadata was read (`lstat` succeeded) and its kind is one of the expected kinds; **any scan state** (an unreadable build directory is still a directory) |
| `Expect::evidences` | markers, signature entries, corroborating children | as `describes`, and the entry is not **excluded** by policy (an excluded entry is outside the requested scope); unreadable and not-scanned *directories* qualify (their own kind was observed, their contents are not needed) |

* Kinds are `file` (a regular file), `directory`, or `file or directory`.
  A **symbolic link** never satisfies either predicate and is never followed
  to its destination; neither do sockets, devices and entries of unknown
  kind.
* An entry whose metadata could not be read has only the kind its directory
  listing reported. That is not enough: it never satisfies a predicate.
* The engine never reads a file to check a signature. A `CACHEDIR.TAG` *file*
  corroborates; its contents are not compared with the standard header.

Expected kinds of every marker and evidence entry:

| Evidence | Expected kind | Used by |
|---|---|---|
| `Cargo.toml`, `go.mod`, `package.json`, `pnpm-workspace.yaml`, `pom.xml`, `build.gradle`, `build.gradle.kts`, `settings.gradle`, `settings.gradle.kts`, `pyproject.toml`, `CMakeLists.txt`, `Package.swift` | file | project markers |
| `.git` | file or directory | project marker (a directory in a clone, a file in a linked worktree) |
| `pyvenv.cfg`, `CMakeCache.txt` | file | signatures (`python.venv`, `cpp.cmake-build`) |
| `CMakeFiles` | directory | signature (`cpp.cmake-build`) |
| `CACHEDIR.TAG`, `.rustc_info.json`, `.package-lock.json`, `.yarn-integrity`, `lcov.info`, `coverage-final.json`, `index.html`, `status.json` | file | corroboration (`rust.target`, `node.node-modules`, `node.coverage`, `python.htmlcov`) |
| `classes`, `maven-status`, `maven-archiver`, `libs`, `tmp`, `.bin`, `.pnpm`, `lcov-report` | directory | corroboration (`jvm.maven-target`, `jvm.gradle-build`, `node.node-modules`, `node.coverage`) |

Expected kinds of the described entries (enforced for every rule by the unit
test `described_entry_kinds_are_audited`):

* registered locations and layouts with `entry` scope are **files**
  (`history.jsonl`, `settings.json`, `CLAUDE.md`, `.credentials.json`,
  `.claude.json`, `claude_desktop_config.json`, `config.toml`, `auth.json`,
  `credentials.toml`, `settings.toml`, `gradle.properties`, `settings.xml`,
  `settings-security.xml`);
* every other rule describes a **directory**, except `git.repository`
  (`.git`), which describes a file or a directory.

A documented path occupied by an entry of another kind (a file where
`~/.claude/projects` is documented, a directory named `settings.json`, a
symbolic link) gets no label from that rule; it keeps what it inherits from
its ancestors, and the rejection is counted in `BuildStats::rejected`.

Typed evidence changes what existing rules match, so it is **ruleset
version 2**. Ruleset version 4 additionally requires target discovery to report
`Source::Env` for the nested Claude global configuration file, even when
the explicit override resolves to the default directory.

Classification confidence and measurement completeness are separate: a
`target` directory that could not be read, beside a `Cargo.toml` file, is
`rust.target` (`inferred`: nothing inside could corroborate it), and its
figures are lower bounds.

## Registered locations and narrow scans

A registered location is a pattern: the resolved path of its anchor
(`classify::Locations`, from target discovery: environment, configuration
files, defaults) followed by the documented layout (`projects`,
`*/*/C`, ...). The classifier compares it, component by component and byte
for byte, with every **entry point** of the scan result
(`storage::locate::EntryPoints`: every tree at its root path, and every
requested root the scanner matched to an entry, at its resolved path),
most specific first. The central invariant is that **classification reflects
the evidence in the whole scan result, not incidental traversal boundaries or
the requested-root configuration**: the same observations give the same
labels whichever roots were requested, in whatever order.

Two questions are answered separately.

### Which entry is the location? (authoritative identity)

* **An entry point at or above the location** descends the rest of the
  pattern (`*` fans out over the children). A failed descent does not stop
  the search: the next entry point is tried, so
  `sweep artifacts ~ ~/Library --exclude Library` resolves
  `~/Library/Caches` through the independently scanned `~/Library` tree, not
  through the excluded placeholder in the `~` tree.
* The first, most specific entry point to resolve a spelling of the location
  decides its entry. An entry point that reaches a *different* entry for the
  same spelling (the covering tree's excluded or other-filesystem
  placeholder) is discarded: it never supersedes an independently scanned
  entry. An entry point that reaches the *same* entry (a covered requested
  root, or an alias the scanner recorded by identity) is not discarded: it is
  further observation of that entry.
* Different spellings are the same location only through the scanner's
  recorded identity match (a duplicate or covered requested root); never
  through text.

### How well was it observed? (evidence aggregation)

For each rule and each authoritative entry, the **strongest provenance among
the entry points that reached it** applies. Provenance precedence
(`Provenance::strength`):

| Provenance | Strength | Meaning | Confidence |
|---|---|---|---|
| `observed` | strongest | Some entry point at or above the anchor reached the entry: the anchor and the layout below it were observed. | the rule's |
| `anchor-outside-scan` | reduced | The labelled entry is in the scan, but every entry point that reached it lies below its anchor (`sweep artifacts ~/.claude/projects`). | at most `inferred` |
| `location-outside-scan` | contextual | The scan is rooted inside the location; the label is context for the tree root, not an observed entry. | at most `inferred` |

So `sweep artifacts ~/.claude ~/.claude/projects` (a covered, redundant
second root) classifies `~/.claude/projects` exactly like
`sweep artifacts ~/.claude`: `recognized`, `observed`. Adding or removing
redundant roots, or reordering roots, never changes a label while the
observations are equivalent.

Precedence applies **within one rule and one authoritative entry**. It does
not combine observations of different entries, does not decide between
different rules (rule precedence and conflicts are
[unchanged](#precedence-layers-and-inheritance)), never raises a rule's own
confidence (a rule that is itself unverified stays `inferred`) and never
turns inferred or ambiguous evidence into `recognized`.

### Direct recognition and contextual attribution

* **Direct recognition** asks whether an observed entry *is* the registered
  location: it must have scanned metadata of the kind the rule describes (a
  directory for `projects`, a regular file for `history.jsonl`). These typed
  predicates are unchanged: a regular file where a directory location is
  documented is not that location, and neither is a symbolic link.
* **Contextual attribution** asks whether a materialized scan root *lies
  inside* a subtree location that is not in the scan (`sweep artifacts
  ~/.claude/projects/p1`, or `.../p1/session.jsonl`). The root receives the
  deepest enclosing subtree location's label as context
  (`location-outside-scan`, at most `inferred`), and its contents inherit it.
  Attribution is to a descendant, so the root does not need the location's own
  kind: any scanned **regular file or directory** qualifies
  (`Expect::CONTEXT_ROOT`).

| Scan root | Label |
|---|---|
| `~/.claude` | Claude home, `recognized`, `observed` |
| `~/.claude/projects` | Claude sessions, `inferred`, `anchor-outside-scan` |
| `~/.claude/projects/p1` | Claude sessions, `inferred`, `location-outside-scan` |
| `~/.claude/projects/p1/session.jsonl` | Claude sessions, `inferred`, `location-outside-scan` |
| `~/.codex/sessions/2026/session.jsonl` | Codex sessions, `inferred`, `location-outside-scan` |
| `~/.cargo/registry/src/pkg/src/lib.rs` | Cargo registry, `inferred`, `location-outside-scan` |
| `~/misc/notes.txt` | unclassified |

Boundaries of contextual attribution:

* **Only subtree rules** give context. An entry-scoped rule describes its own
  entry alone: a root below `~/.claude/history.jsonl` gets the enclosing
  Claude home's context, never `claude.history`.
* **The deepest location** wins, as inheritance would choose in a broad scan;
  a label that lands on the root directly (direct recognition) suppresses
  context. A registered location occupied by an entry of the wrong kind is
  rejected as that location (`rejected` in the build statistics) and is only
  a child of the enclosing location, like in a broad scan.
* **Symbolic links** are never followed and never receive context; **entries
  of unknown or other kind** and **entries without scanned metadata** prove
  nothing and receive none. The scan state does not matter: an unreadable
  file or directory root is still an established file or directory
  (its figures are a lower bound). Roots are never policy-skipped: exclusion
  applies to listed children, and an excluded entry is a placeholder that is
  not evidence.
* **No fabricated entries.** The unobserved ancestors are not invented, no
  metadata is assumed for them, and nothing is traversed or read again.
* **Project rules are unchanged.** Project structure needs its marker in the
  scan; a file root has no siblings, and a directory root is walked as before.

**Accounting boundary.** A contextual label attaches to the materialized root
and the figures are that root's own observed storage: the file's bytes, or
the scanned subtree. They are not a measurement of the enclosing artifact
(`sessions` holds more than one transcript), and the root is not proof that
the enclosing location was observed. Reports say so: `provenance` in JSON,
`context only: location outside the scan` or `anchor outside the scan` in
the text report, and the explorer's *Provenance* detail. Groups still
reconcile with the scan totals.

What none of this does: expand the scan, look at the filesystem, read a
configuration file, follow a symbolic link, invent a project marker, or treat
two spellings as the same location.

**Opaque context.** A narrow scan inside an opaque location (a Cargo
registry, a Go module cache, DerivedData) carries that location's opaque
label, so project discovery does not start there: packaged manifests are
not the user's projects. The same holds for an opaque tool-defined *name* in
the scan root's resolved path (`.../node_modules/dep`, `.../__pycache__/x`):
the ancestors of a resolved root path are directories whose names the
scanner resolved, so the name is observed context (the label keeps the
naming rule's confidence, at most `inferred`). Like registered locations,
the context applies to a root that is an established regular file or
directory (`.../node_modules/dep/index.js` scanned alone), and only subtree
rules give it.

**Project structure is not inferred from outside.** Project rules need their
marker in the scan. A scan of `proj/target` whose `Cargo.toml` lies outside
gets no project or build-output label.

## Precedence, layers and inheritance

An entry can be explained twice: *where* it lives (a location rule: a
registered location, a layout below one, or an agent tool directory inside
any project) and *which project structure* explains it (a project rule). The
two are separate **layers**: an entry has at most one direct label per layer
and the layers complement each other (`target` inside a Claude Code agent
worktree is both Rust build output and, as a second label, part of
`claude.project-worktrees`).

For one entry and one layer, if several rules match directly, the most specific
basis wins (`registered-location` > `layout` > `project-marker` >
`naming-convention`); equally specific rules of a different ecosystem or kind
are a conflict (the label becomes `ambiguous`, see above).

For an entry **without** a direct label in a layer, the label is *inherited*
from the nearest ancestor that has one with `subtree` scope; `entry`-scope
labels never leak to children. The **primary** label of an entry is the one
with the lowest total order
`(levels above the entry, basis rank, rule order)`: direct evidence beats
inherited evidence, nearer ancestors beat farther ones, then the basis, then
rule order. The remaining labels are complementary and are reported as such.
This single order is used by `Classification::effective`, the grouped
accounting and the explorer, and a test checks that the accounting walk and
`effective` give the same primary label on every entry of a fixture.

Rules marked **opaque** stop project discovery below them: a dependency store,
a build output or a cache holds other projects' files, which are not projects
of the user (`~/.cargo/registry/src/.../serde/Cargo.toml` does not make
`serde` a project, and its `target` is not classified as one).

## Project recognition

A project marker is the existence of a conventional file name among a
directory's children:

| Marker | Project root label |
|---|---|
| `Cargo.toml` | `project.rust` |
| `go.mod` | `project.go` |
| `package.json`, `pnpm-workspace.yaml` | `project.node`, `project.pnpm-workspace` |
| `pom.xml` | `project.maven` |
| `build.gradle`, `build.gradle.kts`, `settings.gradle`, `settings.gradle.kts` | `project.gradle*` |
| `pyproject.toml` | `project.python` |
| `CMakeLists.txt` | `project.cmake` |
| `Package.swift` | `project.swiftpm` |
| `.git` | `project.git` |

A marker is evidence of project *structure*, not of ownership of every
descendant: project-root labels are `entry` scope, so the files of a project
are not all "Rust project files". Artifacts come from rules that name both the
artifact and the marker that gives it meaning (`target` beside `Cargo.toml`,
`node_modules` beside `package.json`, `build` beside `build.gradle[.kts]`).

* **Nested projects and monorepos.** The walk visits every directory of the
  scan (outside opaque areas), so each package of a workspace is recognized
  with its own markers; a directory with several markers gets the root rule of
  the first marker in table order (a deterministic tie-break), and each
  artifact rule looks for the markers it needs, so `mono/crates/core/target`
  and `mono/packages/web/node_modules` are both found.
* **Generated directories are leaves of discovery.** Below an opaque
  artifact, markers are ignored (`node_modules/dep/package.json` is not a
  project).
* **Git.** `.git` is a marker; classification never runs `git`. Worktrees
  (where `.git` is a file) are labelled by name only; their lifecycle is out
  of scope.
* **Symbolic links** are never followed and never classified as the directory
  they point to: a link named `target` is a link.

## Grouped storage accounting

`classify::Summary` folds a classified scan into groups. It reuses the scan's
own figures (per-entry allocated, logical and unique bytes, `Node::counted`
for unique attribution, `Stats` for subtrees); it computes no new size, reads
nothing, and walks the in-memory tree once.

Definitions:

* **Exclusive** (the default, the figure in every table): each examined
  entry's *own* bytes belong to exactly one group, the group of its primary
  label, or to *unclassified*. For any partition (ecosystem, kind, location
  rule, confidence) the groups plus the unclassified storage **add up to the
  scan totals** (allocated, logical and unique). Nothing is counted twice,
  however artifacts nest.
* **Inclusive** is the subtree figure of an artifact root (root-oriented). A
  group's inclusive total is computed for the report being made: it sums the
  roots that **participate** in it (primary on their entry, accepted by the
  `--ecosystem`/`--kind` selector, and structural ones only when their kind
  is asked for) and have **no participating ancestor root in the same
  group**. A nested root of the same group is not counted twice, and a root
  whose ancestor was filtered out is still counted (with `--kind session`,
  `~/.claude/projects` counts although `~/.claude` (state) is not in the
  report). An inclusive figure can contain bytes attributed to other groups,
  and the inclusive figures of different groups overlap. They are never
  summed.
* **Artifact count** is the number of participating roots of the group (by
  the root's own label and confidence); an inherited label is not an
  artifact.
* **Contributors** (entry-oriented): the labelled entries an exclusive figure
  comes from. Each provider's attributed bytes are split by the *effective*
  confidence of the entries it labels: its own entry at its own confidence,
  the entries inheriting its label at most `inferred`. So a `recognized`
  `~/.claude/projects` contributes its own directory entry to the
  `recognized` group and its transcripts to the `inferred` group: one
  provider, two groups, no byte in both. `Summary::contributors` lists the
  providers of any group, structural ones included, and their figures add up
  to the group's exclusive figure exactly (a test checks every partition and
  several selectors). The confidence group's *artifact count* can be zero
  while it has contributors: that is the difference between the
  root-oriented and the entry-oriented view, not a contradiction.
* **Unique** is the scan's attribution (docs/accounting.md): the first path
  in scan order owns an allocation identity. A hard link with paths in two
  groups counts its *allocated* bytes in both (per path, as `du` does) and
  its *unique* bytes only in the group of the first path. The classification
  does not recompute identities.
* **Incomplete data.** Unreadable and not-scanned entries are counted in the
  group they belong to and make its figures a **lower bound** (`incomplete`
  counts them); policy-skipped entries (excluded, other filesystem, already
  visited) contribute no size and are counted as `skipped`. A group is never
  reported as smaller than what was read, and unread storage is never turned
  into zero or "empty". An interrupted scan marks the whole summary
  incomplete.
* **Not provided:** "reclaimable". Sizes cannot tell what deleting would free
  (clones, snapshots, links from outside the scan; accounting.md).

## Unclassified storage

`Summary::unclassified()` is the storage no label describes. It is reported as
its own line, never forced into a category. To make it actionable,
`unclassified_locations` lists the directories where unclassified storage sits:
entries whose unclassified subtree is at least a minimum size, except those
where a single child holds 90% or more of it (the row is then that child, or
deeper). Rows nest, so they are a discovery aid and not a partition.

## Uncertainty: what stays unknown

* A registered location that neither is in the scan nor contains a scan root
  labels nothing: absence from the scan is not evidence about the disk (it
  may be excluded, outside the scanned roots, or on another filesystem).
  Context from a location outside the scan is labelled as such
  (`anchor-outside-scan`, `location-outside-scan`) and capped at `inferred`.
* An unreadable, excluded or not-scanned directory can carry a label from what
  *is* known (its name beside a marker), but its contents are unknown: the
  label stays and the figures are lower bounds.
* Unknown layouts below a recognized home stay with the home's generic label
  (`claude.home`, `codex.home`: "other contents"); they are never given
  a specific name by guessing.
* Context that the scan does not include (a project marker outside the scanned
  roots) cannot be seen: a `target` directory whose `Cargo.toml` is outside
  the scan is unclassified.

## Command line: `sweep artifacts`

```bash
sweep artifacts [PATH...]              # default: your home directory
sweep artifacts ~/Developer --ecosystem rust,node --min-size 100MB
sweep artifacts --kind build,dependency --group-by kind
sweep artifacts ~ --unclassified       # where storage no rule describes sits
sweep artifacts ~ --json
```

It scans once (the same engine and traversal flags as `sweep scan`:
`--exclude`, `--workers`, `--probe`, `--no-progress` and, on macOS, `--cross-devices`),
classifies the immutable result and prints the grouped summary followed by the
artifact roots. Target discovery, existence checks and root resolution run on
the engine's pool. Interrupted traversal or classification can leave no report.
See [exit 130](json-output.md#exit-codes). A finished scan with unreadable
entries can still produce a report with lower bounds marked `≥`.

| Option | Effect |
|---|---|
| `--ecosystem a,b` / `--kind a,b` | Only artifacts of these ecosystems / kinds (names as in the rule inventory; unknown names are a usage error, exit 2). The summary then shows that part of the partition and says it is not the whole (`reconciles: false`). |
| `--min-size SIZE` | Hide artifacts below this allocated size; roots with unread parts always stay (they are lower bounds). |
| `--unclassified` | List the directories where unclassified storage sits instead of the artifacts. |
| `--group-by ecosystem\|kind\|location\|confidence` | The partition of the summary (default `ecosystem`). |
| `--top N` | Rows listed (default 20; `0` = all). Presentation only: it never truncates the scan or the totals. |
| `--json` | The `kind: "artifacts"` document ([JSON](#json)). |

Sample (the golden fixture, `tests/golden/artifacts.golden.txt`):

```text
Scanned 40 entries in 1.5s (INCOMPLETE - some locations could not be read); classified with 181 rules

Storage by ecosystem (each entry's own bytes are counted in exactly one group)
  ALLOCATED     LOGICAL ARTIFACTS  GROUP
     2.7 MB      2.7 MB         3  Rust
   500.0 KB    500.0 KB         1  Node.js
    63.1 KB     59.1 KB         3  Claude
 ≥ 266.4 KB  ≥ 250.2 KB            unclassified (no label describes it)
   ≥ 3.5 MB    ≥ 3.5 MB            TOTAL (equals the scan total)

Artifacts (7 of 7 shown; subtree sizes, which can include nested artifacts)
  ALLOCATED  CONFIDENCE  ECOSYSTEM/KIND   PATH
     2.0 MB  recognized  rust/build       ~/work/app/target
             Rust build output - project-marker evidence, rule rust.target, source cargo-book
   500.0 KB  inferred    node/dependency  ~/work/web/node_modules
             Installed Node.js dependencies - project-marker evidence, rule node.node-modules, source npm-docs
   408.2 KB  recognized  rust/cache       ~/.cargo/registry
             Cargo registry cache and sources - layout evidence, rule rust.registry, source cargo-book
   300.0 KB  ambiguous   rust/build       ~/work/mix/target
             Rust build output - project-marker evidence, rule rust.target, source cargo-book; conflicts with jvm.maven-target (ambiguous)
    63.1 KB  recognized  claude/state     ~/.claude
             Claude Code home directory (other contents) - registered-location evidence, rule claude.home, source claude-code-docs
    50.0 KB  recognized  claude/session   ~/.claude/projects
             Claude Code session transcripts - layout evidence, rule claude.sessions, source claude-code-docs
     4.1 KB  recognized  claude/config    ~/.claude/settings.json
             Claude Code settings - layout evidence, rule claude.settings, source claude-code-docs

Labels describe what a location is, with the evidence shown; they say nothing about whether it may be deleted.

Incomplete scan. Missing measurements are unknown. Figures marked ≥ are lower bounds.
  Try a narrower scan first. Sweep never requests elevated privileges.
      1  operation not permitted (EPERM) - possible sandbox, privacy or other system restriction
  e.g. ~/locked: open: operation not permitted
```

Reading it: the groups and the *unclassified* line add up to the scan total
(`TOTAL (equals the scan total)`); each artifact row shows the subtree size
(inclusive, so nested artifacts overlap) and, below it, the evidence: basis,
rule id and source key. `ambiguous` rows name the rule they conflict with.
`≥` marks lower bounds. Structural labels (a project directory, the home
directory) are accounted for in the groups but are not listed as artifacts
unless requested with `--kind project,home,source`.

## Explorer

The explorer classifies the finished scan on the query worker
(`Spec::Classify`, generation-tagged, latest-wins, cancelled when the result is
replaced or the session ends); until it arrives the other views work and the
Artifacts view says it is pending. A rescan drops the analysis with its result,
so a label can never describe a different scan. If classification fails
(a panic is caught and reported) the explorer keeps working without labels and
the Artifacts view says why.

* **Label column** (explorer listing from 80 columns; narrower terminals keep
  the existing columns and the details panel carries the label): `ecosystem/kind`, with
  `~` for inferred and `?` for ambiguous labels, `↳` for a label inherited from
  an ancestor and `+` when complementary labels exist. Plain data is blank.
* **Details** (`i`): `Label`, `Role` (ecosystem · kind), `Confidence`,
  `Evidence` (basis · rule id · source key), `Provenance` (matched this entry,
  or inherited from which ancestor and how many levels up) and one `Also` line
  per complementary label or alternative of an ambiguous label. Without a
  label: `none: no rule describes this entry`; while the analysis is pending:
  `classifying…`.
* **Filters** (`f`): Ecosystem, Role and *Unclassified only* join the existing
  filters. They change only what the listing shows, never totals.
* **Artifacts view** (`6`): groups by ecosystem (`g` cycles ecosystem, kind,
  location, confidence), with the number of *sources* (contributors) per
  group; `Enter` on a group lists the providers of its storage
  ([contributors](#grouped-storage-accounting)) with the bytes each
  contributes to the group, its subtree size and its own confidence (in a
  confidence group the latter can differ from the group's: a recognized
  directory's contents are inferred); structural providers (tool homes,
  project roots) are marked `*`. `Enter`
  on a root jumps to its location in the explorer, `Space` selects it through
  the existing selection model, `u` shows where unclassified storage sits,
  `Esc` goes back. Rows are precomputed when the analysis arrives or a choice
  changes; drawing reads them and nothing else, and navigation does no I/O.
* Names are rendered with the same sanitiser as everywhere else, evidence
  strings are static rule text, and every row is fitted to the terminal width.

Details of the keys: [tui.md](tui.md).

## JSON

`kind: "artifacts"`, additive within schema version 1
([json-output.md](json-output.md)): `scan`, `presentation`, `classification`
(`ruleset_version`, `rules`, `group_by`, `classify_ms`), `totals` (as in `scan`),
`accounting` (`attribution: "exclusive"`, `reconciles`, `partition_complete`,
`scan_allocated_bytes`, `attributed_allocated_bytes`, `unclassified`, `groups`
with `inclusive_allocated_bytes`, `artifacts` and `contributors`),
`matched`, `artifacts` (path, rule, label, ecosystem, kind, confidence, basis,
source, scope, layer, `provenance`, subtree and exclusive figures,
`attributed_by_confidence`, `complete`, `also` with `provenance`) or, with
`--unclassified`, `unclassified_locations`, and `issues`. Evidence and
provenance (`basis`, `source`, `rule`, `layer`, `also[].via`) are part of every
artifact.

## Safety contract

* Classification has no mutating call or `unsafe`. The [private removal
  exception](execution.md#guarding-the-native-operation) cannot be used here.
  Classification never opens a file or directory, starts a process or calls
  `git` or a build tool.
* Credential labels require the expected name, location and metadata.
  Classification never reads contents. [Target discovery](targets.md#configuration-read-contract)
  can separately read supported tool configuration files.
* No label, kind, ecosystem, report heading or JSON field uses the vocabulary
  of cleanup policy; unit tests check the rule labels and the vocabulary.
* The explorer renders names and evidence through the same sanitiser as every
  other name (hostile names cannot inject terminal control sequences).

## Adding or changing a rule

1. Find the evidence: the tool's documentation or open source, or a recorded
   observation. Add a row to the [source inventory](#source-and-evidence-inventory)
   (new key) or reuse one, and state honestly whether it was verified.
2. Add the rule to the right table in `src/classify/rules/` with the macro for
   its place. Choose `recognized` only for registered locations, documented
   layouts or the tool's own signature files; project-marker and naming rules
   are `inferred` (or `ambiguous` for names without a project marker).
3. Mark it `opaque` if its contents are another tool's files and not projects.
4. Never use a policy word in the label; never classify a generic word alone.
5. Add the id to the [rule inventory](#rule-inventory) (a unit test fails
   until it is documented) and add a positive and a negative case in
   `src/classify/tests.rs`.
6. Rule order is part of the contract (it breaks ties): append rules, do not
   reorder them, unless the change is intended.

## Rule inventory

Every rule appears here (the unit test `rules_are_documented` fails when one is missing, and `sources_are_inventoried` when a source key is not in the evidence inventory below). Rules are listed in table order, which is also the tie-break order. *Scope* `entry` rules describe only the matched entry; `opaque` rules stop project discovery below them. Rules marked *(macOS only)* or *(Linux only)* fire only in a context of that platform ([Platforms](#platforms)).

#### Claude Code

| Rule | Label | Where | Ecosystem / kind | Confidence | Scope | Source |
|---|---|---|---|---|---|---|
| `claude.home` | Claude Code home directory (other contents) | registered `ai.claude.home` | claude/state | recognized | subtree | `claude-code-docs` | Claude Code documentation (`code.claude.com/docs`: settings, memory, plugins, sessions, and the `.claude` directory reference `claude-directory`) for the layout of the user configuration directory (`~/.claude`, or `CLAUDE_CONFIG_DIR`) and `.claude.json`; project `.claude/` and agent worktrees | **verified** against the documentation (re-read for Task 4, see [research/claude-storage.md](research/claude-storage.md)) | Every name labelled under `ai.claude.home` is listed in the directory reference, including `.claude.json` inside the configuration directory when `CLAUDE_CONFIG_DIR` is set (also reproduced experimentally), `projects/*/memory` (auto memory) and `sessions` (records of running sessions); unknown names fall back to `claude.home`. |
| `claude.sessions` | Claude Code session transcripts | `projects` below `ai.claude.home` | claude/session | recognized | subtree | `claude-code-docs` | Claude Code documentation (`code.claude.com/docs`: settings, memory, plugins, sessions, and the `.claude` directory reference `claude-directory`) for the layout of the user configuration directory (`~/.claude`, or `CLAUDE_CONFIG_DIR`) and `.claude.json`; project `.claude/` and agent worktrees | **verified** against the documentation (re-read for Task 4, see [research/claude-storage.md](research/claude-storage.md)) | Every name labelled under `ai.claude.home` is listed in the directory reference, including `.claude.json` inside the configuration directory when `CLAUDE_CONFIG_DIR` is set (also reproduced experimentally), `projects/*/memory` (auto memory) and `sessions` (records of running sessions); unknown names fall back to `claude.home`. |
| `claude.history` | Claude Code prompt history | `history.jsonl` below `ai.claude.home` | claude/history | recognized | entry | `claude-code-docs` | Claude Code documentation (`code.claude.com/docs`: settings, memory, plugins, sessions, and the `.claude` directory reference `claude-directory`) for the layout of the user configuration directory (`~/.claude`, or `CLAUDE_CONFIG_DIR`) and `.claude.json`; project `.claude/` and agent worktrees | **verified** against the documentation (re-read for Task 4, see [research/claude-storage.md](research/claude-storage.md)) | Every name labelled under `ai.claude.home` is listed in the directory reference, including `.claude.json` inside the configuration directory when `CLAUDE_CONFIG_DIR` is set (also reproduced experimentally), `projects/*/memory` (auto memory) and `sessions` (records of running sessions); unknown names fall back to `claude.home`. |
| `claude.file-history` | Claude Code file checkpoints | `file-history` below `ai.claude.home` | claude/history | recognized | subtree | `claude-code-docs` | Claude Code documentation (`code.claude.com/docs`: settings, memory, plugins, sessions, and the `.claude` directory reference `claude-directory`) for the layout of the user configuration directory (`~/.claude`, or `CLAUDE_CONFIG_DIR`) and `.claude.json`; project `.claude/` and agent worktrees | **verified** against the documentation (re-read for Task 4, see [research/claude-storage.md](research/claude-storage.md)) | Every name labelled under `ai.claude.home` is listed in the directory reference, including `.claude.json` inside the configuration directory when `CLAUDE_CONFIG_DIR` is set (also reproduced experimentally), `projects/*/memory` (auto memory) and `sessions` (records of running sessions); unknown names fall back to `claude.home`. |
| `claude.plugins` | Claude Code plugins and marketplaces | `plugins` below `ai.claude.home` | claude/plugin | recognized | subtree | `claude-code-docs` | Claude Code documentation (`code.claude.com/docs`: settings, memory, plugins, sessions, and the `.claude` directory reference `claude-directory`) for the layout of the user configuration directory (`~/.claude`, or `CLAUDE_CONFIG_DIR`) and `.claude.json`; project `.claude/` and agent worktrees | **verified** against the documentation (re-read for Task 4, see [research/claude-storage.md](research/claude-storage.md)) | Every name labelled under `ai.claude.home` is listed in the directory reference, including `.claude.json` inside the configuration directory when `CLAUDE_CONFIG_DIR` is set (also reproduced experimentally), `projects/*/memory` (auto memory) and `sessions` (records of running sessions); unknown names fall back to `claude.home`. |
| `claude.skills` | Claude Code skills | `skills` below `ai.claude.home` | claude/plugin | recognized | subtree | `claude-code-docs` | Claude Code documentation (`code.claude.com/docs`: settings, memory, plugins, sessions, and the `.claude` directory reference `claude-directory`) for the layout of the user configuration directory (`~/.claude`, or `CLAUDE_CONFIG_DIR`) and `.claude.json`; project `.claude/` and agent worktrees | **verified** against the documentation (re-read for Task 4, see [research/claude-storage.md](research/claude-storage.md)) | Every name labelled under `ai.claude.home` is listed in the directory reference, including `.claude.json` inside the configuration directory when `CLAUDE_CONFIG_DIR` is set (also reproduced experimentally), `projects/*/memory` (auto memory) and `sessions` (records of running sessions); unknown names fall back to `claude.home`. |
| `claude.commands` | Claude Code commands | `commands` below `ai.claude.home` | claude/plugin | recognized | subtree | `claude-code-docs` | Claude Code documentation (`code.claude.com/docs`: settings, memory, plugins, sessions, and the `.claude` directory reference `claude-directory`) for the layout of the user configuration directory (`~/.claude`, or `CLAUDE_CONFIG_DIR`) and `.claude.json`; project `.claude/` and agent worktrees | **verified** against the documentation (re-read for Task 4, see [research/claude-storage.md](research/claude-storage.md)) | Every name labelled under `ai.claude.home` is listed in the directory reference, including `.claude.json` inside the configuration directory when `CLAUDE_CONFIG_DIR` is set (also reproduced experimentally), `projects/*/memory` (auto memory) and `sessions` (records of running sessions); unknown names fall back to `claude.home`. |
| `claude.agents` | Claude Code subagents | `agents` below `ai.claude.home` | claude/plugin | recognized | subtree | `claude-code-docs` | Claude Code documentation (`code.claude.com/docs`: settings, memory, plugins, sessions, and the `.claude` directory reference `claude-directory`) for the layout of the user configuration directory (`~/.claude`, or `CLAUDE_CONFIG_DIR`) and `.claude.json`; project `.claude/` and agent worktrees | **verified** against the documentation (re-read for Task 4, see [research/claude-storage.md](research/claude-storage.md)) | Every name labelled under `ai.claude.home` is listed in the directory reference, including `.claude.json` inside the configuration directory when `CLAUDE_CONFIG_DIR` is set (also reproduced experimentally), `projects/*/memory` (auto memory) and `sessions` (records of running sessions); unknown names fall back to `claude.home`. |
| `claude.settings` | Claude Code settings | `settings.json` below `ai.claude.home` | claude/config | recognized | entry | `claude-code-docs` | Claude Code documentation (`code.claude.com/docs`: settings, memory, plugins, sessions, and the `.claude` directory reference `claude-directory`) for the layout of the user configuration directory (`~/.claude`, or `CLAUDE_CONFIG_DIR`) and `.claude.json`; project `.claude/` and agent worktrees | **verified** against the documentation (re-read for Task 4, see [research/claude-storage.md](research/claude-storage.md)) | Every name labelled under `ai.claude.home` is listed in the directory reference, including `.claude.json` inside the configuration directory when `CLAUDE_CONFIG_DIR` is set (also reproduced experimentally), `projects/*/memory` (auto memory) and `sessions` (records of running sessions); unknown names fall back to `claude.home`. |
| `claude.instructions` | Claude Code user instructions | `CLAUDE.md` below `ai.claude.home` | claude/memory | recognized | entry | `claude-code-docs` | Claude Code documentation (`code.claude.com/docs`: settings, memory, plugins, sessions, and the `.claude` directory reference `claude-directory`) for the layout of the user configuration directory (`~/.claude`, or `CLAUDE_CONFIG_DIR`) and `.claude.json`; project `.claude/` and agent worktrees | **verified** against the documentation (re-read for Task 4, see [research/claude-storage.md](research/claude-storage.md)) | Every name labelled under `ai.claude.home` is listed in the directory reference, including `.claude.json` inside the configuration directory when `CLAUDE_CONFIG_DIR` is set (also reproduced experimentally), `projects/*/memory` (auto memory) and `sessions` (records of running sessions); unknown names fall back to `claude.home`. |
| `claude.credentials` | Claude Code login credentials | `.credentials.json` below `ai.claude.home` | claude/credentials | recognized | entry | `claude-code-docs` | Claude Code documentation (`code.claude.com/docs`: settings, memory, plugins, sessions, and the `.claude` directory reference `claude-directory`) for the layout of the user configuration directory (`~/.claude`, or `CLAUDE_CONFIG_DIR`) and `.claude.json`; project `.claude/` and agent worktrees | **verified** against the documentation (re-read for Task 4, see [research/claude-storage.md](research/claude-storage.md)) | Every name labelled under `ai.claude.home` is listed in the directory reference, including `.claude.json` inside the configuration directory when `CLAUDE_CONFIG_DIR` is set (also reproduced experimentally), `projects/*/memory` (auto memory) and `sessions` (records of running sessions); unknown names fall back to `claude.home`. |
| `claude.debug` | Claude Code debug logs | `debug` below `ai.claude.home` | claude/log | recognized | subtree | `claude-code-docs` | Claude Code documentation (`code.claude.com/docs`: settings, memory, plugins, sessions, and the `.claude` directory reference `claude-directory`) for the layout of the user configuration directory (`~/.claude`, or `CLAUDE_CONFIG_DIR`) and `.claude.json`; project `.claude/` and agent worktrees | **verified** against the documentation (re-read for Task 4, see [research/claude-storage.md](research/claude-storage.md)) | Every name labelled under `ai.claude.home` is listed in the directory reference, including `.claude.json` inside the configuration directory when `CLAUDE_CONFIG_DIR` is set (also reproduced experimentally), `projects/*/memory` (auto memory) and `sessions` (records of running sessions); unknown names fall back to `claude.home`. |
| `claude.shell-snapshots` | Claude Code shell snapshots | `shell-snapshots` below `ai.claude.home` | claude/temp | recognized | subtree | `claude-code-docs` | Claude Code documentation (`code.claude.com/docs`: settings, memory, plugins, sessions, and the `.claude` directory reference `claude-directory`) for the layout of the user configuration directory (`~/.claude`, or `CLAUDE_CONFIG_DIR`) and `.claude.json`; project `.claude/` and agent worktrees | **verified** against the documentation (re-read for Task 4, see [research/claude-storage.md](research/claude-storage.md)) | Every name labelled under `ai.claude.home` is listed in the directory reference, including `.claude.json` inside the configuration directory when `CLAUDE_CONFIG_DIR` is set (also reproduced experimentally), `projects/*/memory` (auto memory) and `sessions` (records of running sessions); unknown names fall back to `claude.home`. |
| `claude.session-env` | Claude Code per-session environment | `session-env` below `ai.claude.home` | claude/temp | recognized | subtree | `claude-code-docs` | Claude Code documentation (`code.claude.com/docs`: settings, memory, plugins, sessions, and the `.claude` directory reference `claude-directory`) for the layout of the user configuration directory (`~/.claude`, or `CLAUDE_CONFIG_DIR`) and `.claude.json`; project `.claude/` and agent worktrees | **verified** against the documentation (re-read for Task 4, see [research/claude-storage.md](research/claude-storage.md)) | Every name labelled under `ai.claude.home` is listed in the directory reference, including `.claude.json` inside the configuration directory when `CLAUDE_CONFIG_DIR` is set (also reproduced experimentally), `projects/*/memory` (auto memory) and `sessions` (records of running sessions); unknown names fall back to `claude.home`. |
| `claude.plans` | Claude Code plans | `plans` below `ai.claude.home` | claude/session | recognized | subtree | `claude-code-docs` | Claude Code documentation (`code.claude.com/docs`: settings, memory, plugins, sessions, and the `.claude` directory reference `claude-directory`) for the layout of the user configuration directory (`~/.claude`, or `CLAUDE_CONFIG_DIR`) and `.claude.json`; project `.claude/` and agent worktrees | **verified** against the documentation (re-read for Task 4, see [research/claude-storage.md](research/claude-storage.md)) | Every name labelled under `ai.claude.home` is listed in the directory reference, including `.claude.json` inside the configuration directory when `CLAUDE_CONFIG_DIR` is set (also reproduced experimentally), `projects/*/memory` (auto memory) and `sessions` (records of running sessions); unknown names fall back to `claude.home`. |
| `claude.tasks` | Claude Code tasks | `tasks` below `ai.claude.home` | claude/session | recognized | subtree | `claude-code-docs` | Claude Code documentation (`code.claude.com/docs`: settings, memory, plugins, sessions, and the `.claude` directory reference `claude-directory`) for the layout of the user configuration directory (`~/.claude`, or `CLAUDE_CONFIG_DIR`) and `.claude.json`; project `.claude/` and agent worktrees | **verified** against the documentation (re-read for Task 4, see [research/claude-storage.md](research/claude-storage.md)) | Every name labelled under `ai.claude.home` is listed in the directory reference, including `.claude.json` inside the configuration directory when `CLAUDE_CONFIG_DIR` is set (also reproduced experimentally), `projects/*/memory` (auto memory) and `sessions` (records of running sessions); unknown names fall back to `claude.home`. |
| `claude.paste-cache` | Claude Code paste cache | `paste-cache` below `ai.claude.home` | claude/cache | recognized | subtree | `claude-code-docs` | Claude Code documentation (`code.claude.com/docs`: settings, memory, plugins, sessions, and the `.claude` directory reference `claude-directory`) for the layout of the user configuration directory (`~/.claude`, or `CLAUDE_CONFIG_DIR`) and `.claude.json`; project `.claude/` and agent worktrees | **verified** against the documentation (re-read for Task 4, see [research/claude-storage.md](research/claude-storage.md)) | Every name labelled under `ai.claude.home` is listed in the directory reference, including `.claude.json` inside the configuration directory when `CLAUDE_CONFIG_DIR` is set (also reproduced experimentally), `projects/*/memory` (auto memory) and `sessions` (records of running sessions); unknown names fall back to `claude.home`. |
| `claude.uploads` | Claude Code uploads | `uploads` below `ai.claude.home` | claude/session | recognized | subtree | `claude-code-docs` | Claude Code documentation (`code.claude.com/docs`: settings, memory, plugins, sessions, and the `.claude` directory reference `claude-directory`) for the layout of the user configuration directory (`~/.claude`, or `CLAUDE_CONFIG_DIR`) and `.claude.json`; project `.claude/` and agent worktrees | **verified** against the documentation (re-read for Task 4, see [research/claude-storage.md](research/claude-storage.md)) | Every name labelled under `ai.claude.home` is listed in the directory reference, including `.claude.json` inside the configuration directory when `CLAUDE_CONFIG_DIR` is set (also reproduced experimentally), `projects/*/memory` (auto memory) and `sessions` (records of running sessions); unknown names fall back to `claude.home`. |
| `claude.backups` | Claude Code configuration backups | `backups` below `ai.claude.home` | claude/config | recognized | subtree | `claude-code-docs` | Claude Code documentation (`code.claude.com/docs`: settings, memory, plugins, sessions, and the `.claude` directory reference `claude-directory`) for the layout of the user configuration directory (`~/.claude`, or `CLAUDE_CONFIG_DIR`) and `.claude.json`; project `.claude/` and agent worktrees | **verified** against the documentation (re-read for Task 4, see [research/claude-storage.md](research/claude-storage.md)) | Every name labelled under `ai.claude.home` is listed in the directory reference, including `.claude.json` inside the configuration directory when `CLAUDE_CONFIG_DIR` is set (also reproduced experimentally), `projects/*/memory` (auto memory) and `sessions` (records of running sessions); unknown names fall back to `claude.home`. |
| `claude.legacy-todos` | Claude Code todo lists (legacy) | `todos` below `ai.claude.home` | claude/session | recognized | subtree | `claude-code-docs` | Claude Code documentation (`code.claude.com/docs`: settings, memory, plugins, sessions, and the `.claude` directory reference `claude-directory`) for the layout of the user configuration directory (`~/.claude`, or `CLAUDE_CONFIG_DIR`) and `.claude.json`; project `.claude/` and agent worktrees | **verified** against the documentation (re-read for Task 4, see [research/claude-storage.md](research/claude-storage.md)) | Every name labelled under `ai.claude.home` is listed in the directory reference, including `.claude.json` inside the configuration directory when `CLAUDE_CONFIG_DIR` is set (also reproduced experimentally), `projects/*/memory` (auto memory) and `sessions` (records of running sessions); unknown names fall back to `claude.home`. |
| `claude.legacy-statsig` | Claude Code feature-flag cache (legacy) | `statsig` below `ai.claude.home` | claude/cache | recognized | subtree | `claude-code-docs` | Claude Code documentation (`code.claude.com/docs`: settings, memory, plugins, sessions, and the `.claude` directory reference `claude-directory`) for the layout of the user configuration directory (`~/.claude`, or `CLAUDE_CONFIG_DIR`) and `.claude.json`; project `.claude/` and agent worktrees | **verified** against the documentation (re-read for Task 4, see [research/claude-storage.md](research/claude-storage.md)) | Every name labelled under `ai.claude.home` is listed in the directory reference, including `.claude.json` inside the configuration directory when `CLAUDE_CONFIG_DIR` is set (also reproduced experimentally), `projects/*/memory` (auto memory) and `sessions` (records of running sessions); unknown names fall back to `claude.home`. |
| `claude.global-config` | Claude Code global configuration and state | `.claude.json` below `home` | claude/config | recognized | entry | `claude-code-docs` | Claude Code documentation (`code.claude.com/docs`: settings, memory, plugins, sessions, and the `.claude` directory reference `claude-directory`) for the layout of the user configuration directory (`~/.claude`, or `CLAUDE_CONFIG_DIR`) and `.claude.json`; project `.claude/` and agent worktrees | **verified** against the documentation (re-read for Task 4, see [research/claude-storage.md](research/claude-storage.md)) | Every name labelled under `ai.claude.home` is listed in the directory reference, including `.claude.json` inside the configuration directory when `CLAUDE_CONFIG_DIR` is set (also reproduced experimentally), `projects/*/memory` (auto memory) and `sessions` (records of running sessions); unknown names fall back to `claude.home`. |
| `claude.config-dir-global-config` | Claude Code global configuration and state (in the configuration directory) | `.claude.json` below `ai.claude.home` (where it lives when `CLAUDE_CONFIG_DIR` is set) | claude/config | recognized | entry | `claude-code-docs` | Claude Code documentation (`code.claude.com/docs`: settings, memory, plugins, sessions, and the `.claude` directory reference `claude-directory`) for the layout of the user configuration directory (`~/.claude`, or `CLAUDE_CONFIG_DIR`) and `.claude.json`; project `.claude/` and agent worktrees | **verified** against the documentation (re-read for Task 4, see [research/claude-storage.md](research/claude-storage.md)) | Every name labelled under `ai.claude.home` is listed in the directory reference, including `.claude.json` inside the configuration directory when `CLAUDE_CONFIG_DIR` is set (also reproduced experimentally), `projects/*/memory` (auto memory) and `sessions` (records of running sessions); unknown names fall back to `claude.home`. |
| `claude.auto-memory` | Claude Code auto memory | `projects/*/memory` below `ai.claude.home` | claude/memory | recognized | subtree | `claude-code-docs` | Claude Code documentation (`code.claude.com/docs`: settings, memory, plugins, sessions, and the `.claude` directory reference `claude-directory`) for the layout of the user configuration directory (`~/.claude`, or `CLAUDE_CONFIG_DIR`) and `.claude.json`; project `.claude/` and agent worktrees | **verified** against the documentation (re-read for Task 4, see [research/claude-storage.md](research/claude-storage.md)) | Every name labelled under `ai.claude.home` is listed in the directory reference, including `.claude.json` inside the configuration directory when `CLAUDE_CONFIG_DIR` is set (also reproduced experimentally), `projects/*/memory` (auto memory) and `sessions` (records of running sessions); unknown names fall back to `claude.home`. |
| `claude.running-sessions` | Claude Code running-session records | `sessions` below `ai.claude.home` | claude/temp | recognized | subtree | `claude-code-docs` | Claude Code documentation (`code.claude.com/docs`: settings, memory, plugins, sessions, and the `.claude` directory reference `claude-directory`) for the layout of the user configuration directory (`~/.claude`, or `CLAUDE_CONFIG_DIR`) and `.claude.json`; project `.claude/` and agent worktrees | **verified** against the documentation (re-read for Task 4, see [research/claude-storage.md](research/claude-storage.md)) | Every name labelled under `ai.claude.home` is listed in the directory reference, including `.claude.json` inside the configuration directory when `CLAUDE_CONFIG_DIR` is set (also reproduced experimentally), `projects/*/memory` (auto memory) and `sessions` (records of running sessions); unknown names fall back to `claude.home`. |
| `claude.cli-cache` | Claude CLI cache | registered `ai.claude.cli-cache` | claude/cache | recognized | subtree | `targets.md` |
| `claude.project-config` | Claude Code project configuration | `.claude` beside any project marker | claude/config | inferred | subtree | `claude-code-docs` | Claude Code documentation (`code.claude.com/docs`: settings, memory, plugins, sessions, and the `.claude` directory reference `claude-directory`) for the layout of the user configuration directory (`~/.claude`, or `CLAUDE_CONFIG_DIR`) and `.claude.json`; project `.claude/` and agent worktrees | **verified** against the documentation (re-read for Task 4, see [research/claude-storage.md](research/claude-storage.md)) | Every name labelled under `ai.claude.home` is listed in the directory reference, including `.claude.json` inside the configuration directory when `CLAUDE_CONFIG_DIR` is set (also reproduced experimentally), `projects/*/memory` (auto memory) and `sessions` (records of running sessions); unknown names fall back to `claude.home`. |
| `claude.project-worktrees` | Claude Code agent worktrees | `.claude/worktrees` beside any project marker | claude/workspace | inferred | subtree | `claude-code-docs` | Claude Code documentation (`code.claude.com/docs`: settings, memory, plugins, sessions, and the `.claude` directory reference `claude-directory`) for the layout of the user configuration directory (`~/.claude`, or `CLAUDE_CONFIG_DIR`) and `.claude.json`; project `.claude/` and agent worktrees | **verified** against the documentation (re-read for Task 4, see [research/claude-storage.md](research/claude-storage.md)) | Every name labelled under `ai.claude.home` is listed in the directory reference, including `.claude.json` inside the configuration directory when `CLAUDE_CONFIG_DIR` is set (also reproduced experimentally), `projects/*/memory` (auto memory) and `sessions` (records of running sessions); unknown names fall back to `claude.home`. |

#### Claude Desktop

| Rule | Label | Where | Ecosystem / kind | Confidence | Scope | Source |
|---|---|---|---|---|---|---|
| `claude-desktop.home` | Claude Desktop data directory (other contents) | registered `ai.claude.app-support` | claude/state | recognized | subtree | `targets.md` |
| `claude-desktop.config` | Claude Desktop configuration | `claude_desktop_config.json` below `ai.claude.app-support` | claude/config | inferred | entry | `electron-convention` |
| `claude-desktop.cache` | Claude Desktop browser-engine cache | `Cache` below `ai.claude.app-support` | claude/cache | inferred | subtree | `electron-convention` |
| `claude-desktop.code-cache` | Claude Desktop compiled-code cache | `Code Cache` below `ai.claude.app-support` | claude/cache | inferred | subtree | `electron-convention` |
| `claude-desktop.gpu-cache` | Claude Desktop GPU cache | `GPUCache` below `ai.claude.app-support` | claude/cache | inferred | subtree | `electron-convention` |
| `claude-desktop.logs` | Claude Desktop logs | `logs` below `ai.claude.app-support` | claude/log | inferred | subtree | `electron-convention` |
| `claude-desktop.local-storage` | Claude Desktop web storage | `Local Storage` below `ai.claude.app-support` | claude/state | inferred | subtree | `electron-convention` |
| `claude-desktop.indexeddb` | Claude Desktop IndexedDB storage | `IndexedDB` below `ai.claude.app-support` | claude/state | inferred | subtree | `electron-convention` |
| `claude-desktop.logs-library` | Claude Desktop logs (Library/Logs) | `Claude` below `macos.logs.user` | claude/log | inferred | subtree | `electron-convention` |

#### Codex

| Rule | Label | Where | Ecosystem / kind | Confidence | Scope | Source |
|---|---|---|---|---|---|---|
| `codex.home` | Codex home directory (other contents) | registered `ai.codex.home` | codex/state | recognized | subtree | `codex-source` | `openai/codex` open-source repository at the pinned revision recorded in [research/sources.md](research/sources.md) (`codex-rs`: `CODEX_HOME` resolution, rollout, state, worktree, skills, memories, login, models-manager and connectors crates) | **verified** against the source at that revision | `CODEX_HOME` (default `~/.codex`), `history.jsonl`, `config.toml`, `auth.json`, `AGENTS.md`, `sessions`, `archived_sessions`, `log`, `memories`, `skills` and `skills/.system`, `worktrees` (default root), `shell_snapshots`, `tmp`, `cache`, `models_cache.json`, `plugins`, `state_5.sqlite`, `logs_2.sqlite`. Database file names carry a schema version and change between releases; see [research/codex-storage.md](research/codex-storage.md). |
| `codex.history` | Codex prompt history | `history.jsonl` below `ai.codex.home` | codex/history | recognized | entry | `codex-source` | `openai/codex` open-source repository at the pinned revision recorded in [research/sources.md](research/sources.md) (`codex-rs`: `CODEX_HOME` resolution, rollout, state, worktree, skills, memories, login, models-manager and connectors crates) | **verified** against the source at that revision | `CODEX_HOME` (default `~/.codex`), `history.jsonl`, `config.toml`, `auth.json`, `AGENTS.md`, `sessions`, `archived_sessions`, `log`, `memories`, `skills` and `skills/.system`, `worktrees` (default root), `shell_snapshots`, `tmp`, `cache`, `models_cache.json`, `plugins`, `state_5.sqlite`, `logs_2.sqlite`. Database file names carry a schema version and change between releases; see [research/codex-storage.md](research/codex-storage.md). |
| `codex.config` | Codex configuration | `config.toml` below `ai.codex.home` | codex/config | recognized | entry | `codex-source` | `openai/codex` open-source repository at the pinned revision recorded in [research/sources.md](research/sources.md) (`codex-rs`: `CODEX_HOME` resolution, rollout, state, worktree, skills, memories, login, models-manager and connectors crates) | **verified** against the source at that revision | `CODEX_HOME` (default `~/.codex`), `history.jsonl`, `config.toml`, `auth.json`, `AGENTS.md`, `sessions`, `archived_sessions`, `log`, `memories`, `skills` and `skills/.system`, `worktrees` (default root), `shell_snapshots`, `tmp`, `cache`, `models_cache.json`, `plugins`, `state_5.sqlite`, `logs_2.sqlite`. Database file names carry a schema version and change between releases; see [research/codex-storage.md](research/codex-storage.md). |
| `codex.auth` | Codex login credentials | `auth.json` below `ai.codex.home` | codex/credentials | recognized | entry | `codex-source` | `openai/codex` open-source repository at the pinned revision recorded in [research/sources.md](research/sources.md) (`codex-rs`: `CODEX_HOME` resolution, rollout, state, worktree, skills, memories, login, models-manager and connectors crates) | **verified** against the source at that revision | `CODEX_HOME` (default `~/.codex`), `history.jsonl`, `config.toml`, `auth.json`, `AGENTS.md`, `sessions`, `archived_sessions`, `log`, `memories`, `skills` and `skills/.system`, `worktrees` (default root), `shell_snapshots`, `tmp`, `cache`, `models_cache.json`, `plugins`, `state_5.sqlite`, `logs_2.sqlite`. Database file names carry a schema version and change between releases; see [research/codex-storage.md](research/codex-storage.md). |
| `codex.sessions` | Codex session transcripts | `sessions` below `ai.codex.home` | codex/session | recognized | subtree | `codex-source` | `openai/codex` open-source repository at the pinned revision recorded in [research/sources.md](research/sources.md) (`codex-rs`: `CODEX_HOME` resolution, rollout, state, worktree, skills, memories, login, models-manager and connectors crates) | **verified** against the source at that revision | `CODEX_HOME` (default `~/.codex`), `history.jsonl`, `config.toml`, `auth.json`, `AGENTS.md`, `sessions`, `archived_sessions`, `log`, `memories`, `skills` and `skills/.system`, `worktrees` (default root), `shell_snapshots`, `tmp`, `cache`, `models_cache.json`, `plugins`, `state_5.sqlite`, `logs_2.sqlite`. Database file names carry a schema version and change between releases; see [research/codex-storage.md](research/codex-storage.md). |
| `codex.archived-sessions` | Codex archived session transcripts | `archived_sessions` below `ai.codex.home` | codex/session | recognized | subtree | `codex-source` | `openai/codex` open-source repository at the pinned revision recorded in [research/sources.md](research/sources.md) (`codex-rs`: `CODEX_HOME` resolution, rollout, state, worktree, skills, memories, login, models-manager and connectors crates) | **verified** against the source at that revision | `CODEX_HOME` (default `~/.codex`), `history.jsonl`, `config.toml`, `auth.json`, `AGENTS.md`, `sessions`, `archived_sessions`, `log`, `memories`, `skills` and `skills/.system`, `worktrees` (default root), `shell_snapshots`, `tmp`, `cache`, `models_cache.json`, `plugins`, `state_5.sqlite`, `logs_2.sqlite`. Database file names carry a schema version and change between releases; see [research/codex-storage.md](research/codex-storage.md). |
| `codex.logs` | Codex logs | `log` below `ai.codex.home` | codex/log | recognized | subtree | `codex-source` | `openai/codex` open-source repository at the pinned revision recorded in [research/sources.md](research/sources.md) (`codex-rs`: `CODEX_HOME` resolution, rollout, state, worktree, skills, memories, login, models-manager and connectors crates) | **verified** against the source at that revision | `CODEX_HOME` (default `~/.codex`), `history.jsonl`, `config.toml`, `auth.json`, `AGENTS.md`, `sessions`, `archived_sessions`, `log`, `memories`, `skills` and `skills/.system`, `worktrees` (default root), `shell_snapshots`, `tmp`, `cache`, `models_cache.json`, `plugins`, `state_5.sqlite`, `logs_2.sqlite`. Database file names carry a schema version and change between releases; see [research/codex-storage.md](research/codex-storage.md). |
| `codex.memories` | Codex memories | `memories` below `ai.codex.home` | codex/memory | recognized | subtree | `codex-source` | `openai/codex` open-source repository at the pinned revision recorded in [research/sources.md](research/sources.md) (`codex-rs`: `CODEX_HOME` resolution, rollout, state, worktree, skills, memories, login, models-manager and connectors crates) | **verified** against the source at that revision | `CODEX_HOME` (default `~/.codex`), `history.jsonl`, `config.toml`, `auth.json`, `AGENTS.md`, `sessions`, `archived_sessions`, `log`, `memories`, `skills` and `skills/.system`, `worktrees` (default root), `shell_snapshots`, `tmp`, `cache`, `models_cache.json`, `plugins`, `state_5.sqlite`, `logs_2.sqlite`. Database file names carry a schema version and change between releases; see [research/codex-storage.md](research/codex-storage.md). |
| `codex.skills` | Codex skills | `skills` below `ai.codex.home` | codex/plugin | recognized | subtree | `codex-source` | `openai/codex` open-source repository at the pinned revision recorded in [research/sources.md](research/sources.md) (`codex-rs`: `CODEX_HOME` resolution, rollout, state, worktree, skills, memories, login, models-manager and connectors crates) | **verified** against the source at that revision | `CODEX_HOME` (default `~/.codex`), `history.jsonl`, `config.toml`, `auth.json`, `AGENTS.md`, `sessions`, `archived_sessions`, `log`, `memories`, `skills` and `skills/.system`, `worktrees` (default root), `shell_snapshots`, `tmp`, `cache`, `models_cache.json`, `plugins`, `state_5.sqlite`, `logs_2.sqlite`. Database file names carry a schema version and change between releases; see [research/codex-storage.md](research/codex-storage.md). |
| `codex.prompts` | Codex custom prompts | `prompts` below `ai.codex.home` | codex/config | inferred | subtree | `codex-unverified` | Other names under `~/.codex` (`prompts`) | **not verified** | Capped at `inferred`; not found in the pinned source. |
| `codex.worktrees` | Codex agent worktrees | `worktrees` below `ai.codex.home` | codex/workspace | recognized | subtree | `codex-source` | `openai/codex` open-source repository at the pinned revision recorded in [research/sources.md](research/sources.md) (`codex-rs`: `CODEX_HOME` resolution, rollout, state, worktree, skills, memories, login, models-manager and connectors crates) | **verified** against the source at that revision | `CODEX_HOME` (default `~/.codex`), `history.jsonl`, `config.toml`, `auth.json`, `AGENTS.md`, `sessions`, `archived_sessions`, `log`, `memories`, `skills` and `skills/.system`, `worktrees` (default root), `shell_snapshots`, `tmp`, `cache`, `models_cache.json`, `plugins`, `state_5.sqlite`, `logs_2.sqlite`. Database file names carry a schema version and change between releases; see [research/codex-storage.md](research/codex-storage.md). |
| `codex.system-skills` | Codex bundled system skills | `skills/.system` below `ai.codex.home` | codex/plugin | recognized | subtree | `codex-source` | `openai/codex` open-source repository at the pinned revision recorded in [research/sources.md](research/sources.md) (`codex-rs`: `CODEX_HOME` resolution, rollout, state, worktree, skills, memories, login, models-manager and connectors crates) | **verified** against the source at that revision | `CODEX_HOME` (default `~/.codex`), `history.jsonl`, `config.toml`, `auth.json`, `AGENTS.md`, `sessions`, `archived_sessions`, `log`, `memories`, `skills` and `skills/.system`, `worktrees` (default root), `shell_snapshots`, `tmp`, `cache`, `models_cache.json`, `plugins`, `state_5.sqlite`, `logs_2.sqlite`. Database file names carry a schema version and change between releases; see [research/codex-storage.md](research/codex-storage.md). |
| `codex.shell-snapshots` | Codex shell snapshots | `shell_snapshots` below `ai.codex.home` | codex/temp | recognized | subtree | `codex-source` | `openai/codex` open-source repository at the pinned revision recorded in [research/sources.md](research/sources.md) (`codex-rs`: `CODEX_HOME` resolution, rollout, state, worktree, skills, memories, login, models-manager and connectors crates) | **verified** against the source at that revision | `CODEX_HOME` (default `~/.codex`), `history.jsonl`, `config.toml`, `auth.json`, `AGENTS.md`, `sessions`, `archived_sessions`, `log`, `memories`, `skills` and `skills/.system`, `worktrees` (default root), `shell_snapshots`, `tmp`, `cache`, `models_cache.json`, `plugins`, `state_5.sqlite`, `logs_2.sqlite`. Database file names carry a schema version and change between releases; see [research/codex-storage.md](research/codex-storage.md). |
| `codex.tmp` | Codex per-process helper files | `tmp` below `ai.codex.home` | codex/temp | recognized | subtree | `codex-source` | `openai/codex` open-source repository at the pinned revision recorded in [research/sources.md](research/sources.md) (`codex-rs`: `CODEX_HOME` resolution, rollout, state, worktree, skills, memories, login, models-manager and connectors crates) | **verified** against the source at that revision | `CODEX_HOME` (default `~/.codex`), `history.jsonl`, `config.toml`, `auth.json`, `AGENTS.md`, `sessions`, `archived_sessions`, `log`, `memories`, `skills` and `skills/.system`, `worktrees` (default root), `shell_snapshots`, `tmp`, `cache`, `models_cache.json`, `plugins`, `state_5.sqlite`, `logs_2.sqlite`. Database file names carry a schema version and change between releases; see [research/codex-storage.md](research/codex-storage.md). |
| `codex.cache` | Codex connector and plugin catalog cache | `cache` below `ai.codex.home` | codex/cache | recognized | subtree | `codex-source` | `openai/codex` open-source repository at the pinned revision recorded in [research/sources.md](research/sources.md) (`codex-rs`: `CODEX_HOME` resolution, rollout, state, worktree, skills, memories, login, models-manager and connectors crates) | **verified** against the source at that revision | `CODEX_HOME` (default `~/.codex`), `history.jsonl`, `config.toml`, `auth.json`, `AGENTS.md`, `sessions`, `archived_sessions`, `log`, `memories`, `skills` and `skills/.system`, `worktrees` (default root), `shell_snapshots`, `tmp`, `cache`, `models_cache.json`, `plugins`, `state_5.sqlite`, `logs_2.sqlite`. Database file names carry a schema version and change between releases; see [research/codex-storage.md](research/codex-storage.md). |
| `codex.models-cache` | Codex model catalog cache | `models_cache.json` below `ai.codex.home` | codex/cache | recognized | entry | `codex-source` | `openai/codex` open-source repository at the pinned revision recorded in [research/sources.md](research/sources.md) (`codex-rs`: `CODEX_HOME` resolution, rollout, state, worktree, skills, memories, login, models-manager and connectors crates) | **verified** against the source at that revision | `CODEX_HOME` (default `~/.codex`), `history.jsonl`, `config.toml`, `auth.json`, `AGENTS.md`, `sessions`, `archived_sessions`, `log`, `memories`, `skills` and `skills/.system`, `worktrees` (default root), `shell_snapshots`, `tmp`, `cache`, `models_cache.json`, `plugins`, `state_5.sqlite`, `logs_2.sqlite`. Database file names carry a schema version and change between releases; see [research/codex-storage.md](research/codex-storage.md). |
| `codex.plugins` | Codex installed plugins | `plugins` below `ai.codex.home` | codex/plugin | recognized | subtree | `codex-source` | `openai/codex` open-source repository at the pinned revision recorded in [research/sources.md](research/sources.md) (`codex-rs`: `CODEX_HOME` resolution, rollout, state, worktree, skills, memories, login, models-manager and connectors crates) | **verified** against the source at that revision | `CODEX_HOME` (default `~/.codex`), `history.jsonl`, `config.toml`, `auth.json`, `AGENTS.md`, `sessions`, `archived_sessions`, `log`, `memories`, `skills` and `skills/.system`, `worktrees` (default root), `shell_snapshots`, `tmp`, `cache`, `models_cache.json`, `plugins`, `state_5.sqlite`, `logs_2.sqlite`. Database file names carry a schema version and change between releases; see [research/codex-storage.md](research/codex-storage.md). |
| `codex.state-db` | Codex state database | `state_5.sqlite` below `ai.codex.home` | codex/state | recognized | entry | `codex-source` | `openai/codex` open-source repository at the pinned revision recorded in [research/sources.md](research/sources.md) (`codex-rs`: `CODEX_HOME` resolution, rollout, state, worktree, skills, memories, login, models-manager and connectors crates) | **verified** against the source at that revision | `CODEX_HOME` (default `~/.codex`), `history.jsonl`, `config.toml`, `auth.json`, `AGENTS.md`, `sessions`, `archived_sessions`, `log`, `memories`, `skills` and `skills/.system`, `worktrees` (default root), `shell_snapshots`, `tmp`, `cache`, `models_cache.json`, `plugins`, `state_5.sqlite`, `logs_2.sqlite`. Database file names carry a schema version and change between releases; see [research/codex-storage.md](research/codex-storage.md). |
| `codex.logs-db` | Codex log database | `logs_2.sqlite` below `ai.codex.home` | codex/log | recognized | entry | `codex-source` | `openai/codex` open-source repository at the pinned revision recorded in [research/sources.md](research/sources.md) (`codex-rs`: `CODEX_HOME` resolution, rollout, state, worktree, skills, memories, login, models-manager and connectors crates) | **verified** against the source at that revision | `CODEX_HOME` (default `~/.codex`), `history.jsonl`, `config.toml`, `auth.json`, `AGENTS.md`, `sessions`, `archived_sessions`, `log`, `memories`, `skills` and `skills/.system`, `worktrees` (default root), `shell_snapshots`, `tmp`, `cache`, `models_cache.json`, `plugins`, `state_5.sqlite`, `logs_2.sqlite`. Database file names carry a schema version and change between releases; see [research/codex-storage.md](research/codex-storage.md). |
| `codex.instructions` | Codex user instructions | `AGENTS.md` below `ai.codex.home` | codex/memory | recognized | entry | `codex-source` | `openai/codex` open-source repository at the pinned revision recorded in [research/sources.md](research/sources.md) (`codex-rs`: `CODEX_HOME` resolution, rollout, state, worktree, skills, memories, login, models-manager and connectors crates) | **verified** against the source at that revision | `CODEX_HOME` (default `~/.codex`), `history.jsonl`, `config.toml`, `auth.json`, `AGENTS.md`, `sessions`, `archived_sessions`, `log`, `memories`, `skills` and `skills/.system`, `worktrees` (default root), `shell_snapshots`, `tmp`, `cache`, `models_cache.json`, `plugins`, `state_5.sqlite`, `logs_2.sqlite`. Database file names carry a schema version and change between releases; see [research/codex-storage.md](research/codex-storage.md). |
| `codex.app-support` | Codex data directory (other contents) | registered `ai.codex.app-support` | codex/state | recognized | subtree | `targets.md` |

#### Rust

| Rule | Label | Where | Ecosystem / kind | Confidence | Scope | Source |
|---|---|---|---|---|---|---|
| `rust.cargo-home` | Cargo home | registered `rust.cargo` | rust/home | recognized | subtree | `cargo-book` |
| `rust.registry` | Cargo registry cache and sources | `registry` below `rust.cargo` | rust/cache | recognized | subtree, opaque | `cargo-book` |
| `rust.git-cache` | Cargo git dependency cache | `git` below `rust.cargo` | rust/cache | recognized | subtree, opaque | `cargo-book` |
| `rust.bin` | Cargo installed binaries | `bin` below `rust.cargo` | rust/toolchain | recognized | subtree | `cargo-book` |
| `rust.cargo-config` | Cargo configuration | `config.toml` below `rust.cargo` | rust/config | recognized | entry | `cargo-book` |
| `rust.cargo-credentials` | Cargo registry credentials | `credentials.toml` below `rust.cargo` | rust/credentials | recognized | entry | `cargo-book` |
| `rust.rustup-home` | rustup home | registered `rust.rustup` | rust/home | recognized | subtree | `rustup-book` |
| `rust.toolchains` | Rust toolchains | `toolchains` below `rust.rustup` | rust/toolchain | recognized | subtree, opaque | `rustup-book` |
| `rust.rustup-downloads` | rustup downloads | `downloads` below `rust.rustup` | rust/cache | recognized | subtree | `rustup-book` |
| `rust.rustup-tmp` | rustup temporary files | `tmp` below `rust.rustup` | rust/temp | recognized | subtree | `rustup-book` |
| `rust.rustup-settings` | rustup settings | `settings.toml` below `rust.rustup` | rust/config | recognized | entry | `rustup-book` |
| `rust.target` | Rust build output | `target` beside `Cargo.toml`; recognized with `CACHEDIR.TAG`, `.rustc_info.json` | rust/build | inferred | subtree, opaque | `cargo-book` |
| `rust.src` | Rust project source | `src` beside `Cargo.toml` | rust/source | inferred | subtree | `cargo-book` |
| `rust.tests` | Rust integration tests | `tests` beside `Cargo.toml` | rust/source | inferred | subtree | `cargo-book` |
| `rust.benches` | Rust benchmarks | `benches` beside `Cargo.toml` | rust/source | inferred | subtree | `cargo-book` |
| `rust.examples` | Rust examples | `examples` beside `Cargo.toml` | rust/source | inferred | subtree | `cargo-book` |

#### Go

| Rule | Label | Where | Ecosystem / kind | Confidence | Scope | Source |
|---|---|---|---|---|---|---|
| `go.gopath` | GOPATH | registered `go.gopath` | go/home | recognized | subtree | `go-docs` |
| `go.bin` | Go installed binaries | `bin` below `go.gopath` | go/toolchain | recognized | subtree | `go-docs` |
| `go.modcache` | Go module cache | registered `go.modcache` | go/dependency | recognized | subtree, opaque | `go-docs` |
| `go.mod-download-cache` | Go module download cache | `cache` below `go.modcache` | go/cache | recognized | subtree, opaque | `go-docs` |
| `go.buildcache` | Go build cache | registered `go.buildcache` | go/cache | recognized | subtree, opaque | `go-docs` |

#### Node.js

| Rule | Label | Where | Ecosystem / kind | Confidence | Scope | Source |
|---|---|---|---|---|---|---|
| `node.npm-cache` | npm cache | registered `pkg.npm` | node/cache | recognized | subtree, opaque | `npm-docs` |
| `node.npm-logs` | npm logs | `_logs` below `pkg.npm` | node/log | recognized | subtree | `npm-docs` |
| `node.pnpm-store` | pnpm store | registered `pkg.pnpm` | node/dependency | recognized | subtree, opaque | `pnpm-docs` |
| `node.pnpm-store-legacy` | pnpm store (legacy location) | registered `pkg.pnpm.legacy` | node/dependency | recognized | subtree, opaque | `pnpm-docs` |
| `node.yarn-cache` | Yarn cache | registered `pkg.yarn` | node/cache | recognized | subtree, opaque | `yarn-docs` |
| `node.yarn-berry` | Yarn Berry global folder | registered `pkg.yarn.berry` | node/cache | inferred | subtree, opaque | `yarn-docs` |
| `node.yarn-home` | Yarn home | registered `pkg.yarn.legacy` | node/home | recognized | subtree | `yarn-docs` |
| `node.bun-cache` | Bun install cache | registered `pkg.bun` | node/cache | recognized | subtree, opaque | `bun-docs` |
| `node.node-modules` | Installed Node.js dependencies | `node_modules` beside `package.json` or `pnpm-workspace.yaml`; recognized with `.package-lock.json`, `.bin`, `.pnpm`, `.yarn-integrity` | node/dependency | inferred | subtree, opaque | `npm-docs` |
| `node.coverage` | Test coverage output | `coverage` beside `package.json`; recognized with `lcov.info`, `coverage-final.json`, `lcov-report` | testing/output | inferred | subtree, opaque | `tool-defaults` |
| `node.node-modules-unanchored` | Possible Node.js dependencies (no package.json beside) | directory named `node_modules` | node/dependency | ambiguous | subtree, opaque | `npm-docs` |

#### JVM (Gradle, Maven)

| Rule | Label | Where | Ecosystem / kind | Confidence | Scope | Source |
|---|---|---|---|---|---|---|
| `jvm.gradle-home` | Gradle user home | registered `jvm.gradle` | jvm/home | recognized | subtree | `gradle-docs` |
| `jvm.gradle-caches` | Gradle caches | `caches` below `jvm.gradle` | jvm/cache | recognized | subtree, opaque | `gradle-docs` |
| `jvm.gradle-wrapper` | Gradle wrapper distributions | `wrapper` below `jvm.gradle` | jvm/toolchain | recognized | subtree, opaque | `gradle-docs` |
| `jvm.gradle-properties` | Gradle user properties | `gradle.properties` below `jvm.gradle` | jvm/config | recognized | entry | `gradle-docs` |
| `jvm.maven-home` | Maven user home | registered `jvm.maven` | jvm/home | recognized | subtree | `maven-docs` |
| `jvm.maven-repository` | Maven local repository | `repository` below `jvm.maven` | jvm/dependency | recognized | subtree, opaque | `maven-docs` |
| `jvm.maven-settings` | Maven user settings | `settings.xml` below `jvm.maven` | jvm/config | recognized | entry | `maven-docs` |
| `jvm.maven-security` | Maven settings security | `settings-security.xml` below `jvm.maven` | jvm/credentials | recognized | entry | `maven-docs` |
| `jvm.maven-target` | Maven build output | `target` beside `pom.xml`; recognized with `classes`, `maven-status`, `maven-archiver` | jvm/build | inferred | subtree, opaque | `maven-docs` |
| `jvm.gradle-build` | Gradle build output | `build` beside `build.gradle` or `build.gradle.kts` or `settings.gradle` or `settings.gradle.kts`; recognized with `classes`, `libs`, `tmp` | jvm/build | inferred | subtree, opaque | `gradle-docs` |
| `jvm.gradle-project-cache` | Gradle project cache | `.gradle` beside `build.gradle` or `build.gradle.kts` or `settings.gradle` or `settings.gradle.kts` | jvm/cache | inferred | subtree, opaque | `gradle-docs` |
| `jvm.src` | JVM project source | `src` beside `pom.xml` or `build.gradle` or `build.gradle.kts` | jvm/source | inferred | subtree | `maven-docs` |

#### Python

| Rule | Label | Where | Ecosystem / kind | Confidence | Scope | Source |
|---|---|---|---|---|---|---|
| `python.pip-cache` | pip cache | registered `pkg.pip` | python/cache | recognized | subtree, opaque | `pip-docs` |
| `python.uv-cache` | uv cache | `uv` below `unix.cache` | python/cache | inferred | subtree, opaque | `uv-docs` |
| `python.htmlcov` | Python coverage report | `htmlcov` beside `pyproject.toml`; recognized with `index.html`, `status.json` | testing/output | inferred | subtree, opaque | `tool-defaults` |
| `python.venv` | Python virtual environment | directory with all of `pyvenv.cfg` | python/dependency | recognized | subtree, opaque | `pep-405` |
| `python.pycache` | Python bytecode cache | directory named `__pycache__` | python/cache | inferred | subtree, opaque | `pep-3147` |
| `python.tool-caches` | Python tool cache | directory named `.pytest_cache`, `.mypy_cache`, `.ruff_cache` | python/cache | inferred | subtree, opaque | `tool-defaults` |

#### C/C++

| Rule | Label | Where | Ecosystem / kind | Confidence | Scope | Source |
|---|---|---|---|---|---|---|
| `cpp.clangd-cache` | clangd index cache | `clangd` below `unix.cache` | cpp/cache | inferred | subtree, opaque | `clangd-docs` |
| `cpp.cmake-build` | CMake build directory | directory with all of `CMakeCache.txt`, `CMakeFiles` | cpp/build | recognized | subtree, opaque | `cmake-docs` |

#### Homebrew

| Rule | Label | Where | Ecosystem / kind | Confidence | Scope | Source |
|---|---|---|---|---|---|---|
| `homebrew.cache` | Homebrew download cache | registered `pkg.homebrew.cache` | homebrew/cache | recognized | subtree, opaque | `homebrew-docs` |
| `homebrew.prefix` | Homebrew installation | registered `pkg.homebrew.prefix` | homebrew/home | recognized | subtree | `homebrew-docs` |
| `homebrew.cellar` | Homebrew installed packages | `Cellar` below `pkg.homebrew.prefix` | homebrew/dependency | recognized | subtree, opaque | `homebrew-docs` |
| `homebrew.caskroom` | Homebrew installed casks | `Caskroom` below `pkg.homebrew.prefix` (macOS only) | homebrew/dependency | recognized | subtree, opaque | `homebrew-docs` |

#### Apple development

| Rule | Label | Where | Ecosystem / kind | Confidence | Scope | Source |
|---|---|---|---|---|---|---|
| `apple.developer-home` | Developer data (~/Library/Developer) | registered `apple.developer` | apple/home | recognized | subtree | `xcode-observed` |
| `apple.xcode-home` | Xcode user data | registered `apple.xcode` | apple/home | recognized | subtree | `xcode-observed` |
| `apple.derived-data` | Xcode DerivedData | registered `apple.xcode.derived-data` | apple/build | recognized | subtree, opaque | `xcode-observed` |
| `apple.archives` | Xcode Archives | registered `apple.xcode.archives` | apple/output | recognized | subtree, opaque | `xcode-observed` |
| `apple.ios-device-support` | iOS DeviceSupport | registered `apple.xcode.ios-device-support` | apple/platform | recognized | subtree, opaque | `xcode-observed` |
| `apple.watchos-device-support` | watchOS DeviceSupport | registered `apple.xcode.watchos-device-support` | apple/platform | recognized | subtree, opaque | `xcode-observed` |
| `apple.tvos-device-support` | tvOS DeviceSupport | registered `apple.xcode.tvos-device-support` | apple/platform | recognized | subtree, opaque | `xcode-observed` |
| `apple.coresimulator` | CoreSimulator data | registered `apple.coresimulator` | apple/platform | recognized | subtree, opaque | `xcode-observed` |
| `apple.xcode-userdata` | Xcode user settings | `UserData` below `apple.xcode` | apple/config | inferred | subtree | `xcode-observed` |
| `apple.toolchains` | Installed Xcode toolchains | `Toolchains` below `apple.developer` | apple/toolchain | inferred | subtree, opaque | `xcode-observed` |
| `apple.swiftpm-cache` | SwiftPM cache | `org.swift.swiftpm` below `macos.caches.user` | apple/cache | inferred | subtree, opaque | `xcode-observed` |
| `apple.xcode-cache` | Xcode cache | `com.apple.dt.Xcode` below `macos.caches.user` | apple/cache | inferred | subtree, opaque | `xcode-observed` |
| `apple.swiftpm-build` | SwiftPM build output | `.build` beside `Package.swift` | apple/build | inferred | subtree, opaque | `swiftpm-docs` |

#### Testing

| Rule | Label | Where | Ecosystem / kind | Confidence | Scope | Source |
|---|---|---|---|---|---|---|
| `testing.playwright` | Playwright browsers | `ms-playwright` below `macos.caches.user` | testing/dependency | recognized | subtree, opaque | `playwright-docs` |
| `testing.playwright-xdg` | Playwright browsers (XDG cache) | `ms-playwright` below `unix.cache` | testing/dependency | recognized | subtree, opaque | `playwright-docs` |
| `testing.playwright-report` | Playwright test report | `playwright-report` beside `package.json` | testing/output | inferred | subtree, opaque | `playwright-docs` |
| `testing.playwright-results` | Playwright test results | `test-results` beside `package.json` | testing/output | inferred | subtree, opaque | `playwright-docs` |

#### IDEs and editors

| Rule | Label | Where | Ecosystem / kind | Confidence | Scope | Source |
|---|---|---|---|---|---|---|
| `ide.jetbrains-cache` | JetBrains caches | `JetBrains` below `macos.caches.user` | ide/cache | inferred | subtree, opaque | `ide-observed` |
| `ide.jetbrains-logs` | JetBrains logs | `JetBrains` below `macos.logs.user` | ide/log | inferred | subtree | `ide-observed` |
| `ide.jetbrains-data` | JetBrains settings and plugins | `JetBrains` below `macos.appsupport` | ide/state | inferred | subtree | `ide-observed` |
| `ide.vscode-data` | VS Code user data | `Code` below `macos.appsupport` | ide/state | inferred | subtree | `ide-observed` |
| `ide.vscode-cache` | VS Code cache | `Code/Cache` below `macos.appsupport` | ide/cache | inferred | subtree | `ide-observed` |
| `ide.vscode-cached-data` | VS Code cached data | `Code/CachedData` below `macos.appsupport` | ide/cache | inferred | subtree | `ide-observed` |
| `ide.vscode-vsix-cache` | VS Code downloaded extensions | `Code/CachedExtensionVSIXs` below `macos.appsupport` | ide/cache | inferred | subtree | `ide-observed` |
| `ide.vscode-logs` | VS Code logs | `Code/logs` below `macos.appsupport` | ide/log | inferred | subtree | `ide-observed` |
| `ide.vscode-extensions` | VS Code extensions | `.vscode/extensions` below `home` (macOS only) | ide/plugin | inferred | subtree, opaque | `ide-observed` |

#### macOS system and application data

| Rule | Label | Where | Ecosystem / kind | Confidence | Scope | Source |
|---|---|---|---|---|---|---|
| `macos.app-caches` | Application caches | registered `macos.caches.user` | macos/cache | recognized | subtree | `targets.md` |
| `macos.system-caches` | System caches | registered `macos.caches.system` | macos/cache | recognized | subtree | `targets.md` |
| `macos.unix-cache` | XDG/Unix cache | registered `unix.cache` (macOS only) | macos/cache | recognized | subtree | `targets.md` |
| `macos.app-logs` | Application logs | registered `macos.logs.user` | macos/log | recognized | subtree | `targets.md` |
| `macos.system-logs` | System logs | registered `macos.logs.system` | macos/log | recognized | subtree | `targets.md` |
| `macos.crash-reports` | Diagnostic and crash reports | `DiagnosticReports` below `macos.logs.user` | macos/log | inferred | subtree | `macos-conventions` |
| `macos.app-support` | Application support data | registered `macos.appsupport` | macos/app-data | recognized | subtree | `targets.md` |
| `macos.containers` | Sandboxed application containers | registered `macos.containers` | macos/app-data | recognized | subtree | `targets.md` |
| `macos.group-containers` | Application group containers | registered `macos.group-containers` | macos/app-data | recognized | subtree | `targets.md` |
| `macos.saved-state` | Saved application state | registered `macos.saved-state` | macos/state | recognized | subtree | `targets.md` |
| `macos.webkit` | WebKit data | registered `macos.webkit` | macos/state | recognized | subtree | `targets.md` |
| `macos.http-storages` | HTTP storages | registered `macos.http-storages` | macos/state | recognized | subtree | `targets.md` |
| `macos.var-folders` | Per-user temporary and cache folders | registered `tmp.var-folders` | macos/temp | recognized | subtree | `targets.md` |
| `macos.var-folders-cache` | Per-user cache folders (C) | `*/*/C` below `tmp.var-folders` | macos/cache | inferred | subtree | `macos-conventions` |
| `macos.var-folders-temp` | Per-user temporary folders (T) | `*/*/T` below `tmp.var-folders` | macos/temp | inferred | subtree | `macos-conventions` |
| `macos.var-tmp` | System temporary storage | registered `tmp.var-tmp` | macos/temp | recognized | subtree | `targets.md` |

#### Personal data

| Rule | Label | Where | Ecosystem / kind | Confidence | Scope | Source |
|---|---|---|---|---|---|---|
| `personal.device-backups` | iOS device backups | registered `personal.mobilesync` | personal/backup | recognized | subtree | `targets.md` |
| `personal.messages` | Messages | registered `personal.messages` | personal/messages | recognized | subtree | `targets.md` |
| `personal.mail` | Mail | registered `personal.mail` | personal/mail | recognized | subtree | `targets.md` |
| `personal.documents` | Documents folder | `Documents` below `home` (macOS only) | personal/documents | recognized | subtree | `macos-conventions` |
| `personal.desktop` | Desktop folder | `Desktop` below `home` (macOS only) | personal/documents | recognized | subtree | `macos-conventions` |
| `personal.downloads` | Downloads folder | `Downloads` below `home` (macOS only) | personal/documents | recognized | subtree | `macos-conventions` |
| `personal.pictures` | Pictures folder | `Pictures` below `home` (macOS only) | personal/documents | recognized | subtree | `macos-conventions` |
| `personal.movies` | Movies folder | `Movies` below `home` (macOS only) | personal/documents | recognized | subtree | `macos-conventions` |
| `personal.music` | Music folder | `Music` below `home` (macOS only) | personal/documents | recognized | subtree | `macos-conventions` |

#### Cloud storage

| Rule | Label | Where | Ecosystem / kind | Confidence | Scope | Source |
|---|---|---|---|---|---|---|
| `cloud.provider-storage` | Cloud storage (File Provider) | registered `cloud.storage` | cloud/cloud | recognized | subtree | `targets.md` |
| `cloud.icloud-drive` | iCloud Drive | `Library/Mobile Documents` below `home` (macOS only) | cloud/cloud | inferred | subtree | `macos-conventions` |

#### Project roots

| Rule | Label | Where | Ecosystem / kind | Confidence | Scope | Source |
|---|---|---|---|---|---|---|
| `project.rust` | Rust project (Cargo.toml) | directory containing `Cargo.toml` | rust/project | inferred | entry | `cargo-book` |
| `project.go` | Go module (go.mod) | directory containing `go.mod` | go/project | inferred | entry | `go-docs` |
| `project.node` | Node.js package (package.json) | directory containing `package.json` | node/project | inferred | entry | `npm-docs` |
| `project.pnpm-workspace` | pnpm workspace (pnpm-workspace.yaml) | directory containing `pnpm-workspace.yaml` | node/project | inferred | entry | `npm-docs` |
| `project.maven` | Maven project (pom.xml) | directory containing `pom.xml` | jvm/project | inferred | entry | `maven-docs` |
| `project.gradle` | Gradle project (build.gradle) | directory containing `build.gradle` | jvm/project | inferred | entry | `gradle-docs` |
| `project.gradle-kts` | Gradle project (build.gradle.kts) | directory containing `build.gradle.kts` | jvm/project | inferred | entry | `gradle-docs` |
| `project.gradle-settings` | Gradle build (settings.gradle) | directory containing `settings.gradle` | jvm/project | inferred | entry | `gradle-docs` |
| `project.gradle-settings-kts` | Gradle build (settings.gradle.kts) | directory containing `settings.gradle.kts` | jvm/project | inferred | entry | `gradle-docs` |
| `project.python` | Python project (pyproject.toml) | directory containing `pyproject.toml` | python/project | inferred | entry | `pyproject-spec` |
| `project.cmake` | CMake project (CMakeLists.txt) | directory containing `CMakeLists.txt` | cpp/project | inferred | entry | `cmake-docs` |
| `project.swiftpm` | Swift package (Package.swift) | directory containing `Package.swift` | apple/project | inferred | entry | `swiftpm-docs` |
| `project.git` | Git working copy (.git) | directory containing `.git` | git/project | inferred | entry | `git-docs` |

#### Git

| Rule | Label | Where | Ecosystem / kind | Confidence | Scope | Source |
|---|---|---|---|---|---|---|
| `git.repository` | Git repository data | `.git` beside `.git` | git/repository | inferred | subtree, opaque | `git-docs` |


#### Linux

Every rule in this table is *(Linux only)*.

| Rule | Label | Where | Ecosystem / kind | Confidence | Scope | Source |
|---|---|---|---|---|---|---|
| `linux.xdg-cache` | XDG cache | registered `unix.cache` | linux/cache | recognized | subtree | `targets.md` |
| `linux.xdg-config` | XDG configuration | registered `unix.config` | linux/config | recognized | subtree | `targets.md` |
| `linux.xdg-data` | XDG application data | registered `unix.data` | linux/app-data | recognized | subtree | `targets.md` |
| `linux.xdg-state` | XDG application state | registered `unix.state` | linux/state | recognized | subtree | `targets.md` |
| `linux.tmp` | System temporary storage (/tmp) | registered `tmp.tmp` | linux/temp | recognized | subtree | `targets.md` |
| `linux.var-tmp` | Persistent temporary storage (/var/tmp) | registered `linux.var-tmp` | linux/temp | recognized | subtree | `targets.md` |
| `personal.xdg-desktop` | Desktop folder (user-dirs.dirs) | context `xdg.desktop` | personal/documents | recognized | subtree | `xdg-user-dirs` |
| `personal.xdg-download` | Download folder (user-dirs.dirs) | context `xdg.download` | personal/documents | recognized | subtree | `xdg-user-dirs` |
| `personal.xdg-documents` | Documents folder (user-dirs.dirs) | context `xdg.documents` | personal/documents | recognized | subtree | `xdg-user-dirs` |
| `personal.xdg-music` | Music folder (user-dirs.dirs) | context `xdg.music` | personal/documents | recognized | subtree | `xdg-user-dirs` |
| `personal.xdg-pictures` | Pictures folder (user-dirs.dirs) | context `xdg.pictures` | personal/documents | recognized | subtree | `xdg-user-dirs` |
| `personal.xdg-videos` | Videos folder (user-dirs.dirs) | context `xdg.videos` | personal/documents | recognized | subtree | `xdg-user-dirs` |
| `ide.jetbrains-cache-xdg` | JetBrains caches (XDG cache) | `JetBrains` below `unix.cache` | ide/cache | inferred | subtree, opaque | `jetbrains-source` |
| `ide.jetbrains-logs-xdg` | JetBrains logs (XDG cache) | `JetBrains/*/log` below `unix.cache` | ide/log | inferred | subtree | `jetbrains-source` |
| `ide.jetbrains-config-xdg` | JetBrains settings (XDG configuration) | `JetBrains` below `unix.config` | ide/config | inferred | subtree | `jetbrains-source` |
| `ide.jetbrains-data-xdg` | JetBrains plugins and data (XDG data) | `JetBrains` below `unix.data` | ide/state | inferred | subtree | `jetbrains-source` |
| `ide.vscode-data-xdg` | VS Code user data (XDG configuration) | `Code` below `unix.config` | ide/state | inferred | subtree | `vscode-source` |
| `ide.vscode-cache-xdg` | VS Code cache (XDG configuration) | `Code/Cache` below `unix.config` | ide/cache | inferred | subtree | `electron-convention` |
| `ide.vscode-cached-data-xdg` | VS Code cached data (XDG configuration) | `Code/CachedData` below `unix.config` | ide/cache | inferred | subtree | `vscode-source` |
| `ide.vscode-vsix-cache-xdg` | VS Code downloaded extensions (XDG configuration) | `Code/CachedExtensionVSIXs` below `unix.config` | ide/cache | inferred | subtree | `vscode-source` |
| `ide.vscode-logs-xdg` | VS Code logs (XDG configuration) | `Code/logs` below `unix.config` | ide/log | inferred | subtree | `vscode-source` |
| `ide.vscode-extensions-linux` | VS Code extensions | `.vscode/extensions` below `home` | ide/plugin | inferred | subtree, opaque | `vscode-source` |

The six personal folders have no default: a label exists only where the
user's `user-dirs.dirs` names the folder ([targets.md](targets.md#personal-folders));
a folder disabled there (`"$HOME"`) or a file that cannot be read completely
labels nothing, and the English names are never assumed.

### Platforms

The rule tables are shared; a rule that describes one platform's convention
says so (`Rule::only`, set by `.darwin()` or `.linux()`). The engine skips a
location rule whose platform differs from the context's
(`Locations::platform`, taken from the target resolution); a context with no
platform fires no platform rule. Project, signature and naming rules hold on
every platform.

*macOS only*: the rules that rest on `macos-conventions` for a path below the
home directory (`personal.documents`, `personal.desktop`,
`personal.downloads`, `personal.pictures`, `personal.movies`,
`personal.music`, `cloud.icloud-drive`), `macos.unix-cache` (the shared
`unix.cache` registration, labelled as a macOS application location),
`homebrew.caskroom` (casks are a macOS feature of Homebrew) and
`ide.vscode-extensions` (its evidence, `ide-observed`, is a macOS
observation; `ide.vscode-extensions-linux` describes the same path from the
VS Code source). Rules anchored at a location only the macOS registry has
(`macos.*`, `apple.*`, `personal.mobilesync`, ...) cannot fire elsewhere.

*Evidence that holds on Linux.* A location rule that can fire on Linux
(anchored at the home directory or at a location the Linux registry or its
context table has) cites one of: `claude-code-docs` (the configuration
directory reference names `~/.claude` without a macOS or Linux distinction;
only Windows maps it elsewhere, read 2026-12-20), `codex-source`,
`codex-unverified` (`CODEX_HOME` defaults to `~/.codex` on every Unix),
`cargo-book`, `rustup-book`, `go-docs`, `npm-docs`, `pnpm-docs`,
`yarn-docs`, `bun-docs`, `gradle-docs`, `maven-docs`, `pip-docs`,
`uv-docs`, `clangd-docs`, `homebrew-docs` (Homebrew on Linux),
`playwright-docs`, `xdg-user-dirs`, `jetbrains-source`, `vscode-source`,
`electron-convention`, or `targets.md` for the registered location itself.
The unit test `location_rules_on_linux_cite_linux_evidence` keeps this list
and the rules consistent, and `offered_ecosystems_match_the_rules` keeps the
ecosystems listed in each platform's help (`Ecosystem::offered`): macOS does
not list `linux`, Linux lists neither `macos` nor `cloud`.

### Source and evidence inventory

Every rule names its evidence in its `source` key. "Verified" means the
layout was compared with the primary source while this layer was written;
"documented" means a public document describes the layout but it was not
re-fetched and compared during this work; "observed" means a convention seen
on developer machines without a published contract. Where a layout is not
verified, its rules are at most `inferred`, and unknown names stay
unclassified or fall back to the generic state label of the tool's home.

| Source key | Evidence | Status | Notes |
|---|---|---|---|
| `claude-code-docs` | Claude Code documentation (`code.claude.com/docs`: settings, memory, plugins, sessions) for the layout of the user configuration directory (`~/.claude`, or `CLAUDE_CONFIG_DIR`) and `~/.claude.json`; project `.claude/` and agent worktrees | **verified** against the documentation | `~/.claude/projects` (session transcripts), `history.jsonl`, `settings.json`, `plugins`, `skills`, `commands`, `agents`, `CLAUDE.md`, `.credentials.json` as documented; the remaining names (`debug`, `shell-snapshots`, `session-env`, `file-history`, `paste-cache`, `plans`, `tasks`, `uploads`, `backups`, legacy `todos`, `statsig`) are directories Claude Code creates but whose layout is an implementation detail; unknown names fall back to `claude.home`. |
| `codex-source` | `openai/codex` open-source repository: `CODEX_HOME` defaulting to `~/.codex`, and the `history.jsonl` file | **verified** against the source for these names only | The official documentation host could not be reached while writing the rules. |
| `codex-unverified` | Other names under `~/.codex` (`sessions`, `archived_sessions`, `log`, `memories`, `skills`, `prompts`, `worktrees`, `config.toml`, `auth.json`) | **not verified** | Capped at `inferred`; names are conventions seen in the tool's own documentation and discussions, not compared with its source. |
| `electron-convention` | Claude Desktop under `~/Library/Application Support/Claude`: Electron's standard `Cache`, `Code Cache`, `GPUCache`, `Local Storage`, `IndexedDB`, `logs`; on Linux, the Chromium `Cache` in VS Code's user data directory | **not verified** (the application is closed source; this is the Electron convention) | Capped at `inferred`; app-specific names (conversation or project stores) are deliberately not labelled. |
| `targets.md` | This repository's [targets.md](targets.md): the registered location and its stated purpose | documented (in this repository) | Evidence about *where* the tool keeps data. |
| `cargo-book` | The Cargo Book: `CARGO_HOME` (`registry`, `git`, `bin`, `config.toml`, `credentials.toml`), build `target/`, `CACHEDIR.TAG` | documented | `CACHEDIR.TAG` and `.rustc_info.json` inside `target` raise `target` to `recognized`. |
| `rustup-book` | The rustup book: `RUSTUP_HOME` (`toolchains`, `downloads`, `tmp`, `settings.toml`) | documented | |
| `go-docs` | Go documentation: `GOPATH` (`bin`, `pkg/mod`, `pkg/mod/cache/download`), `GOCACHE`, `go.mod` | documented | |
| `npm-docs` | npm documentation: `node_modules` layout (`.package-lock.json`, `.bin`), npm cache (`~/.npm`, `_cacache`, `_logs`), `package.json` | documented | |
| `pnpm-docs` | pnpm documentation: content-addressable store, `node_modules/.pnpm`, `pnpm-workspace.yaml` | documented | |
| `yarn-docs` | Yarn documentation: classic cache, Berry global folder | documented | |
| `bun-docs` | Bun documentation: install cache `~/.bun/install/cache` | documented | |
| `gradle-docs` | Gradle documentation: `GRADLE_USER_HOME` (`caches`, `wrapper`, `gradle.properties`), project `build/` and `.gradle/` | documented | |
| `maven-docs` | Maven documentation: `~/.m2` (`repository`, `settings.xml`, `settings-security.xml`), project `target/` | documented | |
| `pip-docs` | pip documentation: cache directory | documented | |
| `uv-docs` | uv documentation: cache directory | documented | |
| `pep-405` | PEP 405: virtual environments carry `pyvenv.cfg` | documented (standard) | |
| `pep-3147` | PEP 3147: `__pycache__` | documented (standard) | |
| `pyproject-spec` | PyPA `pyproject.toml` specification | documented (standard) | |
| `cmake-docs` | CMake documentation: `CMakeCache.txt`, `CMakeFiles` in a build tree | documented | |
| `clangd-docs` | clangd documentation: index cache | documented | |
| `swiftpm-docs` | SwiftPM documentation: `Package.swift`, `.build` | documented | |
| `git-docs` | Git documentation: `.git` directory or file | documented | |
| `homebrew-docs` | Homebrew documentation: cache, prefix, `Cellar`, `Caskroom` | documented | |
| `playwright-docs` | Playwright documentation: browser cache (`ms-playwright`), `playwright-report`, `test-results` | documented | |
| `tool-defaults` | Default output names of common test tools (`coverage` with `lcov.info`, `htmlcov` with `index.html`) and Python tool caches | observed | Only with a project marker (and, where listed, a tool-created file) or a tool-specific name. |
| `xcode-observed` | Xcode and CoreSimulator data (`DerivedData`, `Archives`, `iOS DeviceSupport`, `CoreSimulator`, SwiftPM and Xcode caches) | observed (not a published contract); **not exercised on macOS in this work** | |
| `ide-observed` | JetBrains caches, logs and settings; VS Code and Cursor-style data, extensions and caches | observed; **not exercised on macOS in this work** | macOS only. |
| `jetbrains-source` | `JetBrains/intellij-community` at `69f3bd2fc1129de9078ffd2540ab0cd0ef5b9e6e`, `platform/util/src/com/intellij/openapi/application/PathManager.java`: on Linux the configuration directory is `$XDG_CONFIG_HOME` (or `~/.config`) `/JetBrains/<selector>` (L531), plugins `$XDG_DATA_HOME` (or `~/.local/share`) `/JetBrains/<selector>` (L587), the system (cache) directory `$XDG_CACHE_HOME` (or `~/.cache`) `/JetBrains/<selector>` (L638) and logs its `log` child (L691); the vendor directory defaults to `JetBrains` (L1112–1126) | **verified** against the source for these paths | Capped at `inferred`: an IDE can be configured elsewhere (`idea.properties`), a product can carry another vendor name, and the contents of `<selector>` are not labelled. JetBrains uses a relative `XDG_*` value as given; the registry falls back to the default ([targets.md](targets.md#linux)). |
| `vscode-source` | `microsoft/vscode` at `efda38e70c05a91a89e6d8261990aa2463b935bd`: `src/vs/platform/environment/node/userDataPath.ts` L98–100 (on Linux the user data directory is `$XDG_CONFIG_HOME` or `~/.config`, joined with the product name), `src/mainImpl.ts` L60 (the product name is `nameShort`) and L676 (`CachedData`), `src/vs/platform/environment/common/environmentService.ts` L82 (`logs`), L133 (`CachedExtensionVSIXs`) and L153 (extensions in `~/<dataFolderName>/extensions`); the documentation `microsoft/vscode-docs` at `21b07591b1100a7a86ba60b3b62d1abebe1c5c8e` for the names of Microsoft's build on Linux: `docs/configure/settings.md` L154 (`$HOME/.config/Code/User/settings.json`) and `docs/configure/extensions/extension-marketplace.md` L319 (`~/.vscode/extensions`) | **verified** against the source (layout) and the documentation (the names `Code` and `.vscode`) | The repository's own `product.json` names `Code - OSS` and `.vscode-oss`; other builds use other names and are not labelled. Capped at `inferred`: `VSCODE_PORTABLE`, `VSCODE_APPDATA` and `--user-data-dir` move the directory. |
| `xdg-user-dirs` | xdg-user-dirs 0.20 (`src/xdg-user-dir-lookup.c`, README): the location and syntax of `user-dirs.dirs` and that `"$HOME/"` disables an entry ([targets.md](targets.md#linux-sources)) | **verified** against the source | The folders it names are the user's own (Desktop, Download, Documents, Music, Pictures, Videos); labels come only from the user's file. |
| `macos-conventions` | macOS conventions: `~/Library/Caches`, `Logs`, `Application Support`, `Containers`, `Group Containers`, `Saved Application State`, `/var/folders`, user folders | documented by Apple, as conventions | Labels the *role* of a location, not what an application stores there. |

## Known limitations

* **No content inspection.** A label cannot be better than a name and a
  position in the tree. Two different tools may use the same directory name
  beside the same marker; the engine reports that as `ambiguous` only when
  both rules exist.
* **Markers must be in the scan.** A project whose marker is outside the
  scanned roots (or excluded, or without metadata) is invisible to project
  rules. Scan the project root, or a parent of it. Registered locations do
  not have this limitation ([narrow scans](#registered-locations-and-narrow-scans)),
  but their labels are then at most `inferred`.
* **Opaque context from outside the scan** covers registered locations and
  tool-defined names (`node_modules`, `__pycache__`, ...) in the scan root's
  path. A narrow scan inside a project-relative build directory (`target`
  beside a `Cargo.toml` outside the scan) is not recognized as build output,
  so project discovery can run inside it (packaged manifests there are rare).
* **Context is not the enclosing artifact.** A narrow scan of one session
  transcript is labelled as a session (context, `inferred`), and its figures
  are that file's bytes. Nothing says how large the whole location is or what
  else it holds; scan the location to measure it.
* **No signature contents.** Typed evidence checks kinds, never contents: a
  regular file named `CACHEDIR.TAG` with arbitrary contents corroborates.
* **Moved locations.** A tool configured to keep data elsewhere is recognized
  only if the target registry resolves that path (environment variable or
  configuration file; `--probe` for tools that must be asked). A moved,
  unregistered directory is classified only by project and naming rules.
* **Tool versions.** Layouts change between versions. Rules cover the layout
  documented now; unknown names are unclassified or generic state, never
  guessed.
* **macOS and Linux.** The engine is OS-agnostic and tested on Linux with
  in-memory fixtures. The macOS locations in the rule tables were not exercised
  against a real macOS home directory while writing this layer (see
  [performance.md](performance.md) for what was measured and where), and the
  Linux editor layouts were read in source, not observed in a desktop
  session.
* **Personal folders on Linux** are labelled only from `user-dirs.dirs`. A
  desktop without the file (or with it unreadable, or with an unsupported
  value) has no personal-folder labels, even where `~/Documents` exists.
* **Hard-link attribution** follows the scan's first-path attribution, not
  a "primary owner" notion; the same allocation can be unique in a different
  group in a scan with a different root order.
* **Case-insensitive volumes.** Names are compared exactly. On a
  case-insensitive filesystem a project file spelled `cargo.toml` is the same
  file as `Cargo.toml`, but the scan stores the name the kernel reports, and
  the engine does not fold it (the conservative choice: no false positives).
