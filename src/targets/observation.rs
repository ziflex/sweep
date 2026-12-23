//! One pass owns the input snapshot. Only location provenance survives it.
use super::{ConfigError, ProbeFn, Resolver, Source, Target, config, registry, run_probes};
use crate::platform::Platform;
use std::{
    collections::HashMap,
    ffi::OsString,
    path::{Path, PathBuf},
    sync::Arc,
};

/// Transient input to the parsers. Debug must never format a file or a link target.
pub struct ConfigRead {
    pub(crate) text: Option<String>,
    pub(crate) links: Vec<(PathBuf, OsString)>,
}
impl std::fmt::Debug for ConfigRead {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConfigRead")
            .field("present", &self.text.is_some())
            .finish_non_exhaustive()
    }
}
impl ConfigRead {
    pub fn absent() -> Self {
        Self {
            text: None,
            links: vec![],
        }
    }
    pub fn present(text: String) -> Self {
        Self {
            text: Some(text),
            links: vec![],
        }
    }
}
pub type ReadConfig<'a> =
    dyn Fn(&Path, &dyn Fn() -> bool) -> Result<ConfigRead, ConfigError> + Send + Sync + 'a;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum InputState {
    Disabled,
    Absent,
    NoKey,
    Value,
    Error(ConfigError),
}

#[derive(Clone, Eq, PartialEq)]
pub(crate) struct Dependency {
    pub key: &'static str,
    pub selector: Option<&'static str>,
    pub path: Option<PathBuf>,
    pub links: Vec<(PathBuf, OsString)>,
    pub state: InputState,
    /// Why this file supplied no answer although it was found or selected:
    /// the read was abandoned or its setting is unsupported. `state` also
    /// records gaps in how the file was selected, which leave its answer
    /// in use.
    pub unread: Option<ConfigError>,
}

impl Dependency {
    fn same_binding(&self, other: &Self) -> bool {
        self.key == other.key
            && self.selector == other.selector
            && self.path.as_deref().map(Path::as_os_str)
                == other.path.as_deref().map(Path::as_os_str)
            && self.links == other.links
    }

    // The supported key's absence has the same effect in a missing file and
    // in an independently parsed file with only unrelated settings.
    fn equivalent(&self, other: &Self) -> bool {
        use InputState::{Absent, NoKey};
        self.same_binding(other)
            && (self.state == other.state
                || matches!((self.state, other.state), (Absent | NoKey, Absent | NoKey)))
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct Trace {
    pub variable: Option<&'static str>,
    pub invalid_environment: bool,
    pub config: Vec<Arc<Dependency>>,
}
impl Trace {
    pub(crate) fn equivalent(&self, other: &Self) -> bool {
        self.variable == other.variable
            && self.config.len() == other.config.len()
            && self
                .config
                .iter()
                .zip(&other.config)
                .all(|(a, b)| a.equivalent(b))
    }

    /// An absolute XDG directory equal to HOME is disabled. The same setting
    /// observed without HOME still supplies a path, but establishes no drift.
    pub(crate) fn same_disabled_directory(&self, home: &[u8], other: &Self, path: &[u8]) -> bool {
        use std::os::unix::ffi::OsStrExt;
        let ([disabled], [value]) = (&self.config[..], &other.config[..]) else {
            return false;
        };
        disabled.key.starts_with("xdg:")
            && disabled.state == InputState::Disabled
            && value.state == InputState::Value
            && disabled.same_binding(value)
            && super::clean_path(Path::new(std::ffi::OsStr::from_bytes(home)))
                .as_os_str()
                .as_bytes()
                == path
    }

    /// The first configuration file this target depends on that was found
    /// or selected but supplied no answer.
    fn unread(&self) -> Option<ConfigError> {
        self.config.iter().find_map(|d| d.unread)
    }

    pub(crate) fn gaps(&self) -> impl Iterator<Item = ConfigError> + '_ {
        self.invalid_environment
            .then_some(ConfigError::Environment)
            .into_iter()
            .chain(self.config.iter().filter_map(|d| match d.state {
                InputState::Error(e) => Some(e),
                _ => None,
            }))
    }
}
#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct Evidence {
    pub traces: Vec<Trace>,
    /// Only named targets, never context locations. Kept with the evidence
    /// so explicit scans can disclose these gaps without retaining labels.
    pub fallbacks: Vec<super::TargetGap>,
    pub cancelled: bool,
}
impl std::fmt::Debug for Evidence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RegistryEvidence")
            .field("targets", &self.traces.len())
            .finish_non_exhaustive()
    }
}
/// A context location: a place the platform's conventions name (a personal
/// folder), resolved only from configuration and never a scan root or a
/// listed target. `None` when the configuration does not establish it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Context {
    pub id: &'static str,
    pub path: Option<PathBuf>,
}

/// Values and evidence are constructed together in registry order: one
/// trace per target, then one per context location.
#[derive(Debug)]
pub struct Resolution {
    pub(crate) platform: Platform,
    pub(crate) home: crate::Home,
    pub(crate) targets: Vec<Target>,
    pub(crate) context: Vec<Context>,
    pub(crate) evidence: Evidence,
}
impl Resolution {
    pub fn targets(&self) -> &[Target] {
        &self.targets
    }

    /// For each target in order, why discovery abandoned a configuration
    /// file it tried to read, or `None`. A target with such a gap shows a
    /// fallback: its path and source are not evidence that the tool uses
    /// that location.
    ///
    /// A missing home and an unusable environment value are documented
    /// omissions (docs/targets.md, *Discovery without a home*), not failed
    /// reads, and a cancelled pass reports its interruption instead.
    pub fn target_gaps(&self) -> Vec<Option<ConfigError>> {
        (0..self.targets.len())
            .map(|i| self.evidence.traces.get(i).and_then(Trace::unread))
            .collect()
    }
}

pub(super) struct Inputs(HashMap<&'static str, Option<OsString>>);
impl Inputs {
    fn capture(get: &dyn Fn(&str) -> Option<OsString>) -> Self {
        // The registry never enumerates the process environment.
        const KEYS: &[&str] = &[
            "GOPATH",
            "GOCACHE",
            "GOMODCACHE",
            "GOENV",
            "npm_config_userconfig",
            "NPM_CONFIG_USERCONFIG",
            "npm_config_cache",
            "NPM_CONFIG_CACHE",
            "npm_config_store_dir",
            "PNPM_STORE_DIR",
            "PNPM_HOME",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_STATE_HOME",
            "HOMEBREW_PREFIX",
            "HOMEBREW_CACHE",
            "BUN_INSTALL",
            "BUN_INSTALL_CACHE_DIR",
            "XDG_CACHE_HOME",
            "YARN_CACHE_FOLDER",
            "YARN_GLOBAL_FOLDER",
            "PIP_CACHE_DIR",
            "GRADLE_USER_HOME",
            "MAVEN_USER_HOME",
            "CARGO_HOME",
            "RUSTUP_HOME",
            "CODEX_HOME",
            "CLAUDE_CONFIG_DIR",
        ];
        Self(KEYS.iter().map(|&k| (k, get(k))).collect())
    }
    pub(super) fn first(
        &self,
        keys: &[&'static str],
        trace: &mut Trace,
    ) -> Option<(&'static str, &str)> {
        for &k in keys {
            match self.0.get(k) {
                Some(Some(raw)) => match raw.to_str().map(str::trim) {
                    Some("") => (),
                    Some(s) => return Some((k, s)),
                    None => trace.invalid_environment = true,
                },
                Some(None) => (),
                None => trace.invalid_environment = true,
            }
        }
        None
    }
    pub(super) fn unset(&self, keys: &[&str]) -> bool {
        keys.iter().all(|k| {
            self.0
                .get(k)
                .and_then(Option::as_ref)
                .and_then(|s| s.to_str())
                .is_none_or(|s| s.trim().is_empty())
        })
    }
}

/// A CLI or explorer probe must observe the lifetime of this discovery,
/// even after the caller has stopped waiting for the pool task.
pub type DiscoveryProbe = dyn Fn(&str, &[&str], &dyn Fn() -> bool) -> Option<String> + Send + Sync;

/// Bind the stop predicate before the registry fans out to scoped threads.
/// Passive callers of `resolve_observed` need no thread-safe stop predicate.
pub(crate) fn resolve_discovery(
    platform: Platform,
    home: crate::Home,
    getenv: &dyn Fn(&str) -> Option<OsString>,
    read: &ReadConfig<'_>,
    probe: Option<&DiscoveryProbe>,
    stop: &(dyn Fn() -> bool + Sync),
) -> Resolution {
    let bound = probe.map(|run| {
        move |name: &str, args: &[&str]| {
            if stop() {
                return None;
            }
            run(name, args, stop).filter(|_| !stop())
        }
    });
    resolve_with_home(
        platform,
        home,
        getenv,
        read,
        bound.as_ref().map(|p| p as &ProbeFn<'_>),
        stop,
    )
}

/// Resolve once using the caller's home and a bounded snapshot of registry inputs.
/// A cancelled pass cannot supply affirmative evidence, including for defaults.
pub fn resolve_observed(
    platform: Platform,
    home: PathBuf,
    getenv: &dyn Fn(&str) -> Option<OsString>,
    read: &ReadConfig<'_>,
    probe: Option<&ProbeFn<'_>>,
    stop: &dyn Fn() -> bool,
) -> Resolution {
    resolve_with_home(platform, home.into(), getenv, read, probe, stop)
}

pub(crate) fn resolve_with_home(
    platform: Platform,
    home: crate::Home,
    getenv: &dyn Fn(&str) -> Option<OsString>,
    read: &ReadConfig<'_>,
    probe: Option<&ProbeFn<'_>>,
    stop: &dyn Fn() -> bool,
) -> Resolution {
    let inputs = Inputs::capture(getenv);
    let config = config::read_all(platform, home.path(), &inputs, read, stop);

    let probes = match probe {
        Some(p) if !stop() => run_probes(p, &|keys, key| {
            inputs.unset(keys) && !config.values.contains_key(key)
        }),
        _ => HashMap::new(),
    };
    let mut resolver = Resolver {
        home: home.path(),
        inputs: &inputs,
        config,
        probes,
        trace: Trace::default(),
    };
    let mut evidence = Evidence::default();
    let targets = registry::defs(platform)
        .iter()
        .filter_map(|d| {
            let answer = (d.path)(&mut resolver);
            // A skipped definition must not pass its dependencies to the next target.
            let mut trace = std::mem::take(&mut resolver.trace);
            let p = answer?;
            trace.invalid_environment |= !p.path.is_absolute() && p.src != Source::Tool;

            if let Some(reason) = trace.unread() {
                evidence
                    .fallbacks
                    .push(super::TargetGap { id: d.id, reason });
            }

            evidence.traces.push(trace);
            Some(Target {
                id: d.id,
                name: d.name,
                category: d.cat,
                path: p.path,
                source: p.src,
                notes: d.notes,
            })
        })
        .collect();
    let context = registry::context(platform)
        .iter()
        .map(|c| {
            let path = resolver.config(c.key).map(Path::to_owned);
            evidence.traces.push(std::mem::take(&mut resolver.trace));
            Context { id: c.id, path }
        })
        .collect();
    evidence.cancelled = stop();
    Resolution {
        platform,
        home,
        targets,
        context,
        evidence,
    }
}
