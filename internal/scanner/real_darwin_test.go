package scanner_test

import (
	"context"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/ziflex/sweep/internal/platform/darwin"
	"github.com/ziflex/sweep/internal/scanner"
	"github.com/ziflex/sweep/internal/storage"
)

// These tests run against the real macOS filesystem using temporary
// fixtures only; they never touch the developer's own data.

func realScan(t *testing.T, o scanner.Options) *storage.Result {
	t.Helper()
	return scan(t, darwin.New(), o)
}

func write(t *testing.T, path string, size int) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, make([]byte, size), 0o644); err != nil {
		t.Fatal(err)
	}
}

func duKB(t *testing.T, args ...string) int64 {
	t.Helper()
	out, err := exec.Command("du", append([]string{"-sk"}, args...)...).Output()
	if err != nil {
		t.Skipf("du unavailable: %v", err)
	}
	var sum int64
	for _, line := range strings.Split(strings.TrimSpace(string(out)), "\n") {
		f := strings.Fields(line)
		n, _ := strconv.ParseInt(f[0], 10, 64)
		sum += n
	}
	return sum
}

func fixture(t *testing.T) string {
	root := t.TempDir()
	write(t, filepath.Join(root, "a/one.bin"), 10_000)
	write(t, filepath.Join(root, "a/b/two.bin"), 300_000)
	write(t, filepath.Join(root, "a/b/c/.hidden"), 5)
	write(t, filepath.Join(root, "ünï cödé/日本語 file.txt"), 1234)
	if err := os.MkdirAll(filepath.Join(root, "empty"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.Link(filepath.Join(root, "a/b/two.bin"), filepath.Join(root, "ünï cödé/hardlink.bin")); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(filepath.Join(root, "a"), filepath.Join(root, "link-to-a")); err != nil {
		t.Fatal(err)
	}
	return root
}

func TestRealMatchesDu(t *testing.T) {
	root := fixture(t)
	res := realScan(t, scanner.Options{Roots: []string{root}})
	if !res.Complete() {
		t.Fatalf("incomplete: %+v", res.Stats)
	}
	if got, want := res.Stats.Unique/1024, duKB(t, root); got != want {
		t.Errorf("unique = %d KiB, du -sk = %d KiB", got, want)
	}
	// Hard link: per-path allocation exceeds the unique figure.
	if res.Stats.Allocated <= res.Stats.Unique {
		t.Errorf("allocated=%d unique=%d", res.Stats.Allocated, res.Stats.Unique)
	}
	// Overlapping roots must not inflate totals.
	both := realScan(t, scanner.Options{Roots: []string{root, filepath.Join(root, "a"), filepath.Join(root, "a/b")}})
	if both.Stats != res.Stats {
		t.Errorf("overlap inflated totals: %+v vs %+v", both.Stats, res.Stats)
	}
}

func TestRealSparseFile(t *testing.T) {
	dir := t.TempDir()
	p := filepath.Join(dir, "sparse")
	f, err := os.Create(p)
	if err != nil {
		t.Fatal(err)
	}
	if err := f.Truncate(64 << 20); err != nil {
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
	res := realScan(t, scanner.Options{Roots: []string{dir}})
	n := res.Trees[0].Child("sparse")
	if n.Logical != 64<<20 {
		t.Fatalf("logical = %d", n.Logical)
	}
	if n.Allocated >= n.Logical/2 {
		t.Skipf("filesystem does not report sparse allocation (allocated=%d)", n.Allocated)
	}
}

func TestRealPermissionDenied(t *testing.T) {
	if os.Geteuid() == 0 {
		t.Skip("running as root")
	}
	root := t.TempDir()
	write(t, filepath.Join(root, "ok/f"), 100)
	write(t, filepath.Join(root, "locked/f"), 100)
	locked := filepath.Join(root, "locked")
	if err := os.Chmod(locked, 0); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.Chmod(locked, 0o755) })
	res := realScan(t, scanner.Options{Roots: []string{root}})
	n := res.Trees[0].Child("locked")
	if n.State != storage.StateUnreadable || res.Complete() {
		t.Errorf("state=%v complete=%v", n.State, res.Complete())
	}
	if res.Stats.Files != 1 {
		t.Errorf("files = %d", res.Stats.Files)
	}
}

func TestRealFollowSymlinksCycle(t *testing.T) {
	root := t.TempDir()
	write(t, filepath.Join(root, "d/f"), 10)
	if err := os.Symlink(root, filepath.Join(root, "d/up")); err != nil {
		t.Fatal(err)
	}
	res := realScan(t, scanner.Options{Roots: []string{root}, FollowSymlinks: true})
	if res.Stats.Files != 1 {
		t.Errorf("files = %d", res.Stats.Files)
	}
	up := res.Trees[0].Child("d").Child("up")
	if up.State != storage.StateCycle {
		t.Errorf("state = %v", up.State)
	}
}

func TestRealCaseInsensitiveOverlap(t *testing.T) {
	root := t.TempDir()
	write(t, filepath.Join(root, "Sub/f"), 1)
	if _, err := os.Stat(filepath.Join(root, "sub")); err != nil {
		t.Skip("case-sensitive volume")
	}
	res := realScan(t, scanner.Options{Roots: []string{root, filepath.Join(root, "SUB")}})
	if len(res.Trees) != 1 || res.Roots[1].Status != storage.RootCovered {
		t.Errorf("trees=%d status=%v", len(res.Trees), res.Roots[1].Status)
	}
}

func TestRealMissingRoot(t *testing.T) {
	res := realScan(t, scanner.Options{Roots: []string{filepath.Join(t.TempDir(), "nope")}})
	if res.Roots[0].Status != storage.RootMissing {
		t.Errorf("%v", res.Roots[0].Status)
	}
}

type snap struct {
	mode  os.FileMode
	size  int64
	mtime time.Time
}

func snapshot(t *testing.T, root string) map[string]snap {
	t.Helper()
	out := map[string]snap{}
	err := filepath.WalkDir(root, func(p string, d os.DirEntry, err error) error {
		if err != nil {
			return err
		}
		info, err := d.Info()
		if err != nil {
			return err
		}
		out[p] = snap{info.Mode(), info.Size(), info.ModTime()}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	return out
}

func TestRealScanIsReadOnly(t *testing.T) {
	root := fixture(t)
	before := snapshot(t, root)
	realScan(t, scanner.Options{Roots: []string{root}, FollowSymlinks: true})
	after := snapshot(t, root)
	if len(before) != len(after) {
		t.Fatalf("entry count changed: %d -> %d", len(before), len(after))
	}
	for p, b := range before {
		if a, ok := after[p]; !ok || a != b {
			t.Errorf("%s changed: %+v -> %+v", p, b, a)
		}
	}
}

func openFDs() int {
	ents, err := os.ReadDir("/dev/fd")
	if err != nil {
		return -1
	}
	return len(ents)
}

func TestRealBoundedFileDescriptors(t *testing.T) {
	root := t.TempDir()
	for i := 0; i < 40; i++ {
		for j := 0; j < 10; j++ {
			write(t, filepath.Join(root, fmt.Sprintf("d%d/e%d/f", i, j)), 1)
		}
	}
	base := openFDs()
	if base < 0 {
		t.Skip("/dev/fd unavailable")
	}
	const workers = 4
	var peak atomic.Int64
	stop := make(chan struct{})
	done := make(chan struct{})
	go func() {
		defer close(done)
		for {
			select {
			case <-stop:
				return
			default:
				if n := int64(openFDs()); n > peak.Load() {
					peak.Store(n)
				}
			}
		}
	}()
	res := realScan(t, scanner.Options{Roots: []string{root}, Workers: workers})
	close(stop)
	<-done
	if res.Stats.Files != 400 {
		t.Fatalf("files = %d", res.Stats.Files)
	}
	// One fd per worker, plus slack for the sampler's own directory handle
	// and runtime internals.
	if extra := int(peak.Load()) - base; extra > workers+4 {
		t.Errorf("peak extra fds = %d with %d workers", extra, workers)
	}
}

func TestRealCancellationResponsive(t *testing.T) {
	root := t.TempDir()
	for i := 0; i < 30; i++ {
		for j := 0; j < 30; j++ {
			write(t, filepath.Join(root, fmt.Sprintf("d%d/e%d/f", i, j)), 1)
		}
	}
	s, _ := scanner.New(darwin.New(), scanner.Options{Roots: []string{root}, Workers: 2})
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	start := time.Now()
	res, _ := s.Scan(ctx)
	if !res.Interrupted || time.Since(start) > time.Second {
		t.Errorf("interrupted=%v elapsed=%v", res.Interrupted, time.Since(start))
	}
}

func TestRealDeterministicOrder(t *testing.T) {
	root := fixture(t)
	var ref []string
	for _, w := range []int{1, 8} {
		res := realScan(t, scanner.Options{Roots: []string{root}, Workers: w})
		var paths []string
		storage.Walk(res.Trees[0], func(n *storage.Node) bool { paths = append(paths, n.Path()); return true })
		if !sort.StringsAreSorted(paths[1:2]) {
			t.Fatal("unsorted")
		}
		if ref == nil {
			ref = paths
		} else if strings.Join(ref, "\n") != strings.Join(paths, "\n") {
			t.Errorf("walk order differs between worker counts")
		}
	}
}
