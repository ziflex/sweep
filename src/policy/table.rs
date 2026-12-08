//! The built-in policy inventory: plain data, like the classification
//! rule tables. Every policy and every evidence key is documented in
//! docs/policy.md and docs/research/sources.md (unit tests enforce it).
//!
//! Most classification rules deliberately have no policy: their artifacts
//! resolve to `unknown`. A policy is added only where research qualified
//! the consequences of removal.

use super::model::Disposition::{Conditional, Protected, Regenerable, Retain, ToolManaged};
use super::model::EvidenceStatus::{
    Conventional, Documented, ExperimentallyObserved, SourceConfirmed,
};
use super::model::Impact::*;
use super::model::Precondition::*;
use super::model::{EvidenceRef, Mechanism, Policy, Version, Versions};

const fn ev(status: super::model::EvidenceStatus, source: &'static str) -> EvidenceRef {
    EvidenceRef { status, source }
}

// Evidence (docs/research/sources.md).
const CODEX_SRC: EvidenceRef = ev(SourceConfirmed, "codex-source");
const CODEX_EXP: EvidenceRef = ev(ExperimentallyObserved, "codex-experiment");
const CLAUDE_DOCS: EvidenceRef = ev(Documented, "claude-code-docs");
const CLAUDE_EXP: EvidenceRef = ev(ExperimentallyObserved, "claude-code-experiment");
const ELECTRON: EvidenceRef = ev(Conventional, "electron-convention");
const CARGO: EvidenceRef = ev(Documented, "cargo-book");
const NPM: EvidenceRef = ev(Documented, "npm-docs");
const GIT: EvidenceRef = ev(Documented, "git-docs");
const MACOS: EvidenceRef = ev(Conventional, "macos-conventions");
const CRED_NAMES: EvidenceRef = ev(Documented, "credential-files");

/// Claude Code releases the documentation was read for (2.1.x line, read
/// with 2.1.335 installed). Later minors must be re-qualified.
const CLAUDE: Versions = Versions::Range {
    tool: "claude-code",
    from: Version::new(2, 1, 335),
    until: Some(Version::new(2, 2, 0)),
};

/// Codex releases matching the pinned source revision (0.174 pre-releases,
/// bundled as 0.174.0-alpha.17). File names such as `state_5.sqlite` carry
/// a schema version and change between releases.
const CODEX: Versions = Versions::Range {
    tool: "codex",
    from: Version::new(0, 174, 0),
    until: Some(Version::new(0, 175, 0)),
};

/// Project structure nested in an agent worktree: its consequences are the
/// worktree's (uncommitted changes, ownership), stated by the worktree
/// policy.
const WORKTREE_CONTENTS: &[&str] = &[
    "git.repository",
    "project.git",
    "project.rust",
    "project.go",
    "project.node",
    "project.pnpm-workspace",
    "project.maven",
    "project.gradle",
    "project.gradle-kts",
    "project.gradle-settings",
    "project.gradle-settings-kts",
    "project.python",
    "project.cmake",
    "project.swiftpm",
    "rust.src",
    "rust.tests",
    "rust.benches",
    "rust.examples",
    "jvm.src",
];

pub(super) static POLICIES: &[Policy] = &[
    // ---- Protected: credentials, user-authored content, personal data.
    Policy::new(
        "credentials",
        &[
            "claude.credentials",
            "codex.auth",
            "rust.cargo-credentials",
            "jvm.maven-security",
        ],
        Protected,
    )
    .impacts(&[AuthReset, PermanentInformationLoss])
    .requires(&[LossAcknowledged])
    .evidence(&[CLAUDE_DOCS, CODEX_SRC, CRED_NAMES])
    .versions(Versions::Stable)
    .explain(
        "Login credentials and tokens. Removing them signs the tool out; secrets kept only \
         there are lost. Logging out through the tool is the supported way to revoke them.",
    ),
    Policy::new(
        "ai.user-instructions",
        &["claude.instructions", "codex.instructions"],
        Protected,
    )
    .impacts(&[PermanentInformationLoss])
    .requires(&[LossAcknowledged])
    .evidence(&[CLAUDE_DOCS, CODEX_SRC])
    .versions(Versions::Stable)
    .explain("Instructions the user wrote for the agent. Nothing regenerates them."),
    Policy::new(
        "ai.memories",
        &["claude.auto-memory", "codex.memories"],
        Protected,
    )
    .impacts(&[PermanentInformationLoss])
    .requires(&[LossAcknowledged])
    .evidence(&[CLAUDE_DOCS, CODEX_SRC])
    .explain(
        "Knowledge the agent accumulated across sessions. Claude Code's retention sweep never \
         deletes it; Codex rebuilds memories only by re-running its memory pipeline over \
         sessions that may no longer exist.",
    ),
    Policy::new(
        "ai.user-extensions",
        &[
            "claude.skills",
            "claude.commands",
            "claude.agents",
            "codex.skills",
            "codex.prompts",
        ],
        Protected,
    )
    .impacts(&[PermanentInformationLoss])
    .requires(&[LossAcknowledged])
    .evidence(&[CLAUDE_DOCS, CODEX_SRC])
    .explain(
        "Skills, commands, subagents and prompts the user installed or wrote. Synced or bundled \
         copies inside are not told apart from user-authored ones, so the whole directory is \
         protected.",
    ),
    Policy::new(
        "ai.settings",
        &[
            "claude.settings",
            "claude.global-config",
            "claude.config-dir-global-config",
            "codex.config",
            "claude-desktop.config",
        ],
        Protected,
    )
    .impacts(&[ConfigReset, AuthReset, PermanentInformationLoss])
    .requires(&[LossAcknowledged])
    .evidence(&[CLAUDE_DOCS, CLAUDE_EXP, CODEX_SRC])
    .explain(
        "User settings and global state (account details, per-project trust, MCP servers). \
         The Claude Code documentation says not to delete .claude.json.",
    ),
    Policy::new(
        "personal-data",
        &[
            "personal.documents",
            "personal.desktop",
            "personal.downloads",
            "personal.pictures",
            "personal.movies",
            "personal.music",
            "personal.mail",
            "personal.messages",
            "personal.device-backups",
            "cloud.icloud-drive",
            "cloud.provider-storage",
        ],
        Protected,
    )
    .impacts(&[PermanentInformationLoss])
    .requires(&[LossAcknowledged])
    .evidence(&[MACOS])
    .versions(Versions::Stable)
    .explain("The user's own documents, messages, backups and synced cloud files."),
    // ---- Retain: authoritative history and state.
    Policy::new(
        "ai.transcripts",
        &["codex.sessions", "codex.archived-sessions"],
        Retain,
    )
    .impacts(&[
        SessionHistoryLoss,
        PermanentInformationLoss,
        ApplicationInconsistency,
    ])
    .requires(&[AppStopped, LossAcknowledged])
    .evidence(&[CODEX_SRC])
    .versions(CODEX)
    .mechanism(Mechanism::AppInterface(
        "archive or delete the thread in Codex",
    ))
    .explain(
        "Codex rollouts are the authoritative record of every thread; the state database \
         indexes them. Codex deletes a thread by removing its rollouts and its database rows \
         under a lifecycle lock, never by removing the directory.",
    ),
    Policy::new(
        "ai.prompt-history",
        &["claude.history", "codex.history"],
        Retain,
    )
    .impacts(&[SessionHistoryLoss])
    .requires(&[LossAcknowledged])
    .evidence(&[CLAUDE_DOCS, CODEX_SRC])
    .explain(
        "Prompt history for recall and search. Claude Code keeps it until deleted; Codex \
             trims it to its configured size.",
    ),
    Policy::new(
        "claude.user-work",
        &["claude.plans", "claude.tasks", "claude.uploads"],
        Retain,
    )
    .impacts(&[PermanentInformationLoss])
    .requires(&[LossAcknowledged, NoActiveSession])
    .evidence(&[CLAUDE_DOCS])
    .versions(CLAUDE)
    .mechanism(Mechanism::Setting("cleanupPeriodDays"))
    .explain(
        "Plans, task lists and uploaded files are user work. Claude Code's retention sweep \
         removes them after cleanupPeriodDays; sweep does not anticipate it.",
    ),
    Policy::new("ai.config-backups", &["claude.backups"], Retain)
        .impacts(&[RecoveryCheckpointLoss])
        .requires(&[LossAcknowledged])
        .evidence(&[CLAUDE_DOCS, CLAUDE_EXP])
        .versions(CLAUDE)
        .mechanism(Mechanism::Automatic(
            "keeps the five newest copies of .claude.json",
        ))
        .explain("Backups of .claude.json, the only way to recover it after corruption."),
    Policy::new("codex.state-db", &["codex.state-db"], Retain)
        .impacts(&[
            SessionHistoryLoss,
            PermanentInformationLoss,
            ApplicationInconsistency,
        ])
        .requires(&[AppStopped, LossAcknowledged])
        .evidence(&[CODEX_SRC])
        .versions(CODEX)
        .explain(
            "The state database is partly rebuilt from rollouts but also holds projects, \
             sections, goals and attachments that exist nowhere else. It is a WAL database: \
             its -wal and -shm files are part of it and are never removed separately.",
        ),
    Policy::new(
        "claude-desktop.web-storage",
        &["claude-desktop.local-storage", "claude-desktop.indexeddb"],
        Retain,
    )
    .impacts(&[AuthReset, ConfigReset, PermanentInformationLoss])
    .requires(&[AppStopped, LossAcknowledged])
    .evidence(&[ELECTRON])
    .explain("Browser-engine storage of the desktop application; may hold sign-in and state."),
    Policy::new("claude.project-config", &["claude.project-config"], Retain)
        .impacts(&[ConfigReset])
        .evidence(&[CLAUDE_DOCS])
        .explain(
            "Project settings, skills and local permission rules. Often version-controlled, \
             but settings.local.json is not.",
        ),
    Policy::new("git.repository", &["git.repository"], Retain)
        .impacts(&[UncommittedChangesLoss, PermanentInformationLoss])
        .requires(&[LossAcknowledged])
        .evidence(&[GIT])
        .versions(Versions::Stable)
        .explain(
            "Repository data: history, unpushed commits, stashes and configuration may exist \
             nowhere else.",
        ),
    // ---- Tool-managed: the tool has its own mechanism.
    Policy::new("claude.transcripts", &["claude.sessions"], ToolManaged)
        .impacts(&[
            SessionHistoryLoss,
            RecoveryCheckpointLoss,
            PermanentInformationLoss,
        ])
        .requires(&[NoActiveSession, LossAcknowledged, IdentityRevalidated])
        .evidence(&[CLAUDE_DOCS, CLAUDE_EXP])
        .versions(CLAUDE)
        .mechanism(Mechanism::Command("claude purge <project path>"))
        .explain(
            "Session transcripts enable resume, continue and rewind. Claude Code removes them \
             after cleanupPeriodDays (default 30); `claude purge` removes one project's \
             transcripts together with its history lines and configuration entry. Auto memory \
             inside is protected separately.",
        ),
    Policy::new("claude.file-history", &["claude.file-history"], ToolManaged)
        .impacts(&[RecoveryCheckpointLoss])
        .requires(&[NoActiveSession, LossAcknowledged, IdentityRevalidated])
        .evidence(&[CLAUDE_DOCS])
        .versions(CLAUDE)
        .mechanism(Mechanism::Setting("cleanupPeriodDays"))
        .explain(
            "Checkpoint snapshots that /rewind restores (the 100 most recent per session). The \
             retention sweep removes them with the session.",
        ),
    Policy::new(
        "claude.legacy",
        &["claude.legacy-todos", "claude.legacy-statsig"],
        ToolManaged,
    )
    .impacts(&[PermanentInformationLoss])
    .requires(&[LossAcknowledged, IdentityRevalidated])
    .evidence(&[CLAUDE_DOCS])
    .versions(CLAUDE)
    .mechanism(Mechanism::Automatic(
        "removed by the retention sweep; not written by current releases",
    ))
    .explain("Directories of earlier releases that Claude Code's own sweep removes."),
    Policy::new(
        "ai.shell-snapshots",
        &["claude.shell-snapshots", "codex.shell-snapshots"],
        ToolManaged,
    )
    .impacts(&[ApplicationInconsistency])
    .requires(&[NoActiveSession, IdentityRevalidated])
    .evidence(&[CLAUDE_DOCS, CODEX_SRC])
    .mechanism(Mechanism::Automatic(
        "removed on clean exit (Claude Code) or after three days (Codex)",
    ))
    .entries()
    .explain(
        "Snapshots of the user's shell environment applied to commands of a running session. \
         Both tools remove them themselves; a running session depends on its snapshot.",
    ),
    Policy::new("codex.logs-db", &["codex.logs-db"], ToolManaged)
        .impacts(&[PermanentInformationLoss, ApplicationInconsistency])
        .requires(&[AppStopped, LossAcknowledged, IdentityRevalidated])
        .evidence(&[CODEX_SRC])
        .versions(CODEX)
        .mechanism(Mechanism::Automatic("rows older than ten days are removed"))
        .explain(
            "Diagnostic log database with built-in ten-day retention and background \
             reclamation. A WAL database: its -wal and -shm files belong to it.",
        ),
    Policy::new("claude.plugins", &["claude.plugins"], ToolManaged)
        .impacts(&[NetworkDownload, ConfigReset, ApplicationInconsistency])
        .requires(&[AppStopped, IdentityRevalidated])
        .evidence(&[CLAUDE_DOCS, CLAUDE_EXP])
        .versions(CLAUDE)
        .mechanism(Mechanism::Command("claude plugin"))
        .explain(
            "Installed plugins, marketplaces and the install record, managed by `claude plugin` \
             commands. Per-plugin data may not be re-creatable.",
        ),
    Policy::new("codex.plugins", &["codex.plugins"], ToolManaged)
        .impacts(&[NetworkDownload, ApplicationInconsistency])
        .requires(&[AppStopped, IdentityRevalidated])
        .evidence(&[CODEX_SRC])
        .versions(CODEX)
        .mechanism(Mechanism::Command("codex plugin uninstall"))
        .explain(
            "Installed plugin cache; `codex plugin uninstall` removes a plugin and its cache.",
        ),
    Policy::new("node.npm-cache", &["node.npm-cache"], ToolManaged)
        .impacts(&[NetworkDownload, TemporaryPerformanceDegradation])
        .requires(&[AppStopped, IdentityRevalidated])
        .evidence(&[NPM])
        .versions(Versions::Stable)
        .mechanism(Mechanism::Command("npm cache verify"))
        .entries()
        .explain("The npm content cache; npm verifies and garbage-collects it itself."),
    // ---- Conditional: removal needs live validation.
    Policy::new(
        "ai.worktrees",
        &["claude.project-worktrees", "codex.worktrees"],
        Conditional,
    )
    .impacts(&[
        UncommittedChangesLoss,
        PermanentInformationLoss,
        ApplicationInconsistency,
    ])
    .requires(&[
        WorktreeClean,
        OwnershipEstablished,
        NoActiveSession,
        LossAcknowledged,
        IdentityRevalidated,
    ])
    .evidence(&[CLAUDE_DOCS, CODEX_SRC])
    .mechanism(Mechanism::Command("git worktree remove"))
    .entries()
    .covers(WORKTREE_CONTENTS)
    .explain(
        "Agent worktrees are linked Git worktrees with their own branches. Uncommitted, \
         untracked and ignored files and unpushed commits exist only there, and the source \
         repository keeps metadata about them. Each tool removes them through Git (Codex \
         refuses while ignored files are present; Claude Code removes clean ones on exit).",
    ),
    Policy::new(
        "ai.debug-logs",
        &["claude.debug", "codex.logs"],
        Conditional,
    )
    .impacts(&[PermanentInformationLoss])
    .requires(&[NoActiveSession, LossAcknowledged, IdentityRevalidated])
    .evidence(&[CLAUDE_DOCS, CODEX_SRC])
    .entries()
    .explain(
        "Diagnostic logs: written by running sessions, useful only for troubleshooting. Claude \
         Code's sweep also removes its debug logs.",
    ),
    Policy::new(
        "ai.session-runtime",
        &["claude.session-env", "claude.running-sessions", "codex.tmp"],
        Conditional,
    )
    .impacts(&[ApplicationInconsistency])
    .requires(&[AppStopped, NoActiveSession, IdentityRevalidated])
    .evidence(&[CLAUDE_DOCS, CODEX_SRC, CODEX_EXP])
    .entries()
    .explain(
        "Per-session environment, running-session records and per-process helper files. \
         Live sessions depend on them; the tools remove them when sessions end.",
    ),
    Policy::new("claude.paste-cache", &["claude.paste-cache"], Conditional)
        .impacts(&[SessionHistoryLoss])
        .requires(&[NoActiveSession, LossAcknowledged, IdentityRevalidated])
        .evidence(&[CLAUDE_DOCS])
        .versions(CLAUDE)
        .mechanism(Mechanism::Setting("cleanupPeriodDays"))
        .explain("Contents of large pastes; recalled prompts lose the pasted text."),
    Policy::new(
        "claude-desktop.web-caches",
        &[
            "claude-desktop.cache",
            "claude-desktop.code-cache",
            "claude-desktop.gpu-cache",
        ],
        Conditional,
    )
    .impacts(&[NetworkDownload, TemporaryPerformanceDegradation])
    .requires(&[AppStopped, IdentityRevalidated, LayoutVerified])
    .evidence(&[ELECTRON])
    .explain(
        "Browser-engine caches named by the Electron convention. The application is closed \
         source: the convention is not a contract.",
    ),
    Policy::new(
        "claude-desktop.logs",
        &["claude-desktop.logs", "claude-desktop.logs-library"],
        Conditional,
    )
    .impacts(&[PermanentInformationLoss])
    .requires(&[
        AppStopped,
        LossAcknowledged,
        IdentityRevalidated,
        LayoutVerified,
    ])
    .evidence(&[ELECTRON])
    .explain("Desktop application logs (diagnostics only, by convention)."),
    // ---- Regenerable: reproducible under documented conditions.
    Policy::new("codex.system-skills", &["codex.system-skills"], Regenerable)
        .impacts(&[TemporaryPerformanceDegradation])
        .requires(&[AppStopped, IdentityRevalidated])
        .evidence(&[CODEX_SRC])
        .versions(CODEX)
        .explain(
            "Skills embedded in the Codex binary, reinstalled into skills/.system at startup \
             (the directory is cleared and rewritten by Codex itself).",
        ),
    Policy::new(
        "codex.caches",
        &["codex.cache", "codex.models-cache"],
        Regenerable,
    )
    .impacts(&[NetworkDownload, TemporaryPerformanceDegradation])
    .requires(&[AppStopped, IdentityRevalidated])
    .evidence(&[CODEX_SRC])
    .versions(CODEX)
    .entries()
    .explain(
        "Connector, plugin-catalog and model-catalog caches, fetched again from the service \
         (network and sign-in required).",
    ),
    Policy::new("rust.target", &["rust.target"], Regenerable)
        .impacts(&[ExpensiveRecomputation])
        .requires(&[AppStopped, IdentityRevalidated])
        .evidence(&[CARGO])
        .versions(Versions::Stable)
        .mechanism(Mechanism::Command("cargo clean"))
        .explain(
            "Cargo build output, rebuilt by the next build; `cargo clean` is the documented way \
             to remove it.",
        ),
];
