//! Linux locations: the XDG base directories, the temporary directories,
//! the personal folders named by `user-dirs.dirs`, and editor layouts
//! below the XDG directories. These labels *describe* what a location
//! holds; none says that its contents may be removed.
//!
//! Every rule here describes a Linux convention (`Rule::linux`): the macOS
//! registry shares `unix.cache`, where these layouts are not the tools'
//! macOS defaults.

use super::{HOME, target, under};
use crate::classify::model::Rule;

const TGT: &str = "targets.md";
const DIRS: &str = "xdg-user-dirs";
const JB: &str = "jetbrains-source";
const VS: &str = "vscode-source";
const ELECTRON: &str = "electron-convention";

pub(super) static RULES: &[Rule] = &[
    // ---- XDG base directories and temporary directories
    target!(
        "linux.xdg-cache",
        "XDG cache",
        Linux,
        Cache,
        Subtree,
        Recognized,
        "unix.cache",
        TGT
    )
    .linux(),
    target!(
        "linux.xdg-config",
        "XDG configuration",
        Linux,
        Config,
        Subtree,
        Recognized,
        "unix.config",
        TGT
    )
    .linux(),
    target!(
        "linux.xdg-data",
        "XDG application data",
        Linux,
        AppData,
        Subtree,
        Recognized,
        "unix.data",
        TGT
    )
    .linux(),
    target!(
        "linux.xdg-state",
        "XDG application state",
        Linux,
        State,
        Subtree,
        Recognized,
        "unix.state",
        TGT
    )
    .linux(),
    target!(
        "linux.tmp",
        "System temporary storage (/tmp)",
        Linux,
        Temp,
        Subtree,
        Recognized,
        "tmp.tmp",
        TGT
    )
    .linux(),
    target!(
        "linux.var-tmp",
        "Persistent temporary storage (/var/tmp)",
        Linux,
        Temp,
        Subtree,
        Recognized,
        "linux.var-tmp",
        TGT
    )
    .linux(),
    // ---- Personal folders, only where user-dirs.dirs names them
    target!(
        "personal.xdg-desktop",
        "Desktop folder (user-dirs.dirs)",
        Personal,
        Documents,
        Subtree,
        Recognized,
        "xdg.desktop",
        DIRS
    )
    .linux(),
    target!(
        "personal.xdg-download",
        "Download folder (user-dirs.dirs)",
        Personal,
        Documents,
        Subtree,
        Recognized,
        "xdg.download",
        DIRS
    )
    .linux(),
    target!(
        "personal.xdg-documents",
        "Documents folder (user-dirs.dirs)",
        Personal,
        Documents,
        Subtree,
        Recognized,
        "xdg.documents",
        DIRS
    )
    .linux(),
    target!(
        "personal.xdg-music",
        "Music folder (user-dirs.dirs)",
        Personal,
        Documents,
        Subtree,
        Recognized,
        "xdg.music",
        DIRS
    )
    .linux(),
    target!(
        "personal.xdg-pictures",
        "Pictures folder (user-dirs.dirs)",
        Personal,
        Documents,
        Subtree,
        Recognized,
        "xdg.pictures",
        DIRS
    )
    .linux(),
    target!(
        "personal.xdg-videos",
        "Videos folder (user-dirs.dirs)",
        Personal,
        Documents,
        Subtree,
        Recognized,
        "xdg.videos",
        DIRS
    )
    .linux(),
    // ---- IDEs and editors below the XDG directories
    under!(
        "ide.jetbrains-cache-xdg",
        "JetBrains caches (XDG cache)",
        Ide,
        Cache,
        Subtree,
        Inferred,
        "unix.cache",
        "JetBrains",
        JB
    )
    .opaque()
    .linux(),
    under!(
        "ide.jetbrains-logs-xdg",
        "JetBrains logs (XDG cache)",
        Ide,
        Log,
        Subtree,
        Inferred,
        "unix.cache",
        "JetBrains/*/log",
        JB
    )
    .linux(),
    under!(
        "ide.jetbrains-config-xdg",
        "JetBrains settings (XDG configuration)",
        Ide,
        Config,
        Subtree,
        Inferred,
        "unix.config",
        "JetBrains",
        JB
    )
    .linux(),
    under!(
        "ide.jetbrains-data-xdg",
        "JetBrains plugins and data (XDG data)",
        Ide,
        State,
        Subtree,
        Inferred,
        "unix.data",
        "JetBrains",
        JB
    )
    .linux(),
    under!(
        "ide.vscode-data-xdg",
        "VS Code user data (XDG configuration)",
        Ide,
        State,
        Subtree,
        Inferred,
        "unix.config",
        "Code",
        VS
    )
    .linux(),
    under!(
        "ide.vscode-cache-xdg",
        "VS Code cache (XDG configuration)",
        Ide,
        Cache,
        Subtree,
        Inferred,
        "unix.config",
        "Code/Cache",
        ELECTRON
    )
    .linux(),
    under!(
        "ide.vscode-cached-data-xdg",
        "VS Code cached data (XDG configuration)",
        Ide,
        Cache,
        Subtree,
        Inferred,
        "unix.config",
        "Code/CachedData",
        VS
    )
    .linux(),
    under!(
        "ide.vscode-vsix-cache-xdg",
        "VS Code downloaded extensions (XDG configuration)",
        Ide,
        Cache,
        Subtree,
        Inferred,
        "unix.config",
        "Code/CachedExtensionVSIXs",
        VS
    )
    .linux(),
    under!(
        "ide.vscode-logs-xdg",
        "VS Code logs (XDG configuration)",
        Ide,
        Log,
        Subtree,
        Inferred,
        "unix.config",
        "Code/logs",
        VS
    )
    .linux(),
    under!(
        "ide.vscode-extensions-linux",
        "VS Code extensions",
        Ide,
        Plugin,
        Subtree,
        Inferred,
        HOME,
        ".vscode/extensions",
        VS
    )
    .opaque()
    .linux(),
];
