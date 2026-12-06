//go:build !darwin

package main

import (
	"context"

	"github.com/ziflex/sweep/internal/platform"
)

// unsupported is a stub so the module compiles on non-macOS hosts. It does
// not provide any functionality: sweep supports macOS only for now.
type unsupported struct{}

func (unsupported) Lstat(string) (platform.Meta, error) {
	return platform.Meta{}, platform.ErrUnsupported
}
func (unsupported) Stat(string) (platform.Meta, error) {
	return platform.Meta{}, platform.ErrUnsupported
}
func (unsupported) ListDir(context.Context, string) ([]platform.Entry, error) {
	return nil, platform.ErrUnsupported
}
func (unsupported) Canonical(string) (string, error) { return "", platform.ErrUnsupported }
func (unsupported) Volume(string) (platform.Volume, error) {
	return platform.Volume{}, platform.ErrUnsupported
}
func (unsupported) Volumes() ([]platform.Volume, error) { return nil, platform.ErrUnsupported }

func newProvider() platform.Provider { return unsupported{} }
