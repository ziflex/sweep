# Storage research (Task 4)

Evidence about what AI development tools keep on disk, what removing each
part costs, and what a future cleanup planner would have to establish
first. These documents are *research findings*; the accepted contract is
[../policy.md](../policy.md), and only what a policy cites from here is
load-bearing.

| Document | Content |
|---|---|
| [sources.md](sources.md) | Evidence keys, their status and pinned revisions. Policies cite these keys. |
| [codex-storage.md](codex-storage.md) | Codex CLI and the Codex desktop application. |
| [claude-storage.md](claude-storage.md) | Claude Code and Claude Desktop. |
| [cleanup-qualification.md](cleanup-qualification.md) | What a planner must establish at run time: processes, Git worktrees, filesystem identity. |

## Environment record

| Item | Value |
|---|---|
| Repository baseline | `main` @ `f263952` (artifact classification, PR #4) |
| Host | macOS (Darwin 25.6), arm64, APFS |
| Rust toolchain | 1.100.1 (pinned in `rust-toolchain.toml`); nightly for Miri and ASan |
| Codex source | `openai/codex` @ `342ed2d7056a53e9788f3badb9be21beb825b0d9` (2026-12-08), read only, not built |
| Codex CLI | `codex-cli 0.174.0-alpha.17`, bundled in the Codex desktop application |
| Codex desktop | application version 26.1201.41126 (bundle id `com.openai.codex`) |
| Claude Code | 2.1.335 (the binary Claude Desktop bundles and keeps per version) |
| Claude Desktop | 18.35363.2 |
| Claude Code documentation | `code.claude.com/docs/en/*`, read 2026-12-08 |

Neither CLI was on `PATH`; experiments ran the binaries the desktop
applications bundle.

## Method and privacy rules

* **Evidence status on every claim.** Each observation is tagged
  `source-confirmed`, `documented`, `experimentally-observed`,
  `conventional` or `unverified` ([sources.md](sources.md)), with the tool
  version it applies to. A layout confirmed by source is not, by itself, a
  confirmed cleanup behaviour; the tables name the behaviour's own evidence.
* **Real user state is listed, never read.** The developer's Codex and
  Claude directories were inspected by entry *name and metadata only*
  (`ls`, `stat`). No file content (transcripts, credentials, configuration,
  databases, logs) was opened. Only tool-defined names are recorded here;
  session ids, project names, user names and paths are replaced by
  placeholders such as `<session>` and `<project>`.
* **Experiments are confined to scratch directories.** Binaries ran only
  with `HOME`, `CODEX_HOME` and `CLAUDE_CONFIG_DIR` pointing at freshly
  created, disposable directories, without credentials, with short
  offline invocations (`--version`, `--help`, `login status`, `mcp list`,
  `-p` without credentials). The real tool state was never modified.
* **Source is read, not executed.** The Codex repository was cloned
  shallowly at a pinned commit outside the repository and only read.
* **Closed-source applications.** For Claude Desktop and the Codex desktop
  shell, an observed name is not a contract. Such findings are
  `conventional` (when they follow Electron/Chromium or macOS conventions)
  or `unverified`, and no policy treats them as more.

## Conventions in these documents

* `~/.codex` means `$CODEX_HOME` (default `~/.codex`); `~/.claude` means
  `$CLAUDE_CONFIG_DIR` (default `~/.claude`).
* "Cleanup behaviour" is what the *tool itself* removes, when, and through
  which supported mechanism. "Loss" is what is gone if the entry is removed
  outside the tool.
* "Classification" names the `sweep` rule id that labels the entry
  ([../classification.md](../classification.md)); "policy" names the policy
  id ([../policy.md](../policy.md#policy-inventory)). A dash means the entry
  has no rule (or no policy) and resolves to `unknown`.
