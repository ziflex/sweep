//! The compiled rule tables.
//!
//! Rules are ordinary Rust data (no external rule language, no plugins).
//! Each rule names the evidence it rests on in `source`; the inventory of
//! those sources, with what was and was not verified, is in
//! docs/classification.md. A unit test keeps every rule id documented.
//!
//! Rule order is part of the contract: it breaks ties between equally
//! specific rules, so reordering changes results only in conflicts.

use super::model::Rule;
use std::sync::LazyLock;

mod ai;
mod dev;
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
            place: $crate::classify::model::Place::Target($target),
            source: $src,
        }
    };
}

/// `Place::Under`: a layout below a registered location.
macro_rules! under {
    ($id:literal, $label:literal, $eco:ident, $kind:ident, $scope:ident, $conf:ident, $anchor:expr, $path:literal, $src:expr) => {
        $crate::classify::model::Rule {
            id: $id,
            label: $label,
            ecosystem: $crate::classify::model::Ecosystem::$eco,
            kind: $crate::classify::model::Kind::$kind,
            scope: $crate::classify::model::Scope::$scope,
            confidence: $crate::classify::model::Confidence::$conf,
            opaque: false,
            place: $crate::classify::model::Place::Under {
                anchor: $anchor,
                path: $path,
            },
            source: $src,
        }
    };
}

/// `Place::Beside`: an entry next to project markers.
macro_rules! beside {
    ($id:literal, $label:literal, $eco:ident, $kind:ident, $scope:ident, [$($m:ident),*], $path:literal, [$($c:literal),*], $src:expr) => {
        $crate::classify::model::Rule {
            id: $id,
            label: $label,
            ecosystem: $crate::classify::model::Ecosystem::$eco,
            kind: $crate::classify::model::Kind::$kind,
            scope: $crate::classify::model::Scope::$scope,
            confidence: $crate::classify::model::Confidence::Inferred,
            opaque: false,
            place: $crate::classify::model::Place::Beside {
                markers: &[$($crate::classify::model::Marker::$m),*],
                path: $path,
                corroborate: &[$($c),*],
            },
            source: $src,
        }
    };
}

/// `Place::Signature`: a directory recognized by its own files.
macro_rules! sig {
    ($id:literal, $label:literal, $eco:ident, $kind:ident, $scope:ident, $conf:ident, [$($f:literal),+], $src:expr) => {
        $crate::classify::model::Rule {
            id: $id,
            label: $label,
            ecosystem: $crate::classify::model::Ecosystem::$eco,
            kind: $crate::classify::model::Kind::$kind,
            scope: $crate::classify::model::Scope::$scope,
            confidence: $crate::classify::model::Confidence::$conf,
            opaque: false,
            place: $crate::classify::model::Place::Signature { all: &[$($f),+] },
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
            place: $crate::classify::model::Place::Named { names: &[$($n),+] },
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
    v
});

/// Every rule, in precedence order. Immutable after first use.
pub fn all() -> &'static [Rule] {
    &ALL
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
pub const RULESET_VERSION: u32 = 1;

/// Pseudo-location: the user's home directory.
pub const HOME: &str = "home";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classify::model::Place;
    use std::collections::HashSet;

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

    #[test]
    fn anchors_exist_in_the_target_registry() {
        let known: HashSet<&str> = crate::targets::registry_ids().into_iter().collect();
        for r in all() {
            match r.place {
                Place::Target(a) | Place::Under { anchor: a, .. } => assert!(
                    a == HOME || known.contains(a),
                    "rule {} anchors at unknown target {a}",
                    r.id
                ),
                _ => {}
            }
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
