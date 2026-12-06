package platform

import (
	"fmt"
	"io/fs"
	"syscall"
	"testing"
)

func TestClassify(t *testing.T) {
	cases := []struct {
		err  error
		want ErrClass
	}{
		{nil, ErrOther},
		{&fs.PathError{Op: "open", Path: "/x", Err: syscall.EACCES}, ErrPermission},
		{fmt.Errorf("wrapped: %w", &fs.PathError{Err: syscall.EPERM}), ErrPrivacy},
		{&fs.PathError{Err: syscall.ENOENT}, ErrVanished},
		{&fs.PathError{Err: syscall.ENOTDIR}, ErrVanished},
		{fs.ErrNotExist, ErrVanished},
		{&fs.PathError{Err: syscall.EIO}, ErrOther},
	}
	for _, c := range cases {
		if got := Classify(c.err); got != c.want {
			t.Errorf("Classify(%v) = %v, want %v", c.err, got, c.want)
		}
	}
}
