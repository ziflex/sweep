package storage

import (
	"strings"
)

// Walk visits n and its descendants depth-first in name order. If fn returns
// false the node's children are skipped.
func Walk(n *Node, fn func(*Node) bool) {
	if !fn(n) {
		return
	}
	for _, c := range n.Children {
		Walk(c, fn)
	}
}

// Find resolves rel (path components below n) to a descendant. Names are
// matched exactly first and then case-insensitively, because macOS volumes are
// usually case-insensitive; callers that need certainty must verify FileID.
func Find(n *Node, rel []string) *Node {
	cur := n
	for _, comp := range rel {
		next := cur.Child(comp)
		if next == nil {
			for _, c := range cur.Children {
				if strings.EqualFold(c.Name, comp) {
					next = c
					break
				}
			}
		}
		if next == nil {
			return nil
		}
		cur = next
	}
	return cur
}

// PathIssue is an Issue together with the path it occurred at.
type PathIssue struct {
	Path string
	Issue
}

// Issues returns every issue in the trees, in deterministic path order.
func Issues(trees []*Node) []PathIssue {
	var out []PathIssue
	for _, t := range trees {
		Walk(t, func(n *Node) bool {
			for _, is := range n.Issues {
				out = append(out, PathIssue{Path: n.Path(), Issue: is})
			}
			return true
		})
	}
	return out
}

// Files returns regular files whose allocated size is at least minAllocated.
// Skipped nodes are not entered. The caller sorts the result.
func Files(trees []*Node, minAllocated int64) []*Node {
	var out []*Node
	for _, t := range trees {
		Walk(t, func(n *Node) bool {
			if n.State.Skipped() {
				return false
			}
			if n.Kind == KindFile && n.Allocated >= minAllocated {
				out = append(out, n)
			}
			return true
		})
	}
	return out
}
