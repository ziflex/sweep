package report_test

import (
	"bytes"
	"context"
	"encoding/base64"
	"encoding/json"
	"flag"
	"os"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/ziflex/sweep/internal/platform/platformtest"
	"github.com/ziflex/sweep/internal/report"
	"github.com/ziflex/sweep/internal/scanner"
	"github.com/ziflex/sweep/internal/storage"
)

var update = flag.Bool("update", false, "rewrite golden files")

func TestFormatSize(t *testing.T) {
	cases := map[int64]string{
		0: "0 B", 999: "999 B", 1000: "1.0 KB", 1500: "1.5 KB", 999_949: "999.9 KB", 999_950: "1.0 MB",
		1_000_000: "1.0 MB", 1_234_567_890: "1.2 GB", 5_000_000_000_000: "5.0 TB", -2000: "-2.0 KB",
	}
	for in, want := range cases {
		if got := report.FormatSize(in); got != want {
			t.Errorf("FormatSize(%d) = %q, want %q", in, got, want)
		}
	}
}

func TestParseSize(t *testing.T) {
	ok := map[string]int64{
		"0": 0, "500": 500, "100MB": 100_000_000, "100 mb": 100_000_000, "1.5GB": 1_500_000_000, "2g": 2_000_000_000,
		"64MiB": 64 << 20, "1KiB": 1024, "1k": 1000, "500B": 500, " 10 TB ": 10_000_000_000_000, ".5MB": 500_000,
	}
	for in, want := range ok {
		got, err := report.ParseSize(in)
		if err != nil || got != want {
			t.Errorf("ParseSize(%q) = %d, %v; want %d", in, got, err, want)
		}
	}
	for _, bad := range []string{"", "MB", "-5MB", "10XB", "1.2.3MB", "99999999999999999999PB", "ten"} {
		if _, err := report.ParseSize(bad); err == nil {
			t.Errorf("ParseSize(%q) succeeded", bad)
		}
	}
}

func TestFormatCount(t *testing.T) {
	for in, want := range map[int64]string{0: "0", 999: "999", 1000: "1,000", 1234567: "1,234,567", -1234: "-1,234"} {
		if got := report.FormatCount(in); got != want {
			t.Errorf("FormatCount(%d) = %q, want %q", in, got, want)
		}
	}
}

var fixedNow = time.Date(2026, 12, 6, 10, 0, 0, 0, time.UTC)

func meta() report.Meta {
	return report.Meta{Version: "test", Now: fixedNow, Params: report.ScanParams{Workers: 4}}
}

func scanFS(t *testing.T, m *platformtest.MemFS, roots ...string) *storage.Result {
	t.Helper()
	s, err := scanner.New(m, scanner.Options{Roots: roots, Workers: 4})
	if err != nil {
		t.Fatal(err)
	}
	res, _ := s.Scan(context.Background())
	res.Started = fixedNow
	res.Duration = 1500 * time.Millisecond
	return res
}

func fixture() *platformtest.MemFS {
	m := platformtest.New()
	m.AddFile("/data/big.bin", 5_000_000, 5_001_000)
	m.AddFile("/data/a/mid.bin", 2_000_000, 2_001_000)
	m.AddFile("/data/a/deep/small.txt", 10, 4096)
	m.AddFile("/data/b/tie1", 1000, 4096)
	m.AddFile("/data/b/tie2", 1000, 4096)
	m.AddFile("/data/ünï cödé/日本語 file.txt", 7, 4096)
	m.AddFile("/data/secret/f", 1, 4096)
	m.FailList("/data/secret", syscall.EPERM)
	m.AddFile("/data/h1", 100, 8192)
	m.Link("/data/h1", "/data/a/h2")
	return m
}

func TestDepthTopMinSizeAreViewOnly(t *testing.T) {
	res := scanFS(t, fixture(), "/data")
	full := res.Stats

	r0 := report.BuildScan(res, report.Options{Depth: 0}, meta())
	if len(r0.Roots[0].Entry.Children) != 0 {
		t.Error("depth 0 must list no children")
	}
	r1 := report.BuildScan(res, report.Options{Depth: 1, Top: 2}, meta())
	e := r1.Roots[0].Entry
	if len(e.Children) != 2 || e.ChildrenOmitted != 4 {
		t.Errorf("children=%d omitted=%d", len(e.Children), e.ChildrenOmitted)
	}
	if e.Children[0].Name != "big.bin" || e.Children[1].Name != "a" {
		t.Errorf("order: %s, %s", e.Children[0].Name, e.Children[1].Name)
	}
	r3 := report.BuildScan(res, report.Options{Depth: 3}, meta())
	if got := r3.Roots[0].Entry.Children[1].Children; len(got) == 0 {
		t.Error("depth 3 should expose nested entries")
	}
	// Totals are those of the scan, whatever the view hides.
	for _, r := range []*report.ScanReport{r0, r1, r3} {
		if r.Totals.AllocatedBytes != full.Allocated || r.Totals.Files != full.Files {
			t.Errorf("presentation changed totals: %+v", r.Totals)
		}
	}
	// --min-size hides small entries but never hides uncertain ones.
	rm := report.BuildScan(res, report.Options{Depth: 1, MinSize: 1_000_000}, meta())
	names := []string{}
	for _, c := range rm.Roots[0].Entry.Children {
		names = append(names, c.Name)
	}
	if strings.Join(names, ",") != "big.bin,a,secret" {
		t.Errorf("min-size children = %v (unreadable dir must stay visible)", names)
	}
}

func TestSortingDeterministic(t *testing.T) {
	res := scanFS(t, fixture(), "/data")
	names := func(o report.Options) string {
		var out []string
		for _, c := range report.BuildScan(res, o, meta()).Roots[0].Entry.Children {
			out = append(out, c.Name)
		}
		return strings.Join(out, ",")
	}
	for i := 0; i < 5; i++ {
		if got := names(report.Options{Depth: 1}); got != "big.bin,a,b,h1,ünï cödé,secret" {
			t.Fatalf("allocated sort: %s", got)
		}
	}
	// Logical sort: h1 (100) vs tie dirs; ties broken by allocated then name.
	if got := names(report.Options{Depth: 1, Sort: report.SortLogical}); got != "big.bin,a,b,h1,ünï cödé,secret" {
		t.Errorf("logical sort: %s", got)
	}
}

func TestIncompleteIsExplicit(t *testing.T) {
	res := scanFS(t, fixture(), "/data")
	r := report.BuildScan(res, report.Options{Depth: 1}, meta())
	if r.Scan.Complete || !r.Totals.LowerBound || r.Totals.Unreadable != 1 {
		t.Errorf("%+v %+v", r.Scan, r.Totals)
	}
	var secret *report.Entry
	for _, c := range r.Roots[0].Entry.Children {
		if c.Name == "secret" {
			secret = c
		}
	}
	if secret == nil || secret.State != "unreadable" || secret.Complete {
		t.Errorf("secret = %+v", secret)
	}
	if r.Issues.Total != 1 || r.Issues.ByClass["operation_not_permitted"] != 1 {
		t.Errorf("issues = %+v", r.Issues)
	}
	var buf bytes.Buffer
	r.WriteText(&buf, report.TextOptions{})
	out := buf.String()
	for _, want := range []string{"INCOMPLETE", "[unreadable]", "≥", "Full Disk Access", "TOTAL"} {
		if !strings.Contains(out, want) {
			t.Errorf("text output lacks %q:\n%s", want, out)
		}
	}
}

func TestMissingRootRendering(t *testing.T) {
	res := scanFS(t, fixture(), "/nope", "/data")
	r := report.BuildScan(res, report.Options{Depth: 0}, meta())
	if r.Roots[0].Status != "missing" || r.Roots[0].Entry != nil || r.Roots[0].Error == nil {
		t.Errorf("%+v", r.Roots[0])
	}
	var buf bytes.Buffer
	r.WriteText(&buf, report.TextOptions{})
	if !strings.Contains(buf.String(), "[missing]") {
		t.Error(buf.String())
	}
}

func TestOverlapAndHardLinkTotals(t *testing.T) {
	res := scanFS(t, fixture(), "/data", "/data/a")
	r := report.BuildScan(res, report.Options{Depth: 0}, meta())
	if r.Roots[1].Status != "covered" {
		t.Errorf("status = %s", r.Roots[1].Status)
	}
	single := report.BuildScan(scanFS(t, fixture(), "/data"), report.Options{}, meta())
	if r.Totals != single.Totals {
		t.Errorf("overlap inflated totals:\n%+v\n%+v", r.Totals, single.Totals)
	}
	if r.Totals.UniqueBytes >= r.Totals.AllocatedBytes {
		t.Error("hard link not deduplicated in unique bytes")
	}
	var buf bytes.Buffer
	r.WriteText(&buf, report.TextOptions{})
	if !strings.Contains(buf.String(), "inside another requested location") || !strings.Contains(buf.String(), "unique") {
		t.Error(buf.String())
	}
}

func TestFilesReport(t *testing.T) {
	res := scanFS(t, fixture(), "/data")
	r := report.BuildFiles(res, report.Options{MinSize: 5000, Top: 2}, meta())
	if r.Matched.Count != 4 || len(r.Files) != 2 || r.Files[0].Path != "/data/big.bin" || r.Files[1].Path != "/data/a/mid.bin" {
		t.Errorf("%+v", r)
	}
	all := report.BuildFiles(res, report.Options{MinSize: 5000}, meta())
	if all.Files[3].Path != "/data/h1" || !all.Files[3].DuplicateLink || all.Files[3].Nlink != 2 || all.Files[2].DuplicateLink {
		// a/h2 comes first in sorted traversal order and owns the bytes.
		t.Errorf("%+v", all.Files)
	}
	var buf bytes.Buffer
	all.WriteText(&buf, report.TextOptions{})
	if !strings.Contains(buf.String(), "hard link") {
		t.Error(buf.String())
	}
}

func TestInvalidUTF8PathsAndEscapedNames(t *testing.T) {
	m := platformtest.New()
	bad := "bad\xff\xfename"
	m.AddFile("/r/"+bad, 1, 4096)
	m.AddFile("/r/line\nbreak\x1b[31m", 1, 4096)
	res := scanFS(t, m, "/r")
	r := report.BuildScan(res, report.Options{Depth: 1}, meta())
	var found bool
	for _, c := range r.Roots[0].Entry.Children {
		if c.PathB64 != "" {
			raw, _ := base64.StdEncoding.DecodeString(c.PathB64)
			found = string(raw) == "/r/"+bad
		}
	}
	if !found {
		t.Error("invalid UTF-8 path not carried as path_b64")
	}
	if _, err := json.Marshal(r); err != nil {
		t.Fatal(err)
	}
	var buf bytes.Buffer
	r.WriteText(&buf, report.TextOptions{})
	out := buf.String()
	if strings.Contains(out, "\x1b[31m") || strings.Contains(out, "line\nbreak") {
		t.Errorf("control characters leaked to the terminal: %q", out)
	}
}

func TestUnicodeAndWhitespaceText(t *testing.T) {
	res := scanFS(t, fixture(), "/data")
	r := report.BuildScan(res, report.Options{Depth: 2}, meta())
	var buf bytes.Buffer
	r.WriteText(&buf, report.TextOptions{})
	if !strings.Contains(buf.String(), "日本語 file.txt") || !strings.Contains(buf.String(), "ünï cödé") {
		t.Error(buf.String())
	}
}

func TestHomeAbbreviation(t *testing.T) {
	m := platformtest.New()
	m.AddFile("/home/u/.cache/x", 1, 4096)
	r := report.BuildScan(scanFS(t, m, "/home/u/.cache"), report.Options{Depth: 0}, meta())
	var buf bytes.Buffer
	r.WriteText(&buf, report.TextOptions{Home: "/home/u"})
	if !strings.Contains(buf.String(), "~/.cache") {
		t.Error(buf.String())
	}
}

func golden(t *testing.T, name string, v any) {
	t.Helper()
	var buf bytes.Buffer
	enc := json.NewEncoder(&buf)
	enc.SetIndent("", "  ")
	enc.SetEscapeHTML(false)
	if err := enc.Encode(v); err != nil {
		t.Fatal(err)
	}
	path := "testdata/" + name
	if *update {
		if err := os.WriteFile(path, buf.Bytes(), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	want, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(buf.Bytes(), want) {
		t.Errorf("%s differs from golden (run: go test ./internal/report -update)\n--- got ---\n%s", name, buf.String())
	}
}

func TestScanJSONGolden(t *testing.T) {
	res := scanFS(t, fixture(), "/data", "/missing")
	r := report.BuildScan(res, report.Options{Depth: 2, Top: 4}, meta())
	golden(t, "scan.golden.json", r)
}

func TestFilesJSONGolden(t *testing.T) {
	res := scanFS(t, fixture(), "/data")
	golden(t, "files.golden.json", report.BuildFiles(res, report.Options{MinSize: 5000, Top: 3}, meta()))
}

func TestJSONSchemaShape(t *testing.T) {
	res := scanFS(t, fixture(), "/data")
	b, _ := json.Marshal(report.BuildScan(res, report.Options{Depth: 1}, meta()))
	var doc map[string]any
	if err := json.Unmarshal(b, &doc); err != nil {
		t.Fatal(err)
	}
	if doc["schema_version"] != float64(1) || doc["kind"] != "scan" {
		t.Errorf("%v %v", doc["schema_version"], doc["kind"])
	}
	for _, k := range []string{"tool", "generated_at", "scan", "presentation", "totals", "roots", "issues"} {
		if _, ok := doc[k]; !ok {
			t.Errorf("missing top-level key %q", k)
		}
	}
}
