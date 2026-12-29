# JSON output

When a report is produced, `--json` writes one document to **stdout**.
Progress and diagnostics go to **stderr**. Check [exit status](#exit-codes)
as well as `schema_version`. Some errors and interruptions produce no
document. See [scripting examples](cli.md#using-reports-in-scripts).

Provenance: the schema is the one defined by the Go prototype
(`docs/json-output.md`, ziflex/sweep#1 at `2d31372`). The Rust implementation
keeps **`schema_version: 1`**: field names, order, types and meaning are
unchanged, and the prototype's two golden documents
(`tests/golden/go-scan.golden.json`, `go-files.golden.json`) are reproduced
byte for byte from the same in-memory fixture. Differences are listed at the
end.

## Versioning and compatibility rules

* `schema_version` is `1`. Renaming, removing or changing the meaning of a field
  increments the version.
* Fields may be **added** without a version change; consumers must ignore
  unknown fields.
* Enumerations may gain **new values** without a version change; **consumers
  must tolerate unknown enum values** (treat an unknown issue class as `error`,
  an unknown source or state as opaque text). Values added by the Rust
  implementation are marked *(added)* below.
* The shape is pinned by golden tests (`tests/golden/*.golden.json`,
  regenerated only with `UPDATE_GOLDEN=1 cargo test --locked --test report`).
  Review the diff against the schema and the Go compatibility cases.
  The two `go-*` documents are the prototype's own output. The test helper
  never rewrites them: a difference there is a regression to fix in the
  code.

Conventions: sizes are integer **bytes**; times are RFC 3339 UTC with
nanoseconds (Go `time.RFC3339Nano`); `omitempty` fields are absent when
zero/unknown; paths are strings, and when a path is not valid UTF-8 the lossy
`path` (each invalid byte replaced by U+FFFD) is accompanied by `path_b64`
(standard base64 of the raw bytes) — use `path_b64` when present. Output is
pretty-printed with two-space indentation, HTML characters are not escaped,
U+2028/U+2029 are escaped (as Go's encoder does), and the document ends with a
newline.

## Envelope (all documents)

| Field | Type | |
|---|---|---|
| `schema_version` | int | `1` |
| `kind` | string | `scan`, `files`, `artifacts`, `plan` *(added)*, `targets` or `disk` |
| `tool` | `{name, version}` | |
| `generated_at` | time | When the report was built. For a report of a scan this is after the scan ended, so it never precedes `scan.started_at`. |

## `kind: "scan"` (`sweep`, `sweep scan`)

```jsonc
{
  "schema_version": 1, "kind": "scan",
  "tool": {"name": "sweep", "version": "0.1.0"}, "generated_at": "...",
  "scan": {
    "started_at": "...", "duration_ms": 1500,
    "complete": false,        // false if anything was unreadable / not scanned / root missing
    "interrupted": false,     // true if cancelled (results are partial)
    "entries": 13,            // entries discovered below the roots
    "cross_devices": false, "follow_symlinks": false, "exclude": ["node_modules"], "workers": 12
  },
  "presentation": {"depth": 2, "top": 20, "min_size_bytes": 0, "sort": "allocated"},
  "totals": {                 // distinct trees only: overlapping roots are counted once
    "logical_bytes": 0, "allocated_bytes": 0, "unique_bytes": 0,
    "files": 0, "dirs": 0, "symlinks": 0, "others": 0,
    "unreadable": 0, "not_scanned": 0, "skipped": 0, "warnings": 0, "errors": 0,
    "lower_bound": true       // true when the scan is incomplete: byte counts are minimums
  },
  "roots": [ Root ],          // in request order
  "issues": {"total": 1, "by_class": {"operation_not_permitted": 1}, "items": [Issue]},
  "targets_not_present": ["jvm.maven"]   // default-target mode only
}
```

`follow_symlinks` is always `false`: following symbolic links is deferred and
`--follow-symlinks` is a usage error.

For `scan` and `files`, [modification age](cli.md#modification-age) adds
the active duration strings to `presentation`, for example
`"older_than": "7d", "newer_than": "30d"`. Comparisons use the full
precision of the scan start and the selected modification timestamp.
With Entry bounds, `presentation.unknown_mtime` gives the nonzero count
of otherwise eligible entries with missing metadata or a zero timestamp
before `--top`. They cannot match. The scan count includes roots with
entries and size-eligible children within depth, counting overlapping
routes to the same node once. Without age bounds all three fields are absent.

**Root**: `id`, `name`, `category`, `notes` (registry roots only); `requested`;
`path` (resolved); `status` ∈ `scanned` | `covered` (inside another requested
root; same nodes, not re-read) | `duplicate` (same namespace entry as an earlier root) | `missing` | `inaccessible` | `not_scanned` *(added: the scan was
cancelled before the root was resolved)*; `error` (Issue, for
missing/inaccessible); `entry` (Entry; absent when missing, inaccessible or not
scanned).

**Entry**: `name`, `path`, `kind` (`file|dir|symlink|other`, and `unknown`
*(added)* when the type could not be determined),
`state` (`scanned|unreadable|not_scanned|excluded|other_filesystem|already_visited`),
`logical_bytes`, `allocated_bytes`, `unique_bytes` (subtree totals for
directories), `files`, `dirs` (descendant counts), `complete` (false if anything
below is unreadable or not scanned), `nlink` (non-directories only, if > 1),
`modified_at`, `accessed_at`, `created_at`, `children` (sorted by the chosen
key, depth/top/min-size applied), `children_omitted`, `omitted_allocated_bytes`
(what the view hid). Hidden children never change totals: **depth, top and
min-size are presentation only**. Incomplete children survive the size
filter. Depth and row limits can still omit them. Check the full scope's
`scan.complete` and issues even when the displayed rows look complete.
Ordinary scan completeness is relative to the traversal policy. Exclusions
and skipped filesystem boundaries count as skips, and [planning](#kind-plan-sweep-plan)
treats skips as incomplete.

With age filtering, `age_context: true` marks a root or ancestor shown
without a definite age match under the selected source. All root
statuses remain. Ancestors count toward the per-directory row limit.
Age can hide an incomplete child even when it passes the size filter.
Omissions count each hidden immediate child and its subtree bytes once.

**Issue**: `path`, `op` (`readdir`, `lstat`, `resolve`), `class`
(`permission_denied` | `operation_not_permitted` | `vanished` | `error` |
`changed` *(added)* | `symlink_not_followed` *(added)* |
`automount_not_triggered` *(added)*), `message`, `warning`
(true = does not affect completeness). `issues.items` is capped at 200, errors
first, then by path. The exact `total` and `by_class` include reportable
root issues as well as tree issues. Warnings share the `warning` count.
`truncated` appears when the cap is exceeded. Tree totals such as
`unreadable` exclude root resolution failures. An inaccessible root alone
can make the report incomplete with zero unreadable tree entries.

* `changed`: the directory was replaced, gained a symbolic link in its path, or
  was seen a second time (renamed during the scan) between discovery and
  reading. It is not followed.
* `symlink_not_followed`: a requested root is itself a symbolic link. The root
  is reported as the link (status `scanned`, kind `symlink`) with this
  warning; the target is not scanned. Scan the target path to measure it.
* `automount_not_triggered` (Linux): the directory is an automount point that
  is not mounted, or lies on an automount filesystem (autofs); opening it
  could mount a filesystem, possibly over the network. Sweep never triggers a
  mount, so the directory is `unreadable` and its total is a lower bound.
  Mount it (for example by listing it), then scan its path.

Ordering is deterministic: primary size descending, secondary size descending,
then name bytewise. The same input produces byte-identical JSON (apart from
times) for any worker count.

### Tree modification evidence

Only a `scan` report with `--age-source tree` or `--sort tree-modified`
adds these fields, including when invoked as `sweep --json`.
`presentation.age_source` is `entry` or `tree`. The new
`presentation.sort` value `tree-modified` *(added)* orders known and
partial timestamps together, newest first, then unknowns. Ties keep bytewise
name order. Root order stays in request order.

Each emitted entry gains a `tree_modified` object *(added)*. For example,
this directory's own `modified_at` can be January 12 while its tree reports
a later edit below the display depth.

```json
{
  "status": "partial",
  "modified_at": "2026-01-30T12:00:00Z",
  "path": "/Downloads/archive/notes/today.txt"
}
```

- `known` and `partial` include the latest observed modification and the
  contributing path, using the same `path_b64` rule as other paths.
  A tie goes to the first contributor in deterministic preorder, starting
  with the entry itself. The path can point to an omitted descendant.
- `partial` is a lower bound. Unread, unscanned or skipped portions and
  missing times leave gaps even when the policy-relative `complete` field
  is true. Skipped placeholders contribute no tree timestamp. Their
  ordinary entry metadata stays intact.
- `unknown` has only `status`. No usable timestamp or path was observed.

With Tree bounds, `presentation.unknown_tree_mtime` and
`presentation.partial_tree_mtime` *(added)* count indeterminate observations
of each kind, using the same eligibility and overlap rules as
`unknown_mtime`. A partial date proving recency or ruling out an older-than
match contributes to neither count. Zero counts are omitted. Without bounds
there are no age exclusions or counts. `unknown_mtime` retains its Entry
meaning even when sorting by tree time. Context, omission totals, root
statuses and the entry's own `modified_at` keep their existing semantics.

## `kind: "files"` (`sweep files`)

`scan` (as above), `presentation`, `matched: {count, allocated_bytes}` (all
matches before `--top`), `files: [{path, path_b64?, logical_bytes,
allocated_bytes, nlink?, duplicate_link?, modified_at?}]` (never `null`), `issues`.
`duplicate_link` marks the second and later paths of a file identity (hard
links), in traversal order.

Only regular files with measured sizes enter `files` and `matched`. The
threshold uses allocated bytes under either sort order. At `--min-size 0`,
measured zeroes qualify. Each qualifying hard-link path contributes its
allocated bytes to `matched.allocated_bytes` before `--top`.
Age bounds use each file's own `modified_at` before computing `matched`
and ranking the results. `files` accepts no `--age-source` option and emits
no `tree_modified` field. Only size-eligible measured files can contribute to
`presentation.unknown_mtime` here.

A failed metadata lookup can leave a file in the `scan` tree with
`state: "unreadable"`. Its byte fields cannot establish an empty file.
The `files` report omits that path from the ranking and retains
`scan.complete: false` and the issue, even when `files` is `[]`.

## `kind: "artifacts"` (`sweep artifacts`) *(added)*

A new document kind, additive within schema version 1: existing documents are
unchanged and consumers that ignore unknown kinds are unaffected. The golden is
`tests/golden/artifacts.golden.json`.

* `scan`, `presentation`, `totals`, `issues`: as in `scan`.
* `classification`: `{ruleset_version, rules, group_by, ecosystems?, kinds?, unclassified_only?, classify_ms}`.
  `classify_ms` includes grouping. `rules` counts the rules that can fire
  on the run's platform. A location rule requires a target or context
  folder registered for that platform, or the home anchor. Explicit OS
  restrictions also apply. The count is independent of the paths scanned.
  `ruleset_version` changes when a rule's meaning changes; new rules do not
  change it. The current version is **4**. Version 2 introduced typed evidence and version 3
  qualified additional tool layouts. Version 4 requires an environment-resolved Claude
  configuration directory to recognize its nested global configuration file.
  On Linux the rule set adds rules and the ecosystem value `linux` (XDG
  directories, `/tmp`, `/var/tmp`); macOS documents never contain it, and
  Linux documents never contain macOS-only rules
  ([platforms](classification.md#platforms)).
* `accounting`: `{attribution: "exclusive", reconciles, partition_complete,
  scan_allocated_bytes, attributed_allocated_bytes, unclassified?, groups}`.
  Each entry's own bytes are in exactly one group, so `groups` plus
  `unclassified` add up to the scan totals (`reconciles`; `false` only when an
  `--ecosystem`/`--kind` selection shows part of the partition).
  `groups[]`: `{key, label, ecosystem?, kind?, confidence?, allocated_bytes,
  logical_bytes, unique_bytes, entries, incomplete?, skipped?, lower_bound,
  inclusive_allocated_bytes, artifacts, contributors}`.
  `inclusive_allocated_bytes` sums the subtrees of the group's roots that are
  in this report (selected by `--ecosystem`/`--kind`) and have no such
  ancestor root in the same group; it overlaps other groups: do not add it
  across groups. `artifacts` counts those roots; `contributors` *(added)*
  counts the labelled entries the group's exclusive bytes come from (with
  `--group-by confidence`, by the confidence each entry is attributed at, so
  a group can have contributors and no artifact of its own confidence).
  `lower_bound: true` means unread parts (never zero).
* `matched`: `{count, omitted}` (before and after `--top`).
* `artifacts[]` (never `null`): `{path, path_b64?, rule, label, ecosystem, kind,
  confidence, basis, source, scope, layer, allocated_bytes, logical_bytes,
  unique_bytes, exclusive_allocated_bytes, attributed_by_confidence?,
  provenance, entries, complete, also?}`.
  `confidence` ∈ `recognized|inferred|ambiguous`; `basis` ∈
  `registered-location|layout|project-marker|naming-convention` (evidence kind); `source` is a key
  of the source inventory in classification.md; `scope` ∈ `entry|subtree`;
  `layer` ∈ `location|project`; `also[]`: `{rule, label, ecosystem, kind,
  confidence, layer, via: direct|inherited, provenance, from?, from_b64?}`.
  `provenance` *(added)* ∈ `observed|anchor-outside-scan|location-outside-scan`:
  whether the registered location behind the label was itself in the scan
  (classification.md, *Registered locations and narrow scans*). It is the
  strongest provenance among the scan's entry points that reached the entry,
  so a redundant requested root never weakens it. `location-outside-scan` is
  context: the scan was rooted inside the location (a directory or a regular
  file), and the row's figures are that root's own storage, not the enclosing
  artifact's. No field was added or changed for this.
  `attributed_by_confidence` *(added)*: `{recognized?, inferred?,
  ambiguous?}`, the root's `exclusive_allocated_bytes` split by the
  confidence each entry is attributed at (the root's own entry at the root's
  confidence, inheriting entries at most `inferred`); zero values are
  omitted, the values add up to `exclusive_allocated_bytes`.
* With `--unclassified`, `unclassified_locations[]`: `{path, path_b64?,
  unclassified_allocated_bytes, allocated_bytes, complete}` replaces `artifacts`
  rows.

Ecosystem, kind, confidence and basis are enumerations that may gain values;
tolerate unknown ones. No field says that anything may be deleted, is stale or
is reclaimable. Ordering is deterministic (size descending, then path bytes) for
any worker count.

## `kind: "plan"` (`sweep plan`)

The read-only planning report has schema version 1. The
`planning_version`, `policy_version`, and `classification_ruleset_version`
fields identify the interpretation used. See [Planning](planning.md).

* `scan` records scope parameters and completeness. `scan_totals` uses the
  scan's ordinary measurements. `roots` records each requested and resolved
  path with the scanner's root status. Each path object uses
  `{path, path_b64?}`. A skipped entry makes the planning scope incomplete.
  `issues` follows the scan issue format. An incomplete JSON plan warns
  once on stderr. Check `scan_totals.skipped` for skips and `issues` for
  read failures. A skip alone can leave `issues.total` at zero.
* `candidates` contains potential, blocked, unsupported, and excluded rows.
  Each row includes a report-local numeric `id`, a lossless path, status,
  selection state, disposition, capability, unit, effects, impacts and
  typed planning findings. `profile` is `"cargo-build-output"` for a
  candidate in that profile and `null` for other policy-backed artifacts.
* A row with `authority: "single-observation"` includes the snapshot
  `identity` when available, `classification`, `policies` with evidence
  claims and release applicability, `measured` and `assessment_reasons`.
  The authority field describes the source of the snapshot assessment.
  Diagnostic witnesses use the same lossless path encoding.
* A row with `authority: "unestablished"` has an unresolved unit with
  boundary code `competing-observation`. Its path is a display label.
  The entry-specific fields appear in `observations`, with one object per
  view including the display path's view. Each view also gives its own
  disposition, capability, unit, effects, impacts, preconditions and
  findings. The row's effective assessment combines these views and has
  unsupported capability. Each measurement and its bound apply to its own
  view. There is no consolidated measurement.
* `measured` contains `logical_bytes`, `allocated_bytes`,
  `scan_unique_bytes`, and `lower_bound`. A potential row includes
  `savings` for the whole unit in isolation. Other rows carry `null` for
  savings. `all_potential` and `selection` contain `units`, `measured`,
  and `savings` for the full respective sets. The CLI starts with an empty
  review selection.
* Savings records `eligible_observed_bytes`, a nullable
  `observed_file_allocation_upper_bound_bytes`, and counts of observed
  surviving allocations, inferred unobserved allocations, indeterminate
  allocations and indeterminate entries. The bound is about observed file
  allocations. Physical release remains unknown.
* Row `qualification` records each requirement and snapshot status.
  `outstanding_requirements` lists the requirements across all potential
  units. `counts` counts statuses across the complete plan.
* Each `diagnostic_summaries` object has `profile`, `status`, a stable
  `reason` identifier, `candidate_count` and `observation_count`. The
  summaries use the full plan. Equivalent findings for one reason count
  once per candidate and once per contributing view. For example,
  `filesystem-boundary` combines equivalent planner and policy notices.
  `unsupported-capability` comes from an observation's policy assessment,
  and `unsupported-profile` describes the planner's supported scope.
  The `competing-observation` summary counts the consolidated candidate
  once and each competing view once. Plan-only findings have zero
  contributing views. Reasons can overlap, so their counts cannot be
  added for a candidate or observation total.
* `presentation` records `top`, `min_size_bytes`,
  `omitted_by_min_size` and `omitted_by_top`. Size filtering precedes the
  row limit. Both filters leave diagnostics, totals, selection and
  outstanding requirements based on the full plan.

The JSON is a descriptive snapshot. Report IDs and object identity fields
convey no authority over live paths. Interrupted discovery, scanning or
planning exits 130 with no planning document.

## `kind: "targets"` (`sweep targets`)

`targets: [{id, name, category, path, source, status, notes?, discovery_gap?}]`
where `source` ∈ `env|config|tool|default` (`config` *(added)*: read from a
tool's configuration file, see targets.md) and `status` ∈
`present|missing|inaccessible` (inaccessible = the OS refused to answer; the
location may exist). `discovery_gap` *(added)* is present only when a
configuration file of that target supplied no answer, so `path` and `source`
are a [fallback](targets.md#configuration-read-contract). Its value names
the reason: `not_regular`, `too_large`, `changed`, `invalid_utf8`, `binding`,
`dangling`, `incomplete`, `inaccessible`, `unsupported` or `io`.
The entries are the running platform's table ([targets.md](targets.md);
26 on Linux, with ids such as `unix.config` and `tmp.tmp`); the document
shape and the category values are the same on every platform.

## `kind: "disk"` (`sweep disk`)

`volumes: [{mount_point, device, fs_type, total_bytes, used_bytes,
available_bytes, used_percent, read_only, local}]` and `notes` (what the figures
exclude, e.g. purgeable space).

`available_bytes` is **Free now** (`f_bavail × f_bsize`).
`total_bytes` uses `f_blocks` and `used_bytes` uses `f_blocks − f_bfree`,
both scaled by the same block size. Each is a filesystem reading in bytes.
APFS mounts may share capacity. Never sum their space. The optional
[important-write estimate](accounting.md#free-now-and-macos-availability-rust)
is for human display only. JSON v1 skips the query and keeps its original
fields and notes.

On Linux the shape is the same ([Free now on Linux](accounting.md#free-now-on-linux-rust)).
The figures come from `statvfs(3)` scaled by `f_frsize`. `mount_point`,
`device` (the mount source, such as `/dev/sda1`; empty for a mount created
without one) and `fs_type` come from
`/proc/self/mountinfo`. `local` is true for an allowlisted local filesystem
type, never for network, FUSE or overlay filesystems. `read_only` reflects
`ST_RDONLY`. `notes` holds three Linux sentences: reserved blocks, quotas,
and mounts of one filesystem. Without paths each device is listed once;
named paths are listed per mount point and can repeat a device, so never
sum the figures of entries with the same `device`.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | success (including scans limited by permissions; see `scan.complete`) |
| 1 | Error, including an unavailable required home, a missing explicit path, nothing to scan, an unreadable volume list (`disk` without paths), an internal error or a failed stdout write or flush. |
| 2 | usage error (bad flag, unparsable size, `--follow-symlinks`, ...) |
| 130 | Interrupted. During traversal, `scan` and `files` can emit a partial document with `scan.interrupted` set. Discovery can stop before output. Do not expect partial `artifacts` or `plan` documents. |

If a command [requires a home](cli.md#home-and-explicit-paths) and `HOME`
is unset, empty or relative, Sweep leaves stdout empty, even with `--json`.
One diagnostic on stderr names the reason and asks for an absolute path
without echoing the value. Argument validation comes first. Usage errors
keep exit 2, and help and version work with any `HOME`.

Sweep checks writes and the final stdout flush for reports, help and version.
A broken pipe leaves the command's status unchanged and adds no diagnostic.
For other output failures, Sweep changes exit 0 to 1 and preserves exits 1,
2 and 130. It prints the command's diagnostics first, then reports the first
stdout failure once on stderr, including the underlying error.

Sweep writes a document while serializing it, so a failure partway can leave
the beginning of one on stdout. An internal serialization error counts as a
failed write. After either error the JSON writer discards its own pending
bytes without retrying. The CLI still flushes bytes that stdout already
accepted and checks the result.

Discard a redirected file after a stdout failure. A successful flush does
not guarantee durable storage. A valid document can still describe an
incomplete scan.

Default discovery omits absent targets from completeness. If all are
absent, `scan` exits 1 without a document. Interruption during discovery
also leaves stdout empty. During root resolution or traversal, `scan`
and `files` finalize a partial result. A later interrupt cannot change
a finalized scan. If cancellation reaches classification or planning,
`artifacts` and `plan` exit 130 without publishing an unfinished report.

A second interruption can cut output short. Validate the entire document
before using it. Incomplete observation alone can return 0. Check
`scan.complete` independently of the exit status. Missing explicit roots
can return 1 with a document. See [planning interruption](planning.md#command-and-report).

The interactive explorer (`sweep explore`, or bare `sweep` on a terminal)
writes no JSON. It exits 0 when quit, 130 after a signal (SIGINT, SIGTERM,
SIGHUP) or a second Ctrl+C during a cancellation, 1 when started without a
terminal (`sweep explore` with redirected stdin or stdout; nothing is written
to stdout) or when the terminal fails, and 2 on usage errors. Bare `sweep`
with redirected input or output, with `TERM=dumb`, or with `--json`, uses the corresponding `sweep scan` report.

## Differences from the Go prototype

All differences keep schema version 1 valid for consumers following the rules
above.

| Area | Go prototype | Rust | Why |
|---|---|---|---|
| Directory `nlink` | emitted when > 1 | omitted for directories | Meaning differs by filesystem/backend (APFS `st_nlink` = 2 + entries; `ATTR_DIR_LINKCOUNT` = 1); not used by accounting. |
| Root that is a symbolic link | silently replaced by its target (`EvalSymlinks`) | root reported as the link, issue `op: resolve`, class `symlink_not_followed` (warning) | The requested path must not silently change meaning. |
| Issue class `changed` | — (replaced dirs were followed) | added | Directories are opened with identity verification. |
| Root status `not_scanned` | — | added | Cancellation during root resolution. |
| Target `source: "config"` | — | added | Passive configuration-file resolution. |
| Tool probes | run by default, `--no-probe` to skip | run only with `--probe`; `--no-probe` hidden no-op | Probes may have side effects. |
| `disk` without paths when the volume list fails | external volumes omitted, exit 0 | exit 1, nothing on stdout | An incomplete list must not look complete. |
| `--follow-symlinks` | supported | usage error, exit 2 | Deferred (out of scope). |
| Hard-link `unique_bytes` | dedupe only for `nlink > 1` at observation | identity-based for all non-directories | Links created during a scan were double counted. |
| Nested-root matching | by name (exact, then case-folded) | by `(dev, ino)` identity | Name mismatch (NFC/NFD, case) caused double counting. |
| Hard links requested as separate roots | — | each is a `scanned` root (not `duplicate`); `totals.logical_bytes`/`allocated_bytes` count both, `unique_bytes` once | Namespace-entry vs allocation identity (architecture.md). Changed in 1R.a; no schema change. |
| Missing default targets | checked before the scan | decided by root resolution during the scan; still reported only as `targets_not_present`, never as incomplete | Existence checks are cancellable. Changed in 1R.a; output unchanged. |
| `--metadata-backend`, `--timings` | — | hidden diagnostic flags (metadata backend on macOS only) | Benchmarking and qualification. |
| Usage-error text | Cobra wording | clap wording for parse errors; sweep's own validation messages are kept | Exit code 2 is unchanged. |
| `sweep version` (text) | `sweep V (commit C, D) go1.x os/arch` | `sweep V (commit C, D) rustc 1.x os/arch` | Toolchain differs. |
| Issue `message` | Go `os` error text | `"<op>: <lowercase strerror>"` built from errno | Equivalent wording; not machine-readable in either. |
