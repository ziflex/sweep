//! The built-in policy inventory: plain data, like the classification
//! rule tables. Every policy and every evidence key is documented in
//! docs/policy.md and docs/research/sources.md (unit tests enforce it).
//!
//! Most classification rules deliberately have no policy: their artifacts
//! resolve to `unknown`. A policy is added only where research qualified
//! the consequences of removal. Disposition and capability are assessed
//! separately: a regenerable artifact can have no qualified approach, and
//! what a tool does itself is [`Lifecycle`] evidence, never an operation
//! sweep would run.

use super::model::Capability::{Coordinated, Native};
use super::model::Claim::{Consequences, Layout, Lifecycle as Lc, Regeneration, RemovalScope};
use super::model::Disposition::{Conditional, Protected, Regenerable, Retain};
use super::model::Effect::{
    ApplicationIndex, CompanionFiles, RepositoryMetadata, SharedConfiguration, SharedHistory,
    Unbounded, UnitContents,
};
use super::model::EvidenceStatus::{
    Conventional, Documented, SourceConfirmed, UncontrolledObservation,
};
use super::model::Impact::*;
use super::model::LifecycleKind::{
    ApplicationAction, AutomaticRetention, Command, Regeneration as Regenerates, Setting,
};
use super::model::Precondition::*;
use super::model::{
    Applicability, Correspondence, EvidenceRef, Lifecycle, Member, Names, Policy, Release,
    SQLITE_COMPANIONS, Token, UnitModel, Version,
};
use crate::classify::model::Ecosystem;

// ---- Version applicability (docs/research/README.md, *Environment*).

/// Claude Code: the documentation was read, and the experiments ran, with
/// 2.1.335 installed. Nothing establishes other releases.
const CLAUDE_V: Applicability = Applicability::Exact {
    tool: "claude-code",
    releases: &[Release::new(Version::new(2, 1, 335))],
};

/// Codex: source read at a pinned commit of the default branch. No release
/// is established to have been built from it: the `rust-v0.174.0-alpha.17`
/// tag points at another commit (`097a2c3…`, which the pinned commit
/// diverged from), and the code read for shell snapshots differs between
/// them. Matching file names in an experiment are not a correspondence
/// (docs/research/sources.md). The research describes the revision, not an
/// installed binary.
const CODEX_V: Applicability = Applicability::Pinned {
    tool: "codex",
    revision: "342ed2d7056a53e9788f3badb9be21beb825b0d9",
    correspondence: Correspondence::Unestablished,
};

/// Cargo's `target` directory and `cargo clean` are long-standing,
/// documented behaviour that does not depend on a release.
const CARGO_V: Applicability = Applicability::Independent {
    basis: "cargo-book",
};

// ---- Evidence (docs/research/sources.md). Each item states what it
// establishes (claims), for which family of rules and which releases.

const fn ev(
    status: super::model::EvidenceStatus,
    source: &'static str,
    claims: &[super::model::Claim],
) -> EvidenceRef {
    EvidenceRef::new(status, source, claims)
}

const CLAUDE_DOCS: EvidenceRef = ev(Documented, "claude-code-docs", &[Layout, Consequences, Lc])
    .family(Ecosystem::Claude)
    .applies(CLAUDE_V);
/// The documentation also states that Claude Code removes these per-session
/// files itself (on exit, by the retention sweep): removing one file is a
/// bounded effect the tool already produces.
const CLAUDE_DOCS_REMOVAL: EvidenceRef = ev(
    Documented,
    "claude-code-docs",
    &[Layout, Consequences, Lc, RemovalScope],
)
.family(Ecosystem::Claude)
.applies(CLAUDE_V);
/// Isolation was not established (docs/research/README.md, *Experiment
/// isolation*): layout only.
const CLAUDE_EXP: EvidenceRef = ev(UncontrolledObservation, "claude-code-experiment", &[Layout])
    .family(Ecosystem::Claude)
    .applies(CLAUDE_V);
const CODEX_SRC: EvidenceRef = ev(SourceConfirmed, "codex-source", &[Layout, Consequences, Lc])
    .family(Ecosystem::Codex)
    .applies(CODEX_V);
/// The code read refetches these caches; it says nothing about what else
/// refers to them, so no removal scope.
const CODEX_SRC_REGEN: EvidenceRef = ev(
    SourceConfirmed,
    "codex-source",
    &[Layout, Consequences, Lc, Regeneration],
)
.family(Ecosystem::Codex)
.applies(CODEX_V);
/// Codex clears and rewrites `skills/.system` from its binary at start-up.
const CODEX_SRC_REGEN_REMOVAL: EvidenceRef = ev(
    SourceConfirmed,
    "codex-source",
    &[Layout, Consequences, Lc, Regeneration, RemovalScope],
)
.family(Ecosystem::Codex)
.applies(CODEX_V);
/// Codex removes snapshot files itself after three days.
const CODEX_SRC_REMOVAL: EvidenceRef = ev(
    SourceConfirmed,
    "codex-source",
    &[Layout, Consequences, Lc, RemovalScope],
)
.family(Ecosystem::Codex)
.applies(CODEX_V);
const CODEX_EXP: EvidenceRef = ev(UncontrolledObservation, "codex-experiment", &[Layout])
    .family(Ecosystem::Codex)
    .applies(CODEX_V);
const ELECTRON: EvidenceRef = ev(Conventional, "electron-convention", &[Layout, Consequences]);
const CARGO: EvidenceRef = ev(
    Documented,
    "cargo-book",
    &[Layout, Consequences, Lc, Regeneration, RemovalScope],
)
.family(Ecosystem::Rust)
.applies(CARGO_V);
const NPM: EvidenceRef =
    ev(Documented, "npm-docs", &[Layout, Consequences, Lc]).family(Ecosystem::Node);
const GIT: EvidenceRef = ev(Documented, "git-docs", &[Layout, Consequences, Lc]);
const MACOS: EvidenceRef = ev(Conventional, "macos-conventions", &[Layout, Consequences]);
/// Where `user-dirs.dirs` puts the user's folders, read in source.
const XDG_DIRS: EvidenceRef = ev(SourceConfirmed, "xdg-user-dirs", &[Layout]);
/// That those folders hold the user's own files: their stated role.
const XDG_FOLDERS: EvidenceRef = ev(Conventional, "xdg-user-folders", &[Consequences]);
const CRED_NAMES: EvidenceRef = ev(Documented, "credential-files", &[Layout, Consequences]);

/// Project structure nested in an agent worktree: its consequences are the
/// worktree's (uncommitted changes, ownership), stated by the worktree
/// policy, and only inside a qualified linked worktree.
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

// ---- Member names (docs/policy.md, *Units*). A collection's members are
// the tool's artifacts only where research states their names.

/// Claude Code's `.claude.json` backups, `backups/.claude.json.backup.<ms>`:
/// observed in an experiment whose isolation was not established, so the
/// format never qualifies membership.
const CLAUDE_BACKUP_NAMES: Names = Names::Format {
    patterns: &[&[Token::Lit(".claude.json.backup."), Token::Digits]],
    basis: "claude-code-experiment",
};

/// Codex shell snapshots, `shell_snapshots/<thread id>.<nanoseconds>.<sh|ps1>`
/// (and the older `<thread id>.<sh|ps1>` its cleanup still parses), as
/// written by `core/src/shell_snapshot.rs` at the pinned revision. Thread
/// ids are UUIDs. The revision has no release correspondence, so this
/// never qualifies membership for an installed release.
const CODEX_SNAPSHOT_NAMES: Names = Names::Format {
    patterns: &[
        &[
            Token::Uuid,
            Token::Lit("."),
            Token::Digits,
            Token::Lit("."),
            Token::OneOf(&["sh", "ps1"]),
        ],
        &[Token::Uuid, Token::Lit("."), Token::OneOf(&["sh", "ps1"])],
    ],
    basis: "codex-source",
};

const CLEANUP_PERIOD: Lifecycle = Lifecycle::new(
    Setting,
    "Claude Code's retention sweep removes entries older than cleanupPeriodDays (default 30)",
    &[UnitContents],
    "claude-code-docs",
);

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
    .lifecycle(&[
        Lifecycle::new(
            Command,
            "/logout removes Claude Code's stored credentials",
            &[UnitContents],
            "claude-code-docs",
        ),
        Lifecycle::new(
            Command,
            "codex logout removes Codex's stored credentials",
            &[UnitContents],
            "codex-source",
        ),
    ])
    .explain(
        "Login credentials and tokens. Removing them signs the tool out; secrets kept only \
         there are lost.",
    ),
    Policy::new(
        "ai.user-instructions",
        &["claude.instructions", "codex.instructions"],
        Protected,
    )
    .impacts(&[PermanentInformationLoss])
    .requires(&[LossAcknowledged])
    .evidence(&[CLAUDE_DOCS, CODEX_SRC])
    .explain("Instructions the user wrote for the agent. Nothing regenerates them."),
    Policy::new(
        "ai.memories",
        &["claude.auto-memory", "codex.memories"],
        Protected,
    )
    .impacts(&[PermanentInformationLoss])
    .requires(&[LossAcknowledged])
    .evidence(&[CLAUDE_DOCS, CODEX_SRC])
    .lifecycle(&[
        Lifecycle::new(
            Command,
            "claude purge <project path> also removes the project's auto memory",
            &[
                UnitContents,
                SharedHistory,
                SharedConfiguration,
                ApplicationIndex,
            ],
            "claude-code-docs",
        ),
        Lifecycle::new(
            Command,
            "codex debug clear-memories resets the memory roots and the memory databases",
            &[UnitContents, ApplicationIndex],
            "codex-source",
        ),
    ])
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
    .unit(UnitModel::Unresolved)
    .impacts(&[PermanentInformationLoss])
    .requires(&[LossAcknowledged])
    .evidence(&[CLAUDE_DOCS, CODEX_SRC])
    .explain(
        "Skills, commands, subagents and prompts the user installed or wrote. Synced or bundled \
         copies inside are not told apart from user-authored ones, so the whole directory is \
         protected and its units are not established.",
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
    .unit(UnitModel::Unresolved)
    .impacts(&[PermanentInformationLoss])
    .requires(&[LossAcknowledged])
    .evidence(&[MACOS])
    .explain("The user's own documents, messages, backups and synced cloud files."),
    Policy::new(
        "personal-data.xdg",
        &[
            "personal.xdg-desktop",
            "personal.xdg-download",
            "personal.xdg-documents",
            "personal.xdg-music",
            "personal.xdg-pictures",
            "personal.xdg-videos",
        ],
        Protected,
    )
    .unit(UnitModel::Unresolved)
    .impacts(&[PermanentInformationLoss])
    .requires(&[LossAcknowledged])
    .evidence(&[XDG_DIRS, XDG_FOLDERS])
    .explain("The user's own folders, as named in user-dirs.dirs."),
    // ---- Retain: authoritative history and state.
    Policy::new(
        "ai.transcripts",
        &["codex.sessions", "codex.archived-sessions"],
        Retain,
    )
    .capability(Coordinated)
    .unit(UnitModel::Unresolved)
    .effects(&[UnitContents, ApplicationIndex])
    .impacts(&[
        SessionHistoryLoss,
        PermanentInformationLoss,
        ApplicationInconsistency,
    ])
    .requires(&[AppStopped, LossAcknowledged])
    .evidence(&[CODEX_SRC])
    .lifecycle(&[Lifecycle::new(
        ApplicationAction,
        "archive moves a thread's rollout to archived_sessions; delete removes its rollouts and \
         then its state-database rows under a per-thread lifecycle lock",
        &[UnitContents, ApplicationIndex],
        "codex-source",
    )])
    .explain(
        "Codex rollouts are the authoritative record of every thread; the state database \
         indexes them, so removing a rollout leaves dangling thread rows.",
    ),
    Policy::new(
        "ai.prompt-history",
        &["claude.history", "codex.history"],
        Retain,
    )
    .impacts(&[SessionHistoryLoss])
    .requires(&[LossAcknowledged])
    .evidence(&[CLAUDE_DOCS, CODEX_SRC])
    .lifecycle(&[Lifecycle::new(
        Setting,
        "Codex trims history.jsonl to history.max_bytes when configured",
        &[UnitContents],
        "codex-source",
    )])
    .explain(
        "Prompt history for recall and search, one file shared by every project. Claude Code \
         keeps it until deleted; Codex trims it to its configured size.",
    ),
    Policy::new(
        "claude.user-work",
        &["claude.plans", "claude.tasks", "claude.uploads"],
        Retain,
    )
    .unit(UnitModel::Unresolved)
    .effects(&[UnitContents, ApplicationIndex])
    .impacts(&[PermanentInformationLoss])
    .requires(&[LossAcknowledged, NoActiveSession])
    .evidence(&[CLAUDE_DOCS])
    .lifecycle(&[CLEANUP_PERIOD])
    .explain(
        "Plans, task lists and uploaded files are user work, referenced by sessions. Claude \
         Code's retention sweep removes them after cleanupPeriodDays; sweep does not \
         anticipate it.",
    ),
    Policy::new("ai.config-backups", &["claude.backups"], Retain)
        .unit(UnitModel::Members(Member::File(CLAUDE_BACKUP_NAMES)))
        .impacts(&[RecoveryCheckpointLoss])
        .requires(&[LossAcknowledged])
        .evidence(&[CLAUDE_DOCS, CLAUDE_EXP])
        .lifecycle(&[Lifecycle::new(
            AutomaticRetention,
            "Claude Code keeps the five newest copies of .claude.json",
            &[UnitContents],
            "claude-code-docs",
        )])
        .explain("Backups of .claude.json, the only way to recover it after corruption."),
    Policy::new("codex.state-db", &["codex.state-db"], Retain)
        .capability(Coordinated)
        .unit(UnitModel::WithCompanions(SQLITE_COMPANIONS))
        .effects(&[UnitContents, CompanionFiles, ApplicationIndex])
        .impacts(&[
            SessionHistoryLoss,
            PermanentInformationLoss,
            ApplicationInconsistency,
        ])
        .requires(&[AppStopped, LossAcknowledged])
        .evidence(&[CODEX_SRC])
        .lifecycle(&[Lifecycle::new(
            Regenerates,
            "on corruption at start-up Codex backs up the damaged file and creates an empty one",
            &[UnitContents, CompanionFiles],
            "codex-source",
        )])
        .explain(
            "The state database is partly rebuilt from rollouts but also holds projects, \
             sections, goals and attachments that exist nowhere else. It is a WAL database: \
             its -wal and -shm files are part of the same unit and are never removed \
             separately.",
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
        .explain(
            "Repository data: history, unpushed commits, stashes and configuration may exist \
             nowhere else.",
        ),
    Policy::new("claude.transcripts", &["claude.sessions"], Retain)
        .capability(Coordinated)
        .unit(UnitModel::Unresolved)
        .effects(&[
            UnitContents,
            ApplicationIndex,
            SharedHistory,
            SharedConfiguration,
        ])
        .impacts(&[
            SessionHistoryLoss,
            RecoveryCheckpointLoss,
            PermanentInformationLoss,
        ])
        .requires(&[NoActiveSession, LossAcknowledged])
        .evidence(&[CLAUDE_DOCS, CLAUDE_EXP])
        .lifecycle(&[
            CLEANUP_PERIOD,
            Lifecycle::new(
                Command,
                "claude purge <project path> removes one project's transcripts together with its \
                 auto memory, tasks, debug and checkpoint entries, its history lines and its \
                 .claude.json entry",
                &[
                    UnitContents,
                    SharedHistory,
                    SharedConfiguration,
                    ApplicationIndex,
                ],
                "claude-code-docs",
            ),
        ])
        .explain(
            "Session transcripts enable resume, continue and rewind. A project directory also \
             holds auto memory, which is protected; the unit of one session (its transcript \
             and its session directory) is not established. The tool's own removal edits \
             shared history and configuration as well.",
        ),
    // ---- Conditional: removal depends on additional qualification.
    Policy::new("claude.file-history", &["claude.file-history"], Conditional)
        .capability(Coordinated)
        .unit(UnitModel::Members(Member::Directory(Names::Unestablished)))
        .effects(&[UnitContents, ApplicationIndex])
        .impacts(&[RecoveryCheckpointLoss])
        .requires(&[NoActiveSession, LossAcknowledged, IdentityRevalidated])
        .evidence(&[CLAUDE_DOCS])
        .lifecycle(&[CLEANUP_PERIOD])
        .explain(
            "Checkpoint snapshots, one directory per session, that /rewind restores (the 100 \
             most recent per session). The session's transcript refers to them.",
        ),
    Policy::new(
        "claude.legacy",
        &["claude.legacy-todos", "claude.legacy-statsig"],
        Conditional,
    )
    .impacts(&[PermanentInformationLoss])
    .requires(&[LossAcknowledged, IdentityRevalidated])
    .evidence(&[CLAUDE_DOCS])
    .lifecycle(&[Lifecycle::new(
        AutomaticRetention,
        "removed by Claude Code's retention sweep; not written by current releases",
        &[UnitContents],
        "claude-code-docs",
    )])
    .explain(
        "Directories of earlier releases that Claude Code's own sweep removes. Their removal \
         scope is not established.",
    ),
    Policy::new(
        "claude.shell-snapshots",
        &["claude.shell-snapshots"],
        Conditional,
    )
    .unit(UnitModel::Members(Member::File(Names::Unestablished)))
    .impacts(&[ApplicationInconsistency])
    .requires(&[NoActiveSession, IdentityRevalidated])
    .evidence(&[CLAUDE_DOCS_REMOVAL])
    .lifecycle(&[Lifecycle::new(
        AutomaticRetention,
        "Claude Code removes a session's snapshot on clean exit; the retention sweep clears \
         leftovers",
        &[UnitContents],
        "claude-code-docs",
    )])
    .explain(
        "Snapshots of the user's shell environment, applied to commands of a running session. \
         Claude Code removes them itself, but the documentation does not say what the files are \
         named, so nothing establishes which entries of the directory are its snapshots.",
    ),
    Policy::new(
        "codex.shell-snapshots",
        &["codex.shell-snapshots"],
        Conditional,
    )
    .unit(UnitModel::Members(Member::File(CODEX_SNAPSHOT_NAMES)))
    .impacts(&[ApplicationInconsistency])
    .requires(&[NoActiveSession, IdentityRevalidated])
    .evidence(&[CODEX_SRC_REMOVAL])
    .lifecycle(&[Lifecycle::new(
        AutomaticRetention,
        "Codex removes snapshots whose thread is gone or older than three days",
        &[UnitContents],
        "codex-source",
    )])
    .explain(
        "Snapshots of the user's shell environment, one file per thread, applied to commands of \
         a running thread. The source revision read names and removes them itself; no release \
         is established to correspond to it.",
    ),
    Policy::new("codex.logs-db", &["codex.logs-db"], Conditional)
        .unit(UnitModel::WithCompanions(SQLITE_COMPANIONS))
        .effects(&[UnitContents, CompanionFiles])
        .impacts(&[PermanentInformationLoss, ApplicationInconsistency])
        .requires(&[AppStopped, LossAcknowledged, IdentityRevalidated])
        .evidence(&[CODEX_SRC])
        .lifecycle(&[Lifecycle::new(
            AutomaticRetention,
            "rows older than ten days are deleted and the space reclaimed in the background",
            &[UnitContents],
            "codex-source",
        )])
        .explain(
            "Diagnostic log database with built-in ten-day retention of its rows. A WAL \
             database: its -wal and -shm files belong to it. What Codex does when the file is \
             missing was not established.",
        ),
    Policy::new("claude.plugins", &["claude.plugins"], Retain)
        .capability(Coordinated)
        .effects(&[UnitContents, SharedConfiguration, ApplicationIndex])
        .impacts(&[
            NetworkDownload,
            ConfigReset,
            ApplicationInconsistency,
            PermanentInformationLoss,
        ])
        .requires(&[AppStopped, LossAcknowledged])
        .evidence(&[CLAUDE_DOCS, CLAUDE_EXP])
        .lifecycle(&[
            Lifecycle::new(
                Command,
                "claude plugin commands and marketplace removal uninstall plugins",
                &[UnitContents, SharedConfiguration, ApplicationIndex],
                "claude-code-docs",
            ),
            Lifecycle::new(
                AutomaticRetention,
                "the retention sweep empties plugins/.trash",
                &[UnitContents],
                "claude-code-docs",
            ),
        ])
        .explain(
            "Installed plugins, marketplaces and the install record; configuration refers to \
             them, and per-plugin data may not be re-creatable.",
        ),
    Policy::new("codex.plugins", &["codex.plugins"], Conditional)
        .effects(&[UnitContents, Unbounded])
        .impacts(&[NetworkDownload, ApplicationInconsistency])
        .requires(&[AppStopped, IdentityRevalidated])
        .evidence(&[CODEX_SRC])
        .lifecycle(&[Lifecycle::new(
            Command,
            "codex plugin uninstall removes a plugin and its local cache",
            &[UnitContents, Unbounded],
            "codex-source",
        )])
        .explain(
            "Installed plugin cache. What else refers to an installed plugin was not \
             established.",
        ),
    Policy::new("node.npm-cache", &["node.npm-cache"], Conditional)
        .effects(&[UnitContents, Unbounded])
        .impacts(&[NetworkDownload, TemporaryPerformanceDegradation])
        .requires(&[AppStopped, IdentityRevalidated])
        .evidence(&[NPM])
        .lifecycle(&[Lifecycle::new(
            Command,
            "npm cache verify garbage-collects and verifies the content cache",
            &[UnitContents],
            "npm-docs",
        )])
        .explain(
            "The npm directory: the documented content cache plus other npm data (npx \
             installs, logs). The cache's boundary inside it is not established.",
        ),
    Policy::new(
        "ai.worktrees",
        &["claude.project-worktrees", "codex.worktrees"],
        Conditional,
    )
    .capability(Coordinated)
    .unit(UnitModel::Members(Member::LinkedWorktree))
    .effects(&[UnitContents, RepositoryMetadata])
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
    .evidence(&[CLAUDE_DOCS, CODEX_SRC, GIT])
    .covers(WORKTREE_CONTENTS)
    .lifecycle(&[
        Lifecycle::new(
            Command,
            "git worktree remove refuses modified or untracked files but deletes ignored files, \
             and removes the repository's administrative entry",
            &[UnitContents, RepositoryMetadata],
            "git-docs",
        ),
        Lifecycle::new(
            Command,
            "git worktree prune removes administrative entries of worktrees that no longer exist",
            &[RepositoryMetadata],
            "git-docs",
        ),
        Lifecycle::new(
            AutomaticRetention,
            "the Codex desktop application keeps the newest worktrees and refuses ones with \
             ignored files",
            &[UnitContents, RepositoryMetadata],
            "codex-source",
        ),
        Lifecycle::new(
            AutomaticRetention,
            "Claude Code removes clean, unnamed worktrees on exit",
            &[UnitContents, RepositoryMetadata],
            "claude-code-docs",
        ),
    ])
    .explain(
        "Agent worktrees are linked Git worktrees with their own branches. Uncommitted, \
         untracked and ignored files and unpushed commits exist only there, and the source \
         repository keeps metadata about each of them, so removing one is coordinated with \
         that repository.",
    ),
    Policy::new("claude.debug-logs", &["claude.debug"], Conditional)
        .unit(UnitModel::Members(Member::File(Names::Unestablished)))
        .impacts(&[PermanentInformationLoss])
        .requires(&[NoActiveSession, LossAcknowledged, IdentityRevalidated])
        .evidence(&[CLAUDE_DOCS_REMOVAL])
        .lifecycle(&[CLEANUP_PERIOD])
        .explain(
            "Diagnostic logs, one file per session, useful only for troubleshooting and \
             written by running sessions. Claude Code's sweep removes the files itself, but the \
             documentation does not say what they are named, so nothing establishes which \
             entries of the directory are its logs.",
        ),
    Policy::new("codex.logs", &["codex.logs"], Conditional)
        .impacts(&[PermanentInformationLoss])
        .requires(&[AppStopped, LossAcknowledged, IdentityRevalidated])
        .evidence(&[CODEX_SRC])
        .explain(
            "The terminal UI's text log, appended to by running processes; no rotation was \
             found, and what Codex does when it is missing was not established.",
        ),
    Policy::new(
        "ai.session-runtime",
        &["claude.session-env", "claude.running-sessions", "codex.tmp"],
        Conditional,
    )
    .capability(Coordinated)
    .unit(UnitModel::Unresolved)
    .effects(&[UnitContents, ApplicationIndex])
    .impacts(&[ApplicationInconsistency])
    .requires(&[AppStopped, NoActiveSession, IdentityRevalidated])
    .evidence(&[CLAUDE_DOCS, CODEX_SRC, CODEX_EXP])
    .lifecycle(&[
        Lifecycle::new(
            AutomaticRetention,
            "Claude Code removes a session's records on exit",
            &[UnitContents],
            "claude-code-docs",
        ),
        Lifecycle::new(
            AutomaticRetention,
            "a later Codex invocation removes helper directories whose lock is free",
            &[UnitContents],
            "codex-source",
        ),
    ])
    .explain(
        "Per-session environment, running-session records and per-process helper files, \
         guarded by locks and read by other live sessions.",
    ),
    Policy::new("claude.paste-cache", &["claude.paste-cache"], Conditional)
        .capability(Coordinated)
        .unit(UnitModel::Unresolved)
        .effects(&[UnitContents, ApplicationIndex])
        .impacts(&[SessionHistoryLoss])
        .requires(&[NoActiveSession, LossAcknowledged, IdentityRevalidated])
        .evidence(&[CLAUDE_DOCS])
        .lifecycle(&[CLEANUP_PERIOD])
        .explain(
            "Contents of large pastes, referenced by transcripts; recalled prompts lose the \
             pasted text.",
        ),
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
    // ---- Regenerable: reproducible under established conditions.
    Policy::new("codex.system-skills", &["codex.system-skills"], Regenerable)
        .impacts(&[TemporaryPerformanceDegradation])
        .requires(&[AppStopped, IdentityRevalidated])
        .evidence(&[CODEX_SRC_REGEN_REMOVAL])
        .lifecycle(&[Lifecycle::new(
            Regenerates,
            "Codex clears skills/.system and reinstalls the skills embedded in its binary at \
             start-up",
            &[UnitContents],
            "codex-source",
        )])
        .explain(
            "Skills embedded in the Codex binary, reinstalled into skills/.system at startup \
             (the directory is cleared and rewritten by Codex itself, in the source revision \
             read). No release is established to correspond to that revision, so sweep has no \
             qualified approach of its own.",
        ),
    Policy::new(
        "codex.caches",
        &["codex.cache", "codex.models-cache"],
        Regenerable,
    )
    .impacts(&[NetworkDownload, TemporaryPerformanceDegradation])
    .requires(&[AppStopped, IdentityRevalidated])
    .evidence(&[CODEX_SRC_REGEN])
    .lifecycle(&[Lifecycle::new(
        Regenerates,
        "connector, plugin-catalog and model-catalog data are fetched again from the service",
        &[UnitContents],
        "codex-source",
    )])
    .explain(
        "Connector, plugin-catalog and model-catalog caches, fetched again from the service \
         (network and sign-in required). What else refers to them was not established.",
    ),
    Policy::new("rust.target", &["rust.target"], Regenerable)
        .capability(Native)
        .impacts(&[ExpensiveRecomputation])
        .requires(&[AppStopped, IdentityRevalidated])
        .evidence(&[CARGO])
        .lifecycle(&[Lifecycle::new(
            Command,
            "cargo clean removes the target directory",
            &[UnitContents],
            "cargo-book",
        )])
        .explain("Cargo build output, rebuilt by the next build."),
];
