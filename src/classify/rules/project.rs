//! Project-aware rules: project roots and the artifacts a project's own
//! tooling creates beside its markers. A marker is evidence of project
//! structure, not of ownership of every descendant: project labels are
//! `Entry` scope, and generated-artifact labels come only from rules that
//! name both the artifact and the marker that gives it meaning.

use super::{beside, named, sig};
use crate::classify::model::{Confidence, Expect, Kind, Marker, Place, Rule, Scope, dir, file};

const CARGO: &str = "cargo-book";
const MAVEN: &str = "maven-docs";
const GRADLE: &str = "gradle-docs";
const NPM: &str = "npm-docs";
const PEP405: &str = "pep-405";
const PEP3147: &str = "pep-3147";
const CMAKE: &str = "cmake-docs";
const SWIFTPM: &str = "swiftpm-docs";
const GIT: &str = "git-docs";
const CC: &str = "claude-code-docs";
const PW: &str = "playwright-docs";
const TOOLS: &str = "tool-defaults";

static ARTIFACTS: &[Rule] = &[
    // Rust
    beside!(
        "rust.target",
        "Rust build output",
        Rust,
        Build,
        Subtree,
        [CargoToml],
        "target",
        [file("CACHEDIR.TAG"), file(".rustc_info.json")],
        CARGO
    )
    .opaque(),
    beside!(
        "rust.src",
        "Rust project source",
        Rust,
        Source,
        Subtree,
        [CargoToml],
        "src",
        [],
        CARGO
    ),
    beside!(
        "rust.tests",
        "Rust integration tests",
        Rust,
        Source,
        Subtree,
        [CargoToml],
        "tests",
        [],
        CARGO
    ),
    beside!(
        "rust.benches",
        "Rust benchmarks",
        Rust,
        Source,
        Subtree,
        [CargoToml],
        "benches",
        [],
        CARGO
    ),
    beside!(
        "rust.examples",
        "Rust examples",
        Rust,
        Source,
        Subtree,
        [CargoToml],
        "examples",
        [],
        CARGO
    ),
    // JVM
    beside!(
        "jvm.maven-target",
        "Maven build output",
        Jvm,
        Build,
        Subtree,
        [PomXml],
        "target",
        [dir("classes"), dir("maven-status"), dir("maven-archiver")],
        MAVEN
    )
    .opaque(),
    beside!(
        "jvm.gradle-build",
        "Gradle build output",
        Jvm,
        Build,
        Subtree,
        [
            BuildGradle,
            BuildGradleKts,
            SettingsGradle,
            SettingsGradleKts
        ],
        "build",
        [dir("classes"), dir("libs"), dir("tmp")],
        GRADLE
    )
    .opaque(),
    beside!(
        "jvm.gradle-project-cache",
        "Gradle project cache",
        Jvm,
        Cache,
        Subtree,
        [
            BuildGradle,
            BuildGradleKts,
            SettingsGradle,
            SettingsGradleKts
        ],
        ".gradle",
        [],
        GRADLE
    )
    .opaque(),
    beside!(
        "jvm.src",
        "JVM project source",
        Jvm,
        Source,
        Subtree,
        [PomXml, BuildGradle, BuildGradleKts],
        "src",
        [],
        MAVEN
    ),
    // Node.js
    beside!(
        "node.node-modules",
        "Installed Node.js dependencies",
        Node,
        Dependency,
        Subtree,
        [PackageJson, PnpmWorkspace],
        "node_modules",
        [
            file(".package-lock.json"),
            dir(".bin"),
            dir(".pnpm"),
            file(".yarn-integrity")
        ],
        NPM
    )
    .opaque(),
    beside!(
        "node.coverage",
        "Test coverage output",
        Testing,
        Output,
        Subtree,
        [PackageJson],
        "coverage",
        [
            file("lcov.info"),
            file("coverage-final.json"),
            dir("lcov-report")
        ],
        TOOLS
    )
    .opaque(),
    beside!(
        "testing.playwright-report",
        "Playwright test report",
        Testing,
        Output,
        Subtree,
        [PackageJson],
        "playwright-report",
        [],
        PW
    )
    .opaque(),
    beside!(
        "testing.playwright-results",
        "Playwright test results",
        Testing,
        Output,
        Subtree,
        [PackageJson],
        "test-results",
        [],
        PW
    )
    .opaque(),
    // Python
    beside!(
        "python.htmlcov",
        "Python coverage report",
        Testing,
        Output,
        Subtree,
        [PyprojectToml],
        "htmlcov",
        [file("index.html"), file("status.json")],
        TOOLS
    )
    .opaque(),
    // Swift
    beside!(
        "apple.swiftpm-build",
        "SwiftPM build output",
        Apple,
        Build,
        Subtree,
        [PackageSwift],
        ".build",
        [],
        SWIFTPM
    )
    .opaque(),
    // Version control
    beside!(
        "git.repository",
        "Git repository data",
        Git,
        Repository,
        Subtree,
        [Git],
        ".git",
        [],
        GIT
    )
    .opaque()
    .describes(Expect::FILE_OR_DIR),
    // Agent tooling inside a project
    beside!(
        "claude.project-config",
        "Claude Code project configuration",
        Claude,
        Config,
        Subtree,
        [],
        ".claude",
        [],
        CC
    ),
    beside!(
        "claude.project-worktrees",
        "Claude Code agent worktrees",
        Claude,
        Workspace,
        Subtree,
        [],
        ".claude/worktrees",
        [],
        CC
    ),
    // Signatures: directories recognized by the files their tool creates
    sig!(
        "python.venv",
        "Python virtual environment",
        Python,
        Dependency,
        Subtree,
        Recognized,
        [file("pyvenv.cfg")],
        PEP405
    )
    .opaque(),
    sig!(
        "cpp.cmake-build",
        "CMake build directory",
        Cpp,
        Build,
        Subtree,
        Recognized,
        [file("CMakeCache.txt"), dir("CMakeFiles")],
        CMAKE
    )
    .opaque(),
    // Names defined by tools or standards (never generic words)
    named!(
        "python.pycache",
        "Python bytecode cache",
        Python,
        Cache,
        Subtree,
        Inferred,
        ["__pycache__"],
        PEP3147
    )
    .opaque(),
    named!(
        "python.tool-caches",
        "Python tool cache",
        Python,
        Cache,
        Subtree,
        Inferred,
        [".pytest_cache", ".mypy_cache", ".ruff_cache"],
        TOOLS
    )
    .opaque(),
    named!(
        "node.node-modules-unanchored",
        "Possible Node.js dependencies (no package.json beside)",
        Node,
        Dependency,
        Subtree,
        Ambiguous,
        ["node_modules"],
        NPM
    )
    .opaque(),
];

/// Project roots, one rule per marker, followed by the artifact rules.
pub(super) fn rules() -> Vec<Rule> {
    let mut v: Vec<Rule> = Marker::ALL
        .iter()
        .map(|m| Rule {
            id: root_id(*m),
            label: root_label(*m),
            ecosystem: m.ecosystem(),
            kind: Kind::Project,
            scope: Scope::Entry,
            confidence: Confidence::Inferred,
            opaque: false,
            only: None,
            place: Place::ProjectRoot(*m),
            entry: Expect::DIR,
            source: root_source(*m),
        })
        .collect();
    v.extend_from_slice(ARTIFACTS);
    v
}

fn root_id(m: Marker) -> &'static str {
    match m {
        Marker::CargoToml => "project.rust",
        Marker::GoMod => "project.go",
        Marker::PackageJson => "project.node",
        Marker::PnpmWorkspace => "project.pnpm-workspace",
        Marker::PomXml => "project.maven",
        Marker::BuildGradle => "project.gradle",
        Marker::BuildGradleKts => "project.gradle-kts",
        Marker::SettingsGradle => "project.gradle-settings",
        Marker::SettingsGradleKts => "project.gradle-settings-kts",
        Marker::PyprojectToml => "project.python",
        Marker::CMakeLists => "project.cmake",
        Marker::PackageSwift => "project.swiftpm",
        Marker::Git => "project.git",
    }
}

fn root_label(m: Marker) -> &'static str {
    match m {
        Marker::CargoToml => "Rust project (Cargo.toml)",
        Marker::GoMod => "Go module (go.mod)",
        Marker::PackageJson => "Node.js package (package.json)",
        Marker::PnpmWorkspace => "pnpm workspace (pnpm-workspace.yaml)",
        Marker::PomXml => "Maven project (pom.xml)",
        Marker::BuildGradle => "Gradle project (build.gradle)",
        Marker::BuildGradleKts => "Gradle project (build.gradle.kts)",
        Marker::SettingsGradle => "Gradle build (settings.gradle)",
        Marker::SettingsGradleKts => "Gradle build (settings.gradle.kts)",
        Marker::PyprojectToml => "Python project (pyproject.toml)",
        Marker::CMakeLists => "CMake project (CMakeLists.txt)",
        Marker::PackageSwift => "Swift package (Package.swift)",
        Marker::Git => "Git working copy (.git)",
    }
}

fn root_source(m: Marker) -> &'static str {
    match m {
        Marker::CargoToml => CARGO,
        Marker::GoMod => "go-docs",
        Marker::PackageJson | Marker::PnpmWorkspace => NPM,
        Marker::PomXml => MAVEN,
        Marker::BuildGradle
        | Marker::BuildGradleKts
        | Marker::SettingsGradle
        | Marker::SettingsGradleKts => GRADLE,
        Marker::PyprojectToml => "pyproject-spec",
        Marker::CMakeLists => CMAKE,
        Marker::PackageSwift => SWIFTPM,
        Marker::Git => GIT,
    }
}
