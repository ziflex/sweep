//! The vocabulary of classification: what an entry is (ecosystem, kind),
//! why we think so (basis, confidence, scope) and the compiled rule type.
//!
//! None of these words says anything about *permission*. A `cache` is a
//! description of contents; whether it may be removed is a different
//! question that this crate does not answer (docs/classification.md,
//! *Safety limitations*).

use crate::platform::Kind as FsKind;
use crate::storage::{Node, State};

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

/// Shared with the policy vocabulary (`crate::policy::model`).
pub(crate) use name_enum;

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
        Linux => "linux",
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
            Ecosystem::Linux => "Linux system and application data",
        }
    }

    /// The ecosystems whose rules can describe something on `platform`, in
    /// declaration order: macOS never offers `linux`, and Linux offers
    /// neither `macos` nor `cloud` (every rule of theirs describes a macOS
    /// location).
    pub fn offered(platform: crate::platform::Platform) -> &'static [Ecosystem] {
        use Ecosystem::*;
        const DARWIN: &[Ecosystem] = &[
            Codex, Claude, Rust, Go, Node, Jvm, Python, Cpp, Apple, Homebrew, Testing, Ide, Git,
            Macos, Personal, Cloud, Generic,
        ];
        const LINUX: &[Ecosystem] = &[
            Codex, Claude, Rust, Go, Node, Jvm, Python, Cpp, Apple, Homebrew, Testing, Ide, Git,
            Personal, Generic, Linux,
        ];
        match platform {
            crate::platform::Platform::Darwin => DARWIN,
            crate::platform::Platform::Linux => LINUX,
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
    /// Where the observations behind a label come from. Classification never
    /// looks outside the scan; when a scan is rooted inside or below a
    /// registered location, the location is known from target resolution
    /// (environment, configuration, defaults) but was not itself observed.
    Provenance {
        /// Everything the rule needs was observed in the scan: the
        /// registered anchor and the layout below it, or the project
        /// structure.
        Observed => "observed",
        /// The labelled entry is in the scan, but its registered anchor (or
        /// a layout component between them) lies outside the scan.
        AnchorOutside => "anchor-outside-scan",
        /// The registered location itself lies outside the scan, and this
        /// tree root lies inside it: context, not an observed entry. No
        /// entry is invented for the unobserved location.
        Outside => "location-outside-scan",
    }
}

impl Provenance {
    /// How much observation backs a label; a larger value is stronger
    /// evidence. When several entry points of a scan reach the same entry
    /// for the same rule, the strongest provenance describes it
    /// (docs/classification.md, *Registered locations and narrow scans*).
    /// Independent of declaration order, which is not a contract.
    pub const fn strength(self) -> u8 {
        match self {
            Provenance::Observed => 2,
            Provenance::AnchorOutside => 1,
            Provenance::Outside => 0,
        }
    }
}

name_enum! {
    /// Whether a label describes the entry alone or its whole subtree.
    Scope {
        Entry => "entry",
        Subtree => "subtree",
    }
}

impl Scope {
    /// The entry kind a registered-location rule of this scope describes:
    /// every documented single-entry location is a regular file (settings,
    /// history, credentials); every subtree location is a directory.
    pub const fn location_entry(self) -> Expect {
        match self {
            Scope::Entry => Expect::FILE,
            Scope::Subtree => Expect::DIR,
        }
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

/// The filesystem entry kinds a rule or an item of evidence accepts.
///
/// Typed predicates make classification depend on what the scan actually
/// observed about an entry, not only on its name: a directory called
/// `Cargo.toml` is not a Cargo manifest, and a symbolic link is never
/// treated as its destination (links are not followed for evidence).
/// Only entries whose metadata was read can satisfy a predicate: a kind
/// guessed from a directory listing alone (no `lstat`) is not evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Expect(u8);

impl Expect {
    /// A regular file.
    pub const FILE: Expect = Expect(1 << FsKind::File as u8);
    /// A directory.
    pub const DIR: Expect = Expect(1 << FsKind::Dir as u8);
    /// A regular file or a directory (`.git` is a directory in a clone and
    /// a file in a linked worktree).
    pub const FILE_OR_DIR: Expect = Expect(Self::FILE.0 | Self::DIR.0);
    /// The roots that can receive *context* from an enclosing registered
    /// location or opaque name when a scan starts inside it. Context is
    /// attribution of a descendant to a subtree rule, not recognition of
    /// the location, so the root need not be of the location's own kind: a
    /// regular file below a directory location qualifies. Symbolic links
    /// (never followed), entries of unknown or other kinds and entries
    /// without scanned metadata never do, like for every other predicate.
    pub const CONTEXT_ROOT: Expect = Self::FILE_OR_DIR;

    fn kind_ok(self, k: FsKind) -> bool {
        // Symlink, Unknown and Other are never in a set.
        matches!(k, FsKind::File | FsKind::Dir) && self.0 & (1 << k as u8) != 0
    }

    /// The entry a rule labels: its kind is established (metadata read) and
    /// expected. Any scan state is accepted: an unreadable directory is
    /// still a directory, and its unread contents stay unknown.
    pub fn describes(self, n: Node<'_>) -> bool {
        n.has_meta() && self.kind_ok(n.kind())
    }

    /// An entry used as evidence for another one (a project marker, a
    /// signature file, a corroborating child): kind established and
    /// expected, and not excluded by policy (an excluded entry is outside
    /// the requested scope and is not used as evidence).
    pub fn evidences(self, n: Node<'_>) -> bool {
        self.describes(n) && n.state() != State::Excluded
    }

    /// Human-readable name (documentation and diagnostics).
    pub fn as_str(self) -> &'static str {
        match self {
            Expect::FILE => "file",
            Expect::DIR => "directory",
            _ => "file or directory",
        }
    }
}

/// A named child expected to be of a given kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Evid {
    pub name: &'static str,
    pub expect: Expect,
}

/// A regular file named `name`.
pub const fn file(name: &'static str) -> Evid {
    Evid {
        name,
        expect: Expect::FILE,
    }
}

/// A directory named `name`.
pub const fn dir(name: &'static str) -> Evid {
    Evid {
        name,
        expect: Expect::DIR,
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

    /// The kind of entry the marker must be: a regular file, except `.git`
    /// (a directory in a clone, a file in a linked worktree).
    pub fn expect(self) -> Expect {
        match self {
            Marker::Git => Expect::FILE_OR_DIR,
            _ => Expect::FILE,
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
        required_source: Option<crate::targets::Source>,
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
        corroborate: &'static [Evid],
    },
    /// A directory that has every listed child (the tool's own signature
    /// files), whatever its name.
    Signature { all: &'static [Evid] },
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
    /// The only platform whose conventions the rule describes; `None`: every
    /// platform. A platform rule fires only in a context of that platform
    /// (`Locations::platform`); a context without a platform fires none.
    pub only: Option<crate::platform::Platform>,
    pub place: Place,
    /// The kind of entry the rule describes. A path or name occupied by an
    /// entry of another kind (a file where a directory is documented, a
    /// symbolic link) does not match.
    pub entry: Expect,
    /// Evidence inventory key (docs/classification.md, *Source and evidence
    /// inventory*).
    pub source: &'static str,
}

impl Rule {
    pub const fn opaque(mut self) -> Rule {
        self.opaque = true;
        self
    }

    /// Describes a macOS convention only.
    pub const fn darwin(mut self) -> Rule {
        self.only = Some(crate::platform::Platform::Darwin);
        self
    }

    /// Describes a Linux convention only.
    pub const fn linux(mut self) -> Rule {
        self.only = Some(crate::platform::Platform::Linux);
        self
    }

    /// Overrides the described entry kind.
    pub const fn describes(mut self, e: Expect) -> Rule {
        self.entry = e;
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
