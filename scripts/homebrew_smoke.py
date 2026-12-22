#!/usr/bin/env python3
"""Install and test Sweep on a disposable Apple silicon GitHub runner."""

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
from release_archive import MACOS, SUMS, require, sha256
from release_homebrew import FORMULA, REPO, formula, git, inspect_package, url

NAME = REPO + "/sweep"
ROOT = Path(__file__).resolve().parents[1]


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


def complete_sums(directory, version):
    """SHA256SUMS as a release has it. Stand-in rows replace the Linux archives."""
    name = archive.archive_name(version, MACOS)
    digests = {other: sha256(other.encode()) for other in archive.archive_names(version)}
    digests[name] = sha256((directory / name).read_bytes())
    (directory / SUMS).write_text(archive.sums_text(digests), encoding="ascii")


def packages(lab):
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
        complete_sums(package, version)
        yield package


def serve_zips(directory, cleanup):
    directory.mkdir()
    handler = partial(SimpleHTTPRequestHandler, directory=str(directory))
    server = cleanup.enter_context(ThreadingHTTPServer(("127.0.0.1", 0), handler))
    thread = Thread(target=server.serve_forever)
    thread.start()
    cleanup.callback(thread.join)
    cleanup.callback(server.shutdown)
    return f"http://127.0.0.1:{server.server_port}"


def smoke(lab, packages, rehearsal):
    tap = lab / "tap"
    git(lab, "init", "-q", "-b", "main", str(tap))
    (tap / "Formula").mkdir()
    home = lab / "home"
    home.mkdir()
    env = dict(os.environ, HOME=str(home), XDG_CONFIG_HOME=str(home / ".config"),
               HOMEBREW_NO_AUTO_UPDATE="1", HOMEBREW_NO_ANALYTICS="1",
               HOMEBREW_NO_INSTALL_CLEANUP="1", HOMEBREW_NO_AUTOREMOVE="1",
               HOMEBREW_NO_INSTALLED_DEPENDENTS_CHECK="1")

    def brew(*args, stderr=None):
        print("brew", *args, flush=True)
        return subprocess.check_output(["brew", *args], cwd=home, env=env, stderr=stderr,
                                       text=True).strip()

    prefix = Path(brew("--prefix"))
    env["PATH"] = f"{prefix}/bin:{env['PATH']}"
    link = prefix / "bin/sweep"
    cellar = Path(brew("--cellar")) / "sweep"
    require(REPO not in brew("tap").splitlines() and not os.path.lexists(link)
            and not os.path.lexists(cellar), "need a clean disposable Homebrew runner")
    with ExitStack() as cleanup:
        if rehearsal:
            downloads = lab / "downloads"
            server = serve_zips(downloads, cleanup)
        for index, directory in enumerate(packages):
            path, = directory.glob("sweep-*.zip")
            version = path.name.removeprefix("sweep-").removesuffix(f"-{MACOS.triple}.zip")
            digest, members, revision = inspect_package(directory, version)
            ruby = formula(version, digest)
            if rehearsal:
                # Only the disposable package URL differs from the published formula.
                ruby = ruby.replace(url(version, path.name).encode(), f"{server}/{path.name}".encode())
                served = downloads / path.name
                shutil.copyfile(path, served)
            else:
                require(ruby == (directory / FORMULA).read_bytes(), "generated formula changed")
            (tap / FORMULA).write_bytes(ruby)
            git(tap, "add", FORMULA)
            commit(tap, f"Sweep {version}")
            if index == 0:
                brew("tap", REPO, tap.as_uri())
                cleanup.callback(brew, "untap", REPO)
                checkout = Path(brew("--repository", REPO))
            else:
                brew("update")
            require((checkout / FORMULA).read_bytes() == ruby, "tap formula mismatch")
            if rehearsal and not index:
                served.write_bytes(b"damaged fixture")
                try:
                    brew("install", NAME, stderr=subprocess.STDOUT)
                except subprocess.CalledProcessError as error:
                    require(sha256(served.read_bytes()) in error.output
                            and not os.path.lexists(link) and not cellar.exists(),
                            "expected checksum rejection before installation")
                    print("Homebrew rejected the damaged ZIP", flush=True)
                else:
                    raise archive.Failure("Homebrew installed the damaged ZIP")
                shutil.copyfile(path, served)
            brew("upgrade" if index else "install", NAME)
            if not index:
                cleanup.callback(brew, "uninstall", NAME)
            else:
                # Automatic cleanup is off. Remove only the old fixture keg
                # before uninstalling the linked version and untapping.
                cleanup.callback(brew, "cleanup", NAME)
            keg = cellar / version
            info, = json.loads(brew("info", "--json=v2", NAME))["formulae"]
            require(info["full_name"] == NAME and info["versions"]["stable"] == version
                    and info["urls"]["stable"]["checksum"] == digest, "formula discovery")
            require(link.samefile(keg / "bin/sweep"), "wrong linked Sweep")
            for member in ("sweep", "LICENSE", "THIRD-PARTY-NOTICES.txt"):
                installed = keg / ("bin" if member == "sweep" else "share/doc/sweep") / member
                require(installed.read_bytes() == members[member], "installed bytes")
            result = subprocess.check_output(["sweep", "version"], cwd=home, env=env, text=True)
            require(result.startswith(f"sweep {version} (commit {revision[:12]}, ")
                    and result.strip().endswith(" macos/aarch64"), "installed provenance")
            print(result.strip(), "· verified payload", flush=True)
            brew("test", NAME)
    require(not os.path.lexists(link) and not cellar.exists()
            and REPO not in brew("tap").splitlines(), "uninstall or untap incomplete")
    print("Homebrew verification passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--package", type=Path)
    mode.add_argument("--rehearse", action="store_true")
    args = parser.parse_args()
    require(os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted"
            and platform.system() == "Darwin" and platform.machine() == "arm64",
            "need a disposable GitHub-hosted Apple silicon runner")
    with tempfile.TemporaryDirectory() as tmp:
        lab = Path(tmp)
        smoke(lab, packages(lab) if args.rehearse else [args.package], args.rehearse)
