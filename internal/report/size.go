// Package report turns a storage.Result into presentable reports (a view
// model plus text and JSON renderers). It performs no I/O of its own.
package report

import (
	"fmt"
	"math"
	"strconv"
	"strings"
)

var siUnits = []string{"B", "KB", "MB", "GB", "TB", "PB", "EB"}

// FormatSize renders n bytes with decimal (SI) units, which is what macOS
// Finder and `du -H` use: 1 KB = 1000 B.
func FormatSize(n int64) string {
	if n < 0 {
		return "-" + FormatSize(-n)
	}
	if n < 1000 {
		return fmt.Sprintf("%d B", n)
	}
	v := float64(n)
	u := 0
	for v >= 1000 && u < len(siUnits)-1 {
		v /= 1000
		u++
	}
	// Rounding to one decimal can reach 1000.0: promote the unit.
	if math.Round(v*10)/10 >= 1000 && u < len(siUnits)-1 {
		v /= 1000
		u++
	}
	return fmt.Sprintf("%.1f %s", v, siUnits[u])
}

var unitFactor = map[string]float64{
	"": 1, "b": 1,
	"k": 1e3, "kb": 1e3, "m": 1e6, "mb": 1e6, "g": 1e9, "gb": 1e9, "t": 1e12, "tb": 1e12, "p": 1e15, "pb": 1e15,
	"kib": 1 << 10, "mib": 1 << 20, "gib": 1 << 30, "tib": 1 << 40, "pib": 1 << 50,
}

// ParseSize parses sizes such as "500", "100MB", "1.5 GB", "64MiB" or "2g".
// Unsuffixed K/M/G and KB/MB/GB are decimal; KiB/MiB/GiB are binary.
func ParseSize(s string) (int64, error) {
	t := strings.TrimSpace(s)
	i := 0
	for i < len(t) && (t[i] >= '0' && t[i] <= '9' || t[i] == '.') {
		i++
	}
	num, unit := t[:i], strings.ToLower(strings.TrimSpace(t[i:]))
	if num == "" {
		return 0, fmt.Errorf("invalid size %q: expected a number such as 100MB", s)
	}
	f, err := strconv.ParseFloat(num, 64)
	if err != nil {
		return 0, fmt.Errorf("invalid size %q: %v", s, err)
	}
	mul, ok := unitFactor[unit]
	if !ok {
		return 0, fmt.Errorf("invalid size %q: unknown unit %q (use B, KB, MB, GB, TB or KiB, MiB, GiB, TiB)", s, t[i:])
	}
	v := f * mul
	if v >= math.MaxInt64 {
		return 0, fmt.Errorf("invalid size %q: too large", s)
	}
	return int64(math.Round(v)), nil
}

// FormatCount renders an integer with thousands separators.
func FormatCount(n int64) string {
	s := strconv.FormatInt(n, 10)
	neg := strings.HasPrefix(s, "-")
	if neg {
		s = s[1:]
	}
	for i := len(s) - 3; i > 0; i -= 3 {
		s = s[:i] + "," + s[i:]
	}
	if neg {
		return "-" + s
	}
	return s
}
