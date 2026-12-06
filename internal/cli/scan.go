package cli

import (
	"context"
	"fmt"
	"io"
	"path/filepath"
	"strings"
	"unicode/utf8"

	"github.com/spf13/cobra"

	"github.com/ziflex/sweep/internal/platform"
	"github.com/ziflex/sweep/internal/report"
	"github.com/ziflex/sweep/internal/scanner"
	"github.com/ziflex/sweep/internal/storage"
	"github.com/ziflex/sweep/internal/targets"
)

type scanFlags struct {
	depth          int
	top            int
	minSize        string
	sort           string
	json           bool
	exclude        []string
	crossDevices   bool
	followSymlinks bool
	workers        int
	noProgress     bool
	noProbe        bool
}

// register adds the flags. scan and files share the traversal flags; only
// scan has the depth flag.
func (f *scanFlags) register(cmd *cobra.Command, withDepth bool) {
	fl := cmd.Flags()
	if withDepth {
		fl.IntVar(&f.depth, "depth", -1, "levels of subdirectories to show under each location (default 1 for paths, 0 for default targets)")
		fl.StringVar(&f.minSize, "min-size", "", "hide entries with allocated size below this (e.g. 100MB, 1.5GiB)")
		fl.IntVar(&f.top, "top", 20, "maximum entries shown per directory (0 = unlimited)")
	}
	fl.StringVar(&f.sort, "sort", "allocated", "sort by allocated or logical size")
	fl.BoolVar(&f.json, "json", false, "machine-readable JSON on stdout (schema: docs/json-output.md)")
	fl.StringArrayVar(&f.exclude, "exclude", nil, "exclude entries matching a glob (repeatable); patterns containing '/' match the full path")
	fl.BoolVar(&f.crossDevices, "cross-devices", false, "descend into other filesystems")
	fl.BoolVar(&f.followSymlinks, "follow-symlinks", false, "follow symbolic links to directories not already scanned")
	fl.IntVar(&f.workers, "workers", 0, "maximum concurrent directory reads (default min(2*CPUs, 16))")
	fl.BoolVar(&f.noProgress, "no-progress", false, "disable the progress line on stderr")
	fl.BoolVar(&f.noProbe, "no-probe", false, "do not query go/npm/brew for tool locations; use environment and defaults only")
}

func (f *scanFlags) validate() (report.SortKey, error) {
	if f.workers < 0 {
		return "", usagef("--workers must not be negative")
	}
	if f.top < 0 {
		return "", usagef("--top must not be negative")
	}
	switch f.sort {
	case "allocated", "":
		return report.SortAllocated, nil
	case "logical":
		return report.SortLogical, nil
	}
	return "", usagef("invalid --sort %q (use allocated or logical)", f.sort)
}

func (d Deps) expand(p string) string {
	if p == "~" {
		return d.Home
	}
	if strings.HasPrefix(p, "~/") {
		return filepath.Join(d.Home, p[2:])
	}
	return p
}

func (d Deps) targetEnv(noProbe bool) targets.Env {
	e := targets.Env{Home: d.Home, Getenv: d.Getenv}
	if !noProbe {
		e.Probe = d.Probe
	}
	return e
}

func (d Deps) meta(f *scanFlags) report.Meta {
	w := f.workers
	if w == 0 {
		w = scanner.DefaultWorkers()
	}
	return report.Meta{
		Version: d.Version.Version, Now: d.Now(),
		Params: report.ScanParams{CrossDevices: f.crossDevices, FollowSymlinks: f.followSymlinks, Exclude: f.exclude, Workers: w},
	}
}

func (d Deps) version() string {
	if d.Version.Version == "" {
		return "dev"
	}
	return d.Version.Version
}

// runScan implements `sweep` and `sweep scan`.
func runScan(cmd *cobra.Command, d Deps, f *scanFlags, args []string) error {
	sortKey, err := f.validate()
	if err != nil {
		return err
	}
	var minSize int64
	if f.minSize != "" {
		if minSize, err = report.ParseSize(f.minSize); err != nil {
			return usageError{err}
		}
	}
	explicit := len(args) > 0
	depth := f.depth
	if depth < 0 {
		depth = 1
		if !explicit {
			depth = 0
		}
	}

	var roots []string
	var labels []report.RootLabel
	var notPresent []string
	if explicit {
		for _, a := range args {
			roots = append(roots, d.expand(a))
		}
	} else {
		for _, t := range targets.Resolve(cmd.Context(), d.targetEnv(f.noProbe)) {
			if _, err := d.Provider.Lstat(t.Path); err != nil && platform.Classify(err) == platform.ErrVanished {
				notPresent = append(notPresent, t.ID)
				continue
			}
			roots = append(roots, t.Path)
			labels = append(labels, report.RootLabel{ID: t.ID, Name: t.Name, Category: string(t.Category), Notes: t.Notes})
		}
	}
	if len(roots) == 0 {
		return &exitError{ExitError, "nothing to scan: none of the default targets exist"}
	}

	res, err := d.runScanner(cmd.Context(), roots, f)
	if err != nil {
		return err
	}
	meta := d.meta(f)
	meta.Labels = labels
	meta.NotPresent = notPresent
	rep := report.BuildScan(res, report.Options{Depth: depth, Top: f.top, MinSize: minSize, Sort: sortKey}, meta)
	if err := d.emit(rep, f.json, func(w io.Writer) { rep.WriteText(w, report.TextOptions{Home: d.Home}) }); err != nil {
		return err
	}
	return d.finish(res, f.json, explicit)
}

// emit renders either JSON or text to stdout.
func (d Deps) emit(v any, asJSON bool, text func(io.Writer)) error {
	if asJSON {
		return writeJSON(d.Stdout, v)
	}
	text(d.Stdout)
	return nil
}

// finish prints stderr diagnostics (never on stdout, so JSON stays clean) and
// maps the outcome to an exit status.
func (d Deps) finish(res *storage.Result, asJSON, explicit bool) error {
	if asJSON && !res.Complete() && !res.Interrupted {
		fmt.Fprintf(d.Stderr, "sweep: scan incomplete: %d locations could not be read (see issues in the JSON output)\n", res.Stats.Unreadable)
	}
	if res.Interrupted {
		return &exitError{ExitInterrupted, "interrupted: results are partial"}
	}
	if explicit {
		var missing []string
		for _, r := range res.Roots {
			if r.Status == storage.RootMissing {
				missing = append(missing, r.Requested)
			}
		}
		if len(missing) > 0 {
			return &exitError{ExitError, "no such file or directory: " + strings.Join(missing, ", ")}
		}
	}
	return nil
}

func (d Deps) runScanner(ctx context.Context, roots []string, f *scanFlags) (*storage.Result, error) {
	excl := make([]string, len(f.exclude))
	for i, e := range f.exclude {
		excl[i] = d.expand(e)
	}
	opts := scanner.Options{
		Roots: roots, Exclude: excl, CrossDevices: f.crossDevices, FollowSymlinks: f.followSymlinks, Workers: f.workers,
	}
	var pr *progressPrinter
	if !f.noProgress && d.IsTerminal != nil && d.IsTerminal(d.Stderr) {
		pr = &progressPrinter{w: d.Stderr, home: d.Home, width: terminalWidth(d.Getenv)}
		opts.OnProgress = pr.update
	}
	s, err := scanner.New(d.Provider, opts)
	if err != nil {
		return nil, usageError{err}
	}
	res, err := s.Scan(ctx)
	if pr != nil {
		pr.clear()
	}
	return res, err
}

// progressPrinter draws a single self-overwriting status line on stderr.
type progressPrinter struct {
	w     io.Writer
	home  string
	width int
	drawn bool
}

func terminalWidth(getenv func(string) string) int {
	var n int
	if _, err := fmt.Sscanf(getenv("COLUMNS"), "%d", &n); err == nil && n >= 40 {
		return n
	}
	return 100
}

func (p *progressPrinter) update(s scanner.Progress) {
	if s.Done {
		return
	}
	dir := s.CurrentDir
	if p.home != "" && strings.HasPrefix(dir, p.home) {
		dir = "~" + dir[len(p.home):]
	}
	line := fmt.Sprintf("Scanning... %s entries, %s, %.0fs  %s",
		report.FormatCount(s.Entries), report.FormatSize(s.Allocated), s.Elapsed.Seconds(), dir)
	if len(s.Stalled) > 0 {
		sp := s.Stalled[0].Path
		if p.home != "" && strings.HasPrefix(sp, p.home) {
			sp = "~" + sp[len(p.home):]
		}
		line = fmt.Sprintf("Waiting %.0fs on %s (is macOS asking for permission, or is a network/cloud volume slow? Ctrl+C to stop)",
			s.Stalled[0].For.Seconds(), sp)
	}
	line = strings.Map(func(r rune) rune {
		if r < 0x20 || r == 0x7f {
			return '?'
		}
		return r
	}, line)
	if utf8.RuneCountInString(line) > p.width-1 {
		r := []rune(line)
		line = string(r[:p.width-2]) + "…"
	}
	fmt.Fprintf(p.w, "\r\x1b[K%s", line)
	p.drawn = true
}

func (p *progressPrinter) clear() {
	if p.drawn {
		fmt.Fprint(p.w, "\r\x1b[K")
	}
}
