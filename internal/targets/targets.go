// Package targets is the central registry of well-known storage locations.
//
// A Target is pure data: a stable identifier, a display name, a category and a
// resolved path. The registry deliberately says nothing about whether a
// location is safe to delete; that is policy and belongs to later components.
// Notes carry factual cautions (for example that a directory holds
// credentials) so users are not misled by a size listing.
package targets

import (
	"context"
	"path/filepath"
	"strings"
	"sync"
	"time"
)

// Category groups targets in reports.
type Category string

// Categories, in display order.
const (
	CatCaches      Category = "macOS caches"
	CatLogs        Category = "Logs"
	CatAppData     Category = "Application data"
	CatAppState    Category = "Application state"
	CatUnixCache   Category = "Unix caches"
	CatPackages    Category = "Package managers"
	CatJVM         Category = "JVM development"
	CatRust        Category = "Rust development"
	CatGo          Category = "Go development"
	CatApple       Category = "Apple development"
	CatAI          Category = "AI development tools"
	CatPersonal    Category = "Personal data"
	CatCloud       Category = "Cloud storage"
	CatTemporaries Category = "Temporary storage"
)

// Source says how a path was determined.
type Source string

// Path sources.
const (
	SourceEnv     Source = "env"     // an environment variable
	SourceTool    Source = "tool"    // asked the tool that owns the location
	SourceDefault Source = "default" // built-in default location
)

// Target is a named location that can be scanned.
type Target struct {
	ID       string
	Name     string
	Category Category
	Path     string
	Source   Source
	Notes    string
}

// Env is everything resolution needs from the outside world; tests inject it.
type Env struct {
	Home   string
	Getenv func(string) string
	// Probe runs a read-only query against a tool (for example
	// `go env GOPATH`) and returns its stdout. A nil Probe disables probing.
	Probe func(ctx context.Context, name string, args ...string) (string, error)
}

// ProbeTimeout bounds every tool query.
const ProbeTimeout = 3 * time.Second

type resolved struct {
	path string
	src  Source
}

type resolver struct {
	env    Env
	probes map[string]string // key -> output, filled before resolution
}

func (r *resolver) getenv(keys ...string) (string, bool) {
	for _, k := range keys {
		if v := strings.TrimSpace(r.env.Getenv(k)); v != "" {
			return filepath.Clean(v), true
		}
	}
	return "", false
}

func (r *resolver) home(rel string) string { return filepath.Join(r.env.Home, rel) }

// pick resolves in the order env -> tool probe -> default.
func (r *resolver) pick(envKeys []string, probeKey string, def string) resolved {
	if v, ok := r.getenv(envKeys...); ok {
		return resolved{v, SourceEnv}
	}
	if out := strings.TrimSpace(r.probes[probeKey]); out != "" && filepath.IsAbs(out) {
		return resolved{filepath.Clean(out), SourceTool}
	}
	return resolved{def, SourceDefault}
}

// under derives a path from another resolved path, inheriting its source.
func under(base resolved, rel string) resolved {
	return resolved{filepath.Join(base.path, rel), base.src}
}

type def struct {
	id, name string
	cat      Category
	notes    string
	path     func(r *resolver) resolved
}

func fixed(rel string) func(*resolver) resolved {
	return func(r *resolver) resolved { return resolved{r.home(rel), SourceDefault} }
}

func abs(p string) func(*resolver) resolved {
	return func(*resolver) resolved { return resolved{p, SourceDefault} }
}

const (
	noteAppData  = "Application databases and settings; deleting entries can lose app data."
	noteAINote   = "May contain credentials, configuration, memories and conversation history in addition to caches. Not disposable as a whole."
	noteMetadata = "Size only; contents are never read. Protected by macOS privacy controls (Full Disk Access)."
)

func goEnv(r *resolver, key, envKey string) resolved {
	return r.pick([]string{envKey}, "go:"+key, "")
}

func goPath(r *resolver) resolved {
	p := r.pick([]string{"GOPATH"}, "go:GOPATH", r.home("go"))
	if i := strings.IndexByte(p.path, ':'); i >= 0 { // GOPATH may list several entries
		p.path = p.path[:i]
	}
	return p
}

func registry() []def {
	return []def{
		{"macos.caches.user", "User caches", CatCaches, "", fixed("Library/Caches")},
		{"macos.caches.system", "System caches", CatCaches, "", abs("/Library/Caches")},
		{"macos.logs.user", "User logs", CatLogs, "", fixed("Library/Logs")},
		{"macos.logs.system", "System logs", CatLogs, "", abs("/Library/Logs")},
		{"macos.appsupport", "Application Support", CatAppData, noteAppData, fixed("Library/Application Support")},
		{"macos.containers", "App Containers", CatAppData, noteAppData, fixed("Library/Containers")},
		{"macos.group-containers", "Group Containers", CatAppData, noteAppData, fixed("Library/Group Containers")},
		{"macos.saved-state", "Saved Application State", CatAppState, "", fixed("Library/Saved Application State")},
		{"macos.webkit", "WebKit data", CatAppState, "", fixed("Library/WebKit")},
		{"macos.http-storages", "HTTP storages", CatAppState, "", fixed("Library/HTTPStorages")},
		{"unix.cache", "XDG/Unix cache", CatUnixCache, "", func(r *resolver) resolved {
			if v, ok := r.getenv("XDG_CACHE_HOME"); ok {
				return resolved{v, SourceEnv}
			}
			return resolved{r.home(".cache"), SourceDefault}
		}},

		{"pkg.npm", "npm cache", CatPackages, "", func(r *resolver) resolved {
			return r.pick([]string{"npm_config_cache", "NPM_CONFIG_CACHE"}, "npm:cache", r.home(".npm"))
		}},
		{"pkg.pnpm", "pnpm store", CatPackages, "", func(r *resolver) resolved {
			if v, ok := r.getenv("npm_config_store_dir", "PNPM_STORE_DIR"); ok {
				return resolved{v, SourceEnv}
			}
			if v, ok := r.getenv("PNPM_HOME"); ok {
				return resolved{filepath.Join(v, "store"), SourceEnv}
			}
			return resolved{r.home("Library/pnpm/store"), SourceDefault}
		}},
		{"pkg.yarn", "Yarn cache", CatPackages, "", func(r *resolver) resolved {
			if v, ok := r.getenv("YARN_CACHE_FOLDER"); ok {
				return resolved{v, SourceEnv}
			}
			return resolved{r.home("Library/Caches/Yarn"), SourceDefault}
		}},
		{"pkg.yarn.berry", "Yarn Berry global folder", CatPackages, "", func(r *resolver) resolved {
			if v, ok := r.getenv("YARN_GLOBAL_FOLDER"); ok {
				return resolved{v, SourceEnv}
			}
			return resolved{r.home(".yarn/berry"), SourceDefault}
		}},
		{"pkg.homebrew.cache", "Homebrew cache", CatPackages, "", func(r *resolver) resolved {
			return r.pick([]string{"HOMEBREW_CACHE"}, "brew:cache", r.home("Library/Caches/Homebrew"))
		}},
		{"pkg.homebrew.prefix", "Homebrew installation", CatPackages,
			"Installed packages (Cellar, Caskroom), not a cache.", func(r *resolver) resolved {
				return r.pick([]string{"HOMEBREW_PREFIX"}, "brew:prefix", "/opt/homebrew")
			}},

		{"jvm.gradle", "Gradle user home", CatJVM, "Contains caches and may contain gradle.properties and credentials.", func(r *resolver) resolved {
			if v, ok := r.getenv("GRADLE_USER_HOME"); ok {
				return resolved{v, SourceEnv}
			}
			return resolved{r.home(".gradle"), SourceDefault}
		}},
		{"jvm.maven", "Maven user home", CatJVM,
			"Contains the local repository and may contain settings.xml with credentials; a custom localRepository in settings.xml is not detected.",
			func(r *resolver) resolved {
				if v, ok := r.getenv("MAVEN_USER_HOME"); ok {
					return resolved{v, SourceEnv}
				}
				return resolved{r.home(".m2"), SourceDefault}
			}},

		{"rust.cargo", "Cargo home", CatRust, "Contains the registry cache and installed binaries (bin/).", func(r *resolver) resolved {
			if v, ok := r.getenv("CARGO_HOME"); ok {
				return resolved{v, SourceEnv}
			}
			return resolved{r.home(".cargo"), SourceDefault}
		}},
		{"rust.rustup", "rustup toolchains", CatRust, "Installed toolchains.", func(r *resolver) resolved {
			if v, ok := r.getenv("RUSTUP_HOME"); ok {
				return resolved{v, SourceEnv}
			}
			return resolved{r.home(".rustup"), SourceDefault}
		}},

		{"go.gopath", "GOPATH", CatGo, "Contains the module cache, installed binaries (bin/) and possibly source checkouts.", goPath},
		{"go.modcache", "Go module cache", CatGo, "", func(r *resolver) resolved {
			if p := goEnv(r, "GOMODCACHE", "GOMODCACHE"); p.path != "" {
				return p
			}
			return under(goPath(r), "pkg/mod")
		}},
		{"go.buildcache", "Go build cache", CatGo, "", func(r *resolver) resolved {
			if p := goEnv(r, "GOCACHE", "GOCACHE"); p.path != "" {
				return p
			}
			return resolved{r.home("Library/Caches/go-build"), SourceDefault}
		}},

		{"apple.xcode", "Xcode user data", CatApple, "Includes DerivedData, Archives, device support and user settings.", fixed("Library/Developer/Xcode")},
		{"apple.xcode.derived-data", "Xcode DerivedData", CatApple, "", fixed("Library/Developer/Xcode/DerivedData")},
		{"apple.xcode.archives", "Xcode Archives", CatApple, "Archives are release builds, often with their dSYMs.", fixed("Library/Developer/Xcode/Archives")},
		{"apple.xcode.ios-device-support", "iOS DeviceSupport", CatApple, "", fixed("Library/Developer/Xcode/iOS DeviceSupport")},
		{"apple.xcode.watchos-device-support", "watchOS DeviceSupport", CatApple, "", fixed("Library/Developer/Xcode/watchOS DeviceSupport")},
		{"apple.xcode.tvos-device-support", "tvOS DeviceSupport", CatApple, "", fixed("Library/Developer/Xcode/tvOS DeviceSupport")},
		{"apple.coresimulator", "CoreSimulator", CatApple, "Simulator devices contain app data and runtimes.", fixed("Library/Developer/CoreSimulator")},

		{"ai.codex.home", "Codex home", CatAI, noteAINote + " Holds auth.json, config.toml, sessions, history and local databases.", func(r *resolver) resolved {
			if v, ok := r.getenv("CODEX_HOME"); ok {
				return resolved{v, SourceEnv}
			}
			return resolved{r.home(".codex"), SourceDefault}
		}},
		{"ai.codex.app-support", "Codex app data", CatAI, noteAINote, fixed("Library/Application Support/Codex")},
		{"ai.claude.home", "Claude Code home", CatAI, noteAINote + " Holds settings, session transcripts (projects/), plugins and file history.", func(r *resolver) resolved {
			if v, ok := r.getenv("CLAUDE_CONFIG_DIR"); ok {
				return resolved{v, SourceEnv}
			}
			return resolved{r.home(".claude"), SourceDefault}
		}},
		{"ai.claude.app-support", "Claude desktop data", CatAI, noteAINote, fixed("Library/Application Support/Claude")},
		{"ai.claude.cli-cache", "Claude CLI cache", CatAI, "", fixed("Library/Caches/claude-cli-nodejs")},

		{"personal.mobilesync", "iOS device backups", CatPersonal, "Device backups (MobileSync). " + noteMetadata, fixed("Library/Application Support/MobileSync")},
		{"personal.messages", "Messages", CatPersonal, "Message history and attachments. " + noteMetadata, fixed("Library/Messages")},
		{"personal.mail", "Mail", CatPersonal, "Mailboxes and attachments. " + noteMetadata, fixed("Library/Mail")},

		{"cloud.storage", "Cloud storage", CatCloud,
			"File Provider mounts. Listing may trigger network enumeration; cloud-only placeholder files report a logical size but little or no local allocation.",
			fixed("Library/CloudStorage")},

		{"tmp.var-folders", "Per-user temp and cache (/private/var/folders)", CatTemporaries, "Other users' directories are not readable without elevated privileges and will be reported as inaccessible.", abs("/private/var/folders")},
		{"tmp.var-tmp", "System temp (/private/var/tmp)", CatTemporaries, "", abs("/private/var/tmp")},
	}
}

// Resolve returns every registered target with its path resolved for env. It
// never touches the target locations themselves, so it works for missing
// directories; existence is determined when scanning.
func Resolve(ctx context.Context, env Env) []Target {
	if env.Getenv == nil {
		env.Getenv = func(string) string { return "" }
	}
	r := &resolver{env: env, probes: runProbes(ctx, env)}
	defs := registry()
	out := make([]Target, 0, len(defs))
	for _, d := range defs {
		p := d.path(r)
		out = append(out, Target{ID: d.id, Name: d.name, Category: d.cat, Path: p.path, Source: p.src, Notes: d.notes})
	}
	return out
}

// runProbes asks only the tools whose answer is not already fixed by the
// environment, in parallel, each bounded by ProbeTimeout. Failures are not
// errors: resolution simply falls back to defaults.
func runProbes(ctx context.Context, env Env) map[string]string {
	out := map[string]string{}
	if env.Probe == nil {
		return out
	}
	unset := func(keys ...string) bool {
		for _, k := range keys {
			if strings.TrimSpace(env.Getenv(k)) != "" {
				return false
			}
		}
		return true
	}
	type job struct {
		name string
		args []string
		fn   func(string) map[string]string
	}
	var jobs []job
	if unset("GOPATH") || unset("GOMODCACHE") || unset("GOCACHE") {
		jobs = append(jobs, job{name: "go", args: []string{"env", "GOPATH", "GOMODCACHE", "GOCACHE"}, fn: func(s string) map[string]string {
			lines := strings.Split(strings.TrimRight(s, "\n"), "\n")
			if len(lines) != 3 {
				return nil
			}
			return map[string]string{"go:GOPATH": lines[0], "go:GOMODCACHE": lines[1], "go:GOCACHE": lines[2]}
		}})
	}
	if unset("npm_config_cache", "NPM_CONFIG_CACHE") {
		jobs = append(jobs, job{name: "npm", args: []string{"config", "get", "cache"}, fn: func(s string) map[string]string {
			return map[string]string{"npm:cache": s}
		}})
	}
	if unset("HOMEBREW_CACHE") {
		jobs = append(jobs, job{name: "brew", args: []string{"--cache"}, fn: func(s string) map[string]string {
			return map[string]string{"brew:cache": s}
		}})
	}
	if unset("HOMEBREW_PREFIX") {
		jobs = append(jobs, job{name: "brew", args: []string{"--prefix"}, fn: func(s string) map[string]string {
			return map[string]string{"brew:prefix": s}
		}})
	}
	var mu sync.Mutex
	var wg sync.WaitGroup
	for _, j := range jobs {
		wg.Add(1)
		go func() {
			defer wg.Done()
			cctx, cancel := context.WithTimeout(ctx, ProbeTimeout)
			defer cancel()
			s, err := env.Probe(cctx, j.name, j.args...)
			if err != nil {
				return
			}
			vals := j.fn(strings.TrimSpace(s))
			mu.Lock()
			for k, v := range vals {
				out[k] = v
			}
			mu.Unlock()
		}()
	}
	wg.Wait()
	return out
}
