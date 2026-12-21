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
    let missing_home = !before.home.starts_with(b"/") || !after.home.starts_with(b"/");

    if missing_home {
        record(observed, Reason::Environment);
        gap = true;
    } else if before.home != after.home {
        changed = true;
    }

    // A missing home can remove a definition anywhere in the table. Pair
    // each location with its own trace before comparing the common IDs.
    changed |= before.platform != after.platform
        || (!missing_home && before.targets.len() != after.targets.len());

    let mut known = |trace: Option<&crate::targets::Trace>, source, historical| {
        let Some(trace) = trace else {
            gap = true;
            record(observed, Reason::UnobservedContext);
            return false;
        };
        let mut complete = true;

        for e in trace.gaps() {
            complete = false;

            let why = if historical && e == ConfigError::Cancelled {
                Reason::UnobservedContext
            } else {
                reason(e)
            };

            record(observed, why);
        }

        if source == Source::Tool {
            complete = false;
            record(observed, Reason::ToolContext);
        }

        gap |= !complete;
        complete
    };

    let original: Vec<_> = before
        .targets
        .iter()
        .enumerate()
        .map(|(i, target)| known(a.traces.get(i), target.2, true))
        .collect();
    let mut established = Vec::new();
    let mut previous_index = None;

    for (i, target) in after.targets.iter().enumerate() {
        let live = known(b.traces.get(i), target.2, false);

        if live {
            established.push(target.clone());
        }

        let Some(j) = before.targets.iter().position(|t| t.0 == target.0) else {
            changed |= !missing_home;
            continue;
        };
        changed |= previous_index.is_some_and(|index| index >= j);
        previous_index = Some(j);

        // A confirmed difference for a common target outweighs gaps elsewhere.
        if !live || !original[j] {
            continue;
        }

        let (prior, fresh) = (&a.traces[j], &b.traces[i]);
        let previous = &before.targets[j];

        if previous == target && prior.equivalent(fresh) {
            continue;
        }

        let same_directory = missing_home
            && (prior.same_disabled_directory(&before.home, fresh, &target.1)
                || fresh.same_disabled_directory(&after.home, prior, &previous.1));
        changed |= !same_directory;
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
