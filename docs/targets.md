# Scan targets

The registry lives in `src/targets/registry.rs` (a static table). Each target
has a stable `id`, a display name, a category, a resolved path, the `source` of
that path (`env`, `config`, `tool`, `default`) and optional `notes`. List them
with `sweep targets`; `sweep` with no arguments scans every present target.

Provenance: the 42 targets of the Go prototype (`internal/targets/targets.go`,
ziflex/sweep#1 at `2d31372`) are kept verbatim — ids, names, categories,
notes and order. Additions are listed below.

The registry is **measurement data, not policy**: nothing here says a location
may be deleted. `notes` only records facts that make a size listing misleading
(credentials, history, installed software).

## Additions (Rust)

| id | Path | Source of the location |
|---|---|---|
| `pkg.pnpm.legacy` | `~/.pnpm-store` | pnpm < 7 and installs without `PNPM_HOME` keep the store in the home directory. |
| `pkg.yarn.legacy` | `~/.yarn` (whole directory) | Yarn 1 global installs and shims, Berry global folder. Noted as containing installed packages; `pkg.yarn.berry` is reported **covered** inside it. |
| `pkg.pip` | `PIP_CACHE_DIR`, default `~/Library/Caches/pip` | pip documentation ("Caching"); macOS default from platformdirs. |
| `pkg.bun` | `BUN_INSTALL_CACHE_DIR`, else `$BUN_INSTALL/install/cache`, default `~/.bun/install/cache` | Bun documentation ("Global cache"). |
| `apple.developer` | `~/Library/Developer` (whole directory) | Toolchains, simulators, Xcode data, per-tool data. The Xcode/CoreSimulator targets are reported **covered** inside it, so nothing is counted twice. |

Overlapping targets are handled by the scanner's identity-based overlap
detection (see architecture.md): a nested target is measured as part of the
covering tree and reported with status `covered`.

## Path resolution

Order: **environment variable → configuration file → tool query (only with
`--probe`) → built-in default.** Values from configuration files and tools must
be absolute paths; anything else is ignored.

| Targets | Environment | Configuration file | Tool query (`--probe`) | Default |
|---|---|---|---|---|
| `go.gopath`, `go.modcache`, `go.buildcache` | `GOPATH` (first entry), `GOMODCACHE`, `GOCACHE` | Go env file | `go env GOPATH GOMODCACHE GOCACHE` | `~/go`, `$GOPATH/pkg/mod`, `~/Library/Caches/go-build` |
| `pkg.npm` | `npm_config_cache` / `NPM_CONFIG_CACHE` | `.npmrc` `cache=` | `npm config get cache` | `~/.npm` |
| `pkg.homebrew.cache` | `HOMEBREW_CACHE` | `brew.env` `HOMEBREW_CACHE=` | `brew --cache` | `~/Library/Caches/Homebrew` |
| `pkg.homebrew.prefix` | `HOMEBREW_PREFIX` | — | `brew --prefix` | `/opt/homebrew` |
| `pkg.pnpm` | `npm_config_store_dir`, `PNPM_STORE_DIR`, `$PNPM_HOME/store` | `.npmrc` `store-dir=` | — (a `pnpm` shim may bootstrap via corepack) | `~/Library/pnpm/store` |
| `pkg.yarn`, `pkg.yarn.berry` | `YARN_CACHE_FOLDER`, `YARN_GLOBAL_FOLDER` | — | — (same reason) | `~/Library/Caches/Yarn`, `~/.yarn/berry` |
| `pkg.pip`, `pkg.bun` | see above | — | — | see above |
| `jvm.gradle`, `jvm.maven` | `GRADLE_USER_HOME`, `MAVEN_USER_HOME` | — | — | `~/.gradle`, `~/.m2` (a custom `localRepository` in `settings.xml` is not detected) |
| `rust.cargo`, `rust.rustup` | `CARGO_HOME`, `RUSTUP_HOME` | — | — | `~/.cargo`, `~/.rustup` |
| `unix.cache` | `XDG_CACHE_HOME` | — | — | `~/.cache` |
| `ai.codex.home` | `CODEX_HOME` | — | — | `~/.codex` |
| `ai.claude.home` | `CLAUDE_CONFIG_DIR` | — | — | `~/.claude` |

Empty or whitespace-only environment values count as unset. `~/` and relative
paths are cleaned like Go's `filepath.Clean`.

### Configuration files (read passively, never executed)

Each file is read by `targets::read_config`, which never blocks on special
files and never accepts partial content:

1. `stat` the path, **following symbolic links**: dotfile managers commonly
   symlink `~/.npmrc` and friends, so a link to a regular file is supported.
   The final target must be a regular file; FIFOs, sockets, devices and
   directories are rejected *without being opened*.
2. `open(O_RDONLY | O_NONBLOCK | O_NOCTTY | O_CLOEXEC)`: even if the path is
   swapped for a FIFO or a terminal between the two calls, the open returns
   immediately and cannot acquire a controlling terminal.
3. `fstat` the descriptor: it must still be a regular file with the
   `(dev, ino)` seen in step 1 (descriptor-based check against concurrent
   replacement).
4. Files larger than **1 MiB** are rejected, not truncated; reading stops at
   limit + 1 bytes, so a file that grows past the limit while being read is
   rejected too.
5. Invalid UTF-8 rejects the whole file.

Any rejection, I/O error or malformed content falls back silently to the
next source in the resolution order. Diagnostics never include file contents
or values, and configuration is only parsed, never sourced or executed.

* **Go env file**: `$GOENV` if set (`GOENV=off` disables it), otherwise
  `~/Library/Application Support/go/env` (`os.UserConfigDir()/go/env`, as
  `go env -w` writes it). Lines `KEY=VALUE`; keys `GOPATH`, `GOMODCACHE`,
  `GOCACHE`.
* **npmrc**: `npm_config_userconfig` / `NPM_CONFIG_USERCONFIG`, else
  `~/.npmrc`. Top-level `cache` and `store-dir` keys (section entries are
  ignored), quotes stripped, `~/` expanded. Values containing `${…}`
  (npm's environment interpolation) are not evaluated and therefore ignored.
* **Homebrew** skips both configuration files when a nonempty
  `HOMEBREW_CACHE` supplies their only key. Otherwise read `/etc/homebrew/brew.env`, then
  `$XDG_CONFIG_HOME/homebrew/brew.env` or `~/.homebrew/brew.env`; later files
  win, like Homebrew itself.

Project-level files (`./.npmrc`, `go.work`) are deliberately not read: the
result must not depend on the current directory.

### Tool queries — opt-in (`--probe`)

The Go prototype ran `go`, `npm` and `brew` by default. Those programs are not
guaranteed to be read-only: `go env` can download a toolchain when
`GOTOOLCHAIN` asks for a newer one, `npm` can write logs and update-notifier
state, `brew` can auto-update. Because the task requires that executable probing
whose read-only behaviour cannot be established is explicit opt-in, **no
process is started unless `--probe` is given** (`sweep`, `scan`, `targets`).
`--no-probe` is accepted as a hidden no-op for compatibility with the
prototype.

With `--probe`, a query runs only when environment and configuration do not
already fix the answer, and:

* runs in parallel with the other queries, each limited to **3 s**, with stdin
  and stderr closed; standard output over **64 KiB is rejected** (not
  truncated) and must be valid UTF-8;
* runs with working directory `/` (no project `go.mod`/`.npmrc` influence) and
  `GOTOOLCHAIN=local`, `HOMEBREW_NO_AUTO_UPDATE=1`, `HOMEBREW_NO_ANALYTICS=1`,
  `HOMEBREW_NO_ENV_HINTS=1`, `npm_config_update_notifier=false`,
  `NO_UPDATE_NOTIFIER=1`;
* must exit successfully and print absolute paths; anything else falls back to
  the default.

**Lifecycle guarantees** (enforced and tested in `targets::probe`):

* no helper thread: the calling thread multiplexes the non-blocking output
  pipe, the deadline and the CLI's cancellation token with `poll(2)` in steps
  of at most 10 ms, so Ctrl+C during discovery stops probes promptly;
* each tool leads its own process group; on exit, timeout, oversized output or
  cancellation the whole group is killed with `SIGKILL`, while the tool is
  still unreaped so the group id cannot belong to an unrelated process;
* the tool is always reaped before the call returns;
* a background descendant that keeps standard output open cannot delay the
  answer: the tool's exit is detected directly, the group is killed and the
  pipe is closed.

**Best effort only:** a descendant that leaves the process group (`setsid`,
daemonising) survives and may keep running; it can no longer hold `sweep`,
but `sweep` cannot stop it. Whatever a tool writes to disk while running is
outside `sweep`'s control. The only enforceable guarantee is that **no tool
runs without `--probe`**; the measures above reduce but cannot eliminate side
effects of third-party tools, which is why probing is opt-in. `binary_runs_no_tools_without_probe`
(`tests/cli.rs`) puts logging fake `go`/`npm`/`brew`/`pnpm`/`yarn` executables
on `PATH` and asserts none runs without `--probe`.

## Presence

Missing targets are not errors: `sweep targets` shows `missing`, `sweep scan`
omits them and reports how many were skipped (`targets_not_present`).
Presence is decided by root resolution on the scanner's pool (cancellable,
never on the CLI thread): every default target is passed to the scanner, and
the ones that resolve as missing are reported as not present rather than as
incomplete. If none exists, `sweep scan` reports "nothing to scan". A target
that exists but cannot be examined (privacy protection) is `inaccessible`,
which is different from absent, and is still scanned so the report says why.

## Codex and Claude locations — verification

Carried over from the prototype (sources: OpenAI's Codex documentation —
`CODEX_HOME` defaults to `~/.codex`, `config.toml`, `auth.json` "treat like a
password", history file; Anthropic's Claude Code documentation — `~/.claude` by
default, relocatable with `CLAUDE_CONFIG_DIR`, settings files, session
transcripts under `projects/`, `cleanupPeriodDays` retention; and the local
machine, names and sizes only, no file contents read).

These directories mix credentials, configuration, memories, conversation
history, databases and caches. They are registered as measurement targets with
an explicit caution note and **must not be treated as disposable as a whole**;
per-item classification is future work.

## Locations that need care

* `~/Library/Containers`, `~/Library/Group Containers`, `~/Library/Mail`,
  `~/Library/Messages`, `~/Library/Application Support/MobileSync`: protected by
  macOS privacy controls; see [accounting.md](accounting.md). Only metadata is
  read.
* `~/Library/CloudStorage`: File Provider mounts; listing can be slow and can
  touch the network. Placeholders report logical size without local allocation.
* `/private/var/folders`: per-user temp/cache trees of *all* users; other users'
  directories are reported as inaccessible without elevated privileges, which
  `sweep` never requests.
* `~/Library/Developer`: contains device support data and simulator runtimes
  that Xcode will download again, but also user settings and archives that it
  will not; size only.
