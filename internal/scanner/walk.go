package scanner

import (
	"context"
	"errors"
	"io/fs"
	"path/filepath"
	"sort"
	"sync"
	"time"

	"github.com/ziflex/sweep/internal/platform"
	"github.com/ziflex/sweep/internal/storage"
)

// task is one directory waiting to be read.
type task struct {
	node *storage.Node
	path string
	dev  uint64 // device of the tree root; the filesystem boundary
}

// queue is a LIFO work stack with termination detection. LIFO order keeps the
// frontier proportional to depth x fan-out instead of the whole tree width.
type queue struct {
	mu      sync.Mutex
	cond    *sync.Cond
	stack   []task
	pending int // queued + in flight
}

func newQueue(seeds []task) *queue {
	q := &queue{stack: append([]task(nil), seeds...), pending: len(seeds)}
	q.cond = sync.NewCond(&q.mu)
	return q
}

func (q *queue) push(ts []task) {
	if len(ts) == 0 {
		return
	}
	q.mu.Lock()
	q.stack = append(q.stack, ts...)
	q.pending += len(ts)
	q.mu.Unlock()
	q.cond.Broadcast()
}

func (q *queue) pop() (task, bool) {
	q.mu.Lock()
	defer q.mu.Unlock()
	for len(q.stack) == 0 && q.pending > 0 {
		q.cond.Wait()
	}
	if len(q.stack) == 0 {
		return task{}, false
	}
	t := q.stack[len(q.stack)-1]
	q.stack = q.stack[:len(q.stack)-1]
	return t, true
}

func (q *queue) done() {
	q.mu.Lock()
	q.pending--
	zero := q.pending == 0
	q.mu.Unlock()
	if zero {
		q.cond.Broadcast()
	}
}

// walk reads every seed directory and everything below it using a fixed pool
// of workers. Each directory node is mutated only by the worker that owns its
// task, and only at the moment it publishes its result, so nodes need no
// locking.
//
// A read that blocks in the kernel (a macOS permission prompt, a hung network
// or File Provider mount) cannot be interrupted. After cancellation walk waits
// up to AbandonAfter for workers to notice, then abandons the stragglers: their
// directories are marked not scanned and anything they produce later is
// discarded, so the caller gets a consistent partial result promptly.
func (e *engine) walk(ctx context.Context, seeds []task) {
	if len(seeds) == 0 {
		return
	}
	q := newQueue(seeds)
	workers := e.s.opts.Workers
	var wg sync.WaitGroup
	for i := 0; i < workers; i++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for {
				t, ok := q.pop()
				if !ok {
					return
				}
				q.push(e.process(ctx, t))
				q.done()
			}
		}()
	}
	done := make(chan struct{})
	go func() { wg.Wait(); close(done) }()
	select {
	case <-done:
		return
	case <-ctx.Done():
	}
	timer := time.NewTimer(e.s.opts.AbandonAfter)
	defer timer.Stop()
	select {
	case <-done:
		return
	case <-timer.C:
	}
	e.abandon(q)
}

// abandon freezes the tree: stuck and queued directories become NotScanned.
func (e *engine) abandon(q *queue) {
	e.mu.Lock()
	e.abandoned = true
	for n := range e.inflight {
		n.State = storage.StateNotScanned
	}
	e.inflight = map[*storage.Node]inflight{}
	e.mu.Unlock()

	q.mu.Lock()
	for _, t := range q.stack {
		t.node.State = storage.StateNotScanned
	}
	q.stack = nil
	q.pending = 0
	q.mu.Unlock()
	q.cond.Broadcast()
	e.cut.Store(true)
}

func join(dir, name string) string {
	if dir == "/" {
		return "/" + name
	}
	return dir + "/" + name
}

// process reads one directory and returns the subdirectory tasks it found.
func (e *engine) process(ctx context.Context, t task) []task {
	e.mu.Lock()
	if e.abandoned || ctx.Err() != nil {
		e.mu.Unlock()
		t.node.State = storage.StateNotScanned
		e.cut.Store(true)
		return nil
	}
	e.inflight[t.node] = inflight{path: t.path, since: time.Now()}
	e.mu.Unlock()
	e.cur.Store(&t.path)

	entries, err := e.s.p.ListDir(ctx, t.path)
	e.dirs.Add(1)

	state := storage.StateScanned
	var issues []storage.Issue
	if err != nil {
		if ctx.Err() != nil && errors.Is(err, ctx.Err()) {
			e.publish(t.node, storage.StateNotScanned, nil, nil)
			e.cut.Store(true)
			return nil
		}
		state = storage.StateUnreadable
		issues = append(issues, storage.Issue{Op: "readdir", Class: platform.Classify(err), Message: errText(err)})
		e.errs.Add(1)
		// Entries read before the failure are still kept below.
	}

	sort.Slice(entries, func(i, j int) bool { return entries[i].Name < entries[j].Name })
	children := make([]*storage.Node, 0, len(entries))
	var subdirs []task
	cross := e.s.opts.CrossDevices
	for i := range entries {
		en := &entries[i]
		if en.Err != nil {
			class := platform.Classify(en.Err)
			if class == platform.ErrVanished {
				// Removed between readdir and lstat: harmless.
				issues = append(issues, storage.Issue{Op: "lstat", Class: class, Message: errText(en.Err), Warning: true})
				continue
			}
			child := &storage.Node{Name: en.Name, Parent: t.node, Kind: en.Meta.Kind, State: storage.StateUnreadable}
			child.AddIssue(storage.Issue{Op: "lstat", Class: class, Message: errText(en.Err)})
			children = append(children, child)
			e.errs.Add(1)
			e.entries.Add(1)
			continue
		}
		child := storage.NewNode(en.Name, t.node, en.Meta)
		children = append(children, child)
		e.entries.Add(1)
		e.bytes.Add(en.Meta.Allocated)

		full := join(t.path, en.Name)
		if e.excluded(full, en.Name) {
			child.State = storage.StateExcluded
			continue
		}
		if child.Kind == storage.KindDir {
			if !cross && child.ID.Dev != t.dev {
				child.State = storage.StateOtherFS
				continue
			}
			subdirs = append(subdirs, task{node: child, path: full, dev: t.dev})
		}
	}
	if !e.publish(t.node, state, issues, children) {
		return nil
	}
	return subdirs
}

// publish makes a directory's result visible, unless the scan was abandoned.
func (e *engine) publish(n *storage.Node, state storage.State, issues []storage.Issue, children []*storage.Node) bool {
	e.mu.Lock()
	defer e.mu.Unlock()
	if e.abandoned {
		return false
	}
	delete(e.inflight, n)
	n.State = state
	n.Issues = append(n.Issues, issues...)
	n.Children = children
	return true
}

func (e *engine) excluded(full, name string) bool {
	for _, p := range e.s.opts.Exclude {
		target := name
		if containsSep(p) {
			target = full
		}
		if ok, _ := filepath.Match(p, target); ok {
			return true
		}
	}
	return false
}

func containsSep(p string) bool {
	for i := 0; i < len(p); i++ {
		if p[i] == '/' {
			return true
		}
	}
	return false
}

// errText returns the error without the path prefix of *fs.PathError: the
// issue already knows its path.
func errText(err error) string {
	var pe *fs.PathError
	if errors.As(err, &pe) {
		return pe.Op + ": " + pe.Err.Error()
	}
	return err.Error()
}
