//! AI development tools: Claude Code, Claude Desktop, Codex.
//!
//! Only names, never contents. Evidence levels (docs/classification.md):
//! `claude-code-docs` and `codex-source` were checked against the primary
//! source (the documentation, and the pinned revision of the Codex source
//! in docs/research/sources.md); `electron-convention` and
//! `codex-unverified` were not and are therefore `Inferred` at best.

use super::{HOME, target, under};
use crate::classify::model::Rule;

const CC: &str = "claude-code-docs";
const CD: &str = "electron-convention";
const CXS: &str = "codex-source";
const CXU: &str = "codex-unverified";

pub(super) static RULES: &[Rule] = &[
    // ---- Claude Code: ~/.claude (or CLAUDE_CONFIG_DIR)
    target!(
        "claude.home",
        "Claude Code home directory (other contents)",
        Claude,
        State,
        Subtree,
        Recognized,
        "ai.claude.home",
        CC
    ),
    under!(
        "claude.sessions",
        "Claude Code session transcripts",
        Claude,
        Session,
        Subtree,
        Recognized,
        "ai.claude.home",
        "projects",
        CC
    ),
    under!(
        "claude.history",
        "Claude Code prompt history",
        Claude,
        History,
        Entry,
        Recognized,
        "ai.claude.home",
        "history.jsonl",
        CC
    ),
    under!(
        "claude.file-history",
        "Claude Code file checkpoints",
        Claude,
        History,
        Subtree,
        Recognized,
        "ai.claude.home",
        "file-history",
        CC
    ),
    under!(
        "claude.plugins",
        "Claude Code plugins and marketplaces",
        Claude,
        Plugin,
        Subtree,
        Recognized,
        "ai.claude.home",
        "plugins",
        CC
    ),
    under!(
        "claude.skills",
        "Claude Code skills",
        Claude,
        Plugin,
        Subtree,
        Recognized,
        "ai.claude.home",
        "skills",
        CC
    ),
    under!(
        "claude.commands",
        "Claude Code commands",
        Claude,
        Plugin,
        Subtree,
        Recognized,
        "ai.claude.home",
        "commands",
        CC
    ),
    under!(
        "claude.agents",
        "Claude Code subagents",
        Claude,
        Plugin,
        Subtree,
        Recognized,
        "ai.claude.home",
        "agents",
        CC
    ),
    under!(
        "claude.settings",
        "Claude Code settings",
        Claude,
        Config,
        Entry,
        Recognized,
        "ai.claude.home",
        "settings.json",
        CC
    ),
    under!(
        "claude.instructions",
        "Claude Code user instructions",
        Claude,
        Memory,
        Entry,
        Recognized,
        "ai.claude.home",
        "CLAUDE.md",
        CC
    ),
    under!(
        "claude.credentials",
        "Claude Code login credentials",
        Claude,
        Credentials,
        Entry,
        Recognized,
        "ai.claude.home",
        ".credentials.json",
        CC
    ),
    under!(
        "claude.debug",
        "Claude Code debug logs",
        Claude,
        Log,
        Subtree,
        Recognized,
        "ai.claude.home",
        "debug",
        CC
    ),
    under!(
        "claude.shell-snapshots",
        "Claude Code shell snapshots",
        Claude,
        Temp,
        Subtree,
        Recognized,
        "ai.claude.home",
        "shell-snapshots",
        CC
    ),
    under!(
        "claude.session-env",
        "Claude Code per-session environment",
        Claude,
        Temp,
        Subtree,
        Recognized,
        "ai.claude.home",
        "session-env",
        CC
    ),
    under!(
        "claude.plans",
        "Claude Code plans",
        Claude,
        Session,
        Subtree,
        Recognized,
        "ai.claude.home",
        "plans",
        CC
    ),
    under!(
        "claude.tasks",
        "Claude Code tasks",
        Claude,
        Session,
        Subtree,
        Recognized,
        "ai.claude.home",
        "tasks",
        CC
    ),
    under!(
        "claude.paste-cache",
        "Claude Code paste cache",
        Claude,
        Cache,
        Subtree,
        Recognized,
        "ai.claude.home",
        "paste-cache",
        CC
    ),
    under!(
        "claude.uploads",
        "Claude Code uploads",
        Claude,
        Session,
        Subtree,
        Recognized,
        "ai.claude.home",
        "uploads",
        CC
    ),
    under!(
        "claude.backups",
        "Claude Code configuration backups",
        Claude,
        Config,
        Subtree,
        Recognized,
        "ai.claude.home",
        "backups",
        CC
    ),
    under!(
        "claude.legacy-todos",
        "Claude Code todo lists (legacy)",
        Claude,
        Session,
        Subtree,
        Recognized,
        "ai.claude.home",
        "todos",
        CC
    ),
    under!(
        "claude.legacy-statsig",
        "Claude Code feature-flag cache (legacy)",
        Claude,
        Cache,
        Subtree,
        Recognized,
        "ai.claude.home",
        "statsig",
        CC
    ),
    // ~/.claude.json lives in the home directory, outside ~/.claude.
    under!(
        "claude.global-config",
        "Claude Code global configuration and state",
        Claude,
        Config,
        Entry,
        Recognized,
        HOME,
        ".claude.json",
        CC
    ),
    // With CLAUDE_CONFIG_DIR set, `.claude.json` lives inside the
    // configuration directory (documented; reproduced experimentally).
    under!(
        "claude.config-dir-global-config",
        "Claude Code global configuration and state (in the configuration directory)",
        Claude,
        Config,
        Entry,
        Recognized,
        "ai.claude.home",
        ".claude.json",
        CC,
        Some(crate::targets::Source::Env)
    ),
    under!(
        "claude.auto-memory",
        "Claude Code auto memory",
        Claude,
        Memory,
        Subtree,
        Recognized,
        "ai.claude.home",
        "projects/*/memory",
        CC
    ),
    under!(
        "claude.running-sessions",
        "Claude Code running-session records",
        Claude,
        Temp,
        Subtree,
        Recognized,
        "ai.claude.home",
        "sessions",
        CC
    ),
    // ---- Claude Desktop: ~/Library/Application Support/Claude
    target!(
        "claude-desktop.home",
        "Claude Desktop data directory (other contents)",
        Claude,
        State,
        Subtree,
        Recognized,
        "ai.claude.app-support",
        "targets.md"
    ),
    under!(
        "claude-desktop.config",
        "Claude Desktop configuration",
        Claude,
        Config,
        Entry,
        Inferred,
        "ai.claude.app-support",
        "claude_desktop_config.json",
        CD
    ),
    under!(
        "claude-desktop.cache",
        "Claude Desktop browser-engine cache",
        Claude,
        Cache,
        Subtree,
        Inferred,
        "ai.claude.app-support",
        "Cache",
        CD
    ),
    under!(
        "claude-desktop.code-cache",
        "Claude Desktop compiled-code cache",
        Claude,
        Cache,
        Subtree,
        Inferred,
        "ai.claude.app-support",
        "Code Cache",
        CD
    ),
    under!(
        "claude-desktop.gpu-cache",
        "Claude Desktop GPU cache",
        Claude,
        Cache,
        Subtree,
        Inferred,
        "ai.claude.app-support",
        "GPUCache",
        CD
    ),
    under!(
        "claude-desktop.logs",
        "Claude Desktop logs",
        Claude,
        Log,
        Subtree,
        Inferred,
        "ai.claude.app-support",
        "logs",
        CD
    ),
    under!(
        "claude-desktop.local-storage",
        "Claude Desktop web storage",
        Claude,
        State,
        Subtree,
        Inferred,
        "ai.claude.app-support",
        "Local Storage",
        CD
    ),
    under!(
        "claude-desktop.indexeddb",
        "Claude Desktop IndexedDB storage",
        Claude,
        State,
        Subtree,
        Inferred,
        "ai.claude.app-support",
        "IndexedDB",
        CD
    ),
    under!(
        "claude-desktop.logs-library",
        "Claude Desktop logs (Library/Logs)",
        Claude,
        Log,
        Subtree,
        Inferred,
        "macos.logs.user",
        "Claude",
        CD
    ),
    target!(
        "claude.cli-cache",
        "Claude CLI cache",
        Claude,
        Cache,
        Subtree,
        Recognized,
        "ai.claude.cli-cache",
        "targets.md"
    ),
    // ---- Codex: ~/.codex (or CODEX_HOME)
    target!(
        "codex.home",
        "Codex home directory (other contents)",
        Codex,
        State,
        Subtree,
        Recognized,
        "ai.codex.home",
        CXS
    ),
    under!(
        "codex.history",
        "Codex prompt history",
        Codex,
        History,
        Entry,
        Recognized,
        "ai.codex.home",
        "history.jsonl",
        CXS
    ),
    under!(
        "codex.config",
        "Codex configuration",
        Codex,
        Config,
        Entry,
        Recognized,
        "ai.codex.home",
        "config.toml",
        CXS
    ),
    under!(
        "codex.auth",
        "Codex login credentials",
        Codex,
        Credentials,
        Entry,
        Recognized,
        "ai.codex.home",
        "auth.json",
        CXS
    ),
    under!(
        "codex.sessions",
        "Codex session transcripts",
        Codex,
        Session,
        Subtree,
        Recognized,
        "ai.codex.home",
        "sessions",
        CXS
    ),
    under!(
        "codex.archived-sessions",
        "Codex archived session transcripts",
        Codex,
        Session,
        Subtree,
        Recognized,
        "ai.codex.home",
        "archived_sessions",
        CXS
    ),
    under!(
        "codex.logs",
        "Codex logs",
        Codex,
        Log,
        Subtree,
        Recognized,
        "ai.codex.home",
        "log",
        CXS
    ),
    under!(
        "codex.memories",
        "Codex memories",
        Codex,
        Memory,
        Subtree,
        Recognized,
        "ai.codex.home",
        "memories",
        CXS
    ),
    under!(
        "codex.skills",
        "Codex skills",
        Codex,
        Plugin,
        Subtree,
        Recognized,
        "ai.codex.home",
        "skills",
        CXS
    ),
    under!(
        "codex.prompts",
        "Codex custom prompts",
        Codex,
        Config,
        Subtree,
        Inferred,
        "ai.codex.home",
        "prompts",
        CXU
    ),
    under!(
        "codex.worktrees",
        "Codex agent worktrees",
        Codex,
        Workspace,
        Subtree,
        Recognized,
        "ai.codex.home",
        "worktrees",
        CXS
    ),
    under!(
        "codex.system-skills",
        "Codex bundled system skills",
        Codex,
        Plugin,
        Subtree,
        Recognized,
        "ai.codex.home",
        "skills/.system",
        CXS
    ),
    under!(
        "codex.shell-snapshots",
        "Codex shell snapshots",
        Codex,
        Temp,
        Subtree,
        Recognized,
        "ai.codex.home",
        "shell_snapshots",
        CXS
    ),
    under!(
        "codex.tmp",
        "Codex per-process helper files",
        Codex,
        Temp,
        Subtree,
        Recognized,
        "ai.codex.home",
        "tmp",
        CXS
    ),
    under!(
        "codex.cache",
        "Codex connector and plugin catalog cache",
        Codex,
        Cache,
        Subtree,
        Recognized,
        "ai.codex.home",
        "cache",
        CXS
    ),
    under!(
        "codex.models-cache",
        "Codex model catalog cache",
        Codex,
        Cache,
        Entry,
        Recognized,
        "ai.codex.home",
        "models_cache.json",
        CXS
    ),
    under!(
        "codex.plugins",
        "Codex installed plugins",
        Codex,
        Plugin,
        Subtree,
        Recognized,
        "ai.codex.home",
        "plugins",
        CXS
    ),
    under!(
        "codex.state-db",
        "Codex state database",
        Codex,
        State,
        Entry,
        Recognized,
        "ai.codex.home",
        "state_5.sqlite",
        CXS
    ),
    under!(
        "codex.logs-db",
        "Codex log database",
        Codex,
        Log,
        Entry,
        Recognized,
        "ai.codex.home",
        "logs_2.sqlite",
        CXS
    ),
    under!(
        "codex.instructions",
        "Codex user instructions",
        Codex,
        Memory,
        Entry,
        Recognized,
        "ai.codex.home",
        "AGENTS.md",
        CXS
    ),
    target!(
        "codex.app-support",
        "Codex data directory (other contents)",
        Codex,
        State,
        Subtree,
        Recognized,
        "ai.codex.app-support",
        "targets.md"
    ),
];
