use super::*;
use crate::platform::Platform;
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

fn vars(v: &[(&str, &str)]) -> HashMap<String, String> {
    v.iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

fn run(
    env_vars: &[(&str, &str)],
    files: &[(&str, &str)],
    probe: Option<&ProbeFn<'_>>,
) -> HashMap<&'static str, Target> {
    run_on(Platform::Darwin, env_vars, files, probe)
}

fn run_on(
    platform: Platform,
    env_vars: &[(&str, &str)],
    files: &[(&str, &str)],
    probe: Option<&ProbeFn<'_>>,
) -> HashMap<&'static str, Target> {
    let vars = vars(env_vars);
    let files: HashMap<PathBuf, String> = files
        .iter()
        .map(|(k, v)| (PathBuf::from(k), (*v).to_owned()))
        .collect();
    let getenv = |k: &str| vars.get(k).cloned();
    let read_file = |p: &Path| files.get(p).cloned();
    let env = Env {
        platform,
        home: PathBuf::from("/home/u"),
        getenv: &getenv,
        read_file: &read_file,
        probe,
    };
    resolve(&env).into_iter().map(|t| (t.id, t)).collect()
}

fn check(m: &HashMap<&str, Target>, want: &[(&str, &str)], src: Source) {
    for (id, p) in want {
        let t = &m[id];
        assert_eq!((t.path.to_str().unwrap(), t.source), (*p, src), "{id}");
    }
}

#[test]
fn registry_invariants() {
    let ts = resolve(&Env {
        platform: crate::platform::Platform::Darwin,
        home: PathBuf::from("/home/u"),
        getenv: &|_| None,
        read_file: &|_| None,
        probe: None,
    });
    let mut seen = HashSet::new();
    for t in &ts {
        assert!(seen.insert(t.id), "duplicate id {}", t.id);
        assert!(
            !t.name.is_empty() && t.path.is_absolute(),
            "incomplete target {t:?}"
        );
    }
    for id in [
        "macos.caches.user",
        "macos.caches.system",
        "macos.logs.user",
        "macos.logs.system",
        "macos.appsupport",
        "macos.containers",
        "macos.group-containers",
        "macos.saved-state",
        "macos.webkit",
        "macos.http-storages",
        "unix.cache",
        "pkg.npm",
        "pkg.pnpm",
        "pkg.yarn",
        "pkg.homebrew.cache",
        "jvm.gradle",
        "jvm.maven",
        "rust.cargo",
        "rust.rustup",
        "go.gopath",
        "go.modcache",
        "go.buildcache",
        "apple.xcode",
        "apple.xcode.derived-data",
        "apple.xcode.archives",
        "apple.coresimulator",
        "apple.xcode.ios-device-support",
        "ai.codex.home",
        "ai.claude.home",
        "personal.mobilesync",
        "personal.messages",
        "personal.mail",
        "cloud.storage",
        "tmp.var-folders",
        "tmp.var-tmp",
        // added in the Rust port
        "pkg.pnpm.legacy",
        "pkg.yarn.legacy",
        "apple.developer",
    ] {
        assert!(seen.contains(id), "missing target {id}");
    }
    // 42 Go targets + 5 additions.
    assert_eq!(ts.len(), 47);
    // Categories appear in contiguous groups, in Go display order.
    let order: Vec<Category> = ts.iter().map(|t| t.category).collect();
    let mut groups = order.clone();
    groups.dedup();
    let uniq: HashSet<_> = groups.iter().collect();
    assert_eq!(
        uniq.len(),
        groups.len(),
        "categories interleaved: {groups:?}"
    );
}

#[test]
fn defaults() {
    let m = run(&[], &[], None);
    check(
        &m,
        &[
            ("macos.caches.user", "/home/u/Library/Caches"),
            ("macos.caches.system", "/Library/Caches"),
            ("unix.cache", "/home/u/.cache"),
            ("go.gopath", "/home/u/go"),
            ("go.modcache", "/home/u/go/pkg/mod"),
            ("go.buildcache", "/home/u/Library/Caches/go-build"),
            ("pkg.npm", "/home/u/.npm"),
            ("pkg.pnpm", "/home/u/Library/pnpm/store"),
            ("ai.codex.home", "/home/u/.codex"),
            ("tmp.var-folders", "/private/var/folders"),
            ("pkg.pnpm.legacy", "/home/u/.pnpm-store"),
            ("pkg.yarn.legacy", "/home/u/.yarn"),
            ("apple.developer", "/home/u/Library/Developer"),
            ("pkg.pip", "/home/u/Library/Caches/pip"),
            ("pkg.bun", "/home/u/.bun/install/cache"),
        ],
        Source::Default,
    );
}

#[test]
fn env_overrides() {
    let m = run(
        &[
            ("GOPATH", "/w/gopath:/other"),
            ("CARGO_HOME", "/c"),
            ("XDG_CACHE_HOME", "/x"),
            ("CODEX_HOME", "/cx"),
            ("CLAUDE_CONFIG_DIR", "/cl"),
            ("GRADLE_USER_HOME", "/g"),
            ("PNPM_HOME", "/p"),
            ("npm_config_cache", "/n"),
            ("HOMEBREW_CACHE", "/hb"),
            ("BUN_INSTALL", "/bun/"),
            ("PIP_CACHE_DIR", " /pip/./x/.. "),
        ],
        &[],
        None,
    );
    check(
        &m,
        &[
            ("go.gopath", "/w/gopath"),
            ("go.modcache", "/w/gopath/pkg/mod"),
            ("rust.cargo", "/c"),
            ("unix.cache", "/x"),
            ("ai.codex.home", "/cx"),
            ("ai.claude.home", "/cl"),
            ("jvm.gradle", "/g"),
            ("pkg.pnpm", "/p/store"),
            ("pkg.npm", "/n"),
            ("pkg.homebrew.cache", "/hb"),
            ("pkg.bun", "/bun/install/cache"),
            ("pkg.pip", "/pip"),
        ],
        Source::Env,
    );
}

#[test]
fn a_colon_in_home_ends_the_default_gopath_as_it_does_for_go() {
    for platform in [Platform::Darwin, Platform::Linux] {
        let targets = resolve(&Env {
            platform,
            home: PathBuf::from("/home/a:b"),
            getenv: &|_| None,
            read_file: &|_| None,
            probe: None,
        });
        let m: HashMap<_, _> = targets.into_iter().map(|t| (t.id, t)).collect();
        check(
            &m,
            &[
                ("go.gopath", "/home/a"),
                ("go.modcache", "/home/a/pkg/mod"),
                // Other defaults are single paths and keep the colon.
                ("rust.cargo", "/home/a:b/.cargo"),
            ],
            Source::Default,
        );
    }
}

#[test]
fn whitespace_only_env_counts_as_unset() {
    let m = run(&[("CARGO_HOME", "  ")], &[], None);
    check(&m, &[("rust.cargo", "/home/u/.cargo")], Source::Default);
}

fn tool_probe(name: &str, args: &[&str]) -> Option<String> {
    match format!("{name} {}", args.join(" ")).as_str() {
        "go env GOPATH GOMODCACHE GOCACHE" => {
            Some("/tool/gopath\n/tool/modcache\n/tool/gocache\n".into())
        }
        "npm config get cache" => Some("/tool/npm\n".into()),
        "brew --cache" => Some("/tool/brewcache\n".into()),
        _ => None, // brew --prefix: "not installed"
    }
}

#[test]
fn tool_probes() {
    let m = run(&[], &[], Some(&tool_probe));
    check(
        &m,
        &[
            ("go.gopath", "/tool/gopath"),
            ("go.modcache", "/tool/modcache"),
            ("go.buildcache", "/tool/gocache"),
            ("pkg.npm", "/tool/npm"),
            ("pkg.homebrew.cache", "/tool/brewcache"),
        ],
        Source::Tool,
    );
    assert_eq!(
        m["pkg.homebrew.prefix"].source,
        Source::Default,
        "failed probe must fall back to default"
    );
}

#[test]
fn no_probe_runs_without_a_probe_function() {
    // The passive default: resolution reads env and files only.
    let m = run(&[], &[], None);
    assert!(m.values().all(|t| t.source != Source::Tool));
}

#[test]
fn probe_skipped_when_env_set() {
    let called = AtomicBool::new(false);
    let probe = |name: &str, _: &[&str]| {
        if name == "go" {
            called.store(true, Ordering::SeqCst);
        }
        None
    };
    run(
        &[("GOPATH", "/a"), ("GOMODCACHE", "/b"), ("GOCACHE", "/c")],
        &[],
        Some(&probe),
    );
    assert!(
        !called.load(Ordering::SeqCst),
        "go was probed although fully configured through the environment"
    );
}

#[test]
fn probe_skipped_when_config_file_answers() {
    let names = Mutex::new(Vec::new());
    let probe = |name: &str, args: &[&str]| {
        names
            .lock()
            .unwrap()
            .push(format!("{name} {}", args.join(" ")));
        None
    };
    let goenv = "GOPATH=/cfg/go\nGOMODCACHE=/cfg/mod\nGOCACHE=/cfg/cache\n";
    run(
        &[],
        &[
            ("/home/u/Library/Application Support/go/env", goenv),
            ("/home/u/.config/go/env", goenv),
            ("/home/u/.npmrc", "cache=/cfg/npm\n"),
            ("/home/u/.homebrew/brew.env", "HOMEBREW_CACHE=/cfg/brew\n"),
        ],
        Some(&probe),
    );
    assert_eq!(*names.lock().unwrap(), vec!["brew --prefix".to_owned()]);
}

#[test]
fn garbage_probe_output_is_ignored() {
    let probe = |_: &str, _: &[&str]| Some("relative/garbage".to_owned());
    let m = run(&[], &[], Some(&probe));
    assert_eq!(m["pkg.npm"].source, Source::Default);
    assert_eq!(m["pkg.homebrew.cache"].source, Source::Default);
    // go prints three lines; one line is garbage.
    assert_eq!(m["go.gopath"].source, Source::Default);
}

#[test]
fn probes_run_in_parallel() {
    let running = AtomicUsize::new(0);
    let peak = AtomicUsize::new(0);
    let probe = |_: &str, _: &[&str]| {
        let n = running.fetch_add(1, Ordering::SeqCst) + 1;
        peak.fetch_max(n, Ordering::SeqCst);
        std::thread::sleep(std::time::Duration::from_millis(50));
        running.fetch_sub(1, Ordering::SeqCst);
        None
    };
    run(&[], &[], Some(&probe));
    assert!(peak.load(Ordering::SeqCst) > 1);
}

#[test]
fn config_files() {
    let goenv_path = "/home/u/Library/Application Support/go/env";
    let m = run(
        &[],
        &[
            (
                goenv_path,
                "# comment\ngoproxy=x\nGOPATH=/cfg/go\r\nGOCACHE=relative\n",
            ),
            (
                "/home/u/.npmrc",
                "; c\n cache = \"~/npmcache\" \nstore-dir=/cfg/pnpm\n[section]\ncache=/no\n",
            ),
            ("/etc/homebrew/brew.env", "HOMEBREW_CACHE=/sys/brew\n"),
            (
                "/home/u/.homebrew/brew.env",
                "# user\nHOMEBREW_CACHE=/cfg/brew\n",
            ),
        ],
        None,
    );
    check(
        &m,
        &[
            ("go.gopath", "/cfg/go"),
            ("go.modcache", "/cfg/go/pkg/mod"),
            ("pkg.npm", "/home/u/npmcache"),
            ("pkg.pnpm", "/cfg/pnpm"),
            ("pkg.homebrew.cache", "/cfg/brew"),
        ],
        Source::Config,
    );
    // Relative value in the Go env file is ignored.
    assert_eq!(m["go.buildcache"].source, Source::Default);
}

#[test]
fn env_beats_config_and_goenv_variable_is_honoured() {
    let m = run(
        &[
            ("GOENV", "/custom/env"),
            ("npm_config_cache", "/envnpm"),
            ("npm_config_userconfig", "/custom/npmrc"),
        ],
        &[
            ("/custom/env", "GOCACHE=/cfg/gocache\n"),
            ("/custom/npmrc", "cache=/cfg/npm\n"),
        ],
        None,
    );
    check(&m, &[("go.buildcache", "/cfg/gocache")], Source::Config);
    check(&m, &[("pkg.npm", "/envnpm")], Source::Env);
    let off = run(
        &[("GOENV", "off")],
        &[("/home/u/Library/Application Support/go/env", "GOCACHE=/x\n")],
        None,
    );
    assert_eq!(off["go.buildcache"].source, Source::Default);
}

#[test]
fn npmrc_env_expansion_is_not_reproduced() {
    let m = run(&[], &[("/home/u/.npmrc", "cache=${HOME}/.x\n")], None);
    assert_eq!(m["pkg.npm"].source, Source::Default);
}

#[test]
fn caution_notes() {
    let m = run(&[], &[], None);
    for id in [
        "ai.codex.home",
        "ai.claude.home",
        "personal.messages",
        "personal.mail",
        "personal.mobilesync",
        "apple.developer",
    ] {
        assert!(!m[id].notes.is_empty(), "{id} has no caution note");
    }
    // AI directories are measurement targets with a caution, never "disposable".
    for t in m
        .values()
        .filter(|t| t.category == Category::Ai && t.id.ends_with("home"))
    {
        assert!(t.notes.contains("Not disposable as a whole"), "{}", t.id);
    }
}

#[test]
fn go_clean_semantics() {
    for (i, o) in [
        ("", "."),
        ("/", "/"),
        ("//a//b/", "/a/b"),
        ("/a/./b/../c", "/a/c"),
        ("/../a", "/a"),
        ("a/../..", ".."),
        ("./a", "a"),
        ("a/b/../../..", ".."),
    ] {
        assert_eq!(clean(i), PathBuf::from(o), "{i:?}");
    }
}

#[cfg(unix)]
#[test]
fn exec_probe_hardening() {
    // Success, stdout only, cwd is "/".
    assert_eq!(
        exec_probe("pwd", &[], PROBE_TIMEOUT).as_deref(),
        Some("/\n")
    );
    // GOTOOLCHAIN=local is forced.
    let out = exec_probe("sh", &["-c", "printf %s \"$GOTOOLCHAIN\""], PROBE_TIMEOUT);
    assert_eq!(out.as_deref(), Some("local"));
    // Non-zero exit, missing program.
    assert_eq!(exec_probe("false", &[], PROBE_TIMEOUT), None);
    assert_eq!(
        exec_probe("sweep-no-such-tool-xyz", &[], PROBE_TIMEOUT),
        None
    );
    // stdin is closed: `cat` sees EOF immediately instead of waiting.
    assert_eq!(exec_probe("cat", &[], PROBE_TIMEOUT).as_deref(), Some(""));
    // Timeout kills the tool.
    let t = std::time::Instant::now();
    assert_eq!(
        exec_probe("sleep", &["10"], std::time::Duration::from_millis(100)),
        None
    );
    assert!(t.elapsed() < std::time::Duration::from_secs(2));
}

/// Malformed configuration never fails resolution: unparsable lines are
/// ignored and relative or templated values fall back to the next source.
#[test]
fn malformed_configuration_falls_back() {
    let m = run(
        &[],
        &[
            (
                "/home/u/Library/Application Support/go/env",
                "garbage\n=\nGOPATH\ngopath=/lower\nGOMODCACHE=relative/dir\n\u{0}\u{1}",
            ),
            (
                "/home/u/.npmrc",
                "[section\ncache\n = /x\ncache=${HOME}/c\n",
            ),
            (
                "/home/u/.homebrew/brew.env",
                "HOMEBREW_CACHE\n#HOMEBREW_CACHE=/c\n",
            ),
        ],
        None,
    );
    for id in ["go.gopath", "go.modcache", "pkg.npm", "pkg.homebrew.cache"] {
        let t = &m[id];
        assert_eq!(t.source, Source::Default, "{id}: {:?}", t.path);
    }
}

#[test]
fn fixed_brew_cache_skips_only_shadowed_sources() {
    for value in ["  ", "/fixture/cache"] {
        let paths = std::sync::Mutex::new(Vec::new());
        let targets = resolve(&Env {
            platform: crate::platform::Platform::Darwin,
            home: "/fixture".into(),
            getenv: &|k| (k == "HOMEBREW_CACHE").then(|| value.to_owned()),
            read_file: &|p| {
                paths.lock().unwrap().push(p.to_owned());
                (p == Path::new("/etc/homebrew/brew.env"))
                    .then(|| "HOMEBREW_CACHE=/configured".into())
            },
            probe: None,
        });
        let paths = paths.into_inner().unwrap();
        assert!(paths.iter().any(|p| p.ends_with(".npmrc")));
        let from_config = value.trim().is_empty();
        assert_eq!(
            paths.iter().filter(|p| p.ends_with("brew.env")).count(),
            if from_config { 2 } else { 0 }
        );
        let cache = targets
            .iter()
            .find(|t| t.id == "pkg.homebrew.cache")
            .unwrap();
        assert_eq!(
            cache.source,
            if from_config {
                Source::Config
            } else {
                Source::Env
            }
        );
    }
}

#[test]
fn registry_shadowing_and_derived_dependencies() {
    use std::cell::RefCell;
    let seen = RefCell::new(HashSet::new());
    let paths = Mutex::new(Vec::new());
    let r = resolve_observed(
        crate::platform::Platform::Darwin,
        "/h".into(),
        &|k| {
            assert!(seen.borrow_mut().insert(k.to_owned()));
            Some(
                match k {
                    "GOENV" => "/go",
                    "GOCACHE" => "/build",
                    "npm_config_cache" => "/env",
                    "NPM_CONFIG_CACHE" => "/ignored",
                    "npm_config_userconfig" => "  ",
                    "NPM_CONFIG_USERCONFIG" => "/npm",
                    "XDG_CONFIG_HOME" => "/xdg",
                    _ => return None,
                }
                .into(),
            )
        },
        &|p, _| {
            paths.lock().unwrap().push(p.to_owned());
            let text = match p.to_str().unwrap() {
                "/go" => "GOPATH=/first:/second\nGOPATH=/last\nGOCACHE=relative",
                "/npm" => "cache=${UNRESOLVED}\nstore-dir='~/store'\n[section]\nstore-dir=/ignored",
                "/xdg/homebrew/brew.env" => "HOMEBREW_CACHE=/system\nHOMEBREW_CACHE=/user",
                _ => panic!("shadowed input"),
            };
            Ok(ConfigRead::present(text.into()))
        },
        None,
        &|| false,
    );
    assert_eq!(paths.into_inner().unwrap().len(), 3);
    for (id, path) in [
        ("go.gopath", "/first"),
        ("go.modcache", "/first/pkg/mod"),
        ("go.buildcache", "/build"),
        ("pkg.npm", "/env"),
        ("pkg.pnpm", "/h/store"),
        ("pkg.homebrew.cache", "/user"),
    ] {
        let i = r.targets.iter().position(|t| t.id == id).unwrap();
        assert_eq!(r.targets[i].path, Path::new(path));
        let trace = &r.evidence.traces[i];
        assert_eq!(trace.gaps().count(), 0);
        if id == "go.modcache" {
            assert_eq!(trace.config.len(), 2);
        }
        if id == "pkg.npm" {
            assert_eq!(trace.variable, Some("npm_config_cache"));
            assert!(trace.config.is_empty());
        }
    }
    let all = resolve_observed(
        crate::platform::Platform::Darwin,
        "/h".into(),
        &|k| {
            matches!(
                k,
                "GOPATH"
                    | "GOCACHE"
                    | "GOMODCACHE"
                    | "PNPM_HOME"
                    | "npm_config_cache"
                    | "HOMEBREW_CACHE"
            )
            .then(|| "/env".into())
        },
        &|_, _| panic!("fully shadowed"),
        None,
        &|| false,
    );
    assert!(
        all.evidence
            .traces
            .iter()
            .all(|t| t.config.is_empty() && t.gaps().next().is_none())
    );
}

#[test]
fn observation_gaps_are_typed_and_local() {
    use std::os::unix::ffi::OsStringExt;
    let r = resolve_observed(
        crate::platform::Platform::Darwin,
        "/h".into(),
        &|k| match k {
            "GOPATH" => Some("relative".into()),
            "GOCACHE" => Some(std::ffi::OsString::from_vec(vec![255])),
            "GOENV" => Some("off".into()),
            "NPM_CONFIG_USERCONFIG" => Some("relative".into()),
            _ => None,
        },
        &|p, _| {
            if p.starts_with("/etc") {
                Ok(ConfigRead::present("HOMEBREW_CACHE=/system".into()))
            } else {
                Err(ConfigError::Inaccessible)
            }
        },
        None,
        &|| false,
    );
    let gap = |id| {
        r.evidence.traces[r.targets.iter().position(|t| t.id == id).unwrap()]
            .gaps()
            .next()
    };
    for id in ["go.gopath", "go.buildcache", "go.modcache"] {
        assert_eq!(gap(id), Some(ConfigError::Environment));
    }
    assert_eq!(gap("pkg.npm"), Some(ConfigError::Binding));
    assert_eq!(gap("pkg.homebrew.cache"), Some(ConfigError::Inaccessible));
    assert_eq!(gap("rust.cargo"), None);
    assert_eq!(
        r.targets
            .iter()
            .find(|t| t.id == "pkg.homebrew.cache")
            .unwrap()
            .path,
        Path::new("/system")
    );

    // What the commands disclose: only a file that supplied no answer. A
    // gap in the environment, or in how a file was selected, is not a
    // failed read. A lower priority answer does not hide one.
    let disclosed = r.target_gaps();
    let unread = |id| disclosed[r.targets.iter().position(|t| t.id == id).unwrap()];
    assert_eq!(disclosed.len(), r.targets.len());

    for id in ["go.gopath", "go.buildcache", "go.modcache", "rust.cargo"] {
        assert_eq!(unread(id), None, "{id}");
    }

    assert_eq!(unread("pkg.npm"), Some(ConfigError::Inaccessible));
    assert_eq!(
        unread("pkg.homebrew.cache"),
        Some(ConfigError::Inaccessible)
    );
}

/// A relative selector weakens the evidence but its file is still read and
/// used: nothing was abandoned, so nothing is disclosed as a fallback.
#[test]
fn a_used_answer_is_not_a_disclosed_gap() {
    let r = resolve_observed(
        crate::platform::Platform::Darwin,
        "/h".into(),
        &|k| (k == "NPM_CONFIG_USERCONFIG").then(|| "relative".into()),
        &|p, _| {
            if p == Path::new("relative") {
                Ok(ConfigRead::present("cache=/selected".into()))
            } else {
                Ok(ConfigRead::absent())
            }
        },
        None,
        &|| false,
    );
    let at = r.targets.iter().position(|t| t.id == "pkg.npm").unwrap();
    assert_eq!(r.targets[at].path, Path::new("/selected"));
    assert_eq!(
        r.evidence.traces[at].gaps().next(),
        Some(ConfigError::Binding)
    );
    assert!(r.target_gaps().iter().all(Option::is_none));
}

/// The names are part of the `sweep targets` document.
#[test]
fn gap_names_are_stable() {
    let names: Vec<_> = [
        ConfigError::NotRegular,
        ConfigError::TooLarge,
        ConfigError::Changed,
        ConfigError::InvalidUtf8,
        ConfigError::Binding,
        ConfigError::Dangling,
        ConfigError::Incomplete,
        ConfigError::Inaccessible,
        ConfigError::Unsupported,
        ConfigError::Environment,
        ConfigError::Cancelled,
        ConfigError::Io(5),
    ]
    .iter()
    .map(ConfigError::as_str)
    .collect();
    assert_eq!(
        names,
        [
            "not_regular",
            "too_large",
            "changed",
            "invalid_utf8",
            "binding",
            "dangling",
            "incomplete",
            "inaccessible",
            "unsupported",
            "environment",
            "cancelled",
            "io",
        ]
    );
}

// ------------------------------------------------------------------ Linux

/// Resolves the Linux table with `vars` and `files`; returns the targets by
/// id, their gaps by id, and the context locations.
#[allow(clippy::type_complexity)]
fn linux(
    vars: &[(&str, &[u8])],
    files: &[(&str, Result<&str, ConfigError>)],
) -> (
    HashMap<&'static str, Target>,
    HashMap<&'static str, Vec<ConfigError>>,
    Vec<(&'static str, Option<PathBuf>)>,
) {
    use std::os::unix::ffi::OsStringExt;
    let r = resolve_observed(
        Platform::Linux,
        "/home/u".into(),
        &|k| {
            vars.iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| std::ffi::OsString::from_vec(v.to_vec()))
        },
        &|p, _| match files.iter().find(|(n, _)| Path::new(n) == p) {
            Some((_, Ok(text))) => Ok(ConfigRead::present((*text).to_owned())),
            Some((_, Err(e))) => Err(*e),
            None => Ok(ConfigRead::absent()),
        },
        None,
        &|| false,
    );
    assert_eq!(r.evidence.traces.len(), r.targets.len() + r.context.len());
    let gaps = r
        .targets
        .iter()
        .map(|t| t.id)
        .chain(r.context.iter().map(|c| c.id))
        .zip(&r.evidence.traces)
        .map(|(id, t)| (id, t.gaps().collect()))
        .collect();
    let context = r.context.iter().map(|c| (c.id, c.path.clone())).collect();
    (
        r.targets.into_iter().map(|t| (t.id, t)).collect(),
        gaps,
        context,
    )
}

#[test]
fn linux_registry_invariants() {
    let ids = registry_ids(Platform::Linux);
    let (m, gaps, context) = linux(&[], &[]);
    assert_eq!(ids.len(), 26);
    assert_eq!(m.len(), 26, "unique ids");
    for t in m.values() {
        assert!(!t.name.is_empty() && t.path.is_absolute(), "{t:?}");
        assert_ne!(t.category, Category::Caches, "{}", t.id);
        assert!(!t.notes.contains("macOS"), "{}", t.id);
        assert!(!t.path.starts_with("/home/u/Library"), "{}", t.id);
    }
    assert!(gaps.values().all(Vec::is_empty));
    // Categories appear in contiguous groups.
    let mut groups: Vec<Category> = ids.iter().map(|id| m[id].category).collect();
    groups.dedup();
    let uniq: HashSet<_> = groups.iter().collect();
    assert_eq!(
        uniq.len(),
        groups.len(),
        "categories interleaved: {groups:?}"
    );
    // Shared ids keep their meaning: same name and category as on macOS.
    let darwin = run(&[], &[], None);
    for id in &ids {
        if let Some(d) = darwin.get(id) {
            assert_eq!((d.name, d.category), (m[id].name, m[id].category), "{id}");
        }
    }
    // Context locations are never targets, and absent without user-dirs.dirs.
    assert_eq!(
        context,
        [
            "xdg.desktop",
            "xdg.download",
            "xdg.documents",
            "xdg.music",
            "xdg.pictures",
            "xdg.videos"
        ]
        .map(|id| (id, None))
    );
    assert!(context.iter().all(|(id, _)| !m.contains_key(id)));
    assert!(registry::context(Platform::Darwin).is_empty());
}

#[test]
fn linux_defaults() {
    let m = run_on(Platform::Linux, &[], &[], None);
    check(
        &m,
        &[
            ("unix.config", "/home/u/.config"),
            ("unix.data", "/home/u/.local/share"),
            ("unix.state", "/home/u/.local/state"),
            ("unix.cache", "/home/u/.cache"),
            ("pkg.npm", "/home/u/.npm"),
            ("pkg.pnpm", "/home/u/.local/share/pnpm/store"),
            ("pkg.pnpm.legacy", "/home/u/.pnpm-store"),
            ("pkg.yarn", "/home/u/.cache/yarn"),
            ("pkg.yarn.berry", "/home/u/.yarn/berry"),
            ("pkg.yarn.legacy", "/home/u/.yarn"),
            ("pkg.pip", "/home/u/.cache/pip"),
            ("pkg.bun", "/home/u/.bun/install/cache"),
            ("pkg.homebrew.cache", "/home/u/.cache/Homebrew"),
            ("pkg.homebrew.prefix", "/home/linuxbrew/.linuxbrew"),
            ("jvm.gradle", "/home/u/.gradle"),
            ("jvm.maven", "/home/u/.m2"),
            ("rust.cargo", "/home/u/.cargo"),
            ("rust.rustup", "/home/u/.rustup"),
            ("go.gopath", "/home/u/go"),
            ("go.modcache", "/home/u/go/pkg/mod"),
            ("go.buildcache", "/home/u/.cache/go-build"),
            ("ai.codex.home", "/home/u/.codex"),
            ("ai.claude.home", "/home/u/.claude"),
            ("ai.claude.cli-cache", "/home/u/.cache/claude-cli-nodejs"),
            ("tmp.tmp", "/tmp"),
            ("linux.var-tmp", "/var/tmp"),
        ],
        Source::Default,
    );
}

#[test]
fn linux_xdg_overrides() {
    let m = run_on(
        Platform::Linux,
        &[
            ("XDG_CACHE_HOME", "/x/cache/"),
            ("XDG_CONFIG_HOME", "/x/config"),
            ("XDG_DATA_HOME", "/x/data"),
            ("XDG_STATE_HOME", "/x/state"),
        ],
        &[],
        None,
    );
    check(
        &m,
        &[
            ("unix.cache", "/x/cache"),
            ("unix.config", "/x/config"),
            ("unix.data", "/x/data"),
            ("unix.state", "/x/state"),
            ("go.buildcache", "/x/cache/go-build"),
            ("pkg.pnpm", "/x/data/pnpm/store"),
            ("pkg.yarn", "/x/cache/yarn"),
            ("pkg.pip", "/x/cache/pip"),
            ("pkg.homebrew.cache", "/x/cache/Homebrew"),
            ("ai.claude.cli-cache", "/x/cache/claude-cli-nodejs"),
        ],
        Source::Env,
    );
    // Tool variables win over the base directory.
    let m = run_on(
        Platform::Linux,
        &[
            ("XDG_CACHE_HOME", "/x/cache"),
            ("GOCACHE", "/g"),
            ("YARN_CACHE_FOLDER", "/y"),
            ("PIP_CACHE_DIR", "/p"),
            ("HOMEBREW_CACHE", "/b"),
            ("PNPM_HOME", "/pnpm"),
            ("XDG_DATA_HOME", "/x/data"),
        ],
        &[],
        None,
    );
    check(
        &m,
        &[
            ("go.buildcache", "/g"),
            ("pkg.yarn", "/y"),
            ("pkg.pip", "/p"),
            ("pkg.homebrew.cache", "/b"),
            ("pkg.pnpm", "/pnpm/store"),
        ],
        Source::Env,
    );
}

/// A relative or non-UTF-8 XDG value is invalid: the default stands in and
/// the trace says so; a tool variable that shadows it leaves no gap.
#[test]
fn linux_invalid_xdg_values_fall_back_with_a_gap() {
    for value in [&b"relative/cache"[..], b"\xff"] {
        let (m, gaps, _) = linux(&[("XDG_CACHE_HOME", value), ("GOCACHE", b"/g")], &[]);
        for (id, path) in [
            ("unix.cache", "/home/u/.cache"),
            ("pkg.yarn", "/home/u/.cache/yarn"),
            ("pkg.pip", "/home/u/.cache/pip"),
            ("pkg.homebrew.cache", "/home/u/.cache/Homebrew"),
            ("ai.claude.cli-cache", "/home/u/.cache/claude-cli-nodejs"),
        ] {
            assert_eq!(
                (m[id].path.to_str().unwrap(), m[id].source),
                (path, Source::Default)
            );
            assert_eq!(gaps[id], [ConfigError::Environment], "{id}");
        }
        assert_eq!(m["go.buildcache"].path, Path::new("/g"));
        assert!(gaps["go.buildcache"].is_empty());
        assert!(gaps["unix.data"].is_empty());
    }
    // Empty and whitespace-only values count as unset, without a gap.
    let (m, gaps, _) = linux(&[("XDG_DATA_HOME", b" "), ("XDG_STATE_HOME", b"")], &[]);
    assert_eq!(m["unix.data"].path, Path::new("/home/u/.local/share"));
    assert_eq!(m["unix.state"].path, Path::new("/home/u/.local/state"));
    assert!(gaps.values().all(Vec::is_empty));
}

#[test]
fn linux_configuration_files() {
    let go = "GOPATH=/cfg/go\nGOCACHE=/cfg/build\n";
    let brew = "HOMEBREW_CACHE=/cfg/brew\nHOMEBREW_PREFIX=/ignored\n";
    for (config, vars) in [
        ("/home/u/.config", &[][..]),
        ("/x", &[("XDG_CONFIG_HOME", &b"/x"[..])][..]),
    ] {
        let goenv = format!("{config}/go/env");
        let user_brew = if vars.is_empty() {
            "/home/u/.homebrew/brew.env".to_owned()
        } else {
            format!("{config}/homebrew/brew.env")
        };
        let files = [
            (goenv.as_str(), Ok(go)),
            (user_brew.as_str(), Ok(brew)),
            ("/home/u/.npmrc", Ok("store-dir=/cfg/pnpm\n")),
        ];
        let (m, gaps, _) = linux(vars, &files);
        for (id, path) in [
            ("go.gopath", "/cfg/go"),
            ("go.modcache", "/cfg/go/pkg/mod"),
            ("go.buildcache", "/cfg/build"),
            ("pkg.homebrew.cache", "/cfg/brew"),
            ("pkg.pnpm", "/cfg/pnpm"),
        ] {
            assert_eq!(
                (m[id].path.to_str().unwrap(), m[id].source),
                (path, Source::Config)
            );
            assert!(gaps[id].is_empty(), "{id}");
        }
        assert_eq!(m["pkg.homebrew.prefix"].source, Source::Default);
    }
    // The system brew.env answers when the user file does not.
    let (m, _, _) = linux(&[], &[("/etc/homebrew/brew.env", Ok(brew))]);
    assert_eq!(m["pkg.homebrew.cache"].path, Path::new("/cfg/brew"));
    // A relative XDG_CONFIG_HOME: the default file is read, with a gap.
    let (m, gaps, _) = linux(
        &[("XDG_CONFIG_HOME", b"rel")],
        &[("/home/u/.config/go/env", Ok(go))],
    );
    assert_eq!(m["go.gopath"].path, Path::new("/cfg/go"));
    assert_eq!(gaps["go.gopath"], [ConfigError::Environment]);
    // GOENV names the file explicitly.
    let (m, _, _) = linux(&[("GOENV", b"/goenv")], &[("/goenv", Ok(go))]);
    assert_eq!(m["go.gopath"].path, Path::new("/cfg/go"));
}

#[test]
fn linux_context_locations_come_from_user_dirs() {
    let dirs = "# written by xdg-user-dirs-update\nXDG_DESKTOP_DIR=\"$HOME/Desktop\"\nXDG_DOWNLOAD_DIR=\"$HOME/Downloads\"\nXDG_DOCUMENTS_DIR=\"/data/docs\"\nXDG_MUSIC_DIR=\"$HOME/\"\nXDG_PICTURES_DIR=$HOME/Pictures\n";
    let expect = |context: &[(&str, Option<PathBuf>)]| {
        let got: HashMap<_, _> = context.iter().cloned().collect();
        assert_eq!(got["xdg.desktop"], Some("/home/u/Desktop".into()));
        assert_eq!(got["xdg.download"], Some("/home/u/Downloads".into()));
        assert_eq!(got["xdg.documents"], Some("/data/docs".into()));
        assert_eq!(got["xdg.music"], None, "disabled");
        assert_eq!(got["xdg.pictures"], None, "unsupported");
        assert_eq!(got["xdg.videos"], None, "absent");
    };
    let (_, gaps, context) = linux(&[], &[("/home/u/.config/user-dirs.dirs", Ok(dirs))]);
    expect(&context);
    assert!(gaps["xdg.music"].is_empty() && gaps["xdg.videos"].is_empty());
    assert_eq!(gaps["xdg.pictures"], [ConfigError::Unsupported]);
    let (_, _, context) = linux(
        &[("XDG_CONFIG_HOME", b"/x")],
        &[("/x/user-dirs.dirs", Ok(dirs))],
    );
    expect(&context);
    // An unreadable file establishes nothing and says why.
    let (_, gaps, context) = linux(
        &[],
        &[(
            "/home/u/.config/user-dirs.dirs",
            Err(ConfigError::Inaccessible),
        )],
    );
    assert!(context.iter().all(|(_, p)| p.is_none()));
    assert_eq!(gaps["xdg.download"], [ConfigError::Inaccessible]);
    // macOS reads no such file.
    let r = resolve_observed(
        Platform::Darwin,
        "/home/u".into(),
        &|_| None,
        &|p, _| {
            assert!(!p.ends_with("user-dirs.dirs"));
            Ok(ConfigRead::absent())
        },
        None,
        &|| false,
    );
    assert!(r.context.is_empty());
    assert_eq!(r.evidence.traces.len(), 47);
}

/// `user-dirs.dirs` as xdg-user-dirs 0.20 reads it, and the forms it does
/// not read the way a shell would.
#[test]
fn user_dirs_syntax() {
    let home = Path::new("/home/u");
    let read = |text: &str| config::user_dir(text, "DOWNLOAD", Some(home), &|| false);
    let value = |text: &str| match read(text) {
        (Some(v), InputState::Value) => v.into_os_string().into_string().unwrap(),
        other => panic!("{text:?}: {other:?}"),
    };
    assert_eq!(
        value("XDG_DOWNLOAD_DIR=\"$HOME/Downloads\""),
        "/home/u/Downloads"
    );
    assert_eq!(
        value(" \tXDG_DOWNLOAD_DIR \t= \t\"/abs/dl\"\r\n"),
        "/abs/dl"
    );
    assert_eq!(
        value("XDG_DOWNLOAD_DIR=\"$HOME/My\\ \\\"Files\\\\\""),
        "/home/u/My \"Files\\"
    );
    assert_eq!(
        value("XDG_DOWNLOAD_DIR=\"$HOME/a/../b//c/\""),
        "/home/u/b/c"
    );
    // The last line wins; other types and comments are ignored.
    assert_eq!(
        value(
            "XDG_DOWNLOAD_DIR=\"/first\"\n# XDG_DOWNLOAD_DIR=\"/comment\"\nXDG_DOWNLOADS_DIR=\"/other\"\nXDG_DOWNLOAD_DIR=\"/last\"\n"
        ),
        "/last"
    );
    // Lines are read in 511-byte pieces: a long line's tail is a line.
    let tail = format!("#{}XDG_DOWNLOAD_DIR=\"/tail\"", "x".repeat(510));
    assert_eq!(value(&tail), "/tail");
    let long = format!("XDG_DOWNLOAD_DIR=\"/{}\"", "d".repeat(600));
    assert_eq!(
        read(&long),
        (None, InputState::Error(ConfigError::Unsupported))
    );
    for (text, want) in [
        ("", InputState::NoKey),
        ("XDG_DESKTOP_DIR=\"$HOME/Desktop\"", InputState::NoKey),
        ("export XDG_DOWNLOAD_DIR=\"/x\"", InputState::NoKey),
        ("XDG_DOWNLOAD_DIR:\"/x\"", InputState::NoKey),
        ("XDG_DOWNLOAD_DIR=\"$HOME/\"", InputState::Disabled),
        ("XDG_DOWNLOAD_DIR=\"/home/u\"", InputState::Disabled),
    ] {
        assert_eq!(read(text), (None, want), "{text:?}");
    }
    for text in [
        "XDG_DOWNLOAD_DIR=$HOME/Downloads",
        "XDG_DOWNLOAD_DIR=\"$HOME\"",
        "XDG_DOWNLOAD_DIR=\"${HOME}/Downloads\"",
        "XDG_DOWNLOAD_DIR=\"~/Downloads\"",
        "XDG_DOWNLOAD_DIR=\"Downloads\"",
        "XDG_DOWNLOAD_DIR=\"$XDG_DATA_HOME/dl\"",
        "XDG_DOWNLOAD_DIR=\"/unterminated",
        "XDG_DOWNLOAD_DIR=\"/x\" # comment",
        "XDG_DOWNLOAD_DIR=\"/x\"y",
        "XDG_DOWNLOAD_DIR=\"/nul\0\"",
        "XDG_DOWNLOAD_DIR='/x'",
        // One unsupported assignment hides every other.
        "XDG_DOWNLOAD_DIR=\"/ok\"\nXDG_DOWNLOAD_DIR=~/x",
        "XDG_DOWNLOAD_DIR=~/x\nXDG_DOWNLOAD_DIR=\"/ok\"",
    ] {
        assert_eq!(
            read(text),
            (None, InputState::Error(ConfigError::Unsupported)),
            "{text:?}"
        );
    }

    // The file contains valid text even if HOME adds non-UTF-8 bytes.
    use std::os::unix::ffi::OsStrExt;
    let odd = Path::new(std::ffi::OsStr::from_bytes(b"/home/\xff"));
    assert_eq!(
        config::user_dir(
            "XDG_DOWNLOAD_DIR=\"$HOME/d\"",
            "DOWNLOAD",
            Some(odd),
            &|| false
        ),
        (Some(odd.join("d")), InputState::Value)
    );
    assert_eq!(
        config::user_dir("XDG_DOWNLOAD_DIR=\"/d\"", "DOWNLOAD", Some(home), &|| true),
        (None, InputState::Error(ConfigError::Cancelled))
    );
}

#[test]
fn unavailable_home_does_not_supply_configuration_or_targets() {
    for platform in [Platform::Darwin, Platform::Linux] {
        for value in [None, Some(""), Some("cache")] {
            let home = crate::Home::new(value.map(Into::into));
            let reads = Mutex::new(Vec::new());

            let read = |p: &Path, _: &dyn Fn() -> bool| {
                reads.lock().unwrap().push(p.to_owned());

                let text = match p.to_str().unwrap() {
                    "/etc/homebrew/brew.env" => "HOMEBREW_CACHE=/brew",
                    "explicit" => "cache=/intentional\nstore-dir=~/store",
                    "/xdg/user-dirs.dirs" => {
                        "XDG_DESKTOP_DIR=\"$HOME/Desktop\"\nXDG_DOWNLOAD_DIR=\"/downloads\""
                    }
                    _ => "cache=/decoy\nGOPATH=/decoy",
                };

                Ok(ConfigRead::present(text.into()))
            };

            let r = resolve_with_home(platform, home.clone(), &|_| None, &read, None, &|| false);
            assert_eq!(
                *reads.lock().unwrap(),
                [PathBuf::from("/etc/homebrew/brew.env")]
            );
            assert!(r.targets.iter().all(|t| t.path.is_absolute()));
            assert!(
                r.targets
                    .iter()
                    .all(|t| !matches!(t.id, "pkg.npm" | "go.gopath" | "rust.cargo"))
            );
            let brew = r
                .targets
                .iter()
                .position(|t| t.id == "pkg.homebrew.cache")
                .unwrap();
            assert_eq!(r.targets[brew].path, Path::new("/brew"));
            assert!(
                r.evidence.traces[brew]
                    .gaps()
                    .any(|e| e == ConfigError::Environment)
            );
            let prefix = r
                .targets
                .iter()
                .position(|t| t.id == "pkg.homebrew.prefix")
                .unwrap();
            assert!(r.evidence.traces[prefix].gaps().next().is_none());

            reads.lock().unwrap().clear();
            let r = resolve_with_home(
                platform,
                home,
                &|key| {
                    Some(
                        match key {
                            "NPM_CONFIG_USERCONFIG" => "explicit",
                            "GOENV" => "off",
                            "GOPATH" => "/go",
                            "CARGO_HOME" => "/cargo",
                            "XDG_CONFIG_HOME" => "/xdg",
                            "HOMEBREW_CACHE" => "/override",
                            _ => return None,
                        }
                        .into(),
                    )
                },
                &read,
                None,
                &|| false,
            );
            let mut expected = vec![PathBuf::from("explicit")];

            if platform == Platform::Linux {
                expected.push("/xdg/user-dirs.dirs".into());

                let ctx = |id| {
                    r.context
                        .iter()
                        .find(|c| c.id == id)
                        .unwrap()
                        .path
                        .as_deref()
                };

                assert_eq!(ctx("xdg.download"), Some(Path::new("/downloads")));
                assert_eq!(ctx("xdg.desktop"), None);
            }

            assert_eq!(*reads.lock().unwrap(), expected);
            assert_eq!(r.evidence.traces.len(), r.targets.len() + r.context.len());

            for (id, path, source, gap) in [
                ("pkg.npm", "/intentional", Source::Config, true),
                ("rust.cargo", "/cargo", Source::Env, false),
                ("go.modcache", "/go/pkg/mod", Source::Env, false),
                ("pkg.homebrew.cache", "/override", Source::Env, false),
            ] {
                let i = r.targets.iter().position(|t| t.id == id).unwrap();
                assert_eq!(r.targets[i].path, Path::new(path));
                assert_eq!(r.targets[i].source, source);
                assert_eq!(r.evidence.traces[i].gaps().next().is_some(), gap);
            }

            assert!(!r.targets.iter().any(|t| t.id == "pkg.pnpm"));
        }
    }
}

#[test]
fn native_home_bytes_survive_configuration_and_probe_selection() {
    use std::os::unix::ffi::OsStrExt;
    let home = Path::new(std::ffi::OsStr::from_bytes(b"/home/\xff[1]"));
    for platform in [Platform::Darwin, Platform::Linux] {
        let runs = AtomicUsize::new(0);

        let probe = |name: &str, _: &[&str]| {
            runs.fetch_add(1, Ordering::Relaxed);
            assert_eq!(name, "npm");
            Some("/from-probe".to_owned())
        };

        for (h, text, expected) in [
            (Some(home), "cache=~/cache", home.join("cache")),
            (Some(home), "cache=~//cache", "/cache".into()),
            (None, "cache=/unread", "/from-probe".into()),
        ] {
            let r = resolve_with_home(
                platform,
                crate::Home::new(h.map(|p| p.as_os_str().to_owned())),
                &|key| match key {
                    "GOENV" => Some("off".into()),
                    "GOPATH" | "GOCACHE" | "GOMODCACHE" | "HOMEBREW_CACHE" | "HOMEBREW_PREFIX" => {
                        Some("/fixed".into())
                    }
                    _ => None,
                },
                &|p, _| {
                    assert!(p.starts_with(home));
                    Ok(if p == home.join(".npmrc") {
                        ConfigRead::present(text.into())
                    } else {
                        ConfigRead::absent()
                    })
                },
                Some(&probe),
                &|| false,
            );
            let npm = r.targets.iter().find(|t| t.id == "pkg.npm").unwrap();
            assert_eq!(npm.path, expected, "{text}");

            if h.is_some() {
                assert_eq!(npm.source, Source::Config);
                assert_eq!(runs.load(Ordering::Relaxed), 0);
            } else {
                assert_eq!(npm.source, Source::Tool);
                assert_eq!(runs.load(Ordering::Relaxed), 1);
            }
        }
    }
}
