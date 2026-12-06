package storage

import (
	"testing"

	"github.com/ziflex/sweep/internal/platform"
)

func file(parent *Node, name string, size, alloc int64, ino uint64, nlink uint32) *Node {
	n := NewNode(name, parent, platform.Meta{Kind: KindFile, Size: size, Allocated: alloc, Dev: 1, Ino: ino, Nlink: nlink})
	parent.Children = append(parent.Children, n)
	return n
}

func dir(parent *Node, name string, ino uint64) *Node {
	n := NewNode(name, parent, platform.Meta{Kind: KindDir, Dev: 1, Ino: ino, Nlink: 2})
	if parent != nil {
		parent.Children = append(parent.Children, n)
	}
	return n
}

func TestPathAndFind(t *testing.T) {
	root := dir(nil, "/", 1)
	usr := dir(root, "Usr", 2)
	file(usr, "x", 1, 1, 3, 1)
	root.SortChildren()
	x := Find(root, []string{"usr", "X"}) // case-insensitive fallback
	if x == nil || x.Path() != "/Usr/x" {
		t.Fatalf("%v", x)
	}
	if Find(root, []string{"nope"}) != nil {
		t.Error("found a missing node")
	}
	if root.Child("Usr") != usr || root.Child("usr") != nil {
		t.Error("Child must be exact")
	}
}

func TestFinalizeAttributionAndSkips(t *testing.T) {
	root := dir(nil, "/r", 1)
	a := dir(root, "a", 2)
	b := dir(root, "b", 3)
	file(a, "f", 10, 4096, 10, 2)
	file(b, "g", 10, 4096, 10, 2)
	ex := dir(root, "c", 4)
	ex.State = StateExcluded
	ex.Allocated = 999
	root.SortChildren()
	a.SortChildren()
	b.SortChildren()

	total := Finalize([]*Node{root})
	if total.Allocated != 8192 || total.Unique != 4096 {
		t.Errorf("%+v", total)
	}
	if total.Skipped != 1 || total.Dirs != 2 || total.Files != 2 || !total.Complete() {
		t.Errorf("%+v", total)
	}
	if a.Subtree().Unique != 4096 || b.Subtree().Unique != 0 {
		t.Errorf("a=%d b=%d", a.Subtree().Unique, b.Subtree().Unique)
	}
	if !a.Child("f").Counted() || b.Child("g").Counted() {
		t.Error("counted flags")
	}
	if got := root.Subtree(); got != total {
		t.Errorf("root subtree %+v != total %+v", got, total)
	}
	// Leaf nodes have a derived subtree.
	if s := a.Child("f").Subtree(); s.Allocated != 4096 || s.Unique != 4096 {
		t.Errorf("%+v", s)
	}
}

func TestStatsCompleteness(t *testing.T) {
	root := dir(nil, "/r", 1)
	bad := dir(root, "bad", 2)
	bad.State = StateUnreadable
	bad.AddIssue(Issue{Op: "readdir", Message: "denied"})
	file(root, "f", 1, 1, 5, 1).AddIssue(Issue{Warning: true})
	root.SortChildren()
	s := Finalize([]*Node{root})
	if s.Complete() || s.Unreadable != 1 || s.Errors != 1 || s.Warnings != 1 {
		t.Errorf("%+v", s)
	}
	res := &Result{Stats: s}
	if res.Complete() {
		t.Error("result must be incomplete")
	}
	if len(Issues([]*Node{root})) != 2 {
		t.Error("issue listing")
	}
}

func TestFiles(t *testing.T) {
	root := dir(nil, "/r", 1)
	file(root, "big", 1, 1000, 2, 1)
	file(root, "small", 1, 10, 3, 1)
	ex := dir(root, "x", 4)
	ex.State = StateExcluded
	root.SortChildren()
	got := Files([]*Node{root}, 100)
	if len(got) != 1 || got[0].Name != "big" {
		t.Errorf("%v", got)
	}
}
