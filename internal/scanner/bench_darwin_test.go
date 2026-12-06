package scanner_test

import (
	"fmt"
	"os"
	"path/filepath"
	"sync"
	"testing"

	"github.com/ziflex/sweep/internal/platform/darwin"
	"github.com/ziflex/sweep/internal/scanner"
)

var (
	fixtureOnce sync.Once
	fixtureDir  string
	fixtureN    int
)

// realFixture creates (once) a synthetic tree on disk: 8^4 leaf directories
// with 10 small files each, about 50k entries.
func realFixture(b *testing.B) (string, int) {
	fixtureOnce.Do(func() {
		dir, err := os.MkdirTemp("", "sweep-bench-*")
		if err != nil {
			b.Fatal(err)
		}
		fixtureDir = dir
		var rec func(p string, d int)
		rec = func(p string, d int) {
			for f := 0; f < 10; f++ {
				if err := os.WriteFile(filepath.Join(p, fmt.Sprintf("f%d", f)), []byte("x"), 0o644); err != nil {
					b.Fatal(err)
				}
				fixtureN++
			}
			if d == 0 {
				return
			}
			for i := 0; i < 8; i++ {
				sub := filepath.Join(p, fmt.Sprintf("d%d", i))
				if err := os.Mkdir(sub, 0o755); err != nil {
					b.Fatal(err)
				}
				fixtureN++
				rec(sub, d-1)
			}
		}
		rec(dir, 4)
	})
	return fixtureDir, fixtureN
}

// BenchmarkRealScan compares sequential and bounded-concurrent traversal of a
// real directory tree (warm cache).
func BenchmarkRealScan(b *testing.B) {
	dir, entries := realFixture(b)
	for _, w := range []int{1, 2, 4, 8, 16} {
		b.Run(fmt.Sprintf("workers=%d", w), func(b *testing.B) {
			s, _ := scanner.New(darwin.New(), scanner.Options{Roots: []string{dir}, Workers: w})
			b.ReportAllocs()
			for i := 0; i < b.N; i++ {
				res, err := s.Scan(b.Context())
				if err != nil || !res.Complete() {
					b.Fatal(err)
				}
			}
			b.ReportMetric(float64(entries)*float64(b.N)/b.Elapsed().Seconds(), "entries/s")
		})
	}
}

func TestMain(m *testing.M) {
	code := m.Run()
	if fixtureDir != "" {
		_ = os.RemoveAll(fixtureDir)
	}
	os.Exit(code)
}
