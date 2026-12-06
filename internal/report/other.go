package report

import (
	"github.com/ziflex/sweep/internal/platform"
	"github.com/ziflex/sweep/internal/targets"
)

// TargetInfo is one row of `sweep targets`.
type TargetInfo struct {
	ID       string `json:"id"`
	Name     string `json:"name"`
	Category string `json:"category"`
	Path     string `json:"path"`
	Source   string `json:"source"`
	// Status is "present", "missing" or "inaccessible". Inaccessible means
	// the path exists (or may exist) but macOS refused to answer: unknown, not absent.
	Status string `json:"status"`
	Notes  string `json:"notes,omitempty"`
}

// TargetsReport is the document produced by `sweep targets`.
type TargetsReport struct {
	Envelope
	Targets []TargetInfo `json:"targets"`
}

// BuildTargets builds the targets report. status maps target ID to a status.
func BuildTargets(ts []targets.Target, status map[string]string, m Meta) *TargetsReport {
	r := &TargetsReport{Envelope: m.envelope("targets"), Targets: []TargetInfo{}}
	for _, t := range ts {
		r.Targets = append(r.Targets, TargetInfo{
			ID: t.ID, Name: t.Name, Category: string(t.Category), Path: t.Path,
			Source: string(t.Source), Status: status[t.ID], Notes: t.Notes,
		})
	}
	return r
}

// VolumeInfo is one filesystem in `sweep disk`.
type VolumeInfo struct {
	MountPoint     string  `json:"mount_point"`
	Device         string  `json:"device"`
	FSType         string  `json:"fs_type"`
	TotalBytes     uint64  `json:"total_bytes"`
	UsedBytes      uint64  `json:"used_bytes"`
	AvailableBytes uint64  `json:"available_bytes"`
	UsedPercent    float64 `json:"used_percent"`
	ReadOnly       bool    `json:"read_only"`
	Local          bool    `json:"local"`
}

// DiskReport is the document produced by `sweep disk`.
type DiskReport struct {
	Envelope
	Volumes []VolumeInfo `json:"volumes"`
	// Notes states what the figures do not include.
	Notes []string `json:"notes"`
}

// DiskNotes are attached to every disk report.
var DiskNotes = []string{
	"Figures come from statfs(2) and describe the whole APFS container's free space as seen by an unprivileged user.",
	"Purgeable space (local snapshots, evictable caches) is not included; macOS Finder may report more available space.",
}

// BuildDisk builds the disk report.
func BuildDisk(vs []platform.Volume, m Meta) *DiskReport {
	r := &DiskReport{Envelope: m.envelope("disk"), Volumes: []VolumeInfo{}, Notes: DiskNotes}
	for _, v := range vs {
		pct := 0.0
		if v.Total > 0 {
			pct = float64(v.Used) / float64(v.Total) * 100
		}
		r.Volumes = append(r.Volumes, VolumeInfo{
			MountPoint: v.MountPoint, Device: v.Device, FSType: v.FSType,
			TotalBytes: v.Total, UsedBytes: v.Used, AvailableBytes: v.Available,
			UsedPercent: float64(int(pct*10+0.5)) / 10, ReadOnly: v.ReadOnly, Local: v.Local,
		})
	}
	return r
}
