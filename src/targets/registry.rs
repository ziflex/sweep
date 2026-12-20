//! The target tables, one per platform, selected at run time.
//!
//! The macOS table keeps the entries, identifiers, names, categories, notes
//! and order of the Go prototype (`internal/targets/targets.go` at 2d31372)
//! verbatim; additions are marked `// added`. The Linux table reuses the ids
//! of locations that mean the same thing and gives each changed default its
//! source in docs/targets.md (*Linux*).

use super::{Category as C, Resolved, Resolver, Source};
use crate::platform::Platform;
use std::path::PathBuf;

pub(super) struct Def {
    pub id: &'static str,
    pub name: &'static str,
    pub cat: C,
    pub notes: &'static str,
    pub path: fn(&mut Resolver<'_>) -> Resolved,
}

macro_rules! note_app_data {
    () => {
        "Application databases and settings; deleting entries can lose app data."
    };
}
macro_rules! note_ai {
    () => {
        "May contain credentials, configuration, memories and conversation history in addition to caches. Not disposable as a whole."
    };
}
macro_rules! note_metadata {
    () => {
        "Size only; contents are never read. Protected by macOS privacy controls (Full Disk Access)."
    };
}

/// A fixed location under the home directory.
macro_rules! home {
    ($rel:literal) => {
        |r: &mut Resolver<'_>| Resolved {
            path: r.home($rel),
            src: Source::Default,
        }
    };
}

/// A fixed absolute location.
macro_rules! abs {
    ($p:literal) => {
        |_: &mut Resolver<'_>| Resolved {
            path: PathBuf::from($p),
            src: Source::Default,
        }
    };
}

/// An XDG base directory (see [`Resolver::xdg`]), optionally with a
/// subdirectory.
macro_rules! xdg {
    ($k:literal, $rel:literal) => {
        |r: &mut Resolver<'_>| r.xdg($k, $rel)
    };
    ($k:literal, $rel:literal, $sub:literal) => {
        |r: &mut Resolver<'_>| r.xdg($k, $rel).join($sub)
    };
}

/// First set environment variable among `keys`, else a subdirectory of an
/// XDG base directory.
macro_rules! env_or_xdg {
    ([$($k:literal),+], $x:literal, $rel:literal, $sub:literal) => {
        |r: &mut Resolver<'_>| match r.getenv(&[$($k),+]) {
            Some(path) => Resolved { path, src: Source::Env },
            None => r.xdg($x, $rel).join($sub),
        }
    };
}

impl Resolved {
    fn join(self, sub: &str) -> Resolved {
        Resolved {
            path: self.path.join(sub),
            src: self.src,
        }
    }
}

/// First set environment variable among `keys`, else a home-relative default.
macro_rules! env_or_home {
    ([$($k:literal),+], $rel:literal) => {
        |r: &mut Resolver<'_>| match r.getenv(&[$($k),+]) {
            Some(path) => Resolved { path, src: Source::Env },
            None => Resolved { path: r.home($rel), src: Source::Default },
        }
    };
}

fn go_path(r: &mut Resolver<'_>) -> Resolved {
    let mut p = r.pick(&["GOPATH"], "go:GOPATH", r.home("go"));
    // GOPATH may list several entries; the first one holds the module cache.
    if let Some(s) = p.path.to_str()
        && let Some(i) = s.find(':')
    {
        p.path = PathBuf::from(&s[..i]);
    }
    p
}

fn go_modcache(r: &mut Resolver<'_>) -> Resolved {
    match r.pick_opt(&["GOMODCACHE"], "go:GOMODCACHE") {
        Some(p) => p,
        None => {
            let base = go_path(r);
            Resolved {
                path: base.path.join("pkg/mod"),
                src: base.src,
            }
        }
    }
}

fn go_buildcache(r: &mut Resolver<'_>) -> Resolved {
    r.pick(
        &["GOCACHE"],
        "go:GOCACHE",
        r.home("Library/Caches/go-build"),
    )
}

/// Linux: `$GOCACHE`, the Go env file, `go env`, else
/// `os.UserCacheDir()/go-build`.
fn go_buildcache_xdg(r: &mut Resolver<'_>) -> Resolved {
    match r.pick_opt(&["GOCACHE"], "go:GOCACHE") {
        Some(p) => p,
        None => r.xdg("XDG_CACHE_HOME", ".cache").join("go-build"),
    }
}

fn npm(r: &mut Resolver<'_>) -> Resolved {
    r.pick(
        &["npm_config_cache", "NPM_CONFIG_CACHE"],
        "npm:cache",
        r.home(".npm"),
    )
}

fn pnpm(r: &mut Resolver<'_>) -> Resolved {
    pnpm_or(r, |r| Resolved {
        path: r.home("Library/pnpm/store"),
        src: Source::Default,
    })
}

/// Linux: the pnpm data directory is `$XDG_DATA_HOME/pnpm`.
fn pnpm_xdg(r: &mut Resolver<'_>) -> Resolved {
    pnpm_or(r, |r| {
        r.xdg("XDG_DATA_HOME", ".local/share").join("pnpm/store")
    })
}

fn pnpm_or(r: &mut Resolver<'_>, default: fn(&mut Resolver<'_>) -> Resolved) -> Resolved {
    if let Some(path) = r.getenv(&["npm_config_store_dir", "PNPM_STORE_DIR"]) {
        return Resolved {
            path,
            src: Source::Env,
        };
    }
    if let Some(v) = r.getenv(&["PNPM_HOME"]) {
        return Resolved {
            path: v.join("store"),
            src: Source::Env,
        };
    }
    if let Some(v) = r.config("npm:store-dir").filter(|v| v.starts_with('/')) {
        return Resolved {
            path: super::clean(v),
            src: Source::Config,
        };
    }
    default(r)
}

fn brew_cache(r: &mut Resolver<'_>) -> Resolved {
    r.pick(
        &["HOMEBREW_CACHE"],
        "brew:cache",
        r.home("Library/Caches/Homebrew"),
    )
}

/// Linux: `brew` reads `XDG_CACHE_HOME` (as `HOMEBREW_XDG_CACHE_HOME`).
fn brew_cache_xdg(r: &mut Resolver<'_>) -> Resolved {
    match r.pick_opt(&["HOMEBREW_CACHE"], "brew:cache") {
        Some(p) => p,
        None => r.xdg("XDG_CACHE_HOME", ".cache").join("Homebrew"),
    }
}

fn brew_prefix_linux(r: &mut Resolver<'_>) -> Resolved {
    r.pick(
        &["HOMEBREW_PREFIX"],
        "brew:prefix",
        PathBuf::from("/home/linuxbrew/.linuxbrew"),
    )
}

fn brew_prefix(r: &mut Resolver<'_>) -> Resolved {
    r.pick(
        &["HOMEBREW_PREFIX"],
        "brew:prefix",
        PathBuf::from("/opt/homebrew"),
    )
}

fn bun_cache(r: &mut Resolver<'_>) -> Resolved {
    if let Some(path) = r.getenv(&["BUN_INSTALL_CACHE_DIR"]) {
        return Resolved {
            path,
            src: Source::Env,
        };
    }
    if let Some(v) = r.getenv(&["BUN_INSTALL"]) {
        return Resolved {
            path: v.join("install/cache"),
            src: Source::Env,
        };
    }
    Resolved {
        path: r.home(".bun/install/cache"),
        src: Source::Default,
    }
}

/// The table for `platform`.
pub(super) fn defs(platform: Platform) -> &'static [Def] {
    match platform {
        Platform::Darwin => DARWIN,
        Platform::Linux => LINUX,
    }
}

/// A context location (see `observation::Context`): `key` names its value
/// in the configuration table.
pub(super) struct ContextDef {
    pub id: &'static str,
    pub key: &'static str,
}

/// The context locations of `platform`.
pub(super) fn context(platform: Platform) -> &'static [ContextDef] {
    match platform {
        Platform::Darwin => &[],
        Platform::Linux => XDG_USER_DIRS,
    }
}

/// `user-dirs.dirs` entries (`config::USER_DIRS` reads them). Only the
/// file establishes these: no English default is ever assumed.
static XDG_USER_DIRS: &[ContextDef] = &[
    ContextDef {
        id: "xdg.desktop",
        key: "xdg:DESKTOP",
    },
    ContextDef {
        id: "xdg.download",
        key: "xdg:DOWNLOAD",
    },
    ContextDef {
        id: "xdg.documents",
        key: "xdg:DOCUMENTS",
    },
    ContextDef {
        id: "xdg.music",
        key: "xdg:MUSIC",
    },
    ContextDef {
        id: "xdg.pictures",
        key: "xdg:PICTURES",
    },
    ContextDef {
        id: "xdg.videos",
        key: "xdg:VIDEOS",
    },
];

static LINUX: &[Def] = &[
    Def {
        id: "unix.config",
        name: "XDG/Unix configuration",
        cat: C::AppData,
        notes: "Application settings; may contain credentials and tokens.",
        path: xdg!("XDG_CONFIG_HOME", ".config"),
    },
    Def {
        id: "unix.data",
        name: "XDG/Unix data",
        cat: C::AppData,
        notes: note_app_data!(),
        path: xdg!("XDG_DATA_HOME", ".local/share"),
    },
    Def {
        id: "unix.state",
        name: "XDG/Unix state",
        cat: C::AppState,
        notes: "",
        path: xdg!("XDG_STATE_HOME", ".local/state"),
    },
    Def {
        id: "unix.cache",
        name: "XDG/Unix cache",
        cat: C::UnixCache,
        notes: "",
        path: xdg!("XDG_CACHE_HOME", ".cache"),
    },
    //
    Def {
        id: "pkg.npm",
        name: "npm cache",
        cat: C::Packages,
        notes: "",
        path: npm,
    },
    Def {
        id: "pkg.pnpm",
        name: "pnpm store",
        cat: C::Packages,
        notes: "",
        path: pnpm_xdg,
    },
    Def {
        id: "pkg.pnpm.legacy",
        name: "pnpm store (legacy ~/.pnpm-store)",
        cat: C::Packages,
        notes: "",
        path: home!(".pnpm-store"),
    },
    Def {
        id: "pkg.yarn",
        name: "Yarn cache",
        cat: C::Packages,
        notes: "",
        path: env_or_xdg!(["YARN_CACHE_FOLDER"], "XDG_CACHE_HOME", ".cache", "yarn"),
    },
    Def {
        id: "pkg.yarn.berry",
        name: "Yarn Berry global folder",
        cat: C::Packages,
        notes: "",
        path: env_or_home!(["YARN_GLOBAL_FOLDER"], ".yarn/berry"),
    },
    Def {
        id: "pkg.yarn.legacy",
        name: "Yarn home (~/.yarn)",
        cat: C::Packages,
        notes: "May contain globally installed packages and binaries in addition to caches.",
        path: home!(".yarn"),
    },
    Def {
        id: "pkg.pip",
        name: "pip cache",
        cat: C::Packages,
        notes: "",
        path: env_or_xdg!(["PIP_CACHE_DIR"], "XDG_CACHE_HOME", ".cache", "pip"),
    },
    Def {
        id: "pkg.bun",
        name: "Bun install cache",
        cat: C::Packages,
        notes: "",
        path: bun_cache,
    },
    Def {
        id: "pkg.homebrew.cache",
        name: "Homebrew cache",
        cat: C::Packages,
        notes: "",
        path: brew_cache_xdg,
    },
    Def {
        id: "pkg.homebrew.prefix",
        name: "Homebrew installation",
        cat: C::Packages,
        notes: "Installed packages (Cellar), not a cache.",
        path: brew_prefix_linux,
    },
    //
    Def {
        id: "jvm.gradle",
        name: "Gradle user home",
        cat: C::Jvm,
        notes: "Contains caches and may contain gradle.properties and credentials.",
        path: env_or_home!(["GRADLE_USER_HOME"], ".gradle"),
    },
    Def {
        id: "jvm.maven",
        name: "Maven user home",
        cat: C::Jvm,
        notes: "Contains the local repository and may contain settings.xml with credentials; a custom localRepository in settings.xml is not detected.",
        path: env_or_home!(["MAVEN_USER_HOME"], ".m2"),
    },
    //
    Def {
        id: "rust.cargo",
        name: "Cargo home",
        cat: C::Rust,
        notes: "Contains the registry cache and installed binaries (bin/).",
        path: env_or_home!(["CARGO_HOME"], ".cargo"),
    },
    Def {
        id: "rust.rustup",
        name: "rustup toolchains",
        cat: C::Rust,
        notes: "Installed toolchains.",
        path: env_or_home!(["RUSTUP_HOME"], ".rustup"),
    },
    //
    Def {
        id: "go.gopath",
        name: "GOPATH",
        cat: C::Go,
        notes: "Contains the module cache, installed binaries (bin/) and possibly source checkouts.",
        path: go_path,
    },
    Def {
        id: "go.modcache",
        name: "Go module cache",
        cat: C::Go,
        notes: "",
        path: go_modcache,
    },
    Def {
        id: "go.buildcache",
        name: "Go build cache",
        cat: C::Go,
        notes: "",
        path: go_buildcache_xdg,
    },
    //
    Def {
        id: "ai.codex.home",
        name: "Codex home",
        cat: C::Ai,
        notes: concat!(
            note_ai!(),
            " Holds auth.json, config.toml, sessions, history and local databases."
        ),
        path: env_or_home!(["CODEX_HOME"], ".codex"),
    },
    Def {
        id: "ai.claude.home",
        name: "Claude Code home",
        cat: C::Ai,
        notes: concat!(
            note_ai!(),
            " Holds settings, session transcripts (projects/), plugins and file history."
        ),
        path: env_or_home!(["CLAUDE_CONFIG_DIR"], ".claude"),
    },
    Def {
        id: "ai.claude.cli-cache",
        name: "Claude CLI cache",
        cat: C::Ai,
        notes: "",
        path: xdg!("XDG_CACHE_HOME", ".cache", "claude-cli-nodejs"),
    },
    //
    Def {
        id: "tmp.tmp",
        name: "System temp (/tmp)",
        cat: C::Temporaries,
        notes: "Shared by all users; other users' entries may be inaccessible.",
        path: abs!("/tmp"),
    },
    Def {
        id: "linux.var-tmp",
        name: "Persistent temp (/var/tmp)",
        cat: C::Temporaries,
        notes: "Shared by all users; other users' entries may be inaccessible.",
        path: abs!("/var/tmp"),
    },
];

static DARWIN: &[Def] = &[
    Def {
        id: "macos.caches.user",
        name: "User caches",
        cat: C::Caches,
        notes: "",
        path: home!("Library/Caches"),
    },
    Def {
        id: "macos.caches.system",
        name: "System caches",
        cat: C::Caches,
        notes: "",
        path: abs!("/Library/Caches"),
    },
    Def {
        id: "macos.logs.user",
        name: "User logs",
        cat: C::Logs,
        notes: "",
        path: home!("Library/Logs"),
    },
    Def {
        id: "macos.logs.system",
        name: "System logs",
        cat: C::Logs,
        notes: "",
        path: abs!("/Library/Logs"),
    },
    Def {
        id: "macos.appsupport",
        name: "Application Support",
        cat: C::AppData,
        notes: note_app_data!(),
        path: home!("Library/Application Support"),
    },
    Def {
        id: "macos.containers",
        name: "App Containers",
        cat: C::AppData,
        notes: note_app_data!(),
        path: home!("Library/Containers"),
    },
    Def {
        id: "macos.group-containers",
        name: "Group Containers",
        cat: C::AppData,
        notes: note_app_data!(),
        path: home!("Library/Group Containers"),
    },
    Def {
        id: "macos.saved-state",
        name: "Saved Application State",
        cat: C::AppState,
        notes: "",
        path: home!("Library/Saved Application State"),
    },
    Def {
        id: "macos.webkit",
        name: "WebKit data",
        cat: C::AppState,
        notes: "",
        path: home!("Library/WebKit"),
    },
    Def {
        id: "macos.http-storages",
        name: "HTTP storages",
        cat: C::AppState,
        notes: "",
        path: home!("Library/HTTPStorages"),
    },
    Def {
        id: "unix.cache",
        name: "XDG/Unix cache",
        cat: C::UnixCache,
        notes: "",
        path: env_or_home!(["XDG_CACHE_HOME"], ".cache"),
    },
    //
    Def {
        id: "pkg.npm",
        name: "npm cache",
        cat: C::Packages,
        notes: "",
        path: npm,
    },
    Def {
        id: "pkg.pnpm",
        name: "pnpm store",
        cat: C::Packages,
        notes: "",
        path: pnpm,
    },
    // added: store location of pnpm < 7 and of installs without PNPM_HOME.
    Def {
        id: "pkg.pnpm.legacy",
        name: "pnpm store (legacy ~/.pnpm-store)",
        cat: C::Packages,
        notes: "",
        path: home!(".pnpm-store"),
    },
    Def {
        id: "pkg.yarn",
        name: "Yarn cache",
        cat: C::Packages,
        notes: "",
        path: env_or_home!(["YARN_CACHE_FOLDER"], "Library/Caches/Yarn"),
    },
    Def {
        id: "pkg.yarn.berry",
        name: "Yarn Berry global folder",
        cat: C::Packages,
        notes: "",
        path: env_or_home!(["YARN_GLOBAL_FOLDER"], ".yarn/berry"),
    },
    // added: the whole ~/.yarn (Berry global folder, Yarn 1 global installs
    // and shims); pkg.yarn.berry is reported as covered inside it.
    Def {
        id: "pkg.yarn.legacy",
        name: "Yarn home (~/.yarn)",
        cat: C::Packages,
        notes: "May contain globally installed packages and binaries in addition to caches.",
        path: home!(".yarn"),
    },
    // added: pip's cache (PIP_CACHE_DIR; default per platformdirs on macOS).
    Def {
        id: "pkg.pip",
        name: "pip cache",
        cat: C::Packages,
        notes: "",
        path: env_or_home!(["PIP_CACHE_DIR"], "Library/Caches/pip"),
    },
    // added: Bun's global install cache (BUN_INSTALL_CACHE_DIR, $BUN_INSTALL/install/cache).
    Def {
        id: "pkg.bun",
        name: "Bun install cache",
        cat: C::Packages,
        notes: "",
        path: bun_cache,
    },
    Def {
        id: "pkg.homebrew.cache",
        name: "Homebrew cache",
        cat: C::Packages,
        notes: "",
        path: brew_cache,
    },
    Def {
        id: "pkg.homebrew.prefix",
        name: "Homebrew installation",
        cat: C::Packages,
        notes: "Installed packages (Cellar, Caskroom), not a cache.",
        path: brew_prefix,
    },
    //
    Def {
        id: "jvm.gradle",
        name: "Gradle user home",
        cat: C::Jvm,
        notes: "Contains caches and may contain gradle.properties and credentials.",
        path: env_or_home!(["GRADLE_USER_HOME"], ".gradle"),
    },
    Def {
        id: "jvm.maven",
        name: "Maven user home",
        cat: C::Jvm,
        notes: "Contains the local repository and may contain settings.xml with credentials; a custom localRepository in settings.xml is not detected.",
        path: env_or_home!(["MAVEN_USER_HOME"], ".m2"),
    },
    //
    Def {
        id: "rust.cargo",
        name: "Cargo home",
        cat: C::Rust,
        notes: "Contains the registry cache and installed binaries (bin/).",
        path: env_or_home!(["CARGO_HOME"], ".cargo"),
    },
    Def {
        id: "rust.rustup",
        name: "rustup toolchains",
        cat: C::Rust,
        notes: "Installed toolchains.",
        path: env_or_home!(["RUSTUP_HOME"], ".rustup"),
    },
    //
    Def {
        id: "go.gopath",
        name: "GOPATH",
        cat: C::Go,
        notes: "Contains the module cache, installed binaries (bin/) and possibly source checkouts.",
        path: go_path,
    },
    Def {
        id: "go.modcache",
        name: "Go module cache",
        cat: C::Go,
        notes: "",
        path: go_modcache,
    },
    Def {
        id: "go.buildcache",
        name: "Go build cache",
        cat: C::Go,
        notes: "",
        path: go_buildcache,
    },
    //
    // added: the entire ~/Library/Developer; the Xcode and CoreSimulator
    // targets below are reported as covered inside it.
    Def {
        id: "apple.developer",
        name: "Developer data (~/Library/Developer)",
        cat: C::Apple,
        notes: "Xcode, simulators, toolchains and per-tool data; includes user settings and device data.",
        path: home!("Library/Developer"),
    },
    Def {
        id: "apple.xcode",
        name: "Xcode user data",
        cat: C::Apple,
        notes: "Includes DerivedData, Archives, device support and user settings.",
        path: home!("Library/Developer/Xcode"),
    },
    Def {
        id: "apple.xcode.derived-data",
        name: "Xcode DerivedData",
        cat: C::Apple,
        notes: "",
        path: home!("Library/Developer/Xcode/DerivedData"),
    },
    Def {
        id: "apple.xcode.archives",
        name: "Xcode Archives",
        cat: C::Apple,
        notes: "Archives are release builds, often with their dSYMs.",
        path: home!("Library/Developer/Xcode/Archives"),
    },
    Def {
        id: "apple.xcode.ios-device-support",
        name: "iOS DeviceSupport",
        cat: C::Apple,
        notes: "",
        path: home!("Library/Developer/Xcode/iOS DeviceSupport"),
    },
    Def {
        id: "apple.xcode.watchos-device-support",
        name: "watchOS DeviceSupport",
        cat: C::Apple,
        notes: "",
        path: home!("Library/Developer/Xcode/watchOS DeviceSupport"),
    },
    Def {
        id: "apple.xcode.tvos-device-support",
        name: "tvOS DeviceSupport",
        cat: C::Apple,
        notes: "",
        path: home!("Library/Developer/Xcode/tvOS DeviceSupport"),
    },
    Def {
        id: "apple.coresimulator",
        name: "CoreSimulator",
        cat: C::Apple,
        notes: "Simulator devices contain app data and runtimes.",
        path: home!("Library/Developer/CoreSimulator"),
    },
    //
    Def {
        id: "ai.codex.home",
        name: "Codex home",
        cat: C::Ai,
        notes: concat!(
            note_ai!(),
            " Holds auth.json, config.toml, sessions, history and local databases."
        ),
        path: env_or_home!(["CODEX_HOME"], ".codex"),
    },
    Def {
        id: "ai.codex.app-support",
        name: "Codex app data",
        cat: C::Ai,
        notes: note_ai!(),
        path: home!("Library/Application Support/Codex"),
    },
    Def {
        id: "ai.claude.home",
        name: "Claude Code home",
        cat: C::Ai,
        notes: concat!(
            note_ai!(),
            " Holds settings, session transcripts (projects/), plugins and file history."
        ),
        path: env_or_home!(["CLAUDE_CONFIG_DIR"], ".claude"),
    },
    Def {
        id: "ai.claude.app-support",
        name: "Claude desktop data",
        cat: C::Ai,
        notes: note_ai!(),
        path: home!("Library/Application Support/Claude"),
    },
    Def {
        id: "ai.claude.cli-cache",
        name: "Claude CLI cache",
        cat: C::Ai,
        notes: "",
        path: home!("Library/Caches/claude-cli-nodejs"),
    },
    //
    Def {
        id: "personal.mobilesync",
        name: "iOS device backups",
        cat: C::Personal,
        notes: concat!("Device backups (MobileSync). ", note_metadata!()),
        path: home!("Library/Application Support/MobileSync"),
    },
    Def {
        id: "personal.messages",
        name: "Messages",
        cat: C::Personal,
        notes: concat!("Message history and attachments. ", note_metadata!()),
        path: home!("Library/Messages"),
    },
    Def {
        id: "personal.mail",
        name: "Mail",
        cat: C::Personal,
        notes: concat!("Mailboxes and attachments. ", note_metadata!()),
        path: home!("Library/Mail"),
    },
    //
    Def {
        id: "cloud.storage",
        name: "Cloud storage",
        cat: C::Cloud,
        notes: "File Provider mounts. Listing may trigger network enumeration; cloud-only placeholder files report a logical size but little or no local allocation.",
        path: home!("Library/CloudStorage"),
    },
    //
    Def {
        id: "tmp.var-folders",
        name: "Per-user temp and cache (/private/var/folders)",
        cat: C::Temporaries,
        notes: "Other users' directories are not readable without elevated privileges and will be reported as inaccessible.",
        path: abs!("/private/var/folders"),
    },
    Def {
        id: "tmp.var-tmp",
        name: "System temp (/private/var/tmp)",
        cat: C::Temporaries,
        notes: "",
        path: abs!("/private/var/tmp"),
    },
];
