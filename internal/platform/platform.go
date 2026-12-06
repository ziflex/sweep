// Package platform defines the boundary between sweep's portable code and
// operating-system specific functionality.
//
// The package contains only types and interfaces (plus a portable error
// classifier). Implementations live in sub-packages such as
// internal/platform/darwin. The Provider interface is deliberately read-only:
// it has no method that can create, modify or delete anything.
package platform

import (
	"context"
	"errors"
	"io/fs"
	"syscall"
)

// Kind is the type of a filesystem entry.
type Kind uint8

// Entry kinds.
const (
	KindUnknown Kind = iota
	KindFile
	KindDir
	KindSymlink
	KindOther // sockets, FIFOs, devices, ...
)

func (k Kind) String() string {
	switch k {
	case KindFile:
		return "file"
	case KindDir:
		return "dir"
	case KindSymlink:
		return "symlink"
	case KindOther:
		return "other"
	default:
		return "unknown"
	}
}

// Meta is the metadata of a single entry as reported by the filesystem
// (without following symbolic links). Timestamps are Unix nanoseconds; a zero
// BirthTime means the platform did not report a creation time.
type Meta struct {
	Kind Kind
	Mode fs.FileMode

	Dev   uint64 // filesystem (device) identity
	Ino   uint64 // file identity within Dev
	Nlink uint32 // hard-link count

	Size      int64 // logical (apparent) size in bytes
	Allocated int64 // filesystem-reported allocated bytes (st_blocks*512)

	ModTime    int64
	AccessTime int64
	ChangeTime int64
	BirthTime  int64
}

// Entry is one directory entry returned by Provider.ListDir. When Err is
// non-nil the entry exists (or existed) but its metadata could not be read;
// Meta.Kind then holds the kind reported by the directory listing, if any.
type Entry struct {
	Name string
	Meta Meta
	Err  error
}

// Volume describes a mounted filesystem.
type Volume struct {
	MountPoint string
	Device     string // e.g. /dev/disk3s1s1
	FSType     string // e.g. apfs
	Dev        uint64 // device identity of the mount point
	Total      uint64 // capacity in bytes
	Used       uint64 // bytes in use according to the filesystem
	Available  uint64 // bytes available to unprivileged users
	ReadOnly   bool
	Local      bool
}

// Provider gives the scanner read-only access to a filesystem.
type Provider interface {
	// Lstat returns metadata without following a final symbolic link.
	Lstat(path string) (Meta, error)
	// Stat returns metadata following symbolic links.
	Stat(path string) (Meta, error)
	// ListDir lists a directory in unspecified order. It must not keep any
	// file descriptor open after it returns. On a mid-listing failure it
	// returns the entries read so far together with the error.
	ListDir(ctx context.Context, path string) ([]Entry, error)
	// Canonical returns an absolute path with symbolic links resolved.
	Canonical(path string) (string, error)
	// Volume returns the filesystem containing path.
	Volume(path string) (Volume, error)
	// Volumes lists mounted filesystems.
	Volumes() ([]Volume, error)
}

// ErrClass is a coarse classification of filesystem errors.
type ErrClass uint8

// Error classes.
const (
	ErrOther ErrClass = iota
	// ErrPermission is EACCES: classic permission denied.
	ErrPermission
	// ErrPrivacy is EPERM. On macOS this is how privacy protection (TCC /
	// Full Disk Access) manifests when a process reads a protected location.
	ErrPrivacy
	// ErrVanished means the path no longer exists (ENOENT, ENOTDIR).
	ErrVanished
)

func (c ErrClass) String() string {
	switch c {
	case ErrPermission:
		return "permission_denied"
	case ErrPrivacy:
		return "operation_not_permitted"
	case ErrVanished:
		return "vanished"
	default:
		return "error"
	}
}

// Classify maps err to an ErrClass.
func Classify(err error) ErrClass {
	switch {
	case err == nil:
		return ErrOther
	case errors.Is(err, syscall.EACCES):
		return ErrPermission
	case errors.Is(err, syscall.EPERM):
		return ErrPrivacy
	case errors.Is(err, syscall.ENOENT), errors.Is(err, syscall.ENOTDIR), errors.Is(err, fs.ErrNotExist):
		return ErrVanished
	default:
		return ErrOther
	}
}

// ErrUnsupported is returned by the fallback provider on platforms without an
// implementation.
var ErrUnsupported = errors.New("sweep: this platform is not supported (macOS is the primary platform)")
