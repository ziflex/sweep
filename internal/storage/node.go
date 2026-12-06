// Package storage is the in-memory storage model produced by the scanner and
// consumed by every presentation layer (CLI reports today, a TUI later).
//
// A scan produces a forest of Nodes. Once Finalize has run, the forest is
// immutable and safe for concurrent readers. Nothing in this package touches
// the filesystem.
package storage

import (
	"io/fs"
	"path/filepath"
	"sort"
	"time"

	"github.com/ziflex/sweep/internal/platform"
)

// Kind is the entry type; it is shared with the platform layer.
type Kind = platform.Kind

// Re-exported entry kinds.
const (
	KindUnknown = platform.KindUnknown
	KindFile    = platform.KindFile
	KindDir     = platform.KindDir
	KindSymlink = platform.KindSymlink
	KindOther   = platform.KindOther
)

// State describes what the scanner did with a node. It makes uncertainty
// explicit: an Unreadable directory is *unknown*, never "empty".
type State uint8

// Node states.
const (
	// StateScanned: the node was examined; for directories the listing
	// succeeded and every child was visited (children may have their own state).
	StateScanned State = iota
	// StateUnreadable: contents or metadata could not be read (permission,
	// privacy protection, I/O error). Totals below this node are lower bounds.
	StateUnreadable
	// StateNotScanned: the scan was cancelled before this directory was read.
	StateNotScanned
	// StateExcluded: skipped by an exclusion pattern. Policy skip.
	StateExcluded
	// StateOtherFS: a mount point on another filesystem that was not entered.
	// Policy skip.
	StateOtherFS
	// StateCycle: a symlink whose target directory is already part of the
	// scan (alias or cycle) and therefore was not entered again. Policy skip.
	StateCycle
)

func (s State) String() string {
	switch s {
	case StateScanned:
		return "scanned"
	case StateUnreadable:
		return "unreadable"
	case StateNotScanned:
		return "not_scanned"
	case StateExcluded:
		return "excluded"
	case StateOtherFS:
		return "other_filesystem"
	case StateCycle:
		return "already_visited"
	default:
		return "unknown"
	}
}

// Skipped reports whether the state is a deliberate policy skip. Skipped nodes
// keep their own metadata but never contribute to size totals.
func (s State) Skipped() bool {
	return s == StateExcluded || s == StateOtherFS || s == StateCycle
}

// FileID identifies a file independent of its path.
type FileID struct {
	Dev uint64
	Ino uint64
}

// Issue is something that went wrong (or looked odd) while scanning a node.
type Issue struct {
	Op      string // "readdir", "lstat", ...
	Class   platform.ErrClass
	Message string
	// Warning issues (a file vanishing mid-scan, a dangling symlink in
	// follow mode) do not make the scan incomplete.
	Warning bool
}

// Node is one filesystem entry. Directory nodes also carry aggregated subtree
// statistics once Finalize has run.
type Node struct {
	Name     string // base name; for a tree root, the absolute path
	Parent   *Node
	Children []*Node // sorted by Name (bytewise)
	Issues   []Issue

	stats *Stats // non-nil after Finalize for nodes that have children or are directories

	Logical   int64 // apparent size
	Allocated int64 // filesystem-reported allocated size
	ID        FileID
	Nlink     uint32

	ModTime    int64 // Unix ns
	AccessTime int64 // Unix ns
	ChangeTime int64 // Unix ns
	BirthTime  int64 // Unix ns; 0 when unavailable

	Mode  fs.FileMode
	Kind  Kind
	State State

	// counted is set by Finalize: false for the second and later links of a
	// hard-linked file, which therefore add nothing to Unique.
	counted bool
}

// NewNode builds a node from platform metadata.
func NewNode(name string, parent *Node, m platform.Meta) *Node {
	return &Node{
		Name:       name,
		Parent:     parent,
		Logical:    m.Size,
		Allocated:  m.Allocated,
		ID:         FileID{m.Dev, m.Ino},
		Nlink:      m.Nlink,
		ModTime:    m.ModTime,
		AccessTime: m.AccessTime,
		ChangeTime: m.ChangeTime,
		BirthTime:  m.BirthTime,
		Mode:       m.Mode,
		Kind:       m.Kind,
	}
}

// Path returns the absolute path of the node.
func (n *Node) Path() string {
	depth := 0
	for p := n; p != nil; p = p.Parent {
		depth++
	}
	parts := make([]string, depth)
	for p := n; p != nil; p = p.Parent {
		depth--
		parts[depth] = p.Name
	}
	return filepath.Join(parts...)
}

// Mtime, Atime, Ctime and Btime convert the stored timestamps. Btime reports
// false when the platform did not provide a creation time.
func (n *Node) Mtime() time.Time { return time.Unix(0, n.ModTime) }

// Atime returns the last access time.
func (n *Node) Atime() time.Time { return time.Unix(0, n.AccessTime) }

// Ctime returns the inode change time.
func (n *Node) Ctime() time.Time { return time.Unix(0, n.ChangeTime) }

// Btime returns the creation time, if known.
func (n *Node) Btime() (time.Time, bool) {
	if n.BirthTime == 0 {
		return time.Time{}, false
	}
	return time.Unix(0, n.BirthTime), true
}

// IsDir reports whether the node is a directory.
func (n *Node) IsDir() bool { return n.Kind == KindDir }

// AddIssue records an issue on the node.
func (n *Node) AddIssue(i Issue) { n.Issues = append(n.Issues, i) }

// Counted reports whether the node's allocated size is included in Unique
// totals (false for repeated hard links). Valid after Finalize.
func (n *Node) Counted() bool { return n.counted }

// HasChildren reports whether the node has scanned children.
func (n *Node) HasChildren() bool { return len(n.Children) > 0 }

// Subtree returns the aggregated statistics of the subtree rooted at n,
// including n itself. Valid after Finalize.
func (n *Node) Subtree() Stats {
	if n.stats != nil {
		return *n.stats
	}
	return leafStats(n)
}

// Child returns the direct child with the given name.
func (n *Node) Child(name string) *Node {
	i := sort.Search(len(n.Children), func(i int) bool { return n.Children[i].Name >= name })
	if i < len(n.Children) && n.Children[i].Name == name {
		return n.Children[i]
	}
	return nil
}

// SortChildren orders children by name (bytewise). The scanner calls it once
// per directory so every later traversal is deterministic.
func (n *Node) SortChildren() {
	sort.Slice(n.Children, func(i, j int) bool { return n.Children[i].Name < n.Children[j].Name })
}
