package darwin

import (
	"context"
	"errors"
	"io"
	"io/fs"
	"os"
	"path/filepath"
	"syscall"

	"github.com/ziflex/sweep/internal/platform"
)

// batch is the number of directory entries read between context checks.
const batch = 256

// Provider is the macOS implementation of platform.Provider. It performs only
// read-only system calls: lstat, stat, open(O_RDONLY)+getdirentries, statfs
// and getfsstat.
type Provider struct{}

// New returns a macOS provider.
func New() *Provider { return &Provider{} }

var _ platform.Provider = (*Provider)(nil)

func metaFrom(st *syscall.Stat_t) platform.Meta {
	m := platform.Meta{
		Dev:        uint64(uint32(st.Dev)),
		Ino:        st.Ino,
		Nlink:      uint32(st.Nlink),
		Size:       st.Size,
		Allocated:  st.Blocks * 512,
		ModTime:    ts(st.Mtimespec),
		AccessTime: ts(st.Atimespec),
		ChangeTime: ts(st.Ctimespec),
		BirthTime:  ts(st.Birthtimespec),
		Mode:       fs.FileMode(st.Mode & 0o777),
	}
	switch st.Mode & syscall.S_IFMT {
	case syscall.S_IFREG:
		m.Kind = platform.KindFile
	case syscall.S_IFDIR:
		m.Kind = platform.KindDir
		m.Mode |= fs.ModeDir
	case syscall.S_IFLNK:
		m.Kind = platform.KindSymlink
		m.Mode |= fs.ModeSymlink
	default:
		m.Kind = platform.KindOther
		m.Mode |= fs.ModeIrregular
	}
	return m
}

func ts(t syscall.Timespec) int64 {
	if t.Sec == 0 && t.Nsec == 0 {
		return 0
	}
	return t.Sec*1e9 + t.Nsec
}

// Lstat implements platform.Provider.
func (*Provider) Lstat(path string) (platform.Meta, error) {
	var st syscall.Stat_t
	if err := syscall.Lstat(path, &st); err != nil {
		return platform.Meta{}, &fs.PathError{Op: "lstat", Path: path, Err: err}
	}
	return metaFrom(&st), nil
}

// Stat implements platform.Provider.
func (*Provider) Stat(path string) (platform.Meta, error) {
	var st syscall.Stat_t
	if err := syscall.Stat(path, &st); err != nil {
		return platform.Meta{}, &fs.PathError{Op: "stat", Path: path, Err: err}
	}
	return metaFrom(&st), nil
}

// ListDir implements platform.Provider.
func (p *Provider) ListDir(ctx context.Context, path string) ([]platform.Entry, error) {
	f, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer func() { _ = f.Close() }() // read-only handle: nothing to lose on close

	prefix := path
	if len(prefix) == 0 || prefix[len(prefix)-1] != '/' {
		prefix += "/"
	}
	var out []platform.Entry
	for {
		if err := ctx.Err(); err != nil {
			return out, err
		}
		des, rerr := f.ReadDir(batch)
		for _, de := range des {
			e := platform.Entry{Name: de.Name()}
			m, lerr := p.Lstat(prefix + e.Name)
			if lerr != nil {
				e.Err = lerr
				e.Meta.Kind = kindFromType(de.Type())
			} else {
				e.Meta = m
			}
			out = append(out, e)
		}
		if rerr != nil {
			if errors.Is(rerr, io.EOF) {
				return out, nil
			}
			return out, rerr
		}
	}
}

func kindFromType(t fs.FileMode) platform.Kind {
	switch {
	case t.IsDir():
		return platform.KindDir
	case t&fs.ModeSymlink != 0:
		return platform.KindSymlink
	case t.IsRegular():
		return platform.KindFile
	default:
		return platform.KindOther
	}
}

// Canonical implements platform.Provider.
func (*Provider) Canonical(path string) (string, error) {
	abs, err := filepath.Abs(path)
	if err != nil {
		return "", err
	}
	return filepath.EvalSymlinks(abs)
}

func cstr(b []int8) string {
	n := 0
	for n < len(b) && b[n] != 0 {
		n++
	}
	out := make([]byte, n)
	for i := 0; i < n; i++ {
		out[i] = byte(b[i])
	}
	return string(out)
}

func volumeFrom(s *syscall.Statfs_t) platform.Volume {
	bs := uint64(s.Bsize)
	v := platform.Volume{
		MountPoint: cstr(s.Mntonname[:]),
		Device:     cstr(s.Mntfromname[:]),
		FSType:     cstr(s.Fstypename[:]),
		Total:      s.Blocks * bs,
		Used:       (s.Blocks - s.Bfree) * bs,
		Available:  s.Bavail * bs,
		ReadOnly:   s.Flags&mntRdonly != 0,
		Local:      s.Flags&mntLocal != 0,
	}
	return v
}

// Mount flags from <sys/mount.h>; not all are exported by package syscall.
const (
	mntRdonly = 0x00000001
	mntLocal  = 0x00001000
	mntNowait = 2
)

// Volume implements platform.Provider.
func (p *Provider) Volume(path string) (platform.Volume, error) {
	var s syscall.Statfs_t
	if err := syscall.Statfs(path, &s); err != nil {
		return platform.Volume{}, &fs.PathError{Op: "statfs", Path: path, Err: err}
	}
	v := volumeFrom(&s)
	if m, err := p.Lstat(v.MountPoint); err == nil {
		v.Dev = m.Dev
	}
	return v, nil
}

// Volumes implements platform.Provider.
func (p *Provider) Volumes() ([]platform.Volume, error) {
	n, err := syscall.Getfsstat(nil, mntNowait)
	if err != nil {
		return nil, err
	}
	buf := make([]syscall.Statfs_t, n+8)
	n, err = syscall.Getfsstat(buf, mntNowait)
	if err != nil {
		return nil, err
	}
	out := make([]platform.Volume, 0, n)
	for i := 0; i < n; i++ {
		v := volumeFrom(&buf[i])
		if m, err := p.Lstat(v.MountPoint); err == nil {
			v.Dev = m.Dev
		}
		out = append(out, v)
	}
	return out, nil
}
