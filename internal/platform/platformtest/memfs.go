// Package platformtest provides an in-memory platform.Provider for hermetic
// tests: arbitrary trees, hard links, symlinks, multiple devices, and fault
// injection (permission errors, vanishing files, slow directories).
package platformtest

import (
	"context"
	"fmt"
	"io/fs"
	"path"
	"strings"
	"sync"
	"sync/atomic"
	"syscall"
	"time"

	"github.com/ziflex/sweep/internal/platform"
)

type inode struct {
	meta platform.Meta
}

type mnode struct {
	name     string
	ino      *inode
	children map[string]*mnode // directories only
	target   string            // symlinks only

	listErr  error
	lstatErr error
	vanish   bool // listed by the parent, but lstat fails with ENOENT
}

// MemFS is an in-memory filesystem implementing platform.Provider.
type MemFS struct {
	mu      sync.Mutex
	root    *mnode
	nextIno uint64

	// CaseInsensitive makes path lookups ignore case, like default APFS.
	CaseInsensitive bool
	// ListHook, if set, runs at the start of every ListDir call (outside the
	// internal lock). Tests use it to add latency or block.
	ListHook func(ctx context.Context, path string)

	curList, maxList atomic.Int64
	listCalls        atomic.Int64
	lstatCalls       atomic.Int64
}

var fixedTime = time.Date(2024, 1, 2, 3, 4, 5, 0, time.UTC).UnixNano()

// New returns an empty filesystem containing only "/" on device 1.
func New() *MemFS {
	m := &MemFS{nextIno: 1}
	m.root = m.newDir("/", 1)
	return m
}

func (m *MemFS) newInode(kind platform.Kind, dev uint64) *inode {
	m.nextIno++
	mode := fs.FileMode(0o644)
	switch kind {
	case platform.KindDir:
		mode = fs.ModeDir | 0o755
	case platform.KindSymlink:
		mode = fs.ModeSymlink | 0o755
	}
	return &inode{meta: platform.Meta{
		Kind: kind, Mode: mode, Dev: dev, Ino: m.nextIno, Nlink: 1,
		ModTime: fixedTime, AccessTime: fixedTime, ChangeTime: fixedTime, BirthTime: fixedTime,
	}}
}

func (m *MemFS) newDir(name string, dev uint64) *mnode {
	return &mnode{name: name, ino: m.newInode(platform.KindDir, dev), children: map[string]*mnode{}}
}

func split(p string) []string {
	p = path.Clean("/" + p)
	if p == "/" {
		return nil
	}
	return strings.Split(p[1:], "/")
}

func (m *MemFS) eq(a, b string) bool {
	if m.CaseInsensitive {
		return strings.EqualFold(a, b)
	}
	return a == b
}

func (m *MemFS) lookupChild(dir *mnode, name string) *mnode {
	if c, ok := dir.children[name]; ok {
		return c
	}
	if m.CaseInsensitive {
		for k, c := range dir.children {
			if m.eq(k, name) {
				return c
			}
		}
	}
	return nil
}

// resolve walks p. Intermediate symlinks are always followed; the final one
// only if follow is set. It returns the node and the canonical path.
func (m *MemFS) resolve(p string, follow bool, depth int) (*mnode, string, error) {
	if depth > 16 {
		return nil, "", &fs.PathError{Op: "resolve", Path: p, Err: syscall.ELOOP}
	}
	comps := split(p)
	cur := m.root
	canon := []string{}
	for i, c := range comps {
		if cur.children == nil {
			return nil, "", &fs.PathError{Op: "lookup", Path: p, Err: syscall.ENOTDIR}
		}
		next := m.lookupChild(cur, c)
		if next == nil {
			return nil, "", &fs.PathError{Op: "lstat", Path: p, Err: syscall.ENOENT}
		}
		last := i == len(comps)-1
		if next.ino.meta.Kind == platform.KindSymlink && (!last || follow) {
			tgt := next.target
			if !strings.HasPrefix(tgt, "/") {
				tgt = "/" + strings.Join(canon, "/") + "/" + tgt
			}
			rest := strings.Join(comps[i+1:], "/")
			return m.resolve(path.Join(tgt, rest), follow, depth+1)
		}
		canon = append(canon, next.name)
		cur = next
	}
	return cur, "/" + strings.Join(canon, "/"), nil
}

func (m *MemFS) mkdirp(p string) *mnode {
	cur := m.root
	for _, c := range split(p) {
		next := m.lookupChild(cur, c)
		if next == nil {
			next = m.newDir(c, cur.ino.meta.Dev)
			cur.children[c] = next
		}
		cur = next
	}
	return cur
}

func (m *MemFS) parentOf(p string) (*mnode, string) {
	comps := split(p)
	if len(comps) == 0 {
		panic("platformtest: cannot add the root")
	}
	return m.mkdirp("/" + strings.Join(comps[:len(comps)-1], "/")), comps[len(comps)-1]
}

// AddDir creates a directory (and parents). It inherits its parent's device.
func (m *MemFS) AddDir(p string) {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.mkdirp(p)
}

// AddFile creates a regular file with the given logical and allocated size.
func (m *MemFS) AddFile(p string, logical, allocated int64) {
	m.mu.Lock()
	defer m.mu.Unlock()
	dir, name := m.parentOf(p)
	ino := m.newInode(platform.KindFile, dir.ino.meta.Dev)
	ino.meta.Size, ino.meta.Allocated = logical, allocated
	dir.children[name] = &mnode{name: name, ino: ino}
}

// AddSymlink creates a symbolic link.
func (m *MemFS) AddSymlink(p, target string) {
	m.mu.Lock()
	defer m.mu.Unlock()
	dir, name := m.parentOf(p)
	ino := m.newInode(platform.KindSymlink, dir.ino.meta.Dev)
	ino.meta.Size = int64(len(target))
	dir.children[name] = &mnode{name: name, ino: ino, target: target}
}

// AddOther creates a special file (socket, FIFO, ...).
func (m *MemFS) AddOther(p string) {
	m.mu.Lock()
	defer m.mu.Unlock()
	dir, name := m.parentOf(p)
	dir.children[name] = &mnode{name: name, ino: m.newInode(platform.KindOther, dir.ino.meta.Dev)}
}

// Link creates newPath as a hard link to the regular file existing.
func (m *MemFS) Link(existing, newPath string) {
	m.mu.Lock()
	defer m.mu.Unlock()
	src, _, err := m.resolve(existing, false, 0)
	if err != nil {
		panic(err)
	}
	dir, name := m.parentOf(newPath)
	src.ino.meta.Nlink++
	dir.children[name] = &mnode{name: name, ino: src.ino}
}

func (m *MemFS) mustNode(p string) *mnode {
	n, _, err := m.resolve(p, false, 0)
	if err != nil {
		panic(fmt.Sprintf("platformtest: %v", err))
	}
	return n
}

// SetDev changes the device of a directory; children added later inherit it.
func (m *MemFS) SetDev(p string, dev uint64) {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.mustNode(p).ino.meta.Dev = dev
}

// SetSize overrides sizes of an existing node.
func (m *MemFS) SetSize(p string, logical, allocated int64) {
	m.mu.Lock()
	defer m.mu.Unlock()
	n := m.mustNode(p)
	n.ino.meta.Size, n.ino.meta.Allocated = logical, allocated
}

// FailList makes ListDir(p) fail with err.
func (m *MemFS) FailList(p string, err error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.mustNode(p).listErr = err
}

// FailLstat makes Lstat(p) fail with err (the entry still appears in listings).
func (m *MemFS) FailLstat(p string, err error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.mustNode(p).lstatErr = err
}

// Vanish makes p show up in its parent's listing but fail lstat with ENOENT,
// as if it was removed between readdir and lstat.
func (m *MemFS) Vanish(p string) {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.mustNode(p).vanish = true
}

// MaxConcurrentList is the highest number of simultaneous ListDir calls seen.
func (m *MemFS) MaxConcurrentList() int { return int(m.maxList.Load()) }

// ListCalls is the total number of ListDir calls.
func (m *MemFS) ListCalls() int { return int(m.listCalls.Load()) }

// ListedDirs is kept for readability in tests asserting no redundant traversal.
func (m *MemFS) ListedDirs() int { return m.ListCalls() }

func errFor(op, p string, err error) error { return &fs.PathError{Op: op, Path: p, Err: err} }

func (m *MemFS) statNode(op, p string, follow bool) (platform.Meta, error) {
	m.lstatCalls.Add(1)
	m.mu.Lock()
	defer m.mu.Unlock()
	n, _, err := m.resolve(p, follow, 0)
	if err != nil {
		return platform.Meta{}, err
	}
	if n.vanish {
		return platform.Meta{}, errFor(op, p, syscall.ENOENT)
	}
	if n.lstatErr != nil {
		return platform.Meta{}, errFor(op, p, n.lstatErr)
	}
	return n.ino.meta, nil
}

// Lstat implements platform.Provider.
func (m *MemFS) Lstat(p string) (platform.Meta, error) { return m.statNode("lstat", p, false) }

// Stat implements platform.Provider.
func (m *MemFS) Stat(p string) (platform.Meta, error) { return m.statNode("stat", p, true) }

// Canonical implements platform.Provider.
func (m *MemFS) Canonical(p string) (string, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	_, canon, err := m.resolve(p, true, 0)
	return canon, err
}

// ListDir implements platform.Provider.
func (m *MemFS) ListDir(ctx context.Context, p string) ([]platform.Entry, error) {
	m.listCalls.Add(1)
	cur := m.curList.Add(1)
	defer m.curList.Add(-1)
	for {
		old := m.maxList.Load()
		if cur <= old || m.maxList.CompareAndSwap(old, cur) {
			break
		}
	}
	if m.ListHook != nil {
		m.ListHook(ctx, p)
	}
	if err := ctx.Err(); err != nil {
		return nil, err
	}

	m.mu.Lock()
	defer m.mu.Unlock()
	n, _, err := m.resolve(p, true, 0)
	if err != nil {
		return nil, err
	}
	if n.listErr != nil {
		return nil, errFor("open", p, n.listErr)
	}
	if n.children == nil {
		return nil, errFor("open", p, syscall.ENOTDIR)
	}
	out := make([]platform.Entry, 0, len(n.children))
	for name, c := range n.children { // random order on purpose
		e := platform.Entry{Name: name, Meta: c.ino.meta}
		switch {
		case c.vanish:
			e.Err = errFor("lstat", p+"/"+name, syscall.ENOENT)
			e.Meta = platform.Meta{Kind: c.ino.meta.Kind}
		case c.lstatErr != nil:
			e.Err = errFor("lstat", p+"/"+name, c.lstatErr)
			e.Meta = platform.Meta{Kind: c.ino.meta.Kind}
		}
		out = append(out, e)
	}
	return out, nil
}

// Volume implements platform.Provider (a single synthetic volume).
func (m *MemFS) Volume(p string) (platform.Volume, error) {
	return platform.Volume{MountPoint: "/", FSType: "memfs", Total: 1000, Used: 400, Available: 600, Local: true, Dev: 1}, nil
}

// Volumes implements platform.Provider.
func (m *MemFS) Volumes() ([]platform.Volume, error) {
	v, _ := m.Volume("/")
	return []platform.Volume{v}, nil
}

var _ platform.Provider = (*MemFS)(nil)
