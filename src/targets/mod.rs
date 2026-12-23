//! Registry of well-known storage locations.
//!
//! A [`Target`] is pure data: a stable identifier, a display name, a category
//! and a resolved path. The registry deliberately says nothing about whether a
//! location is safe to delete; that is policy and belongs to later components.
//! Notes carry factual cautions (for example that a directory holds
//! credentials) so users are not misled by a size listing.
//!
//! # Resolution
//!
//! Order: environment variable → configuration file → tool query → built-in
//! default. Resolution is **passive by default**: environment variables and
//! configuration files are read, but no program is executed unless the caller
//! supplies a probe (`sweep --probe`), because tools such as `go` may
//! download a toolchain and `npm`/`brew` may write logs or state.
//!
//! Resolution never touches the target locations themselves, so it works for
//! missing directories; existence is determined by the caller.

mod config;
pub(crate) mod file;
mod observation;
pub use observation::{ConfigRead, DiscoveryProbe, ReadConfig, Resolution, resolve_observed};
pub(crate) use observation::{Dependency, Evidence, InputState, Trace};
pub(crate) use observation::{resolve_discovery, resolve_with_home};
mod probe;
mod registry;
pub(crate) mod walk;

pub use file::{CONFIG_LIMIT, ConfigError, read_config};
pub use probe::{
    MAX_OUTPUT as PROBE_MAX_OUTPUT, PROBE_TIMEOUT, exec_probe, exec_probe_cancellable,
};

use crate::platform::Platform;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Groups targets in reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Category {
    Caches,
    Logs,
    AppData,
    AppState,
    UnixCache,
    Packages,
    Jvm,
    Rust,
    Go,
    Apple,
    Ai,
    Personal,
    Cloud,
    Temporaries,
}

impl Category {
    /// Display name (also the JSON value; identical to the Go prototype).
    pub fn as_str(self) -> &'static str {
        match self {
            Category::Caches => "macOS caches",
            Category::Logs => "Logs",
            Category::AppData => "Application data",
            Category::AppState => "Application state",
            Category::UnixCache => "Unix caches",
            Category::Packages => "Package managers",
            Category::Jvm => "JVM development",
            Category::Rust => "Rust development",
            Category::Go => "Go development",
            Category::Apple => "Apple development",
            Category::Ai => "AI development tools",
            Category::Personal => "Personal data",
            Category::Cloud => "Cloud storage",
            Category::Temporaries => "Temporary storage",
        }
    }
}

/// How a path was determined.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    /// An environment variable.
    Env,
    /// A configuration file of the owning tool, read passively.
    Config,
    /// Asked the tool that owns the location (`--probe` only).
    Tool,
    /// Built-in default location.
    Default,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Env => "env",
            Source::Config => "config",
            Source::Tool => "tool",
            Source::Default => "default",
        }
    }
}

/// A named location that can be scanned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub id: &'static str,
    pub name: &'static str,
    pub category: Category,
    pub path: PathBuf,
    pub source: Source,
    pub notes: &'static str,
}

/// A target whose location is a fallback after an abandoned settings read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TargetGap {
    pub id: &'static str,
    pub reason: ConfigError,
}

/// Runs one read-only tool query and returns its standard output, or `None`
/// on any failure. Implementations must bound their own runtime.
pub type ProbeFn<'a> = dyn Fn(&str, &[&str]) -> Option<String> + Send + Sync + 'a;

/// Everything resolution needs from the outside world; tests inject it.
pub struct Env<'a> {
    /// Selects the registry table and the configuration files read.
    pub platform: Platform,
    pub home: PathBuf,
    /// Environment lookup. Empty or whitespace-only values count as unset.
    pub getenv: &'a (dyn Fn(&str) -> Option<String> + Sync),
    /// Reads a configuration file (`None` if absent or unreadable).
    pub read_file: &'a (dyn Fn(&Path) -> Option<String> + Sync),
    /// Tool queries; `None` (the default) disables them.
    pub probe: Option<&'a ProbeFn<'a>>,
}

impl std::fmt::Debug for Env<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Env")
            .field("platform", &self.platform)
            .field("home", &self.home)
            .field("probe", &self.probe.is_some())
            .finish_non_exhaustive()
    }
}

/// Environment lookup of the current process (non-UTF-8 values are ignored).
pub fn system_getenv(key: &str) -> Option<String> {
    std::env::var_os(key).and_then(|v| v.into_string().ok())
}

/// Reads a configuration file safely (see [`read_config`]): only regular
/// files (symbolic links to them included) up to [`CONFIG_LIMIT`], verified
/// on the descriptor, with a nonblocking open. Anything else is
/// `None`, a silent fallback to the next source.
pub fn system_read_file(path: &Path) -> Option<String> {
    read_config(path, CONFIG_LIMIT).ok()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Resolved {
    pub path: PathBuf,
    pub src: Source,
}

impl Resolved {
    fn default_path(path: PathBuf) -> Self {
        Self {
            path,
            src: Source::Default,
        }
    }
}

pub(crate) struct Resolver<'a> {
    home: Option<&'a Path>,
    inputs: &'a observation::Inputs,
    trace: Trace,
    /// Probe key → output, filled before resolution.
    probes: HashMap<&'static str, String>,
    /// Config key → value, read once before resolution.
    config: config::Configuration,
}

impl Resolver<'_> {
    /// First set variable among `keys`, cleaned.
    pub(crate) fn getenv(&mut self, keys: &[&'static str]) -> Option<PathBuf> {
        let (key, value) = self.inputs.first(keys, &mut self.trace)?;
        self.trace.variable = Some(key);
        Some(clean(value))
    }

    fn environment(&mut self, keys: &[&'static str]) -> Option<Resolved> {
        Some(Resolved {
            path: self.getenv(keys)?,
            src: Source::Env,
        })
    }

    fn home(&self, rel: &str) -> Option<Resolved> {
        Some(Resolved::default_path(clean_path(&self.home?.join(rel))))
    }

    /// An XDG base directory: `key` if it holds an absolute path, else the
    /// specification's home-relative default. A relative value is invalid
    /// (XDG Base Directory specification): the default is used and the trace
    /// records the gap; a non-UTF-8 value is treated the same way.
    pub(crate) fn xdg(&mut self, key: &'static str, rel: &str) -> Option<Resolved> {
        match self.getenv(&[key]) {
            Some(path) if path.is_absolute() => Some(Resolved {
                path,
                src: Source::Env,
            }),
            invalid => {
                self.trace.invalid_environment |= invalid.is_some();
                self.home(rel)
            }
        }
    }

    /// env → config → tool probe; `key` names the value in the config and
    /// probe tables (for example `go:GOPATH`). Non-absolute values from
    /// configuration files or tools are ignored.
    fn pick(&mut self, env_keys: &[&'static str], key: &'static str) -> Option<Resolved> {
        if let Some(p) = self.environment(env_keys).or_else(|| self.configured(key)) {
            return Some(p);
        }
        if let Some(out) = self
            .probes
            .get(key)
            .map(|s| s.trim())
            .filter(|s| s.starts_with('/'))
        {
            return Some(Resolved {
                path: clean(out),
                src: Source::Tool,
            });
        }
        None
    }

    fn configured(&mut self, key: &'static str) -> Option<Resolved> {
        let v = self.config(key).filter(|v| v.is_absolute())?;
        Some(Resolved {
            path: clean_path(v),
            src: Source::Config,
        })
    }

    pub(crate) fn config(&mut self, key: &'static str) -> Option<&Path> {
        if let Some(deps) = self.config.dependencies.get(key) {
            self.trace.config.extend_from_slice(deps);
        }

        self.config.values.get(key).map(PathBuf::as_path)
    }
}

/// Lexical path cleaning with Go `filepath.Clean` semantics: duplicate
/// separators, `.` elements and `..` after a name are removed; `..` above the
/// root is dropped for absolute paths and kept for relative ones.
pub fn clean(p: &str) -> PathBuf {
    if p.is_empty() {
        return PathBuf::from(".");
    }
    let rooted = p.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for el in p.split('/') {
        match el {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|l| *l != "..") {
                    parts.pop();
                } else if !rooted {
                    parts.push("..");
                }
            }
            x => parts.push(x),
        }
    }
    let joined = parts.join("/");
    PathBuf::from(match (rooted, joined.is_empty()) {
        (true, _) => format!("/{joined}"),
        (false, true) => ".".to_owned(),
        (false, false) => joined,
    })
}

fn clean_path(p: &Path) -> PathBuf {
    match p.to_str() {
        Some(s) => clean(s),
        None => p.to_path_buf(),
    }
}

/// Returns the registered targets whose locations can be resolved for this environment.
///
/// Configuration files are read first; tool probes (only if `env.probe` is
/// set) run in parallel and only for answers not already fixed by the
/// environment or a configuration file.
pub fn resolve(env: &Env<'_>) -> Vec<Target> {
    resolve_observed(
        env.platform,
        env.home.clone(),
        &|k| (env.getenv)(k).map(Into::into),
        &|p, _| {
            (env.read_file)(p)
                .map(ConfigRead::present)
                .ok_or(ConfigError::Incomplete)
        },
        env.probe,
        &|| false,
    )
    .targets
}

struct ProbeJob {
    name: &'static str,
    args: &'static [&'static str],
    parse: fn(&str) -> Vec<(&'static str, String)>,
}

fn run_probes(
    probe: &ProbeFn<'_>,
    wanted: &dyn Fn(&[&str], &str) -> bool,
) -> HashMap<&'static str, String> {
    let mut jobs = Vec::new();
    if wanted(&["GOPATH"], "go:GOPATH")
        || wanted(&["GOMODCACHE"], "go:GOMODCACHE")
        || wanted(&["GOCACHE"], "go:GOCACHE")
    {
        jobs.push(ProbeJob {
            name: "go",
            args: &["env", "GOPATH", "GOMODCACHE", "GOCACHE"],
            parse: |s| {
                let lines: Vec<&str> = s.lines().collect();
                if lines.len() != 3 {
                    return Vec::new();
                }
                vec![
                    ("go:GOPATH", lines[0].to_owned()),
                    ("go:GOMODCACHE", lines[1].to_owned()),
                    ("go:GOCACHE", lines[2].to_owned()),
                ]
            },
        });
    }
    if wanted(&["npm_config_cache", "NPM_CONFIG_CACHE"], "npm:cache") {
        jobs.push(ProbeJob {
            name: "npm",
            args: &["config", "get", "cache"],
            parse: |s| vec![("npm:cache", s.to_owned())],
        });
    }
    if wanted(&["HOMEBREW_CACHE"], "brew:cache") {
        jobs.push(ProbeJob {
            name: "brew",
            args: &["--cache"],
            parse: |s| vec![("brew:cache", s.to_owned())],
        });
    }
    if wanted(&["HOMEBREW_PREFIX"], "brew:prefix") {
        jobs.push(ProbeJob {
            name: "brew",
            args: &["--prefix"],
            parse: |s| vec![("brew:prefix", s.to_owned())],
        });
    }
    let mut out = HashMap::new();
    std::thread::scope(|s| {
        let handles: Vec<_> = jobs
            .iter()
            .map(|j| {
                s.spawn(move || {
                    probe(j.name, j.args)
                        .map(|o| (j.parse)(o.trim()))
                        .unwrap_or_default()
                })
            })
            .collect();
        for h in handles {
            if let Ok(vals) = h.join() {
                out.extend(vals);
            }
        }
    });
    out
}

/// Ids of every target registered for `platform`, in registry order (no
/// path resolution).
pub fn registry_ids(platform: Platform) -> Vec<&'static str> {
    registry::defs(platform).iter().map(|d| d.id).collect()
}

/// Ids of the context locations of `platform` (personal folders named by
/// configuration): classification anchors, never scan roots.
pub fn context_ids(platform: Platform) -> Vec<&'static str> {
    registry::context(platform).iter().map(|d| d.id).collect()
}

/// Status of a target location, determined by `lstat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
    Present,
    Missing,
    Inaccessible,
}

impl Presence {
    pub fn as_str(self) -> &'static str {
        match self {
            Presence::Present => "present",
            Presence::Missing => "missing",
            Presence::Inaccessible => "inaccessible",
        }
    }
}

/// Default probe runner: [`exec_probe`] with [`PROBE_TIMEOUT`].
pub fn default_probe(name: &str, args: &[&str]) -> Option<String> {
    exec_probe(name, args, PROBE_TIMEOUT)
}

#[cfg(test)]
mod tests;
