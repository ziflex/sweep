package cli_test

import (
	"bytes"
	"context"
	"encoding/json"
	"io"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/ziflex/sweep/internal/cli"
	"github.com/ziflex/sweep/internal/platform/platformtest"
)

type env struct {
	fs     *platformtest.MemFS
	out    bytes.Buffer
	errOut bytes.Buffer
	vars   map[string]string
}

func newEnv() *env {
	e := &env{fs: platformtest.New(), vars: map[string]string{}}
	e.fs.AddFile("/home/u/proj/big.bin", 3_000_000, 3_001_000)
	e.fs.AddFile("/home/u/proj/src/a.go", 100, 4096)
	e.fs.AddFile("/home/u/proj/ünï cödé/space name.txt", 7, 4096)
	e.fs.AddFile("/home/u/.cache/x", 10, 4096)
	e.fs.AddFile("/home/u/Library/Caches/c", 10, 4096)
	e.fs.AddFile("/home/u/Library/Caches/Homebrew/h", 10, 4096)
	e.fs.AddFile("/home/u/Library/Messages/m", 10, 4096)
	e.fs.FailList("/home/u/Library/Messages", syscall.EPERM)
	return e
}

func (e *env) run(ctx context.Context, args ...string) int {
	e.out.Reset()
	e.errOut.Reset()
	d := cli.Deps{
		Provider: e.fs, Stdout: &e.out, Stderr: &e.errOut,
		Getenv: func(k string) string { return e.vars[k] }, Home: "/home/u",
		Version: cli.Version{Version: "1.2.3", Commit: "abcdef1234567890"},
		Now:     func() time.Time { return time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC) },
		Probe:   nil, IsTerminal: func(io.Writer) bool { return false },
	}
	return cli.Execute(ctx, d, args)
}

func TestScanPathsJSONIsPure(t *testing.T) {
	e := newEnv()
	code := e.run(context.Background(), "scan", "/home/u/proj", "/home/u/Library/Messages", "--json", "--depth", "2")
	if code != 0 {
		t.Fatalf("exit %d: %s", code, e.errOut.String())
	}
	var doc struct {
		SchemaVersion int `json:"schema_version"`
		Kind          string
		Scan          struct{ Complete bool }
		Roots         []struct {
			Status string
			Entry  struct {
				Children []struct{ Name string }
			}
		}
	}
	if err := json.Unmarshal(e.out.Bytes(), &doc); err != nil {
		t.Fatalf("stdout is not clean JSON: %v\n%s", err, e.out.String())
	}
	if doc.SchemaVersion != 1 || doc.Kind != "scan" || doc.Scan.Complete {
		t.Errorf("%+v", doc)
	}
	if !strings.Contains(e.errOut.String(), "scan incomplete") {
		t.Errorf("incomplete scans must be announced on stderr, got %q", e.errOut.String())
	}
	if strings.Contains(e.out.String(), "scan incomplete") {
		t.Error("diagnostics leaked into stdout")
	}
}

func TestScanTextSizesAndUnicode(t *testing.T) {
	e := newEnv()
	if code := e.run(context.Background(), "scan", "~/proj", "--depth", "2"); code != 0 {
		t.Fatalf("exit %d: %s", code, e.errOut.String())
	}
	out := e.out.String()
	for _, want := range []string{"~/proj", "big.bin", "3.0 MB", "ünï cödé", "space name.txt", "ALLOCATED", "complete"} {
		if !strings.Contains(out, want) {
			t.Errorf("output lacks %q:\n%s", want, out)
		}
	}
}

func TestDefaultTargets(t *testing.T) {
	e := newEnv()
	for _, args := range [][]string{{}, {"scan"}} {
		if code := e.run(context.Background(), args...); code != 0 {
			t.Fatalf("exit %d: %s", code, e.errOut.String())
		}
		out := e.out.String()
		for _, want := range []string{"macOS caches", "User caches", "XDG/Unix cache", "Messages", "[unreadable]", "not present", "overlapping locations counted once", "inside another requested location"} {
			if !strings.Contains(out, want) {
				t.Errorf("args %v: output lacks %q:\n%s", args, want, out)
			}
		}
	}
	// Homebrew cache lives inside the user cache: not double counted.
	e.run(context.Background(), "--json")
	var doc struct {
		Totals struct {
			Allocated int64 `json:"allocated_bytes"`
		}
		NotPresent []string `json:"targets_not_present"`
	}
	if err := json.Unmarshal(e.out.Bytes(), &doc); err != nil {
		t.Fatal(err)
	}
	if doc.Totals.Allocated != 4096*3 { // Caches/c, Homebrew/h, .cache/x (Messages unreadable)
		t.Errorf("allocated = %d", doc.Totals.Allocated)
	}
	if len(doc.NotPresent) < 20 {
		t.Errorf("not present = %d", len(doc.NotPresent))
	}
}

func TestNoDefaultTargetsExist(t *testing.T) {
	e := &env{fs: platformtest.New(), vars: map[string]string{}}
	if code := e.run(context.Background()); code != 1 || !strings.Contains(e.errOut.String(), "nothing to scan") {
		t.Errorf("exit=%d stderr=%q", code, e.errOut.String())
	}
}

func TestUsageErrors(t *testing.T) {
	e := newEnv()
	for _, args := range [][]string{
		{"scan", "--sort", "weird"}, {"scan", "--min-size", "lots"}, {"scan", "--nope"},
		{"files", "--min-size", "x"}, {"bogus"}, {"scan", "--top", "-1"}, {"scan", "--exclude", "["},
		{"version", "extra"}, {"targets", "--bogus"},
	} {
		if code := e.run(context.Background(), append(args, "/home/u/proj")[:len(args)]...); code != 2 {
			t.Errorf("%v: exit %d (stderr %q)", args, code, e.errOut.String())
		}
		if e.out.Len() != 0 {
			t.Errorf("%v wrote to stdout: %q", args, e.out.String())
		}
	}
}

func TestMissingExplicitPath(t *testing.T) {
	e := newEnv()
	code := e.run(context.Background(), "scan", "/home/u/proj", "/nope")
	if code != 1 || !strings.Contains(e.errOut.String(), "/nope") {
		t.Errorf("exit=%d stderr=%q", code, e.errOut.String())
	}
	if !strings.Contains(e.out.String(), "[missing]") {
		t.Error("report should still be printed")
	}
}

func TestInterruptedScanPrintsPartialReport(t *testing.T) {
	e := newEnv()
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	code := e.run(ctx, "scan", "/home/u/proj")
	if code != cli.ExitInterrupted {
		t.Errorf("exit = %d", code)
	}
	if !strings.Contains(e.out.String(), "INTERRUPTED") || !strings.Contains(e.out.String(), "[not scanned]") {
		t.Errorf("partial report missing:\n%s", e.out.String())
	}
	if !strings.Contains(e.errOut.String(), "interrupted") {
		t.Errorf("stderr = %q", e.errOut.String())
	}
}

func TestFilesCommand(t *testing.T) {
	e := newEnv()
	if code := e.run(context.Background(), "files", "/home/u", "--min-size", "1MB"); code != 0 {
		t.Fatalf("exit %d %s", code, e.errOut.String())
	}
	if !strings.Contains(e.out.String(), "~/proj/big.bin") || strings.Contains(e.out.String(), "a.go") {
		t.Error(e.out.String())
	}
	if code := e.run(context.Background(), "files", "--json"); code != 0 { // defaults to $HOME, 100MB
		t.Fatal(code)
	}
	var doc struct {
		Kind    string
		Matched struct{ Count int }
		Files   []any
	}
	if err := json.Unmarshal(e.out.Bytes(), &doc); err != nil || doc.Kind != "files" || doc.Matched.Count != 0 || doc.Files == nil {
		t.Errorf("%v %+v (files must be [] not null)", err, doc)
	}
}

func TestTargetsCommand(t *testing.T) {
	e := newEnv()
	if code := e.run(context.Background(), "targets"); code != 0 {
		t.Fatal(code)
	}
	for _, want := range []string{"macos.caches.user", "present", "missing", "Application data", "~/Library/Caches"} {
		if !strings.Contains(e.out.String(), want) {
			t.Errorf("lacks %q", want)
		}
	}
	e.run(context.Background(), "targets", "--json")
	var doc struct {
		Kind    string
		Targets []struct{ ID, Status, Source string }
	}
	if err := json.Unmarshal(e.out.Bytes(), &doc); err != nil || doc.Kind != "targets" || len(doc.Targets) < 30 {
		t.Fatalf("%v %d", err, len(doc.Targets))
	}
	status := map[string]string{}
	for _, x := range doc.Targets {
		status[x.ID] = x.Status
	}
	if status["macos.caches.user"] != "present" || status["jvm.maven"] != "missing" || status["personal.messages"] != "present" {
		t.Errorf("%v", status)
	}
}

func TestDiskCommand(t *testing.T) {
	e := newEnv()
	if code := e.run(context.Background(), "disk"); code != 0 || !strings.Contains(e.out.String(), "MOUNTED ON") || !strings.Contains(e.out.String(), "Purgeable") {
		t.Errorf("%d %s", code, e.out.String())
	}
	e.run(context.Background(), "disk", "--json")
	var doc struct {
		Kind    string
		Volumes []struct {
			Total int64 `json:"total_bytes"`
		}
	}
	if err := json.Unmarshal(e.out.Bytes(), &doc); err != nil || doc.Kind != "disk" || len(doc.Volumes) != 1 {
		t.Errorf("%v %+v", err, doc)
	}
}

func TestVersion(t *testing.T) {
	e := newEnv()
	if code := e.run(context.Background(), "version"); code != 0 {
		t.Fatal(code)
	}
	if !strings.HasPrefix(e.out.String(), "sweep 1.2.3 (commit abcdef123456") {
		t.Error(e.out.String())
	}
}

func TestExcludeAndCrossFlags(t *testing.T) {
	e := newEnv()
	e.fs.AddDir("/home/u/proj/mnt")
	e.fs.SetDev("/home/u/proj/mnt", 9)
	e.fs.AddFile("/home/u/proj/mnt/x", 1, 4096)
	e.run(context.Background(), "scan", "/home/u/proj", "--json", "--exclude", "src", "--depth", "3")
	var base struct {
		Totals struct{ Files int64 }
		Scan   struct {
			Exclude []string
		}
	}
	if err := json.Unmarshal(e.out.Bytes(), &base); err != nil {
		t.Fatal(err)
	}
	if base.Totals.Files != 2 || len(base.Scan.Exclude) != 1 { // big.bin + space name.txt
		t.Errorf("%+v", base)
	}
	e.run(context.Background(), "scan", "/home/u/proj", "--json", "--cross-devices", "--exclude", "src")
	_ = json.Unmarshal(e.out.Bytes(), &base)
	if base.Totals.Files != 3 {
		t.Errorf("cross-devices: %+v", base)
	}
}
