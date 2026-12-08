# Development artifact classification

`sweep` measures storage. The classification layer says **what** the measured
storage is, as far as the evidence in the scan supports, and how sure it is. It
never says what may be deleted.

> **Recognition is not permission.** Nothing in this layer, the CLI output, the
> JSON or the explorer says that something is safe to delete, disposable,
> stale, unused or reclaimable. There is no such field, no cleanup suggestion,
> no age-based judgement and no command that acts on a label. A label tells you
> what a directory most likely *is*; whether you still need it is your call
> and, for a later component, a policy question. See
> [accounting.md](accounting.md) for why even "reclaimable" cannot be derived
> from sizes.

## Contents

1. [Design in one page](#design-in-one-page)
2. [Dimensions](#dimensions)
3. [Evidence and confidence](#evidence-and-confidence)
4. [Precedence, layers and inheritance](#precedence-layers-and-inheritance)
5. [Project recognition](#project-recognition)
6. [Grouped storage accounting](#grouped-storage-accounting)
7. [Unclassified storage](#unclassified-storage)
8. [Uncertainty: what stays unknown](#uncertainty-what-stays-unknown)
9. [Command line: `sweep artifacts`](#command-line-sweep-artifacts)
10. [Explorer](#explorer)
11. [JSON](#json)
12. [Safety contract](#safety-contract)
13. [Adding or changing a rule](#adding-or-changing-a-rule)
14. [Rule inventory](#rule-inventory)
15. [Source and evidence inventory](#source-and-evidence-inventory)
16. [Known limitations](#known-limitations)

## Design in one page

* **Input.** The immutable `storage::ScanResult` and the resolved target
  registry (`classify::Locations`: the home directory and each registered
  target's resolved path). Nothing else: the engine does not list
  directories, read files, run tools (`git`, `cargo`, `npm`, ...) or touch the
  filesystem in any way. Project structure is found by exact child-name
  lookups in the in-memory tree (binary search over the name-sorted
  children), so "is there a `Cargo.toml` beside this `target`?" costs no I/O.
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
  predicate (checked every 4096 directories or entries) and return `None`
  when it fires; no partial index is ever returned.
* **No plugins, no database, no async, no scripting.** Adding a rule means
  adding a line to `src/classify/rules/` (see
  [Adding or changing a rule](#adding-or-changing-a-rule)).

Module map (`src/classify/`):

| Module | Role |
|---|---|
| `model` | The vocabulary: `Ecosystem`, `Kind`, `Confidence`, `Basis`, `Scope`, `Layer`, `Marker`, `Place`, `Rule`. Pure data. |
| `rules` | The rule tables (`ai`, `dev`, `macos`, `project`). Pure data plus the tests that keep this document complete. |
| `engine` | `classify()`: registered-location anchoring, one preorder walk over the scan's directories for project structure, conflict resolution. |
| `index` | `Classification`: the sparse index, `effective()` (labels and evidence of any entry), `primary()`. |
| `summary` | `Summary::compute()`: grouped accounting; `unclassified_locations()`. |

## Dimensions

A label is not one string. Each rule states, separately:

| Dimension | Values | Meaning |
|---|---|---|
| **Ecosystem** (tool) | `codex`, `claude`, `rust`, `go`, `node`, `jvm`, `python`, `cpp`, `apple`, `homebrew`, `testing`, `ide`, `git`, `macos`, `personal`, `cloud`, `generic` | Whose artifact it is. |
| **Kind** (artifact kind) | `build`, `cache`, `dependency`, `toolchain`, `log`, `session`, `history`, `config`, `credentials`, `memory`, `plugin`, `temp`, `output`, `workspace`, `state`, `app-data`, `backup`, `mail`, `messages`, `cloud`, `documents`, `project`, `source`, `repository`, `platform`, `home` | What role it plays. Kinds name roles, never advice. |
| **Basis** (evidence) | `registered-location`, `layout`, `project-marker`, `naming-convention` | Which kind of evidence matched. |
| **Confidence** | `recognized`, `inferred`, `ambiguous` | How strongly the evidence supports the label (below). |
| **Scope** | `entry`, `subtree` | Whether the label describes only the matched entry (a file such as `settings.json`) or everything below it (a directory such as `projects/`). |
| **Provenance** | `direct`, `inherited` (from which ancestor, how many levels up) | Whether a rule matched this very entry. |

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
   directory carrying the tool's own signature files (`pyvenv.cfg`;
   `CMakeCache.txt` and `CMakeFiles`). Existence of the signature files is
   checked by name only.
3. **Project marker** (`project-marker`): a conventional entry beside a
   project marker file (`target` beside `Cargo.toml`).
4. **Naming convention** (`naming-convention`): a name defined by a tool or a
   standard that users do not usually pick (`__pycache__`, `.pytest_cache`).
   Only ever `inferred` or `ambiguous`.

Confidence is derived from the evidence, never from the name alone:

| Confidence | When |
|---|---|
| `recognized` | The location is registered, or the layout is documented by the tool (verified against its documentation or source; see the [source inventory](#source-and-evidence-inventory)), or the tool's own signature files are present (`CACHEDIR.TAG` in a `target` beside `Cargo.toml`). |
| `inferred` | A project marker or a naming convention supports it (`target` beside `Cargo.toml`), or the label is **inherited** from an ancestor. An inherited label is never stronger than `inferred`: it says nothing about the entry itself. Layouts whose evidence was not verified (`codex-unverified`, `electron-convention`) are capped at `inferred`. |
| `ambiguous` | The evidence is weak or conflicting: a name that is specific to one tool but has no project marker (`node_modules` without `package.json`), or two equally specific rules of different ecosystems or kinds match (`target` beside both `Cargo.toml` and `pom.xml`). All conflicting rules are kept as alternatives, reported next to the primary one; the primary is the first in rule order, deterministically. |

What is **never** evidence, alone or in combination:

* a file extension, a modification time, an access time or an age;
* a generic word: `target`, `build`, `dist`, `out`, `cache`, `tmp`, `logs`,
  `bin`, `coverage` and `.cache` are not classified without a project marker
  or a registered location (tests pin each of them);
* the content of any file. Names are compared as bytes, exactly: no UTF-8
  conversion, no Unicode normalisation, no case folding. Names that merely
  contain a marker (`Cargo.toml.bak`, `cargo.toml`) are not markers.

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
* **Inclusive** is the subtree figure of an artifact root. A group's inclusive
  total sums only its **outermost** roots (those with no ancestor root in the
  same group), so a nested root of the same group is not counted twice; an
  inclusive figure can contain bytes attributed to other groups, and the
  inclusive figures of different groups overlap. They are never summed.
* **Artifact count** is the number of *direct* labels in the group that have
  attributed storage; an inherited label is not an artifact.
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

* A registered location absent from the scan labels nothing: absence from the
  scan is not evidence about the disk (it may be excluded, outside the scanned
  roots, or on another filesystem).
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
`--exclude`, `--cross-devices`, `--workers`, `--probe`, `--no-progress`),
classifies the immutable result and prints the grouped summary followed by the
artifact roots. Target discovery, existence checks and root resolution run on
the engine's pool. Ctrl+C during the scan classifies what was read (the
figures are lower bounds, marked `≥`); Ctrl+C during classification stops with
the interrupted exit status and prints no partial classification.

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
Scanned 40 entries in 1.5s (INCOMPLETE - some locations could not be read); classified with 169 rules

Storage by ecosystem (each entry's own bytes are counted in exactly one group)
  ALLOCATED     LOGICAL ARTIFACTS  GROUP
     2.7 MB      2.7 MB         3  Rust
   500.0 KB    500.0 KB         1  Node.js
    63.1 KB     59.1 KB         3  Claude
 ≥ 266.4 KB  ≥ 250.2 KB            unclassified (no label describes it)
   ≥ 3.5 MB    ≥ 3.5 MB            TOTAL (equals the scan total)

≥ marks figures that are minimums: some entries could not be read.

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
  location, confidence); `Enter` on a group lists its artifact roots, `Enter`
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
`scan_allocated_bytes`, `attributed_allocated_bytes`, `unclassified`, `groups`),
`matched`, `artifacts` (path, rule, label, ecosystem, kind, confidence, basis,
source, scope, layer, subtree and exclusive figures, `complete`, `also`) or, with
`--unclassified`, `unclassified_locations`, and `issues`. Evidence and
provenance (`basis`, `source`, `rule`, `layer`, `also[].via`) are part of every
artifact.

## Safety contract

* The classification code has no mutating call (`clippy.toml` bans them for the
  whole crate) and no `unsafe`; it never opens a file or directory, never
  starts a process and never calls `git` or a build tool.
* Credentials and secrets are labelled by **name only** (`claude.credentials`,
  `rust.cargo-credentials`): file contents are never read.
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

Every rule appears here (the unit test `rules_are_documented` fails when one is missing, and `sources_are_inventoried` when a source key is not in the evidence inventory below). Rules are listed in table order, which is also the tie-break order. *Scope* `entry` rules describe only the matched entry; `opaque` rules stop project discovery below them.

#### Claude Code

| Rule | Label | Where | Ecosystem / kind | Confidence | Scope | Source |
|---|---|---|---|---|---|---|
| `claude.home` | Claude Code home directory (other contents) | registered `ai.claude.home` | claude/state | recognized | subtree | `claude-code-docs` |
| `claude.sessions` | Claude Code session transcripts | `projects` below `ai.claude.home` | claude/session | recognized | subtree | `claude-code-docs` |
| `claude.history` | Claude Code prompt history | `history.jsonl` below `ai.claude.home` | claude/history | recognized | entry | `claude-code-docs` |
| `claude.file-history` | Claude Code file checkpoints | `file-history` below `ai.claude.home` | claude/history | recognized | subtree | `claude-code-docs` |
| `claude.plugins` | Claude Code plugins and marketplaces | `plugins` below `ai.claude.home` | claude/plugin | recognized | subtree | `claude-code-docs` |
| `claude.skills` | Claude Code skills | `skills` below `ai.claude.home` | claude/plugin | recognized | subtree | `claude-code-docs` |
| `claude.commands` | Claude Code commands | `commands` below `ai.claude.home` | claude/plugin | recognized | subtree | `claude-code-docs` |
| `claude.agents` | Claude Code subagents | `agents` below `ai.claude.home` | claude/plugin | recognized | subtree | `claude-code-docs` |
| `claude.settings` | Claude Code settings | `settings.json` below `ai.claude.home` | claude/config | recognized | entry | `claude-code-docs` |
| `claude.instructions` | Claude Code user instructions | `CLAUDE.md` below `ai.claude.home` | claude/memory | recognized | entry | `claude-code-docs` |
| `claude.credentials` | Claude Code login credentials | `.credentials.json` below `ai.claude.home` | claude/credentials | recognized | entry | `claude-code-docs` |
| `claude.debug` | Claude Code debug logs | `debug` below `ai.claude.home` | claude/log | recognized | subtree | `claude-code-docs` |
| `claude.shell-snapshots` | Claude Code shell snapshots | `shell-snapshots` below `ai.claude.home` | claude/temp | recognized | subtree | `claude-code-docs` |
| `claude.session-env` | Claude Code per-session environment | `session-env` below `ai.claude.home` | claude/temp | recognized | subtree | `claude-code-docs` |
| `claude.plans` | Claude Code plans | `plans` below `ai.claude.home` | claude/session | recognized | subtree | `claude-code-docs` |
| `claude.tasks` | Claude Code tasks | `tasks` below `ai.claude.home` | claude/session | recognized | subtree | `claude-code-docs` |
| `claude.paste-cache` | Claude Code paste cache | `paste-cache` below `ai.claude.home` | claude/cache | recognized | subtree | `claude-code-docs` |
| `claude.uploads` | Claude Code uploads | `uploads` below `ai.claude.home` | claude/session | recognized | subtree | `claude-code-docs` |
| `claude.backups` | Claude Code configuration backups | `backups` below `ai.claude.home` | claude/config | recognized | subtree | `claude-code-docs` |
| `claude.legacy-todos` | Claude Code todo lists (legacy) | `todos` below `ai.claude.home` | claude/session | recognized | subtree | `claude-code-docs` |
| `claude.legacy-statsig` | Claude Code feature-flag cache (legacy) | `statsig` below `ai.claude.home` | claude/cache | recognized | subtree | `claude-code-docs` |
| `claude.global-config` | Claude Code global configuration and state | `.claude.json` below `home` | claude/config | recognized | entry | `claude-code-docs` |
| `claude.cli-cache` | Claude CLI cache | registered `ai.claude.cli-cache` | claude/cache | recognized | subtree | `targets.md` |
| `claude.project-config` | Claude Code project configuration | `.claude` beside any project marker | claude/config | inferred | subtree | `claude-code-docs` |
| `claude.project-worktrees` | Claude Code agent worktrees | `.claude/worktrees` beside any project marker | claude/workspace | inferred | subtree | `claude-code-docs` |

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
| `codex.home` | Codex home directory (other contents) | registered `ai.codex.home` | codex/state | recognized | subtree | `codex-source` |
| `codex.history` | Codex prompt history | `history.jsonl` below `ai.codex.home` | codex/history | recognized | entry | `codex-source` |
| `codex.config` | Codex configuration | `config.toml` below `ai.codex.home` | codex/config | inferred | entry | `codex-unverified` |
| `codex.auth` | Codex login credentials | `auth.json` below `ai.codex.home` | codex/credentials | inferred | entry | `codex-unverified` |
| `codex.sessions` | Codex session transcripts | `sessions` below `ai.codex.home` | codex/session | inferred | subtree | `codex-unverified` |
| `codex.archived-sessions` | Codex archived session transcripts | `archived_sessions` below `ai.codex.home` | codex/session | inferred | subtree | `codex-unverified` |
| `codex.logs` | Codex logs | `log` below `ai.codex.home` | codex/log | inferred | subtree | `codex-unverified` |
| `codex.memories` | Codex memories | `memories` below `ai.codex.home` | codex/memory | inferred | subtree | `codex-unverified` |
| `codex.skills` | Codex skills | `skills` below `ai.codex.home` | codex/plugin | inferred | subtree | `codex-unverified` |
| `codex.prompts` | Codex custom prompts | `prompts` below `ai.codex.home` | codex/config | inferred | subtree | `codex-unverified` |
| `codex.worktrees` | Codex agent worktrees | `worktrees` below `ai.codex.home` | codex/workspace | inferred | subtree | `codex-unverified` |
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
| `homebrew.caskroom` | Homebrew installed casks | `Caskroom` below `pkg.homebrew.prefix` | homebrew/dependency | recognized | subtree, opaque | `homebrew-docs` |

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
| `ide.vscode-extensions` | VS Code extensions | `.vscode/extensions` below `home` | ide/plugin | inferred | subtree, opaque | `ide-observed` |

#### macOS system and application data

| Rule | Label | Where | Ecosystem / kind | Confidence | Scope | Source |
|---|---|---|---|---|---|---|
| `macos.app-caches` | Application caches | registered `macos.caches.user` | macos/cache | recognized | subtree | `targets.md` |
| `macos.system-caches` | System caches | registered `macos.caches.system` | macos/cache | recognized | subtree | `targets.md` |
| `macos.unix-cache` | XDG/Unix cache | registered `unix.cache` | macos/cache | recognized | subtree | `targets.md` |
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
| `personal.documents` | Documents folder | `Documents` below `home` | personal/documents | recognized | subtree | `macos-conventions` |
| `personal.desktop` | Desktop folder | `Desktop` below `home` | personal/documents | recognized | subtree | `macos-conventions` |
| `personal.downloads` | Downloads folder | `Downloads` below `home` | personal/documents | recognized | subtree | `macos-conventions` |
| `personal.pictures` | Pictures folder | `Pictures` below `home` | personal/documents | recognized | subtree | `macos-conventions` |
| `personal.movies` | Movies folder | `Movies` below `home` | personal/documents | recognized | subtree | `macos-conventions` |
| `personal.music` | Music folder | `Music` below `home` | personal/documents | recognized | subtree | `macos-conventions` |

#### Cloud storage

| Rule | Label | Where | Ecosystem / kind | Confidence | Scope | Source |
|---|---|---|---|---|---|---|
| `cloud.provider-storage` | Cloud storage (File Provider) | registered `cloud.storage` | cloud/cloud | recognized | subtree | `targets.md` |
| `cloud.icloud-drive` | iCloud Drive | `Library/Mobile Documents` below `home` | cloud/cloud | inferred | subtree | `macos-conventions` |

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
| `electron-convention` | Claude Desktop under `~/Library/Application Support/Claude`: Electron's standard `Cache`, `Code Cache`, `GPUCache`, `Local Storage`, `IndexedDB`, `logs` | **not verified** (the application is closed source; this is the Electron convention) | Capped at `inferred`; app-specific names (conversation or project stores) are deliberately not labelled. |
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
| `ide-observed` | JetBrains caches, logs and settings; VS Code and Cursor-style data, extensions and caches | observed; **not exercised on macOS in this work** | |
| `macos-conventions` | macOS conventions: `~/Library/Caches`, `Logs`, `Application Support`, `Containers`, `Group Containers`, `Saved Application State`, `/var/folders`, user folders | documented by Apple, as conventions | Labels the *role* of a location, not what an application stores there. |

## Known limitations

* **No content inspection.** A label cannot be better than a name and a
  position in the tree. Two different tools may use the same directory name
  beside the same marker; the engine reports that as `ambiguous` only when
  both rules exist.
* **Markers must be in the scan.** A project whose marker is outside the
  scanned roots (or excluded, or unreadable) is invisible to project rules.
  Scan the project root, or a parent of it.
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
  [performance.md](performance.md) for what was measured and where).
* **Hard-link attribution** follows the scan's first-path attribution, not
  a "primary owner" notion; the same allocation can be unique in a different
  group in a scan with a different root order.
* **Case-insensitive volumes.** Names are compared exactly. On a
  case-insensitive filesystem a project file spelled `cargo.toml` is the same
  file as `Cargo.toml`, but the scan stores the name the kernel reports, and
  the engine does not fold it (the conservative choice: no false positives).
