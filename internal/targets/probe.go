package targets

import (
	"bytes"
	"context"
	"os/exec"
)

// ExecProbe runs name with args and returns its stdout. The commands used by
// the registry (go env, npm config get, brew --cache/--prefix) only read
// configuration. Standard input is closed so a tool can never wait for the
// user, and the caller's context bounds the runtime.
func ExecProbe(ctx context.Context, name string, args ...string) (string, error) {
	path, err := exec.LookPath(name)
	if err != nil {
		return "", err
	}
	cmd := exec.CommandContext(ctx, path, args...)
	var out bytes.Buffer
	cmd.Stdout = &out
	if err := cmd.Run(); err != nil {
		return "", err
	}
	return out.String(), nil
}
