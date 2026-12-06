package storage

// Stats aggregates a subtree. Size fields include the node itself; the
// per-kind counters count descendants only. Skipped nodes (excluded, other
// filesystem, already visited) contribute no size and are not counted as
// content; they are reported in Skipped.
type Stats struct {
	Files    int64 // regular files below the node
	Dirs     int64 // directories below the node
	Symlinks int64
	Others   int64

	Logical   int64 // sum of apparent sizes
	Allocated int64 // sum of allocated sizes, hard links counted per path (like ls/du per-path views)
	Unique    int64 // allocated size with each hard-linked file counted once per scan

	Unreadable int64 // nodes (including the node itself) in StateUnreadable
	NotScanned int64 // nodes in StateNotScanned (cancelled scan)
	Skipped    int64 // nodes skipped by policy (excluded / other filesystem / already visited)
	Warnings   int64 // non-fatal issues
	Errors     int64 // fatal issues
}

// Entries returns the number of descendants.
func (s Stats) Entries() int64 { return s.Files + s.Dirs + s.Symlinks + s.Others }

// Complete reports whether every part of the subtree was examined. Policy
// skips do not make a subtree incomplete; unreadable or unscanned parts do.
func (s Stats) Complete() bool { return s.Unreadable == 0 && s.NotScanned == 0 }

// Add merges o into s.
func (s *Stats) Add(o Stats) {
	s.Files += o.Files
	s.Dirs += o.Dirs
	s.Symlinks += o.Symlinks
	s.Others += o.Others
	s.Logical += o.Logical
	s.Allocated += o.Allocated
	s.Unique += o.Unique
	s.Unreadable += o.Unreadable
	s.NotScanned += o.NotScanned
	s.Skipped += o.Skipped
	s.Warnings += o.Warnings
	s.Errors += o.Errors
}

// selfStats is the contribution of a single node, ignoring children.
func selfStats(n *Node) Stats {
	var s Stats
	if n.State.Skipped() {
		s.Skipped = 1
	} else {
		s.Logical = n.Logical
		s.Allocated = n.Allocated
	}
	switch n.State {
	case StateUnreadable:
		s.Unreadable = 1
	case StateNotScanned:
		s.NotScanned = 1
	}
	for _, is := range n.Issues {
		if is.Warning {
			s.Warnings++
		} else {
			s.Errors++
		}
	}
	return s
}

func leafStats(n *Node) Stats {
	s := selfStats(n)
	if n.counted && !n.State.Skipped() {
		s.Unique = n.Allocated
	}
	return s
}
