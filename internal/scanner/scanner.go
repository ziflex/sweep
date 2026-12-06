// Package scanner implements sweep's metadata-only filesystem scanner.
//
// The scanner measures; it never decides what may be removed, and it never
// modifies the filesystem (the platform.Provider interface it depends on has no
// mutating methods). A scan produces a storage.Result which every report and
// future interactive view consumes without touching the disk again.
package scanner

import (
	"context"
	"errors"
	"fmt"
	"path/filepath"
	"runtime"
	"sort"
	"sync"
	"sync/atomic"
	"time"

	"github.com/ziflex/sweep/internal/platform"
	"github.com/ziflex/sweep/internal/storage"
)

// Options configure a scan. The zero value is safe: no symlink following, no
// filesystem crossing, no exclusions, default concurrency.
type Options struct {
	// Roots are the directories (or files) to scan. Overlapping roots are
	// traversed once.
	Roots []string
	// Exclude holds glob patterns. A pattern containing a path separator is
	// matched against the full path, any other pattern against the base
	// name. Explicitly requested roots are never excluded.
	Exclude []string
	// CrossDevices allows descending into other filesystems.
	CrossDevices bool
	// FollowSymlinks descends into symlinks that point at directories not
	// already part of the scan.
	FollowSymlinks bool
	// Workers bounds concurrent directory reads (and therefore open file
	// descriptors). Defaults to min(2*GOMAXPROCS, 16).
	Workers int
	// OnProgress receives periodic snapshots from a single goroutine. It is
	// called one last time with Done set when the scan finishes.
	OnProgress func(Progress)
	// ProgressInterval defaults to 200ms.
	ProgressInterval time.Duration
	// AbandonAfter bounds how long a cancelled scan waits for workers that
	// are blocked inside a filesystem call. Defaults to 2s.
	AbandonAfter time.Duration
}

// Progress is a snapshot of scan activity, independent of any UI.
type Progress struct {
	Entries    int64 // entries discovered
	Dirs       int64 // directories read
	Errors     int64 // failures recorded so far
	Allocated  int64 // allocated bytes seen so far (not hard-link aware)
	CurrentDir string
	// Stalled lists directories whose read has been pending for a long time,
	// longest first. On macOS this typically means a privacy prompt or an
	// unresponsive network / cloud mount.
	Stalled []Stall
	Elapsed time.Duration
	Done    bool
}

// Stall is a directory read that has not returned for a while.
type Stall struct {
	Path string
	For  time.Duration
}

// StallThreshold is how long a directory read may take before it is reported
// as stalled in Progress.
const StallThreshold = 3 * time.Second

type inflight struct {
	path  string
	since time.Time
}

// Scanner runs scans against a platform.Provider.
type Scanner struct {
	p    platform.Provider
	opts Options
}

// DefaultWorkers is the default concurrency bound.
func DefaultWorkers() int {
	n := 2 * runtime.GOMAXPROCS(0)
	if n > 16 {
		n = 16
	}
	if n < 1 {
		n = 1
	}
	return n
}

// New validates the options.
func New(p platform.Provider, o Options) (*Scanner, error) {
	if p == nil {
		return nil, errors.New("scanner: nil provider")
	}
	if len(o.Roots) == 0 {
		return nil, errors.New("scanner: no roots")
	}
	for _, pat := range o.Exclude {
		if _, err := filepath.Match(pat, ""); err != nil {
			return nil, fmt.Errorf("scanner: invalid exclude pattern %q: %w", pat, err)
		}
	}
	if o.Workers <= 0 {
		o.Workers = DefaultWorkers()
	}
	if o.ProgressInterval <= 0 {
		o.ProgressInterval = 200 * time.Millisecond
	}
	if o.AbandonAfter <= 0 {
		o.AbandonAfter = 2 * time.Second
	}
	return &Scanner{p: p, opts: o}, nil
}

// rootSpec is a requested root after resolution.
type rootSpec struct {
	idx       int
	requested string
	path      string
	meta      platform.Meta
	dupOf     int // index of the primary spec, or -1
	ancestors []ancestor
}

type ancestor struct {
	spec int      // index of the covering root
	rel  []string // components from the covering root down to this root
}

// engine holds per-scan state.
type engine struct {
	s     *Scanner
	start time.Time

	entries, dirs, errs, bytes atomic.Int64
	cut                        atomic.Bool // work was skipped because of cancellation
	cur                        atomic.Pointer[string]

	mu        sync.Mutex // guards inflight and abandoned, and node publication
	inflight  map[*storage.Node]inflight
	abandoned bool
}

// Scan performs the scan. It returns an error only for unusable input; every
// failure on an individual path is recorded in the result. If ctx is cancelled
// the partial result is returned with Interrupted set.
func (s *Scanner) Scan(ctx context.Context) (*storage.Result, error) {
	e := &engine{s: s, start: time.Now(), inflight: map[*storage.Node]inflight{}}
	stopProgress := e.startProgress()
	defer stopProgress()

	res := &storage.Result{Started: e.start, Roots: make([]storage.RootRef, len(s.opts.Roots))}
	specs := e.resolveRoots(res)
	e.findAncestors(specs)

	nodes := make(map[int]*storage.Node)
	var trees []*storage.Node

	// Phase 1: top-level roots, scanned together by one worker pool.
	var seeds []task
	var nested []*rootSpec
	for _, sp := range specs {
		if sp == nil || sp.dupOf >= 0 {
			continue
		}
		if len(sp.ancestors) > 0 {
			nested = append(nested, sp)
			continue
		}
		root, t := e.rootTask(sp)
		nodes[sp.idx] = root
		trees = append(trees, root)
		res.Roots[sp.idx] = storage.RootRef{Requested: sp.requested, Path: sp.path, Status: storage.RootScanned, Node: root}
		if t != nil {
			seeds = append(seeds, *t)
		}
	}
	e.walk(ctx, seeds)

	// Phase 2: nested roots reuse the covering tree when it reached them.
	sort.SliceStable(nested, func(i, j int) bool { return len(nested[i].path) < len(nested[j].path) })
	for _, sp := range nested {
		var found *storage.Node
		for _, a := range sp.ancestors {
			base := nodes[a.spec]
			if base == nil {
				continue
			}
			n := storage.Find(base, a.rel)
			if n != nil && n.ID == (storage.FileID{Dev: sp.meta.Dev, Ino: sp.meta.Ino}) && !n.State.Skipped() {
				found = n
				break
			}
		}
		if found != nil {
			nodes[sp.idx] = found
			res.Roots[sp.idx] = storage.RootRef{Requested: sp.requested, Path: sp.path, Status: storage.RootCovered, Node: found}
			continue
		}
		// The covering scan did not enter it (excluded, other filesystem,
		// unreadable parent...): give it a tree of its own.
		root, t := e.rootTask(sp)
		nodes[sp.idx] = root
		trees = append(trees, root)
		res.Roots[sp.idx] = storage.RootRef{Requested: sp.requested, Path: sp.path, Status: storage.RootScanned, Node: root}
		if t != nil {
			e.walk(ctx, []task{*t})
		}
	}

	for _, sp := range specs {
		if sp != nil && sp.dupOf >= 0 {
			res.Roots[sp.idx] = storage.RootRef{
				Requested: sp.requested, Path: sp.path,
				Status: storage.RootDuplicate, Node: nodes[sp.dupOf],
			}
		}
	}

	if s.opts.FollowSymlinks {
		e.followSymlinks(ctx, trees)
	}

	res.Stats = storage.Finalize(trees)
	res.Trees = trees
	res.Duration = time.Since(e.start)
	res.Interrupted = e.cut.Load()
	return res, nil
}

// resolveRoots canonicalises the requested roots and records missing or
// inaccessible ones directly in res.
func (e *engine) resolveRoots(res *storage.Result) []*rootSpec {
	p := e.s.p
	specs := make([]*rootSpec, len(e.s.opts.Roots))
	byID := make(map[storage.FileID]int)
	for i, req := range e.s.opts.Roots {
		ref := storage.RootRef{Requested: req}
		fail := func(op string, err error) {
			is := storage.Issue{Op: op, Class: platform.Classify(err), Message: errText(err)}
			ref.Issue = &is
			if is.Class == platform.ErrVanished {
				ref.Status = storage.RootMissing
			} else {
				ref.Status = storage.RootInaccessible
			}
			res.Roots[i] = ref
		}
		abs, err := p.Canonical(req)
		if err != nil {
			ref.Path = req
			fail("resolve", err)
			continue
		}
		ref.Path = abs
		m, err := p.Lstat(abs)
		if err != nil {
			fail("lstat", err)
			continue
		}
		sp := &rootSpec{idx: i, requested: req, path: abs, meta: m, dupOf: -1}
		id := storage.FileID{Dev: m.Dev, Ino: m.Ino}
		if prev, ok := byID[id]; ok {
			sp.dupOf = prev
		} else {
			byID[id] = i
		}
		specs[i] = sp
	}
	return specs
}

// findAncestors detects, by file identity rather than by string prefix,
// which roots are located inside other roots. Identity comparison keeps this
// correct on case-insensitive volumes and across firmlinks.
func (e *engine) findAncestors(specs []*rootSpec) {
	byID := make(map[storage.FileID]int)
	for _, sp := range specs {
		if sp != nil && sp.dupOf < 0 {
			byID[storage.FileID{Dev: sp.meta.Dev, Ino: sp.meta.Ino}] = sp.idx
		}
	}
	if len(byID) < 2 {
		return
	}
	for _, sp := range specs {
		if sp == nil || sp.dupOf >= 0 {
			continue
		}
		self := storage.FileID{Dev: sp.meta.Dev, Ino: sp.meta.Ino}
		rel := []string{filepath.Base(sp.path)}
		cur := filepath.Dir(sp.path)
		var found []ancestor // innermost first
		for {
			if m, err := e.s.p.Lstat(cur); err == nil {
				id := storage.FileID{Dev: m.Dev, Ino: m.Ino}
				if k, ok := byID[id]; ok && id != self {
					r := make([]string, len(rel))
					copy(r, rel)
					found = append(found, ancestor{spec: k, rel: r})
				}
			}
			parent := filepath.Dir(cur)
			if parent == cur {
				break
			}
			rel = append([]string{filepath.Base(cur)}, rel...)
			cur = parent
		}
		for i := len(found) - 1; i >= 0; i-- { // outermost first
			sp.ancestors = append(sp.ancestors, found[i])
		}
	}
}

func (e *engine) rootTask(sp *rootSpec) (*storage.Node, *task) {
	root := storage.NewNode(sp.path, nil, sp.meta)
	if sp.meta.Kind != storage.KindDir {
		return root, nil
	}
	return root, &task{node: root, path: sp.path, dev: sp.meta.Dev}
}

func (e *engine) startProgress() (stop func()) {
	cb := e.s.opts.OnProgress
	if cb == nil {
		return func() {}
	}
	done := make(chan struct{})
	var wg sync.WaitGroup
	wg.Add(1)
	go func() {
		defer wg.Done()
		t := time.NewTicker(e.s.opts.ProgressInterval)
		defer t.Stop()
		for {
			select {
			case <-t.C:
				cb(e.snapshot(false))
			case <-done:
				return
			}
		}
	}()
	return func() {
		close(done)
		wg.Wait()
		cb(e.snapshot(true))
	}
}

func (e *engine) snapshot(done bool) Progress {
	p := Progress{
		Entries:   e.entries.Load(),
		Dirs:      e.dirs.Load(),
		Errors:    e.errs.Load(),
		Allocated: e.bytes.Load(),
		Elapsed:   time.Since(e.start),
		Done:      done,
	}
	if c := e.cur.Load(); c != nil {
		p.CurrentDir = *c
	}
	now := time.Now()
	e.mu.Lock()
	for _, f := range e.inflight {
		if d := now.Sub(f.since); d >= StallThreshold {
			p.Stalled = append(p.Stalled, Stall{Path: f.path, For: d})
		}
	}
	e.mu.Unlock()
	sort.Slice(p.Stalled, func(i, j int) bool {
		if p.Stalled[i].For != p.Stalled[j].For {
			return p.Stalled[i].For > p.Stalled[j].For
		}
		return p.Stalled[i].Path < p.Stalled[j].Path
	})
	return p
}
