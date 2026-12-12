use super::*;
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
    let vars = vars(env_vars);
    let files: HashMap<PathBuf, String> = files
        .iter()
        .map(|(k, v)| (PathBuf::from(k), (*v).to_owned()))
        .collect();
    let getenv = |k: &str| vars.get(k).cloned();
    let read_file = |p: &Path| files.get(p).cloned();
    let env = Env {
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
    let goenv_path = if cfg!(target_os = "macos") {
        "/home/u/Library/Application Support/go/env"
    } else {
        "/home/u/.config/go/env"
    };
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
}
