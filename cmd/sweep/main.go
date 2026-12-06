// Command sweep is a read-only storage analyzer for developer machines.
package main

import (
	"context"
	"os"
	"os/signal"
	"syscall"

	"github.com/ziflex/sweep/internal/cli"
)

// Set by -ldflags "-X main.version=... -X main.commit=... -X main.date=...".
var (
	version = "dev"
	commit  = ""
	date    = ""
)

func main() {
	os.Exit(run())
}

func run() int {
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	// After the first Ctrl+C restore default signal handling, so a second one
	// terminates immediately even if a read is stuck (for example on a hung
	// network mount).
	go func() {
		<-ctx.Done()
		stop()
	}()
	d := cli.DefaultDeps(newProvider(), cli.Version{Version: version, Commit: commit, Date: date})
	return cli.Execute(ctx, d, os.Args[1:])
}
