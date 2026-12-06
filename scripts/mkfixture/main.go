// Command mkfixture creates a synthetic directory tree for benchmarks:
// fanout^depth leaf directories, each level holding -files small files.
package main

import (
	"flag"
	"fmt"
	"log"
	"os"
	"path/filepath"
)

func main() {
	dir := flag.String("dir", "", "target directory (must not exist)")
	fanout := flag.Int("fanout", 8, "subdirectories per directory")
	depth := flag.Int("depth", 4, "levels of subdirectories")
	files := flag.Int("files", 10, "files per directory")
	flag.Parse()
	if *dir == "" {
		log.Fatal("-dir is required")
	}
	if _, err := os.Lstat(*dir); err == nil {
		log.Fatalf("%s already exists", *dir)
	}
	n := 0
	var rec func(p string, d int)
	rec = func(p string, d int) {
		if err := os.MkdirAll(p, 0o755); err != nil {
			log.Fatal(err)
		}
		n++
		for f := 0; f < *files; f++ {
			if err := os.WriteFile(filepath.Join(p, fmt.Sprintf("f%d", f)), []byte("sweep"), 0o644); err != nil {
				log.Fatal(err)
			}
			n++
		}
		if d == 0 {
			return
		}
		for i := 0; i < *fanout; i++ {
			rec(filepath.Join(p, fmt.Sprintf("d%d", i)), d-1)
		}
	}
	rec(*dir, *depth)
	fmt.Printf("%d entries created in %s\n", n, *dir)
}
