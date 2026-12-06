package report

import (
	"sort"

	"github.com/ziflex/sweep/internal/storage"
)

// Options control presentation only. They never influence what is scanned.
type Options struct {
	// Depth is the number of directory levels shown beneath each root.
	Depth int
	// Top limits the entries listed per directory (0 = unlimited).
	Top int
	// MinSize hides entries whose allocated size is smaller, except entries
	// whose size is uncertain (unreadable or incomplete), which stay visible.
	MinSize int64
	Sort    SortKey
}

func (o Options) presentation() Presentation {
	s := o.Sort
	if s == "" {
		s = SortAllocated
	}
	return Presentation{Depth: o.Depth, Top: o.Top, MinSizeBytes: o.MinSize, Sort: s}
}

func (o Options) key(n *storage.Node) (primary, secondary int64) {
	st := n.Subtree()
	if o.Sort == SortLogical {
		return st.Logical, st.Allocated
	}
	return st.Allocated, st.Logical
}

// less orders nodes deterministically: primary size desc, secondary size desc,
// then name bytewise.
func (o Options) less(a, b *storage.Node) bool {
	ap, as := o.key(a)
	bp, bs := o.key(b)
	if ap != bp {
		return ap > bp
	}
	if as != bs {
		return as > bs
	}
	return a.Name < b.Name
}

// BuildScan builds the scan report view model from a result.
func BuildScan(res *storage.Result, o Options, m Meta) *ScanReport {
	if o.Sort == "" {
		o.Sort = SortAllocated
	}
	r := &ScanReport{
		Envelope:     m.envelope("scan"),
		Scan:         scanInfo(res, m),
		Presentation: o.presentation(),
		Totals:       totalsOf(res.Stats, res.Complete()),
		Issues:       issuesOf(res),
		NotPresent:   m.NotPresent,
	}
	for i, ref := range res.Roots {
		root := Root{Requested: ref.Requested, Path: ref.Path, PathB64: b64(ref.Path), Status: ref.Status.String()}
		if i < len(m.Labels) {
			l := m.Labels[i]
			root.ID, root.Name, root.Category, root.Notes = l.ID, l.Name, l.Category, l.Notes
		}
		if ref.Issue != nil {
			it := issueItem(storage.PathIssue{Path: ref.Path, Issue: *ref.Issue})
			root.Error = &it
		}
		if ref.Node != nil {
			root.Entry = buildEntry(ref.Node, o, o.Depth, true)
		}
		r.Roots = append(r.Roots, root)
	}
	return r
}

func buildEntry(n *storage.Node, o Options, depth int, root bool) *Entry {
	st := n.Subtree()
	path := n.Path()
	name := n.Name
	if root {
		name = path
	}
	e := &Entry{
		Name: name, Path: path, PathB64: b64(path),
		Kind: n.Kind.String(), State: n.State.String(),
		LogicalBytes: st.Logical, AllocatedBytes: st.Allocated, UniqueBytes: st.Unique,
		Files: st.Files, Dirs: st.Dirs, Complete: st.Complete(),
		ModifiedAt: ts(n.ModTime), AccessedAt: ts(n.AccessTime), CreatedAt: ts(n.BirthTime),
	}
	if n.Nlink > 1 {
		e.Nlink = n.Nlink
	}
	if depth <= 0 || len(n.Children) == 0 {
		return e
	}
	var shown []*storage.Node
	for _, c := range n.Children {
		cs := c.Subtree()
		if o.MinSize > 0 && cs.Allocated < o.MinSize && cs.Complete() {
			e.ChildrenOmitted++
			e.OmittedAllocatedBytes += cs.Allocated
			continue
		}
		shown = append(shown, c)
	}
	sort.SliceStable(shown, func(i, j int) bool { return o.less(shown[i], shown[j]) })
	if o.Top > 0 && len(shown) > o.Top {
		for _, c := range shown[o.Top:] {
			e.ChildrenOmitted++
			e.OmittedAllocatedBytes += c.Subtree().Allocated
		}
		shown = shown[:o.Top]
	}
	for _, c := range shown {
		e.Children = append(e.Children, buildEntry(c, o, depth-1, false))
	}
	return e
}

// BuildFiles lists the largest regular files in the result.
func BuildFiles(res *storage.Result, o Options, m Meta) *FilesReport {
	if o.Sort == "" {
		o.Sort = SortAllocated
	}
	files := storage.Files(res.Trees, o.MinSize)
	sort.SliceStable(files, func(i, j int) bool {
		a, b := files[i], files[j]
		ap, as := a.Allocated, a.Logical
		bp, bs := b.Allocated, b.Logical
		if o.Sort == SortLogical {
			ap, as, bp, bs = a.Logical, a.Allocated, b.Logical, b.Allocated
		}
		if ap != bp {
			return ap > bp
		}
		if as != bs {
			return as > bs
		}
		return a.Path() < b.Path()
	})
	r := &FilesReport{
		Envelope:     m.envelope("files"),
		Scan:         scanInfo(res, m),
		Presentation: o.presentation(),
		Matched:      FilesMatched{Count: len(files)},
		Files:        []File{},
		Issues:       issuesOf(res),
	}
	for _, f := range files {
		r.Matched.AllocatedBytes += f.Allocated
	}
	if o.Top > 0 && len(files) > o.Top {
		files = files[:o.Top]
	}
	for _, f := range files {
		p := f.Path()
		file := File{
			Path: p, PathB64: b64(p), LogicalBytes: f.Logical, AllocatedBytes: f.Allocated,
			DuplicateLink: !f.Counted(), ModifiedAt: ts(f.ModTime),
		}
		if f.Nlink > 1 {
			file.Nlink = f.Nlink
		}
		r.Files = append(r.Files, file)
	}
	return r
}
