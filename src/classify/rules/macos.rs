//! macOS system locations and personal data. These labels *describe* what
//! a location holds; none says that its contents may be removed.

use super::{HOME, target, under};
use crate::classify::model::Rule;

const TGT: &str = "targets.md";
const MAC: &str = "macos-conventions";

pub(super) static RULES: &[Rule] = &[
    // ---- Application caches, logs, state, support data
    target!(
        "macos.app-caches",
        "Application caches",
        Macos,
        Cache,
        Subtree,
        Recognized,
        "macos.caches.user",
        TGT
    ),
    target!(
        "macos.system-caches",
        "System caches",
        Macos,
        Cache,
        Subtree,
        Recognized,
        "macos.caches.system",
        TGT
    ),
    target!(
        "macos.unix-cache",
        "XDG/Unix cache",
        Macos,
        Cache,
        Subtree,
        Recognized,
        "unix.cache",
        TGT
    )
    .darwin(),
    target!(
        "macos.app-logs",
        "Application logs",
        Macos,
        Log,
        Subtree,
        Recognized,
        "macos.logs.user",
        TGT
    ),
    target!(
        "macos.system-logs",
        "System logs",
        Macos,
        Log,
        Subtree,
        Recognized,
        "macos.logs.system",
        TGT
    ),
    under!(
        "macos.crash-reports",
        "Diagnostic and crash reports",
        Macos,
        Log,
        Subtree,
        Inferred,
        "macos.logs.user",
        "DiagnosticReports",
        MAC
    ),
    target!(
        "macos.app-support",
        "Application support data",
        Macos,
        AppData,
        Subtree,
        Recognized,
        "macos.appsupport",
        TGT
    ),
    target!(
        "macos.containers",
        "Sandboxed application containers",
        Macos,
        AppData,
        Subtree,
        Recognized,
        "macos.containers",
        TGT
    ),
    target!(
        "macos.group-containers",
        "Application group containers",
        Macos,
        AppData,
        Subtree,
        Recognized,
        "macos.group-containers",
        TGT
    ),
    target!(
        "macos.saved-state",
        "Saved application state",
        Macos,
        State,
        Subtree,
        Recognized,
        "macos.saved-state",
        TGT
    ),
    target!(
        "macos.webkit",
        "WebKit data",
        Macos,
        State,
        Subtree,
        Recognized,
        "macos.webkit",
        TGT
    ),
    target!(
        "macos.http-storages",
        "HTTP storages",
        Macos,
        State,
        Subtree,
        Recognized,
        "macos.http-storages",
        TGT
    ),
    // ---- Temporary storage
    target!(
        "macos.var-folders",
        "Per-user temporary and cache folders",
        Macos,
        Temp,
        Subtree,
        Recognized,
        "tmp.var-folders",
        TGT
    ),
    under!(
        "macos.var-folders-cache",
        "Per-user cache folders (C)",
        Macos,
        Cache,
        Subtree,
        Inferred,
        "tmp.var-folders",
        "*/*/C",
        MAC
    ),
    under!(
        "macos.var-folders-temp",
        "Per-user temporary folders (T)",
        Macos,
        Temp,
        Subtree,
        Inferred,
        "tmp.var-folders",
        "*/*/T",
        MAC
    ),
    target!(
        "macos.var-tmp",
        "System temporary storage",
        Macos,
        Temp,
        Subtree,
        Recognized,
        "tmp.var-tmp",
        TGT
    ),
    // ---- Personal data and cloud storage
    target!(
        "personal.device-backups",
        "iOS device backups",
        Personal,
        Backup,
        Subtree,
        Recognized,
        "personal.mobilesync",
        TGT
    ),
    target!(
        "personal.messages",
        "Messages",
        Personal,
        Messages,
        Subtree,
        Recognized,
        "personal.messages",
        TGT
    ),
    target!(
        "personal.mail",
        "Mail",
        Personal,
        Mail,
        Subtree,
        Recognized,
        "personal.mail",
        TGT
    ),
    target!(
        "cloud.provider-storage",
        "Cloud storage (File Provider)",
        Cloud,
        Cloud,
        Subtree,
        Recognized,
        "cloud.storage",
        TGT
    ),
    under!(
        "cloud.icloud-drive",
        "iCloud Drive",
        Cloud,
        Cloud,
        Subtree,
        Inferred,
        HOME,
        "Library/Mobile Documents",
        MAC
    )
    .darwin(),
    under!(
        "personal.documents",
        "Documents folder",
        Personal,
        Documents,
        Subtree,
        Recognized,
        HOME,
        "Documents",
        MAC
    )
    .darwin(),
    under!(
        "personal.desktop",
        "Desktop folder",
        Personal,
        Documents,
        Subtree,
        Recognized,
        HOME,
        "Desktop",
        MAC
    )
    .darwin(),
    under!(
        "personal.downloads",
        "Downloads folder",
        Personal,
        Documents,
        Subtree,
        Recognized,
        HOME,
        "Downloads",
        MAC
    )
    .darwin(),
    under!(
        "personal.pictures",
        "Pictures folder",
        Personal,
        Documents,
        Subtree,
        Recognized,
        HOME,
        "Pictures",
        MAC
    )
    .darwin(),
    under!(
        "personal.movies",
        "Movies folder",
        Personal,
        Documents,
        Subtree,
        Recognized,
        HOME,
        "Movies",
        MAC
    )
    .darwin(),
    under!(
        "personal.music",
        "Music folder",
        Personal,
        Documents,
        Subtree,
        Recognized,
        HOME,
        "Music",
        MAC
    )
    .darwin(),
];
