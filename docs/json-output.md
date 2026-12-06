# JSON output

Every command that takes `--json` writes exactly one JSON document to **stdout**.
Progress, warnings and errors go to **stderr**, so `sweep ... --json | jq` is
always safe. The document carries a `schema_version`.

**Versioning.** `schema_version` is `1`. Fields may be *added* without a version
change; consumers must ignore unknown fields. Renaming, removing or changing the
meaning of a field increments the version. The shape is pinned by golden tests
(`internal/report/testdata/*.golden.json`).

Conventions: sizes are integer **bytes**; times are RFC 3339 UTC; `omitempty`
fields are absent when zero/unknown; paths are strings, and when a path is not
valid UTF-8 the lossy `path` is accompanied by `path_b64` (base64 of the raw
bytes) — use `path_b64` when present.

## Envelope (all documents)

| Field | Type | |
|---|---|---|
| `schema_version` | int | `1` |
| `kind` | string | `scan`, `files`, `targets` or `disk` |
| `tool` | `{name, version}` | |
| `generated_at` | time | |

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
  "issues": {"total": 1, "by_class": {"operation_not_permitted": 1}, "items": [Issue], "truncated": false},
  "targets_not_present": ["jvm.maven"]   // default-target mode only
}
```

**Root**: `id`, `name`, `category`, `notes` (registry roots only); `requested`;
`path` (resolved); `status` ∈ `scanned` | `covered` (inside another requested
root; same nodes, not re-read) | `duplicate` | `missing` | `inaccessible`;
`error` (Issue, for missing/inaccessible); `entry` (Entry; absent when missing or
inaccessible).

**Entry**: `name`, `path`, `kind` (`file|dir|symlink|other`),
`state` (`scanned|unreadable|not_scanned|excluded|other_filesystem|already_visited`),
`logical_bytes`, `allocated_bytes`, `unique_bytes` (subtree totals for
directories), `files`, `dirs` (descendant counts), `complete` (false if anything
below is unreadable or not scanned), `nlink` (if > 1), `modified_at`,
`accessed_at`, `created_at`, `children` (sorted by the chosen key, depth/top/min-size
applied), `children_omitted`, `omitted_allocated_bytes` (what the view hid).
Hidden children never change totals: **depth, top and min-size are presentation
only**.

**Issue**: `path`, `op` (`readdir`, `lstat`, `resolve`, `stat`), `class`
(`permission_denied` | `operation_not_permitted` | `vanished` | `error`),
`message`, `warning` (true = does not affect completeness). `issues.items` is
capped at 200, errors first; `total` and `by_class` are exact.

Ordering is deterministic: primary size descending, secondary size descending,
then name bytewise.

## `kind: "files"` (`sweep files`)

`scan` (as above), `presentation`, `matched: {count, allocated_bytes}` (all
matches before `--top`), `files: [{path, path_b64?, logical_bytes,
allocated_bytes, nlink?, duplicate_link?, modified_at?}]` (never `null`), `issues`.
`duplicate_link` marks the second and later paths of a hard-linked file.

## `kind: "targets"` (`sweep targets`)

`targets: [{id, name, category, path, source, status, notes?}]` where `source` ∈
`env|tool|default` and `status` ∈ `present|missing|inaccessible`
(inaccessible = the OS refused to answer; the location may exist).

## `kind: "disk"` (`sweep disk`)

`volumes: [{mount_point, device, fs_type, total_bytes, used_bytes,
available_bytes, used_percent, read_only, local}]` and `notes` (what the figures
exclude, e.g. purgeable space).

## Exit codes

| Code | Meaning |
|---|---|
| 0 | success (including scans limited by permissions; see `scan.complete`) |
| 1 | error: explicitly requested path missing, nothing to scan, internal error |
| 2 | usage error (bad flag, unparsable size, ...) |
| 130 | interrupted; a partial report was still printed |
