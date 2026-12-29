#!/usr/bin/env python3
"""Install and test Sweep with Homebrew on a disposable GitHub runner of a released platform."""

import argparse
from contextlib import ExitStack
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import tempfile
from threading import Thread

import release_archive as archive
from release_archive import (LINUX_ARM64, LINUX_X86_64, MACOS, SUMS, TARGETS, require,
                             sha256)
from release_draft import checkout_identity
from release_homebrew import (FORMULA, REPO, VERSION, binding, formula, git, inspect_package,
                              native_digests, url)

NAME = REPO + "/sweep"
ROOT = Path(__file__).resolve().parents[1]
# Homebrew's default prefixes. Linux runners have it installed but not on PATH.
PREFIXES = {"Darwin": "/opt/homebrew", "Linux": "/home/linuxbrew/.linuxbrew"}
# Homebrew's names for the Linux systems. All its other names are macOS versions.
LINUX_TAGS = {"arm64_linux": LINUX_ARM64, "x86_64_linux": LINUX_X86_64}


def native_target():
    """The released platform of this host. There is no fallback to a similar one."""
    system = {"Darwin": "macos", "Linux": "linux"}.get(platform.system())
    found = [target for target in TARGETS if target.platform.split("/")[0] == system
             and target.machine == platform.machine()]
    require(len(found) == 1, "no released package for this host")
    return found[0]


def commit(repo, message):
    git(repo, "-c", "user.name=Sweep fixture", "-c", "user.email=fixture@example.invalid",
        "commit", "-qm", message)


def fixture_version(source, version):
    for name in ("Cargo.toml", "Cargo.lock"):
        path = source / name
        text, changes = re.subn(r'(?m)^name = "sweep-disk"\nversion = "[^"\n]+"$',
                                f'name = "sweep-disk"\nversion = "{version}"', path.read_text())
        require(changes == 1, "fixture version")
        path.write_text(text)
        git(source, "add", name)
    if git(source, "diff", "--cached", "--name-only"):
        commit(source, f"Prepare disposable Sweep {version}")


def complete_sums(directory, version, target):
    """SHA256SUMS as a release has it. Stand-in rows replace the other platforms."""
    name = archive.archive_name(version, target)
    digests = native_digests(version, target, sha256((directory / name).read_bytes()))
    (directory / SUMS).write_text(archive.sums_text(digests), encoding="ascii")


def packages(lab, target):
    """Exercise a prerelease checkout, then qualify two stable private builds."""
    source = lab / "source"
    git(ROOT, "clone", "-q", "--no-tags", "--no-hardlinks", str(ROOT), str(source))
    fixture_version(source, "0.2.0-rc.1")
    print("Rehearsing from disposable checkout 0.2.0-rc.1", flush=True)
    for version in ("0.9.0", "0.10.0"):
        fixture_version(source, version)
        package = lab / f"package-{version}"
        subprocess.run(["python3", "-B", "scripts/release_candidate.py", "--package", package],
                       cwd=source, check=True)
        complete_sums(package, version, target)
        yield package


def serve(directory, cleanup):
    directory.mkdir()
    handler = partial(SimpleHTTPRequestHandler, directory=str(directory))
    server = cleanup.enter_context(ThreadingHTTPServer(("127.0.0.1", 0), handler))
    thread = Thread(target=server.serve_forever)
    thread.start()
    cleanup.callback(thread.join)
    cleanup.callback(server.shutdown)
    return f"http://127.0.0.1:{server.server_port}"


def check_selection(info, version, digests, target, source):
    """What Homebrew itself selects on every system it knows, not only on this one."""
    expected = {other: (source if other == target else url(version, name), digests[name])
                for other, name in zip(TARGETS, archive.archive_names(version), strict=True)}
    # variations lists the systems that differ from this host, with what differs.
    selected = [(target, info["urls"]["stable"])] + [
        (LINUX_TAGS.get(system, MACOS), values.get("urls", info["urls"])["stable"])
        for system, values in info["variations"].items()]
    for other, stable in selected:
        require((stable["url"], stable["checksum"]) == expected[other],
                f"package selected for {other.triple}")
    require({other for other, _ in selected} == set(TARGETS), "platforms known to Homebrew")


def smoke(lab, packages, rehearsal, target):
    tap = lab / "tap"
    git(lab, "init", "-q", "-b", "main", str(tap))
    (tap / "Formula").mkdir()
    home = lab / "home"
    home.mkdir()
    env = dict(HOME=str(home), XDG_CONFIG_HOME=str(home / ".config"),
               HOMEBREW_CACHE=str(home / "cache"), LANG="en_US.UTF-8",
               HOMEBREW_NO_AUTO_UPDATE="1", HOMEBREW_NO_ANALYTICS="1",
               HOMEBREW_NO_INSTALL_CLEANUP="1", HOMEBREW_NO_AUTOREMOVE="1",
               HOMEBREW_NO_INSTALLED_DEPENDENTS_CHECK="1",
               PATH=f"{PREFIXES[platform.system()]}/bin:{os.environ['PATH']}")

    def brew(*args, stderr=None):
        print("brew", *args, flush=True)
        return subprocess.check_output(["brew", *args], cwd=home, env=env, stderr=stderr,
                                       text=True).strip()

    prefix = Path(brew("--prefix"))
    require(str(prefix) == PREFIXES[platform.system()], "default Homebrew prefix")
    link = prefix / "bin/sweep"
    cellar = Path(brew("--cellar")) / "sweep"
    require(REPO not in brew("tap").splitlines() and not os.path.lexists(link)
            and not os.path.lexists(cellar), "need a clean disposable Homebrew runner")
    with ExitStack() as cleanup:
        downloads = lab / "downloads"
        server = serve(downloads, cleanup)
        for index, directory in enumerate(packages):
            path, = directory.glob(f"sweep-*-{target.triple}{target.suffix}")
            version = path.name.removeprefix("sweep-").removesuffix(
                f"-{target.triple}{target.suffix}")
            digest, members, revision = inspect_package(directory, version, target)
            digests = archive.read_sums(directory / SUMS, version)
            require(digests == native_digests(version, target, digest), "unexpected checksum inputs")
            ruby = formula(version, digests)
            public = url(version, path.name).encode()
            source = f"{server}/{path.name}"
            require(ruby.count(public) == 1, "expected one package URL")
            local = ruby.replace(public, source.encode())
            require(local.replace(source.encode(), public) == ruby, "unexpected local formula change")
            served = downloads / path.name
            shutil.copyfile(path, served)
            require(sha256(served.read_bytes()) == digest, "loopback archive differs")
            (tap / FORMULA).write_bytes(local)
            git(tap, "add", FORMULA)
            commit(tap, f"Sweep {version}")
            if index == 0:
                brew("tap", REPO, tap.as_uri())
                cleanup.callback(brew, "untap", REPO)
                checkout = Path(brew("--repository", REPO))
            else:
                brew("update")
            require((checkout / FORMULA).read_bytes() == local, "tap formula mismatch")
            if not rehearsal:
                require((version, revision) == checkout_identity(), "wrong candidate revision")
            if rehearsal and not index:
                served.write_bytes(b"damaged fixture")
                try:
                    brew("install", NAME, stderr=subprocess.STDOUT)
                except subprocess.CalledProcessError as error:
                    require(sha256(served.read_bytes()) in error.output
                            and not os.path.lexists(link) and not cellar.exists(),
                            "expected checksum rejection before installation")
                    print(f"Homebrew rejected the damaged {path.name}", flush=True)
                else:
                    raise archive.Failure("Homebrew installed the damaged archive")
                shutil.copyfile(path, served)
            brew("upgrade" if index else "install", NAME)
            if not index:
                cleanup.callback(brew, "uninstall", NAME)
            else:
                # Automatic cleanup is off. Remove only the old fixture keg
                # before uninstalling the linked version and untapping.
                cleanup.callback(brew, "cleanup", NAME)
            keg = cellar / version
            info, = json.loads(brew("info", "--json=v2", "--variations", NAME))["formulae"]
            require(info["full_name"] == NAME and info["versions"]["stable"] == version,
                    "formula discovery")
            check_selection(info, version, digests, target, source)
            print(f"selected {source} · SHA-256 {digest}", flush=True)
            require(link.samefile(keg / "bin/sweep"), "wrong linked Sweep")
            for member in ("sweep", "LICENSE", "THIRD-PARTY-NOTICES.txt"):
                installed = keg / ("bin" if member == "sweep" else "share/doc/sweep") / member
                require(installed.read_bytes() == members[member], "installed bytes")
            result = subprocess.check_output(["sweep", "version"], cwd=home, env=env, text=True)
            require(result.startswith(f"sweep {version} (commit {revision[:12]}, ")
                    and result.strip().endswith(f" {target.platform}"), "installed provenance")
            print(result.strip(), "· verified payload", flush=True)
            brew("test", NAME)
    require(not os.path.lexists(link) and not cellar.exists()
            and REPO not in brew("tap").splitlines(), "uninstall or untap incomplete")
    print(f"Homebrew verification passed on {target.triple}")


def identify(package, target):
    """Pin the candidate before Homebrew and repeat after all cleanup."""
    version, revision = checkout_identity()
    path = package / archive.RECORD
    require(path.is_file() and not path.is_symlink(), "missing qualification record")
    data = path.read_bytes()
    record = archive.read_record(data)
    require(record["target"] == target.triple and record["version"] == version
            and record["revision"] == revision == os.environ["GITHUB_SHA"], "wrong package identity")
    name = archive.archive_name(version, target)
    packed = archive.read_archive(package / name)
    size, digest = len(packed), sha256(packed)
    require(record["archive"] == dict(name=name, size=size, sha256=digest),
            "archive differs from its original record")
    proof = binding(version, revision, target, size, digest) if VERSION.fullmatch(version) else "prerelease"
    return sha256(data), proof, version, name


def qualify(package, target):
    pinned = identify(package, target)
    original, proof, version, name = pinned
    require((original, proof) == (os.environ["ORIGINAL"], os.environ["BINDING"]),
            "candidate changed before Homebrew")
    if VERSION.fullmatch(version):
        with tempfile.TemporaryDirectory() as tmp:
            lab = Path(tmp)
            local = lab / "candidate"
            local.mkdir()
            shutil.copyfile(package / name, local / name)
            require(sha256((local / name).read_bytes()) == proof.split()[0], "candidate copy")
            complete_sums(local, version, target)
            smoke(lab, [local], False, target)
    else:
        print(f"Homebrew only distributes stable versions, keeping {version} archive checks")
    require(identify(package, target) == pinned, "candidate changed during Homebrew")
    with open(os.environ["GITHUB_OUTPUT"], "a") as output:
        print(f"{target.triple}={original}", file=output)
    if VERSION.fullmatch(version):
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as summary:
            print(f"Homebrew installed and tested a loopback copy of `{name}` "
                  f"at `{proof.split()[0]}`. Ubuntu checks public downloads separately.", file=summary)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--package", type=Path)
    mode.add_argument("--identify", type=Path)
    mode.add_argument("--rehearse", action="store_true")
    parser.add_argument("--target", type=archive.target_of, required=True,
                        help="the platform this runner must have")
    args = parser.parse_args()
    require(os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted",
            "need a disposable GitHub-hosted runner")
    require(native_target() == args.target, "runner is not the expected platform")
    if args.identify:
        digest, proof, _, _ = identify(args.identify, args.target)
        with open(os.environ["GITHUB_OUTPUT"], "a") as output:
            print(f"digest={digest}\nbinding={proof}", file=output)
    elif args.package:
        qualify(args.package, args.target)
    else:
        with tempfile.TemporaryDirectory() as tmp:
            lab = Path(tmp)
            smoke(lab, packages(lab, args.target), True, args.target)
