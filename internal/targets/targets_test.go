package targets

import (
	"context"
	"errors"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"
	"time"
)

func env(vars map[string]string, probe func(ctx context.Context, name string, args ...string) (string, error)) Env {
	return Env{Home: "/home/u", Getenv: func(k string) string { return vars[k] }, Probe: probe}
}

func byID(ts []Target) map[string]Target {
	m := map[string]Target{}
	for _, t := range ts {
		m[t.ID] = t
	}
	return m
}

func TestRegistryInvariants(t *testing.T) {
	ts := Resolve(context.Background(), env(nil, nil))
	seen := map[string]bool{}
	for _, tg := range ts {
		if seen[tg.ID] {
			t.Errorf("duplicate id %s", tg.ID)
		}
		seen[tg.ID] = true
		if tg.Name == "" || tg.Category == "" || !filepath.IsAbs(tg.Path) || tg.Source == "" {
			t.Errorf("incomplete target %+v", tg)
		}
	}
	for _, id := range []string{
		"macos.caches.user", "macos.caches.system", "macos.logs.user", "macos.logs.system",
		"macos.appsupport", "macos.containers", "macos.group-containers",
		"macos.saved-state", "macos.webkit", "macos.http-storages", "unix.cache",
		"pkg.npm", "pkg.pnpm", "pkg.yarn", "pkg.homebrew.cache", "jvm.gradle", "jvm.maven",
		"rust.cargo", "rust.rustup", "go.gopath", "go.modcache", "go.buildcache",
		"apple.xcode", "apple.xcode.derived-data", "apple.xcode.archives", "apple.coresimulator",
		"apple.xcode.ios-device-support", "ai.codex.home", "ai.claude.home",
		"personal.mobilesync", "personal.messages", "personal.mail", "cloud.storage",
		"tmp.var-folders", "tmp.var-tmp",
	} {
		if !seen[id] {
			t.Errorf("missing target %s", id)
		}
	}
}

func TestDefaults(t *testing.T) {
	m := byID(Resolve(context.Background(), env(nil, nil)))
	want := map[string]string{
		"macos.caches.user":   "/home/u/Library/Caches",
		"macos.caches.system": "/Library/Caches",
		"unix.cache":          "/home/u/.cache",
		"go.gopath":           "/home/u/go",
		"go.modcache":         "/home/u/go/pkg/mod",
		"go.buildcache":       "/home/u/Library/Caches/go-build",
		"pkg.npm":             "/home/u/.npm",
		"pkg.pnpm":            "/home/u/Library/pnpm/store",
		"ai.codex.home":       "/home/u/.codex",
		"tmp.var-folders":     "/private/var/folders",
	}
	for id, p := range want {
		if m[id].Path != p || m[id].Source != SourceDefault {
			t.Errorf("%s = %q (%s), want %q default", id, m[id].Path, m[id].Source, p)
		}
	}
}

func TestEnvOverrides(t *testing.T) {
	m := byID(Resolve(context.Background(), env(map[string]string{
		"GOPATH": "/w/gopath:/other", "CARGO_HOME": "/c", "XDG_CACHE_HOME": "/x", "CODEX_HOME": "/cx",
		"CLAUDE_CONFIG_DIR": "/cl", "GRADLE_USER_HOME": "/g", "PNPM_HOME": "/p", "npm_config_cache": "/n",
		"HOMEBREW_CACHE": "/hb",
	}, nil)))
	for id, p := range map[string]string{
		"go.gopath": "/w/gopath", "go.modcache": "/w/gopath/pkg/mod", "rust.cargo": "/c", "unix.cache": "/x",
		"ai.codex.home": "/cx", "ai.claude.home": "/cl", "jvm.gradle": "/g", "pkg.pnpm": "/p/store",
		"pkg.npm": "/n", "pkg.homebrew.cache": "/hb",
	} {
		if m[id].Path != p || m[id].Source != SourceEnv {
			t.Errorf("%s = %q (%s), want %q env", id, m[id].Path, m[id].Source, p)
		}
	}
}

func TestToolProbes(t *testing.T) {
	probe := func(_ context.Context, name string, args ...string) (string, error) {
		switch name + " " + strings.Join(args, " ") {
		case "go env GOPATH GOMODCACHE GOCACHE":
			return "/tool/gopath\n/tool/modcache\n/tool/gocache\n", nil
		case "npm config get cache":
			return "/tool/npm\n", nil
		case "brew --cache":
			return "/tool/brewcache\n", nil
		case "brew --prefix":
			return "", errors.New("brew not installed")
		}
		return "", errors.New("unexpected")
	}
	m := byID(Resolve(context.Background(), env(nil, probe)))
	for id, p := range map[string]string{
		"go.gopath": "/tool/gopath", "go.modcache": "/tool/modcache", "go.buildcache": "/tool/gocache",
		"pkg.npm": "/tool/npm", "pkg.homebrew.cache": "/tool/brewcache",
	} {
		if m[id].Path != p || m[id].Source != SourceTool {
			t.Errorf("%s = %q (%s)", id, m[id].Path, m[id].Source)
		}
	}
	if m["pkg.homebrew.prefix"].Source != SourceDefault {
		t.Errorf("failed probe must fall back to default: %+v", m["pkg.homebrew.prefix"])
	}
}

func TestProbeSkippedWhenEnvSet(t *testing.T) {
	var called atomic.Bool
	probe := func(_ context.Context, name string, _ ...string) (string, error) {
		if name == "go" {
			called.Store(true)
		}
		return "", errors.New("no")
	}
	Resolve(context.Background(), env(map[string]string{"GOPATH": "/a", "GOMODCACHE": "/b", "GOCACHE": "/c"}, probe))
	if called.Load() {
		t.Error("go was probed although fully configured through the environment")
	}
}

func TestProbeTimeoutAndGarbage(t *testing.T) {
	probe := func(ctx context.Context, name string, _ ...string) (string, error) {
		if name == "npm" {
			<-ctx.Done()
			return "", ctx.Err()
		}
		return "relative/garbage", nil
	}
	ctx, cancel := context.WithTimeout(context.Background(), 50*time.Millisecond)
	defer cancel()
	m := byID(Resolve(ctx, env(nil, probe)))
	if m["pkg.npm"].Source != SourceDefault || m["pkg.homebrew.cache"].Source != SourceDefault {
		t.Errorf("npm=%+v brew=%+v", m["pkg.npm"], m["pkg.homebrew.cache"])
	}
}

func TestCautionNotes(t *testing.T) {
	m := byID(Resolve(context.Background(), env(nil, nil)))
	for _, id := range []string{"ai.codex.home", "ai.claude.home", "personal.messages", "personal.mail", "personal.mobilesync"} {
		if m[id].Notes == "" {
			t.Errorf("%s has no caution note", id)
		}
	}
}
