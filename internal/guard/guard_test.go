// Package guard holds repository-wide invariants that are checked by tests.
package guard

import (
	"go/ast"
	"go/parser"
	"go/token"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// forbidden lists mutating calls. sweep's scanning code must never use them:
// the tool is strictly read-only in this release.
var forbidden = map[string]map[string]bool{
	"os": set("Remove", "RemoveAll", "Rename", "Mkdir", "MkdirAll", "MkdirTemp", "Create", "CreateTemp",
		"WriteFile", "Chmod", "Chown", "Lchown", "Chtimes", "Truncate", "Symlink", "Link", "OpenFile", "NewFile"),
	"syscall": set("Unlink", "Unlinkat", "Rmdir", "Rename", "Renameat", "Mkdir", "Mkdirat", "Chmod", "Fchmod",
		"Chown", "Fchown", "Lchown", "Truncate", "Ftruncate", "Symlink", "Link", "Write", "Pwrite", "Setxattr",
		"Utimes", "UtimesNano", "Creat", "Mknod", "Mkfifo", "Exchangedata", "Setattrlist"),
}

func set(names ...string) map[string]bool {
	m := make(map[string]bool, len(names))
	for _, n := range names {
		m[n] = true
	}
	return m
}

// guarded packages: everything that touches or models the inspected filesystem.
var guarded = []string{
	"../scanner", "../storage", "../platform", "../platform/darwin", "../targets", "../report",
}

func TestNoMutatingCalls(t *testing.T) {
	for _, dir := range guarded {
		entries, err := os.ReadDir(dir)
		if err != nil {
			t.Fatal(err)
		}
		for _, e := range entries {
			name := e.Name()
			if e.IsDir() || !strings.HasSuffix(name, ".go") || strings.HasSuffix(name, "_test.go") {
				continue
			}
			path := filepath.Join(dir, name)
			f, err := parser.ParseFile(token.NewFileSet(), path, nil, 0)
			if err != nil {
				t.Fatal(err)
			}
			imports := map[string]string{} // local name -> package path
			for _, imp := range f.Imports {
				p := strings.Trim(imp.Path.Value, `"`)
				local := filepath.Base(p)
				if imp.Name != nil {
					local = imp.Name.Name
				}
				imports[local] = p
			}
			ast.Inspect(f, func(n ast.Node) bool {
				sel, ok := n.(*ast.SelectorExpr)
				if !ok {
					return true
				}
				id, ok := sel.X.(*ast.Ident)
				if !ok {
					return true
				}
				if pkg, ok := imports[id.Name]; ok && forbidden[pkg][sel.Sel.Name] {
					t.Errorf("%s uses mutating call %s.%s", path, pkg, sel.Sel.Name)
				}
				return true
			})
		}
	}
}
