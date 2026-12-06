package scanner_test

import (
	"context"
	"fmt"
	"sync/atomic"
	"syscall"
	"testing"
	"time"

	"github.com/ziflex/sweep/internal/platform"
	"github.com/ziflex/sweep/internal/platform/platformtest"
	"github.com/ziflex/sweep/internal/scanner"
	"github.com/ziflex/sweep/internal/storage"
)

func scan(t *testing.T, fsys platform.Provider, o scanner.Options) *storage.Result {
	t.Helper()
	if o.Workers == 0 {
		o.Workers = 4
	}
	s, err := scanner.New(fsys, o)
	if err != nil {
		t.Fatal(err)
	}
	res, err := s.Scan(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	return res
}

func sampleFS() *platformtest.MemFS {
	m := platformtest.New()
	m.AddDir("/data/empty")
	m.AddFile("/data/a.txt", 100, 4096)
	m.AddFile("/data/.hidden", 10, 4096)
	m.AddFile("/data/sub/deep/b.bin", 5000, 8192)
	m.AddFile("/data/sub/c.txt", 1, 4096)
	m.AddFile("/data/ünï cödé/file with spaces.txt", 7, 4096)
	m.AddFile("/data/日本語/ファイル", 3, 4096)
	return m
}

func TestNestedAggregation(t *testing.T) {
	res := scan(t, sampleFS(), scanner.Options{Roots: []string{"/data"}})
	root := res.Roots[0].Node
	st := root.Subtree()
	if st.Files != 6 || st.Dirs != 5 {
		t.Errorf("files=%d dirs=%d, want 6/5", st.Files, st.Dirs)
	}
	if st.Logical != 100+10+5000+1+7+3 {
		t.Errorf("logical = %d", st.Logical)
	}
	if st.Allocated != 4096*5+8192 {
		t.Errorf("allocated = %d", st.Allocated)
	}
	sub := root.Child("sub").Subtree()
	if sub.Files != 2 || sub.Dirs != 1 || sub.Allocated != 8192+4096 {
		t.Errorf("sub = %+v", sub)
	}
	if e := root.Child("empty").Subtree(); e.Entries() != 0 || !e.Complete() {
		t.Errorf("empty dir = %+v", e)
	}
	if root.Child(".hidden") == nil || root.Child("日本語") == nil || root.Child("ünï cödé").Child("file with spaces.txt") == nil {
		t.Error("hidden / unicode / whitespace entries missing")
	}
	if !res.Complete() {
		t.Error("scan should be complete")
	}
	if got := root.Child("sub").Child("deep").Child("b.bin").Path(); got != "/data/sub/deep/b.bin" {
		t.Errorf("path = %q", got)
	}
}

func TestDeterministicAcrossWorkers(t *testing.T) {
	var ref storage.Stats
	for _, w := range []int{1, 2, 3, 8, 32} {
		for rep := 0; rep < 3; rep++ {
			m := sampleFS()
			m.AddFile("/data/h1", 10, 4096)
			m.Link("/data/h1", "/data/sub/h2")
			m.Link("/data/h1", "/data/sub/deep/h3")
			res := scan(t, m, scanner.Options{Roots: []string{"/data"}, Workers: w})
			if ref == (storage.Stats{}) {
				ref = res.Stats
			} else if res.Stats != ref {
				t.Fatalf("workers=%d: %+v != %+v", w, res.Stats, ref)
			}
			ch := res.Trees[0].Children
			for i := 1; i < len(ch); i++ {
				if ch[i-1].Name >= ch[i].Name {
					t.Fatalf("children not sorted: %q >= %q", ch[i-1].Name, ch[i].Name)
				}
			}
		}
	}
}

func TestHardLinks(t *testing.T) {
	m := platformtest.New()
	m.AddFile("/r/a/orig", 1000, 4096)
	m.Link("/r/a/orig", "/r/b/link1")
	m.Link("/r/a/orig", "/r/b/link2")
	m.AddFile("/r/c/single", 10, 4096)
	res := scan(t, m, scanner.Options{Roots: []string{"/r"}})
	st := res.Stats
	if st.Allocated != 4*4096 {
		t.Errorf("allocated = %d, want per-path sum %d", st.Allocated, 4*4096)
	}
	if st.Unique != 2*4096 {
		t.Errorf("unique = %d, want %d", st.Unique, 2*4096)
	}
	// First path in sorted order owns the bytes.
	root := res.Trees[0]
	if root.Child("a").Subtree().Unique != 4096 || root.Child("b").Subtree().Unique != 0 {
		t.Errorf("attribution: a=%d b=%d", root.Child("a").Subtree().Unique, root.Child("b").Subtree().Unique)
	}
	if st.Logical != 1000*3+10 {
		t.Errorf("logical = %d", st.Logical)
	}
}

func TestSparseFileSizes(t *testing.T) {
	m := platformtest.New()
	m.AddFile("/r/sparse", 1<<30, 4096)
	res := scan(t, m, scanner.Options{Roots: []string{"/r"}})
	if res.Stats.Logical != 1<<30 || res.Stats.Allocated != 4096 {
		t.Errorf("%+v", res.Stats)
	}
}

func TestSymlinksNotFollowedByDefault(t *testing.T) {
	m := platformtest.New()
	m.AddFile("/r/real/f", 1, 4096)
	m.AddSymlink("/r/link", "/r/real")
	m.AddSymlink("/r/loop", "/r")
	res := scan(t, m, scanner.Options{Roots: []string{"/r"}})
	st := res.Stats
	if st.Files != 1 || st.Symlinks != 2 || st.Dirs != 1 {
		t.Errorf("%+v", st)
	}
	if res.Trees[0].Child("link").HasChildren() {
		t.Error("symlink was followed")
	}
}

func TestFollowSymlinksAndCycles(t *testing.T) {
	m := platformtest.New()
	m.AddFile("/r/real/f", 1, 4096)
	m.AddFile("/ext/g", 2, 4096)
	m.AddSymlink("/r/alias", "/r/real") // already part of the scan
	m.AddSymlink("/r/loop", "/r")       // cycle
	m.AddSymlink("/r/ext", "/ext")      // new content
	m.AddSymlink("/r/dangling", "/nope")
	res := scan(t, m, scanner.Options{Roots: []string{"/r"}, FollowSymlinks: true})
	root := res.Trees[0]
	if root.Child("alias").State != storage.StateCycle || root.Child("loop").State != storage.StateCycle {
		t.Errorf("alias=%v loop=%v", root.Child("alias").State, root.Child("loop").State)
	}
	if root.Child("ext").Child("g") == nil {
		t.Error("external link target not followed")
	}
	if len(root.Child("dangling").Issues) != 1 || !root.Child("dangling").Issues[0].Warning {
		t.Errorf("dangling issues: %+v", root.Child("dangling").Issues)
	}
	if !res.Complete() {
		t.Error("policy skips and warnings must not make the scan incomplete")
	}
	if res.Stats.Files != 2 {
		t.Errorf("files = %d, want 2 (no double counting)", res.Stats.Files)
	}
}

func TestMissingAndInaccessibleRoots(t *testing.T) {
	m := platformtest.New()
	m.AddDir("/exists")
	m.AddDir("/priv")
	m.FailLstat("/priv", syscall.EPERM)
	res := scan(t, m, scanner.Options{Roots: []string{"/nope", "/exists", "/priv"}})
	if res.Roots[0].Status != storage.RootMissing || res.Roots[0].Node != nil {
		t.Errorf("missing root: %+v", res.Roots[0])
	}
	if res.Roots[2].Status != storage.RootInaccessible || res.Roots[2].Issue.Class != platform.ErrPrivacy {
		t.Errorf("inaccessible root: %+v", res.Roots[2])
	}
	if res.Roots[1].Status != storage.RootScanned {
		t.Errorf("%+v", res.Roots[1])
	}
	if res.Complete() {
		t.Error("scan with missing/inaccessible roots must not be complete")
	}
}

func TestPermissionDeniedIsNotEmpty(t *testing.T) {
	m := platformtest.New()
	m.AddFile("/r/ok/f", 1, 4096)
	m.AddFile("/r/secret/f", 1, 4096)
	m.FailList("/r/secret", syscall.EACCES)
	m.AddFile("/r/tcc/f", 1, 4096)
	m.FailList("/r/tcc", syscall.EPERM)
	res := scan(t, m, scanner.Options{Roots: []string{"/r"}})
	root := res.Trees[0]
	sec := root.Child("secret")
	if sec.State != storage.StateUnreadable || sec.Issues[0].Class != platform.ErrPermission {
		t.Errorf("secret: %v %+v", sec.State, sec.Issues)
	}
	if root.Child("tcc").Issues[0].Class != platform.ErrPrivacy {
		t.Errorf("tcc: %+v", root.Child("tcc").Issues)
	}
	if res.Stats.Unreadable != 2 || res.Complete() || root.Subtree().Complete() {
		t.Errorf("stats %+v", res.Stats)
	}
	if root.Child("ok").Subtree().Complete() == false {
		t.Error("sibling must remain complete")
	}
	if n := len(storage.Issues(res.Trees)); n != 2 {
		t.Errorf("issues = %d", n)
	}
}

func TestVanishingFile(t *testing.T) {
	m := platformtest.New()
	m.AddFile("/r/a", 1, 4096)
	m.AddFile("/r/gone", 1, 4096)
	m.Vanish("/r/gone")
	res := scan(t, m, scanner.Options{Roots: []string{"/r"}})
	root := res.Trees[0]
	if root.Child("gone") != nil {
		t.Error("vanished entry kept")
	}
	if !res.Complete() || res.Stats.Warnings != 1 || res.Stats.Errors != 0 {
		t.Errorf("%+v complete=%v", res.Stats, res.Complete())
	}
}

func TestLstatFailureKeepsEntryAsUnreadable(t *testing.T) {
	m := platformtest.New()
	m.AddFile("/r/a", 1, 4096)
	m.AddFile("/r/b", 1, 4096)
	m.FailLstat("/r/b", syscall.EACCES)
	res := scan(t, m, scanner.Options{Roots: []string{"/r"}})
	b := res.Trees[0].Child("b")
	if b == nil || b.State != storage.StateUnreadable || res.Complete() {
		t.Errorf("b=%v complete=%v", b, res.Complete())
	}
}

func TestFilesystemBoundary(t *testing.T) {
	build := func() *platformtest.MemFS {
		m := platformtest.New()
		m.AddFile("/r/local/f", 1, 4096)
		m.AddDir("/r/mnt")
		m.SetDev("/r/mnt", 2)
		m.AddFile("/r/mnt/other", 1, 4096)
		return m
	}
	res := scan(t, build(), scanner.Options{Roots: []string{"/r"}})
	mnt := res.Trees[0].Child("mnt")
	if mnt.State != storage.StateOtherFS || mnt.HasChildren() {
		t.Errorf("mnt = %v", mnt.State)
	}
	if res.Stats.Files != 1 || !res.Complete() || res.Stats.Skipped != 1 {
		t.Errorf("%+v", res.Stats)
	}
	res = scan(t, build(), scanner.Options{Roots: []string{"/r"}, CrossDevices: true})
	if res.Stats.Files != 2 || res.Stats.Skipped != 0 {
		t.Errorf("cross: %+v", res.Stats)
	}
}

func TestExclusions(t *testing.T) {
	m := platformtest.New()
	m.AddFile("/r/src/main.go", 1, 4096)
	m.AddFile("/r/node_modules/x/y.js", 1, 4096)
	m.AddFile("/r/src/node_modules/z.js", 1, 4096)
	m.AddFile("/r/build/out.log", 1, 4096)
	m.AddFile("/r/keep.log", 1, 4096)
	res := scan(t, m, scanner.Options{Roots: []string{"/r"}, Exclude: []string{"node_modules", "/r/build", "*.log"}})
	root := res.Trees[0]
	for _, p := range [][]string{{"node_modules"}, {"src", "node_modules"}, {"build"}, {"keep.log"}} {
		n := storage.Find(root, p)
		if n == nil || n.State != storage.StateExcluded || n.HasChildren() {
			t.Errorf("%v: %+v", p, n)
		}
	}
	if res.Stats.Files != 1 { // only main.go counted
		t.Errorf("files = %d", res.Stats.Files)
	}
	if res.Stats.Allocated != 4096 {
		t.Errorf("allocated = %d: excluded entries must not contribute", res.Stats.Allocated)
	}
	if !res.Complete() {
		t.Error("exclusions are policy, not incompleteness")
	}
	// An explicitly requested root is never excluded.
	res = scan(t, m, scanner.Options{Roots: []string{"/r/node_modules"}, Exclude: []string{"node_modules"}})
	if res.Stats.Files != 1 {
		t.Errorf("explicit root excluded: %+v", res.Stats)
	}
	if _, err := scanner.New(m, scanner.Options{Roots: []string{"/"}, Exclude: []string{"["}}); err == nil {
		t.Error("bad pattern accepted")
	}
}

func TestOverlappingRoots(t *testing.T) {
	m := sampleFS()
	single := scan(t, m, scanner.Options{Roots: []string{"/data"}})
	listsSingle := m.ListCalls()

	m = sampleFS()
	res := scan(t, m, scanner.Options{Roots: []string{"/data/sub", "/data", "/data/sub/deep", "/data/", "/data/./sub"}})
	if m.ListCalls() != listsSingle {
		t.Errorf("list calls = %d, want %d (no redundant traversal)", m.ListCalls(), listsSingle)
	}
	if res.Stats != single.Stats {
		t.Errorf("totals inflated: %+v vs %+v", res.Stats, single.Stats)
	}
	if len(res.Trees) != 1 {
		t.Fatalf("trees = %d", len(res.Trees))
	}
	want := []storage.RootStatus{storage.RootCovered, storage.RootScanned, storage.RootCovered, storage.RootDuplicate, storage.RootDuplicate}
	for i, w := range want {
		if res.Roots[i].Status != w {
			t.Errorf("root %d status = %v, want %v", i, res.Roots[i].Status, w)
		}
	}
	if res.Roots[2].Node.Path() != "/data/sub/deep" || res.Roots[4].Node != res.Roots[0].Node {
		t.Error("covered roots must point into the covering tree")
	}
	if res.Roots[3].Node != res.Roots[1].Node {
		t.Error("duplicate must share the node")
	}
}

func TestOverlappingRootsCaseInsensitive(t *testing.T) {
	m := sampleFS()
	m.CaseInsensitive = true
	res := scan(t, m, scanner.Options{Roots: []string{"/data", "/DATA/SUB"}})
	if res.Roots[1].Status != storage.RootCovered || len(res.Trees) != 1 {
		t.Errorf("status=%v trees=%d", res.Roots[1].Status, len(res.Trees))
	}
}

func TestNestedRootNotReachedGetsOwnTree(t *testing.T) {
	m := platformtest.New()
	m.AddFile("/r/a/f", 1, 4096)
	m.AddFile("/r/skip/g", 2, 4096)
	m.AddFile("/r/skip/deeper/h", 3, 4096)
	res := scan(t, m, scanner.Options{
		Roots:   []string{"/r", "/r/skip", "/r/skip/deeper"},
		Exclude: []string{"/r/skip"},
	})
	if len(res.Trees) != 2 {
		t.Fatalf("trees = %d", len(res.Trees))
	}
	if res.Roots[1].Status != storage.RootScanned || res.Roots[2].Status != storage.RootCovered {
		t.Errorf("%v %v", res.Roots[1].Status, res.Roots[2].Status)
	}
	if res.Stats.Files != 3 || res.Stats.Allocated != 3*4096 {
		t.Errorf("files=%d allocated=%d (excluded subtree scanned once, as own root)", res.Stats.Files, res.Stats.Allocated)
	}

	// A mount point inside a root is scanned as its own tree on request.
	m = platformtest.New()
	m.AddFile("/r/a", 1, 4096)
	m.AddDir("/r/mnt")
	m.SetDev("/r/mnt", 2)
	m.AddFile("/r/mnt/x", 1, 4096)
	res = scan(t, m, scanner.Options{Roots: []string{"/r", "/r/mnt"}})
	if res.Roots[1].Status != storage.RootScanned || res.Stats.Files != 2 {
		t.Errorf("%v files=%d", res.Roots[1].Status, res.Stats.Files)
	}
}

func TestHardLinksAcrossRoots(t *testing.T) {
	m := platformtest.New()
	m.AddFile("/a/f", 1, 4096)
	m.Link("/a/f", "/b/f")
	res := scan(t, m, scanner.Options{Roots: []string{"/a", "/b"}})
	if res.Stats.Allocated != 2*4096 || res.Stats.Unique != 4096 {
		t.Errorf("%+v", res.Stats)
	}
}

func TestCancellation(t *testing.T) {
	m := platformtest.New()
	for i := 0; i < 200; i++ {
		m.AddFile(fmt.Sprintf("/r/d%03d/sub/f", i), 1, 4096)
	}
	m.ListHook = func(ctx context.Context, _ string) {
		select {
		case <-time.After(2 * time.Millisecond):
		case <-ctx.Done():
		}
	}
	s, _ := scanner.New(m, scanner.Options{Roots: []string{"/r"}, Workers: 2})
	ctx, cancel := context.WithCancel(context.Background())
	go func() { time.Sleep(30 * time.Millisecond); cancel() }()
	start := time.Now()
	res, err := s.Scan(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if !res.Interrupted || res.Complete() {
		t.Error("expected an interrupted, incomplete result")
	}
	if res.Stats.NotScanned == 0 {
		t.Error("unvisited directories must be reported as not scanned")
	}
	if d := time.Since(start); d > 2*time.Second {
		t.Errorf("cancellation took %v", d)
	}
}

func TestCancelledBeforeStart(t *testing.T) {
	m := sampleFS()
	s, _ := scanner.New(m, scanner.Options{Roots: []string{"/data"}})
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	res, _ := s.Scan(ctx)
	if !res.Interrupted || res.Trees[0].State != storage.StateNotScanned {
		t.Errorf("interrupted=%v state=%v", res.Interrupted, res.Trees[0].State)
	}
}

func TestBoundedConcurrency(t *testing.T) {
	m := platformtest.New()
	for i := 0; i < 50; i++ {
		for j := 0; j < 10; j++ {
			m.AddFile(fmt.Sprintf("/r/a%d/b%d/f", i, j), 1, 4096)
		}
	}
	m.ListHook = func(context.Context, string) { time.Sleep(200 * time.Microsecond) }
	for _, w := range []int{1, 3, 8} {
		res := scan(t, m, scanner.Options{Roots: []string{"/r"}, Workers: w})
		if got := m.MaxConcurrentList(); got > w {
			t.Errorf("workers=%d but %d concurrent ListDir calls", w, got)
		}
		if res.Stats.Files != 500 {
			t.Errorf("files = %d", res.Stats.Files)
		}
		m = rebuildCounters(m)
	}
}

// rebuildCounters returns a fresh filesystem with the same tree so that the
// max-concurrency counter starts at zero.
func rebuildCounters(old *platformtest.MemFS) *platformtest.MemFS {
	m := platformtest.New()
	for i := 0; i < 50; i++ {
		for j := 0; j < 10; j++ {
			m.AddFile(fmt.Sprintf("/r/a%d/b%d/f", i, j), 1, 4096)
		}
	}
	m.ListHook = old.ListHook
	return m
}

func TestProgress(t *testing.T) {
	m := sampleFS()
	var last atomic.Value
	var calls atomic.Int64
	scan(t, m, scanner.Options{Roots: []string{"/data"}, OnProgress: func(p scanner.Progress) {
		calls.Add(1)
		last.Store(p)
	}})
	p := last.Load().(scanner.Progress)
	if !p.Done || p.Entries != 11 || p.Dirs != 6 {
		t.Errorf("final progress = %+v", p)
	}
}

func TestRootIsFile(t *testing.T) {
	m := platformtest.New()
	m.AddFile("/big.bin", 10, 4096)
	res := scan(t, m, scanner.Options{Roots: []string{"/big.bin"}})
	if res.Stats.Allocated != 4096 || res.Trees[0].Kind != storage.KindFile {
		t.Errorf("%+v", res.Stats)
	}
}

// A directory read that blocks in the kernel (macOS permission prompt, hung
// mount) must not hold a cancelled scan hostage.
func TestCancellationAbandonsBlockedReads(t *testing.T) {
	m := platformtest.New()
	m.AddFile("/r/ok/f", 1, 4096)
	m.AddFile("/r/stuck/f", 1, 4096)
	m.AddFile("/r/later/f", 1, 4096)
	release := make(chan struct{})
	entered := make(chan struct{}, 1)
	m.ListHook = func(_ context.Context, p string) {
		if p == "/r/stuck" {
			entered <- struct{}{}
			<-release // deliberately ignores ctx, like a blocked syscall
		}
	}
	s, _ := scanner.New(m, scanner.Options{Roots: []string{"/r"}, Workers: 2, AbandonAfter: 100 * time.Millisecond})
	ctx, cancel := context.WithCancel(context.Background())
	go func() { <-entered; cancel() }()
	start := time.Now()
	res, err := s.Scan(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if d := time.Since(start); d > 3*time.Second {
		t.Fatalf("scan blocked for %v", d)
	}
	if !res.Interrupted || res.Complete() {
		t.Error("expected interrupted, incomplete result")
	}
	if got := res.Trees[0].Child("stuck").State; got != storage.StateNotScanned {
		t.Errorf("stuck dir state = %v", got)
	}
	snapshot := res.Stats
	close(release) // the straggler wakes up and must not touch the result
	time.Sleep(50 * time.Millisecond)
	if res.Trees[0].Child("stuck").HasChildren() || res.Trees[0].Child("stuck").State != storage.StateNotScanned {
		t.Error("abandoned worker modified the result")
	}
	if res.Stats != snapshot {
		t.Error("stats changed after abandonment")
	}
}

func TestStalledReadsAreReported(t *testing.T) {
	m := platformtest.New()
	m.AddFile("/r/slow/f", 1, 4096)
	release := make(chan struct{})
	m.ListHook = func(_ context.Context, p string) {
		if p == "/r/slow" {
			<-release
		}
	}
	var stalled atomic.Value
	s, _ := scanner.New(m, scanner.Options{Roots: []string{"/r"}, ProgressInterval: 10 * time.Millisecond,
		OnProgress: func(p scanner.Progress) {
			if len(p.Stalled) > 0 {
				stalled.Store(p.Stalled[0])
			}
		}})
	go func() {
		time.Sleep(scanner.StallThreshold + 300*time.Millisecond)
		close(release)
	}()
	if _, err := s.Scan(context.Background()); err != nil {
		t.Fatal(err)
	}
	st, ok := stalled.Load().(scanner.Stall)
	if !ok || st.Path != "/r/slow" {
		t.Errorf("stall = %+v", st)
	}
}
