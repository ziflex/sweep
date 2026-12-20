//! Development ecosystems: toolchains, package stores and caches at
//! registered locations (project-level artifacts are in `project.rs`).
//!
//! Whole ecosystem homes (`~/.cargo`, `~/.gradle`, `~/.m2`, ...) are `home`
//! kind: they mix caches with configuration, credentials and installed
//! tools, so only their *known children* receive more specific labels.

use super::{HOME, target, under};
use crate::classify::model::Rule;

const CARGO: &str = "cargo-book";
const RUSTUP: &str = "rustup-book";
const GO: &str = "go-docs";
const NPM: &str = "npm-docs";
const PNPM: &str = "pnpm-docs";
const YARN: &str = "yarn-docs";
const GRADLE: &str = "gradle-docs";
const MAVEN: &str = "maven-docs";
const PIP: &str = "pip-docs";
const BREW: &str = "homebrew-docs";
const XCODE: &str = "xcode-observed";
const PW: &str = "playwright-docs";
const IDE: &str = "ide-observed";

pub(super) static RULES: &[Rule] = &[
    // ---- Rust
    target!(
        "rust.cargo-home",
        "Cargo home",
        Rust,
        Home,
        Subtree,
        Recognized,
        "rust.cargo",
        CARGO
    ),
    under!(
        "rust.registry",
        "Cargo registry cache and sources",
        Rust,
        Cache,
        Subtree,
        Recognized,
        "rust.cargo",
        "registry",
        CARGO
    )
    .opaque(),
    under!(
        "rust.git-cache",
        "Cargo git dependency cache",
        Rust,
        Cache,
        Subtree,
        Recognized,
        "rust.cargo",
        "git",
        CARGO
    )
    .opaque(),
    under!(
        "rust.bin",
        "Cargo installed binaries",
        Rust,
        Toolchain,
        Subtree,
        Recognized,
        "rust.cargo",
        "bin",
        CARGO
    ),
    under!(
        "rust.cargo-config",
        "Cargo configuration",
        Rust,
        Config,
        Entry,
        Recognized,
        "rust.cargo",
        "config.toml",
        CARGO
    ),
    under!(
        "rust.cargo-credentials",
        "Cargo registry credentials",
        Rust,
        Credentials,
        Entry,
        Recognized,
        "rust.cargo",
        "credentials.toml",
        CARGO
    ),
    target!(
        "rust.rustup-home",
        "rustup home",
        Rust,
        Home,
        Subtree,
        Recognized,
        "rust.rustup",
        RUSTUP
    ),
    under!(
        "rust.toolchains",
        "Rust toolchains",
        Rust,
        Toolchain,
        Subtree,
        Recognized,
        "rust.rustup",
        "toolchains",
        RUSTUP
    )
    .opaque(),
    under!(
        "rust.rustup-downloads",
        "rustup downloads",
        Rust,
        Cache,
        Subtree,
        Recognized,
        "rust.rustup",
        "downloads",
        RUSTUP
    ),
    under!(
        "rust.rustup-tmp",
        "rustup temporary files",
        Rust,
        Temp,
        Subtree,
        Recognized,
        "rust.rustup",
        "tmp",
        RUSTUP
    ),
    under!(
        "rust.rustup-settings",
        "rustup settings",
        Rust,
        Config,
        Entry,
        Recognized,
        "rust.rustup",
        "settings.toml",
        RUSTUP
    ),
    // ---- Go
    target!(
        "go.gopath",
        "GOPATH",
        Go,
        Home,
        Subtree,
        Recognized,
        "go.gopath",
        GO
    ),
    under!(
        "go.bin",
        "Go installed binaries",
        Go,
        Toolchain,
        Subtree,
        Recognized,
        "go.gopath",
        "bin",
        GO
    ),
    target!(
        "go.modcache",
        "Go module cache",
        Go,
        Dependency,
        Subtree,
        Recognized,
        "go.modcache",
        GO
    )
    .opaque(),
    under!(
        "go.mod-download-cache",
        "Go module download cache",
        Go,
        Cache,
        Subtree,
        Recognized,
        "go.modcache",
        "cache",
        GO
    )
    .opaque(),
    target!(
        "go.buildcache",
        "Go build cache",
        Go,
        Cache,
        Subtree,
        Recognized,
        "go.buildcache",
        GO
    )
    .opaque(),
    // ---- Node.js
    target!(
        "node.npm-cache",
        "npm cache",
        Node,
        Cache,
        Subtree,
        Recognized,
        "pkg.npm",
        NPM
    )
    .opaque(),
    under!(
        "node.npm-logs",
        "npm logs",
        Node,
        Log,
        Subtree,
        Recognized,
        "pkg.npm",
        "_logs",
        NPM
    ),
    target!(
        "node.pnpm-store",
        "pnpm store",
        Node,
        Dependency,
        Subtree,
        Recognized,
        "pkg.pnpm",
        PNPM
    )
    .opaque(),
    target!(
        "node.pnpm-store-legacy",
        "pnpm store (legacy location)",
        Node,
        Dependency,
        Subtree,
        Recognized,
        "pkg.pnpm.legacy",
        PNPM
    )
    .opaque(),
    target!(
        "node.yarn-cache",
        "Yarn cache",
        Node,
        Cache,
        Subtree,
        Recognized,
        "pkg.yarn",
        YARN
    )
    .opaque(),
    target!(
        "node.yarn-berry",
        "Yarn Berry global folder",
        Node,
        Cache,
        Subtree,
        Inferred,
        "pkg.yarn.berry",
        YARN
    )
    .opaque(),
    target!(
        "node.yarn-home",
        "Yarn home",
        Node,
        Home,
        Subtree,
        Recognized,
        "pkg.yarn.legacy",
        YARN
    ),
    target!(
        "node.bun-cache",
        "Bun install cache",
        Node,
        Cache,
        Subtree,
        Recognized,
        "pkg.bun",
        "bun-docs"
    )
    .opaque(),
    // ---- JVM
    target!(
        "jvm.gradle-home",
        "Gradle user home",
        Jvm,
        Home,
        Subtree,
        Recognized,
        "jvm.gradle",
        GRADLE
    ),
    under!(
        "jvm.gradle-caches",
        "Gradle caches",
        Jvm,
        Cache,
        Subtree,
        Recognized,
        "jvm.gradle",
        "caches",
        GRADLE
    )
    .opaque(),
    under!(
        "jvm.gradle-wrapper",
        "Gradle wrapper distributions",
        Jvm,
        Toolchain,
        Subtree,
        Recognized,
        "jvm.gradle",
        "wrapper",
        GRADLE
    )
    .opaque(),
    under!(
        "jvm.gradle-properties",
        "Gradle user properties",
        Jvm,
        Config,
        Entry,
        Recognized,
        "jvm.gradle",
        "gradle.properties",
        GRADLE
    ),
    target!(
        "jvm.maven-home",
        "Maven user home",
        Jvm,
        Home,
        Subtree,
        Recognized,
        "jvm.maven",
        MAVEN
    ),
    under!(
        "jvm.maven-repository",
        "Maven local repository",
        Jvm,
        Dependency,
        Subtree,
        Recognized,
        "jvm.maven",
        "repository",
        MAVEN
    )
    .opaque(),
    under!(
        "jvm.maven-settings",
        "Maven user settings",
        Jvm,
        Config,
        Entry,
        Recognized,
        "jvm.maven",
        "settings.xml",
        MAVEN
    ),
    under!(
        "jvm.maven-security",
        "Maven settings security",
        Jvm,
        Credentials,
        Entry,
        Recognized,
        "jvm.maven",
        "settings-security.xml",
        MAVEN
    ),
    // ---- Python
    target!(
        "python.pip-cache",
        "pip cache",
        Python,
        Cache,
        Subtree,
        Recognized,
        "pkg.pip",
        PIP
    )
    .opaque(),
    under!(
        "python.uv-cache",
        "uv cache",
        Python,
        Cache,
        Subtree,
        Inferred,
        "unix.cache",
        "uv",
        "uv-docs"
    )
    .opaque(),
    // ---- C/C++
    under!(
        "cpp.clangd-cache",
        "clangd index cache",
        Cpp,
        Cache,
        Subtree,
        Inferred,
        "unix.cache",
        "clangd",
        "clangd-docs"
    )
    .opaque(),
    // ---- Homebrew
    target!(
        "homebrew.cache",
        "Homebrew download cache",
        Homebrew,
        Cache,
        Subtree,
        Recognized,
        "pkg.homebrew.cache",
        BREW
    )
    .opaque(),
    target!(
        "homebrew.prefix",
        "Homebrew installation",
        Homebrew,
        Home,
        Subtree,
        Recognized,
        "pkg.homebrew.prefix",
        BREW
    ),
    under!(
        "homebrew.cellar",
        "Homebrew installed packages",
        Homebrew,
        Dependency,
        Subtree,
        Recognized,
        "pkg.homebrew.prefix",
        "Cellar",
        BREW
    )
    .opaque(),
    under!(
        "homebrew.caskroom",
        "Homebrew installed casks",
        Homebrew,
        Dependency,
        Subtree,
        Recognized,
        "pkg.homebrew.prefix",
        "Caskroom",
        BREW
    )
    .opaque()
    .darwin(),
    // ---- Apple developer tools
    target!(
        "apple.developer-home",
        "Developer data (~/Library/Developer)",
        Apple,
        Home,
        Subtree,
        Recognized,
        "apple.developer",
        XCODE
    ),
    target!(
        "apple.xcode-home",
        "Xcode user data",
        Apple,
        Home,
        Subtree,
        Recognized,
        "apple.xcode",
        XCODE
    ),
    target!(
        "apple.derived-data",
        "Xcode DerivedData",
        Apple,
        Build,
        Subtree,
        Recognized,
        "apple.xcode.derived-data",
        XCODE
    )
    .opaque(),
    target!(
        "apple.archives",
        "Xcode Archives",
        Apple,
        Output,
        Subtree,
        Recognized,
        "apple.xcode.archives",
        XCODE
    )
    .opaque(),
    target!(
        "apple.ios-device-support",
        "iOS DeviceSupport",
        Apple,
        Platform,
        Subtree,
        Recognized,
        "apple.xcode.ios-device-support",
        XCODE
    )
    .opaque(),
    target!(
        "apple.watchos-device-support",
        "watchOS DeviceSupport",
        Apple,
        Platform,
        Subtree,
        Recognized,
        "apple.xcode.watchos-device-support",
        XCODE
    )
    .opaque(),
    target!(
        "apple.tvos-device-support",
        "tvOS DeviceSupport",
        Apple,
        Platform,
        Subtree,
        Recognized,
        "apple.xcode.tvos-device-support",
        XCODE
    )
    .opaque(),
    target!(
        "apple.coresimulator",
        "CoreSimulator data",
        Apple,
        Platform,
        Subtree,
        Recognized,
        "apple.coresimulator",
        XCODE
    )
    .opaque(),
    under!(
        "apple.xcode-userdata",
        "Xcode user settings",
        Apple,
        Config,
        Subtree,
        Inferred,
        "apple.xcode",
        "UserData",
        XCODE
    ),
    under!(
        "apple.toolchains",
        "Installed Xcode toolchains",
        Apple,
        Toolchain,
        Subtree,
        Inferred,
        "apple.developer",
        "Toolchains",
        XCODE
    )
    .opaque(),
    under!(
        "apple.swiftpm-cache",
        "SwiftPM cache",
        Apple,
        Cache,
        Subtree,
        Inferred,
        "macos.caches.user",
        "org.swift.swiftpm",
        XCODE
    )
    .opaque(),
    under!(
        "apple.xcode-cache",
        "Xcode cache",
        Apple,
        Cache,
        Subtree,
        Inferred,
        "macos.caches.user",
        "com.apple.dt.Xcode",
        XCODE
    )
    .opaque(),
    // ---- Testing
    under!(
        "testing.playwright",
        "Playwright browsers",
        Testing,
        Dependency,
        Subtree,
        Recognized,
        "macos.caches.user",
        "ms-playwright",
        PW
    )
    .opaque(),
    under!(
        "testing.playwright-xdg",
        "Playwright browsers (XDG cache)",
        Testing,
        Dependency,
        Subtree,
        Recognized,
        "unix.cache",
        "ms-playwright",
        PW
    )
    .opaque(),
    // ---- IDEs and editors
    under!(
        "ide.jetbrains-cache",
        "JetBrains caches",
        Ide,
        Cache,
        Subtree,
        Inferred,
        "macos.caches.user",
        "JetBrains",
        IDE
    )
    .opaque(),
    under!(
        "ide.jetbrains-logs",
        "JetBrains logs",
        Ide,
        Log,
        Subtree,
        Inferred,
        "macos.logs.user",
        "JetBrains",
        IDE
    ),
    under!(
        "ide.jetbrains-data",
        "JetBrains settings and plugins",
        Ide,
        State,
        Subtree,
        Inferred,
        "macos.appsupport",
        "JetBrains",
        IDE
    ),
    under!(
        "ide.vscode-data",
        "VS Code user data",
        Ide,
        State,
        Subtree,
        Inferred,
        "macos.appsupport",
        "Code",
        IDE
    ),
    under!(
        "ide.vscode-cache",
        "VS Code cache",
        Ide,
        Cache,
        Subtree,
        Inferred,
        "macos.appsupport",
        "Code/Cache",
        IDE
    ),
    under!(
        "ide.vscode-cached-data",
        "VS Code cached data",
        Ide,
        Cache,
        Subtree,
        Inferred,
        "macos.appsupport",
        "Code/CachedData",
        IDE
    ),
    under!(
        "ide.vscode-vsix-cache",
        "VS Code downloaded extensions",
        Ide,
        Cache,
        Subtree,
        Inferred,
        "macos.appsupport",
        "Code/CachedExtensionVSIXs",
        IDE
    ),
    under!(
        "ide.vscode-logs",
        "VS Code logs",
        Ide,
        Log,
        Subtree,
        Inferred,
        "macos.appsupport",
        "Code/logs",
        IDE
    ),
    under!(
        "ide.vscode-extensions",
        "VS Code extensions",
        Ide,
        Plugin,
        Subtree,
        Inferred,
        HOME,
        ".vscode/extensions",
        IDE
    )
    .opaque()
    .darwin(),
    // Registered targets that only need a generic description live in macos.rs.
];
