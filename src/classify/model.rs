//! The vocabulary of classification: what an entry is (ecosystem, kind),
//! why we think so (basis, confidence, scope) and the compiled rule type.
//!
//! None of these words says anything about *permission*. A `cache` is a
//! description of contents; whether it may be removed is a different
//! question that this crate does not answer (docs/classification.md,
//! *Safety limitations*).

macro_rules! name_enum {
    ($(#[$m:meta])* $n:ident { $($(#[$vm:meta])* $var:ident => $s:literal),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        #[repr(u8)]
        pub enum $n { $($(#[$vm])* $var),+ }

        impl $n {
            /// Every value, in declaration order.
            pub const ALL: &'static [$n] = &[$($n::$var),+];

            /// Stable machine name (CLI values and JSON).
            pub fn as_str(self) -> &'static str {
                match self { $($n::$var => $s),+ }
            }

            /// Inverse of [`Self::as_str`].
            pub fn parse(s: &str) -> Option<$n> {
                match s { $($s => Some($n::$var),)+ _ => None }
            }

            /// Comma-separated list of the machine names (usage messages).
            pub fn names() -> String {
                [$($s),+].join(", ")
            }
        }
    };
}

name_enum! {
    /// The tool or ecosystem an entry belongs to.
    Ecosystem {
        Codex => "codex",
        Claude => "claude",
        Rust => "rust",
        Go => "go",
        Node => "node",
        Jvm => "jvm",
        Python => "python",
        Cpp => "cpp",
        Apple => "apple",
        Homebrew => "homebrew",
        Testing => "testing",
        Ide => "ide",
        Git => "git",
        Macos => "macos",
        Personal => "personal",
        Cloud => "cloud",
        Generic => "generic",
    }
}

impl Ecosystem {
    pub fn label(self) -> &'static str {
        match self {
            Ecosystem::Codex => "Codex",
            Ecosystem::Claude => "Claude",
            Ecosystem::Rust => "Rust",
            Ecosystem::Go => "Go",
            Ecosystem::Node => "Node.js",
            Ecosystem::Jvm => "JVM",
            Ecosystem::Python => "Python",
            Ecosystem::Cpp => "C/C++",
            Ecosystem::Apple => "Apple development",
            Ecosystem::Homebrew => "Homebrew",
            Ecosystem::Testing => "Testing",
            Ecosystem::Ide => "IDEs and editors",
            Ecosystem::Git => "Git",
            Ecosystem::Macos => "macOS applications",
            Ecosystem::Personal => "Personal data",
            Ecosystem::Cloud => "Cloud storage",
            Ecosystem::Generic => "Generic",
        }
    }
}

name_enum! {
    /// What kind of storage an entry holds. Descriptive only.
    Kind {
        Build => "build",
        Cache => "cache",
        Dependency => "dependency",
        Toolchain => "toolchain",
        Log => "log",
        Session => "session",
        History => "history",
        Config => "config",
        Credentials => "credentials",
        Memory => "memory",
        Plugin => "plugin",
        Temp => "temp",
        Output => "output",
        Workspace => "workspace",
        State => "state",
        AppData => "app-data",
        Backup => "backup",
        Mail => "mail",
        Messages => "messages",
        Cloud => "cloud",
        Documents => "documents",
        Project => "project",
        Source => "source",
        Repository => "repository",
        Platform => "platform",
        Home => "home",
    }
}

impl Kind {
    /// Kinds that describe project structure or a tool's home rather than a
    /// storage artifact: counted and listed as artifacts only when asked for
    /// by kind.
    pub fn is_structural(self) -> bool {
        matches!(self, Kind::Project | Kind::Home | Kind::Source)
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::Build => "Build output",
            Kind::Cache => "Cache",
            Kind::Dependency => "Installed dependencies",
            Kind::Toolchain => "Toolchains and tools",
            Kind::Log => "Logs",
            Kind::Session => "Sessions",
            Kind::History => "History",
            Kind::Config => "Configuration",
            Kind::Credentials => "Credentials",
            Kind::Memory => "Memories and instructions",
            Kind::Plugin => "Plugins and extensions",
            Kind::Temp => "Temporary storage",
            Kind::Output => "Generated output",
            Kind::Workspace => "Agent workspaces",
            Kind::State => "Application state",
            Kind::AppData => "Application support data",
            Kind::Backup => "Device backups",
            Kind::Mail => "Mail",
            Kind::Messages => "Messages",
            Kind::Cloud => "Cloud storage",
            Kind::Documents => "User documents",
            Kind::Project => "Development projects",
            Kind::Source => "Project source",
            Kind::Repository => "Repository data",
            Kind::Platform => "Platform and simulator data",
            Kind::Home => "Tool homes (mixed contents)",
        }
    }
}

name_enum! {
    /// How strongly the evidence supports a label. Never a permission.
    Confidence {
        /// A registered location or a documented layout names the entry.
        Recognized => "recognized",
        /// Project context, a naming convention, or inheritance.
        Inferred => "inferred",
        /// The name or layout fits, but context is missing or conflicts.
        Ambiguous => "ambiguous",
    }
}

name_enum! {
    /// What kind of evidence produced a label, most specific first.
    Basis {
        /// The entry is a resolved, registered target location.
        Registered => "registered-location",
        /// A recognized layout below a known location, or of the directory
        /// itself (signature files).
        Layout => "layout",
        /// A project marker in the scanned parent directory.
        Project => "project-marker",
        /// A well-established name, with no further context.
        Naming => "naming-convention",
    }
}

name_enum! {
    /// Whether a label describes the entry alone or its whole subtree.
    Scope {
        Entry => "entry",
        Subtree => "subtree",
    }
}

name_enum! {
    /// Independent sources of labels. An entry can carry one label of each
    /// layer; they complement each other (an agent worktree that contains a
    /// Rust build directory is both).
    Layer {
        /// Resolved locations and the layouts below them.
        Location => "location",
        /// Project structure found in the scanned tree.
        Project => "project",
    }
}

/// Project markers: files or directories whose presence in a directory is
/// evidence of project structure (not of ownership of every descendant).
/// Declaration order is the order of precedence for the project's own label.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum Marker {
    CargoToml,
    GoMod,
    PackageJson,
    PnpmWorkspace,
    PomXml,
    BuildGradle,
    BuildGradleKts,
    SettingsGradle,
    SettingsGradleKts,
    PyprojectToml,
    CMakeLists,
    PackageSwift,
    Git,
}

impl Marker {
    pub const ALL: [Marker; 13] = [
        Marker::CargoToml,
        Marker::GoMod,
        Marker::PackageJson,
        Marker::PnpmWorkspace,
        Marker::PomXml,
        Marker::BuildGradle,
        Marker::BuildGradleKts,
        Marker::SettingsGradle,
        Marker::SettingsGradleKts,
        Marker::PyprojectToml,
        Marker::CMakeLists,
        Marker::PackageSwift,
        Marker::Git,
    ];

    /// The entry name looked for in a directory.
    pub fn file(self) -> &'static str {
        match self {
            Marker::CargoToml => "Cargo.toml",
            Marker::GoMod => "go.mod",
            Marker::PackageJson => "package.json",
            Marker::PnpmWorkspace => "pnpm-workspace.yaml",
            Marker::PomXml => "pom.xml",
            Marker::BuildGradle => "build.gradle",
            Marker::BuildGradleKts => "build.gradle.kts",
            Marker::SettingsGradle => "settings.gradle",
            Marker::SettingsGradleKts => "settings.gradle.kts",
            Marker::PyprojectToml => "pyproject.toml",
            Marker::CMakeLists => "CMakeLists.txt",
            Marker::PackageSwift => "Package.swift",
            Marker::Git => ".git",
        }
    }

    pub fn ecosystem(self) -> Ecosystem {
        match self {
            Marker::CargoToml => Ecosystem::Rust,
            Marker::GoMod => Ecosystem::Go,
            Marker::PackageJson | Marker::PnpmWorkspace => Ecosystem::Node,
            Marker::PomXml
            | Marker::BuildGradle
            | Marker::BuildGradleKts
            | Marker::SettingsGradle
            | Marker::SettingsGradleKts => Ecosystem::Jvm,
            Marker::PyprojectToml => Ecosystem::Python,
            Marker::CMakeLists => Ecosystem::Cpp,
            Marker::PackageSwift => Ecosystem::Apple,
            Marker::Git => Ecosystem::Git,
        }
    }
}

/// Where a rule applies.
#[derive(Debug, Clone, Copy)]
pub enum Place {
    /// The resolved path of a registered target (`targets::Target::id`) or
    /// the pseudo-location `home`.
    Target(&'static str),
    /// A path below a registered target. `/`-separated components; `*`
    /// matches every child.
    Under {
        anchor: &'static str,
        path: &'static str,
    },
    /// The directory that contains one of `markers` is itself a project
    /// root of the marker's ecosystem (the first marker in
    /// [`Marker::ALL`] order decides).
    ProjectRoot(Marker),
    /// An entry at `path` (one or two components) below a directory that
    /// contains one of `markers` (empty = any marker). Present
    /// `corroborate` children (directory layout the tool itself creates)
    /// raise the confidence to `Recognized`.
    Beside {
        markers: &'static [Marker],
        path: &'static str,
        corroborate: &'static [&'static str],
    },
    /// A directory that has every listed child (the tool's own signature
    /// files), whatever its name.
    Signature { all: &'static [&'static str] },
    /// A directory with exactly one of these names, in any context. Only
    /// for names a tool or standard defines and users do not pick.
    Named { names: &'static [&'static str] },
}

/// A compiled classification rule.
#[derive(Debug, Clone, Copy)]
pub struct Rule {
    /// Stable identifier, `<family>.<name>`; appears in JSON.
    pub id: &'static str,
    pub label: &'static str,
    pub ecosystem: Ecosystem,
    pub kind: Kind,
    pub scope: Scope,
    /// Confidence when the rule matches directly.
    pub confidence: Confidence,
    /// Below a match, project discovery stops: contents of dependency
    /// stores, build outputs and caches are not projects of their own.
    pub opaque: bool,
    pub place: Place,
    /// Evidence inventory key (docs/classification.md, *Source and evidence
    /// inventory*).
    pub source: &'static str,
}

impl Rule {
    pub const fn opaque(mut self) -> Rule {
        self.opaque = true;
        self
    }

    /// The layer a label lives in. *Location* says where an entry is (a
    /// registered location, a layout below one, or a tool directory inside
    /// any project); *project* says which project structure explains it.
    /// An entry has at most one label per layer, so a location and a
    /// project label complement each other instead of competing.
    pub const fn layer(&self) -> Layer {
        match self.place {
            Place::Target(_) | Place::Under { .. } => Layer::Location,
            Place::Beside { markers: [], .. } => Layer::Location,
            _ => Layer::Project,
        }
    }

    pub const fn basis(&self) -> Basis {
        match self.place {
            Place::Target(_) => Basis::Registered,
            Place::Under { .. } | Place::Signature { .. } => Basis::Layout,
            Place::ProjectRoot(_) | Place::Beside { .. } => Basis::Project,
            Place::Named { .. } => Basis::Naming,
        }
    }
}

/// Index of a rule in [`crate::classify::rules::all`]. Stable within one
/// build; JSON uses [`Rule::id`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RuleId(pub u16);

impl RuleId {
    pub fn rule(self) -> &'static Rule {
        &super::rules::all()[usize::from(self.0)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip() {
        for e in Ecosystem::ALL {
            assert_eq!(Ecosystem::parse(e.as_str()), Some(*e));
        }
        for k in Kind::ALL {
            assert_eq!(Kind::parse(k.as_str()), Some(*k));
        }
        assert_eq!(Kind::parse("safe-to-delete"), None);
        assert!(Ecosystem::names().contains("codex"));
    }

    #[test]
    fn markers_have_distinct_names() {
        let mut names: Vec<_> = Marker::ALL.iter().map(|m| m.file()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), Marker::ALL.len());
    }
}
