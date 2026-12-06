package scanner_test

import (
	"context"
	"fmt"
	"testing"

	"github.com/ziflex/sweep/internal/platform/platformtest"
	"github.com/ziflex/sweep/internal/scanner"
)

// memTree builds a synthetic tree: fanout^depth directories with files each.
func memTree(fanout, depth, files int) (*platformtest.MemFS, int) {
	m := platformtest.New()
	count := 0
	var rec func(dir string, d int)
	rec = func(dir string, d int) {
		for f := 0; f < files; f++ {
			m.AddFile(fmt.Sprintf("%s/f%d", dir, f), 1000, 4096)
			count++
		}
		if d == 0 {
			return
		}
		for i := 0; i < fanout; i++ {
			count++
			rec(fmt.Sprintf("%s/d%d", dir, i), d-1)
		}
	}
	rec("/r", depth)
	return m, count
}

// BenchmarkEngine measures the scanner and aggregation without filesystem
// cost, using the in-memory provider (differences between worker counts here
// reflect lock contention only).
func BenchmarkEngine(b *testing.B) {
	m, entries := memTree(6, 4, 8)
	for _, w := range []int{1, 4, 16} {
		b.Run(fmt.Sprintf("workers=%d", w), func(b *testing.B) {
			s, _ := scanner.New(m, scanner.Options{Roots: []string{"/r"}, Workers: w})
			b.ReportAllocs()
			for i := 0; i < b.N; i++ {
				if _, err := s.Scan(context.Background()); err != nil {
					b.Fatal(err)
				}
			}
			b.ReportMetric(float64(entries)*float64(b.N)/b.Elapsed().Seconds(), "entries/s")
		})
	}
}

// BenchmarkOverlappingRoots shows that nested roots add no traversal cost.
func BenchmarkOverlappingRoots(b *testing.B) {
	m, _ := memTree(5, 4, 6)
	for name, roots := range map[string][]string{
		"single": {"/r"},
		"nested": {"/r", "/r/d0", "/r/d0/d1", "/r/d1/d2/d3"},
	} {
		b.Run(name, func(b *testing.B) {
			s, _ := scanner.New(m, scanner.Options{Roots: roots, Workers: 8})
			for i := 0; i < b.N; i++ {
				if _, err := s.Scan(context.Background()); err != nil {
					b.Fatal(err)
				}
			}
		})
	}
}
