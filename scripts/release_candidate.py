#!/usr/bin/env python3
"""Build and verify the committed Sweep executable. See docs/release-build.md."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]
SMOKE = "tui::sweep::tests::pty::release::smoke"
MARKER = "sweep-candidate-"


class Failure(Exception):
    """Only fixed categories, never native error messages or paths."""


def require(condition, category):
    if not condition:
        raise Failure(category)


def run(category, *args, cwd=ROOT, env=None, data=None):
    result = subprocess.run(args, cwd=cwd, env=env, input=data, capture_output=True)
    require(result.returncode == 0, category)
    return result.stdout


def aliases(path):
    # rustc, Cargo and the linker may use different spellings of one root.
    for root in {path.absolute(), path.resolve()}:
        yield root
        for prefix in ("tmp", "var", "etc"):
            private = Path("/private") / prefix
            if root.is_relative_to(private):
                yield Path("/") / prefix / root.relative_to(private)


def local_roots():
    # Not the working directory: the executable embeds system paths such as
    # /usr/local and /tmp, so checking from one of them would always fail.
    # Other build locations are supplied with --prefix.
    home = Path.home()
    cargo = Path(os.environ.get("CARGO_HOME", home / ".cargo"))
    return {
        "home": home,
        "checkout": ROOT,
        "cargo": cargo,
        "registry": cargo / "registry",
        "toolchain": Path(os.environ.get("RUSTUP_HOME", home / ".rustup")),
        "target": Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")),
    }


def check_paths(binary, roots):
    try:
        require(binary.is_file(), "binary input")
        raw = binary.read_bytes()
    except OSError:
        raise Failure("binary input") from None
    require(raw, "empty binary")
    matches = [
        label for label, path in roots.items()
        if any(os.fsencode(alias) in raw for alias in aliases(path))
    ]
    # Also catches shortened synthetic paths after the build lab is gone.
    if MARKER.encode() in raw:
        matches.append("synthetic prefix")
    require(not matches, "embedded paths (" + ", ".join(matches) + ")")
    return raw


def verify(binary, roots):
    raw = check_paths(binary, roots)
    # Little-endian, 64-bit Mach-O, CPU_TYPE_ARM64, MH_EXECUTE.
    require(len(raw) >= 32 and raw[:8] == bytes.fromhex("cffaedfe0c000001")
            and int.from_bytes(raw[12:16], "little") == 2, "arm64 Mach-O")
    return hashlib.sha256(raw).hexdigest()


def remap(roots):
    # rustc uses the last matching prefix. Keep crate-relative filenames
    # and line numbers, and leave compiler diagnostics and dep-info usable.
    paths = {p: label for label, root in roots.items() for p in aliases(root)}
    flags = [f"--remap-path-prefix={p}=/sweep/{paths[p]}"
             for p in sorted(paths, key=lambda x: len(x.parts))]
    flags.append("--remap-path-scope=macro,debuginfo,object,coverage")
    return "\x1f".join(flags)


def build(lab, output):
    require(platform.system() == "Darwin" and platform.machine() == "arm64",
            "native macOS arm64 host")
    sha = run("revision", "git", "rev-parse", "HEAD").decode().strip()
    date = run("commit date", "git", "log", "-1", "--format=%cs", sha).decode().strip()
    print(f"source {sha} ({date})", flush=True)
    src = lab / "sweep-candidate-checkout"
    home = lab / "sweep-candidate-home"
    cache = lab / "sweep-candidate-cargo"
    tmp = lab / "sweep-candidate-temp"
    for directory in (src, home, cache, tmp):
        directory.mkdir()
    archive = run("source export", "git", "archive", "--format=tar", sha)
    run("source extraction", "/usr/bin/tar", "-xf", "-", cwd=src, data=archive)
    pin = tomllib.loads((src / "rust-toolchain.toml").read_text())["toolchain"]["channel"]
    version = tomllib.loads((src / "Cargo.toml").read_text())["package"]["version"]
    roots = local_roots()
    roots.update({
        "lab": lab, "source": src, "build-home": home, "cache": cache,
        "dependencies": cache / "registry" / "src", "temp": tmp,
        "build-target": src / "target",
    })
    env = {
        "PATH": os.environ["PATH"], "HOME": str(home), "TMPDIR": str(tmp),
        "RUSTUP_HOME": str(roots["toolchain"]), "CARGO_HOME": str(cache),
        "CARGO_TARGET_DIR": str(src / "target"),
        "SWEEP_GIT_COMMIT": sha, "SWEEP_GIT_DATE": date,
    }
    rustc = run("compiler", "rustc", f"+{pin}", "--version", cwd=src, env=env)
    require(rustc.split()[:2] == [b"rustc", pin.encode()], "compiler pin")
    roots["sysroot"] = Path(os.fsdecode(run(
        "sysroot", "rustc", f"+{pin}", "--print", "sysroot", cwd=src, env=env
    ).strip()))
    cargo = ["cargo", f"+{pin}"]
    print(f"rustc {pin} · locked release build", flush=True)
    run("locked release build", *cargo, "build", "--locked", "--release", "--bin", "sweep",
        cwd=src, env=dict(env, CARGO_ENCODED_RUSTFLAGS=remap(roots),
                         CARGO_PROFILE_RELEASE_STRIP="debuginfo",
                         CARGO_PROFILE_RELEASE_SPLIT_DEBUGINFO="packed"))
    binary = src / "target/release/sweep"
    symbols = binary.with_suffix(".dSYM")
    require((symbols / "Contents/Resources/DWARF/sweep").is_file(), "separate dSYM")
    digest = verify(binary, roots)
    print(f"arm64 Mach-O · paths clear · separate dSYM · SHA-256 {digest}", flush=True)

    fixture = home / "fixture"
    fixture.mkdir()
    (fixture / "sample").write_bytes(b"sweep")
    runtime = {"PATH": "/usr/bin:/bin", "HOME": str(home), "TERM": "dumb"}
    expected = f"sweep {version} (commit {sha[:12]}, {date}) rustc {pin} macos/aarch64"
    actual = run("version", binary, "version", cwd=home, env=runtime)
    require(actual.decode().strip() == expected, "version provenance")
    help_text = run("help", binary, "--help", cwd=home, env=runtime)
    require(b"Usage: sweep" in help_text and b"explore" in help_text, "help content")
    doc = json.loads(run("scan", binary, "scan", "fixture", "--json", cwd=home, env=runtime))
    # Directories can contribute their own logical bytes on APFS.
    children = doc["roots"][0]["entry"]["children"]
    require(doc["kind"] == "scan" and doc["schema_version"] == 1
            and doc["scan"]["complete"] and doc["totals"]["files"] == 1
            and len(children) == 1 and children[0]["name"] == "sample"
            and children[0]["logical_bytes"] == 5, "synthetic scan")
    require(verify(binary, roots) == digest, "pre-PTY digest")
    print("version, help and JSON passed · checking confined PTY", flush=True)

    # The supervisor needs the actual account home. Its existing sandbox
    # launcher supplies a different synthetic HOME to the production binary.
    log = run("confined release PTY", *cargo, "test", "--locked", "--lib", SMOKE,
              "--", "--ignored", "--exact", cwd=src,
              env=dict(env, HOME=str(roots["home"])))
    require(f"test {SMOKE} ... ok".encode() in log.splitlines(), "missing PTY pass")
    require(verify(binary, roots) == digest, "post-PTY digest")
    if output is not None:
        output.mkdir()
        shutil.copytree(symbols, output / "symbols/sweep.dSYM")
        (output / "bin").mkdir()
        saved = output / "bin/sweep"
        shutil.copy2(binary, saved)
        require(verify(saved, roots) == digest, "saved executable digest")
    print("confined PTY passed · digest unchanged")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--output", type=Path, help="keep verified files in a new directory")
    mode.add_argument("--check", type=Path, help="check existing executable bytes only")
    parser.add_argument("--prefix", action="append", type=Path, default=[],
                        help="additional build root to reject with --check, such as a "
                             "checkout outside your home directory (repeatable)")
    args = parser.parse_args()
    try:
        if args.check is not None:
            roots = local_roots()
            roots.update({f"extra-{i}": p for i, p in enumerate(args.prefix)})
            print("arm64 Mach-O · paths clear · SHA-256", verify(args.check, roots))
        else:
            require(not args.prefix, "prefix requires check mode")
            with tempfile.TemporaryDirectory(dir="/private/tmp", prefix=MARKER) as lab:
                build(Path(lab), args.output)
    except Failure as error:
        print(f"FAIL · {error}", file=sys.stderr)
        return 1
    except (OSError, ValueError, KeyError, IndexError, TypeError, RuntimeError):
        print("FAIL · environment, file or output validation", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
