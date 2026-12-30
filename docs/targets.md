# Scan targets

The registry lives in `src/targets/registry.rs`: one static table per
platform, chosen at run time (47 targets on macOS, 26 on [Linux](#linux)).
Each target has a stable `id`, a display name, a category, a resolved path,
the `source` of that path (`env`, `config`, `tool`, `default`) and optional
`notes`. List them with `sweep targets`; `sweep` with no arguments scans
every present target.

Provenance: the 42 targets of the Go prototype (`internal/targets/targets.go`,
ziflex/sweep#1 at `2d31372`) are kept verbatim in the macOS table — ids,
names, categories, notes and order. Additions are listed below.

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

Each resolution pass captures just the registry's allowlist of environment
names once. The first nonempty trimmed value in precedence order wins.
Whitespace-only values count as unset. Target paths use lexical cleaning
like Go's `filepath.Clean`. Only the npm parser below expands `~/`.
An applicable non-UTF-8 variable or a relative target leaves an evidence gap
even when exploration finds a fallback. HOME is a native path and must be
absolute for qualification. Sweep assumes the process environment is stable
during capture. It neither enumerates the environment nor takes an atomic
system snapshot.

### Discovery without a home

With [explicit paths](cli.md#home-and-explicit-paths), `artifacts`, `plan`
and `explore` still resolve locations for classification. If `HOME` is
unset, empty or relative, Sweep omits defaults and file reads that depend
on it. It never searches for a replacement home. In particular, a local
`.npmrc` or `.config` directory cannot become user configuration by accident.

Independent settings still apply in the usual order. For example,
`NPM_CONFIG_USERCONFIG` can select a file, and an absolute cache path in it
still works. A value starting with `~/` needs a home. On Linux, an absolute
`XDG_CONFIG_HOME` can select `user-dirs.dirs`, where absolute entries still
work and entries starting with `$HOME/` need a home. Sweep preserves native
home bytes when joining paths to the text read from these files.

Probes remain opt-in and planning stays passive. A lower priority answer
can help classification even when Sweep could not check a user file.
The missing input remains a [gap in live evidence](qualification.md#registry-comparison).
It does not change the coverage of the requested scan.

### Configuration files (read passively, never executed)

* **Go** uses `GOENV` (`off` disables the file), otherwise
  `~/Library/Application Support/go/env` on macOS and
  `$XDG_CONFIG_HOME/go/env` or `~/.config/go/env` on Linux. The first exact
  `KEY=VALUE` for each applicable Go key wins, verbatim. The derived module
  cache depends on the first GOPATH entry when GOMODCACHE has no answer.
  Go also splits its default `~/go`, so a colon in `HOME` ends that entry.
* **npm and pnpm** share `npm_config_userconfig` / `NPM_CONFIG_USERCONFIG`,
  otherwise `~/.npmrc`. Use the last top-level `cache` and `store-dir`
  assignments before the first section. Strip matching quotes and expand
  `~/`. As in npm, the text after `~/` can be absolute: `~//cache` means
  `/cache`, unlike in [Sweep's own arguments](cli.md#home-and-explicit-paths).
  Do not evaluate `${…}` interpolation.
* **Homebrew** uses the last literal `HOMEBREW_CACHE` assignment. A nonempty
  environment answer skips both brew files and affects no other file.
  Otherwise check `$XDG_CONFIG_HOME/homebrew/brew.env` or
  `~/.homebrew/brew.env` first. A usable user answer shadows
  `/etc/homebrew/brew.env`. A failed user read leaves a gap even if the
  system file supplies a fallback. `$HOMEBREW_PREFIX/etc/homebrew/brew.env`
  is not read.
* **`user-dirs.dirs`** (Linux only) is `$XDG_CONFIG_HOME/user-dirs.dirs` or
  `~/.config/user-dirs.dirs`; see [Personal folders](#personal-folders).

Each file is observed at most once per pass, only if at least one key
remains applicable. A shadowed key contributes no dependency. An explicit
relative configuration selector can still serve discovery from the working
directory, but cannot establish live evidence. No project files, global
npmrc or additional tool settings are searched. These rules describe
Sweep's supported subset. They do not predict every external tool version.

### Configuration read contract

Discovery reads configuration files through one portable walk,
`targets/walk.rs`, over a small seam of metadata calls implemented by
`platform/darwin/config.rs` (discovery and live observation) and
`platform/linux/config.rs` (discovery), and the same bounded reader in
`targets/file.rs` as `targets::read_config`.

The separate [application browser](architecture.md#application-records)
uses these descriptor operations for explicitly selected locations. It
requires scan-bound paths and refuses all links. It never runs probes.

1. Bind the absolute path component by component. Open directory prefixes
   without following any link (macOS: `O_DIRECTORY | O_NOFOLLOW_ANY`;
   Linux: `openat2` with `O_PATH` and `RESOLVE_NO_SYMLINKS`, which never
   mounts an untriggered automount point and needs search permission only),
   compare their descriptor identities and use no-follow metadata relative
   to the verified parent (Linux: `statx` with `AT_SYMLINK_NOFOLLOW |
   AT_NO_AUTOMOUNT`). On Linux a prefix on autofs or carrying
   `STATX_ATTR_AUTOMOUNT` is never bound through, because a lookup inside
   it could mount a filesystem: the read is incomplete and discovery falls
   back with an evidence gap. autofs reports no birth time, so its
   directories could not bind before this check either. For this contract alone, read and recheck link
   destinations including linked ancestors and macOS's `/etc`. Process
   each destination before its suffix. An absent suffix below a verified
   directory can establish absence. A missing link destination, failed
   traversal, cycle or unresolved parent cannot. Bound each walk to 512
   steps and 32 links, with path and individual link inputs shorter than
   the platform's limit (macOS `MAXPATHLEN`, Linux `PATH_MAX`, 4096 bytes).
2. Require a regular leaf and recheck its metadata immediately before
   descriptor-relative read-only open with `O_NONBLOCK | O_NOCTTY |
   O_NOFOLLOW | O_CLOEXEC` (Linux: `openat2` with `RESOLVE_NO_SYMLINKS`).
   Reject observed devices, sockets, FIFOs and directories before opening
   the leaf. Check the descriptor before reading and again after reading.
   Verify identity including birth time, type, mode, link count, size,
   allocation and change and modification times. Ignore access time and
   unrelated directory bookkeeping changes. A filesystem that does not
   report a birth time (Linux `statx` without `STATX_BTIME`) cannot bind:
   the read is incomplete and discovery falls back with an evidence gap.
   A reported birth time of exactly the epoch is a birth time. On Linux
   the returned mask tells the two apart, as on images built with zeroed
   inode times. macOS `stat` cannot, so a zero there stays missing.
3. Reject files above **1 MiB** and read in chunks of at most 64 KiB with
   one extra byte of capacity to detect growth. Reject length mismatches
   and invalid UTF-8. Repeat the path observation including links and
   absence. Reject observable changes without retry or weaker fallback.
   Check cancellation between steps, chunks and batches of lines.
4. Use only supported location keys. A supported file can contain unrelated
   sensitive material, including credentials. Temporary buffers hold the
   complete bounded file and are dropped after parsing each file. There is
   no secure-erasure guarantee. Retain location paths and source evidence,
   never raw contents, unrelated settings or file-content fingerprints.
   The existing target path display rules still apply. Diagnostics contain
   no configuration text.

These checks assume ordinary concurrent edits and a filesystem reporting
reliable metadata. They cannot prove byte stability, catch every transient
replacement or interrupt a blocked kernel call. macOS's
[open flags](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/sys/fcntl.h)
and [open implementation](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/vfs/vfs_vnops.c)
provide no regular-file-only atomic open here. A substituted link cannot
redirect the final open. Direct device substitution after the last type
check could still cause an open side effect before descriptor rejection.
Do not assume safety against a hostile namespace. Failed checks leave
[qualification](qualification.md#registry-comparison) incomplete even if
discovery can display a fallback.

A fallback is disclosed. When a file that was found or selected supplies
no answer (the read was abandoned or its setting is unsupported), every
command that resolves targets prints one line on stderr naming the
affected targets and the reason. The [explorer](tui.md#scan-diagnostics)
shows the list under Diagnostics and prints the current scan's warning
after restoring the terminal. A cancelled rescan retains the previous
scan's warning. `sweep targets` also marks each row with
`[not read: REASON]` and adds [`discovery_gap`](json-output.md#kind-targets-sweep-targets)
to its JSON. The exit status does not change. A lower priority answer does
not hide the gap, because the unread file could have overridden it. A
missing home or an unusable environment value is an
[omission](#discovery-without-a-home), not a failed read, and is not
reported this way.

### Tool queries — opt-in (`--probe`)

The Go prototype ran `go`, `npm` and `brew` by default. Those programs are not
guaranteed to be read-only: `go env` can download a toolchain when
`GOTOOLCHAIN` asks for a newer one, `npm` can write logs and update-notifier
state, `brew` can auto-update. Only `--probe` permits these queries.
They apply to `targets`, default-target scans, `artifacts` and exploration.
Explicit `scan` paths and `files` skip discovery. Planning and live
inspection resolve locations passively. The hidden `--no-probe` overrides
`--probe`. See the [command reference](cli.md#options).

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

**Probe supervision** (tested in `targets::probe` and `tests/probe_pty.rs`)

* The supervisor checks discovery and process cancellation before and
  immediately after launching a tool. It monitors both while polling the
  non-blocking output pipe in steps of at most 10 ms, without a helper thread.
* Each tool leads its own process group. On exit, timeout, oversized output
  or cancellation, the supervisor sends `SIGKILL` to the group while the
  unreaped tool still reserves its group ID. It reaps the direct child
  before returning. If the kernel cannot report exit without reaping, the
  supervisor skips any group signal after reaping to avoid a reused ID.
* A background descendant holding standard output open cannot delay the
  answer. The supervisor detects the tool's exit directly and closes the pipe.

Cancelling or replacing an explorer scan stops that generation's tools.
Retry starts with a fresh token. Ordinary shutdown closes admission and
requests cancellation before waiting up to one second for all admitted
supervisors together. A blocked configuration read cannot delay this wait.

**Forced exit can leave tools running.** A second termination signal or
a signal during the pending Sweep report wait forces exit 130 after bounded
terminal restoration and any required summary. It bypasses the ordinary
probe wait. A rapid TERM and HUP can leave the tool and workers alive
even in their original group.

**Best effort only:** a descendant that leaves the process group (`setsid`,
daemonising) survives and may keep running; it can no longer hold `sweep`,
but `sweep` cannot stop it. Whatever a tool writes to disk while running is
outside `sweep`'s control. The only enforceable guarantee is that **no tool
runs without `--probe`**; the measures above reduce but cannot eliminate side
effects of third-party tools, which is why probing is opt-in. `binary_runs_no_tools_without_probe`
(`tests/cli.rs`) puts logging fake `go`/`npm`/`brew`/`pnpm`/`yarn` executables
on `PATH` and asserts none runs without `--probe`.

## Linux

The Linux table keeps the ids of locations that mean the same thing as on
macOS (same name and category), changes the defaults that differ, and adds
the XDG base directories and the system temporary directories. It has no
`macos.*`, `apple.*`, `personal.*` or `cloud.*` target and no
`macOS caches` category.

| id | Environment | Configuration file | Tool query (`--probe`) | Default | Source |
|---|---|---|---|---|---|
| `unix.config` | `XDG_CONFIG_HOME` | — | — | `~/.config` | `xdg-basedir` |
| `unix.data` | `XDG_DATA_HOME` | — | — | `~/.local/share` | `xdg-basedir` |
| `unix.state` | `XDG_STATE_HOME` | — | — | `~/.local/state` | `xdg-basedir` |
| `unix.cache` | `XDG_CACHE_HOME` | — | — | `~/.cache` | `xdg-basedir` |
| `pkg.npm` | as on macOS | `.npmrc` `cache=` | `npm config get cache` | `~/.npm` | as on macOS |
| `pkg.pnpm` | `npm_config_store_dir`, `PNPM_STORE_DIR`, `$PNPM_HOME/store` | `.npmrc` `store-dir=` | — | `$XDG_DATA_HOME/pnpm/store` | `pnpm-source` |
| `pkg.pnpm.legacy` | — | — | — | `~/.pnpm-store` | as on macOS |
| `pkg.yarn` | `YARN_CACHE_FOLDER` | — | — | `$XDG_CACHE_HOME/yarn` | `yarn1-source` |
| `pkg.yarn.berry`, `pkg.yarn.legacy` | as on macOS | — | — | `~/.yarn/berry`, `~/.yarn` | as on macOS |
| `pkg.pip` | `PIP_CACHE_DIR` | — | — | `$XDG_CACHE_HOME/pip` | `pip-source` |
| `pkg.bun` | as on macOS | — | — | `~/.bun/install/cache` | as on macOS |
| `pkg.homebrew.cache` | `HOMEBREW_CACHE` | `brew.env` | `brew --cache` | `$XDG_CACHE_HOME/Homebrew` | `homebrew-source` |
| `pkg.homebrew.prefix` | `HOMEBREW_PREFIX` | — | `brew --prefix` | `/home/linuxbrew/.linuxbrew` | `homebrew-source` |
| `jvm.gradle`, `jvm.maven`, `rust.cargo`, `rust.rustup` | as on macOS | — | — | as on macOS | as on macOS |
| `go.gopath`, `go.modcache` | as on macOS | Go env file | `go env …` | `~/go`, `$GOPATH/pkg/mod` | as on macOS |
| `go.buildcache` | `GOCACHE` | Go env file | `go env …` | `$XDG_CACHE_HOME/go-build` | `go-source` |
| `ai.codex.home`, `ai.claude.home` | as on macOS | — | — | `~/.codex`, `~/.claude` | as on macOS |
| `ai.claude.cli-cache` | — | — | — | `$XDG_CACHE_HOME/claude-cli-nodejs` | `env-paths-source` (observed for Claude Code) |
| `tmp.tmp` | — | — | — | `/tmp` | `fhs` |
| `linux.var-tmp` | — | — | — | `/var/tmp` | `fhs` |

`$XDG_CACHE_HOME` stands for the variable when it holds an absolute path,
else `~/.cache` (and likewise `$XDG_DATA_HOME`, `~/.local/share`;
`$XDG_CONFIG_HOME`, `~/.config`; `$XDG_STATE_HOME`, `~/.local/state`).
macOS's `tmp.var-tmp` is not reused: its classification cites macOS
conventions, so `/var/tmp` has its own id.

**XDG values.** The XDG Base Directory specification makes a relative
value invalid. Sweep then uses the default and records an evidence gap
(`invalid_environment`), as for a non-UTF-8 value; empty and
whitespace-only values count as unset. Tools differ here, which is why it
is a gap: Go reports an error and disables its build cache, pip ignores the
value, pnpm and Homebrew use it as given. A tool variable that shadows the
base directory (`GOCACHE`, `PIP_CACHE_DIR`, …) leaves no gap. macOS's
`unix.cache` keeps the prototype's behaviour (a relative value is kept and
leaves a gap).

### Personal folders

Personal folders are **context locations**: places the platform names that
classification can anchor at, never scan roots and never listed by
`sweep targets`. Linux has six, resolved only from `user-dirs.dirs`
(`XDG_DESKTOP_DIR`, `XDG_DOWNLOAD_DIR`, `XDG_DOCUMENTS_DIR`,
`XDG_MUSIC_DIR`, `XDG_PICTURES_DIR`, `XDG_VIDEOS_DIR`, as `xdg.desktop`,
`xdg.download`, …). No English default (`~/Downloads`) is ever assumed:
an entry the file does not establish has no location. macOS has none.

The file is read through the configuration read contract and parsed as
`xdg-user-dir-lookup.c` of xdg-user-dirs 0.20 reads it (`xdg-user-dirs`):
511-byte line pieces, leading blanks, `XDG_<TYPE>_DIR`, blanks, `=`, blanks,
then a double-quoted value starting with `$HOME/` (joined to the home
directory) or `/`, with backslash escapes; the last such line wins. Sweep
is stricter where a shell would read the line differently: one assignment
to the entry with an unquoted, `${HOME}`, `~`, relative, unterminated or
NUL-containing value, or with text after the closing quote, makes the entry
unsupported (an evidence gap, no location). A value equal to the home
directory (`"$HOME/"`) is how `xdg-user-dirs-update` disables an entry: no
location and no gap.

### Linux sources

| Key | Status | Source | Revision | What it establishes |
|---|---|---|---|---|
| `xdg-basedir` | documented | XDG Base Directory Specification | 0.8 (not re-fetched here: the specification host is outside this environment's network) | `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_STATE_HOME`, `XDG_CACHE_HOME`, their defaults, and that relative values are invalid. |
| `xdg-user-dirs` | source-confirmed | xdg-user-dirs 0.20 release tarball (SHA-256 `b8e34286278f4fef3e1bfe9685c395ccc0eb50c14d3a2fb4953dd00fbfd3af39`) | `src/xdg-user-dir-lookup.c` L66–84 (file location), L100–161 (parser); README L20 (`$HOME/` disables) | The file location and syntax above. |
| `go-source` | source-confirmed | golang/go | `go1.27.5` (`f5502b774a978526436e7e00b1ddcdd37467d183`): `src/os/file.go` L495–497, L528–538 (`UserCacheDir`), L581–591 (`UserConfigDir`); `src/cmd/go/internal/cache/default.go` L82–99 (`GOCACHE`); `src/cmd/go/internal/cfg/cfg.go` L344–359 (`GOENV`) | `$XDG_CACHE_HOME/go-build`, `$XDG_CONFIG_HOME/go/env`; a relative value is an error (the build cache is then off and no env file is read). |
| `pnpm-source` | source-confirmed | pnpm/pnpm | v12.30.1 (`10cf4b1edaee08df8578e4fe84a60e9a42dfcd12`) `pnpm/crates/config/src/defaults.rs` L96–105, L126–130; v11.29.1 (`ad7b6d05b7444c5ecc4044be0bd7c2c385911709`) `config/reader/src/dirs.ts` L54–79 | `${PNPM_HOME:-$XDG_DATA_HOME/pnpm}/store`, versioned subdirectories inside. |
| `yarn1-source` | source-confirmed | yarnpkg/yarn | `v1.22.22` (`740c38c3a962c30ddb344a919bbfb7065620714b`): `src/util/user-dirs.js` L7, L30–35; `src/config.js` L431 | `$XDG_CACHE_HOME/yarn` (with `v6` inside) for non-root users. |
| `pip-source` | source-confirmed | pypa/pip, vendored platformdirs 4.12.4 | `26.3.1` (`b95c41a579e8dd1cbe06fd2ecd290599acd77d08`): `src/pip/_vendor/platformdirs/_xdg.py` L56–57, L158–160 | `$XDG_CACHE_HOME/pip` when absolute, else `~/.cache/pip`. |
| `homebrew-source` | source-confirmed | Homebrew/brew, Homebrew/install | brew `7.0.21` (`013bf00d550d9645bbbb3bc62071157d5069ec9f`): `Library/Homebrew/utils/os.sh` L39, L60–62, `bin/brew` (`brew.env` order); install `6e00322e1cb8d4a9f048a35857771ab8a3f4eb00` `install.sh` L204–205 | Prefix `/home/linuxbrew/.linuxbrew`, cache `$XDG_CACHE_HOME/Homebrew`, `brew.env` locations. |
| `env-paths-source` | source-confirmed | sindresorhus/env-paths | v4.0.0 (`c3c0dd464c268a99a28feeaec54c54d0a12c4291`) `index.js` L43 | `$XDG_CACHE_HOME/<name>-nodejs`. That Claude Code uses it with the name `claude-cli` is an observation of its directory name only. |
| `fhs` | documented | Filesystem Hierarchy Standard 3.0, §3.18 `/tmp`, §5.15 `/var/tmp` | 3.0 (not re-fetched) | Both are temporary directories shared by all users; `/var/tmp` is kept across reboots. |

## Presence

Missing targets are not errors: `sweep targets` shows `missing`, `sweep scan`
omits them and reports how many were skipped (`targets_not_present`).
Presence is decided by root resolution on the scanner's pool (cancellable,
never on the CLI thread): every default target is passed to the scanner, and
the ones that resolve as missing are reported as not present rather than as
incomplete. If none exists, `sweep scan` reports "nothing to scan". A target
that cannot be examined (for example due to access restrictions) is `inaccessible`,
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
the [classification rules](classification.md#rule-inventory) describe supported layouts.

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
