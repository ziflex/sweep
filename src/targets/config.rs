//! Passive configuration sources: files a tool reads to find its own
//! locations, parsed without running the tool.
//!
//! | File | Keys | Notes |
//! |---|---|---|
//! | Go env file: `$GOENV`, else `<UserConfigDir>/go/env` | `GOPATH`, `GOMODCACHE`, `GOCACHE` | written by `go env -w`; `GOENV=off` disables it |
//! | npm user config: `$npm_config_userconfig`, else `~/.npmrc` | `cache`, `store-dir` (pnpm) | `~/` expanded; values with `${…}` ignored |
//! | Homebrew `brew.env`: `/etc/homebrew/brew.env`, then `$XDG_CONFIG_HOME/homebrew/brew.env` or `~/.homebrew/brew.env` | `HOMEBREW_CACHE` | later files win |
//!
//! Only absolute results are used; anything unparsable falls back to the
//! next source. Global npm config (`$PREFIX/etc/npmrc`), project-level
//! files and Yarn rc files are not consulted (documented in docs/targets.md).

use super::Env;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Reads every supported file once. `unset(keys)` is true when none of the
/// environment variables in `keys` is set (environment wins over files).
pub(super) fn read_all(
    env: &Env<'_>,
    unset: &dyn Fn(&[&str]) -> bool,
) -> HashMap<&'static str, String> {
    let mut out = HashMap::new();
    let get = |k: &str| {
        (env.getenv)(k)
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
    };

    if unset(&["GOPATH"]) || unset(&["GOMODCACHE"]) || unset(&["GOCACHE"]) {
        let file = match get("GOENV") {
            Some(v) if v == "off" => None,
            Some(v) => Some(PathBuf::from(v)),
            None => Some(user_config_dir(env, &get).join("go/env")),
        };
        if let Some(text) = file.and_then(|f| (env.read_file)(&f)) {
            for (key, name) in [
                ("go:GOPATH", "GOPATH"),
                ("go:GOMODCACHE", "GOMODCACHE"),
                ("go:GOCACHE", "GOCACHE"),
            ] {
                if let Some(v) = go_env_value(&text, name) {
                    out.insert(key, v);
                }
            }
        }
    }

    let npmrc = get("npm_config_userconfig")
        .or_else(|| get("NPM_CONFIG_USERCONFIG"))
        .map(PathBuf::from)
        .unwrap_or_else(|| env.home.join(".npmrc"));
    if let Some(text) = (env.read_file)(&npmrc) {
        let ini = npmrc_values(&text);
        for (key, name) in [("npm:cache", "cache"), ("npm:store-dir", "store-dir")] {
            if let Some(v) = ini.get(name).and_then(|v| npm_path(v, &env.home)) {
                out.insert(key, v);
            }
        }
    }

    // Both brew.env files can supply only this key. A fixed environment
    // answer also lets live replay avoid inspecting unrelated configuration.
    if !unset(&["HOMEBREW_CACHE"]) {
        return out;
    }
    let user_brew = match get("XDG_CONFIG_HOME") {
        Some(x) => PathBuf::from(x).join("homebrew/brew.env"),
        None => env.home.join(".homebrew/brew.env"),
    };
    for file in [PathBuf::from("/etc/homebrew/brew.env"), user_brew] {
        if let Some(v) = (env.read_file)(&file).and_then(|t| brew_env_value(&t, "HOMEBREW_CACHE")) {
            out.insert("brew:cache", v);
        }
    }
    out
}

/// Go's `os.UserConfigDir`: `~/Library/Application Support` on macOS,
/// `$XDG_CONFIG_HOME` or `~/.config` elsewhere.
fn user_config_dir(env: &Env<'_>, get: &dyn Fn(&str) -> Option<String>) -> PathBuf {
    if cfg!(target_os = "macos") {
        return env.home.join("Library/Application Support");
    }
    match get("XDG_CONFIG_HOME") {
        Some(x) if Path::new(&x).is_absolute() => PathBuf::from(x),
        _ => env.home.join(".config"),
    }
}

/// Value of `name` in a Go env file. Same rules as `cmd/go`: a line is
/// `NAME=VALUE`, lines not starting with an upper-case letter or without `=`
/// are ignored, the first match wins, the value is taken verbatim.
pub(super) fn go_env_value(text: &str, name: &str) -> Option<String> {
    for line in text.lines() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        if !line.starts_with(|c: char| c.is_ascii_uppercase()) {
            continue;
        }
        if k == name {
            return Some(v.to_owned());
        }
    }
    None
}

/// `key = value` pairs of an npmrc (ini) file, top-level section only.
pub(super) fn npmrc_values(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            break; // named sections do not configure the cache
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let v = v.trim();
        let v = v
            .strip_prefix('"')
            .and_then(|x| x.strip_suffix('"'))
            .or_else(|| v.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')))
            .unwrap_or(v);
        out.insert(k.trim().to_owned(), v.to_owned());
    }
    out
}

fn npm_path(v: &str, home: &Path) -> Option<String> {
    if v.contains("${") {
        return None; // environment expansion is not reproduced
    }
    if let Some(rest) = v.strip_prefix("~/") {
        return home.join(rest).to_str().map(str::to_owned);
    }
    v.starts_with('/').then(|| v.to_owned())
}

/// Value of `name` in a Homebrew `brew.env` file (`NAME=value` lines, `#`
/// comments; the value is used literally, as Homebrew does).
pub(super) fn brew_env_value(text: &str, name: &str) -> Option<String> {
    let mut found = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=')
            && k == name
        {
            found = Some(v.to_owned());
        }
    }
    found.filter(|v| v.starts_with('/'))
}
