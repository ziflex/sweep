#!/usr/bin/env python3
"""Build and exercise a locked Cargo archive on one native runner."""

import argparse
import json
import os
from pathlib import Path
import platform
import subprocess
import tarfile
import tempfile
import tomllib

from release_archive import CARGO_PACKAGE, require, sha256


def output(*args, **kwargs):
    return subprocess.check_output(args, text=True, **kwargs).strip()


def package(version, *, verify):
    base = ["cargo", "package", "--locked"]
    listed = output(*base, "--list").splitlines()
    subprocess.run(base + ([] if verify else ["--no-verify"]), check=True)
    path = Path("target/package") / f"{CARGO_PACKAGE}-{version}.crate"
    digest = sha256(path.read_bytes())
    if verify:
        subprocess.run(["cargo", "publish", "--locked", "--dry-run", "--registry", "crates-io"],
                       check=True)
        require(sha256(path.read_bytes()) == digest, "publish dry run changed the package")
    print(f"{path.name}: {len(listed)} files, {path.stat().st_size} bytes, SHA-256 {digest}", flush=True)
    return path, listed, digest


def unpack(path, listed, lab, version):
    root = lab / path.stem
    git = subprocess.run(["git", "rev-parse", "--show-toplevel"], cwd=lab, capture_output=True,
                         env=dict(os.environ, LC_ALL="C"))
    require(git.returncode != 0 and b"not a git repository" in git.stderr, "temporary directory in Git")
    with tarfile.open(path) as archive:
        require(sorted(archive.getnames()) == sorted(f"{root.name}/{name}" for name in listed)
                and all(m.isfile() for m in archive), "unexpected crate contents")
        archive.extractall(lab, filter="data")
    for name in ("Cargo.lock", "LICENSE", "README-crates.md", "build.rs"):
        require((root / name).read_bytes() == Path(name).read_bytes(), f"packaged {name}")
    require((root / "Cargo.toml.orig").read_bytes() == Path("Cargo.toml").read_bytes(), "manifest")
    vcs = json.loads((root / ".cargo_vcs_info.json").read_bytes())
    revision = output("git", "rev-parse", "HEAD")
    require(vcs["git"] == {"sha1": revision}, "uncommitted package or revision mismatch")
    manifest = tomllib.loads((root / "Cargo.toml").read_text())
    pkg = manifest["package"]
    require(pkg["name"] == CARGO_PACKAGE and pkg["version"] == version
            and pkg["default-run"] == manifest["lib"]["name"] == "sweep"
            and [b["name"] for b in manifest["bin"]] == ["sweep"]
            and pkg["publish"] == ["crates-io"], "normalized Cargo identity")
    for kind in ("bin", "test", "example", "bench"):
        for target in manifest[kind]:
            require((root / target["path"]).is_file(), f"missing {kind}")
    print(f"Verified manifest, lock and archive at {revision}", flush=True)
    return root


def provenance(lab, source):
    # Run build.rs directly to test discovery without building three more binaries.
    script = lab / "metadata"
    subprocess.run(["rustc", "--edition=2024", "build.rs", "-o", script], check=True)
    commit = output("git", "rev-parse", "HEAD")
    date = output("git", "log", "-1", "--format=%cs")
    env = os.environ.copy()
    for key in ("SWEEP_GIT_COMMIT", "SWEEP_GIT_DATE"):
        env.pop(key, None)

    def check(directory, sha="", day=""):
        lines = output(script, cwd=directory, env=env).splitlines()
        require(f"cargo:rustc-env=SWEEP_BUILD_COMMIT={sha}" in lines
                and f"cargo:rustc-env=SWEEP_BUILD_DATE={day}" in lines, "build provenance")

    check(".", commit, date)
    check(source)
    with tempfile.TemporaryDirectory(dir="target") as nested:
        check(nested)
    env.update(SWEEP_GIT_COMMIT=commit, SWEEP_GIT_DATE=date)
    check(lab, commit, date)
    check(source)


def install(source, lab, version):
    prefix = lab / "prefix"
    binary = prefix / "bin/sweep"
    env = dict(os.environ, CARGO_TARGET_DIR=str(lab / "fresh"))
    command = ["cargo", "install", "--locked", "--path", source, "--root"]
    other = lab / "occupied/bin/sweep"
    other.parent.mkdir(parents=True)
    other.write_bytes(b"unrelated executable")
    other.chmod(0o755)
    conflict = subprocess.run([*command, lab / "occupied"], env=env, capture_output=True)
    require(conflict.returncode != 0 and b"already exists" in conflict.stderr
            and other.read_bytes() == b"unrelated executable"
            and os.access(other, os.X_OK), "unrelated executable conflict")

    subprocess.run([*command, prefix], env=env, check=True)
    result = output(binary, "version")
    system = {"Darwin": "macos", "Linux": "linux"}[platform.system()]
    arch = {"arm64": "aarch64"}.get(platform.machine(), platform.machine())
    compiler = " ".join(output("rustc", "--version").split()[:2])
    require(result == f"sweep {version} {compiler} {system}/{arch}", "installed version")
    require("Usage: sweep" in output(binary, "--help"), "installed help")
    fixture = lab / "fixture"
    fixture.mkdir()
    sample = fixture / "sample"
    sample.write_bytes(b"sweep")
    report = json.loads(output(binary, "scan", fixture, "--json", "--no-progress"))
    require(report["kind"] == "scan" and report["schema_version"] == 1
            and report["tool"] == {"name": "sweep", "version": version}
            and report["scan"]["complete"] and report["totals"]["files"] == 1
            and list(fixture.iterdir()) == [sample] and sample.read_bytes() == b"sweep",
            "installed read-only scan")
    subprocess.run(["cargo", "uninstall", "--root", prefix, CARGO_PACKAGE], check=True)
    require(not binary.exists(), "uninstall")
    print(f"{result}: conflict preserved, help, read-only JSON scan and uninstall passed")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--verify", action="store_true", help="also verify build and dry-run publish")
    args = parser.parse_args()
    version = tomllib.loads(Path("Cargo.toml").read_text())["package"]["version"]
    path, listed, _ = package(version, verify=args.verify)
    with tempfile.TemporaryDirectory() as temp:
        lab = Path(temp).resolve()
        source = unpack(path, listed, lab, version)
        subprocess.run(["cargo", "test", "--locked", "--test", "readonly"], cwd=source, check=True)
        provenance(lab, source)
        install(source, lab, version)


if __name__ == "__main__":
    main()
