# Research source inventory

Every evidence key used by a cleanup policy (`src/policy/table.rs`) has a
row here; the unit test `policy_sources_are_inventoried` fails when a key is
missing or when the status in code differs from the status below. Keys
shared with classification (`docs/classification.md`, *Source and evidence
inventory*) describe the same source.

Statuses (docs/policy.md, *Evidence*):

* `source-confirmed`: established from the applicable source code at a
  pinned revision;
* `documented`: stated by official documentation;
* `experimentally-observed`: reproduced in a controlled environment (a
  disposable scratch directory, never the user's real state);
* `conventional`: an established naming or layout convention, not a
  contract of the tool;
* `unverified`: not enough supporting evidence.

Source-confirmed *layout* is not source-confirmed *cleanup behaviour*: the
policies cite the specific code paths (retention, rebuild, removal) they
rely on in [codex-storage.md](codex-storage.md) and
[claude-storage.md](claude-storage.md).

| Key | Status | Source | Revision or version | Notes |
|---|---|---|---|---|
| `codex-source` | source-confirmed | <https://github.com/openai/codex>, `codex-rs` | commit `342ed2d7056a53e9788f3badb9be21beb825b0d9` (2026-12-08); compared with the bundled CLI `codex-cli 0.174.0-alpha.17` | Crates read: `utils/home-dir`, `state` (`sqlite.rs`, `runtime/logs_maintenance.rs`), `rollout`, `thread-store/local`, `worktree`, `skills`, `memories/write`, `login`, `models-manager`, `connectors`, `core-plugins`, `core` (`shell_snapshot.rs`, `config/permissions.rs`), `cli`. Version tool id: `codex`. |
| `codex-experiment` | experimentally-observed | The Codex CLI bundled with the Codex desktop application, run with `HOME` and `CODEX_HOME` set to an empty scratch directory | `codex-cli 0.174.0-alpha.17` (desktop bundle 26.1201.41126) | `--version`, `login status`, `mcp list`: only `tmp/arg0-macos/codex-arg0*/{.lock,apply_patch,applypatch}` is created, and a later invocation removes the earlier process's directory. |
| `claude-code-docs` | documented | <https://code.claude.com/docs/en/claude-directory>, `/sessions`, `/checkpointing`, `/worktrees`, `/data-usage`, `/iam`, `/settings`, `/env-vars`, `/memory`, `/skills`, `/plugins` | read 2026-12-08, with Claude Code 2.1.335 installed | Version tool id: `claude-code`. The settings reference entry for `cleanupPeriodDays` was not read in full (the page is very large); its behaviour is taken from the directory reference, which links to it. |
| `claude-code-experiment` | experimentally-observed | The Claude Code binary bundled with Claude Desktop, run with `HOME` and `CLAUDE_CONFIG_DIR` set to scratch directories, `-p` without credentials | Claude Code 2.1.335 | Creates `.claude.json` *inside* `CLAUDE_CONFIG_DIR`, `backups/.claude.json.backup.<ms>`, `plugins/store/*.json`, `projects/<encoded cwd>/<session>.jsonl` with a `memory/` directory, and an empty `sessions/`. `--version` creates nothing. |
| `electron-convention` | conventional | Electron/Chromium user-data directory layout (`Cache`, `Code Cache`, `GPUCache`, `Local Storage`, `IndexedDB`, `logs`) | — | Claude Desktop is closed source; names were observed on one machine and match the convention. |
| `cargo-book` | documented | The Cargo Book (`target/`, `CACHEDIR.TAG`, `cargo clean`) | current | |
| `npm-docs` | documented | npm documentation (`npm cache`, `npm cache verify`) | current | |
| `git-docs` | documented | Git documentation (`git-worktree`, repository layout) | current | The worktree behaviour in [cleanup-qualification.md](cleanup-qualification.md) was also reproduced with Git 2.56.1 in a disposable repository (ignored files and detached commits are not protected by `git worktree remove`). |
| `macos-conventions` | conventional | Apple's file-system conventions for user folders | current | |
| `credential-files` | documented | Tool documentation for credential files (`.credentials.json`, `auth.json`, Cargo `credentials.toml`, Maven `settings-security.xml`) | current | Names only; contents are never read. |
| `host-observation` | unverified | Names listed (metadata only) under the developer machine's Codex and Claude directories | 2026-12-08 | Used only in the research documents; no policy rests on it. |
