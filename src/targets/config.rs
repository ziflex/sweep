//! Passive configuration. Parse only the keys still in contention.
//! Each value and its evidence travel separately through the same resolver.
use super::{ConfigError, Dependency, InputState, ReadConfig, Trace, observation::Inputs};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Default)]
pub(super) struct Configuration {
    pub values: HashMap<&'static str, String>,
    pub dependencies: HashMap<&'static str, Vec<Arc<Dependency>>>,
}

#[derive(Clone, Copy)]
enum Syntax {
    Go,
    Npm,
    Brew,
}
struct File {
    path: PathBuf,
    selector: Option<&'static str>,
    invalid: bool,
    syntax: Syntax,
}

pub(super) fn read_all(
    home: &Path,
    env: &Inputs,
    read: &ReadConfig<'_>,
    stop: &dyn Fn() -> bool,
) -> Configuration {
    let mut out = Configuration::default();
    let select = |keys: &[&'static str], default: PathBuf, syntax| {
        let mut trace = Trace::default();
        let choice = env.first(keys, &mut trace);
        File {
            path: choice.map_or(default, |(_, s)| s.into()),
            selector: choice.map(|(k, _)| k),
            invalid: trace.invalid_environment,
            syntax,
        }
    };
    let go = [
        ("go:GOPATH", "GOPATH"),
        ("go:GOMODCACHE", "GOMODCACHE"),
        ("go:GOCACHE", "GOCACHE"),
    ];
    let go: Vec<_> = go.into_iter().filter(|(_, k)| env.unset(&[k])).collect();
    let observe = |out: &mut Configuration, file: File, keys: &[(&'static str, &'static str)]| {
        if keys.is_empty() {
            return;
        }
        let disabled = file.selector == Some("GOENV") && file.path.as_os_str() == "off";
        let result = if stop() {
            Err(ConfigError::Cancelled)
        } else if disabled {
            Ok(super::ConfigRead::absent())
        } else {
            read(&file.path, stop)
        };
        for &(key, name) in keys {
            let mut links = Vec::new();
            let state = match &result {
                Err(e) => InputState::Error(*e),
                Ok(raw) => {
                    links.clone_from(&raw.links);
                    match &raw.text {
                        None if disabled => InputState::Disabled,
                        None => InputState::Absent,
                        Some(text) => {
                            let (value, state) = parse(file.syntax, text, name, home, stop);
                            if let Some(v) = value {
                                out.values.insert(key, v);
                            }
                            state
                        }
                    }
                }
            };
            let state = if file.invalid {
                InputState::Error(ConfigError::Environment)
            } else if !disabled && !file.path.is_absolute() {
                InputState::Error(ConfigError::Binding)
            } else {
                state
            };
            out.dependencies
                .entry(key)
                .or_default()
                .push(Arc::new(Dependency {
                    key,
                    selector: file.selector,
                    path: file.path.clone(),
                    links,
                    state,
                }));
        }
    };
    let mut file = select(
        &["GOENV"],
        home.join("Library/Application Support/go/env"),
        Syntax::Go,
    );
    if file.selector.is_none() && !cfg!(target_os = "macos") {
        let xdg = select(&["XDG_CONFIG_HOME"], home.join(".config"), Syntax::Go);
        file.invalid |= xdg.invalid;
        if xdg.path.is_absolute() {
            file.path = xdg.path.join("go/env");
            file.selector = xdg.selector;
        } else {
            file.path = home.join(".config/go/env");
        }
    }
    observe(&mut out, file, &go);
    let mut npm = Vec::new();
    if env.unset(&["npm_config_cache", "NPM_CONFIG_CACHE"]) {
        npm.push(("npm:cache", "cache"));
    }
    if env.unset(&["npm_config_store_dir", "PNPM_STORE_DIR", "PNPM_HOME"]) {
        npm.push(("npm:store-dir", "store-dir"));
    }
    observe(
        &mut out,
        select(
            &["npm_config_userconfig", "NPM_CONFIG_USERCONFIG"],
            home.join(".npmrc"),
            Syntax::Npm,
        ),
        &npm,
    );
    if env.unset(&["HOMEBREW_CACHE"]) {
        let keys = [("brew:cache", "HOMEBREW_CACHE")];
        let mut user = select(&["XDG_CONFIG_HOME"], home.join(".homebrew"), Syntax::Brew);
        if user.selector.is_some() {
            user.path.push("homebrew");
        }
        user.path.push("brew.env");
        // Last applicable answer wins. A failed user read leaves a gap even
        // when the system file gives a useful discovery fallback.
        observe(&mut out, user, &keys);
        if !out.values.contains_key("brew:cache") {
            observe(
                &mut out,
                File {
                    path: "/etc/homebrew/brew.env".into(),
                    selector: None,
                    invalid: false,
                    syntax: Syntax::Brew,
                },
                &keys,
            );
        }
    }
    out
}

fn parse(
    syntax: Syntax,
    text: &str,
    name: &str,
    home: &Path,
    stop: &dyn Fn() -> bool,
) -> (Option<String>, InputState) {
    let mut found = None;
    let mut malformed = false;
    for (i, raw) in text.lines().enumerate() {
        if i % 256 == 0 && stop() {
            return (None, InputState::Error(ConfigError::Cancelled));
        }
        let line = match syntax {
            Syntax::Go => raw.strip_suffix('\r').unwrap_or(raw),
            Syntax::Npm | Syntax::Brew => raw.trim(),
        };
        if matches!(syntax, Syntax::Npm) && line.starts_with('[') {
            break;
        }
        if line.starts_with(['#', ';']) || !line.trim_start().starts_with(name) {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            if line.split_whitespace().next() == Some(name) {
                malformed = true;
            }
            continue;
        };
        let k = if matches!(syntax, Syntax::Npm) {
            k.trim()
        } else {
            k
        };
        if k != name {
            if k.trim() == name {
                malformed = true;
            }
            continue;
        }
        found = Some(v);
        if matches!(syntax, Syntax::Go) {
            break;
        }
    }
    let unsupported = InputState::Error(ConfigError::Unsupported);
    let Some(raw) = found else {
        return (
            None,
            if malformed {
                unsupported
            } else {
                InputState::NoKey
            },
        );
    };
    let mut invalid = malformed || raw.contains('\0');
    let value = match syntax {
        // Preserve the original verbatim value, including probe suppression.
        Syntax::Go => Some(raw.to_owned()),
        Syntax::Brew => raw.starts_with('/').then(|| raw.to_owned()),
        Syntax::Npm => {
            let v = raw.trim();
            let unquoted = v
                .strip_prefix('"')
                .and_then(|x| x.strip_suffix('"'))
                .or_else(|| v.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')));
            invalid |=
                unquoted.is_none() && (v.starts_with(['"', '\'']) || v.ends_with(['"', '\'']));
            let v = unquoted.unwrap_or(v);
            if v.contains("${") {
                None
            } else if let Some(rest) = v.strip_prefix("~/") {
                home.join(rest).to_str().map(str::to_owned)
            } else {
                v.starts_with('/').then(|| v.to_owned())
            }
        }
    };
    let established = !invalid && value.as_ref().is_some_and(|v| v.starts_with('/'));
    (
        value,
        if established {
            InputState::Value
        } else {
            unsupported
        },
    )
}
