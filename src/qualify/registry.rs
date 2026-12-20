//! Compare dependencies per target. A rejected input for one location cannot
//! conceal a contradiction for another. No file names enter findings.
use super::{Origin, Reason, Unit, evidence::Evidence};
use crate::{
    classify::{Locations, RegistryContext},
    targets::{ConfigError, Source},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RegistryStatus {
    Unobserved,
    Equivalent,
    Changed,
    Incomplete,
}

fn reason(e: ConfigError) -> Reason {
    match e {
        ConfigError::Inaccessible => Reason::ConfigInaccessible,
        ConfigError::Binding | ConfigError::Dangling => Reason::ConfigBinding,
        ConfigError::Changed => Reason::ConfigChanged,
        ConfigError::NotRegular
        | ConfigError::InvalidUtf8
        | ConfigError::TooLarge
        | ConfigError::Unsupported => Reason::ConfigRejected,
        ConfigError::Environment => Reason::Environment,
        ConfigError::Cancelled => Reason::Cancelled,
        ConfigError::Io(_) | ConfigError::Incomplete => Reason::UnobservedContext,
    }
}

pub(super) fn compare(
    old: &RegistryContext,
    fresh: Option<RegistryContext>,
    unit: &mut Unit,
    observed: &mut Evidence,
) -> Locations {
    let record = |obs: &mut Evidence, r| obs.record(Origin::Registry, r, &unit.path);
    let Some(mut current) = fresh else {
        record(observed, Reason::UnobservedContext);
        if old.locations.targets.iter().any(|t| t.2 == Source::Tool) {
            record(observed, Reason::ToolContext);
        }
        unit.registry = RegistryStatus::Incomplete;
        return old.locations.clone();
    };
    let (Some(a), Some(b)) = (&old.evidence, &current.evidence) else {
        record(observed, Reason::UnobservedContext);
        unit.registry = RegistryStatus::Incomplete;
        return current.locations;
    };
    let mut changed = false;
    let mut gap = a.cancelled || b.cancelled;
    if a.cancelled {
        record(observed, Reason::UnobservedContext);
    }
    if b.cancelled {
        record(observed, Reason::Cancelled);
    }
    let before = &old.locations;
    let after = &mut current.locations;
    if !before.home.starts_with(b"/") || !after.home.starts_with(b"/") {
        record(observed, Reason::Environment);
        gap = true;
    } else if before.home != after.home {
        changed = true;
    }
    if before.targets.len() != after.targets.len() || before.platform != after.platform {
        changed = true;
    }
    let mut established = Vec::new();
    for (i, target) in after.targets.iter().enumerate() {
        let Some(trace) = b.traces.get(i) else {
            gap = true;
            record(observed, Reason::UnobservedContext);
            continue;
        };
        let mut known = true;
        for e in trace.gaps() {
            gap = true;
            known = false;
            record(observed, reason(e));
        }
        if target.2 == Source::Tool {
            known = false;
            gap = true;
            record(observed, Reason::ToolContext);
        }
        if known {
            established.push(target.clone());
        }
        let Some(prior) = before.targets.get(i) else {
            changed = true;
            continue;
        };
        if prior.0 != target.0 {
            changed = true;
            continue;
        }
        let Some(original) = a.traces.get(i) else {
            gap = true;
            record(observed, Reason::UnobservedContext);
            continue;
        };
        for e in original.gaps() {
            gap = true;
            known = false;
            record(
                observed,
                if e == ConfigError::Cancelled {
                    Reason::UnobservedContext
                } else {
                    reason(e)
                },
            );
        }
        if prior.2 == Source::Tool {
            gap = true;
            known = false;
            record(observed, Reason::ToolContext);
        }
        if known && (prior != target || !original.equivalent(trace)) {
            changed = true;
        }
    }
    unit.registry = if changed {
        record(observed, Reason::PolicyChanged);
        RegistryStatus::Changed
    } else if gap {
        RegistryStatus::Incomplete
    } else {
        RegistryStatus::Equivalent
    };
    after.targets = established;
    current.locations
}
