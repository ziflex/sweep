package report

import (
	"fmt"
	"io"
	"sort"
	"strconv"
	"strings"
	"time"
	"unicode"
	"unicode/utf8"
)

// TextOptions tune plain-text rendering.
type TextOptions struct {
	// Home, when set, is abbreviated to "~" in displayed paths.
	Home string
}

type textWriter struct {
	w    io.Writer
	home string
}

func (t textWriter) printf(format string, a ...any) { fmt.Fprintf(t.w, format, a...) }

// display makes a path or name safe and compact for a terminal: control
// characters are escaped (so a hostile file name cannot rewrite the screen)
// and the home directory is abbreviated.
func (t textWriter) display(s string) string {
	if t.home != "" && (s == t.home || strings.HasPrefix(s, t.home+"/")) {
		s = "~" + s[len(t.home):]
	}
	return safe(s)
}

func safe(s string) string {
	if utf8.ValidString(s) && strings.IndexFunc(s, func(r rune) bool { return !unicode.IsPrint(r) && r != ' ' }) < 0 {
		return s
	}
	return strconv.QuoteToGraphic(s)
}

func sizeCell(n int64, lowerBound bool) string {
	s := FormatSize(n)
	if lowerBound {
		return "≥ " + s
	}
	return s
}

func stateTag(state string) string {
	switch state {
	case "scanned", "":
		return ""
	case "unreadable":
		return "  [unreadable]"
	case "not_scanned":
		return "  [not scanned]"
	case "excluded":
		return "  [excluded]"
	case "other_filesystem":
		return "  [other filesystem]"
	case "already_visited":
		return "  [already visited]"
	}
	return "  [" + state + "]"
}

// WriteText renders a scan report for people.
func (r *ScanReport) WriteText(w io.Writer, o TextOptions) {
	t := textWriter{w, o.Home}
	status := "complete"
	if r.Scan.Interrupted {
		status = "INTERRUPTED - partial results"
	} else if !r.Scan.Complete {
		status = "INCOMPLETE - some locations could not be read"
	}
	t.printf("Scanned %s entries in %s (%s)\n\n", FormatCount(r.Totals.Files+r.Totals.Dirs+r.Totals.Symlinks+r.Totals.Others),
		(time.Duration(r.Scan.DurationMs) * time.Millisecond).Round(10*time.Millisecond), status)

	t.printf("%11s %11s %10s  %s\n", "ALLOCATED", "LOGICAL", "FILES", "LOCATION")
	lastCat := ""
	for _, root := range r.Roots {
		if root.Category != "" && root.Category != lastCat {
			t.printf("%s\n", root.Category)
			lastCat = root.Category
		}
		t.writeRoot(root)
	}
	if len(r.NotPresent) > 0 {
		t.printf("\n%d default targets not present on this machine (see `sweep targets`).\n", len(r.NotPresent))
	}

	lb := r.Totals.LowerBound
	t.printf("\n%11s %11s %10s  %s\n", sizeCell(r.Totals.AllocatedBytes, lb), sizeCell(r.Totals.LogicalBytes, lb),
		FormatCount(r.Totals.Files), "TOTAL (overlapping locations counted once)")
	if r.Totals.UniqueBytes != r.Totals.AllocatedBytes {
		t.printf("%11s %11s %10s  %s\n", sizeCell(r.Totals.UniqueBytes, lb), "", "", "of which unique (hard links counted once)")
	}
	t.writeIssues(r.Issues, r.Totals)
}

func (t textWriter) writeRoot(root Root) {
	label := root.Requested
	if root.Path != "" {
		label = root.Path
	}
	label = t.display(label)
	if root.Name != "" {
		label = root.Name + "  " + label
	}
	switch root.Status {
	case "missing":
		t.printf("%11s %11s %10s  %s  [missing]\n", "-", "-", "-", label)
		return
	case "inaccessible":
		t.printf("%11s %11s %10s  %s  [inaccessible: size unknown]\n", "?", "?", "?", label)
		return
	}
	suffix := ""
	switch root.Status {
	case "covered":
		suffix = "  [inside another requested location]"
	case "duplicate":
		suffix = "  [same as an earlier location]"
	}
	e := root.Entry
	t.printf("%11s %11s %10s  %s%s%s\n", sizeCell(e.AllocatedBytes, !e.Complete), sizeCell(e.LogicalBytes, !e.Complete),
		FormatCount(e.Files), label, stateTag(e.State), suffix)
	t.writeChildren(e, 1)
}

func (t textWriter) writeChildren(e *Entry, level int) {
	indent := strings.Repeat("  ", level)
	for _, c := range e.Children {
		files := ""
		if c.Kind == "dir" {
			files = FormatCount(c.Files)
		}
		t.printf("%11s %11s %10s  %s%s%s\n", sizeCell(c.AllocatedBytes, !c.Complete), sizeCell(c.LogicalBytes, !c.Complete),
			files, indent, safe(c.Name), stateTag(c.State))
		t.writeChildren(c, level+1)
	}
	if e.ChildrenOmitted > 0 {
		t.printf("%11s %11s %10s  %s... %d more (%s)\n", FormatSize(e.OmittedAllocatedBytes), "", "", indent,
			e.ChildrenOmitted, "hidden by --top / --min-size")
	}
}

func (t textWriter) writeIssues(is Issues, tot Totals) {
	if is.Total == 0 {
		return
	}
	hasHard := tot.Unreadable > 0 || tot.NotScanned > 0
	switch {
	case tot.NotScanned > 0:
		t.printf("\nPartial scan: %s directories were not reached. Figures marked ≥ are lower bounds.\n", FormatCount(tot.NotScanned))
	case hasHard:
		t.printf("\nIncomplete scan: %s locations could not be read. Figures marked ≥ are lower bounds, not zero.\n", FormatCount(tot.Unreadable))
	}
	classes := make([]string, 0, len(is.ByClass))
	for c := range is.ByClass {
		classes = append(classes, c)
	}
	sort.Strings(classes)
	for _, c := range classes {
		t.printf("  %5d  %s\n", is.ByClass[c], classHint(c))
	}
	shown := 0
	for _, it := range is.Items {
		if it.Warning || shown >= 5 {
			continue
		}
		t.printf("  e.g. %s: %s\n", t.display(it.Path), it.Message)
		shown++
	}
	if is.Truncated || is.Total > shown {
		t.printf("  (use --json for the full list)\n")
	}
}

func classHint(class string) string {
	switch class {
	case "operation_not_permitted":
		return "operation not permitted - usually macOS privacy protection; grant Full Disk Access to your terminal to include these"
	case "permission_denied":
		return "permission denied - owned by another user or restricted; sweep never requests elevated privileges"
	case "vanished":
		return "path does not exist (or disappeared during the scan)"
	case "warning":
		return "warnings (for example files that disappeared during the scan); these do not affect completeness"
	}
	return class
}

// WriteText renders a files report.
func (r *FilesReport) WriteText(w io.Writer, o TextOptions) {
	t := textWriter{w, o.Home}
	status := "complete"
	if r.Scan.Interrupted {
		status = "INTERRUPTED - partial results"
	} else if !r.Scan.Complete {
		status = "INCOMPLETE - some locations could not be read"
	}
	t.printf("%s files of at least %s allocated (%s total), scan %s\n\n", FormatCount(int64(r.Matched.Count)),
		FormatSize(r.Presentation.MinSizeBytes), FormatSize(r.Matched.AllocatedBytes), status)
	if len(r.Files) > 0 {
		t.printf("%11s %11s  %-10s  %s\n", "ALLOCATED", "LOGICAL", "MODIFIED", "PATH")
	}
	for _, f := range r.Files {
		mod := "-"
		if f.ModifiedAt != nil {
			mod = f.ModifiedAt.Local().Format("2006-01-02")
		}
		extra := ""
		if f.DuplicateLink {
			extra = "  [hard link, bytes counted at another path]"
		}
		t.printf("%11s %11s  %-10s  %s%s\n", FormatSize(f.AllocatedBytes), FormatSize(f.LogicalBytes), mod, t.display(f.Path), extra)
	}
	if r.Matched.Count > len(r.Files) {
		t.printf("... %d more (raise --top to see them)\n", r.Matched.Count-len(r.Files))
	}
	t.writeIssues(r.Issues, Totals{Unreadable: int64(r.Issues.ByClass["operation_not_permitted"] + r.Issues.ByClass["permission_denied"] + r.Issues.ByClass["error"])})
}

// WriteText renders a targets report.
func (r *TargetsReport) WriteText(w io.Writer, o TextOptions) {
	t := textWriter{w, o.Home}
	last := ""
	for _, x := range r.Targets {
		if x.Category != last {
			t.printf("%s\n", x.Category)
			last = x.Category
		}
		t.printf("  %-36s %-12s %-8s %s\n", x.ID, x.Status, x.Source, t.display(x.Path))
	}
	t.printf("\n'inaccessible' means macOS refused to answer (for example privacy protection): the location may exist.\n")
}

// WriteText renders a disk report.
func (r *DiskReport) WriteText(w io.Writer, o TextOptions) {
	t := textWriter{w, o.Home}
	t.printf("%11s %11s %11s %5s  %-8s %s\n", "SIZE", "USED", "AVAILABLE", "USE%", "TYPE", "MOUNTED ON")
	for _, v := range r.Volumes {
		t.printf("%11s %11s %11s %4.0f%%  %-8s %s\n", FormatSize(int64(v.TotalBytes)), FormatSize(int64(v.UsedBytes)),
			FormatSize(int64(v.AvailableBytes)), v.UsedPercent, v.FSType, t.display(v.MountPoint))
	}
	for _, n := range r.Notes {
		t.printf("\n%s", n)
	}
	t.printf("\n")
}
