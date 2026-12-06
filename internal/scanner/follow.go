package scanner

import (
	"context"

	"github.com/ziflex/sweep/internal/platform"
	"github.com/ziflex/sweep/internal/storage"
)

// followSymlinks implements the opt-in --follow-symlinks mode. Phase one never
// follows links; here they are resolved sequentially in path order, so the
// outcome (which of several aliases owns a directory) is deterministic. A
// link whose target directory is already in the scan is marked
// StateCycle instead of being entered a second time.
func (e *engine) followSymlinks(ctx context.Context, trees []*storage.Node) {
	visited := make(map[storage.FileID]struct{})
	for _, t := range trees {
		addDirs(visited, t)
	}
	processed := make(map[*storage.Node]struct{})
	for {
		var links []*storage.Node
		for _, t := range trees {
			storage.Walk(t, func(n *storage.Node) bool {
				if n.State.Skipped() {
					return false
				}
				if _, done := processed[n]; !done && n.Kind == storage.KindSymlink {
					links = append(links, n)
				}
				return true
			})
		}
		if len(links) == 0 {
			return
		}
		for _, l := range links {
			processed[l] = struct{}{}
			if ctx.Err() != nil {
				e.cut.Store(true)
				return
			}
			path := l.Path()
			m, err := e.s.p.Stat(path)
			if err != nil {
				l.AddIssue(storage.Issue{Op: "stat", Class: platform.Classify(err), Message: errText(err), Warning: true})
				continue
			}
			if m.Kind != storage.KindDir {
				continue
			}
			id := storage.FileID{Dev: m.Dev, Ino: m.Ino}
			if _, dup := visited[id]; dup {
				l.State = storage.StateCycle
				continue
			}
			rootDev := rootOf(l).ID.Dev
			if !e.s.opts.CrossDevices && m.Dev != rootDev {
				l.State = storage.StateOtherFS
				continue
			}
			visited[id] = struct{}{}
			e.walk(ctx, []task{{node: l, path: path, dev: rootDev}})
			for _, c := range l.Children {
				addDirs(visited, c)
			}
		}
	}
}

func rootOf(n *storage.Node) *storage.Node {
	for n.Parent != nil {
		n = n.Parent
	}
	return n
}

func addDirs(set map[storage.FileID]struct{}, n *storage.Node) {
	storage.Walk(n, func(c *storage.Node) bool {
		if c.Kind == storage.KindDir {
			set[c.ID] = struct{}{}
		}
		return true
	})
}
