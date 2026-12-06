package cli

import (
	"io"

	"github.com/spf13/cobra"

	"github.com/ziflex/sweep/internal/report"
)

func newFilesCmd(d Deps) *cobra.Command {
	f := &scanFlags{}
	var top int
	var minSize string
	cmd := &cobra.Command{
		Use:   "files [paths...]",
		Short: "Find the largest files (default: your home directory)",
		Example: `  sweep files ~ --min-size 500MB
  sweep files ~/Developer --top 20 --sort logical`,
		SilenceUsage: true, SilenceErrors: true,
		RunE: func(cmd *cobra.Command, args []string) error {
			f.top = top
			sortKey, err := f.validate()
			if err != nil {
				return err
			}
			min, err := report.ParseSize(minSize)
			if err != nil {
				return usageError{err}
			}
			roots := []string{d.Home}
			if len(args) > 0 {
				roots = roots[:0]
				for _, a := range args {
					roots = append(roots, d.expand(a))
				}
			}
			res, err := d.runScanner(cmd.Context(), roots, f)
			if err != nil {
				return err
			}
			rep := report.BuildFiles(res, report.Options{Top: top, MinSize: min, Sort: sortKey}, d.meta(f))
			if err := d.emit(rep, f.json, func(w io.Writer) { rep.WriteText(w, report.TextOptions{Home: d.Home}) }); err != nil {
				return err
			}
			return d.finish(res, f.json, true)
		},
	}
	cmd.SetFlagErrorFunc(func(_ *cobra.Command, err error) error { return usageError{err} })
	cmd.Flags().StringVar(&minSize, "min-size", "100MB", "only files with at least this allocated size")
	cmd.Flags().IntVar(&top, "top", 50, "maximum files listed (0 = unlimited)")
	f.register(cmd, false)
	return cmd
}
