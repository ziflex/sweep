package storage

import (
	"sort"
	"time"
)

// RootStatus describes how a requested scan root was handled.
type RootStatus uint8

// Root statuses.
const (
	// RootScanned: the root has its own tree in Result.Trees.
	RootScanned RootStatus = iota
	// RootCovered: the root lies inside another requested root's tree and
	// was not traversed a second time; Node points into that tree.
	RootCovered
	// RootDuplicate: the root is the same directory as an earlier root.
	RootDuplicate
	// RootMissing: the path does not exist.
	RootMissing
	// RootInaccessible: the path exists but could not be examined (for
	// example macOS privacy protection). Its size is unknown, not zero.
	RootInaccessible
)

func (s RootStatus) String() string {
	switch s {
	case RootScanned:
		return "scanned"
	case RootCovered:
		return "covered"
	case RootDuplicate:
		return "duplicate"
	case RootMissing:
		return "missing"
	case RootInaccessible:
		return "inaccessible"
	default:
		return "unknown"
	}
}

// RootRef maps a requested root to its node.
type RootRef struct {
	Requested string // as given by the caller
	Path      string // absolute, symlinks resolved; empty if resolution failed
	Status    RootStatus
	Node      *Node  // nil for missing / inaccessible roots
	Issue     *Issue // set for missing / inaccessible roots
}

// OK reports whether the root has a node to report on.
func (r RootRef) OK() bool { return r.Node != nil }

// Result is the outcome of one scan: the single source of truth for reports.
type Result struct {
	Roots []RootRef // in request order
	Trees []*Node   // distinct top-level trees, sorted by path
	Stats Stats     // sum over Trees; overlapping roots are counted once

	Started     time.Time
	Duration    time.Duration
	Interrupted bool // the scan was cancelled; the data is partial
}

// Complete reports whether the whole requested scope was examined.
func (r *Result) Complete() bool {
	if r.Interrupted || !r.Stats.Complete() {
		return false
	}
	for _, rr := range r.Roots {
		if rr.Status == RootMissing || rr.Status == RootInaccessible {
			return false
		}
	}
	return true
}

// Finalize computes subtree statistics and hard-link attribution. It walks the
// trees single-threaded in path order so results are independent of how the
// scanner scheduled its workers. It must be called exactly once, after the
// trees stop changing, and returns the totals over all trees.
func Finalize(trees []*Node) Stats {
	sort.SliceStable(trees, func(i, j int) bool { return trees[i].Name < trees[j].Name })
	seen := make(map[FileID]struct{})
	var total Stats
	for _, t := range trees {
		total.Add(aggregate(t, seen))
	}
	return total
}

func aggregate(n *Node, seen map[FileID]struct{}) Stats {
	// Hard-link attribution: the first path (in sorted DFS order) owns the
	// allocated bytes of a multi-link regular file.
	n.counted = false
	if !n.State.Skipped() {
		switch {
		case n.Kind == KindFile && n.Nlink > 1:
			if _, dup := seen[n.ID]; !dup {
				seen[n.ID] = struct{}{}
				n.counted = true
			}
		default:
			n.counted = true
		}
	}

	s := selfStats(n)
	if n.counted {
		s.Unique = n.Allocated
	}
	for _, c := range n.Children {
		s.Add(aggregate(c, seen))
		if c.State.Skipped() {
			continue // reported via Stats.Skipped, not as content
		}
		switch c.Kind {
		case KindFile:
			s.Files++
		case KindDir:
			s.Dirs++
		case KindSymlink:
			s.Symlinks++
		default:
			s.Others++
		}
	}
	if n.Kind == KindDir || len(n.Children) > 0 {
		st := s
		n.stats = &st
	}
	return s
}
