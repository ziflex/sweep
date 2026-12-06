package darwin

import (
	"context"
	"os"
	"path/filepath"
	"sort"
	"testing"

	"github.com/ziflex/sweep/internal/platform"
)

func TestLstatAndListDir(t *testing.T) {
	dir := t.TempDir()
	if err := os.WriteFile(filepath.Join(dir, "f"), make([]byte, 5000), 0o640); err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(filepath.Join(dir, "d"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink("f", filepath.Join(dir, "l")); err != nil {
		t.Fatal(err)
	}
	if err := os.Link(filepath.Join(dir, "f"), filepath.Join(dir, "f2")); err != nil {
		t.Fatal(err)
	}
	p := New()
	ents, err := p.ListDir(context.Background(), dir)
	if err != nil {
		t.Fatal(err)
	}
	sort.Slice(ents, func(i, j int) bool { return ents[i].Name < ents[j].Name })
	var names []string
	for _, e := range ents {
		names = append(names, e.Name)
		if e.Err != nil {
			t.Errorf("%s: %v", e.Name, e.Err)
		}
	}
	if len(names) != 4 || names[0] != "d" || names[1] != "f" || names[2] != "f2" || names[3] != "l" {
		t.Fatalf("names = %v", names)
	}
	d, f, f2, l := ents[0].Meta, ents[1].Meta, ents[2].Meta, ents[3].Meta
	if d.Kind != platform.KindDir || f.Kind != platform.KindFile || l.Kind != platform.KindSymlink {
		t.Errorf("kinds: %v %v %v", d.Kind, f.Kind, l.Kind)
	}
	if f.Size != 5000 || f.Allocated < 5000 || f.Allocated%512 != 0 {
		t.Errorf("sizes: %d / %d", f.Size, f.Allocated)
	}
	if f.Nlink != 2 || f.Ino != f2.Ino || f.Dev != f2.Dev {
		t.Errorf("hard link identity: %+v %+v", f, f2)
	}
	if f.ModTime == 0 || f.BirthTime == 0 || f.AccessTime == 0 || f.ChangeTime == 0 {
		t.Errorf("timestamps: %+v", f)
	}
	if l.Size != 1 { // lstat of a symlink reports the link, not its target
		t.Errorf("symlink size = %d", l.Size)
	}
	if st, err := p.Stat(filepath.Join(dir, "l")); err != nil || st.Kind != platform.KindFile {
		t.Errorf("Stat should follow: %+v %v", st, err)
	}
}

func TestListDirErrors(t *testing.T) {
	p := New()
	_, err := p.ListDir(context.Background(), filepath.Join(t.TempDir(), "missing"))
	if platform.Classify(err) != platform.ErrVanished {
		t.Errorf("missing: %v", err)
	}
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	if _, err := p.ListDir(ctx, t.TempDir()); err == nil {
		t.Error("cancelled context ignored")
	}
}

func TestCanonicalResolvesSymlinks(t *testing.T) {
	dir, _ := filepath.EvalSymlinks(t.TempDir())
	if err := os.Mkdir(filepath.Join(dir, "real"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink("real", filepath.Join(dir, "alias")); err != nil {
		t.Fatal(err)
	}
	got, err := New().Canonical(filepath.Join(dir, "alias"))
	if err != nil || got != filepath.Join(dir, "real") {
		t.Errorf("got %q, %v", got, err)
	}
}

func TestVolumes(t *testing.T) {
	p := New()
	v, err := p.Volume("/")
	if err != nil {
		t.Fatal(err)
	}
	if v.Total == 0 || v.Used > v.Total || v.Available > v.Total || v.FSType == "" || v.MountPoint != "/" {
		t.Errorf("%+v", v)
	}
	all, err := p.Volumes()
	if err != nil || len(all) == 0 {
		t.Fatalf("%v %d", err, len(all))
	}
}
