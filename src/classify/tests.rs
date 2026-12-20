//! Behavioural tests of the classification engine on synthetic scan results.
//!
//! Fixtures are built in memory with `ScanBuilder` (no filesystem access, no
//! process execution): the engine's contract is that it reads only the
//! immutable result.

use super::fixture::*;
use super::*;
use crate::platform::Kind as FsKind;
use crate::storage::{NodeId, RootStatus, ScanResult, State};
use Confidence::{Ambiguous, Inferred, Recognized};

// ---------------------------------------------------------------------
// Rule matching

#[test]
fn claude_code_layout_is_recognized_and_unknown_state_stays_generic() {
    let mut fx = Fx::new(HOME);
    fx.file(b".claude/projects/-work-app/s1.jsonl", 100)
        .file(b".claude/history.jsonl", 10)
        .file(b".claude/settings.json", 1)
        .file(b".claude/.credentials.json", 1)
        .file(b".claude/plugins/marketplaces/m/x.json", 5)
        .file(b".claude/mystery-dir/blob.bin", 7);
    let res = fx.build();
    let c = run(&res);
    use Confidence::*;
    assert_eq!(
        primary(&res, &c, "/Users/u/.claude/projects"),
        Some(("claude.sessions", Recognized, true))
    );
    // Below the directory the label is inherited, never promoted to direct.
    assert_eq!(
        primary(&res, &c, "/Users/u/.claude/projects/-work-app/s1.jsonl"),
        Some(("claude.sessions", Inferred, false))
    );
    assert_eq!(
        primary(&res, &c, "/Users/u/.claude/history.jsonl"),
        Some(("claude.history", Recognized, true))
    );
    assert_eq!(
        primary(&res, &c, "/Users/u/.claude/.credentials.json"),
        Some(("claude.credentials", Recognized, true))
    );
    assert_eq!(
        primary(&res, &c, "/Users/u/.claude/plugins/marketplaces/m/x.json"),
        Some(("claude.plugins", Inferred, false))
    );
    // Unknown layout: the generic home label, inherited, never a guess.
    assert_eq!(
        primary(&res, &c, "/Users/u/.claude/mystery-dir/blob.bin"),
        Some(("claude.home", Inferred, false))
    );
    assert_eq!(
        primary(&res, &c, "/Users/u/.claude"),
        Some(("claude.home", Recognized, true))
    );
}

#[test]
fn entry_scope_labels_do_not_leak_to_children() {
    let mut fx = Fx::new(HOME);
    fx.file(b".claude/history.jsonl", 3);
    // A directory that happens to have the name of an entry-scope file
    // (a registered *file* location occupied by a directory).
    fx.file(b".claude/settings.json/inner", 3);
    let res = fx.build();
    let c = run(&res);
    assert_eq!(
        primary(&res, &c, "/Users/u/.claude/history.jsonl"),
        Some(("claude.history", Recognized, true))
    );
    // The documented file rule does not describe a directory: the entry
    // and its child fall back to the surrounding location.
    assert_eq!(
        primary(&res, &c, "/Users/u/.claude/settings.json"),
        Some(("claude.home", Inferred, false))
    );
    assert_eq!(
        primary(&res, &c, "/Users/u/.claude/settings.json/inner").map(|p| p.0),
        Some("claude.home")
    );
    assert!(c.build_stats().rejected >= 1);
}

#[test]
fn codex_only_documented_names_are_labelled() {
    let mut fx = Fx::new(HOME);
    fx.file(b".codex/history.jsonl", 4)
        .file(b".codex/sessions/2025/a.jsonl", 9)
        .file(b".codex/whatever/x", 2);
    let res = fx.build();
    let c = run(&res);
    assert_eq!(
        primary(&res, &c, "/Users/u/.codex/history.jsonl").map(|p| p.0),
        Some("codex.history")
    );
    assert_eq!(
        primary(&res, &c, "/Users/u/.codex/whatever/x").map(|p| p.0),
        Some("codex.home")
    );
    // Rules that rest on unverified evidence are never "recognized".
    for r in rules::all()
        .iter()
        .filter(|r| r.source == "codex-unverified" || r.source == "electron-convention")
    {
        assert_ne!(r.confidence, Confidence::Recognized, "{}", r.id);
    }
}

#[test]
fn codex_layouts_confirmed_against_the_source() {
    let mut fx = Fx::new(HOME);
    fx.file(b".codex/config.toml", 1)
        .file(b".codex/auth.json", 1)
        .file(b".codex/AGENTS.md", 1)
        .file(b".codex/models_cache.json", 1)
        .file(b".codex/state_5.sqlite", 1)
        .file(b".codex/state_5.sqlite-wal", 1)
        .file(b".codex/logs_2.sqlite", 1)
        .file(b".codex/skills/mine/SKILL.md", 1)
        .file(b".codex/skills/.system/x/SKILL.md", 1)
        .file(b".codex/shell_snapshots/s.sh", 1)
        .file(b".codex/tmp/arg0-macos/h/.lock", 1)
        .file(b".codex/cache/codex_apps_tools/t", 1)
        .file(b".codex/plugins/cache/p/x", 1)
        .file(b".codex/worktrees/ab12/repo/.git", 1)
        .file(b".codex/memories/MEMORY.md", 1)
        .file(b".codex/log/codex-tui.log", 1);
    let res = fx.build();
    let c = run(&res);
    for (path, rule) in [
        ("config.toml", "codex.config"),
        ("auth.json", "codex.auth"),
        ("AGENTS.md", "codex.instructions"),
        ("models_cache.json", "codex.models-cache"),
        ("state_5.sqlite", "codex.state-db"),
        ("logs_2.sqlite", "codex.logs-db"),
        ("skills", "codex.skills"),
        ("skills/.system", "codex.system-skills"),
        ("shell_snapshots", "codex.shell-snapshots"),
        ("tmp", "codex.tmp"),
        ("cache", "codex.cache"),
        ("plugins", "codex.plugins"),
        ("worktrees", "codex.worktrees"),
        ("memories", "codex.memories"),
        ("log", "codex.logs"),
    ] {
        assert_eq!(
            primary(&res, &c, &format!("/Users/u/.codex/{path}")),
            Some((rule, Recognized, true)),
            "{path}"
        );
    }
    // A user skill is the user's skills directory, not the bundled one.
    assert_eq!(
        primary(&res, &c, "/Users/u/.codex/skills/mine").map(|p| p.0),
        Some("codex.skills")
    );
    // SQLite auxiliary files are not the database: they keep the generic
    // home label (unknown role), never the database's.
    assert_eq!(
        primary(&res, &c, "/Users/u/.codex/state_5.sqlite-wal").map(|p| p.0),
        Some("codex.home")
    );
}

#[test]
fn codex_layouts_need_the_documented_kind_and_anchor() {
    // Negative controls: a directory where a file is documented, a file
    // where a directory is documented, a symbolic link, and the same names
    // outside any registered location.
    let mut fx = Fx::new(HOME);
    fx.file(b".codex/state_5.sqlite/x", 1)
        .file(b".codex/cache", 1)
        .symlink(b".codex/tmp")
        .file(b"elsewhere/shell_snapshots/s.sh", 1)
        .file(b"elsewhere/models_cache.json", 1);
    let res = fx.build();
    let c = run(&res);
    assert_eq!(
        primary(&res, &c, "/Users/u/.codex/state_5.sqlite").map(|p| p.0),
        Some("codex.home")
    );
    assert_eq!(
        primary(&res, &c, "/Users/u/.codex/cache").map(|p| p.0),
        Some("codex.home")
    );
    assert_ne!(
        primary(&res, &c, "/Users/u/.codex/tmp").map(|p| p.0),
        Some("codex.tmp")
    );
    assert_eq!(
        primary(&res, &c, "/Users/u/elsewhere/shell_snapshots"),
        None
    );
    assert_eq!(
        primary(&res, &c, "/Users/u/elsewhere/models_cache.json"),
        None
    );
}

#[test]
fn claude_code_config_dir_memory_and_running_sessions() {
    let mut fx = Fx::new(HOME);
    fx.file(b".claude/.claude.json", 1)
        .file(b".claude/projects/-w-app/s.jsonl", 10)
        .file(b".claude/projects/-w-app/memory/MEMORY.md", 1)
        .file(b".claude/sessions/123.json", 1)
        .file(b".claude.json", 1);
    let res = fx.build();
    let c = run(&res);
    assert_eq!(
        primary(&res, &c, "/Users/u/.claude/.claude.json"),
        Some(("claude.home", Inferred, false))
    );
    assert_eq!(
        primary(&res, &c, "/Users/u/.claude.json"),
        Some(("claude.global-config", Recognized, true))
    );
    assert_eq!(
        primary(&res, &c, "/Users/u/.claude/projects/-w-app/memory"),
        Some(("claude.auto-memory", Recognized, true))
    );
    assert_eq!(
        primary(
            &res,
            &c,
            "/Users/u/.claude/projects/-w-app/memory/MEMORY.md"
        ),
        Some(("claude.auto-memory", Inferred, false))
    );
    // The transcript beside it stays a session transcript.
    assert_eq!(
        primary(&res, &c, "/Users/u/.claude/projects/-w-app/s.jsonl").map(|p| p.0),
        Some("claude.sessions")
    );
    assert_eq!(
        primary(&res, &c, "/Users/u/.claude/sessions"),
        Some(("claude.running-sessions", Recognized, true))
    );
}

#[test]
fn claude_code_new_layouts_negative_controls() {
    let mut fx = Fx::new(HOME);
    // `memory` as a file, one level too deep, and a symlinked `sessions`.
    fx.file(b".claude/projects/-w-app/memory", 1)
        .file(b".claude/projects/-w-app/sub/memory/M.md", 1)
        .symlink(b".claude/sessions")
        .file(b"proj/memory/M.md", 1);
    let res = fx.build();
    let c = run(&res);
    assert_eq!(
        primary(&res, &c, "/Users/u/.claude/projects/-w-app/memory").map(|p| p.0),
        Some("claude.sessions")
    );
    assert_eq!(
        primary(&res, &c, "/Users/u/.claude/projects/-w-app/sub/memory").map(|p| p.0),
        Some("claude.sessions")
    );
    assert_ne!(
        primary(&res, &c, "/Users/u/.claude/sessions").map(|p| p.0),
        Some("claude.running-sessions")
    );
    assert_eq!(primary(&res, &c, "/Users/u/proj/memory"), None);
}

#[test]
fn depth_first_ids_give_the_same_labels() {
    let mut fx = Fx::new(HOME);
    fx.file(b".claude/projects/p/memory/M.md", 1)
        .file(b".codex/skills/.system/s/SKILL.md", 1)
        .file(b"a/Cargo.toml", 1)
        .file(b"a/target/CACHEDIR.TAG", 1)
        .file(b"a/target/debug/x", 9)
        .file(b"b/package.json", 1)
        .file(b"b/node_modules/.bin/y", 2);
    let (r1, r2) = (fx.build(), fx.build_depth_first());
    let (c1, c2) = (run(&r1), run(&r2));
    let mut moved = 0;
    for i in 0..r1.len() {
        let id = NodeId::from_index(i);
        let p = r1.node(id).path();
        let id2 = find_node(&r2, p.as_os_str().as_encoded_bytes()).unwrap();
        moved += usize::from(id2 != id);
        let a = c1
            .primary(&r1, id)
            .unwrap()
            .map(|e| (e.rule().id, e.confidence));
        let b = c2
            .primary(&r2, id2)
            .unwrap()
            .map(|e| (e.rule().id, e.confidence));
        assert_eq!(a, b, "{}", p.display());
    }
    assert!(
        moved > 0,
        "the depth-first layout must assign different ids"
    );
}

#[test]
fn rust_target_needs_cargo_toml_beside_it() {
    let mut fx = Fx::new(HOME);
    fx.file(b"work/a/Cargo.toml", 1)
        .file(b"work/a/src/main.rs", 2)
        .file(b"work/a/target/debug/app", 500)
        // A directory called `target` with nothing that explains it.
        .file(b"work/b/target/x", 400)
        .file(b"work/b/notes.txt", 1);
    let res = fx.build();
    let c = run(&res);
    assert_eq!(
        primary(&res, &c, "/Users/u/work/a/target").map(|p| (p.0, p.1)),
        Some(("rust.target", Confidence::Inferred))
    );
    assert_eq!(
        primary(&res, &c, "/Users/u/work/a/target/debug/app").map(|p| (p.0, p.2)),
        Some(("rust.target", false))
    );
    assert_eq!(primary(&res, &c, "/Users/u/work/b/target"), None);
    assert_eq!(primary(&res, &c, "/Users/u/work/b/target/x"), None);
    assert_eq!(
        primary(&res, &c, "/Users/u/work/a").map(|p| p.0),
        Some("project.rust")
    );
}

#[test]
fn rust_target_with_cargo_signature_files_is_recognized() {
    let mut fx = Fx::new(HOME);
    fx.file(b"w/Cargo.toml", 1)
        .file(b"w/target/CACHEDIR.TAG", 1)
        .file(b"w/target/debug/x", 5);
    let res = fx.build();
    let c = run(&res);
    assert_eq!(
        primary(&res, &c, "/Users/u/w/target"),
        Some(("rust.target", Confidence::Recognized, true))
    );
}

#[test]
fn conflicting_markers_make_the_artifact_ambiguous() {
    let mut fx = Fx::new(HOME);
    fx.file(b"mix/Cargo.toml", 1)
        .file(b"mix/pom.xml", 1)
        .file(b"mix/target/blob", 100);
    let res = fx.build();
    let c = run(&res);
    let e = c
        .effective(&res, node(&res, "/Users/u/mix/target"))
        .unwrap();
    let p = e.primary.unwrap();
    assert_eq!(p.confidence, Confidence::Ambiguous);
    let mut all: Vec<_> = std::iter::once(p)
        .chain(e.also.iter().copied())
        .map(|e| e.rule().id)
        .collect();
    all.sort_unstable();
    assert_eq!(all, ["jvm.maven-target", "rust.target"]);
    // The conflict is deterministic: same primary on a rebuild.
    let again = run(&res)
        .primary(&res, node(&res, "/Users/u/mix/target"))
        .unwrap()
        .unwrap();
    assert_eq!(again.rule, p.rule);
}

#[test]
fn node_modules_by_evidence() {
    let mut fx = Fx::new(HOME);
    fx.file(b"p/package.json", 1)
        .file(b"p/node_modules/.package-lock.json", 1)
        .file(b"p/node_modules/dep/index.js", 30)
        .file(b"q/node_modules/dep/index.js", 30);
    let res = fx.build();
    let c = run(&res);
    assert_eq!(
        primary(&res, &c, "/Users/u/p/node_modules"),
        Some(("node.node-modules", Confidence::Recognized, true))
    );
    // Name alone is a hint, flagged as such.
    assert_eq!(
        primary(&res, &c, "/Users/u/q/node_modules"),
        Some(("node.node-modules-unanchored", Confidence::Ambiguous, true))
    );
}

#[test]
fn generic_names_are_never_classified_alone() {
    let mut fx = Fx::new(HOME);
    for n in [
        "target", "build", "dist", "cache", "out", "tmp", "bin", "logs", "coverage", ".cache",
    ] {
        fx.file(format!("lone/{n}/f").as_bytes(), 10);
    }
    let res = fx.build();
    let c = run(&res);
    for n in [
        "target", "build", "dist", "cache", "out", "tmp", "bin", "logs", "coverage", ".cache",
    ] {
        assert_eq!(
            primary(&res, &c, &format!("/Users/u/lone/{n}")),
            None,
            "{n}"
        );
    }
}

#[test]
fn gradle_build_needs_gradle_markers() {
    let mut fx = Fx::new(HOME);
    fx.file(b"g/build.gradle.kts", 1)
        .file(b"g/build/classes/x.class", 10)
        .file(b"h/build/out", 10);
    let res = fx.build();
    let c = run(&res);
    assert_eq!(
        primary(&res, &c, "/Users/u/g/build").map(|p| p.0),
        Some("jvm.gradle-build")
    );
    assert_eq!(primary(&res, &c, "/Users/u/h/build"), None);
}

#[test]
fn signature_rules_recognize_by_the_tools_own_files() {
    let mut fx = Fx::new(HOME);
    fx.file(b"e/venv/pyvenv.cfg", 1)
        .file(b"e/venv/lib/x.py", 9)
        .file(b"e/other/lib/x.py", 9)
        .file(b"b/out/CMakeCache.txt", 2)
        .dir(b"b/out/CMakeFiles")
        .file(b"b/only-cache/CMakeCache.txt", 2);
    let res = fx.build();
    let c = run(&res);
    assert_eq!(
        primary(&res, &c, "/Users/u/e/venv"),
        Some(("python.venv", Confidence::Recognized, true))
    );
    assert_eq!(primary(&res, &c, "/Users/u/e/other"), None);
    assert_eq!(
        primary(&res, &c, "/Users/u/b/out").map(|p| p.0),
        Some("cpp.cmake-build")
    );
    // One of two signature files is not enough.
    assert_eq!(primary(&res, &c, "/Users/u/b/only-cache"), None);
}

#[test]
fn registered_locations_and_layouts() {
    let mut fx = Fx::new(HOME);
    fx.file(b".cargo/registry/cache/x/y.crate", 20)
        .file(b".cargo/bin/tool", 10)
        .file(b".cargo/credentials.toml", 1)
        .file(b".rustup/toolchains/stable/bin/rustc", 50)
        .file(b".npm/_cacache/content", 30)
        .file(b"Library/Caches/com.example/data", 5)
        .file(b"Library/Developer/Xcode/DerivedData/App-x/Build/a.o", 60);
    let res = fx.build();
    let c = run(&res);
    let get = |p: &str| primary(&res, &c, p).map(|p| p.0);
    assert_eq!(get("/Users/u/.cargo/registry"), Some("rust.registry"));
    assert_eq!(
        get("/Users/u/.cargo/registry/cache/x/y.crate"),
        Some("rust.registry")
    );
    assert_eq!(get("/Users/u/.cargo/bin"), Some("rust.bin"));
    assert_eq!(
        get("/Users/u/.cargo/credentials.toml"),
        Some("rust.cargo-credentials")
    );
    assert_eq!(
        get("/Users/u/.rustup/toolchains/stable/bin/rustc"),
        Some("rust.toolchains")
    );
    assert_eq!(get("/Users/u/.npm"), Some("node.npm-cache"));
    assert_eq!(
        get("/Users/u/Library/Caches/com.example/data"),
        Some("macos.app-caches")
    );
    assert_eq!(
        get("/Users/u/Library/Developer/Xcode/DerivedData/App-x/Build/a.o"),
        Some("apple.derived-data")
    );
}

#[test]
fn locations_without_a_scanned_anchor_label_nothing() {
    // The registry says where `.cargo` is, but this scan does not contain it:
    // absence from the scan is not evidence about the disk.
    let mut fx = Fx::new(b"/Users/u/work");
    fx.file(b"a.txt", 1);
    let res = fx.build();
    let c = run(&res);
    assert_eq!(c.direct_len(), 0);
}

#[test]
fn project_markers_inside_opaque_stores_do_not_create_projects() {
    let mut fx = Fx::new(HOME);
    fx.file(b".cargo/registry/src/idx/serde-1/Cargo.toml", 1)
        .file(b".cargo/registry/src/idx/serde-1/target/x", 9)
        .file(b"p/package.json", 1)
        .file(b"p/node_modules/dep/package.json", 1)
        .file(b"p/node_modules/dep/node_modules/z/index.js", 3);
    let res = fx.build();
    let c = run(&res);
    assert_eq!(
        primary(&res, &c, "/Users/u/.cargo/registry/src/idx/serde-1").map(|p| p.0),
        Some("rust.registry")
    );
    assert_eq!(
        primary(&res, &c, "/Users/u/.cargo/registry/src/idx/serde-1/target").map(|p| p.0),
        Some("rust.registry")
    );
    assert_eq!(
        primary(&res, &c, "/Users/u/p/node_modules/dep/node_modules").map(|p| p.0),
        Some("node.node-modules")
    );
}

#[test]
fn nested_projects_and_monorepos() {
    let mut fx = Fx::new(HOME);
    fx.file(b"mono/package.json", 1)
        .file(b"mono/pnpm-workspace.yaml", 1)
        .file(b"mono/node_modules/.pnpm/x/y", 40)
        .file(b"mono/crates/core/Cargo.toml", 1)
        .file(b"mono/crates/core/target/debug/z", 90)
        .file(b"mono/packages/web/package.json", 1)
        .file(b"mono/packages/web/node_modules/.bin/vite", 11);
    let res = fx.build();
    let c = run(&res);
    let get = |p: &str| primary(&res, &c, p).map(|p| p.0);
    assert_eq!(get("/Users/u/mono/node_modules"), Some("node.node-modules"));
    assert_eq!(get("/Users/u/mono/crates/core/target"), Some("rust.target"));
    assert_eq!(
        get("/Users/u/mono/packages/web/node_modules"),
        Some("node.node-modules")
    );
    assert_eq!(get("/Users/u/mono/crates/core"), Some("project.rust"));
    // `mono` has two markers: the first in table order decides, deterministically.
    assert_eq!(get("/Users/u/mono"), Some("project.node"));
}

#[test]
fn complementary_labels_from_independent_layers() {
    // A Rust project inside Claude Code's agent worktree directory: the
    // worktree location and the build output both hold, as separate
    // layers, and neither erases the other.
    let mut fx = Fx::new(HOME);
    fx.file(b"app/.claude/worktrees/w1/Cargo.toml", 1)
        .file(b"app/.claude/worktrees/w1/target/debug/b", 70)
        .file(b"app/Cargo.toml", 1);
    let res = fx.build();
    let c = run(&res);
    let t = ids(&res, &c, "/Users/u/app/.claude/worktrees/w1/target");
    assert_eq!(t[0], "rust.target", "{t:?}");
    assert!(t.contains(&"claude.project-worktrees"), "{t:?}");
    let p = c
        .effective(&res, node(&res, "/Users/u/app/.claude/worktrees/w1/target"))
        .unwrap()
        .primary
        .unwrap();
    // Direct evidence wins over inherited evidence.
    assert!(p.is_direct());
}

#[test]
fn direct_versus_inherited_provenance() {
    let mut fx = Fx::new(HOME);
    fx.file(b"w/Cargo.toml", 1)
        .file(b"w/target/debug/deps/x.rlib", 9);
    let res = fx.build();
    let c = run(&res);
    let leaf = node(&res, "/Users/u/w/target/debug/deps/x.rlib");
    let e = c.primary(&res, leaf).unwrap().unwrap();
    match e.via {
        Via::Inherited { from, distance } => {
            assert_eq!(from, node(&res, "/Users/u/w/target"));
            assert_eq!(distance, 3);
        }
        Via::Direct => panic!("expected inherited"),
    }
    assert_eq!(e.provider(leaf), node(&res, "/Users/u/w/target"));
    assert!(
        c.primary(&res, node(&res, "/Users/u/w/target"))
            .unwrap()
            .unwrap()
            .is_direct()
    );
    // Inherited never reads as stronger than inferred.
    assert!(e.confidence >= Confidence::Inferred);
}

#[test]
fn non_utf8_names_are_matched_by_bytes() {
    let mut fx = Fx::new(HOME);
    fx.file(b"w/Cargo.toml", 1)
        .file(b"w/target/\xff\xfe/blob", 9)
        .file(b"\xc3\x28/Cargo.toml", 1)
        .file(b"\xc3\x28/target/x", 1)
        // Precomposed vs decomposed spellings are different names.
        .file("w2/caf\u{e9}/package.json".as_bytes(), 1);
    let res = fx.build();
    let c = run(&res);
    let id = res
        .node(node(&res, "/Users/u/w/target"))
        .child(b"\xff\xfe")
        .unwrap();
    assert_eq!(
        c.primary(&res, id).unwrap().map(|e| e.rule().id),
        Some("rust.target")
    );
    let weird = res.node(node(&res, "/Users/u")).child(b"\xc3\x28").unwrap();
    let t = res.node(weird).child(b"target").unwrap();
    assert_eq!(
        c.primary(&res, t).unwrap().map(|e| e.rule().id),
        Some("rust.target")
    );
}

#[test]
fn symbolic_links_are_not_followed_or_labelled_as_directories() {
    let mut fx = Fx::new(HOME);
    fx.file(b"w/Cargo.toml", 1)
        .symlink(b"w/target")
        .file(b"v/Cargo.toml", 1)
        .dir(b"v/real")
        .symlink(b"v/real/Cargo.toml");
    let res = fx.build();
    let c = run(&res);
    // A symlink named `target` is not a build directory (and nothing below
    // it exists in the scan to inherit).
    let t = node(&res, "/Users/u/w/target");
    let direct = c.primary(&res, t).unwrap();
    assert!(
        direct.is_none()
            || direct.unwrap().rule().id != "rust.target"
            || res.node(t).kind() == FsKind::Dir
    );
    // A symlink called Cargo.toml still marks the directory by name only if
    // it exists: the engine does not resolve it, and creates no project
    // from content it never reads. It is a name in the scan, as any other.
    assert!(c.direct_len() >= 1);
}

#[test]
fn partial_and_skipped_subtrees_keep_their_uncertainty() {
    let mut fx = Fx::new(HOME);
    fx.file(b"w/Cargo.toml", 1)
        // Listing of `target` failed: it exists but its contents are unknown.
        .dir(b"w/target")
        .state(b"w/target", State::Unreadable)
        // Excluded by policy: present, not measured.
        .dir(b"w/vendor")
        .state(b"w/vendor", State::Excluded);
    let res = fx.build();
    let c = run(&res);
    // The marker beside `target` is enough evidence for the directory,
    // whatever its contents.
    assert_eq!(
        primary(&res, &c, "/Users/u/w/target").map(|p| p.0),
        Some("rust.target")
    );
    let s = Summary::compute(&res, &c, &cancel_never).unwrap();
    assert!(s.incomplete());
    let g = s.groups(GroupBy::Ecosystem);
    let rust = g.iter().find(|g| g.key == "rust").unwrap();
    assert!(
        rust.exclusive.lower_bound(),
        "an unreadable artifact is a lower bound"
    );
    assert_eq!(rust.exclusive.incomplete, 1);
}

#[test]
fn a_marker_in_an_unlisted_directory_proves_nothing() {
    // `w` was not listed (unreadable): `target` is in the scan only if it
    // was listed at some other point; here nothing below `w` exists.
    let mut fx = Fx::new(HOME);
    fx.dir(b"w").state(b"w", State::Unreadable);
    let res = fx.build();
    let c = run(&res);
    assert_eq!(primary(&res, &c, "/Users/u/w"), None);
}

#[test]
fn hostile_names_do_not_confuse_matching() {
    let mut fx = Fx::new(HOME);
    fx.file(b"w/Cargo.toml", 1)
        .file(b"w/target/\x1b[2J\n\rline/x", 3)
        .file(b"w/Cargo.toml\x00/x", 1)
        .file(b"w/Cargo.toml.bak", 1);
    let res = fx.build();
    let c = run(&res);
    assert_eq!(
        primary(&res, &c, "/Users/u/w/target").map(|p| p.0),
        Some("rust.target")
    );
    // Names that merely contain a marker are not markers.
    let mut fx = Fx::new(HOME);
    fx.file(b"w/Cargo.toml.bak", 1).file(b"w/target/x", 1);
    let res = fx.build();
    let c = run(&res);
    assert_eq!(primary(&res, &c, "/Users/u/w/target"), None);
}

#[test]
fn case_is_not_folded() {
    let mut fx = Fx::new(HOME);
    fx.file(b"w/cargo.toml", 1).file(b"w/target/x", 1);
    let res = fx.build();
    let c = run(&res);
    assert_eq!(primary(&res, &c, "/Users/u/w/target"), None);
}

// ---------------------------------------------------------------------
// Index

#[test]
fn effective_agrees_with_the_summary_walk_on_every_entry() {
    let mut fx = Fx::new(HOME);
    fx.file(b".claude/projects/a/s.jsonl", 10)
        .file(b".claude/mystery/x", 1)
        .file(b".cargo/registry/src/i/c-1/Cargo.toml", 4)
        .file(b"mono/package.json", 1)
        .file(b"mono/node_modules/d/index.js", 8)
        .file(b"mono/crates/c/Cargo.toml", 1)
        .file(b"mono/crates/c/target/CACHEDIR.TAG", 1)
        .file(b"mono/crates/c/target/debug/x", 8)
        .file(b"mix/Cargo.toml", 1)
        .file(b"mix/pom.xml", 1)
        .file(b"mix/target/z", 3)
        .file(b"random/a/b/c", 5);
    let res = fx.build();
    let c = run(&res);
    let mut seen = 0;
    let slots = summary::walk(&res, &c, &cancel_never, |v, _| {
        seen += 1;
        let e = c.effective(&res, v.node).unwrap();
        assert_eq!(
            e.primary,
            v.primary,
            "{}",
            res.node(v.node).path().display()
        );
        true
    });
    assert!(slots.is_ok());
    assert_eq!(seen, res.len());
}

#[test]
fn index_is_sparse_and_sorted() {
    let mut fx = Fx::new(HOME);
    for i in 0..200 {
        fx.file(format!("bulk/d{i}/f").as_bytes(), 1);
    }
    fx.file(b"p/Cargo.toml", 1).file(b"p/target/x", 1);
    let res = fx.build();
    let c = run(&res);
    assert!(c.direct_len() <= 3, "only labelled entries are stored");
    assert!(c.belongs_to(&res));
    assert_eq!(c.generation(), 1);
    assert!(c.directs().windows(2).all(|w| w[0].node < w[1].node));
    assert!(c.memory_usage().total() <= 16 * 4 + 64);
}

/// A classification, a summary and an analysis belong to exactly the scan
/// result they were computed from (docs/architecture.md, *Scan identity*):
/// not to another result with the same number of entries, the same root
/// paths, the same caller generation or the same contents built in another
/// order (Task 4a, A5).
#[test]
fn derived_data_is_bound_to_one_scan_result() {
    let build = |extra: bool| {
        let mut fx = Fx::new(HOME);
        fx.file(b"p/Cargo.toml", 1)
            .file(b"p/target/CACHEDIR.TAG", 1)
            .file(b"p/target/x", if extra { 2 } else { 1 });
        fx
    };
    let a = build(false).build();
    // Same paths and count, a different observation (another size).
    let b = build(true).build();
    // Same everything, built again: still another result.
    let a2 = build(false).build();
    // Same contents, other node assignment.
    let a3 = build(false).build_depth_first();
    assert_eq!(a.len(), b.len());
    assert_eq!(a.len(), a2.len());
    let ca = classify(&a, &locations(), 7, &cancel_never).unwrap();
    for other in [&b, &a2, &a3] {
        assert!(!ca.belongs_to(other));
        // A classification of the other result with the same (reused)
        // generation number is still not this result's.
        let co = classify(other, &locations(), 7, &cancel_never).unwrap();
        assert_eq!(co.generation(), ca.generation());
        assert!(!co.belongs_to(&a));
        assert_eq!(
            Summary::compute(&a, &co, &cancel_never).err(),
            Some(ComputeError::Mismatch)
        );
        assert_eq!(
            unclassified_locations(&a, &co, 0, &cancel_never).err(),
            Some(ComputeError::Mismatch)
        );
        let sum_o = Summary::compute(other, &co, &cancel_never).unwrap();
        assert!(!sum_o.belongs_to(&a));
    }
    // Negative control: the result's own derived data.
    assert!(ca.belongs_to(&a));
    let sa = Summary::compute(&a, &ca, &cancel_never).unwrap();
    assert!(sa.belongs_to(&a));
    let an = Analysis::compute(&a, &locations(), 7, &cancel_never).unwrap();
    assert!(an.belongs_to(&a));
    assert!(!an.belongs_to(&a2));
}

/// Valid sharing keeps the binding: a result shared through an `Arc`, a
/// cloned classification or summary, and the result after `with_timing`
/// (Task 4a, A6).
#[test]
fn shared_and_cloned_representations_keep_their_binding() {
    use std::sync::Arc;
    let mut fx = Fx::new(HOME);
    fx.file(b"p/Cargo.toml", 1).file(b"p/target/x", 1);
    let res = fx.build();
    let c = run(&res);
    let s = Summary::compute(&res, &c, &cancel_never).unwrap();
    let (c2, s2) = (c.clone(), s.clone());
    let id = res.identity().clone();
    let res = res.with_timing(std::time::SystemTime::UNIX_EPOCH, std::time::Duration::ZERO);
    assert_eq!(res.identity(), &id);
    let shared = Arc::new(res);
    let other_handle = Arc::clone(&shared);
    for r in [&*shared, &*other_handle] {
        assert!(c.belongs_to(r) && c2.belongs_to(r));
        assert!(s.belongs_to(r) && s2.belongs_to(r));
    }
    assert_eq!(c2.scan(), shared.identity());
    // The identity says nothing observable about the result.
    assert_eq!(format!("{:?}", shared.identity()), "ScanIdentity");
}

#[test]
fn classification_is_independent_of_insertion_order() {
    // Same tree built from files listed in different orders.
    let files: Vec<(&[u8], u64)> = vec![
        (b"a/Cargo.toml", 1),
        (b"a/target/CACHEDIR.TAG", 1),
        (b"a/target/debug/x", 9),
        (b"b/package.json", 1),
        (b"b/node_modules/.bin/y", 2),
        (b".claude/projects/p/s", 3),
    ];
    let mut forward = Fx::new(HOME);
    for (p, s) in &files {
        forward.file(p, *s);
    }
    let mut backward = Fx::new(HOME);
    for (p, s) in files.iter().rev() {
        backward.file(p, *s);
    }
    let (r1, r2) = (forward.build(), backward.build());
    let (c1, c2) = (run(&r1), run(&r2));
    assert_eq!(c1.direct_len(), c2.direct_len());
    for i in 0..r1.len() {
        let id = NodeId::from_index(i);
        let p1 = r1.node(id).path();
        let a = c1
            .primary(&r1, id)
            .unwrap()
            .map(|e| (e.rule().id, e.confidence, e.is_direct()));
        let id2 = find_node(&r2, p1.as_os_str().as_encoded_bytes()).unwrap();
        let b = c2
            .primary(&r2, id2)
            .unwrap()
            .map(|e| (e.rule().id, e.confidence, e.is_direct()));
        assert_eq!(a, b, "{}", p1.display());
    }
}

#[test]
fn cancellation_returns_nothing() {
    let mut fx = Fx::new(HOME);
    for i in 0..5_000 {
        fx.file(format!("d{i}/f").as_bytes(), 1);
    }
    check_cancellation(&fx.build());
}

#[test]
fn cancellation_at_first_walk_checkpoint() {
    let mut fx = Fx::new(HOME);
    // The walk processes leaves inline. Root + 4094 leaves puts the first
    // queued directory at visit 4096, with another still on the stack.
    for i in 0..4094 {
        fx.dir(format!("d{i}").as_bytes());
    }
    fx.file(b"pending/a", 1).file(b"remaining/b", 1);
    check_cancellation(&fx.build());
}

fn check_cancellation(res: &ScanResult) {
    assert!(classify(res, &locations(), 1, &|| true).is_none());
    let c = classify(res, &locations(), 1, &cancel_never).unwrap();
    assert!(c.build_stats().directories >= 4096);

    // Guard against accidentally moving the cancellation to a later phase.
    let mut visits = 0;
    let walk = summary::walk(res, &c, &|| true, |_, _| {
        visits += 1;
        true
    });
    assert_eq!(walk.err(), Some(ComputeError::Cancelled));
    assert_eq!(visits, 4096);
    assert!(visits < res.len());
    assert_eq!(
        Summary::compute(res, &c, &|| true).err(),
        Some(ComputeError::Cancelled)
    );
    assert_eq!(
        unclassified_locations(res, &c, 0, &|| true).err(),
        Some(ComputeError::Cancelled)
    );
}

#[test]
fn find_node_is_exact() {
    let mut fx = Fx::new(HOME);
    fx.file(b"a/b", 1);
    let res = fx.build();
    assert!(find_node(&res, b"/Users/u/a/b").is_some());
    assert!(find_node(&res, b"/Users/u/a//b/").is_some());
    assert!(find_node(&res, b"/Users/U/a/b").is_none());
    assert!(find_node(&res, b"/Users/u/a/b/c").is_none());
    assert!(find_node(&res, b"/Users").is_none());
    assert!(find_node(&res, b"relative").is_none());
}

// ---------------------------------------------------------------------
// Accounting

fn busy_fixture() -> ScanResult {
    let mut fx = Fx::new(HOME);
    fx.file(b".claude/projects/a/s.jsonl", 1000)
        .file(b".claude/mystery/x", 11)
        .file(b".cargo/registry/cache/c.crate", 5000)
        .file(b"mono/package.json", 3)
        .file(b"mono/node_modules/d/index.js", 800)
        .file(b"mono/crates/c/Cargo.toml", 2)
        .file(b"mono/crates/c/target/CACHEDIR.TAG", 1)
        .file(b"mono/crates/c/target/debug/x", 9000)
        .file(b"mono/crates/c/src/lib.rs", 40)
        .file(b"mix/Cargo.toml", 1)
        .file(b"mix/pom.xml", 1)
        .file(b"mix/target/z", 30)
        .file(b"random/a/b/c", 55)
        .file(b"Library/Caches/com.x/d", 77);
    fx.build()
}

#[test]
fn groups_partition_the_scan_totals() {
    let res = busy_fixture();
    let c = run(&res);
    let s = Summary::compute(&res, &c, &cancel_never).unwrap();
    let t = res.totals();
    let a = s.attributed();
    assert_eq!(
        (a.allocated, a.logical, a.unique),
        (t.allocated, t.logical, t.unique)
    );
    for by in GroupBy::ALL {
        let groups = s.groups(by);
        let mut alloc = s.unclassified().allocated;
        let mut unique = s.unclassified().unique;
        let mut entries = s.unclassified().entries;
        for g in &groups {
            alloc += g.exclusive.allocated;
            unique += g.exclusive.unique;
            entries += g.exclusive.entries;
        }
        assert_eq!(alloc, t.allocated, "{by:?}");
        assert_eq!(unique, t.unique, "{by:?}");
        assert_eq!(entries, a.entries, "{by:?}");
    }
    assert!(!s.incomplete());
}

#[test]
fn nested_artifacts_are_not_counted_twice() {
    let res = busy_fixture();
    let c = run(&res);
    let s = Summary::compute(&res, &c, &cancel_never).unwrap();
    // `mono/crates/c/target` (Rust build) sits inside the `mono` project
    // (Node) and the `c` project (Rust): its bytes belong to one group.
    let kind = s.groups(GroupBy::Kind);
    let build = kind.iter().find(|g| g.key == "build").unwrap();
    // 64 (dir) + 1 + 64 (debug dir) + 9000 + the ambiguous `mix/target` build
    // is attributed by its own, ambiguous, label.
    assert!(build.exclusive.allocated > 9000);
    // Inclusive figures of a group never exceed the scan total.
    for by in GroupBy::ALL {
        for g in s.groups(by) {
            assert!(g.inclusive_allocated <= s.totals().allocated);
        }
    }
    // Every artifact root's exclusive bytes are within its inclusive bytes.
    for r in s.artifacts() {
        assert!(
            r.exclusive.allocated <= r.inclusive.allocated,
            "{:?}",
            r.node
        );
    }
}

#[test]
fn inclusive_sums_only_outermost_roots_of_a_group() {
    let mut fx = Fx::new(HOME);
    fx.file(b"w/package.json", 1)
        .file(b"w/node_modules/a/package.json", 10)
        .file(b"w/node_modules/a/node_modules/b/index.js", 100);
    let res = fx.build();
    let c = run(&res);
    let s = Summary::compute(&res, &c, &cancel_never).unwrap();
    let eco = s.groups(GroupBy::Location);
    let nm = eco.iter().find(|g| g.key == "node.node-modules").unwrap();
    let root = node(&res, "/Users/u/w/node_modules");
    assert_eq!(nm.inclusive_allocated, res.node(root).stats().allocated);
    assert_eq!(nm.exclusive.allocated, res.node(root).stats().allocated);
}

#[test]
fn structural_roots_do_not_hide_artifacts_from_inclusive_figures() {
    // The project directory is a Rust root of its own (a structural kind);
    // `target` below it is the artifact the group's inclusive figure counts.
    let mut fx = Fx::new(HOME);
    fx.file(b"w/Cargo.toml", 1)
        .file(b"w/src/main.rs", 1)
        .file(b"w/target/CACHEDIR.TAG", 1)
        .file(b"w/target/debug/app", 5_000);
    let res = fx.build();
    let c = run(&res);
    let s = Summary::compute(&res, &c, &cancel_never).unwrap();
    let rust = s
        .groups(GroupBy::Ecosystem)
        .into_iter()
        .find(|g| g.key == "rust")
        .unwrap();
    let target = node(&res, "/Users/u/w/target");
    assert_eq!(rust.artifacts, 1);
    assert_eq!(rust.inclusive_allocated, res.node(target).stats().allocated);
}

#[test]
fn hard_links_across_groups_follow_scan_attribution() {
    let mut fx = Fx::new(HOME);
    fx.file(b"w/Cargo.toml", 1)
        .link(b"w/target/blob", 777, 4096)
        .link(b"other/blob", 777, 4096);
    let res = fx.build();
    let c = run(&res);
    let s = Summary::compute(&res, &c, &cancel_never).unwrap();
    let t = res.totals();
    // Allocated counts both paths (as du), unique only one of them.
    let a = s.attributed();
    assert_eq!(a.allocated, t.allocated);
    assert_eq!(a.unique, t.unique);
    assert!(t.unique < t.allocated);
    // The unique bytes are in the group of the first path in scan order.
    let rust = s
        .groups(GroupBy::Ecosystem)
        .into_iter()
        .find(|g| g.key == "rust")
        .unwrap();
    let first_is_rust = res.node(node(&res, "/Users/u/other/blob")).counted();
    assert_eq!(rust.exclusive.unique >= 4096, !first_is_rust);
    assert_eq!(a.unique, t.unique);
}

#[test]
fn incomplete_scans_stay_lower_bounds() {
    let mut fx = Fx::new(HOME);
    fx.file(b"w/Cargo.toml", 1)
        .file(b"w/target/a", 10)
        .dir(b"w/target/locked")
        .state(b"w/target/locked", State::Unreadable)
        .dir(b"u/deep")
        .state(b"u", State::Unreadable);
    let res = fx.build();
    let c = run(&res);
    let s = Summary::compute(&res, &c, &cancel_never).unwrap();
    assert!(s.incomplete());
    assert!(
        s.groups(GroupBy::Kind)
            .iter()
            .any(|g| g.exclusive.lower_bound())
    );
    assert!(s.unclassified().entries > 0);
    let a = s.attributed();
    assert_eq!(a.incomplete, res.totals().unreadable);
}

#[test]
fn skipped_entries_are_counted_as_skipped_not_as_empty() {
    let mut fx = Fx::new(HOME);
    fx.file(b"w/Cargo.toml", 1)
        .dir(b"w/target")
        .state(b"w/target", State::Excluded)
        .file(b"v/x", 4);
    let res = fx.build();
    let c = run(&res);
    let s = Summary::compute(&res, &c, &cancel_never).unwrap();
    assert_eq!(s.attributed().skipped, res.totals().skipped);
    assert!(res.totals().skipped >= 1);
}

#[test]
fn unclassified_discovery_omits_rows_that_are_a_rounding_error() {
    let mut fx = Fx::new(HOME);
    fx.file(b"big/huge.bin", 100_000_000);
    for i in 0..50 {
        fx.file(format!("small/f{i}").as_bytes(), 4096);
    }
    let res = fx.build();
    let c = run(&res);
    let rows = unclassified_locations(&res, &c, 0, &cancel_never).unwrap();
    // Each small file is far below 1/4096 of the unclassified bytes.
    assert!(
        rows.iter().all(|r| r.unclassified_allocated >= 24_000),
        "{}",
        rows.len()
    );
    assert_eq!(
        res.node(rows[0].node).path(),
        std::path::Path::new("/Users/u/big/huge.bin")
    );
}

#[test]
fn unclassified_discovery_points_at_the_dominant_directory() {
    let mut fx = Fx::new(HOME);
    fx.file(b"w/Cargo.toml", 1)
        .file(b"w/target/x", 10)
        .file(b"mystery/a/huge.bin", 100_000)
        .file(b"mystery/b/small", 100)
        .file(b"tiny/x", 5);
    let res = fx.build();
    let c = run(&res);
    let rows = unclassified_locations(&res, &c, 1000, &cancel_never).unwrap();
    assert!(!rows.is_empty());
    let top = &rows[0];
    // `mystery` and `mystery/a` are dominated by their child holding >= 90%
    // of the unclassified bytes: the row is the entry itself.
    assert_eq!(
        res.node(top.node).path(),
        std::path::Path::new("/Users/u/mystery/a/huge.bin")
    );
    for dominated in ["/Users/u/mystery", "/Users/u/mystery/a"] {
        let id = node(&res, dominated);
        assert!(rows.iter().all(|r| r.node != id), "{dominated}");
    }
    assert!(rows.iter().all(|r| r.unclassified_allocated >= 1000));
    // Deterministic order.
    let again = unclassified_locations(&res, &c, 1000, &cancel_never).unwrap();
    assert_eq!(rows, again);
}

#[test]
fn grouping_orders_largest_first_with_stable_ties() {
    let res = busy_fixture();
    let c = run(&res);
    let s = Summary::compute(&res, &c, &cancel_never).unwrap();
    for by in GroupBy::ALL {
        let g = s.groups(by);
        assert!(g.windows(2).all(|w| {
            w[0].exclusive.allocated > w[1].exclusive.allocated
                || (w[0].exclusive.allocated == w[1].exclusive.allocated && w[0].key < w[1].key)
        }));
    }
    let again = Summary::compute(&res, &c, &cancel_never).unwrap();
    assert_eq!(
        s.groups(GroupBy::Location)
            .iter()
            .map(|g| (g.key.clone(), g.exclusive))
            .collect::<Vec<_>>(),
        again
            .groups(GroupBy::Location)
            .iter()
            .map(|g| (g.key.clone(), g.exclusive))
            .collect::<Vec<_>>()
    );
}

// ---------------------------------------------------------------------
// Safety of the vocabulary

#[test]
fn nothing_in_the_vocabulary_makes_a_policy_claim() {
    const FORBIDDEN: &[&str] = &[
        "safe",
        "disposable",
        "delete",
        "remove",
        "reclaim",
        "stale",
        "unused",
        "junk",
        "clean",
        "trash",
    ];
    let mut words: Vec<String> = Vec::new();
    for e in Ecosystem::ALL {
        words.push(e.as_str().to_owned());
        words.push(e.label().to_owned());
    }
    for k in model::Kind::ALL {
        words.push(k.as_str().to_owned());
        words.push(k.label().to_owned());
    }
    for c in [
        Confidence::Recognized,
        Confidence::Inferred,
        Confidence::Ambiguous,
    ] {
        words.push(c.as_str().to_owned());
    }
    for w in words {
        let l = w.to_ascii_lowercase();
        for f in FORBIDDEN {
            assert!(!l.contains(f), "{w}");
        }
    }
}

// ---------------------------------------------------------------------
// Platforms

/// A Linux home with XDG layouts, editor data and folders that are
/// personal on macOS by name.
fn linux_home() -> Fx {
    let mut fx = Fx::new(LINUX_HOME);
    fx.file(b".cache/fontconfig/x", 3)
        .file(b".cache/JetBrains/IntelliJIdea2026.1/caches/c", 5)
        .file(b".cache/JetBrains/IntelliJIdea2026.1/log/idea.log", 2)
        .file(b".cache/ms-playwright/chromium/x", 4)
        .file(b".config/JetBrains/IntelliJIdea2026.1/options/x.xml", 1)
        .file(b".config/Code/User/settings.json", 1)
        .file(b".config/Code/Cache/data_0", 6)
        .file(b".config/Code/CachedData/abc/x", 6)
        .file(b".config/Code/CachedExtensionVSIXs/e.vsix", 6)
        .file(b".config/Code/logs/main.log", 1)
        .file(b".config/app/conf", 1)
        .file(b".local/share/JetBrains/IntelliJIdea2026.1/plugin/p.jar", 7)
        .file(b".local/share/app/db", 2)
        .file(b".local/state/app/history", 2)
        .file(b".vscode/extensions/ext-1.0/package.json", 1)
        .file(b".cargo/registry/cache/x.crate", 3)
        .file(b"Docs/report.txt", 4)
        .file(b"Bilder/a.png", 4)
        .file(b"Documents/notes.txt", 4)
        .file(b"Desktop/todo.txt", 1)
        .file(b"Library/Mobile Documents/x", 1);
    fx
}

#[test]
fn linux_rules_describe_a_linux_context() {
    let res = linux_home().build();
    let c = classify(&res, &linux_locations(), 1, &cancel_never).unwrap();
    let at = |p: &str| primary(&res, &c, &format!("/home/u/{p}"));
    assert_eq!(at(".cache"), Some(("linux.xdg-cache", Recognized, true)));
    assert_eq!(at(".config"), Some(("linux.xdg-config", Recognized, true)));
    assert_eq!(
        at(".local/share"),
        Some(("linux.xdg-data", Recognized, true))
    );
    assert_eq!(
        at(".local/state"),
        Some(("linux.xdg-state", Recognized, true))
    );
    assert_eq!(
        at(".cache/fontconfig/x"),
        Some(("linux.xdg-cache", Inferred, false))
    );
    assert_eq!(
        at(".cache/JetBrains"),
        Some(("ide.jetbrains-cache-xdg", Inferred, true))
    );
    assert_eq!(
        at(".cache/JetBrains/IntelliJIdea2026.1/log"),
        Some(("ide.jetbrains-logs-xdg", Inferred, true))
    );
    assert_eq!(
        at(".cache/ms-playwright"),
        Some(("testing.playwright-xdg", Recognized, true))
    );
    assert_eq!(
        at(".config/JetBrains"),
        Some(("ide.jetbrains-config-xdg", Inferred, true))
    );
    assert_eq!(
        at(".local/share/JetBrains"),
        Some(("ide.jetbrains-data-xdg", Inferred, true))
    );
    for (p, id) in [
        (".config/Code", "ide.vscode-data-xdg"),
        (".config/Code/Cache", "ide.vscode-cache-xdg"),
        (".config/Code/CachedData", "ide.vscode-cached-data-xdg"),
        (
            ".config/Code/CachedExtensionVSIXs",
            "ide.vscode-vsix-cache-xdg",
        ),
        (".config/Code/logs", "ide.vscode-logs-xdg"),
        (".vscode/extensions", "ide.vscode-extensions-linux"),
    ] {
        assert_eq!(at(p), Some((id, Inferred, true)), "{p}");
    }
    assert_eq!(
        at(".config/Code/User/settings.json"),
        Some(("ide.vscode-data-xdg", Inferred, false))
    );
    // Personal folders come only from user-dirs.dirs, under the names it
    // gives; an unresolved entry labels nothing.
    assert_eq!(
        at("Docs"),
        Some(("personal.xdg-documents", Recognized, true))
    );
    assert_eq!(
        at("Bilder"),
        Some(("personal.xdg-pictures", Recognized, true))
    );
    // Negative controls: the macOS names are not personal folders on
    // Linux, and macOS-only layouts do not fire.
    assert_eq!(at("Documents"), None);
    assert_eq!(at("Desktop"), None);
    assert_eq!(at("Library/Mobile Documents"), None);
    assert_eq!(at(".cargo/registry").map(|p| p.0), Some("rust.registry"));
    for i in 0..res.len() {
        if let Some(e) = c.primary(&res, NodeId::from_index(i)).unwrap() {
            assert_ne!(
                e.rule().only,
                Some(crate::platform::Platform::Darwin),
                "{}",
                e.rule().id
            );
        }
    }
}

#[test]
fn linux_temporary_directories_are_labelled() {
    for (root, id) in [(&b"/tmp"[..], "linux.tmp"), (b"/var/tmp", "linux.var-tmp")] {
        let mut fx = Fx::new(root);
        fx.file(b"f", 1);
        let res = fx.build();
        let c = classify(&res, &linux_locations(), 1, &cancel_never).unwrap();
        let p = std::str::from_utf8(root).unwrap();
        assert_eq!(primary(&res, &c, p), Some((id, Recognized, true)), "{p}");
    }
    // Negative control: the macOS rule for /var/tmp needs the macOS
    // registration, and the Linux one does not fire in a macOS context.
    let mut fx = Fx::new(b"/var/tmp");
    fx.file(b"f", 1);
    let res = fx.build();
    let mut mac = linux_locations();
    mac.platform = Some(crate::platform::Platform::Darwin);
    let c = classify(&res, &mac, 1, &cancel_never).unwrap();
    assert_eq!(primary(&res, &c, "/var/tmp"), None);
}

#[test]
fn platform_rules_fire_only_in_their_platform_context() {
    let res = linux_home().build();
    // The same tree and locations in a macOS context: macOS rules fire,
    // Linux rules do not.
    let mut mac = linux_locations();
    mac.platform = Some(crate::platform::Platform::Darwin);
    let c = classify(&res, &mac, 1, &cancel_never).unwrap();
    let at = |c: &Classification, p: &str| primary(&res, c, &format!("/home/u/{p}"));
    assert_eq!(
        at(&c, ".cache"),
        Some(("macos.unix-cache", Recognized, true))
    );
    assert_eq!(
        at(&c, ".cache/JetBrains").map(|p| p.0),
        Some("macos.unix-cache")
    );
    assert_eq!(at(&c, ".config"), None);
    assert_eq!(at(&c, "Docs"), None);
    assert_eq!(
        at(&c, "Documents"),
        Some(("personal.documents", Recognized, true))
    );
    assert_eq!(
        at(&c, ".vscode/extensions"),
        Some(("ide.vscode-extensions", Inferred, true))
    );
    // Platform-neutral rules fire in both.
    assert_eq!(
        at(&c, ".cache/ms-playwright").map(|p| p.0),
        Some("testing.playwright-xdg")
    );
    // A context without a platform fires no platform rule, and the
    // neutral rules still apply.
    let mut none = linux_locations();
    none.platform = None;
    let c = classify(&res, &none, 1, &cancel_never).unwrap();
    assert_eq!(at(&c, ".cache"), None);
    assert_eq!(at(&c, "Documents"), None);
    assert_eq!(at(&c, "Docs"), None);
    assert_eq!(at(&c, ".vscode/extensions"), None);
    assert_eq!(
        at(&c, ".cache/ms-playwright").map(|p| p.0),
        Some("testing.playwright-xdg")
    );
    assert_eq!(
        at(&c, ".cargo/registry").map(|p| p.0),
        Some("rust.registry")
    );
}

#[test]
fn linux_classification_is_independent_of_tree_layout() {
    // Breadth-first and depth-first node orders give the same labels.
    let a = linux_home().build();
    let b = linux_home().build_depth_first();
    let ca = classify(&a, &linux_locations(), 1, &cancel_never).unwrap();
    let cb = classify(&b, &linux_locations(), 1, &cancel_never).unwrap();
    for i in 0..a.len() {
        let n = NodeId::from_index(i);
        let path = a.node(n).path();
        let m = find_node(&b, path.as_os_str().as_encoded_bytes()).unwrap();
        let ea = ca
            .primary(&a, n)
            .unwrap()
            .map(|e| (e.rule().id, e.confidence));
        let eb = cb
            .primary(&b, m)
            .unwrap()
            .map(|e| (e.rule().id, e.confidence));
        assert_eq!(ea, eb, "{}", path.display());
    }
}

#[test]
fn engine_reads_only_the_result() {
    // The engine has no filesystem or process access of its own: this test
    // pins it by classifying a result whose paths do not exist anywhere.
    let mut fx = Fx::new(b"/nonexistent/sweep-test-root");
    fx.file(b"p/Cargo.toml", 1).file(b"p/target/x", 1);
    let res = fx.build();
    let locs = Locations {
        platform: Some(crate::platform::Platform::Darwin),
        home: b"/nonexistent/sweep-test-root".to_vec(),
        targets: Vec::new(),
    };
    let c = classify(&res, &locs, 9, &cancel_never).unwrap();
    assert_eq!(c.generation(), 9);
    assert!(c.direct_len() >= 2);
}

// ---------------------------------------------------------------------
// Compact tags and the explorer's analysis

#[test]
fn child_tags_equal_per_entry_tags() {
    let mut fx = Fx::new(HOME);
    fx.file(b".claude/projects/a/s.jsonl", 10)
        .file(b".claude/settings.json/inner", 1)
        .file(b".claude/mystery/x", 1)
        .file(b"mono/package.json", 1)
        .file(b"mono/node_modules/d/index.js", 8)
        .file(b"mono/crates/c/Cargo.toml", 1)
        .file(b"mono/crates/c/target/CACHEDIR.TAG", 1)
        .file(b"mono/crates/c/target/debug/x", 8)
        .file(b"app/.claude/worktrees/w1/Cargo.toml", 1)
        .file(b"app/.claude/worktrees/w1/target/x", 1)
        .file(b"app/Cargo.toml", 1)
        .file(b"mix/Cargo.toml", 1)
        .file(b"mix/pom.xml", 1)
        .file(b"mix/target/z", 3)
        .file(b"random/a/b/c", 5);
    let res = fx.build();
    let c = run(&res);
    let mut visited = 0;
    for i in 0..res.len() {
        let dir = NodeId::from_index(i);
        if res.node(dir).child_count() == 0 {
            continue;
        }
        c.child_tags(&res, dir, |child, tag| {
            visited += 1;
            assert_eq!(
                tag,
                c.tag(&res, child).unwrap(),
                "{}",
                res.node(child).path().display()
            );
            assert_eq!(
                tag.map(|t| t.rule),
                c.primary(&res, child).unwrap().map(|e| e.rule)
            );
        })
        .unwrap();
    }
    assert_eq!(visited, res.len() - 1);
}

#[test]
fn analysis_orders_roots_by_size_then_path_and_is_cancellable() {
    let res = busy_fixture();
    let a = Analysis::compute(&res, &locations(), 3, &cancel_never).unwrap();
    assert_eq!(a.classification.generation(), 3);
    let sizes: Vec<u64> = a
        .roots
        .iter()
        .map(|i| a.summary.artifacts()[*i as usize].inclusive.allocated)
        .collect();
    assert!(sizes.windows(2).all(|w| w[0] >= w[1]));
    assert!(
        a.roots
            .iter()
            .all(|i| a.summary.artifacts()[*i as usize].primary)
    );
    // Same analysis again: same order.
    let b = Analysis::compute(&res, &locations(), 3, &cancel_never).unwrap();
    assert_eq!(a.roots, b.roots);
    assert_eq!(a.unclassified, b.unclassified);
    assert_eq!(
        Analysis::compute(&res, &locations(), 3, &|| true).err(),
        Some(ComputeError::Cancelled)
    );
}

// ---------------------------------------------------------------------
// Typed evidence (docs/classification.md, *Typed evidence*)

#[test]
fn a_directory_named_like_a_marker_is_not_a_marker() {
    // project/Cargo.toml/ and project/target/CACHEDIR.TAG/ are directories.
    let mut fx = Fx::new(HOME);
    fx.dir(b"project/Cargo.toml")
        .dir(b"project/target/CACHEDIR.TAG")
        .file(b"project/target/important-data.bin", 100);
    let res = fx.build();
    let c = run(&res);
    assert_eq!(primary(&res, &c, "/Users/u/project"), None);
    assert_eq!(primary(&res, &c, "/Users/u/project/target"), None);
    assert_eq!(
        primary(&res, &c, "/Users/u/project/target/important-data.bin"),
        None
    );
}

#[test]
fn incorrectly_typed_corroboration_does_not_raise_confidence() {
    let mut fx = Fx::new(HOME);
    fx.file(b"a/Cargo.toml", 1)
        .dir(b"a/target/CACHEDIR.TAG")
        .file(b"b/Cargo.toml", 1)
        .file(b"b/target/CACHEDIR.TAG", 1)
        .file(b"c/package.json", 1)
        .file(b"c/node_modules/.bin", 1)
        .dir(b"c/node_modules/.package-lock.json")
        .file(b"d/package.json", 1)
        .dir(b"d/node_modules/.bin");
    let res = fx.build();
    let c = run(&res);
    assert_eq!(
        primary(&res, &c, "/Users/u/a/target"),
        Some(("rust.target", Inferred, true)),
        "a CACHEDIR.TAG directory is not the tag file"
    );
    assert_eq!(
        primary(&res, &c, "/Users/u/b/target"),
        Some(("rust.target", Recognized, true))
    );
    assert_eq!(
        primary(&res, &c, "/Users/u/c/node_modules"),
        Some(("node.node-modules", Inferred, true))
    );
    assert_eq!(
        primary(&res, &c, "/Users/u/d/node_modules"),
        Some(("node.node-modules", Recognized, true))
    );
}

#[test]
fn symbolic_link_markers_and_signatures_are_not_evidence() {
    let mut fx = Fx::new(HOME);
    fx.symlink(b"p/Cargo.toml")
        .dir(b"p/target")
        .symlink(b"venv/pyvenv.cfg")
        .file(b"venv/lib/x.py", 1)
        .symlink(b"cm/CMakeCache.txt")
        .dir(b"cm/CMakeFiles")
        .file(b"cm2/CMakeCache.txt", 1)
        .symlink(b"cm2/CMakeFiles");
    let res = fx.build();
    let c = run(&res);
    for p in [
        "/Users/u/p",
        "/Users/u/p/target",
        "/Users/u/venv",
        "/Users/u/cm",
        "/Users/u/cm2",
    ] {
        assert_eq!(primary(&res, &c, p), None, "{p}");
    }
}

#[test]
fn markers_without_metadata_prove_nothing() {
    let mut fx = Fx::new(HOME);
    fx.nometa(b"p/Cargo.toml", FsKind::File)
        .dir(b"p/target")
        .file(b"q/Cargo.toml", 1)
        .nometa(b"q/target", FsKind::Dir);
    let res = fx.build();
    let c = run(&res);
    assert_eq!(primary(&res, &c, "/Users/u/p"), None);
    assert_eq!(primary(&res, &c, "/Users/u/p/target"), None);
    // The marker is valid, but the build directory's own kind was never
    // established: no artifact label is invented for it.
    assert_eq!(
        primary(&res, &c, "/Users/u/q"),
        Some(("project.rust", Inferred, true))
    );
    assert_eq!(primary(&res, &c, "/Users/u/q/target"), None);
}

#[test]
fn valid_file_markers_and_directory_signatures_are_recognized() {
    let mut fx = Fx::new(HOME);
    fx.file(b"build/CMakeCache.txt", 1)
        .file(b"build/CMakeFiles/x.o", 5)
        .file(b"flat/CMakeCache.txt", 1)
        .file(b"flat/CMakeFiles", 1)
        .file(b"env/pyvenv.cfg", 1)
        .dir(b"envdir/pyvenv.cfg");
    let res = fx.build();
    let c = run(&res);
    assert_eq!(
        primary(&res, &c, "/Users/u/build"),
        Some(("cpp.cmake-build", Recognized, true))
    );
    assert_eq!(
        primary(&res, &c, "/Users/u/flat"),
        None,
        "CMakeFiles must be a directory"
    );
    assert_eq!(
        primary(&res, &c, "/Users/u/env"),
        Some(("python.venv", Recognized, true))
    );
    assert_eq!(primary(&res, &c, "/Users/u/envdir"), None);
}

#[test]
fn git_directories_and_worktree_files_are_both_repository_data() {
    let mut fx = Fx::new(HOME);
    fx.file(b"clone/.git/HEAD", 1)
        .file(b"clone/README", 1)
        .file(b"wt/.git", 1)
        .file(b"wt/README", 1)
        .symlink(b"ln/.git");
    let res = fx.build();
    let c = run(&res);
    assert_eq!(
        primary(&res, &c, "/Users/u/clone"),
        Some(("project.git", Inferred, true))
    );
    assert_eq!(
        primary(&res, &c, "/Users/u/clone/.git"),
        Some(("git.repository", Inferred, true))
    );
    assert_eq!(
        primary(&res, &c, "/Users/u/wt"),
        Some(("project.git", Inferred, true))
    );
    assert_eq!(
        primary(&res, &c, "/Users/u/wt/.git"),
        Some(("git.repository", Inferred, true))
    );
    assert_eq!(primary(&res, &c, "/Users/u/ln"), None);
    assert_eq!(primary(&res, &c, "/Users/u/ln/.git"), None);
}

#[test]
fn registered_locations_occupied_by_the_wrong_kind_are_not_labelled() {
    let mut fx = Fx::new(HOME);
    // A file where the session directory is documented, a symbolic link
    // where the debug directory is.
    fx.file(b".claude/projects", 7)
        .symlink(b".claude/debug")
        .file(b".claude/history.jsonl", 1);
    let res = fx.build();
    let c = run(&res);
    assert_eq!(
        primary(&res, &c, "/Users/u/.claude/projects"),
        Some(("claude.home", Inferred, false))
    );
    assert_eq!(
        primary(&res, &c, "/Users/u/.claude/debug"),
        Some(("claude.home", Inferred, false))
    );
    assert_eq!(
        primary(&res, &c, "/Users/u/.claude/history.jsonl"),
        Some(("claude.history", Recognized, true))
    );
    assert_eq!(c.build_stats().rejected, 2);
}

#[test]
fn an_unreadable_build_directory_is_identified_by_its_surroundings() {
    let mut fx = Fx::new(HOME);
    fx.file(b"p/Cargo.toml", 1)
        .file(b"p/src/main.rs", 1)
        .dir(b"p/target")
        .state(b"p/target", State::Unreadable);
    let res = fx.build();
    let c = run(&res);
    // Name, kind and project structure were observed; the contents were
    // not, so nothing corroborates and the label stays inferred.
    assert_eq!(
        primary(&res, &c, "/Users/u/p/target"),
        Some(("rust.target", Inferred, true))
    );
    let sum = Summary::compute(&res, &c, &cancel_never).unwrap();
    let t = sum
        .artifacts()
        .iter()
        .find(|r| r.rule.rule().id == "rust.target")
        .unwrap();
    assert!(!t.inclusive.complete(), "its size stays a lower bound");
    assert!(t.exclusive.lower_bound());
}

#[test]
fn excluded_evidence_is_not_evidence_but_unscanned_directories_are() {
    let mut fx = Fx::new(HOME);
    fx.file(b"p/Cargo.toml", 1)
        .state(b"p/Cargo.toml", State::Excluded)
        .dir(b"p/target")
        .file(b"q/Cargo.toml", 1)
        .file(b"q/target/CACHEDIR.TAG", 1)
        .state(b"q/target/CACHEDIR.TAG", State::Excluded)
        .file(b"cm/CMakeCache.txt", 1)
        .dir(b"cm/CMakeFiles")
        .state(b"cm/CMakeFiles", State::NotScanned);
    let res = fx.build();
    let c = run(&res);
    assert_eq!(primary(&res, &c, "/Users/u/p"), None);
    assert_eq!(primary(&res, &c, "/Users/u/p/target"), None);
    assert_eq!(
        primary(&res, &c, "/Users/u/q/target"),
        Some(("rust.target", Inferred, true))
    );
    // An unscanned directory's own kind was observed; its contents were
    // not needed.
    assert_eq!(
        primary(&res, &c, "/Users/u/cm"),
        Some(("cpp.cmake-build", Recognized, true))
    );
}

#[test]
fn a_valid_marker_beside_an_invalid_one_is_not_a_conflict() {
    let mut fx = Fx::new(HOME);
    fx.file(b"p/Cargo.toml", 1)
        .dir(b"p/package.json")
        .file(b"p/target/CACHEDIR.TAG", 1)
        .file(b"p/node_modules/x/index.js", 1);
    let res = fx.build();
    let c = run(&res);
    assert_eq!(ids(&res, &c, "/Users/u/p"), vec!["project.rust"]);
    assert_eq!(
        primary(&res, &c, "/Users/u/p/target"),
        Some(("rust.target", Recognized, true))
    );
    // No valid package.json: node_modules is only a name.
    assert_eq!(
        primary(&res, &c, "/Users/u/p/node_modules"),
        Some(("node.node-modules-unanchored", Ambiguous, true))
    );
}

// ---------------------------------------------------------------------
// Registered locations across trees and narrow scans
// (docs/classification.md, *Registered locations and narrow scans*)

/// `(rule id, confidence, direct, provenance)` of the primary label.
fn evidence(
    res: &ScanResult,
    c: &Classification,
    path: &str,
) -> Option<(&'static str, Confidence, bool, Provenance)> {
    c.primary(res, node(res, path))
        .unwrap()
        .map(|e| (e.rule().id, e.confidence, e.is_direct(), e.provenance))
}

/// Every labelled entry as `(path, rule id, confidence, provenance)`,
/// sorted: a representation independent of node ids.
fn label_set(
    res: &ScanResult,
    c: &Classification,
) -> Vec<(Vec<u8>, &'static str, Confidence, Provenance)> {
    let mut v = Vec::new();
    for t in res.trees() {
        res.walk(*t, |n| {
            if let Some(e) = c.primary(res, n.id()).unwrap() {
                let mut p = Vec::new();
                n.path_bytes(&mut p);
                v.push((p, e.rule().id, e.confidence, e.provenance));
            }
            true
        });
    }
    v.sort();
    v
}

use Provenance::{AnchorOutside, Observed, Outside};

#[test]
fn a_scan_rooted_at_a_documented_child_keeps_its_location() {
    // `sweep artifacts ~/.claude/projects`
    let mut fx = Fx::new(b"/Users/u/.claude/projects");
    fx.file(b"p1/s1.jsonl", 300).file(b"p1/s2.jsonl", 300);
    let res = fx.build();
    let c = run(&res);
    assert_eq!(
        evidence(&res, &c, "/Users/u/.claude/projects"),
        Some(("claude.sessions", Inferred, true, AnchorOutside)),
        "the anchor ~/.claude was not observed: inferred, not recognized"
    );
    assert_eq!(
        evidence(&res, &c, "/Users/u/.claude/projects/p1/s1.jsonl"),
        Some(("claude.sessions", Inferred, false, AnchorOutside))
    );
}

#[test]
fn a_scan_rooted_deep_inside_a_location_inherits_its_context() {
    let mut fx = Fx::new(b"/Users/u/.claude/projects/p1/sub");
    fx.file(b"s.jsonl", 3);
    let res = fx.build();
    let c = run(&res);
    // The nearest enclosing location (projects, not the home) applies;
    // no entry is invented for the unobserved ancestors.
    assert_eq!(
        evidence(&res, &c, "/Users/u/.claude/projects/p1/sub"),
        Some(("claude.sessions", Inferred, true, Outside))
    );
    assert_eq!(
        evidence(&res, &c, "/Users/u/.claude/projects/p1/sub/s.jsonl"),
        Some(("claude.sessions", Inferred, false, Outside))
    );
    assert_eq!(c.direct_len(), 1);
    assert!(find_node(&res, b"/Users/u/.claude/projects").is_none());
}

#[test]
fn unknown_children_of_a_tool_home_get_the_home_as_context() {
    let mut fx = Fx::new(b"/Users/u/.claude/zz-unknown");
    fx.file(b"x", 1);
    let res = fx.build();
    let c = run(&res);
    assert_eq!(
        evidence(&res, &c, "/Users/u/.claude/zz-unknown"),
        Some(("claude.home", Inferred, true, Outside))
    );
}

#[test]
fn a_directly_scanned_registered_location_is_observed() {
    let mut fx = Fx::new(b"/Users/u/.codex");
    fx.file(b"history.jsonl", 1)
        .file(b"sessions/2026/a.jsonl", 5)
        .file(b"prompts/a.md", 5);
    let res = fx.build();
    let c = run(&res);
    assert_eq!(
        evidence(&res, &c, "/Users/u/.codex"),
        Some(("codex.home", Recognized, true, Observed))
    );
    assert_eq!(
        evidence(&res, &c, "/Users/u/.codex/history.jsonl"),
        Some(("codex.history", Recognized, true, Observed))
    );
    assert_eq!(
        evidence(&res, &c, "/Users/u/.codex/sessions"),
        Some(("codex.sessions", Recognized, true, Observed)),
        "source-confirmed since ruleset 3"
    );
    assert_eq!(
        evidence(&res, &c, "/Users/u/.codex/prompts"),
        Some(("codex.prompts", Inferred, true, Observed)),
        "unverified rules keep their own confidence"
    );
}

#[test]
fn a_narrow_scan_inside_an_opaque_store_finds_no_projects() {
    let mut fx = Fx::new(b"/Users/u/.cargo/registry/src/idx");
    fx.file(b"serde-1/Cargo.toml", 1)
        .file(b"serde-1/src/lib.rs", 4)
        .file(b"serde-1/target/x", 9);
    let res = fx.build();
    let c = run(&res);
    assert_eq!(
        evidence(&res, &c, "/Users/u/.cargo/registry/src/idx"),
        Some(("rust.registry", Inferred, true, Outside))
    );
    for p in ["serde-1", "serde-1/src", "serde-1/target"] {
        let p = format!("/Users/u/.cargo/registry/src/idx/{p}");
        assert_eq!(ids(&res, &c, &p), vec!["rust.registry"], "{p}");
    }
}

#[test]
fn a_narrow_scan_inside_node_modules_finds_no_projects() {
    let mut fx = Fx::new(b"/Users/u/p/node_modules/dep");
    fx.file(b"package.json", 1)
        .file(b"node_modules/z/package.json", 1)
        .file(b"lib/index.js", 3);
    let res = fx.build();
    let c = run(&res);
    // The name `node_modules` in the resolved root path is context; the
    // package.json beside it is not observed, so the label stays ambiguous.
    assert_eq!(
        evidence(&res, &c, "/Users/u/p/node_modules/dep"),
        Some(("node.node-modules-unanchored", Ambiguous, true, Outside))
    );
    assert_eq!(
        ids(&res, &c, "/Users/u/p/node_modules/dep/node_modules/z"),
        vec!["node.node-modules-unanchored"]
    );
}

#[test]
fn an_overridden_tool_home_is_matched_where_it_resolved() {
    let mut locs = locations();
    for t in &mut locs.targets {
        if t.0 == "ai.claude.home" {
            t.1 = b"/opt/ch".to_vec();
        }
    }
    let mut a = Fx::new(b"/opt/ch/projects");
    a.file(b"p/s.jsonl", 1);
    let mut b = Fx::new(b"/Users/u/.claude/projects");
    b.file(b"p/s.jsonl", 1);
    let res = build_trees(&mut [&mut a, &mut b], Vec::new());
    let c = classify(&res, &locs, 1, &cancel_never).unwrap();
    assert_eq!(
        evidence(&res, &c, "/opt/ch/projects"),
        Some(("claude.sessions", Inferred, true, AnchorOutside))
    );
    assert_eq!(evidence(&res, &c, "/Users/u/.claude/projects"), None);
}

#[test]
fn similar_paths_outside_a_location_are_not_matched() {
    let mut a = Fx::new(b"/Users/u/.claudex/projects");
    a.file(b"x", 1);
    let mut b = Fx::new(b"/Users/u/.claude-old/projects");
    b.file(b"x", 1);
    let mut d = Fx::new(b"/Users/u/.Claude/projects");
    d.file(b"x", 1);
    let res = build_trees(&mut [&mut a, &mut b, &mut d], Vec::new());
    let c = run(&res);
    assert_eq!(c.direct_len(), 0, "{:?}", label_set(&res, &c));
}

#[test]
fn a_recorded_alias_of_a_location_resolves_through_the_scanner_match() {
    // The scanner matched the request `/Users/u/.claude` to the tree it
    // scanned as `/Users/u/.Claude` (same identity on a case-insensitive
    // volume). Only that recorded match makes them the same location; the
    // spelling alone never does.
    let mut fx = Fx::new(b"/Users/u/.Claude");
    fx.file(b"projects/p/s.jsonl", 1);
    let res = build_with_roots(
        &mut [&mut fx],
        &[
            ("/Users/u/.Claude", RootStatus::Scanned, "/Users/u/.Claude"),
            (
                "/Users/u/.claude",
                RootStatus::Duplicate,
                "/Users/u/.Claude",
            ),
        ],
    );
    let c = run(&res);
    assert_eq!(
        evidence(&res, &c, "/Users/u/.Claude"),
        Some(("claude.home", Recognized, true, Observed))
    );
    assert_eq!(
        evidence(&res, &c, "/Users/u/.Claude/projects"),
        Some(("claude.sessions", Recognized, true, Observed))
    );
}

/// `sweep artifacts ~ ~/Library --exclude Library`, trees in either order.
fn home_and_library(order: [usize; 2]) -> ScanResult {
    let mut h = Fx::new(HOME);
    h.dir(b"Library")
        .state(b"Library", State::Excluded)
        .file(b".claude/projects/p/s.jsonl", 5)
        .file(b"Documents/a.txt", 2);
    let mut l = Fx::new(b"/Users/u/Library");
    l.file(b"Caches/app/blob", 200)
        .file(b"Developer/Xcode/DerivedData/App-x/Build/a.o", 50);
    let mut fxs = [&mut h, &mut l];
    if order == [1, 0] {
        fxs.reverse();
    }
    build_with_roots(
        &mut fxs,
        &[
            ("/Users/u", RootStatus::Scanned, "/Users/u"),
            ("/Users/u/Library", RootStatus::Scanned, "/Users/u/Library"),
        ],
    )
}

#[test]
fn locations_resolve_through_independently_scanned_nested_trees() {
    let mut sets = Vec::new();
    for order in [[0, 1], [1, 0]] {
        let res = home_and_library(order);
        let c = run(&res);
        assert_eq!(
            evidence(&res, &c, "/Users/u/Library/Caches"),
            Some(("macos.app-caches", Recognized, true, Observed)),
            "{order:?}"
        );
        assert_eq!(
            evidence(&res, &c, "/Users/u/Library/Caches/app/blob"),
            Some(("macos.app-caches", Inferred, false, Observed))
        );
        assert_eq!(
            evidence(
                &res,
                &c,
                "/Users/u/Library/Developer/Xcode/DerivedData/App-x"
            )
            .map(|e| e.0),
            Some("apple.derived-data")
        );
        assert_eq!(
            evidence(&res, &c, "/Users/u/.claude/projects"),
            Some(("claude.sessions", Recognized, true, Observed))
        );
        // The resolved node is the nested tree's, not the placeholder.
        let n = node(&res, "/Users/u/Library/Caches");
        assert!(res.trees().iter().any(|t| {
            res.node(*t).name_bytes() == b"/Users/u/Library"
                && crate::storage::locate::is_below(&res, n, *t)
        }));
        sets.push(label_set(&res, &c));
    }
    assert_eq!(sets[0], sets[1], "independent of root order");
}

#[test]
fn several_narrow_roots_are_classified_independently() {
    let mut a = Fx::new(b"/Users/u/.claude/projects");
    a.file(b"p/s.jsonl", 1);
    let mut b = Fx::new(b"/Users/u/.cargo/registry");
    b.file(b"cache/idx/serde.crate", 1);
    let mut d = Fx::new(b"/Users/u/\xffhome/x");
    d.file(b"y", 1);
    let res = build_trees(&mut [&mut a, &mut b, &mut d], Vec::new());
    let c = run(&res);
    assert_eq!(
        evidence(&res, &c, "/Users/u/.claude/projects"),
        Some(("claude.sessions", Inferred, true, AnchorOutside))
    );
    assert_eq!(
        evidence(&res, &c, "/Users/u/.cargo/registry"),
        Some(("rust.registry", Inferred, true, AnchorOutside))
    );
    // Non-UTF-8 location bytes are matched exactly.
    let mut locs = locations();
    locs.targets.push((
        "ai.codex.home",
        b"/Users/u/\xffhome".to_vec(),
        crate::targets::Source::Env,
    ));
    locs.targets
        .retain(|t| t.0 != "ai.codex.home" || t.1 != b"/Users/u/.codex");
    let c = classify(&res, &locs, 1, &cancel_never).unwrap();
    let x = c
        .primary(&res, find_node(&res, b"/Users/u/\xffhome/x").unwrap())
        .unwrap();
    assert_eq!(
        x.map(|e| (e.rule().id, e.provenance)),
        Some(("codex.home", Outside))
    );
}

#[test]
fn a_build_directory_whose_manifest_is_outside_the_scan_is_not_a_project_artifact() {
    let mut fx = Fx::new(b"/Users/u/proj/target");
    fx.file(b"CACHEDIR.TAG", 1).file(b"debug/app", 100);
    let res = fx.build();
    let c = run(&res);
    // Cargo.toml lies outside the scan: neither the project nor the build
    // output label is invented.
    assert_eq!(c.direct_len(), 0, "{:?}", label_set(&res, &c));
}

// ---------------------------------------------------------------------
// Evidence across entry points and contextual attribution to narrow roots
// (docs/classification.md, *Registered locations and narrow scans*)

use crate::storage::RootStatus::{Covered, Duplicate, Scanned};

/// A fixture whose single tree root is not a directory.
fn root_of(kind: FsKind, path: &[u8], alloc: u64) -> Fx {
    let mut fx = Fx::new(path);
    fx.top.kind = Some(kind);
    fx.top.alloc = alloc;
    fx.top.ino = Some(7);
    fx
}

fn file_root(path: &[u8], alloc: u64) -> Fx {
    root_of(FsKind::File, path, alloc)
}

fn root_label(
    res: &ScanResult,
    c: &Classification,
) -> Option<(&'static str, Confidence, bool, Provenance)> {
    let t = *res.trees().first().unwrap();
    c.primary(res, t)
        .unwrap()
        .map(|e| (e.rule().id, e.confidence, e.is_direct(), e.provenance))
}

/// `~/.claude` with a session below `projects`, scanned with the given
/// requested roots (resolved path, status), in the given order.
fn claude_with_roots(roots: &[(&str, crate::storage::RootStatus)]) -> ScanResult {
    let mut fx = Fx::new(b"/Users/u/.claude");
    fx.file(b"projects/p1/s.jsonl", 100)
        .file(b"projects/p1/sub/t.jsonl", 10)
        .file(b"history.jsonl", 3)
        .file(b"settings.json", 2);
    let recs: Vec<(&str, crate::storage::RootStatus, &str)> =
        roots.iter().map(|(p, st)| (*p, *st, *p)).collect();
    build_with_roots(&mut [&mut fx], &recs)
}

const BROAD: (&str, crate::storage::RootStatus) = ("/Users/u/.claude", Scanned);
const R_PROJECTS: (&str, crate::storage::RootStatus) = ("/Users/u/.claude/projects", Covered);
const R_P1: (&str, crate::storage::RootStatus) = ("/Users/u/.claude/projects/p1", Covered);
const R_SUB: (&str, crate::storage::RootStatus) = ("/Users/u/.claude/projects/p1/sub", Covered);

/// R1, R2: a requested root covered by the broad scan adds no observation
/// and must not weaken what the broad scan observed.
#[test]
fn a_covered_requested_root_does_not_weaken_observed_evidence() {
    let want = Some(("claude.sessions", Recognized, true, Observed));
    let a = claude_with_roots(&[BROAD]);
    let b = claude_with_roots(&[BROAD, R_PROJECTS]);
    for res in [&a, &b] {
        let c = run(res);
        assert_eq!(evidence(res, &c, "/Users/u/.claude/projects"), want);
        assert_eq!(
            evidence(res, &c, "/Users/u/.claude/projects/p1/s.jsonl"),
            Some(("claude.sessions", Inferred, false, Observed)),
            "inheritors are at most inferred, from observed evidence"
        );
    }
    let (ca, cb) = (run(&a), run(&b));
    assert_eq!(label_set(&a, &ca), label_set(&b, &cb));
    assert_eq!(ca.direct_len(), cb.direct_len());
}

/// R3, R4: several redundant nested roots, in every order.
#[test]
fn redundant_nested_roots_and_their_order_do_not_change_classification() {
    let base = claude_with_roots(&[BROAD]);
    let cb = run(&base);
    let want = label_set(&base, &cb);
    let all = [BROAD, R_PROJECTS, R_P1, R_SUB];
    // Every permutation of four roots.
    fn permutations(n: usize) -> Vec<Vec<usize>> {
        if n == 0 {
            return vec![vec![]];
        }
        let mut out = Vec::new();
        for p in permutations(n - 1) {
            for at in 0..=p.len() {
                let mut q = p.clone();
                q.insert(at, n - 1);
                out.push(q);
            }
        }
        out
    }
    let perms = permutations(all.len());
    assert_eq!(perms.len(), 24);
    for perm in perms {
        let roots: Vec<_> = perm.iter().map(|i| all[*i]).collect();
        let res = claude_with_roots(&roots);
        let c = run(&res);
        assert_eq!(label_set(&res, &c), want, "{perm:?}");
        assert_eq!(c.direct_len(), cb.direct_len(), "{perm:?}");
        assert_eq!(c.build_stats().rejected, 0);
    }
    // Without the broad root the covered ones are not enough: the anchor was
    // not requested, but it is still in the tree that covers them.
    let res = claude_with_roots(&[R_PROJECTS, R_P1]);
    let c = run(&res);
    assert_eq!(label_set(&res, &c), want);
}

/// R5: an alias the scanner recorded (another spelling of the same entry)
/// reaches the same authoritative node; the more specific alias must not
/// hide the observation made through the anchor.
#[test]
fn aliases_with_different_specificity_resolve_to_one_node_and_best_evidence() {
    let build = |order: [usize; 3]| {
        let mut fx = Fx::new(b"/Users/u/.Claude");
        fx.file(b"projects/p/s.jsonl", 1);
        let recs = [
            ("/Users/u/.Claude", Scanned, "/Users/u/.Claude"),
            // The anchor's spelling, matched by identity.
            ("/Users/u/.claude", Duplicate, "/Users/u/.Claude"),
            // A covered root, also under the anchor's spelling.
            (
                "/Users/u/.claude/projects",
                Covered,
                "/Users/u/.Claude/projects",
            ),
        ];
        let recs: Vec<_> = order.iter().map(|i| recs[*i]).collect();
        build_with_roots(&mut [&mut fx], &recs)
    };
    let mut sets = Vec::new();
    for order in [[0, 1, 2], [2, 1, 0], [1, 2, 0], [2, 0, 1]] {
        let res = build(order);
        let c = run(&res);
        assert_eq!(
            evidence(&res, &c, "/Users/u/.Claude/projects"),
            Some(("claude.sessions", Recognized, true, Observed)),
            "{order:?}"
        );
        sets.push(label_set(&res, &c));
    }
    assert!(sets.windows(2).all(|w| w[0] == w[1]));
    // An alias that is only a spelling (no record) is not an observation.
    let mut fx = Fx::new(b"/Users/u/.Claude");
    fx.file(b"projects/p/s.jsonl", 1);
    let res = fx.build();
    assert_eq!(run(&res).direct_len(), 0);
}

/// R6: an independently scanned nested tree is the authoritative node of a
/// location; the covering tree's excluded placeholder never supersedes it,
/// whatever other (redundant) roots are requested.
#[test]
fn placeholders_never_supersede_independent_trees_whatever_the_roots() {
    let want = {
        let res = home_and_library([0, 1]);
        let c = run(&res);
        label_set(&res, &c)
    };
    for order in [[0, 1], [1, 0]] {
        let mut h = Fx::new(HOME);
        h.dir(b"Library")
            .state(b"Library", State::Excluded)
            .file(b".claude/projects/p/s.jsonl", 5)
            .file(b"Documents/a.txt", 2);
        let mut l = Fx::new(b"/Users/u/Library");
        l.file(b"Caches/app/blob", 200)
            .file(b"Developer/Xcode/DerivedData/App-x/Build/a.o", 50);
        let mut fxs = [&mut h, &mut l];
        if order == [1, 0] {
            fxs.reverse();
        }
        let res = build_with_roots(
            &mut fxs,
            &[
                (
                    "/Users/u/Library/Caches/app",
                    Covered,
                    "/Users/u/Library/Caches/app",
                ),
                ("/Users/u/Library", Scanned, "/Users/u/Library"),
                (
                    "/Users/u/.claude/projects",
                    Covered,
                    "/Users/u/.claude/projects",
                ),
                ("/Users/u", Scanned, "/Users/u"),
            ],
        );
        let c = run(&res);
        assert_eq!(label_set(&res, &c), want, "{order:?}");
        let n = node(&res, "/Users/u/Library/Caches");
        assert!(res.trees().iter().any(|t| {
            res.node(*t).name_bytes() == b"/Users/u/Library"
                && crate::storage::locate::is_below(&res, n, *t)
        }));
    }
}

/// R7 (and the §4.3 expectations): what each narrow root is classified as.
#[test]
fn narrow_roots_keep_the_context_of_enclosing_registered_locations() {
    type Want = Option<(&'static str, Confidence, bool, Provenance)>;
    let dir = |p: &[u8]| {
        let mut f = Fx::new(p);
        f.file(b"x/y.jsonl", 4);
        f
    };
    let cases: Vec<(Fx, Want)> = vec![
        (
            dir(b"/Users/u/.claude"),
            Some(("claude.home", Recognized, true, Observed)),
        ),
        (
            dir(b"/Users/u/.claude/projects"),
            Some(("claude.sessions", Inferred, true, AnchorOutside)),
        ),
        (
            dir(b"/Users/u/.claude/projects/p1"),
            Some(("claude.sessions", Inferred, true, Outside)),
        ),
        (
            file_root(b"/Users/u/.claude/projects/p1/session.jsonl", 9),
            Some(("claude.sessions", Inferred, true, Outside)),
        ),
        (
            file_root(b"/Users/u/.codex/sessions/2026/session.jsonl", 9),
            Some(("codex.sessions", Inferred, true, Outside)),
        ),
        (
            file_root(b"/Users/u/.cargo/registry/src/pkg/src/lib.rs", 9),
            Some(("rust.registry", Inferred, true, Outside)),
        ),
        (file_root(b"/Users/u/misc/notes.txt", 9), None),
        (file_root(b"/Users/u/.claudex/projects/p1/s.jsonl", 9), None),
    ];
    for (mut fx, want) in cases {
        let path = String::from_utf8_lossy(&fx.root).into_owned();
        let res = fx.build();
        let c = run(&res);
        assert_eq!(root_label(&res, &c), want, "{path}");
        // Context is never stronger than inferred; a non-observed label is
        // never recognized.
        if let Some((_, conf, _, prov)) = want {
            assert!(prov == Observed || conf != Recognized, "{path}");
        }
    }
}

/// R7 negative control for the file-only scan: a scan of a directory
/// below the same location gives the same label to the directory as the
/// file root gets, so the traversal boundary does not change the evidence.
#[test]
fn a_file_root_is_labelled_like_the_directory_around_it() {
    let mut d = Fx::new(b"/Users/u/.claude/projects/p1");
    d.file(b"session.jsonl", 9);
    let dres = d.build();
    let dc = run(&dres);
    let f = file_root(b"/Users/u/.claude/projects/p1/session.jsonl", 9).build();
    let fc = run(&f);
    let dl = evidence(&dres, &dc, "/Users/u/.claude/projects/p1/session.jsonl");
    let fl = root_label(&f, &fc);
    // Same rule, confidence and provenance; the file is a root there (direct)
    // and an inheritor here.
    assert_eq!(dl.map(|e| (e.0, e.1, e.3)), fl.map(|e| (e.0, e.1, e.3)));
}

/// R8: a rule that is itself unverified keeps its own confidence.
#[test]
fn contextual_attribution_never_exceeds_the_rules_own_confidence() {
    for p in [
        &b"/Users/u/.codex/sessions/2026/s.jsonl"[..],
        b"/Users/u/.codex/sessions/s.jsonl",
        b"/Users/u/.cargo/registry/cache/idx/serde.crate",
    ] {
        let res = file_root(p, 1).build();
        let c = run(&res);
        let e = c.primary(&res, res.trees()[0]).unwrap().unwrap();
        assert_eq!(e.provenance, Outside, "{}", String::from_utf8_lossy(p));
        assert!(e.confidence >= Inferred, "{}", String::from_utf8_lossy(p));
        assert!(e.confidence >= e.rule().confidence);
    }
}

/// R9: a regular file inside an opaque dependency store, known only from
/// its resolved path, carries the store's context and nothing else.
#[test]
fn a_file_root_inside_an_opaque_name_gets_the_naming_context() {
    let res = file_root(b"/Users/u/p/node_modules/dep/index.js", 5).build();
    let c = run(&res);
    assert_eq!(
        root_label(&res, &c),
        Some(("node.node-modules-unanchored", Ambiguous, true, Outside)),
        "the name is context; the manifest beside it was not observed"
    );
    let res = file_root(b"/Users/u/p/src/__pycache__/m.pyc", 5).build();
    let c = run(&res);
    let l = root_label(&res, &c).unwrap();
    assert_eq!((l.2, l.3), (true, Outside));
    assert!(l.0.starts_with("python."), "{l:?}");
    // The file's own name is not a directory name.
    let res = file_root(b"/Users/u/p/node_modules", 5).build();
    assert_eq!(run(&res).direct_len(), 0);
    // A file with no opaque ancestor name: nothing.
    let res = file_root(b"/Users/u/p/src/main.rs", 5).build();
    assert_eq!(run(&res).direct_len(), 0);
}

/// R10: a root that is not an established file or directory gives no
/// context: links are not followed, unknown kinds prove nothing.
#[test]
fn roots_that_are_not_established_files_or_directories_get_no_context() {
    for kind in [FsKind::Symlink, FsKind::Unknown, FsKind::Other] {
        for p in [
            &b"/Users/u/.claude/projects/p1/link"[..],
            b"/Users/u/.codex/sessions/x",
            b"/Users/u/p/node_modules/dep",
        ] {
            let res = root_of(kind, p, 0).build();
            let c = run(&res);
            assert_eq!(c.direct_len(), 0, "{kind:?} {}", String::from_utf8_lossy(p));
        }
    }
    // The same entries as regular files do get it.
    let res = root_of(FsKind::File, b"/Users/u/.claude/projects/p1/link", 0).build();
    assert_eq!(run(&res).direct_len(), 1);
    // An unreadable or partial root is still a file or directory.
    let mut fx = file_root(b"/Users/u/.claude/projects/p1/f", 0);
    fx.top.state = Some(State::Unreadable);
    let res = fx.build();
    assert_eq!(run(&res).direct_len(), 1);
}

/// R11: a registered location occupied by an entry of the wrong kind is not
/// recognized as that location, narrow or broad; it is only a child of the
/// enclosing home, exactly what a broad scan says.
#[test]
fn the_wrong_kind_at_a_registered_location_is_not_that_location() {
    // Broad: `projects` is a regular file.
    let mut fx = Fx::new(b"/Users/u/.claude");
    fx.file(b"projects", 3).file(b"history.jsonl/inner", 1);
    let broad = fx.build();
    let bc = run(&broad);
    assert!(bc.build_stats().rejected >= 2);
    let b_projects = evidence(&broad, &bc, "/Users/u/.claude/projects").unwrap();
    assert_eq!(b_projects.0, "claude.home");
    // Narrow: the same entries as roots.
    let narrow = file_root(b"/Users/u/.claude/projects", 3).build();
    let nc = run(&narrow);
    assert_eq!(nc.build_stats().rejected, 1);
    let n = root_label(&narrow, &nc).unwrap();
    assert_eq!((n.0, n.1, n.3), ("claude.home", Inferred, Outside));
    assert_eq!(b_projects.0, n.0);
    // An entry-scope location (a file) occupied by a directory root.
    let mut d = Fx::new(b"/Users/u/.claude/history.jsonl");
    d.file(b"x", 1);
    let res = d.build();
    let c = run(&res);
    assert_eq!(
        root_label(&res, &c).map(|l| l.0),
        Some("claude.home"),
        "never claude.history"
    );
}

/// R12: an entry-scoped rule describes only its own entry: it gives no
/// context to anything below it.
#[test]
fn entry_scoped_rules_give_no_context_to_descendants() {
    let res = file_root(b"/Users/u/.claude/history.jsonl/child.txt", 1).build();
    let c = run(&res);
    let l = root_label(&res, &c).unwrap();
    assert_eq!(l.0, "claude.home");
    assert_ne!(l.0, "claude.history");
    // And a directly scanned entry-scoped location is recognized as itself.
    let res = file_root(b"/Users/u/.claude/history.jsonl", 1).build();
    let c = run(&res);
    let l = root_label(&res, &c).unwrap();
    assert_eq!(l.0, "claude.history");
    assert_eq!(l.3, AnchorOutside, "its anchor is outside the scan");
    assert_eq!(l.1, Inferred);
}

/// R13: provenance precedence works inside one rule and one node only; a
/// conflict between different rules is a conflict whatever roots were
/// requested.
#[test]
fn provenance_precedence_does_not_change_conflicts() {
    // Two registered locations at one path: equal basis, different
    // ecosystems.
    let mut locs = locations();
    locs.targets.retain(|t| t.0 != "ai.codex.home");
    locs.targets.push((
        "ai.codex.home",
        b"/Users/u/.claude".to_vec(),
        crate::targets::Source::Env,
    ));
    let mut sets = Vec::new();
    for roots in [
        vec![BROAD],
        vec![BROAD, R_PROJECTS],
        vec![R_PROJECTS, BROAD],
    ] {
        let res = claude_with_roots(&roots);
        let c = classify(&res, &locs, 1, &cancel_never).unwrap();
        let e = c.effective(&res, node(&res, "/Users/u/.claude")).unwrap();
        let p = e.primary.unwrap();
        assert_eq!(p.confidence, Ambiguous, "{roots:?}");
        assert_eq!(p.provenance, Observed);
        assert!(
            e.also
                .iter()
                .any(|a| a.confidence == Ambiguous && a.rule().ecosystem != p.rule().ecosystem),
            "the conflicting rule stays an alternative"
        );
        sets.push(label_set(&res, &c));
    }
    assert!(sets.windows(2).all(|w| w[0] == w[1]));
    // The precedence itself.
    assert!(Provenance::Observed.strength() > Provenance::AnchorOutside.strength());
    assert!(Provenance::AnchorOutside.strength() > Provenance::Outside.strength());
}

/// Checks that every consumer reads the same label as `effective`, and
/// that grouped figures reconcile with the scan totals.
fn assert_consumers_agree(res: &ScanResult, c: &Classification) {
    summary::walk(res, c, &cancel_never, |v, _| {
        assert_eq!(c.effective(res, v.node).unwrap().primary, v.primary);
        true
    })
    .unwrap();
    for i in 0..res.len() {
        c.child_tags(res, NodeId::from_index(i), |child, tag| {
            assert_eq!(tag, c.tag(res, child).unwrap());
            assert_eq!(
                tag.map(|t| (t.rule, t.confidence)),
                c.primary(res, child)
                    .unwrap()
                    .map(|e| (e.rule, e.confidence))
            );
        })
        .unwrap();
    }
    let s = Summary::compute(res, c, &cancel_never).unwrap();
    for r in s.artifacts().iter().filter(|r| r.primary) {
        let p = c.primary(res, r.node).unwrap().unwrap();
        assert!(p.is_direct());
        assert_eq!(
            (p.rule, p.confidence, p.provenance),
            (r.rule, r.confidence, r.provenance)
        );
    }
    let t = res.totals();
    let a = s.attributed();
    assert_eq!(
        (a.allocated, a.logical, a.unique),
        (t.allocated, t.logical, t.unique)
    );
    for by in GroupBy::ALL {
        let mut alloc = s.unclassified().allocated;
        let mut entries = s.unclassified().entries;
        for g in s.groups(by) {
            alloc += g.exclusive.allocated;
            entries += g.exclusive.entries;
        }
        assert_eq!(alloc, t.allocated, "{by:?}");
        assert_eq!(entries, a.entries, "{by:?}");
    }
    assert_contributions_reconcile(&s);
}

/// R14: accounting of file-only scans covers the observed bytes only and
/// reconciles with the scan, hard links and incomplete scans included.
#[test]
fn file_only_scans_account_only_for_observed_storage() {
    let res = file_root(b"/Users/u/.claude/projects/p1/s.jsonl", 4096).build();
    let c = run(&res);
    let s = Summary::compute(&res, &c, &cancel_never).unwrap();
    assert_eq!(s.totals().allocated, 4096);
    assert_eq!(s.unclassified().entries, 0);
    let roots: Vec<_> = s.artifacts().iter().filter(|r| r.primary).collect();
    assert_eq!(roots.len(), 1);
    let r = roots[0];
    assert_eq!(
        (r.rule.rule().id, r.confidence, r.provenance),
        ("claude.sessions", Inferred, Outside)
    );
    // The figures are the file's own, not those of the enclosing artifact.
    assert_eq!(r.inclusive.allocated, 4096);
    assert_eq!(r.exclusive.allocated, 4096);
    assert_eq!(r.exclusive.entries, 1);
    assert_eq!(r.by_confidence[Inferred as usize].allocated, 4096);
    assert_eq!(r.by_confidence[Recognized as usize].allocated, 0);
    assert_consumers_agree(&res, &c);

    // An unrelated file is unclassified storage, never forced into a group.
    let res = file_root(b"/Users/u/misc/n.txt", 512).build();
    let c = run(&res);
    let s = Summary::compute(&res, &c, &cancel_never).unwrap();
    assert_eq!(s.unclassified().allocated, 512);
    assert!(s.groups(GroupBy::Ecosystem).is_empty());

    // An unreadable file root: classified by context, a lower bound.
    let mut fx = file_root(b"/Users/u/.claude/projects/p1/u.jsonl", 0);
    fx.top.state = Some(State::Unreadable);
    let res = fx.build();
    let c = run(&res);
    let s = Summary::compute(&res, &c, &cancel_never).unwrap();
    assert!(s.incomplete());
    assert_consumers_agree(&res, &c);
}

/// R14/R15: several trees at once (a file root, a directory root and a
/// scan of the anchor) in every order; hard-linked bytes follow the scan.
#[test]
fn mixed_narrow_and_broad_trees_reconcile_and_agree() {
    let build = |order: &[usize]| {
        let mut all = [
            Some({
                let mut f = Fx::new(b"/Users/u/.claude");
                f.file(b"projects/a/s.jsonl", 10)
                    .link(b"projects/a/l1", 99, 40)
                    .file(b"history.jsonl", 2);
                f
            }),
            Some(file_root(b"/Users/u/.codex/sessions/2026/s.jsonl", 20)),
            Some({
                let mut f = Fx::new(b"/Users/u/.cargo/registry/src/i");
                f.file(b"d/Cargo.toml", 1).file(b"d/src/lib.rs", 8);
                f
            }),
            Some(file_root(b"/Users/u/p/node_modules/z/i.js", 3)),
            Some({
                let mut f = file_root(b"/Users/u/.claude/projects/b/l2", 40);
                f.top.ino = Some(99);
                f
            }),
        ];
        let mut fxs: Vec<Fx> = order.iter().map(|i| all[*i].take().unwrap()).collect();
        let mut refs: Vec<&mut Fx> = fxs.iter_mut().collect();
        build_trees(&mut refs, Vec::new())
    };
    let base = {
        let res = build(&[0, 1, 2, 3, 4]);
        let c = run(&res);
        assert_consumers_agree(&res, &c);
        label_set(&res, &c)
    };
    assert!(base.iter().any(|l| l.3 == Outside));
    for order in [[4, 3, 2, 1, 0], [2, 4, 0, 3, 1], [1, 0, 4, 2, 3]] {
        let res = build(&order);
        let c = run(&res);
        assert_consumers_agree(&res, &c);
        assert_eq!(label_set(&res, &c), base, "{order:?}");
    }
}

// ---------------------------------------------------------------------
// Selector-aware inclusive accounting and confidence contributions
// (docs/accounting.md, *Classification accounting*)

fn sel(ecosystems: &[Ecosystem], kinds: &[Kind]) -> Selector {
    Selector {
        ecosystems: ecosystems.to_vec(),
        kinds: kinds.to_vec(),
    }
}

fn group(s: &Summary, by: GroupBy, sl: &Selector, key: &str) -> Group {
    s.groups_where(by, sl)
        .into_iter()
        .find(|g| g.key == key)
        .unwrap_or_else(|| panic!("no group {key}"))
}

/// ~/.claude: state 1000 + projects (sessions: 64 dir + 64 dir + 3000 +
/// 3000) + debug (log: 64 dir + 2000); `.claude` itself is a 64-byte dir.
/// Every figure below is spelled out from these sizes, not read back from
/// the scan.
fn claude_home() -> ScanResult {
    let mut fx = Fx::new(HOME);
    fx.file(b".claude/other.bin", 1000)
        .file(b".claude/projects/p/s1.jsonl", 3000)
        .file(b".claude/projects/p/s2.jsonl", 3000)
        .file(b".claude/debug/log.txt", 2000);
    fx.build()
}

const SESSIONS: u64 = 64 + 64 + 3000 + 3000;
const DEBUG: u64 = 64 + 2000;
const CLAUDE: u64 = 64 + 1000 + SESSIONS + DEBUG;

#[test]
fn an_unselected_ancestor_does_not_hide_a_selected_descendant() {
    let res = claude_home();
    let c = run(&res);
    let s = Summary::compute(&res, &c, &cancel_never).unwrap();
    // --group-by ecosystem --kind session: the enclosing claude.home root
    // (state) is filtered out; the session root still counts.
    let g = group(
        &s,
        GroupBy::Ecosystem,
        &sel(&[], &[Kind::Session]),
        "claude",
    );
    assert_eq!(g.exclusive.allocated, SESSIONS);
    assert_eq!(g.inclusive_allocated, SESSIONS);
    assert_eq!(g.artifacts, 1);
    let g = group(&s, GroupBy::Kind, &sel(&[], &[Kind::Session]), "session");
    assert_eq!(g.inclusive_allocated, SESSIONS);
    // --kind session,log: two disjoint roots in one ecosystem group.
    let g = group(
        &s,
        GroupBy::Ecosystem,
        &sel(&[], &[Kind::Session, Kind::Log]),
        "claude",
    );
    assert_eq!(g.inclusive_allocated, SESSIONS + DEBUG);
    assert_eq!(g.artifacts, 2);
}

#[test]
fn a_selected_ancestor_includes_its_selected_descendants_once() {
    let res = claude_home();
    let c = run(&res);
    let s = Summary::compute(&res, &c, &cancel_never).unwrap();
    for sl in [sel(&[], &[]), sel(&[Ecosystem::Claude], &[])] {
        let g = group(&s, GroupBy::Ecosystem, &sl, "claude");
        assert_eq!(g.inclusive_allocated, CLAUDE, "{sl:?}");
        assert_eq!(g.artifacts, 3);
        assert_eq!(g.exclusive.allocated, CLAUDE);
        // By confidence the three roots are recognized and nested.
        let g = group(&s, GroupBy::Confidence, &sl, "recognized");
        assert_eq!(g.inclusive_allocated, CLAUDE);
    }
    // With descendants in other groups, every group counts its own roots;
    // the figures overlap and add up to more than the scan.
    let kind = |k: &str| group(&s, GroupBy::Kind, &Selector::default(), k).inclusive_allocated;
    assert_eq!(kind("state"), CLAUDE);
    assert_eq!(kind("session"), SESSIONS);
    assert_eq!(kind("log"), DEBUG);
    let loc = |k: &str| group(&s, GroupBy::Location, &Selector::default(), k).inclusive_allocated;
    assert_eq!(loc("claude.home"), CLAUDE);
    assert_eq!(loc("claude.sessions"), SESSIONS);
}

/// Library/Caches (macos cache) ⊃ com.apple.dt.Xcode (apple cache) ⊃
/// nothing; ms-playwright (testing dependency) beside it; a second,
/// independent tree with an npm cache.
fn nested_caches() -> ScanResult {
    let mut h = Fx::new(HOME);
    h.file(b"Library/Caches/app/blob", 1000)
        .file(b"Library/Caches/com.apple.dt.Xcode/idx", 2000)
        .file(b"Library/Caches/ms-playwright/chromium", 4000);
    let mut n = Fx::new(b"/Users/u/.npm");
    n.file(b"_cacache/x", 500);
    build_trees(&mut [&mut h, &mut n], Vec::new())
}

#[test]
fn nested_roots_and_independent_trees_under_filters() {
    let res = nested_caches();
    let c = run(&res);
    let s = Summary::compute(&res, &c, &cancel_never).unwrap();
    let caches = 64 + (64 + 1000) + (64 + 2000) + (64 + 4000);
    let xcode = 64 + 2000;
    let npm = 64 + 64 + 500; // .npm is the tree root (0) + _cacache + x
    let npm = npm - 64;
    // Unfiltered, by kind: the macOS cache root includes the Xcode cache;
    // the independent npm tree adds its own root.
    let g = group(&s, GroupBy::Kind, &Selector::default(), "cache");
    assert_eq!(g.inclusive_allocated, caches + npm);
    assert_eq!(g.artifacts, 3);
    // --ecosystem apple --kind cache: only the Xcode cache participates; its
    // filtered-out macOS ancestor does not hide it.
    let sl = sel(&[Ecosystem::Apple], &[Kind::Cache]);
    for by in GroupBy::ALL {
        let gs = s.groups_where(by, &sl);
        assert_eq!(gs.len(), 1, "{by:?}");
        assert_eq!(gs[0].inclusive_allocated, xcode, "{by:?}");
        assert_eq!(gs[0].exclusive.allocated, xcode, "{by:?}");
    }
    // --kind dependency: the Playwright browsers inside the macOS cache.
    let g = group(
        &s,
        GroupBy::Ecosystem,
        &sel(&[], &[Kind::Dependency]),
        "testing",
    );
    assert_eq!(g.inclusive_allocated, 64 + 4000);
}

#[test]
fn structural_roots_count_only_when_their_kind_is_asked_for() {
    let mut fx = Fx::new(HOME);
    fx.file(b".cargo/config.toml", 10)
        .file(b".cargo/registry/cache/x.crate", 5000)
        .file(b".cargo/bin/tool", 3000);
    let res = fx.build();
    let c = run(&res);
    let s = Summary::compute(&res, &c, &cancel_never).unwrap();
    let home = 64 + 10 + (64 + 64 + 5000) + (64 + 3000);
    let registry = 64 + 64 + 5000;
    let bin = 64 + 3000;
    let rust = |sl: &Selector| group(&s, GroupBy::Ecosystem, sl, "rust");
    // Unfiltered: the home is structure, not an artifact; its artifacts
    // count on their own.
    let g = rust(&Selector::default());
    assert_eq!(
        (g.inclusive_allocated, g.artifacts),
        (registry + bin + 10, 3)
    );
    // --kind home: the home is asked for and includes everything below.
    let g = rust(&sel(&[], &[Kind::Home]));
    assert_eq!((g.inclusive_allocated, g.artifacts), (home, 1));
    // --kind home,cache: the cache root is inside the selected home of the
    // same ecosystem: counted once.
    let g = rust(&sel(&[], &[Kind::Home, Kind::Cache]));
    assert_eq!((g.inclusive_allocated, g.artifacts), (home, 2));
    // By kind they are separate groups.
    let sl = sel(&[], &[Kind::Home, Kind::Cache]);
    assert_eq!(
        group(&s, GroupBy::Kind, &sl, "home").inclusive_allocated,
        home
    );
    assert_eq!(
        group(&s, GroupBy::Kind, &sl, "cache").inclusive_allocated,
        registry
    );
    // --kind cache alone.
    let g = rust(&sel(&[], &[Kind::Cache]));
    assert_eq!((g.inclusive_allocated, g.artifacts), (registry, 1));
}

#[test]
fn filtered_inclusive_figures_keep_hard_links_and_uncertainty() {
    let mut fx = Fx::new(HOME);
    fx.file(b".claude/other.bin", 1000)
        .link(b".claude/projects/p/a", 77, 4000)
        .link(b".claude/debug/a", 77, 4000)
        .dir(b".claude/projects/q")
        .state(b".claude/projects/q", State::Unreadable)
        .dir(b".claude/debug/excluded")
        .state(b".claude/debug/excluded", State::Excluded);
    let res = fx.build();
    let c = run(&res);
    let s = Summary::compute(&res, &c, &cancel_never).unwrap();
    let sl = sel(&[], &[Kind::Session]);
    let g = group(&s, GroupBy::Ecosystem, &sl, "claude");
    // Per path, as du: the link counts its allocation in the session root.
    assert_eq!(g.inclusive_allocated, 64 + 64 + 4000 + 64);
    assert!(
        g.exclusive.lower_bound(),
        "the unreadable directory stays visible"
    );
    // Unique bytes go to the first sighting in path order (debug < projects),
    // whatever the filter.
    assert_eq!(g.exclusive.unique, 64 + 64 + 64);
    let g = group(&s, GroupBy::Ecosystem, &sel(&[], &[Kind::Log]), "claude");
    assert_eq!(g.exclusive.skipped, 1);
    assert_eq!(g.exclusive.unique, 64 + 4000);
}

/// Every group's providers add up to its exclusive figure, for every
/// partition and selector.
fn assert_contributions_reconcile(s: &Summary) {
    let sels = [
        Selector::default(),
        sel(&[Ecosystem::Claude], &[]),
        sel(&[], &[Kind::Session, Kind::Home, Kind::Project]),
        sel(
            &[Ecosystem::Rust, Ecosystem::Node],
            &[Kind::Build, Kind::Dependency],
        ),
    ];
    for sl in &sels {
        for by in GroupBy::ALL {
            for g in s.groups_where(by, sl) {
                let cs = s.contributors(g.id, sl);
                let mut sum = Acc::default();
                for x in &cs {
                    sum.logical += x.attributed.logical;
                    sum.allocated += x.attributed.allocated;
                    sum.unique += x.attributed.unique;
                    sum.entries += x.attributed.entries;
                    sum.incomplete += x.attributed.incomplete;
                    sum.skipped += x.attributed.skipped;
                }
                assert_eq!(sum, g.exclusive, "{by:?} {} {sl:?}", g.key);
                assert_eq!(cs.len() as u64, g.contributors, "{by:?} {}", g.key);
                assert!(g.exclusive.entries == 0 || !cs.is_empty());
            }
        }
    }
}

#[test]
fn a_recognized_root_contributes_its_inherited_entries_to_the_inferred_group() {
    let res = claude_home();
    let c = run(&res);
    let s = Summary::compute(&res, &c, &cancel_never).unwrap();
    let all = Selector::default();
    let inferred = group(&s, GroupBy::Confidence, &all, "inferred");
    let recognized = group(&s, GroupBy::Confidence, &all, "recognized");
    // No root is itself inferred, yet the inferred group holds bytes …
    assert_eq!(inferred.artifacts, 0);
    assert_eq!(inferred.exclusive.allocated, 1000 + (64 + 6000) + 2000);
    assert_eq!(recognized.exclusive.allocated, 64 + 64 + 64);
    assert_eq!(recognized.artifacts, 3);
    // … and its drill-down names the providers of those bytes.
    let cs = s.contributors(inferred.id, &all);
    let by_path: Vec<(String, Confidence, u64)> = cs
        .iter()
        .map(|x| {
            let r = &s.artifacts()[x.root as usize];
            let mut p = Vec::new();
            res.node(r.node).path_bytes(&mut p);
            (
                String::from_utf8(p).unwrap(),
                r.confidence,
                x.attributed.allocated,
            )
        })
        .collect();
    assert_eq!(
        by_path,
        vec![
            ("/Users/u/.claude".into(), Recognized, 1000),
            ("/Users/u/.claude/debug".into(), Recognized, 2000),
            ("/Users/u/.claude/projects".into(), Recognized, 64 + 6000),
        ]
    );
    // The same root is a provider of both groups: its own entry at its own
    // confidence, its inheritors at inferred. No byte is in both.
    let p = &s.artifacts()[cs[2].root as usize];
    assert_eq!(p.by_confidence[Recognized as usize].allocated, 64);
    assert_eq!(p.by_confidence[Inferred as usize].allocated, 64 + 6000);
    assert_eq!(p.exclusive.allocated, SESSIONS);
    assert_eq!(p.inclusive.allocated, SESSIONS);
    assert_contributions_reconcile(&s);
}

#[test]
fn confidence_contributions_of_inferred_ambiguous_and_nested_roots() {
    let mut fx = Fx::new(HOME);
    fx.file(b".codex/prompts/a.md", 100)
        .file(b"web/node_modules/x/index.js", 300)
        .file(b"rs/Cargo.toml", 1)
        .file(b"rs/target/CACHEDIR.TAG", 1)
        .file(b"rs/target/debug/app", 900)
        .file(b".codex/worktrees/w/Cargo.toml", 1)
        .file(b".codex/worktrees/w/src/lib.rs", 50);
    let res = fx.build();
    let c = run(&res);
    let s = Summary::compute(&res, &c, &cancel_never).unwrap();
    let root = |p: &str| {
        let n = node(&res, p);
        s.artifacts()
            .iter()
            .find(|r| r.node == n && r.primary)
            .unwrap_or_else(|| panic!("{p}"))
    };
    // A directly inferred root: everything at inferred.
    let r = root("/Users/u/.codex/prompts");
    assert_eq!(r.confidence, Inferred);
    assert_eq!(r.by_confidence[Inferred as usize], r.exclusive);
    // An ambiguous root: its inheritors stay ambiguous (never upgraded).
    let r = root("/Users/u/web/node_modules");
    assert_eq!(r.confidence, Ambiguous);
    assert_eq!(r.by_confidence[Ambiguous as usize], r.exclusive);
    // Nested labels override: the recognized build directory's inheritors
    // are inferred and belong to it, not to the project root.
    let r = root("/Users/u/rs/target");
    assert_eq!(r.confidence, Recognized);
    assert_eq!(r.by_confidence[Inferred as usize].allocated, 64 + 1 + 900);
    // Complementary layers: the worktree directory's own entry belongs to
    // its nearer project label; its codex location label is inherited.
    let w = node(&res, "/Users/u/.codex/worktrees/w");
    let e = c.effective(&res, w).unwrap();
    assert_eq!(e.primary.map(|p| p.rule().id), Some("project.rust"));
    assert!(e.also.iter().any(|x| x.rule().id == "codex.worktrees"));
    // Structural providers are listed for the group their bytes are in,
    // although they are not counted as artifacts.
    let home = group(&s, GroupBy::Kind, &Selector::default(), "project");
    assert_eq!(home.artifacts, 0);
    assert!(home.contributors >= 2);
    assert!(
        s.contributors(home.id, &Selector::default())
            .iter()
            .all(|x| s.artifacts()[x.root as usize].rule.rule().kind == Kind::Project)
    );
    assert_contributions_reconcile(&s);
    // Filtered confidence grouping.
    let sl = sel(&[Ecosystem::Rust], &[]);
    let inferred = group(&s, GroupBy::Confidence, &sl, "inferred");
    let cs = s.contributors(inferred.id, &sl);
    assert!(
        cs.iter()
            .all(|x| s.artifacts()[x.root as usize].rule.rule().ecosystem == Ecosystem::Rust)
    );
    let busy = busy_fixture();
    assert_contributions_reconcile(&Summary::compute(&busy, &run(&busy), &cancel_never).unwrap());
}

// ---------------------------------------------------------------------
// Consistency: every consumer resolves labels through one precedence
// (`Classification::effective`); these checks recompute what each
// consumer shows independently, on a fixture with typed evidence,
// context from outside the scan and overlapping trees.

fn rich(order: &[usize]) -> ScanResult {
    let mut h = Fx::new(HOME);
    h.dir(b"Library")
        .state(b"Library", State::Excluded)
        .file(b".claude/projects/a/s.jsonl", 10)
        .file(b".claude/settings.json/inner", 1)
        .file(b".claude/mystery/x", 1)
        .file(b"mono/package.json", 1)
        .dir(b"mono/Cargo.toml")
        .file(b"mono/node_modules/d/index.js", 8)
        .file(b"mono/crates/c/Cargo.toml", 1)
        .dir(b"mono/crates/c/target/CACHEDIR.TAG")
        .file(b"mono/crates/c/target/debug/x", 8)
        .file(b"app/.claude/worktrees/w1/Cargo.toml", 1)
        .file(b"app/.claude/worktrees/w1/target/x", 1)
        .file(b"app/Cargo.toml", 1)
        .file(b"wt/.git", 1)
        .symlink(b"ln/Cargo.toml")
        .file(b"random/a/b/c", 5)
        .link(b"random/hl", 99, 40);
    let mut l = Fx::new(b"/Users/u/Library");
    l.file(b"Caches/app/blob", 20)
        .file(b"Caches/com.apple.dt.Xcode/i", 30)
        .link(b"Caches/hl", 99, 40);
    let mut r = Fx::new(b"/Users/u/.cargo/registry/src/idx");
    r.file(b"serde/Cargo.toml", 1).file(b"serde/src/lib.rs", 7);
    let mut n = Fx::new(b"/Users/u/p/node_modules/dep");
    n.file(b"package.json", 1).file(b"lib/i.js", 3);
    let mut all = [Some(h), Some(l), Some(r), Some(n)];
    let mut fxs: Vec<Fx> = order.iter().map(|i| all[*i].take().unwrap()).collect();
    let mut refs: Vec<&mut Fx> = fxs.iter_mut().collect();
    build_trees(&mut refs, Vec::new())
}

#[test]
fn every_consumer_agrees_with_effective_on_every_entry() {
    let res = rich(&[0, 1, 2, 3]);
    let c = run(&res);
    assert!(c.build_stats().rejected > 0);
    // 1. The accounting walk.
    let mut seen = 0;
    summary::walk(&res, &c, &cancel_never, |v, _| {
        seen += 1;
        assert_eq!(c.effective(&res, v.node).unwrap().primary, v.primary);
        true
    })
    .unwrap();
    assert_eq!(seen, res.len());
    // 2. Listing tags, per directory and per entry.
    for i in 0..res.len() {
        let dir = NodeId::from_index(i);
        c.child_tags(&res, dir, |child, tag| {
            assert_eq!(tag, c.tag(&res, child).unwrap());
            assert_eq!(
                tag.map(|t| (t.rule, t.confidence)),
                c.primary(&res, child)
                    .unwrap()
                    .map(|e| (e.rule, e.confidence))
            );
        })
        .unwrap();
    }
    // 3. Artifact roots (report rows, drill-downs) carry what `effective`
    //    says about their entry.
    let s = Summary::compute(&res, &c, &cancel_never).unwrap();
    for r in s.artifacts().iter().filter(|r| r.primary) {
        let p = c.primary(&res, r.node).unwrap().unwrap();
        assert!(p.is_direct());
        assert_eq!(
            (p.rule, p.confidence, p.provenance),
            (r.rule, r.confidence, r.provenance)
        );
    }
    // 4. Grouped figures, recomputed entry by entry from `effective`, for
    //    every partition and several selectors; contributions reconcile.
    let sels = [
        Selector::default(),
        sel(&[Ecosystem::Claude, Ecosystem::Macos], &[]),
        sel(&[], &[Kind::Cache, Kind::Session, Kind::Project]),
        sel(&[Ecosystem::Rust], &[Kind::Build, Kind::Cache]),
    ];
    for sl in &sels {
        for by in GroupBy::ALL {
            let mut want: std::collections::HashMap<GroupKey, (u64, u64)> = Default::default();
            for i in 0..res.len() {
                let id = NodeId::from_index(i);
                let n = res.node(id);
                if res
                    .node(id)
                    .parent()
                    .is_some_and(|p| res.node(p).state().skipped())
                {
                    continue; // inside a skipped subtree (never entered)
                }
                let Some(e) = c.primary(&res, id).unwrap() else {
                    continue;
                };
                if !sl.accepts(e.rule()) {
                    continue;
                }
                let w = want
                    .entry(GroupKey::of(by, e.rule, e.confidence))
                    .or_default();
                if !n.state().skipped() {
                    w.0 += n.allocated();
                }
                w.1 += 1;
            }
            let got: std::collections::HashMap<GroupKey, (u64, u64)> = s
                .groups_where(by, sl)
                .iter()
                .map(|g| (g.id, (g.exclusive.allocated, g.exclusive.entries)))
                .collect();
            assert_eq!(got, want, "{by:?} {sl:?}");
        }
    }
    assert_contributions_reconcile(&s);
}

#[test]
fn classification_is_independent_of_tree_order() {
    let base = {
        let res = rich(&[0, 1, 2, 3]);
        let c = run(&res);
        (label_set(&res, &c), c.direct_len())
    };
    for order in [[3, 2, 1, 0], [1, 3, 0, 2], [2, 0, 3, 1]] {
        let res = rich(&order);
        let c = run(&res);
        assert_eq!((label_set(&res, &c), c.direct_len()), base, "{order:?}");
    }
}

#[test]
fn review_classification_rejects_foreign_point_lookups() {
    let mut source = Fx::new(b"/Users/u/.codex");
    source.file(b"auth.json", 1);
    let source = source.build();
    let c = run(&source);
    let mut foreign = Fx::new(b"/elsewhere");
    foreign.file(b"notes.txt", 1);
    let foreign = foreign.build();
    assert_eq!(source.len(), foreign.len());
    let n = node(&foreign, "/elsewhere/notes.txt");
    let root = foreign.trees()[0];
    assert_eq!(c.primary(&foreign, n).unwrap_err(), ComputeError::Mismatch);
    assert_eq!(
        c.effective(&foreign, n).unwrap_err(),
        ComputeError::Mismatch
    );
    assert_eq!(c.tag(&foreign, n).unwrap_err(), ComputeError::Mismatch);
    assert_eq!(
        c.child_tags(&foreign, root, |_, _| panic!("foreign child visited")),
        Err(ComputeError::Mismatch)
    );
    let source = source.with_timing(std::time::SystemTime::UNIX_EPOCH, std::time::Duration::ZERO);
    assert_eq!(
        c.primary(&source, n).unwrap().unwrap().rule().id,
        "codex.auth"
    );
    assert!(c.tag(&source, n).unwrap().is_some());
    assert!(c.effective(&source, n).unwrap().primary.is_some());
    let mut children = Vec::new();
    c.child_tags(&source, source.trees()[0], |id, tag| {
        children.push((id, tag))
    })
    .unwrap();
    assert_eq!(children, vec![(n, c.tag(&source, n).unwrap())]);
}

#[test]
fn review_claude_global_config_needs_the_resolved_override() {
    let mut fx = Fx::new(HOME);
    fx.file(b".claude.json", 1)
        .file(b".claude/.claude.json", 1)
        .file(b"moved/.claude.json", 1)
        .dir(b"wrong/.claude.json");
    let res = fx.build();
    for override_dir in [
        None,
        Some("/Users/u/.claude"),
        Some("/Users/u/moved"),
        Some("/Users/u/wrong"),
    ] {
        let home = std::path::Path::new("/Users/u");
        let targets = crate::targets::resolve(&crate::targets::Env {
            platform: crate::platform::Platform::Darwin,
            home: home.into(),
            getenv: &|k| {
                override_dir
                    .filter(|_| k == "CLAUDE_CONFIG_DIR")
                    .map(str::to_owned)
            },
            read_file: &|_| None,
            probe: None,
        });
        let c = classify(
            &res,
            &Locations::from_targets(crate::platform::Platform::Darwin, home, &targets),
            1,
            &cancel_never,
        )
        .unwrap();
        assert_eq!(
            primary(&res, &c, "/Users/u/.claude.json").unwrap().0,
            "claude.global-config"
        );
        for dir in ["/Users/u/.claude", "/Users/u/moved", "/Users/u/wrong"] {
            let p = format!("{dir}/.claude.json");
            assert_eq!(
                ids(&res, &c, &p).contains(&"claude.config-dir-global-config"),
                override_dir == Some(dir) && dir != "/Users/u/wrong"
            );
        }
    }
}
