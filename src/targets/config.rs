//! Passive configuration. Parse only the keys still in contention.
//! Each value and its evidence travel separately through the same resolver.
use super::{ConfigError, Dependency, InputState, ReadConfig, Trace, observation::Inputs};
use crate::platform::Platform;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Default)]
pub(super) struct Configuration {
    pub values: HashMap<&'static str, PathBuf>,
    pub dependencies: HashMap<&'static str, Vec<Arc<Dependency>>>,
}

#[derive(Clone, Copy)]
enum Syntax {
    Go,
    Npm,
    Brew,
    UserDirs,
}

/// The `user-dirs.dirs` entries read on Linux: configuration key and
/// `XDG_<TYPE>_DIR` type (registry `XDG_USER_DIRS`).
const USER_DIRS: [(&str, &str); 6] = [
    ("xdg:DESKTOP", "DESKTOP"),
    ("xdg:DOWNLOAD", "DOWNLOAD"),
    ("xdg:DOCUMENTS", "DOCUMENTS"),
    ("xdg:MUSIC", "MUSIC"),
    ("xdg:PICTURES", "PICTURES"),
    ("xdg:VIDEOS", "VIDEOS"),
];
struct File {
    path: Option<PathBuf>,
    selector: Option<&'static str>,
    invalid: bool,
    syntax: Syntax,
}

pub(super) fn read_all(
    platform: Platform,
    home: Option<&Path>,
    env: &Inputs,
    read: &ReadConfig<'_>,
    stop: &dyn Fn() -> bool,
) -> Configuration {
    let mut out = Configuration::default();

    let select = |keys: &[&'static str], default: &str, syntax| {
        let mut trace = Trace::default();
        let choice = env.first(keys, &mut trace);
        File {
            path: choice
                .map(|(_, s)| s.into())
                .or_else(|| home.map(|h| h.join(default))),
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

        let disabled = file.selector == Some("GOENV")
            && file.path.as_ref().is_some_and(|p| p.as_os_str() == "off");

        let result = if stop() {
            Err(ConfigError::Cancelled)
        } else if disabled {
            Ok(super::ConfigRead::absent())
        } else if let Some(path) = &file.path {
            read(path, stop)
        } else {
            // An applicable but unavailable user file leaves a gap even
            // when a lower priority source supplies a usable location.
            Err(ConfigError::Environment)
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

            // What the file itself answered, before the selection that led
            // to it is judged: a relative selector can still supply a value.
            let unread = match state {
                InputState::Error(ConfigError::Environment | ConfigError::Cancelled) => None,
                InputState::Error(e) => Some(e),
                _ => None,
            };

            let state = if file.invalid {
                InputState::Error(ConfigError::Environment)
            } else if !disabled && file.path.as_deref().is_some_and(|p| !p.is_absolute()) {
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
                    unread,
                }));
        }
    };

    let mut file = select(&["GOENV"], "Library/Application Support/go/env", Syntax::Go);

    // Linux: `os.UserConfigDir()/go/env`.
    let xdg_config = |syntax, rel: &str| {
        let mut xdg = select(&["XDG_CONFIG_HOME"], ".config", syntax);

        // A relative value is invalid: Go and the XDG specification reject
        // it, so the default stands in with a gap.
        if xdg.path.as_deref().is_some_and(|p| !p.is_absolute()) {
            xdg.invalid = true;
            xdg.selector = None;
            xdg.path = home.map(|h| h.join(".config"));
        }

        xdg.path = xdg.path.map(|p| p.join(rel));
        xdg
    };
    if file.selector.is_none() && platform == Platform::Linux {
        let xdg = xdg_config(Syntax::Go, "go/env");
        file.invalid |= xdg.invalid;
        file.path = xdg.path;
        file.selector = xdg.selector;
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
            ".npmrc",
            Syntax::Npm,
        ),
        &npm,
    );
    if env.unset(&["HOMEBREW_CACHE"]) {
        let keys = [("brew:cache", "HOMEBREW_CACHE")];
        let mut user = select(&["XDG_CONFIG_HOME"], ".homebrew", Syntax::Brew);

        if let Some(path) = &mut user.path {
            if user.selector.is_some() {
                path.push("homebrew");
            }

            path.push("brew.env");
        }

        // Last applicable answer wins. A failed user read leaves a gap even
        // when the system file gives a useful discovery fallback.
        observe(&mut out, user, &keys);
        if !out.values.contains_key("brew:cache") {
            observe(
                &mut out,
                File {
                    path: Some("/etc/homebrew/brew.env".into()),
                    selector: None,
                    invalid: false,
                    syntax: Syntax::Brew,
                },
                &keys,
            );
        }
    }
    if platform == Platform::Linux {
        observe(
            &mut out,
            xdg_config(Syntax::UserDirs, "user-dirs.dirs"),
            &USER_DIRS,
        );
    }
    out
}

fn parse(
    syntax: Syntax,
    text: &str,
    name: &str,
    home: Option<&Path>,
    stop: &dyn Fn() -> bool,
) -> (Option<PathBuf>, InputState) {
    if let Syntax::UserDirs = syntax {
        return user_dir(text, name, home, stop);
    }
    let mut found = None;
    let mut malformed = false;
    for (i, raw) in text.lines().enumerate() {
        if i % 256 == 0 && stop() {
            return (None, InputState::Error(ConfigError::Cancelled));
        }
        let line = match syntax {
            Syntax::Go => raw.strip_suffix('\r').unwrap_or(raw),
            Syntax::Npm | Syntax::Brew | Syntax::UserDirs => raw.trim(),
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
        Syntax::Go => Some(PathBuf::from(raw)),
        Syntax::Brew | Syntax::UserDirs => raw.starts_with('/').then(|| PathBuf::from(raw)),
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
                let Some(home) = home else {
                    return (None, InputState::Error(ConfigError::Environment));
                };
                // npm removes only `~/` and resolves the rest against HOME.
                // In `~//cache` the rest is absolute, so HOME drops out.
                Some(crate::home::join(home, rest.as_bytes()))
            } else {
                v.starts_with('/').then(|| PathBuf::from(v))
            }
        }
    };

    let established = !invalid && value.as_deref().is_some_and(Path::is_absolute);
    (
        value,
        if established {
            InputState::Value
        } else {
            unsupported
        },
    )
}

/// One `XDG_<ty>_DIR` entry of `user-dirs.dirs`, read as
/// `xdg_user_dir_lookup_with_fallback` (xdg-user-dirs 0.20,
/// `xdg-user-dir-lookup.c`) reads it: 511-byte `fgets` pieces without the
/// newline, leading blanks, `XDG_<ty>_DIR`, blanks, `=`, blanks, then a
/// quoted value that starts with `$HOME/` (joined to the home directory) or
/// `/`, copied up to the closing quote with backslash escapes; the last
/// such line wins and other lines are ignored.
///
/// A matching assignment the reference skips or reads differently from the
/// shell syntax the file imitates makes the entry `Unsupported`: an
/// unquoted, `${HOME}`, `~`, relative or unterminated value, a NUL, or text
/// after the closing quote. A directory equal to the home directory is how
/// `xdg-user-dirs-update` disables an entry: `Disabled`, no location.
pub(super) fn user_dir(
    text: &str,
    ty: &str,
    home: Option<&Path>,
    stop: &dyn Fn() -> bool,
) -> (Option<PathBuf>, InputState) {
    /// `char buffer[512]` read with `fgets`.
    const PIECE: usize = 511;
    let blanks = |p: &[u8]| -> usize { p.iter().take_while(|&&b| b == b' ' || b == b'\t').count() };
    let unsupported = InputState::Error(ConfigError::Unsupported);
    let mut found = None;
    let mut rejected = false;
    let pieces = text
        .as_bytes()
        .split(|&b| b == b'\n')
        .flat_map(|line| line.chunks(PIECE));
    for (i, piece) in pieces.enumerate() {
        if i % 256 == 0 && stop() {
            return (None, InputState::Error(ConfigError::Cancelled));
        }
        let p = &piece[blanks(piece)..];
        let Some(p) = p
            .strip_prefix(b"XDG_")
            .and_then(|p| p.strip_prefix(ty.as_bytes()))
            .and_then(|p| p.strip_prefix(b"_DIR"))
        else {
            continue;
        };
        let p = &p[blanks(p)..];
        let Some(p) = p.strip_prefix(b"=") else {
            continue;
        };
        let p = &p[blanks(p)..];

        let (relative, p) = match p.strip_prefix(b"\"") {
            Some(q) if q.starts_with(b"$HOME/") => (true, &q[6..]),
            Some(q) if q.starts_with(b"/") => (false, q),
            _ => {
                rejected = true;
                continue;
            }
        };

        let mut value = Vec::new();
        let mut rest = None;
        let mut j = 0;
        while j < p.len() {
            match p[j] {
                b'"' => {
                    rest = Some(&p[j + 1..]);
                    break;
                }
                b'\\' if j + 1 < p.len() => {
                    value.push(p[j + 1]);
                    j += 2;
                }
                b => {
                    value.push(b);
                    j += 1;
                }
            }
        }
        let trailing = rest.is_none_or(|r| r.iter().any(|b| !matches!(b, b' ' | b'\t' | b'\r')));
        if trailing || value.contains(&0) {
            rejected = true;
            continue;
        }

        found = Some((relative, value));
    }
    if rejected {
        return (None, unsupported);
    }

    let Some((relative, value)) = found else {
        return (None, InputState::NoKey);
    };
    // Validate text from the file separately from the native HOME bytes.
    let Ok(value) = String::from_utf8(value) else {
        return (None, unsupported);
    };

    let path = if relative {
        let Some(home) = home else {
            return (None, InputState::Error(ConfigError::Environment));
        };
        super::clean_path(&crate::home::join(
            home,
            value.trim_start_matches('/').as_bytes(),
        ))
    } else {
        super::clean(&value)
    };

    if home.is_some_and(|h| super::clean_path(h) == path) {
        return (None, InputState::Disabled);
    }

    (Some(path), InputState::Value)
}
