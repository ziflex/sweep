//! The compiled rule tables.
//!
//! Rules are ordinary Rust data (no external rule language, no plugins).
//! Each rule names the evidence it rests on in `source`; the inventory of
//! those sources, with what was and was not verified, is in
//! docs/classification.md. A unit test keeps every rule id documented.
//!
//! Rule order is part of the contract: it breaks ties between equally
//! specific rules, so reordering changes results only in conflicts.

use super::model::{Place, Rule};
use crate::platform::Platform;
use std::collections::HashSet;
use std::sync::LazyLock;

mod ai;
mod dev;
mod linux;
mod macos;
mod project;

/// `Place::Target`: a registered location.
macro_rules! target {
    ($id:literal, $label:literal, $eco:ident, $kind:ident, $scope:ident, $conf:ident, $target:expr, $src:expr) => {
        $crate::classify::model::Rule {
            id: $id,
            label: $label,
            ecosystem: $crate::classify::model::Ecosystem::$eco,
            kind: $crate::classify::model::Kind::$kind,
            scope: $crate::classify::model::Scope::$scope,
            confidence: $crate::classify::model::Confidence::$conf,
            opaque: false,
            only: None,
            place: $crate::classify::model::Place::Target($target),
            entry: $crate::classify::model::Scope::$scope.location_entry(),
            source: $src,
        }
    };
}

/// `Place::Under`: a layout below a registered location.
macro_rules! under {
    ($id:literal, $label:literal, $eco:ident, $kind:ident, $scope:ident, $conf:ident, $anchor:expr, $path:literal, $src:expr) => {
        under!(
            $id, $label, $eco, $kind, $scope, $conf, $anchor, $path, $src, None
        )
    };
    ($id:literal, $label:literal, $eco:ident, $kind:ident, $scope:ident, $conf:ident, $anchor:expr, $path:literal, $src:expr, $source:expr) => {
        $crate::classify::model::Rule {
            id: $id,
            label: $label,
            ecosystem: $crate::classify::model::Ecosystem::$eco,
            kind: $crate::classify::model::Kind::$kind,
            scope: $crate::classify::model::Scope::$scope,
            confidence: $crate::classify::model::Confidence::$conf,
            opaque: false,
            only: None,
            place: $crate::classify::model::Place::Under {
                anchor: $anchor,
                path: $path,
                required_source: $source,
            },
            entry: $crate::classify::model::Scope::$scope.location_entry(),
            source: $src,
        }
    };
}

/// `Place::Beside`: an entry next to project markers.
macro_rules! beside {
    ($id:literal, $label:literal, $eco:ident, $kind:ident, $scope:ident, [$($m:ident),*], $path:literal, [$($c:expr),*], $src:expr) => {
        $crate::classify::model::Rule {
            id: $id,
            label: $label,
            ecosystem: $crate::classify::model::Ecosystem::$eco,
            kind: $crate::classify::model::Kind::$kind,
            scope: $crate::classify::model::Scope::$scope,
            confidence: $crate::classify::model::Confidence::Inferred,
            opaque: false,
            only: None,
            place: $crate::classify::model::Place::Beside {
                markers: &[$($crate::classify::model::Marker::$m),*],
                path: $path,
                corroborate: &[$($c),*],
            },
            entry: $crate::classify::model::Expect::DIR,
            source: $src,
        }
    };
}

/// `Place::Signature`: a directory recognized by its own files.
macro_rules! sig {
    ($id:literal, $label:literal, $eco:ident, $kind:ident, $scope:ident, $conf:ident, [$($f:expr),+], $src:expr) => {
        $crate::classify::model::Rule {
            id: $id,
            label: $label,
            ecosystem: $crate::classify::model::Ecosystem::$eco,
            kind: $crate::classify::model::Kind::$kind,
            scope: $crate::classify::model::Scope::$scope,
            confidence: $crate::classify::model::Confidence::$conf,
            opaque: false,
            only: None,
            place: $crate::classify::model::Place::Signature { all: &[$($f),+] },
            entry: $crate::classify::model::Expect::DIR,
            source: $src,
        }
    };
}

/// `Place::Named`: a name defined by a tool or standard.
macro_rules! named {
    ($id:literal, $label:literal, $eco:ident, $kind:ident, $scope:ident, $conf:ident, [$($n:literal),+], $src:expr) => {
        $crate::classify::model::Rule {
            id: $id,
            label: $label,
            ecosystem: $crate::classify::model::Ecosystem::$eco,
            kind: $crate::classify::model::Kind::$kind,
            scope: $crate::classify::model::Scope::$scope,
            confidence: $crate::classify::model::Confidence::$conf,
            opaque: false,
            only: None,
            place: $crate::classify::model::Place::Named { names: &[$($n),+] },
            entry: $crate::classify::model::Expect::DIR,
            source: $src,
        }
    };
}

use {beside, named, sig, target, under};

static ALL: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    let mut v = Vec::new();
    v.extend_from_slice(ai::RULES);
    v.extend_from_slice(dev::RULES);
    v.extend_from_slice(macos::RULES);
    v.extend_from_slice(&project::rules());
    v.extend_from_slice(linux::RULES);
    v
});

/// Every rule, in precedence order. Immutable after first use.
pub fn all() -> &'static [Rule] {
    &ALL
}

/// A platform can supply its registered anchors even when the current
/// scan does not contain them. Bare contexts may supply arbitrary anchors.
fn eligible(platform: Option<Platform>) -> impl Iterator<Item = &'static Rule> {
    let anchors = platform.map(|os| {
        crate::targets::registry_ids(os)
            .into_iter()
            .chain(crate::targets::context_ids(os))
            .chain([HOME])
            .collect::<HashSet<_>>()
    });
    all().iter().filter(move |r| {
        (r.only.is_none() || r.only == platform)
            && match r.place {
                Place::Target(id) | Place::Under { anchor: id, .. } => {
                    anchors.as_ref().is_none_or(|ids| ids.contains(id))
                }
                _ => true,
            }
    })
}

/// The number of rules that can fire in a context of `platform`.
pub fn applicable(platform: Option<Platform>) -> usize {
    eligible(platform).count()
}

/// Looks a rule up by its stable id.
pub fn by_id(id: &str) -> Option<crate::classify::model::RuleId> {
    all()
        .iter()
        .position(|r| r.id == id)
        .and_then(|i| u16::try_from(i).ok())
        .map(crate::classify::model::RuleId)
}

/// Version of the rule set's *semantics* (reported in JSON). Incremented
/// when an existing rule changes meaning, not when rules are added.
///
/// * 2: typed evidence. Markers, signatures and corroborating entries must
///   be of the documented kind (with metadata, not excluded), described
///   entries must be of the rule's kind, and registered locations resolve
///   across overlapping trees and from scans rooted inside them (with
///   their provenance).
/// * 3: Codex names confirmed against the pinned source
///   (docs/research/codex-storage.md) are `recognized` (`codex-source`);
///   new Codex and Claude Code layouts qualified by Task 4 research.
/// * 4: the nested Claude global config requires an environment-resolved home.
pub const RULESET_VERSION: u32 = 4;

/// Pseudo-location: the user's home directory.
pub const HOME: &str = "home";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_well_formed() {
        let mut seen = HashSet::new();
        for r in all() {
            assert!(seen.insert(r.id), "duplicate rule id {}", r.id);
            assert!(r.id.contains('.'), "{}", r.id);
            assert!(!r.label.is_empty() && !r.source.is_empty(), "{}", r.id);
            assert!(r.id.bytes().all(|b| b.is_ascii_lowercase()
                || b.is_ascii_digit()
                || matches!(b, b'.' | b'-' | b'_')));
        }
        assert!(all().len() < usize::from(u16::MAX));
    }

    /// Every rule names the kind of entry it describes, consistently with
    /// its place (docs/classification.md, *Typed evidence*).
    #[test]
    fn described_entry_kinds_are_audited() {
        use crate::classify::model::{Expect, Scope};
        for r in all() {
            let want = match r.place {
                Place::Target(_) | Place::Under { .. } => match r.scope {
                    Scope::Entry => Expect::FILE,
                    Scope::Subtree => Expect::DIR,
                },
                Place::Beside { path: ".git", .. } => Expect::FILE_OR_DIR,
                Place::Beside { .. }
                | Place::ProjectRoot(_)
                | Place::Signature { .. }
                | Place::Named { .. } => Expect::DIR,
            };
            assert_eq!(r.entry, want, "rule {}", r.id);
        }
    }

    #[test]
    fn anchors_exist_in_the_target_registry() {
        use crate::platform::Platform;
        for r in all() {
            let platforms = match r.only {
                Some(p) => vec![p],
                None => vec![Platform::Darwin, Platform::Linux],
            };
            let known: HashSet<&str> = platforms
                .into_iter()
                .flat_map(|p| {
                    [
                        crate::targets::registry_ids(p),
                        crate::targets::context_ids(p),
                    ]
                })
                .flatten()
                .collect();
            match r.place {
                Place::Target(a) | Place::Under { anchor: a, .. } => assert!(
                    a == HOME || known.contains(a),
                    "rule {} anchors at a location its platforms do not register: {a}",
                    r.id
                ),
                _ => {}
            }
        }
    }

    /// Sources whose layouts hold on Linux (docs/classification.md,
    /// *Linux*). `targets.md` describes each platform's registered
    /// locations, so it qualifies only a rule for the registered location
    /// itself.
    const LINUX_SOURCES: &[&str] = &[
        "claude-code-docs",
        "codex-source",
        "codex-unverified",
        "cargo-book",
        "rustup-book",
        "go-docs",
        "npm-docs",
        "pnpm-docs",
        "yarn-docs",
        "bun-docs",
        "gradle-docs",
        "maven-docs",
        "pip-docs",
        "uv-docs",
        "clangd-docs",
        "homebrew-docs",
        "playwright-docs",
        "xdg-user-dirs",
        "jetbrains-source",
        "vscode-source",
        "electron-convention",
    ];

    /// What may fire on Linux: a location rule anchored at the home
    /// directory or at a location the Linux registry shares cites evidence
    /// that holds on Linux, or is marked as a macOS rule.
    #[test]
    fn location_rules_on_linux_cite_linux_evidence() {
        use crate::platform::Platform;
        let linux: HashSet<&str> = [
            crate::targets::registry_ids(Platform::Linux),
            crate::targets::context_ids(Platform::Linux),
        ]
        .into_iter()
        .flatten()
        .collect();
        for r in all() {
            if r.only == Some(Platform::Darwin) {
                continue;
            }
            let (anchor, registered) = match r.place {
                Place::Target(a) => (a, true),
                Place::Under { anchor, .. } => (anchor, false),
                _ => continue,
            };
            if anchor != HOME && !linux.contains(anchor) {
                continue;
            }
            assert!(
                LINUX_SOURCES.contains(&r.source) || (registered && r.source == "targets.md"),
                "rule {} may fire on Linux but cites {}",
                r.id,
                r.source
            );
            assert!(
                !matches!(
                    r.ecosystem,
                    crate::classify::model::Ecosystem::Macos
                        | crate::classify::model::Ecosystem::Cloud
                ),
                "macOS rule {} may fire on Linux",
                r.id
            );
        }
    }

    #[test]
    fn applicable_rules_count_each_platform() {
        use crate::platform::Platform::{Darwin, Linux};
        let ids = |os| eligible(Some(os)).map(|r| r.id).collect::<HashSet<_>>();
        let darwin = ids(Darwin);
        let linux = ids(Linux);
        for (id, mac, lin) in [
            ("macos.app-caches", true, false),
            ("ide.jetbrains-cache", true, false),
            ("rust.cargo-home", true, true),
            ("rust.registry", true, true),
            ("personal.xdg-documents", false, true),
            ("claude.global-config", true, true),
            ("rust.target", true, true),
            // Explicit OS restrictions on the shared unix.cache anchor.
            ("macos.unix-cache", true, false),
            ("linux.xdg-cache", false, true),
        ] {
            assert_eq!(
                (darwin.contains(id), linux.contains(id)),
                (mac, lin),
                "{id}"
            );
        }
        assert_eq!(
            applicable(None),
            all().iter().filter(|r| r.only.is_none()).count()
        );
    }

    /// `Ecosystem::offered` lists exactly the ecosystems that some rule
    /// can describe on each platform (plus `generic`, which no rule uses).
    #[test]
    fn offered_ecosystems_match_the_rules() {
        use crate::classify::model::Ecosystem;
        use crate::platform::Platform;
        for platform in [Platform::Darwin, Platform::Linux] {
            let known: HashSet<&str> = [
                crate::targets::registry_ids(platform),
                crate::targets::context_ids(platform),
            ]
            .into_iter()
            .flatten()
            .collect();
            let fires = |r: &Rule| {
                r.only.is_none_or(|p| p == platform)
                    && match r.place {
                        Place::Target(a) | Place::Under { anchor: a, .. } => {
                            a == HOME || known.contains(a)
                        }
                        _ => true,
                    }
            };
            let mut want: Vec<Ecosystem> = Ecosystem::ALL
                .iter()
                .copied()
                .filter(|e| {
                    *e == Ecosystem::Generic || all().iter().any(|r| r.ecosystem == *e && fires(r))
                })
                .collect();
            want.sort();
            assert_eq!(
                Ecosystem::offered(platform),
                want.as_slice(),
                "{platform:?}"
            );
        }
    }

    /// Recognition must not carry permission: labels never use the words
    /// of cleanup policy.
    #[test]
    fn labels_make_no_policy_claims() {
        for r in all() {
            let l = r.label.to_ascii_lowercase();
            for w in [
                "safe",
                "disposable",
                "delete",
                "remove",
                "reclaim",
                "stale",
                "unused",
                "junk",
            ] {
                assert!(!l.contains(w), "rule {} label {:?}", r.id, r.label);
            }
        }
    }

    #[test]
    fn rules_are_documented() {
        let doc = include_str!("../../../docs/classification.md");
        for r in all() {
            assert!(
                doc.contains(&format!("`{}`", r.id)),
                "rule {} is missing from docs/classification.md",
                r.id
            );
        }
    }

    #[test]
    fn sources_are_inventoried() {
        let doc = include_str!("../../../docs/classification.md");
        for r in all() {
            assert!(
                doc.contains(&format!("`{}`", r.source)),
                "source {} of {} is missing from the evidence inventory",
                r.source,
                r.id
            );
        }
    }
}
