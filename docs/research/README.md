# Storage research

[APP.0 · Application discovery and storage attribution](app0/README.md)
compares measured bundles and files, ambiguous data associations and gaps
in coverage on macOS and Linux. It includes native fixture results and replay.

The [Linux feasibility study](linux/README.md) and [explorer comparison](linux/EXPLORER.md)
record historical recommendations before native Linux support. See
[project status](../../README.md#status-and-contributing) for current targets
and [Linux commands](../cli.md#linux) for implemented workflows.
The [reproduction guide](linux/REPRODUCE.md) covers the native filesystem
experiments, portable CLI controls and paired explorer runs.
[The ext4 qualification](linux/ext4.md) records LINUX.1a: the read-only
Linux provider against an independent `lstat` walk and GNU du, with its
native suite, mount suite, Miri and ASan results.
[Sweep and gdu](gdu/README.md) holds the raw measurements behind the
[published comparison](../performance.md#sweep-and-gdu).

[Task 7a.D.1 — Practical native execution contract](execution-safety/README.md) evaluates whole-unit purpose, bounded concurrency, internal links and the decisions then pending. Its proposals are historical.
[Tasks 7b.R1–R3](../execution.md) document the private engine and
the integrated interactive manual workflow. [R3 qualification](manual-sweep-qualification.md)
records production release trials and the integration recommendation.
The earlier admission proposals are superseded. Cargo Review remains read-only.

## Task 4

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
  `uncontrolled-observation`, `conventional` or `unverified`
  ([sources.md](sources.md)), with the releases it applies to (never more
  than were read or observed). A layout confirmed by source is not, by itself, a
  confirmed cleanup behaviour; the tables name the behaviour's own evidence.
* **Real user state is listed, never read.** The developer's Codex and
  Claude directories were inspected by entry *name and metadata only*
  (`ls`, `stat`). No file content (transcripts, credentials, configuration,
  databases, logs) was opened. Only tool-defined names are recorded here;
  session ids, project names, user names and paths are replaced by
  placeholders such as `<session>` and `<project>`.
* **Experiments were pointed at scratch directories, not isolated.**
  Binaries ran with `HOME`, `CODEX_HOME` and `CLAUDE_CONFIG_DIR` pointing at
  freshly created, disposable directories, without credentials, with short
  invocations intended to stay offline. That is redirection, not isolation;
  see [Experiment isolation](#experiment-isolation). The real tool state
  was not modified (the redirected directories held everything the tools
  were observed to write).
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
  which supported mechanism (lifecycle evidence; sweep never runs it). "Loss" is what is gone if the entry is removed
  outside the tool.
* "Classification" names the `sweep` rule id that labels the entry
  ([../classification.md](../classification.md)); "policy" names the policy
  id ([../policy.md](../policy.md#policy-inventory)). A dash means the entry
  has no rule (or no policy) and resolves to `unknown`.

## Experiment isolation

Task 4 recorded its experiments as `experimentally-observed`. Task 4a
re-examined what was actually established and downgraded them to
`uncontrolled-observation`; no history was reconstructed, and no new
experiment was run, because adequate isolation could not be established on
this machine with the tools at hand.

| Property | Used in the Task 4 experiments | Established? |
|---|---|---|
| Configuration redirection | `HOME`, `CODEX_HOME`, `CLAUDE_CONFIG_DIR` set to fresh scratch directories | yes |
| No credentials | none supplied; `-p` and `login status` without a login | yes (for the files in the scratch directories) |
| Invocations | `--version`, `--help`, `login status`, `mcp list`, `-p` (Claude Code 2.1.335, `codex-cli 0.174.0-alpha.17`), Git 2.56.1 worktree commands in a disposable repository | recorded |
| Network restriction | none; the invocations were only *intended* to stay offline | **no** |
| Credential stores | the user's login Keychain was reachable; Claude Code keys its Keychain entry by configuration directory, so a redirected directory reads a different entry, but access was not prevented | **no** |
| Write boundary | none enforced; writes outside the scratch directories were not prevented or audited | **no** |
| Process supervision | processes were run directly, without a supervised process group, timeouts or a record of children | **no** |

Consequences:

* The observations remain useful as **layout** evidence (which names a
  release creates), tagged `uncontrolled-observation`; they qualify no
  consequence, regeneration or removal-scope claim, no regenerable
  disposition and no native capability.
* A new experiment is admissible only with all four properties
  established (for example: a dedicated user account or VM without
  network, no Keychain access, a sandbox profile that denies writes
  outside the scratch directory, a supervised process group), and never
  against the user's real tool state.
