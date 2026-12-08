# Claude storage (Claude Code and Claude Desktop)

Findings for Claude Code (the CLI, also bundled and run by Claude Desktop)
and the Claude Desktop application. Method, environment and privacy rules:
[README.md](README.md). Evidence keys: [sources.md](sources.md).

* **Documentation**: the Claude Code documentation, chiefly the
  `.claude` directory reference, plus the sessions, checkpointing,
  worktrees, data-usage, IAM, settings, environment-variable, memory,
  skills and plugins pages; key `claude-code-docs` (documented), read
  2026-12-08 with Claude Code 2.1.335 installed.
* **Experiments**: key `claude-code-experiment` (uncontrolled-observation),
  the bundled Claude Code 2.1.335 with `HOME` and `CLAUDE_CONFIG_DIR` set to
  scratch directories and no credentials; isolation was not established
  ([README.md](README.md#experiment-isolation)), so it supports layout
  only.
* **Host listing**: names only; key `host-observation` (unverified).
* **Version applicability**: the documentation was read with Claude Code
  2.1.335 installed and is not versioned, so documented behaviour applies to
  exactly `claude-code 2.1.335` (`Exact`). The documentation states when
  some features arrived (for example `claude purge` in 2.1.288), but no
  range was documented as a whole, so none is claimed.
* Claude Code is not open source and Claude Desktop is closed source:
  nothing here is `source-confirmed`.

## Configuration directory

| Fact | Evidence |
|---|---|
| `CLAUDE_CONFIG_DIR` overrides `~/.claude`. | documented; experiment |
| With `CLAUDE_CONFIG_DIR` set, the global state file `.claude.json` lives **inside** that directory instead of `~/.claude.json`. | documented; experiment (created at `$CLAUDE_CONFIG_DIR/.claude.json`) |
| The Keychain entry for credentials is keyed by the configuration directory. | documented |
| `--version` creates nothing; a `-p` run without credentials creates `.claude.json`, `backups/.claude.json.backup.<ms>`, `plugins/store/*.json`, `projects/<encoded working directory>/<session>.jsonl` with an empty `memory/` directory next to it, and an empty `sessions/`. | experiment |

Classification: `ai.claude.home` is the registered location; the global
state file is `claude.global-config` (`~/.claude.json`) or
`claude.config-dir-global-config` (`.claude.json` inside the
configuration directory, added in ruleset 3).

## The retention sweep (`cleanupPeriodDays`)

Claude Code periodically removes old data itself:

* **Setting**: `cleanupPeriodDays`, default 30, minimum 1 (0 is rejected).
  The sweep is skipped with `--bare` and paused when retention cannot be
  determined. Documented.
* **Removed when older than the period**: session transcripts
  `projects/<project>/<session>.jsonl` and the session's directory
  (`subagents/`, `tool-results/`, `mcp-tasks/`), `file-history/<session>/`,
  `plans/`, `debug/`, `paste-cache/`, `image-cache/` (legacy),
  `uploads/<session>/`, `session-env/`, `tasks/`, `shell-snapshots/`
  (also removed on clean exit; the sweep clears crash leftovers),
  `backups/` (keeps the five newest), feedback bundles, usage data,
  `skills/.trash`, `plugins/.trash`, legacy `todos/`, `statsig/`, `logs/`,
  and orphaned worktrees past the same cutoff. Documented.
* **Never removed by the sweep**: `history.jsonl`, auto memory
  (`projects/<project>/memory/`), `.credentials.json`, agent memory,
  `.claude.json`, `settings.json`, and a few caches and policy files.
  Documented.

So Claude Code removes most of `~/.claude` itself by age, but the parts a
user cannot regenerate (memory, credentials, settings, prompt history) are
explicitly kept. That the tool removes something by itself is lifecycle
evidence, not a disposition or a capability: sweep never delegates to it
(docs/policy.md, *Native-only cleanup*). Where the tool's own removal is
per file (debug logs, shell snapshots), that is evidence of the removal
scope; where it also edits shared history or configuration (`claude
purge`), it is evidence that removing the unit has effects outside it.

## Lifecycle by family

| Entry | Authority | Tool cleanup | Loss if removed outside the tool | Validation | Evidence | Rule → policy |
|---|---|---|---|---|---|---|
| `projects/<project>/<session>.jsonl` (+ session dir) | Authoritative session record; needed for `--resume`, `--continue` and rewind. | Sweep after `cleanupPeriodDays`; `claude purge <path>` removes one project's transcripts, memory, tasks, debug and file-history entries, history lines and its `.claude.json` entry (shell snapshots and backups stay). | Session history, resume, rewind. | No active session. | documented; experiment | `claude.sessions` → `claude.transcripts` (retain, coordinated) |
| `projects/<project>/memory/` | Auto memory, written by Claude for the user. Authoritative. | **Never** by the sweep; `claude purge` removes it. | Accumulated memory, permanently. | — | documented; experiment | `claude.auto-memory` → `ai.memories` (protected, unsupported) |
| `file-history/<session>/` | Checkpoints of edited files (the 100 most recent per session). Bash-made changes are not tracked; not a substitute for version control. The pages in the inventory do not state the session directory names. | Sweep. | Rewind targets. | No active session. | documented | `claude.file-history` → `claude.file-history` (conditional, coordinated; member names not established) |
| `history.jsonl` | Prompt history. | Never by the sweep. | Prompt recall. | — | documented | `claude.history` → `ai.prompt-history` (retain, unsupported) |
| `plans/`, `tasks/`, `uploads/` | Plans, task lists, uploaded files. | Sweep. | User-visible work products. | No active session. | documented | `claude.plans`, `claude.tasks`, `claude.uploads` → `claude.user-work` (retain, unsupported) |
| `backups/` | Backups of `.claude.json` (five newest kept), named `.claude.json.backup.<milliseconds>` in the experiment. | Sweep keeps five. | The recovery path for `.claude.json`. | — | documented; experiment (names: uncontrolled observation) | `claude.backups` → `ai.config-backups` (retain, unsupported; member format stated, not qualified: `MembershipUnqualified`) |
| `debug/` | Per-session debug logs, written only with `--debug` (or `CLAUDE_CODE_DEBUG_LOGS_DIR`). The documentation does not state the file names (`<session>.txt` is a host observation only). | Sweep. | Diagnostics. | No active session. | documented (directory and removal); names unverified | `claude.debug` → `claude.debug-logs` (conditional, unsupported: member names not established) |
| `paste-cache/` | Large pasted content referenced by transcripts. | Sweep. | Paste content of live transcripts. | No active session. | documented | `claude.paste-cache` → `claude.paste-cache` (conditional, coordinated) |
| `session-env/` | Per-session environment. | Sweep. | Live session state. | App stopped, no active session. | documented | `claude.session-env` → `ai.session-runtime` (conditional, coordinated) |
| `sessions/` | One small file per **running** session (observed `<pid>.json` and a key file), removed on exit. | Removed on exit. | Live session coordination. | No running session. | documented; experiment | `claude.running-sessions` → `ai.session-runtime` (conditional, coordinated) |
| `shell-snapshots/` | Shell environment snapshots. The documentation does not state the file names. | Removed on clean exit; sweep. | — | No active session. | documented (directory and removal); names unverified | `claude.shell-snapshots` → `claude.shell-snapshots` (conditional, unsupported: member names not established) |
| `todos/`, `statsig/` | Legacy. | Sweep. | — | — | documented | `claude.legacy-todos`, `claude.legacy-statsig` → `claude.legacy` (conditional, unsupported) |
| `plugins/` (`installed_plugins.json`, marketplaces, caches) | Installed plugins; location movable with `CLAUDE_CODE_PLUGIN_CACHE_DIR`. | `claude plugin` / marketplace removal; `.trash` swept. | Plugins must be reinstalled (network); configuration referencing them breaks. | App stopped. | documented; experiment | `claude.plugins` → `claude.plugins` (retain, coordinated) |
| `skills/`, `commands/`, `agents/` | User-authored extensions (`skills/synced/` is downloaded and overwritten). | `skills/.trash` swept. | User work, permanently. | — | documented | `claude.skills`, `claude.commands`, `claude.agents` → `ai.user-extensions` (protected, unsupported) |
| `CLAUDE.md` | User instructions. | — | Permanent. | — | documented | `claude.instructions` → `ai.user-instructions` (protected, unsupported) |
| `settings.json`, `.claude.json` | Configuration and global state. | — | Configuration, onboarding, per-project state. | — | documented; experiment | `claude.settings`, `claude.global-config`, `claude.config-dir-global-config` → `ai.settings` (protected, unsupported) |
| `.credentials.json` | Credentials when the Keychain is unavailable (mode 0600); on macOS the Keychain is primary. | — | Authentication. | — | documented | `claude.credentials` → `credentials` (protected, unsupported) |
| `<repo>/.claude/` | Project configuration (`settings.json` is usually committed; `settings.local.json` is not). | — | Local, uncommitted settings. | — | documented | `claude.project-config` → `claude.project-config` (retain, unsupported) |
| `<repo>/.claude/worktrees/<name>/` | Agent worktree on branch `worktree-<name>`. Clean, unnamed worktrees are removed on exit; with work present the user is asked. **Gitignored files do not count as work and can be lost.** Old background/subagent worktrees are swept after `cleanupPeriodDays`. | As stated. | Uncommitted and untracked work. | Worktree clean, ownership, no active session. | documented | `claude.project-worktrees` → `ai.worktrees` (conditional, coordinated) |

## Claude Desktop

Closed-source Electron application. Names were listed on one machine; the
Electron/Chromium ones follow the convention (`electron-convention`,
conventional), the application-specific ones are `unverified` and have no
policy.

| Location | Entries | Status | Rule → policy |
|---|---|---|---|
| `~/Library/Application Support/Claude` | `Cache`, `Code Cache`, `GPUCache` | conventional | `claude-desktop.cache`, `.code-cache`, `.gpu-cache` → `claude-desktop.web-caches` (conditional, `layout-verified`) |
| | `Local Storage`, `IndexedDB` | conventional | `claude-desktop.local-storage`, `.indexeddb` → `claude-desktop.web-storage` (retain, unsupported) |
| | `logs` | conventional | `claude-desktop.logs` → `claude-desktop.logs` (conditional, unsupported) |
| | `Cookies`, `Crashpad`, `sentry`, `Session Storage`, `Service Worker`, Dawn caches | conventional | — |
| | `claude_desktop_config.json` | documented (MCP configuration) | `claude-desktop.config` → `ai.settings` (protected, unsupported) |
| | `claude-code/<version>/` (bundled Claude Code builds), `claude-code-sessions`, `local-agent-mode-sessions`, `git-shadow` (hash directories, `cli-temp-roots.json`), `git-worktrees.json`, `worktree-dep-seed`, `uv-runtime`, `Claude Extensions`, `dxt-staging`, `downloads-under-way` | unverified | — (`unknown`) |
| `~/Library/Caches/com.anthropic.claudefordesktop` | URL cache (`Cache.db` with WAL) | conventional | — |
| `~/Library/Caches/com.anthropic.claudefordesktop.ShipIt` | Updater state and logs | conventional (Squirrel/ShipIt) | — |
| `~/Library/Caches/claude-cli-nodejs` | Claude Code cache | unverified | `claude.cli-cache` (no policy) |
| `~/Library/Logs/Claude` | `main`, `mcp`, per-server logs | conventional | `claude-desktop.logs-library` → `claude-desktop.logs` (conditional, unsupported) |

`desktopSessionCleanupPeriodDays` (documented since 2.1.248) governs the
retention of desktop and agent-mode session transcripts; which of the
directories above it applies to was not established, so they stay
`unknown`.

## Tool lifecycle (evidence, never an operation)

| Mechanism | Effect | Evidence |
|---|---|---|
| `cleanupPeriodDays` | Age-based sweep of the families listed above. | documented |
| `claude purge <path>` (2.1.288+) | Removes one project's transcripts, memory, tasks, debug and checkpoint entries, history lines and its global-state entry. | documented |
| Exit of a session | Removes `sessions/<pid>` files, shell snapshots and clean unnamed worktrees. | documented; experiment |
| `claude plugin …` / marketplace removal | Uninstalls plugins. | documented |
| `/logout` | Removes credentials. | documented |

Sweep never runs these; they are recorded on the policies as lifecycle
evidence.

## Unresolved

* The exact `cleanupPeriodDays` semantics per family (modification time vs
  creation time, per file vs per session) beyond what the directory
  reference states.
* Which Claude Desktop directories `desktopSessionCleanupPeriodDays`
  covers; the role of `git-shadow` and `worktree-dep-seed`.
* Whether older `claude-code/<version>` builds kept by Claude Desktop are
  still referenced after an update.
