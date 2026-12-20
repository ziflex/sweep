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
* `experimentally-observed`: reproduced in an experiment whose isolation
  was established (no network, no credential store, an enforced write
  boundary, supervised processes; never the user's real state);
* `uncontrolled-observation`: observed in an experiment whose isolation was
  *not* established ([README.md](README.md#experiment-isolation)); layout
  only, never enough for a regenerable disposition or a native capability;
* `conventional`: an established naming or layout convention, not a
  contract of the tool;
* `unverified`: not enough supporting evidence.

Source-confirmed *layout* is not source-confirmed *cleanup behaviour*: the
policies cite the specific code paths (retention, rebuild, removal) they
rely on in [codex-storage.md](codex-storage.md) and
[claude-storage.md](claude-storage.md), and each policy's evidence states
the claims it establishes (layout, consequences, regeneration, removal
scope, lifecycle) and the releases it applies to (docs/policy.md,
*Evidence*). Version tool ids used by the applicability of evidence:
`claude-code`, `codex`.

| Key | Status | Source | Revision or version | Notes |
|---|---|---|---|---|
| `codex-source` | source-confirmed | <https://github.com/openai/codex>, `codex-rs` | commit `342ed2d7056a53e9788f3badb9be21beb825b0d9` (2026-12-08); `Pinned` with **no established release correspondence**. Checked read-only through the GitHub API (Task 4b): the tag `rust-v0.174.0-alpha.17` points at `097a2c3`; the pinned commit is 381 commits ahead of it and the histories have diverged; `codex-rs/core/src/shell_snapshot.rs` differs between them. Matching names from an uncontrolled run of `codex-cli 0.174.0-alpha.17` do not establish that the release was built from this revision, so the evidence qualifies no release. | Crates read: `utils/home-dir`, `state` (`sqlite.rs`, `runtime/logs_maintenance.rs`), `rollout`, `thread-store/local`, `worktree`, `skills`, `memories/write`, `login`, `models-manager`, `connectors`, `core-plugins`, `core` (`shell_snapshot.rs`, `config/permissions.rs`), `cli`. Version tool id: `codex`. |
| `codex-experiment` | uncontrolled-observation | The Codex CLI bundled with the Codex desktop application, run with `HOME` and `CODEX_HOME` set to an empty scratch directory | `codex-cli 0.174.0-alpha.17` (desktop bundle 26.1201.41126) | `--version`, `login status`, `mcp list`: only `tmp/arg0-macos/codex-arg0*/{.lock,apply_patch,applypatch}` is created, and a later invocation removes the earlier process's directory. Isolation not established (network, Keychain, write boundary, supervision); recorded as an uncontrolled observation of layout. |
| `claude-code-docs` | documented | <https://code.claude.com/docs/en/claude-directory>, `/sessions`, `/checkpointing`, `/worktrees`, `/data-usage`, `/iam`, `/settings`, `/env-vars`, `/memory`, `/skills`, `/plugins` | read 2026-12-08, with Claude Code 2.1.335 installed; applies to exactly that release (`Exact`). The pages are not versioned, so nothing establishes other releases. | Version tool id: `claude-code`. The settings reference entry for `cleanupPeriodDays` was not read in full (the page is very large); its behaviour is taken from the directory reference, which links to it. |
| `claude-code-experiment` | uncontrolled-observation | The Claude Code binary bundled with Claude Desktop, run with `HOME` and `CLAUDE_CONFIG_DIR` set to scratch directories, `-p` without credentials | Claude Code 2.1.335 | Creates `.claude.json` *inside* `CLAUDE_CONFIG_DIR`, `backups/.claude.json.backup.<ms>`, `plugins/store/*.json`, `projects/<encoded cwd>/<session>.jsonl` with a `memory/` directory, and an empty `sessions/`. `--version` creates nothing. Isolation not established: the login Keychain was reachable (Claude Code keys its entry by configuration directory), and network and writes outside the scratch directories were not restricted. Layout only. |
| `electron-convention` | conventional | Electron/Chromium user-data directory layout (`Cache`, `Code Cache`, `GPUCache`, `Local Storage`, `IndexedDB`, `logs`) | — | Claude Desktop is closed source; names were observed on one machine and match the convention. |
| `cargo-book` | documented | The Cargo Book (`target/`, `CACHEDIR.TAG`, `cargo clean`) | current | Release-independent (`Independent`, basis `cargo-book`): the build directory and its removal as a whole are long-standing documented behaviour. |
| `npm-docs` | documented | npm documentation (`npm cache`, `npm cache verify`) | current | Documents the content cache (`_cacache`); the classification rule matches all of `~/.npm`. Applicability unstated. |
| `git-docs` | documented | Git documentation (`git-worktree`, repository layout) | current | The worktree behaviour in [cleanup-qualification.md](cleanup-qualification.md) was also observed with Git 2.56.1 in a disposable repository (ignored files and detached commits are not protected by `git worktree remove`); that run's isolation was not established either, so it is an uncontrolled observation and no policy rests on it. Applicability unstated. |
| `macos-conventions` | conventional | Apple's file-system conventions for user folders | current | |
| `xdg-user-dirs` | source-confirmed | xdg-user-dirs 0.20 release tarball (`src/xdg-user-dir-lookup.c`, README) | 0.20 (tarball SHA-256 in [targets.md](../targets.md#linux-sources)) | Layout only: where `user-dirs.dirs` is and how it names the user's folders. It states nothing about removal. |
| `xdg-user-folders` | conventional | The well-known user folders (Desktop, Download, Documents, Music, Pictures, Videos) that `user-dirs.dirs` names; the xdg-user-dirs README calls them "well known" user directories, "like the desktop folder and the music folder" | — | That they hold the user's own files is their conventional role, as with `macos-conventions`; nothing here describes removal. |
| `credential-files` | documented | Tool documentation for credential files (`.credentials.json`, `auth.json`, Cargo `credentials.toml`, Maven `settings-security.xml`) | current | Names only; contents are never read. |
| `host-observation` | unverified | Names listed (metadata only) under the developer machine's Codex and Claude directories | 2026-12-08 | Used only in the research documents; no policy rests on it. |
