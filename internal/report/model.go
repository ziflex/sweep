package report

import (
	"encoding/base64"
	"sort"
	"time"
	"unicode/utf8"

	"github.com/ziflex/sweep/internal/storage"
)

// SchemaVersion is the version of the JSON output schema (docs/json-output.md).
// It changes only on incompatible changes; additive fields keep the version.
const SchemaVersion = 1

// SortKey selects the primary ordering of entries.
type SortKey string

// Sort keys.
const (
	SortAllocated SortKey = "allocated"
	SortLogical   SortKey = "logical"
)

// maxIssues caps the issue list embedded in reports; totals stay exact.
const maxIssues = 200

// Envelope is common to every JSON document.
type Envelope struct {
	SchemaVersion int       `json:"schema_version"`
	Kind          string    `json:"kind"`
	Tool          ToolInfo  `json:"tool"`
	GeneratedAt   time.Time `json:"generated_at"`
}

// ToolInfo identifies the producer.
type ToolInfo struct {
	Name    string `json:"name"`
	Version string `json:"version"`
}

// ScanParams echoes how a scan was configured.
type ScanParams struct {
	CrossDevices   bool     `json:"cross_devices"`
	FollowSymlinks bool     `json:"follow_symlinks"`
	Exclude        []string `json:"exclude,omitempty"`
	Workers        int      `json:"workers"`
}

// ScanInfo describes the scan run itself.
type ScanInfo struct {
	StartedAt   time.Time `json:"started_at"`
	DurationMs  int64     `json:"duration_ms"`
	Complete    bool      `json:"complete"`
	Interrupted bool      `json:"interrupted"`
	Entries     int64     `json:"entries"`
	ScanParams
}

// Presentation echoes the view options; they never change the scan.
type Presentation struct {
	Depth        int     `json:"depth"`
	Top          int     `json:"top"`
	MinSizeBytes int64   `json:"min_size_bytes"`
	Sort         SortKey `json:"sort"`
}

// Totals aggregates distinct roots; overlapping roots are counted once.
type Totals struct {
	LogicalBytes   int64 `json:"logical_bytes"`
	AllocatedBytes int64 `json:"allocated_bytes"`
	UniqueBytes    int64 `json:"unique_bytes"`
	Files          int64 `json:"files"`
	Dirs           int64 `json:"dirs"`
	Symlinks       int64 `json:"symlinks"`
	Others         int64 `json:"others"`
	Unreadable     int64 `json:"unreadable"`
	NotScanned     int64 `json:"not_scanned"`
	Skipped        int64 `json:"skipped"`
	Warnings       int64 `json:"warnings"`
	Errors         int64 `json:"errors"`
	// LowerBound is true when the scan was incomplete: the byte counts are
	// then minimums, never exact.
	LowerBound bool `json:"lower_bound"`
}

// IssueItem is one problem encountered while scanning.
type IssueItem struct {
	Path    string `json:"path"`
	PathB64 string `json:"path_b64,omitempty"`
	Op      string `json:"op"`
	Class   string `json:"class"`
	Message string `json:"message"`
	Warning bool   `json:"warning,omitempty"`
}

// Issues summarises scan problems.
type Issues struct {
	Total     int            `json:"total"`
	ByClass   map[string]int `json:"by_class,omitempty"`
	Items     []IssueItem    `json:"items,omitempty"`
	Truncated bool           `json:"truncated,omitempty"`
}

// Entry is one filesystem entry in the reported tree.
type Entry struct {
	Name           string     `json:"name"`
	Path           string     `json:"path"`
	PathB64        string     `json:"path_b64,omitempty"`
	Kind           string     `json:"kind"`
	State          string     `json:"state"`
	LogicalBytes   int64      `json:"logical_bytes"`
	AllocatedBytes int64      `json:"allocated_bytes"`
	UniqueBytes    int64      `json:"unique_bytes"`
	Files          int64      `json:"files,omitempty"`
	Dirs           int64      `json:"dirs,omitempty"`
	Complete       bool       `json:"complete"`
	Nlink          uint32     `json:"nlink,omitempty"`
	ModifiedAt     *time.Time `json:"modified_at,omitempty"`
	AccessedAt     *time.Time `json:"accessed_at,omitempty"`
	CreatedAt      *time.Time `json:"created_at,omitempty"`

	Children              []*Entry `json:"children,omitempty"`
	ChildrenOmitted       int      `json:"children_omitted,omitempty"`
	OmittedAllocatedBytes int64    `json:"omitted_allocated_bytes,omitempty"`
}

// Root is one requested scan root, optionally labelled with registry data.
type Root struct {
	ID        string     `json:"id,omitempty"`
	Name      string     `json:"name,omitempty"`
	Category  string     `json:"category,omitempty"`
	Notes     string     `json:"notes,omitempty"`
	Requested string     `json:"requested"`
	Path      string     `json:"path,omitempty"`
	PathB64   string     `json:"path_b64,omitempty"`
	Status    string     `json:"status"`
	Error     *IssueItem `json:"error,omitempty"`
	Entry     *Entry     `json:"entry,omitempty"`
}

// ScanReport is the document produced by `sweep scan`.
type ScanReport struct {
	Envelope
	Scan         ScanInfo     `json:"scan"`
	Presentation Presentation `json:"presentation"`
	Totals       Totals       `json:"totals"`
	Roots        []Root       `json:"roots"`
	Issues       Issues       `json:"issues"`
	// NotPresent lists default targets that do not exist on this machine.
	NotPresent []string `json:"targets_not_present,omitempty"`
}

// File is one row of `sweep files`.
type File struct {
	Path           string `json:"path"`
	PathB64        string `json:"path_b64,omitempty"`
	LogicalBytes   int64  `json:"logical_bytes"`
	AllocatedBytes int64  `json:"allocated_bytes"`
	Nlink          uint32 `json:"nlink,omitempty"`
	// DuplicateLink is true for the second and later paths of a hard-linked
	// file: their bytes are already attributed to another path.
	DuplicateLink bool       `json:"duplicate_link,omitempty"`
	ModifiedAt    *time.Time `json:"modified_at,omitempty"`
}

// FilesReport is the document produced by `sweep files`.
type FilesReport struct {
	Envelope
	Scan         ScanInfo     `json:"scan"`
	Presentation Presentation `json:"presentation"`
	Matched      FilesMatched `json:"matched"`
	Files        []File       `json:"files"`
	Issues       Issues       `json:"issues"`
}

// FilesMatched counts all matches before the top-N cut.
type FilesMatched struct {
	Count          int   `json:"count"`
	AllocatedBytes int64 `json:"allocated_bytes"`
}

// RootLabel attaches registry data to a requested root.
type RootLabel struct {
	ID, Name, Category, Notes string
}

// Meta carries everything a builder needs besides the storage result.
type Meta struct {
	Version    string
	Now        time.Time
	Params     ScanParams
	Labels     []RootLabel // parallel to Result.Roots; may be nil
	NotPresent []string
}

func (m Meta) envelope(kind string) Envelope {
	return Envelope{SchemaVersion: SchemaVersion, Kind: kind, Tool: ToolInfo{Name: "sweep", Version: m.Version}, GeneratedAt: m.Now.UTC()}
}

// b64 returns the base64 of s when it is not valid UTF-8 (JSON cannot carry
// arbitrary bytes), otherwise "".
func b64(s string) string {
	if utf8.ValidString(s) {
		return ""
	}
	return base64.StdEncoding.EncodeToString([]byte(s))
}

func ts(ns int64) *time.Time {
	if ns == 0 {
		return nil
	}
	t := time.Unix(0, ns).UTC()
	return &t
}

func totalsOf(s storage.Stats, complete bool) Totals {
	return Totals{
		LogicalBytes: s.Logical, AllocatedBytes: s.Allocated, UniqueBytes: s.Unique,
		Files: s.Files, Dirs: s.Dirs, Symlinks: s.Symlinks, Others: s.Others,
		Unreadable: s.Unreadable, NotScanned: s.NotScanned, Skipped: s.Skipped,
		Warnings: s.Warnings, Errors: s.Errors, LowerBound: !complete,
	}
}

func scanInfo(res *storage.Result, m Meta) ScanInfo {
	return ScanInfo{
		StartedAt: res.Started.UTC(), DurationMs: res.Duration.Milliseconds(),
		Complete: res.Complete(), Interrupted: res.Interrupted,
		Entries: res.Stats.Entries(), ScanParams: m.Params,
	}
}

func issuesOf(res *storage.Result) Issues {
	all := storage.Issues(res.Trees)
	out := Issues{}
	for _, r := range res.Roots {
		if r.Issue != nil {
			all = append(all, storage.PathIssue{Path: r.Path, Issue: *r.Issue})
		}
	}
	out.Total = len(all)
	if out.Total == 0 {
		return out
	}
	out.ByClass = map[string]int{}
	for _, p := range all {
		out.ByClass[classLabel(p)]++
	}
	// Errors before warnings, then path order: deterministic and useful.
	sort.SliceStable(all, func(i, j int) bool {
		if all[i].Warning != all[j].Warning {
			return !all[i].Warning
		}
		return all[i].Path < all[j].Path
	})
	if len(all) > maxIssues {
		all = all[:maxIssues]
		out.Truncated = true
	}
	for _, p := range all {
		out.Items = append(out.Items, issueItem(p))
	}
	return out
}

func classLabel(p storage.PathIssue) string {
	if p.Warning {
		return "warning"
	}
	return p.Class.String()
}

func issueItem(p storage.PathIssue) IssueItem {
	return IssueItem{Path: p.Path, PathB64: b64(p.Path), Op: p.Op, Class: p.Class.String(), Message: p.Message, Warning: p.Warning}
}
