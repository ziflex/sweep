# Codex storage (CLI and desktop application)

Findings for the Codex CLI and the Codex desktop application, which share
one home directory. Method, environment and privacy rules:
[README.md](README.md). Evidence keys: [sources.md](sources.md).

* **Source**: `openai/codex` @ `342ed2d7` (`codex-rs`), key `codex-source`
  (source-confirmed for that revision). Paths below are crate-relative.
  **No release is established to correspond to it** (Task 4b, read-only
  GitHub API): the tag `rust-v0.174.0-alpha.17` points at `097a2c3`, not
  at the pinned commit; the pinned commit is 381 commits ahead of the tag
  and the histories have diverged; and `core/src/shell_snapshot.rs`
  differs between the two. Names that the bundled `codex-cli
  0.174.0-alpha.17` created in an uncontrolled experiment matching this
  source never establish a correspondence.
* **Experiments**: key `codex-experiment` (uncontrolled-observation), the
  bundled CLI with `HOME` and `CODEX_HOME` set to an empty scratch
  directory; isolation was not established
  ([README.md](README.md#experiment-isolation)), so it supports layout
  only.
* **Host listing**: names only, under the developer's `~/.codex` and
  `~/Library/...`; key `host-observation` (unverified). Nothing below rests
  on it alone unless stated.
* **Version applicability**: `Pinned` to the commit above with an
  *unestablished* correspondence: the behaviour read describes that
  revision and qualifies no release (`NoReleaseCorrespondence`), so every
  Codex policy is at most `conditional` and none is `native`. A release
  tag, a release manifest or build provenance that names the revision
  would be needed (an `Established` correspondence, with that record
  inventoried as its basis). Nothing is generalized across releases:
  Codex is pre-1.0 and changes its on-disk layout between releases
  (several database files carry a schema number in their name, and the
  host shows an older worktree layout).

## Home resolution

| Fact | Evidence |
|---|---|
| `CODEX_HOME` overrides the home; when set it must already exist (the CLI refuses a missing one). Default `~/.codex`. | source: `utils/home-dir/src/lib.rs` (`find_codex_home`); experiment (unset → refused) |
| `CODEX_SQLITE_HOME` (or `sqlite_home` in `config.toml`) moves the SQLite databases out of the home. | source: `state/src/lib.rs` (`SQLITE_HOME_ENV`), `core/src/config` |
| The CLI and the desktop application use the same home. | host-observation (desktop-only names appear in `~/.codex`); source (the desktop settings `git-worktree-root`, `worktree-auto-cleanup-*` are read by the shared `worktree` crate) |

Classification consequence: every rule below is anchored to the registered
location `ai.codex.home` (`$CODEX_HOME`, default `~/.codex`). A moved
database directory (`CODEX_SQLITE_HOME`) is not recognized and resolves to
`unknown`.

## Lifecycle by family

Columns: **Creator** (who writes it), **Authority** (authoritative state vs
derived data), **Tool cleanup** (what Codex itself removes), **Loss if
removed outside the tool**, **Run-time validation** a planner would need.

### Threads and history

| Entry | Creator / authority | Tool cleanup | Loss if removed outside the tool | Validation | Evidence | Rule → policy |
|---|---|---|---|---|---|---|
| `sessions/YYYY/MM/DD/rollout-*.jsonl` | Every session appends its rollout (the full thread record). Authoritative. | None by age. *Archive* moves a rollout to `archived_sessions/`; *delete* removes the rollouts and then the database rows under a per-thread lifecycle lock, refusing while a writer holds the thread. Rollout compression rewrites files by rename. | Thread history, resume, and the thread rows of `state_5.sqlite` become dangling. | No live writer (`thread-writer-locks/`), app stopped. Use the app's archive/delete. | source: `rollout/src/lib.rs`, `thread-store/src/local/{archive_thread,delete_thread}.rs`, `rollout/src/writer_lock.rs` | `codex.sessions` → `ai.transcripts` (retain, coordinated) |
| `archived_sessions/` | Archive operation (a move). Authoritative. | Same delete path as above. | As above. | As above. | source | `codex.archived-sessions` → `ai.transcripts` |
| `session_index.jsonl` (+ `.lock`) | Index of thread names. Derived but not rebuilt from rollouts in the code read. | None. | Thread names in pickers. | App stopped. | source: `rollout/src/session_index.rs` | — (`unknown`) |
| `thread-writer-locks/` | One lock per live thread writer (+ `.coordination.lock`). Runtime coordination. | Released by the writer. | A running session can lose exclusion. | Never while a session runs. | source: `rollout/src/writer_lock.rs` | — |
| `history.jsonl` | Prompt history (one line per submitted message). Authoritative. | Trimmed to `history.max_bytes` when configured. | Prompt recall. | — | source: `message-history/src/lib.rs` | `codex.history` → `ai.prompt-history` (retain, unsupported) |

### Databases

All databases use WAL journaling (except on network filesystems), so each
`X.sqlite` may have `X.sqlite-wal` and `X.sqlite-shm` siblings that are
part of the same database. Removing the main file and not its WAL (or the
reverse) corrupts or silently loses recent transactions; removing any of
them while a process has the database open is unsafe. On corruption at
start-up, Codex backs up the damaged file and rebuilds a fresh one
(`backup_runtime_db_for_fresh_start`), except the thread-history database,
which reports itself unavailable instead.

| Entry | Content | Tool cleanup | Loss | Evidence | Rule → policy |
|---|---|---|---|---|---|
| `state_5.sqlite` | Thread metadata, projects, sections, attachments. Partly backfilled from rollouts, but holds more than the rollouts do. | Rebuilt empty on corruption. | Thread organization, projects, metadata not in rollouts. | source: `state/src/sqlite.rs` | `codex.state-db` → `codex.state-db` (retain, coordinated) |
| `logs_2.sqlite` | Structured logs. | **Ten-day retention** with background reclamation. | Diagnostic history. | source: `state/src/runtime/logs_maintenance.rs` | `codex.logs-db` → `codex.logs-db` (conditional, unsupported) |
| `goals_1.sqlite`, `memories_1.sqlite`, `memories_v2_1.sqlite` | Goals and the memory pipeline's state. | Rebuilt on corruption; memories reset by `codex debug clear-memories`. | Goals, memory pipeline state. | source | — (`unknown`) |
| `queue_1.sqlite` | Durable queue of user messages not yet delivered. | — | Undelivered messages. | source | — |
| `thread_history_1.sqlite` | Thread history store. **Not rebuilt** on corruption. | — | Thread history. | source | — |
| `sqlite/` (`codex.db`, `*-dev.db`, summaries) | Desktop application databases. | Unknown. | Unknown. | host-observation (names) | — |

Schema numbers in file names (`_5`, `_2`, `_1`) change between releases;
older numbered files can remain after an upgrade. Whether they are still
read was not established, so they stay `unknown`.

### Worktrees

| Fact | Evidence |
|---|---|
| Root: `$CODEX_HOME/worktrees`, or the absolute desktop setting `git-worktree-root`. | source: `worktree/src/settings.rs` |
| Layout: `<4-hex bucket>/<repository name>`; on macOS a `.metadata_never_index` marker. | source: `worktree/src/paths.rs`, `worktree/tests/worktree.rs` |
| Ownership: `codex-thread.json` in the worktree's *Git metadata* (`.git/worktrees/<id>/`), naming the owning thread. | source: `worktree/src/metadata.rs` |
| Desktop auto-cleanup (`worktree-auto-cleanup-enabled`) keeps the newest worktrees (`worktree-keep-count`, default 15). The CLI does not auto-clean. | source: `worktree/src/settings.rs` |
| Removal (`WorktreeManager::remove`) refuses the current directory, **refuses when ignored files exist** (`git ls-files --others --ignored`), then runs `git worktree remove` and deletes an empty bucket. | source: `worktree/src/lib.rs` (`WorktreeManager::remove`) |
| The host shows named directories containing `.codex-worktree-name`, not hex buckets: the layout depends on the version that created the worktree. | host-observation |

A worktree is a full checkout: removing it outside Git loses uncommitted
and untracked work, leaves stale administrative entries in the main
repository (`git worktree prune` repairs them), and can strand the branch.
Classification: `codex.worktrees` → `ai.worktrees` (conditional, with
`git-worktree-clean`, `repository-ownership-established`,
`no-active-session`). The policy `covers` the nested `.git` file and
project structure, so a worktree's own `Cargo.toml` or `package.json` does
not make it `unknown`; protected content inside it still dominates.

### Temporary and runtime data

| Entry | Lifecycle | Evidence | Rule → policy |
|---|---|---|---|
| `tmp/arg0-macos/codex-arg0<random>/{.lock, apply_patch, applypatch}` | Per-process helper aliases placed on `PATH`, guarded by a lock. Created by *any* invocation (even `--version`); a later invocation removes directories whose lock is free. A running process depends on its own directory. | source: `core/src/config/permissions.rs`; experiment | `codex.tmp` → `ai.session-runtime` (conditional, coordinated) |
| `.tmp/` | Rollout maintenance and compression locks, plugin sync staging (`plugins/`, `plugins.sha`, `plugins.sync.lock`), installed marketplaces. | source: `core-plugins/src/installed_marketplaces.rs`, `rollout` | — (`unknown`: mixes locks with installed marketplaces) |
| `shell_snapshots/` | Shell environment snapshots for sessions. **Three-day retention** (`SNAPSHOT_RETENTION`), removed automatically per file. At the pinned revision a snapshot is named `<session id>.<nonce>.<sh\|ps1>` (`ps1` for PowerShell), written through a temporary `<session id>.tmp-<nonce>`; the cleanup also recognizes `<session id>.<sh\|ps1>`. Session ids are UUIDs. | source: `core/src/shell_snapshot.rs` | `codex.shell-snapshots` → `codex.shell-snapshots` (conditional, unsupported: no release correspondence; members `<uuid>.<digits>.(sh\|ps1)`, `<uuid>.(sh\|ps1)`; a temporary file is not a member) |
| `ipc/ipc.sock` | IDE context socket. | source | — |
| `log/` (`codex-tui.log`) | Text log of the terminal UI. Append-only; no rotation found. | source | `codex.logs` → `codex.logs` (conditional, unsupported) |

### User-authored and generated state

| Entry | Authority | Tool cleanup | Evidence | Rule → policy |
|---|---|---|---|---|
| `config.toml` | User configuration. | — | source | `codex.config` → `ai.settings` (protected, unsupported) |
| `AGENTS.md` | User instructions for every session. | — | source | `codex.instructions` → `ai.user-instructions` (protected, unsupported) |
| `rules/` (`default.rules`), `hooks.json` | User execution policy and hooks. | — | source | — |
| `auth.json` | Credentials (store mode `file`, the default; `keyring` uses the macOS Keychain service `Codex Auth`; `auto`, `ephemeral`). | `codex logout` | source: `login/src/auth/storage.rs` | `codex.auth` → `credentials` (protected, unsupported) |
| `memories/` (+ `memories_v2/`, `memories_extensions/`) | Generated by the memory pipeline from sessions, but the user's accumulated memory; no regeneration path once sessions are gone. | `codex debug clear-memories` (resets roots and the memory databases) | source: `memories/write`, `cli/src/main.rs` | `codex.memories` → `ai.memories` (protected, unsupported) |
| `skills/` | User skills. | — | source: `skills/src/lib.rs` | `codex.skills` → `ai.user-extensions` (protected, unsupported) |
| `skills/.system/` | Bundled system skills, **reinstalled from the binary** (marker `.codex-system-skills.marker`). | Reinstalled at start-up. | source | `codex.system-skills` → `codex.system-skills` (regenerable, unsupported: no release correspondence) |
| `prompts/` | Custom prompts (older releases). Not found in the source read. | — | unverified | `codex.prompts` → `ai.user-extensions` (protected, unsupported) |
| `plugins/` (`cache/`, staging) | Installed plugins and their cache. | `codex plugin uninstall` removes a plugin and its cache. | source: `core-plugins` | `codex.plugins` → `codex.plugins` (conditional, unsupported) |
| `cache/` | Connector and plugin-catalog caches, refetched from the network. | — | source: `connectors`, `core-plugins` | `codex.cache` → `codex.caches` (regenerable, unsupported) |
| `models_cache.json` | Model list, refetched. | — | source: `models-manager/src/manager.rs` | `codex.models-cache` → `codex.caches` (regenerable, unsupported) |
| `generated_images/`, `attachments`, `visualizations/` | User-visible generated output and attachments. | — | source (names) | — |
| `installation_id` | Installation identity. | — | source | — |

Names observed on the host and **not traced** in the source read (desktop
or newer features): `.codex-global-state.json` (with `.bak` and leftover
temporary copies), `.codex-global-state.sqlite`, `mcp-oauth-locks`,
`process_manager`, `node_repl`, `ambient-suggestions`, `pets`,
`dictation-history`, `transcription-history.jsonl`, per-project
directories, `vendor_imports`, `browser`, `computer-use`,
`chrome-native-hosts*.json`. All `unknown`.

## Desktop application (outside `~/.codex`)

| Location | Content | Evidence |
|---|---|---|
| `~/Library/Application Support/Codex` | A full Chromium user-data directory (`Default`, `Partitions`, `ShaderCache`, `GrShaderCache`, `Crashpad`, browser service data). | conventional (Electron/Chromium) |
| `~/Library/Application Support/com.openai.codex` | Update bootstrap and web data. | host-observation |
| `~/Library/Application Support/OpenAI/Codex` | Application data. | host-observation |
| `~/Library/Caches/com.openai.codex`, `~/Library/Caches/Codex` | Update (Sparkle) and HTTP caches. | conventional |
| `~/Library/Logs/com.openai.codex` | Application logs. | conventional |

Classification labels the Application Support directory as
`codex.app-support` (a location label, no policy → `unknown`). The Codex
desktop shell is closed source; nothing here is promoted beyond its
convention.

## Tool lifecycle (evidence, never an operation)

| Mechanism | Effect | Evidence |
|---|---|---|
| Thread archive / delete (app and CLI) | Move to `archived_sessions/`; delete rollouts and rows under the lifecycle lock. | source |
| `codex logout` | Removes stored credentials. | source |
| `codex plugin uninstall` | Removes a plugin and its local cache. | source |
| `codex debug clear-memories` | Resets memory roots and memory databases (a debug command). | source |
| Desktop worktree auto-cleanup | Keeps the newest worktrees; refuses worktrees with ignored files. | source |
| Built-in retention | Logs database (ten days), shell snapshots (three days), `tmp/arg0-*` (next invocation). | source; experiment |

No general `codex clean`/`prune` command exists in the source read.

These are recorded as lifecycle evidence on the policies (what removal by
the tool itself touches, and how the tool retains data). Sweep never runs
them, and none of them qualifies a capability: sweep's capability rests on
its own understanding of the unit and its effects (docs/policy.md,
*Native-only cleanup*).

## Unresolved

* Whether superseded database files (older schema numbers) are still read.
* The desktop databases in `sqlite/` and the global-state files: closed
  source, not traced.
* `prompts/`: not present in the source read; kept from earlier releases as
  `unverified`.
* The worktree layout change (hex buckets vs named directories with
  `.codex-worktree-name`): when it happened and whether the older layout is
  still cleaned up by the desktop application.
