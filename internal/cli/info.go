package cli

import (
	"io"
	"sort"
	"strings"

	"github.com/spf13/cobra"

	"github.com/ziflex/sweep/internal/platform"
	"github.com/ziflex/sweep/internal/report"
	"github.com/ziflex/sweep/internal/targets"
)

func newTargetsCmd(d Deps) *cobra.Command {
	var asJSON, noProbe bool
	cmd := &cobra.Command{
		Use:          "targets",
		Short:        "List the recognized scan targets and whether they exist",
		Args:         cobra.NoArgs,
		SilenceUsage: true, SilenceErrors: true,
		RunE: func(cmd *cobra.Command, _ []string) error {
			ts := targets.Resolve(cmd.Context(), d.targetEnv(noProbe))
			status := make(map[string]string, len(ts))
			for _, t := range ts {
				_, err := d.Provider.Lstat(t.Path)
				switch {
				case err == nil:
					status[t.ID] = "present"
				case platform.Classify(err) == platform.ErrVanished:
					status[t.ID] = "missing"
				default:
					status[t.ID] = "inaccessible"
				}
			}
			rep := report.BuildTargets(ts, status, report.Meta{Version: d.version(), Now: d.Now()})
			return d.emit(rep, asJSON, func(w io.Writer) { rep.WriteText(w, report.TextOptions{Home: d.Home}) })
		},
	}
	cmd.SetFlagErrorFunc(func(_ *cobra.Command, err error) error { return usageError{err} })
	cmd.Flags().BoolVar(&asJSON, "json", false, "machine-readable JSON on stdout")
	cmd.Flags().BoolVar(&noProbe, "no-probe", false, "do not query go/npm/brew for tool locations")
	return cmd
}

func newDiskCmd(d Deps) *cobra.Command {
	var asJSON bool
	cmd := &cobra.Command{
		Use:   "disk [paths...]",
		Short: "Report volume capacity and free space",
		Long: `Report capacity, usage and free space for the volume containing each path.
Without arguments: the volume holding your home directory plus external local volumes.`,
		SilenceUsage: true, SilenceErrors: true,
		RunE: func(cmd *cobra.Command, args []string) error {
			var vols []platform.Volume
			seen := map[string]bool{}
			add := func(v platform.Volume) {
				if !seen[v.MountPoint] {
					seen[v.MountPoint] = true
					vols = append(vols, v)
				}
			}
			paths := args
			var external []platform.Volume
			if len(paths) == 0 {
				paths = []string{d.Home}
				external = externalVolumes(d.Provider)
			}
			for _, p := range paths {
				v, err := d.Provider.Volume(d.expand(p))
				if err != nil {
					return &exitError{ExitError, err.Error()}
				}
				add(v)
			}
			for _, v := range external {
				add(v)
			}
			rep := report.BuildDisk(vols, report.Meta{Version: d.version(), Now: d.Now()})
			return d.emit(rep, asJSON, func(w io.Writer) { rep.WriteText(w, report.TextOptions{Home: d.Home}) })
		},
	}
	cmd.SetFlagErrorFunc(func(_ *cobra.Command, err error) error { return usageError{err} })
	cmd.Flags().BoolVar(&asJSON, "json", false, "machine-readable JSON on stdout")
	return cmd
}

// externalVolumes lists local volumes mounted below /Volumes.
func externalVolumes(p platform.Provider) []platform.Volume {
	all, err := p.Volumes()
	if err != nil {
		return nil
	}
	var ext []platform.Volume
	for _, v := range all {
		if v.Local && strings.HasPrefix(v.MountPoint, "/Volumes/") {
			ext = append(ext, v)
		}
	}
	sort.Slice(ext, func(i, j int) bool { return ext[i].MountPoint < ext[j].MountPoint })
	return ext
}
