// Package cli wires the Cobra commands to the scanner, the target registry and
// the report layer. It contains no business logic of its own: commands scan,
// build a report view model and render it, so a future TUI can reuse the same
// pieces.
package cli

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"runtime"
	"runtime/debug"
	"strings"
	"time"

	"github.com/spf13/cobra"

	"github.com/ziflex/sweep/internal/platform"
	"github.com/ziflex/sweep/internal/targets"
)

// Version describes the build; filled by -ldflags in main.
type Version struct {
	Version string
	Commit  string
	Date    string
}

// Deps are the injectable environment of the CLI.
type Deps struct {
	Provider platform.Provider
	Stdout   io.Writer
	Stderr   io.Writer
	Getenv   func(string) string
	Home     string
	Version  Version
	Now      func() time.Time
	// Probe queries tools for authoritative locations (go env, npm, brew).
	Probe func(ctx context.Context, name string, args ...string) (string, error)
	// IsTerminal reports whether w is an interactive terminal.
	IsTerminal func(w io.Writer) bool
}

// DefaultDeps returns dependencies bound to the real process environment.
func DefaultDeps(p platform.Provider, v Version) Deps {
	home, _ := os.UserHomeDir()
	return Deps{
		Provider: p, Stdout: os.Stdout, Stderr: os.Stderr, Getenv: os.Getenv, Home: home,
		Version: v, Now: time.Now, Probe: targets.ExecProbe, IsTerminal: isTerminal,
	}
}

func isTerminal(w io.Writer) bool {
	f, ok := w.(*os.File)
	if !ok {
		return false
	}
	fi, err := f.Stat()
	return err == nil && fi.Mode()&os.ModeCharDevice != 0
}

// Exit codes.
const (
	ExitOK          = 0
	ExitError       = 1
	ExitUsage       = 2
	ExitInterrupted = 130
)

type exitError struct {
	code int
	msg  string
}

func (e *exitError) Error() string { return e.msg }

type usageError struct{ error }

func usagef(format string, a ...any) error { return usageError{fmt.Errorf(format, a...)} }

// Execute runs the CLI and returns the process exit code.
func Execute(ctx context.Context, d Deps, args []string) int {
	cmd := NewRoot(d)
	cmd.SetArgs(args)
	cmd.SetOut(d.Stdout)
	cmd.SetErr(d.Stderr)
	err := cmd.ExecuteContext(ctx)
	if err == nil {
		return ExitOK
	}
	var ee *exitError
	var ue usageError
	switch {
	case errors.As(err, &ee):
		if ee.msg != "" {
			fmt.Fprintln(d.Stderr, "sweep:", ee.msg)
		}
		return ee.code
	case errors.As(err, &ue):
		fmt.Fprintln(d.Stderr, "sweep:", err)
		fmt.Fprintln(d.Stderr, "Run 'sweep --help' for usage.")
		return ExitUsage
	case strings.HasPrefix(err.Error(), "unknown command"):
		fmt.Fprintln(d.Stderr, "sweep:", err)
		return ExitUsage
	default:
		fmt.Fprintln(d.Stderr, "sweep:", err)
		return ExitError
	}
}

// NewRoot builds the command tree.
func NewRoot(d Deps) *cobra.Command {
	sf := &scanFlags{}
	root := &cobra.Command{
		Use:   "sweep",
		Short: "Read-only storage analysis for developer machines",
		Long: `sweep measures where storage goes on macOS. It never modifies or deletes anything.

Without arguments it scans the well-known default targets (caches, logs,
package managers, Xcode, AI tool data, ...). 'sweep scan PATH...' scans
directories you name.`,
		SilenceUsage:  true,
		SilenceErrors: true,
		Args:          cobra.NoArgs,
		RunE: func(cmd *cobra.Command, args []string) error {
			return runScan(cmd, d, sf, nil)
		},
	}
	root.SetFlagErrorFunc(func(_ *cobra.Command, err error) error { return usageError{err} })
	sf.register(root, true)

	scanCmd := &cobra.Command{
		Use:   "scan [paths...]",
		Short: "Scan default targets or the given directories",
		Example: `  sweep scan
  sweep scan ~/Developer ~/.cache
  sweep scan ~/Library/Caches --depth 3 --top 30
  sweep scan --min-size 100MB --json`,
		SilenceUsage: true, SilenceErrors: true,
	}
	// scan has its own flag set so the two commands never share state.
	scf := &scanFlags{}
	scanCmd.RunE = func(cmd *cobra.Command, args []string) error { return runScan(cmd, d, scf, args) }
	scf.register(scanCmd, true)
	scanCmd.SetFlagErrorFunc(func(_ *cobra.Command, err error) error { return usageError{err} })

	root.AddCommand(scanCmd, newFilesCmd(d), newTargetsCmd(d), newDiskCmd(d), newVersionCmd(d))
	return root
}

func writeJSON(w io.Writer, v any) error {
	enc := json.NewEncoder(w)
	enc.SetIndent("", "  ")
	enc.SetEscapeHTML(false)
	return enc.Encode(v)
}

func newVersionCmd(d Deps) *cobra.Command {
	return &cobra.Command{
		Use:          "version",
		Short:        "Print version information",
		Args:         cobra.NoArgs,
		SilenceUsage: true, SilenceErrors: true,
		RunE: func(cmd *cobra.Command, _ []string) error {
			v := d.Version
			if v.Version == "" || v.Version == "dev" {
				if bi, ok := debug.ReadBuildInfo(); ok {
					if bi.Main.Version != "" && bi.Main.Version != "(devel)" {
						v.Version = bi.Main.Version
					}
					for _, s := range bi.Settings {
						switch s.Key {
						case "vcs.revision":
							if v.Commit == "" {
								v.Commit = s.Value
							}
						case "vcs.time":
							if v.Date == "" {
								v.Date = s.Value
							}
						}
					}
				}
			}
			if v.Version == "" {
				v.Version = "dev"
			}
			fmt.Fprintf(d.Stdout, "sweep %s", v.Version)
			if v.Commit != "" {
				c := v.Commit
				if len(c) > 12 {
					c = c[:12]
				}
				fmt.Fprintf(d.Stdout, " (commit %s", c)
				if v.Date != "" {
					fmt.Fprintf(d.Stdout, ", %s", v.Date)
				}
				fmt.Fprint(d.Stdout, ")")
			}
			fmt.Fprintf(d.Stdout, " %s %s/%s\n", runtime.Version(), runtime.GOOS, runtime.GOARCH)
			return nil
		},
	}
}
