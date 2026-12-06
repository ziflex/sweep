# Scan targets

The registry lives in `internal/targets/targets.go`. Each target has a stable
`id`, a display name, a category, a resolved path, the `source` of that path
(`env`, `tool`, `default`) and optional `notes`. List them with `sweep targets`.

The registry is **measurement data, not policy**: nothing here says a location
may be deleted. `notes` only records facts that make a size listing misleading
(credentials, history, installed software).

## Path resolution

Order: environment variable → read-only tool query → built-in default.

| Targets | Environment | Tool query | Default |
|---|---|---|---|
| `go.gopath`, `go.modcache`, `go.buildcache` | `GOPATH` (first entry), `GOMODCACHE`, `GOCACHE` | `go env GOPATH GOMODCACHE GOCACHE` | `~/go`, `$GOPATH/pkg/mod`, `~/Library/Caches/go-build` |
| `pkg.npm` | `npm_config_cache` / `NPM_CONFIG_CACHE` | `npm config get cache` | `~/.npm` |
| `pkg.homebrew.cache`, `pkg.homebrew.prefix` | `HOMEBREW_CACHE`, `HOMEBREW_PREFIX` | `brew --cache`, `brew --prefix` | `~/Library/Caches/Homebrew`, `/opt/homebrew` |
| `pkg.pnpm` | `npm_config_store_dir`, `PNPM_STORE_DIR`, `$PNPM_HOME/store` | — (a `pnpm` shim may bootstrap via corepack) | `~/Library/pnpm/store` |
| `pkg.yarn`, `pkg.yarn.berry` | `YARN_CACHE_FOLDER`, `YARN_GLOBAL_FOLDER` | — (same reason) | `~/Library/Caches/Yarn`, `~/.yarn/berry` |
| `jvm.gradle`, `jvm.maven` | `GRADLE_USER_HOME`, `MAVEN_USER_HOME` | — | `~/.gradle`, `~/.m2` (a custom `localRepository` in `settings.xml` is not detected) |
| `rust.cargo`, `rust.rustup` | `CARGO_HOME`, `RUSTUP_HOME` | — | `~/.cargo`, `~/.rustup` |
| `unix.cache` | `XDG_CACHE_HOME` | — | `~/.cache` |
| `ai.codex.home` | `CODEX_HOME` | — | `~/.codex` |
| `ai.claude.home` | `CLAUDE_CONFIG_DIR` | — | `~/.claude` |

Tool queries only run when the environment does not already fix the answer, run in
parallel, are limited to 3 s each, have stdin closed, and fail soft to the default.
Skip them with `--no-probe`.

Missing targets are not errors: `sweep targets` shows `missing`, `sweep scan`
omits them and reports how many were skipped. A target that exists but cannot be
examined (privacy protection) is `inaccessible`, which is different from absent.

## Codex and Claude locations — verification

Sources: OpenAI's Codex documentation (configuration/authentication pages:
`CODEX_HOME` defaults to `~/.codex`; `config.toml`; `auth.json` "treat like a
password"; history file), Anthropic's Claude Code documentation (`~/.claude` by
default, relocatable with `CLAUDE_CONFIG_DIR`; settings files; session
transcripts under `projects/`; `cleanupPeriodDays` retention), and the local
machine used for development (names and sizes only; no file contents were read).

Local evidence:

* `~/.codex` contains `auth.json`, `config.toml`, `sessions/`, `memories*`,
  several SQLite databases (`thread_history_*`, `state_*`, `logs_*`), `cache/`,
  `skills/`, `plugins/`, `rules/`, `worktrees/`. The largest items by far were
  `sessions/` (≈ 1.5 GB) and the thread-history database (≈ 1.2 GB).
* `~/.claude` contains `settings`/`policy-limits` files, `projects/` (session
  transcripts, the largest item), `plugins/`, `file-history/`, `backups/`,
  `shell-snapshots/`, `plans/`, `cache/`; the companion `~/.claude.json` lives
  next to it, not inside it.
* Desktop/app data exists under `~/Library/Application Support/{Claude,Codex}`
  and caches under `~/Library/Caches/{claude-cli-nodejs,com.openai.codex,...}`.

Conclusion: these directories mix credentials, configuration, memories,
conversation history, databases and caches. They are registered as measurement
targets with an explicit caution note and **must not be treated as disposable as
a whole**; per-item classification is future work. Third-party descriptions of
subdirectory layout (e.g. which folders retention sweeps clean) disagree and were
not relied upon.

## Locations that need care

* `~/Library/Containers`, `~/Library/Group Containers`, `~/Library/Mail`,
  `~/Library/Messages`, `~/Library/Application Support/MobileSync`: protected by
  macOS privacy controls; see [accounting.md](accounting.md). Only metadata is read.
* `~/Library/CloudStorage`: File Provider mounts; listing can be slow and can touch
  the network. Placeholders report logical size without local allocation.
* `/private/var/folders`: per-user temp/cache trees of *all* users; other users'
  directories are reported as inaccessible without elevated privileges, which
  `sweep` never requests.
