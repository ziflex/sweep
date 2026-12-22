#!/usr/bin/env python3
"""Build, verify and package the committed Sweep executable. See docs/release-build.md."""

import argparse
from contextlib import ExitStack
from dataclasses import dataclass
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import tomllib

import release_archive as archive
from release_archive import (LINUX_ARM64, LINUX_X86_64, MACOS, MARKER, RECORD, SUMS, TARGETS,
                             Failure, aliases, require)
import release_linux as linux

ROOT = Path(__file__).resolve().parents[1]
SMOKE = "tui::sweep::tests::pty::release::smoke"
REPORT = "PACKAGE-REPORT.txt"
# V1 ships the linker's ad hoc signature: no Developer ID and no Team ID.
AD_HOC = ("adhoc", "not set")
SYSTEM_PATH = "/usr/bin:/bin:/usr/sbin:/sbin"
# Both images provide glibc 2.35 for x86-64 and arm64. The digests name the
# index of both architectures, so the build and the clean userland do not
# depend on the runner's distribution. See docs/release-build.md to move them.
BUILD_IMAGE = ("buildpack-deps:22.04@sha256:"
               "222f1e60e65364f1cc494aedd1dee4ae0cf065d158d9f5e7aca0e72d1be82f2d")
BASELINE_IMAGE = ("ubuntu:22.04@sha256:"
                  "f8094bc50f643efc04935a4bc01e4050c7e117cfaefc6653c8215aa876f7762f")
# The rehearsal shell may write only below its own directory.
GUARD = """(version 1)
(allow default)
(deny file-write*)
(allow file-write* (subpath (param "WRITABLE")) (literal "/dev/null"))
"""
INCOMPLETE_PLAN = b"sweep: scan incomplete (see scan_totals.skipped in the JSON output)\n"


def run(category, *args, cwd=ROOT, env=None, data=None):
    result = subprocess.run(args, cwd=cwd, env=env, input=data, capture_output=True)
    require(result.returncode == 0, category)
    return result.stdout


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
    matches = archive.private_matches(raw, roots)
    require(not matches, "embedded paths (" + ", ".join(matches) + ")")
    return raw


def verify(binary, roots, target):
    raw = check_paths(binary, roots)
    if target == MACOS:
        require(archive.is_arm64_executable(raw), "arm64 Mach-O")
    else:
        require(linux.is_executable(raw, target), f"{target.platform} ELF")
    return hashlib.sha256(raw).hexdigest()


def check(binary, roots):
    """--check accepts an executable of any released platform."""
    raw = check_paths(binary, roots)
    for target in (LINUX_ARM64, LINUX_X86_64):
        if linux.is_executable(raw, target):
            return f"{linux.MACHINES[target].label} ELF", verify(binary, roots, target)
    return "arm64 Mach-O", verify(binary, roots, MACOS)


def remap(roots):
    # rustc uses the last matching prefix. Keep crate-relative filenames
    # and line numbers, and leave compiler diagnostics and dep-info usable.
    paths = {p: label for label, root in roots.items() for p in aliases(root)}
    flags = [f"--remap-path-prefix={p}=/sweep/{paths[p]}"
             for p in sorted(paths, key=lambda x: len(x.parts))]
    flags.append("--remap-path-scope=macro,debuginfo,object,coverage")
    return "\x1f".join(flags)


@dataclass
class Build:
    host: object
    lab: Path
    src: Path
    home: Path
    cache: Path
    tmp: Path
    env: dict
    roots: dict
    cargo: list
    sha: str
    date: str
    pin: str
    version: str
    binary: Path
    symbols: Path | None = None
    digest: str = ""

    @property
    def target(self):
        return self.host.target

    @property
    def reported(self):
        """The exact output of `sweep version`."""
        return (f"sweep {self.version} (commit {self.sha[:12]}, {self.date}) "
                f"rustc {self.pin} {self.target.platform}")

    def verify(self, binary):
        return verify(binary, self.roots, self.target)


def prepare(host, lab):
    """Export, build and check the committed revision. One build path only."""
    sha = run("revision", "git", "rev-parse", "HEAD").decode().strip()
    date = run("commit date", "git", "log", "-1", "--format=%cs", sha).decode().strip()
    print(f"source {sha} ({date})", flush=True)
    src = lab / "sweep-candidate-checkout"
    home = lab / "sweep-candidate-home"
    cache = lab / "sweep-candidate-cargo"
    tmp = lab / "sweep-candidate-temp"
    for directory in (src, home, cache, tmp):
        directory.mkdir()
    archive_bytes = run("source export", "git", "archive", "--format=tar", sha)
    run("source extraction", "tar", "-xf", "-", cwd=src, data=archive_bytes)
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
    b = Build(host, lab, src, home, cache, tmp, env, roots, ["cargo", f"+{pin}"], sha, date, pin,
              version, src / "target/release/sweep")
    print(f"rustc {pin} · locked release build for {b.target.triple}", flush=True)
    b.symbols = host.compile(b)
    binary = b.binary
    digest = b.digest = b.verify(binary)
    print(f"{b.target.platform} executable · paths clear"
          + (" · separate dSYM" if b.symbols else "") + f" · SHA-256 {digest}", flush=True)

    fixture = home / "fixture"
    fixture.mkdir()
    (fixture / "sample").write_bytes(b"sweep")
    runtime = {"PATH": "/usr/bin:/bin", "HOME": str(home), "TERM": "dumb"}
    actual = run("version", binary, "version", cwd=home, env=runtime)
    require(actual.decode().strip() == b.reported, "version provenance")
    help_text = run("help", binary, "--help", cwd=home, env=runtime)
    require(b"Usage: sweep" in help_text and b"explore" in help_text, "help content")
    doc = json.loads(run("scan", binary, "scan", "fixture", "--json", cwd=home, env=runtime))
    # Directories can contribute their own logical bytes.
    children = doc["roots"][0]["entry"]["children"]
    require(doc["kind"] == "scan" and doc["schema_version"] == 1
            and doc["scan"]["complete"] and doc["totals"]["files"] == 1
            and len(children) == 1 and children[0]["name"] == "sample"
            and children[0]["logical_bytes"] == 5, "synthetic scan")
    require(b.verify(binary) == digest, "pre-PTY digest")
    return b


def candidate(host, lab, output):
    b = prepare(host, lab)
    print("version, help and JSON passed · checking confined PTY", flush=True)
    host.smoke(b)
    require(b.verify(b.binary) == b.digest, "post-PTY digest")
    if output is not None:
        output.mkdir()
        if b.symbols:
            shutil.copytree(b.symbols, output / "symbols/sweep.dSYM")
        (output / "bin").mkdir()
        saved = output / "bin/sweep"
        shutil.copy2(b.binary, saved)
        require(b.verify(saved) == b.digest, "saved executable digest")
    print("confined PTY passed · digest unchanged")


# Third-party notices -----------------------------------------------------

def dependency_graph(cargo, cwd, env, target):
    """Locked target graph and package details. Paths stay internal."""
    # Callers such as CI may force colour, which decorates the tree output.
    env = dict(env, CARGO_TERM_COLOR="never")

    def tree(edges):
        return archive.parse_tree(run(
            "dependency graph", *cargo, "tree", "--locked", "-e", edges, "--target",
            target.triple, "--prefix", "none", "--format", "{p}", cwd=cwd, env=env,
        ).decode())
    graph = tree("normal,build")
    linked = tree("normal,no-proc-macro")
    meta = json.loads(run("dependency metadata", *cargo, "metadata", "--locked",
                          "--format-version", "1", "--filter-platform", target.triple,
                          cwd=cwd, env=env))
    details, dirs = {}, {}
    for package in meta["packages"]:
        if not str(package.get("source") or "").startswith("registry+"):
            continue
        key = (package["name"], package["version"])
        directory = Path(package["manifest_path"]).parent
        dirs[directory] = key
        if key not in graph:
            continue
        files = sorted(entry.name for entry in directory.iterdir()
                       if archive.LICENSE_FILE.match(entry.name))
        for name in files:
            require((directory / name).is_file() and not (directory / name).is_symlink(),
                    f"notice source ({archive.label(key)})")
        details[key] = {
            "license": package.get("license") or "",
            "files": files,
            "authors": package.get("authors") or [],
            "repository": package.get("repository"),
            "texts": {name: (directory / name).read_bytes() for name in files},
        }
    return graph, linked, details, dirs


def notices(inventory, target, graph, linked, details, sysroot, version, lock_digest, *, pin,
            packaging):
    inventory = archive.for_target(inventory, target)
    blockers = archive.check_coverage(inventory, graph, linked, details, pin)
    try:
        std = archive.html_text((sysroot / inventory["std"]["notice"]).read_bytes())
        fallbacks = {
            name: archive.license_text(
                (sysroot / "share/doc/rust/licenses" / f"{name}.txt").read_bytes(), name)
            for name in {o["fallback"] for o in inventory["obligations"].values()}
        }
        startup = None if target == MACOS else "\n".join(
            archive.license_text((packaging / name).read_bytes(), name)
            for name in ("glibc-startup.txt", "LGPL-2.1.txt"))
    except OSError:
        raise Failure("toolchain or startup notice") from None
    text = archive.render_notices(version, target, inventory, details, std, fallbacks,
                                  lock_digest, startup)
    return blockers, text


def check_notices():
    """CI and local: the reviewed inventory covers every released target's graph."""
    pin = tomllib.loads((ROOT / "rust-toolchain.toml").read_text())["toolchain"]["channel"]
    version = tomllib.loads((ROOT / "Cargo.toml").read_text())["package"]["version"]
    lock = (ROOT / "Cargo.lock").read_bytes()
    inventory = archive.load_inventory((ROOT / "packaging/third-party.toml").read_text())
    archive.check_lockfile(inventory, lock.decode(), version)
    cargo = ["cargo", f"+{pin}"]
    env = dict(os.environ)
    sysroot = Path(os.fsdecode(run("sysroot", "rustc", f"+{pin}", "--print", "sysroot",
                                   env=env).strip()))
    for target in TARGETS:
        graph, linked, details, _ = dependency_graph(cargo, ROOT, env, target)
        reviewed = archive.for_target(inventory, target)["packages"].keys()
        for key in sorted(graph - reviewed):
            found = details.get(key, {})
            role = "linked" if key in linked else "build-time"
            files = ", ".join(json.dumps(f) for f in found.get("files", []))
            print(f'suggested entry for {target.triple}: {{ name = "{key[0]}", version = '
                  f'"{key[1]}", license = {json.dumps(found.get("license", ""))}, '
                  f'role = "{role}", files = [{files}] }}')
        blockers, _ = notices(inventory, target, graph, linked, details, sysroot, version,
                              hashlib.sha256(lock).hexdigest(), pin=pin,
                              packaging=ROOT / "packaging")
        print(f"{target.triple}: notices cover {len(graph)} crates ({len(linked)} linked, "
              f"{len(graph) - len(linked)} build-time) and the Rust standard library")
        names = sorted({name for _, name in blockers})
        print(f"{target.triple}: open notice obligations: {len(blockers)} crates"
              + (f" ({', '.join(names)}); they block distribution" if blockers else ""))


# Hosts -------------------------------------------------------------------

def capture(*args, cwd, env):
    try:
        return subprocess.run(args, cwd=cwd, env=env, capture_output=True)
    except OSError:
        raise Failure("native tool") from None


def field_lines(text):
    return dict(line.split("=", 1) for line in text.splitlines() if "=" in line)


def source_evidence(b, lock):
    """Sanitized facts about the source and compiler. No paths."""
    rustc = dict(line.split(": ", 1) for line in run(
        "compiler", "rustc", f"+{b.pin}", "-vV", cwd=b.src, env=b.env
    ).decode().splitlines()[1:] if ": " in line)
    return {
        "Source": f"{b.sha} ({b.date})",
        "Version": b.version,
        "Target": b.target.triple,
        "Cargo.lock SHA-256": hashlib.sha256(lock).hexdigest(),
        "Compiler": f"rustc {rustc.get('release', '?')} ({rustc.get('commit-hash', '?')[:9]} "
                    f"{rustc.get('commit-date', '?')}), LLVM {rustc.get('LLVM version', '?')}, "
                    f"host {rustc.get('host', '?')}",
        "Cargo": run("cargo version", *b.cargo, "-V", cwd=b.src, env=b.env).decode().strip(),
    }


def platform_evidence(b, tool_env):
    """Sanitized facts about the macOS build host and executable. No paths.

    Also returns the signature kind and Team ID as codesign reports them.
    """
    macho = archive.inspect_macho(b.binary.read_bytes())
    os_version = run("host OS", "/usr/bin/sw_vers", "-productVersion", env=tool_env)
    os_build = run("host OS", "/usr/bin/sw_vers", "-buildVersion", env=tool_env)
    sdk = run("SDK", "/usr/bin/xcrun", "--show-sdk-version", env=tool_env)
    sdk_build = run("SDK", "/usr/bin/xcrun", "--show-sdk-build-version", env=tool_env)
    shown = capture("/usr/bin/codesign", "-dv", "--verbose=2", str(b.binary),
                    cwd=b.lab, env=tool_env)
    require(shown.returncode == 0, "signature details")
    fields = field_lines(shown.stderr.decode(errors="replace"))
    directory = fields.get("CodeDirectory v", "")
    flags = directory.split("flags=", 1)[1].split(" ", 1)[0] if "flags=" in directory else ""
    checked = capture("/usr/bin/codesign", "--verify", "--strict", str(b.binary),
                      cwd=b.lab, env=tool_env)
    require(checked.returncode == 0, "signature verification")
    assessed = capture("/usr/sbin/spctl", "--assess", "--type", "execute", str(b.binary),
                       cwd=b.lab, env=tool_env)
    signing = (fields.get("Signature", "?"), fields.get("TeamIdentifier", "?"))
    return signing, {
        "Build host": f"macOS {os_version.decode().strip()} ({os_build.decode().strip()}), "
                      f"{platform.machine()}",
        "SDK": f"{sdk.decode().strip()} ({sdk_build.decode().strip()})",
        "Mach-O": f"{macho['architecture']} executable, deployment target "
                  f"{macho['deployment_target']} (observed), SDK {macho['sdk']}, "
                  f"linker tool version {macho['linker']}",
        "Tested": f"macOS {os_version.decode().strip()} on the build host only",
        "Linked libraries": ", ".join(macho["libraries"]),
        "Signature": f"{fields.get('Signature', '?')}, flags {flags or '?'}, "
                     f"TeamIdentifier {fields.get('TeamIdentifier', '?')}; "
                     "codesign --verify --strict passed",
        "Gatekeeper assessment (informational)":
            "accepted" if assessed.returncode == 0
            else f"rejected (spctl status {assessed.returncode})",
    }


class MacOS:
    """Apple silicon: native build, ZIP by ditto, sandboxed zsh rehearsal."""

    target = MACOS
    profile = ".zprofile"
    labs = "/private/tmp"

    def start(self):
        require(platform.system() == "Darwin" and platform.machine() == "arm64",
                "native macOS arm64 host")

    def compile(self, b):
        run("locked release build", *b.cargo, "build", "--locked", "--release", "--bin", "sweep",
            cwd=b.src, env=dict(b.env, CARGO_ENCODED_RUSTFLAGS=remap(b.roots),
                                CARGO_PROFILE_RELEASE_STRIP="debuginfo",
                                CARGO_PROFILE_RELEASE_SPLIT_DEBUGINFO="packed"))
        symbols = b.binary.with_suffix(".dSYM")
        require((symbols / "Contents/Resources/DWARF/sweep").is_file(), "separate dSYM")
        return symbols

    def evidence(self, b, tool_env):
        signing, evidence = platform_evidence(b, tool_env)
        print(f"evidence · {evidence['Build host']} · SDK {evidence['SDK']} · "
              f"{evidence['Mach-O']}", flush=True)
        require(signing == AD_HOC, "ad hoc signature")
        return evidence

    def pack(self, b, top, zipped, tool_env):
        run("archive creation", "/usr/bin/ditto", "-c", "-k", "--norsrc", "--noextattr",
            "--noqtn", "--noacl", "--keepParent", str(top), str(zipped), cwd=top.parent,
            env=tool_env)

    def gate(self, path, b, approved):
        archive.inspect_macho(
            archive.inspect_zip(path, b.version, b.roots, approved)[archive.EXECUTABLE])

    def extract(self, source, dest, tool_env):
        run("archive extraction", "/usr/bin/ditto", "-x", "-k", str(source), str(dest), cwd=dest,
            env=tool_env)

    def confined(self, base, cwd, env, script, args):
        return capture("/usr/bin/sandbox-exec", "-D", f"WRITABLE={base}", "-p", GUARD,
                       "/bin/zsh", "-f", "-e", "-c", script, "zsh", *args, cwd=cwd,
                       env=dict(env, SHELL="/bin/zsh"))

    # The confined shell already runs on the build host's own system.
    native = None

    def smoke(self, b):
        # The supervisor needs the actual account home. Its existing sandbox
        # launcher supplies a different synthetic HOME to the production binary.
        log = run("confined release PTY", *b.cargo, "test", "--locked", "--lib", SMOKE,
                  "--", "--ignored", "--exact", cwd=b.src,
                  env=dict(b.env, HOME=str(b.roots["home"])))
        require(f"test {SMOKE} ... ok".encode() in log.splitlines(), "missing PTY pass")


def container(image, *command, writable, readable=(), cwd, env):
    """A command as this account in a pinned image: no network, no privileges.

    The image's own files are read-only. Only the given directories come from
    the host, under the same paths, so build paths and dependency files agree
    inside and outside.
    """
    mounts = [f"--volume={path}:{path}" for path in writable]
    mounts += [f"--volume={path}:{path}:ro" for path in readable]
    return ("docker", "run", "--rm", "--pull=never", "--network=none", "--read-only",
            "--cap-drop=ALL", "--security-opt=no-new-privileges",
            f"--user={os.getuid()}:{os.getgid()}", *mounts, f"--workdir={cwd}",
            *(f"--env={key}={value}" for key, value in env.items()), image, *command)


# Distribution, libc and kernel, one per line. A container has its own
# distribution and libc but runs on the host's kernel.
SYSTEM_FACTS = ('. /etc/os-release && printf "%s\\n" "$PRETTY_NAME" && '
                'getconf GNU_LIBC_VERSION && uname -r')


class Linux:
    """x86-64 or arm64: build and clean userland on glibc 2.35, then this runner."""

    profile = ".profile"

    def __init__(self, target):
        self.target = target
        self.labs = tempfile.gettempdir()

    def start(self):
        require(platform.system() == "Linux" and platform.machine() == self.target.machine,
                f"native {self.target.platform} host")
        require(os.geteuid() != 0, "ordinary account")
        # Sweep treats build output below these as temporary files, which
        # changes the reports that the rehearsal checks.
        lab = Path(self.labs).resolve()
        require(not any(lab.is_relative_to(path) for path in ("/tmp", "/var/tmp")),
                "TMPDIR outside /tmp")
        for image in (BUILD_IMAGE, BASELINE_IMAGE):
            run("container image", "docker", "pull", "--quiet", image)

    def compile(self, b):
        # Only the fetch has network access. The build sees the locked crates,
        # the pinned toolchain and the image's C toolchain.
        run("locked crates", *b.cargo, "fetch", "--locked", "--target", self.target.triple,
            cwd=b.src, env=b.env)
        sysroot = b.roots["sysroot"]
        run("locked release build", *container(
            BUILD_IMAGE, "cargo", "build", "--locked", "--offline", "--release", "--bin", "sweep",
            writable=[b.lab], readable=[sysroot], cwd=b.src,
            env={**b.env, "PATH": f"{sysroot}/bin:/usr/bin:/bin",
                 "CARGO_ENCODED_RUSTFLAGS": remap(b.roots),
                 "CARGO_PROFILE_RELEASE_STRIP": "debuginfo"}))

    def evidence(self, b, tool_env):
        elf = linux.inspect_elf(b.binary.read_bytes(), self.target)
        shown = run("ELF tool", *container(
            BUILD_IMAGE, "readelf", "--wide", "--program-headers", "--dynamic", "--version-info",
            b.binary, writable=[], readable=[b.lab], cwd=b.src, env={"LC_ALL": "C"})).decode()
        versions = {name for names in elf["versions"].values() for name in names}
        require(sorted(re.findall(r"\(NEEDED\)\s+Shared library: \[(.+)\]", shown))
                == elf["libraries"]
                and set(re.findall(r"Name: (\S+)", shown)) == versions
                and re.findall(r"program interpreter: (\S+)\]", shown) == [elf["interpreter"]],
                "ELF tool agreement")
        compiler = run("build image", *container(
            BUILD_IMAGE, "cc", "-dumpfullversion", writable=[], cwd="/", env={})).decode().strip()
        build, baseline = (self.facts(*container(
            image, "sh", "-c", SYSTEM_FACTS, writable=[], cwd="/", env={}))
            for image in (BUILD_IMAGE, BASELINE_IMAGE))
        runner = self.facts("sh", "-c", SYSTEM_FACTS)
        floor = f"glibc {linux.dotted(linux.GLIBC)}"
        require(build[1] == baseline[1] == floor, "glibc baseline")
        found = {
            "Build environment": f"{build[0]}, {build[1]}, gcc {compiler}, no network, "
                                 f"image {BUILD_IMAGE}",
            "ELF": f"{elf['architecture']} position-independent executable, interpreter "
                   f"{elf['interpreter']}, no runtime search path; readelf agrees",
            "Required glibc": f"{elf['glibc']} (limit {linux.dotted(linux.GLIBC)})",
            "Symbol versions": "; ".join(f"{library} {', '.join(names)}"
                                         for library, names in elf["versions"].items()),
            "Linked libraries": ", ".join(elf["libraries"]),
            "Clean userland": f"{baseline[0]}, {baseline[1]}, image {BASELINE_IMAGE}",
            "Native runner": f"{runner[0]}, {runner[1]}, kernel {runner[2]}, "
                             f"{platform.machine()}",
            "Tested": f"{baseline[0]} userland with {baseline[1]} and {runner[0]} with "
                      f"{runner[1]}, both on Linux {runner[2]}",
        }
        print(f"evidence · {found['ELF']} · needs glibc {found['Required glibc']} · "
              f"clean userland {baseline[1]} · runner {found['Native runner']}", flush=True)
        return found

    def facts(self, *command):
        lines = run("system facts", *command).decode().splitlines()
        require(len(lines) == 3 and all(lines), "system facts")
        return lines

    def pack(self, b, top, packed, tool_env):
        stamp = run("commit time", "git", "log", "-1", "--format=%ct", b.sha)
        write_new(packed, linux.pack(top, b.version, self.target, int(stamp)))

    def gate(self, path, b, approved):
        members = linux.inspect_tar(path, b.version, self.target, b.roots, approved)
        linux.inspect_elf(members[archive.EXECUTABLE], self.target)

    def extract(self, source, dest, tool_env):
        run("archive extraction", "tar", "-xzf", str(source), cwd=dest, env=tool_env)

    def confined(self, base, cwd, env, script, args):
        return capture(*container(BASELINE_IMAGE, "/bin/sh", "-e", "-c", script, "sh", *args,
                                  writable=[base], cwd=cwd, env=dict(env, SHELL="/bin/sh")),
                       cwd=base, env=None)

    def native(self, base, cwd, env, script, args):
        """The runner's own kernel, libc and shell. For read-only commands."""
        return capture("/bin/sh", "-e", "-c", script, "sh", *args, cwd=cwd,
                       env=dict(env, SHELL="/bin/sh"))

    def smoke(self, b):
        # The supervisor confines the release binary with Landlock and fails
        # instead of skipping when this host cannot run the case.
        log = run("confined release PTY", *b.cargo, "test", "--locked", "--test",
                  "linux_sweep_pty", "--", "--ignored", "--exact", "release_smoke", "--nocapture",
                  cwd=b.src, env=dict(b.env, HOME=str(b.roots["home"]),
                                      SWEEP_REMOVAL_FIXTURES="required"))
        require(b"test release_smoke ... ok" in log
                and b"the release binary removed the marked entries" in log
                and b"skipping:" not in log, "missing PTY pass")


def native_host():
    if platform.system() == "Linux":
        for target in (LINUX_ARM64, LINUX_X86_64):
            if target.machine == platform.machine():
                return Linux(target)
    return MacOS()


# Package -----------------------------------------------------------------

def digest_of(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def snapshot(root):
    """Include identity so replacing a file with identical bytes is visible."""
    found = {}
    for directory, dirs, files in os.walk(root):
        for name in dirs + files:
            path = Path(directory) / name
            info = os.lstat(path)
            if stat.S_ISLNK(info.st_mode):
                content = os.readlink(path)
            elif stat.S_ISDIR(info.st_mode):
                content = None
            else:
                require(stat.S_ISREG(info.st_mode), "rehearsal file type")
                content = digest_of(path)
            found[path.relative_to(root)] = (info.st_dev, info.st_ino, info.st_mode, content)
    return found


class Rehearsal:
    """Synthetic homes and a write-confined shell. Nothing outside the lab."""

    def __init__(self, lab, launch):
        self.launch = launch
        self.base = lab / "rehearsal"
        self.tmp = self.base / "tmp"
        self.tmp.mkdir(parents=True)
        self.outside = lab / "rehearsal-outside-probe"

    def home(self, name):
        home = self.base / name
        (home / "Downloads").mkdir(parents=True)
        (home / ".local/bin").mkdir(parents=True)
        return home

    def shell(self, home, script, *args, path=SYSTEM_PATH, cwd=None):
        env = {"HOME": str(home), "PATH": path, "TMPDIR": str(self.tmp), "TERM": "dumb"}
        result = self.launch(self.base, cwd or home / "Downloads", env, script, args)
        return result.returncode, result.stdout, result.stderr

    def ok(self, category, home, script, *args, **kwargs):
        code, out, err = self.shell(home, script, *args, **kwargs)
        require(code == 0, category)
        return out, err

    def confine(self, home):
        inside = self.base / "inside-probe"
        script = ('if (: > "$1") 2>/dev/null; then exit 97; fi\n: > "$2"\n'
                  'printf "%s\\n" "$PATH"')
        out, _ = self.ok("rehearsal confinement", home, script, str(self.outside), str(inside))
        require(out == f"{SYSTEM_PATH}\n".encode(), "rehearsal environment")
        require(not os.path.lexists(self.outside) and inside.is_file(),
                "rehearsal confinement")


def json_report(category, out, err, kind):
    try:
        doc = json.loads(out)
    except ValueError:
        raise Failure(category) from None
    require(doc.get("schema_version") == 1 and doc.get("kind") == kind, category)
    return doc


def first_run(r, home, steps, b, expected_path):
    """Version, help, scans and reports through PATH, with explicit paths."""
    path = steps["path"] + "\n"
    out, err = r.ok("installed version", home, path + steps["which"], cwd=home)
    require(out.decode() == f"{expected_path}\n{b.reported}\n" and not err,
            "installed version provenance")
    out, err = r.ok("installed help", home, path + "sweep --help", cwd=home)
    require(b"Usage: sweep" in out and b"explore" in out and not err, "installed help")
    out, err = r.ok("installed scan", home,
                    path + "sweep scan fixture --json --no-progress", cwd=home)
    doc = json_report("installed scan", out, err, "scan")
    children = {c["name"]: c for c in doc["roots"][0]["entry"]["children"]}
    require(doc["scan"]["complete"] and doc["totals"]["files"] == 5 and not err
            and children.get("sample", {}).get("logical_bytes") == 5
            and "project" in children, "installed scan")
    out, err = r.ok("guide scan", home, path + steps["scan"], cwd=home / "fixture")
    require(b"sample" in out and not err, "guide scan")
    out, err = r.ok("artifacts report", home,
                    path + "sweep artifacts fixture/project --json --no-progress", cwd=home)
    doc = json_report("artifacts report", out, err, "artifacts")
    require(doc["scan"]["complete"] and not err and any(
        a["rule"] == "rust.target" and a["path"].endswith("/project/target")
        and a["confidence"] == "recognized" for a in doc["artifacts"]), "artifacts report")
    out, err = r.ok("plan report", home, path + "sweep plan fixture/project --json "
                    "--no-progress --exclude omit.log", cwd=home)
    doc = json_report("plan report", out, err, "plan")
    require(doc["read_only"] is True and doc["scan"]["complete"] is False
            and doc["scan_totals"]["skipped"] == 1 and doc["counts"]["potential"] == 1
            and doc["issues"]["total"] == 0, "plan report")
    require(err == INCOMPLETE_PLAN, "plan warning")


def check_collision(r, home, source, steps, setup):
    """The documented install refuses to replace what is already there."""
    target = home / ".local/bin/sweep"
    setup(target)
    before = snapshot(home)
    code, _, err = r.shell(home, steps["install"], cwd=source)
    require(code != 0 and b"already exists" in err, "collision refusal")
    require(snapshot(home) == before, "collision preserved")


def check_backup(r, home, source, steps, setup, digest, *, try_upgrade):
    """A backup path can belong to someone else even on a fresh install."""
    installed = home / ".local/bin/sweep"
    setup(installed.with_name("sweep.previous"))
    before = snapshot(home)
    r.ok("fresh install", home, steps["install"], cwd=source)
    current = snapshot(home)
    require(digest_of(installed) == digest
            and current.keys() - before.keys() == {installed.relative_to(home)}
            and before.items() <= current.items(), "fresh install preserved backup")
    if try_upgrade:
        code, _, err = r.shell(home, steps["upgrade"], cwd=source)
        require(code != 0 and b"aside first" in err, "occupied backup refusal")
        require(snapshot(home) == current, "occupied backup preserved")
    r.ok("fresh uninstall", home, steps["uninstall"])
    require(snapshot(home) == before, "fresh uninstall preserved backup")


def refusals(text, name):
    """SHA256SUMS contents that the documented check must reject for one archive."""
    row, = [line for line in text.splitlines(keepends=True) if line.endswith(f"  {name}\n")]
    digest = row.split()[0]
    others = text.replace(row, "")
    return {
        "missing row": others,
        "empty file": "",
        "duplicate row": text + row,
        "conflicting row": text + row.replace(digest, "0" * 64),
        "binary duplicate": text + row.replace("  ", " *"),
        "conflicting binary row": "0" * 64 + f" *{name}\n" + text,
        "tab separator": others + row.replace("  ", "\t"),
        "extra space": others + row.replace("  ", "   "),
        "carriage return": others + row.replace("\n", "\r\n"),
        "other name": others + row.replace(name, "other-" + name),
        "short digest": others + row.replace(digest, digest[:-1]),
        "digest of another kind": others + row.replace(digest, digest[:40]),
        "not a digest": others + row.replace(digest, "z" * 64),
        "other digest": others + row.replace(digest, "0" * 64),
        "extra field": others + row.replace("\n", " extra\n"),
    }


def check_refusals(r, home, steps, name, text):
    """With one archive and SHA256SUMS present, a bad row or byte stops the user."""
    downloads = home / "Downloads"
    sums, package = downloads / SUMS, downloads / name
    for case, changed in refusals(text, name).items():
        sums.write_text(changed)
        code, out, _ = r.shell(home, steps["verify"])
        # A duplicate or missing row must not reach the checksum tool at all.
        require(code != 0 and b": OK" not in out, f"accepted checksum ({case})")
    sums.write_text(text)
    whole = package.read_bytes()
    package.write_bytes(whole[:-1] + bytes([whole[-1] ^ 1]))
    code, out, _ = r.shell(home, steps["verify"])
    require(code != 0 and b": OK" not in out, "accepted checksum (changed byte)")
    package.unlink()
    code, out, _ = r.shell(home, steps["verify"])
    require(code != 0 and b": OK" not in out, "accepted checksum (absent archive)")
    package.write_bytes(whole)


def check_profile(r, home, steps, name):
    profile = home / name
    before = profile.read_bytes() if profile.exists() else b""
    expected = before + b'\nexport PATH="$HOME/.local/bin:$PATH"\n'
    r.ok("guide profile", home, steps["profile"])
    require(profile.read_bytes() == expected, "guide profile")
    # Start a new shell with the original PATH. The session export would
    # otherwise hide a profile line swallowed by a preceding comment.
    out, _ = r.ok("profile PATH", home,
                  f'. "$HOME/{name}"\ncommand -v sweep\nprintf "%s\\n" "$PATH"')
    directory = home / ".local/bin"
    require(out == f"{directory}/sweep\n{directory}:{SYSTEM_PATH}\n".encode(), "profile PATH")
    return expected


def package(host, lab, dest, rollback):
    """Build and verify the same unsigned package locally and on tag pushes."""
    b = prepare(host, lab)
    target = host.target
    print("version, help and JSON passed · packaging", flush=True)
    tool_env = {"PATH": SYSTEM_PATH, "HOME": str(b.home), "TMPDIR": str(b.tmp)}
    lock = (b.src / "Cargo.lock").read_bytes()
    inventory = archive.load_inventory((b.src / "packaging/third-party.toml").read_text())
    archive.check_lockfile(inventory, lock.decode(), b.version)
    evidence = {**source_evidence(b, lock), **host.evidence(b, tool_env)}

    graph, linked, details, dirs = dependency_graph(b.cargo, b.src, b.env, target)
    # Independent observation: every registry crate the build compiled, from
    # the dependency file of each compilation unit.
    registry = b.cache / "registry" / "src"
    compiled = set()
    for depfile in sorted((b.src / "target/release").rglob("*.d")):
        for name in archive.depinfo_paths(depfile.read_text()):
            path = Path(name)
            if path.is_relative_to(registry):
                parts = path.relative_to(registry).parts
                require(len(parts) >= 3, "dependency info")
                key = dirs.get(registry / parts[0] / parts[1])
                require(key in graph, "dependency info coverage")
                compiled.add(key)
    require(linked <= compiled, "dependency info coverage")
    blockers, notice_text = notices(inventory, target, graph, linked, details,
                                    b.roots["sysroot"], b.version,
                                    hashlib.sha256(lock).hexdigest(), pin=b.pin,
                                    packaging=b.src / "packaging")
    names = sorted({name for _, name in blockers})
    print(f"notices · {len(graph)} crates ({len(linked)} linked) · "
          f"{len(compiled)} compiled crates in dep-info covered · "
          f"{len(blockers)} open obligations" + (f" ({', '.join(names)})" if names else ""),
          flush=True)
    # --check-notices can succeed with open entries. A package cannot.
    require(not blockers, f"open notice obligations ({len(blockers)})")
    archive.require_no_open_obligations(notice_text)

    evidence["Notice coverage"] = (
        f"{len(graph)} crates ({len(linked)} linked, {len(graph) - len(linked)} build-time), "
        f"{len(compiled)} compiled")
    evidence["Open notice obligations"] = len(blockers)
    if graph - compiled:
        evidence["Build-time entries absent from dep-info"] = ", ".join(
            archive.label(key) for key in sorted(graph - compiled))

    # Stage the approved inputs.
    stage = lab / "stage"
    top = stage / archive.package_name(b.version, target)
    top.mkdir(parents=True)
    guide = archive.render_guide((b.src / archive.guide_template(target)).read_text(), b.version,
                                 target, b.sha)
    steps = archive.guide_steps(guide, b.version, target)
    shutil.copyfile(b.binary, top / "sweep")
    shutil.copyfile(b.src / "LICENSE", top / "LICENSE")
    (top / "INSTALL.txt").write_text(guide, encoding="utf-8")
    (top / "THIRD-PARTY-NOTICES.txt").write_text(notice_text, encoding="utf-8")
    for member, mode in archive.MODES.items():
        os.chmod(top / member, mode)
    os.chmod(top, archive.DIRECTORY_MODE)
    approved = archive.inspect_tree(stage, b.version, target)
    evidence["THIRD-PARTY-NOTICES.txt SHA-256"] = approved["THIRD-PARTY-NOTICES.txt"][1]
    require(approved["sweep"][1] == b.digest and b.verify(top / "sweep") == b.digest,
            "staged executable digest")
    for member in archive.MODES:
        if member != archive.EXECUTABLE:
            data = (top / member).read_bytes()
            archive.check_text(data, member)
            archive.require_clear(data, b.roots, member)

    # Archive once, then check what will ship before anything extracts it.
    out = lab / "out"
    out.mkdir()
    packed = out / archive.archive_name(b.version, target)
    host.pack(b, top, packed, tool_env)
    digest = digest_of(packed)

    def gate(path):
        host.gate(path, b, approved)

    gate(packed)
    # The release's SHA256SUMS needs all three archives. Rows for the other
    # two stand in here, because a user downloads only one of them.
    sums = out / SUMS
    sums.write_text(archive.sums_text({
        **{name: archive.sha256(name.encode()) for name in archive.archive_names(b.version)},
        packed.name: digest}), encoding="ascii")
    size = packed.stat().st_size
    print(f"{packed.name} · {size} bytes · SHA-256 {digest} · gate passed", flush=True)

    extracted = lab / "extracted"
    extracted.mkdir()
    archive.verify_then_extract(
        packed, sums, b.version, target, gate, approved, extracted,
        lambda source, directory: host.extract(source, directory, tool_env), reference=stage)
    extracted_binary = extracted / archive.package_name(b.version, target) / "sweep"
    require(b.verify(extracted_binary) == b.digest, "extracted executable digest")
    print("extracted · tree, modes and payloads match the staged inputs", flush=True)

    # Rehearse the packaged guide in synthetic homes.
    r = Rehearsal(lab, host.confined)
    home = r.home("home")
    r.confine(home)
    downloads = home / "Downloads"
    for source in (packed, sums):
        shutil.copyfile(source, downloads / source.name)
    (home / host.profile).write_text("# existing profile\n")
    (home / ".local/bin/unrelated-tool").write_text("unrelated\n")
    competitor = home / "opt/bin/sweep"
    competitor.parent.mkdir(parents=True)
    competitor.write_text("#!/bin/sh\necho competing copy\nexit 1\n")  # never executed
    os.chmod(competitor, 0o755)
    fixture = home / "fixture"
    (fixture / "project/target").mkdir(parents=True)
    (fixture / "sample").write_bytes(b"sweep")
    (fixture / "project/Cargo.toml").write_text('[package]\nname = "fixture"\n')
    (fixture / "project/target/CACHEDIR.TAG").write_text(
        "Signature: 8a477f597d28d172789f06886806bc55\n")
    (fixture / "project/target/data").write_bytes(b"build bytes")
    (fixture / "project/omit.log").write_bytes(b"excluded")
    path_a, path_b = SYSTEM_PATH, f"{SYSTEM_PATH}:{home}/opt/bin"
    installed_path = home / ".local/bin/sweep"
    for tool in ("cargo", "rustup", "rustc", "sweep"):
        require(shutil.which(tool, path=f"{home}/.local/bin:{path_a}") is None,
                "minimal PATH")
    r.ok("minimal PATH", home, 'for tool in cargo rustup rustc sweep; do\n'
         '  if command -v "$tool" >/dev/null; then exit 98; fi\ndone')
    out, _ = r.ok("competing copy", home, "command -v sweep", path=path_b)
    require(out == f"{competitor}\n".encode(), "competing copy")
    competitor_bytes = competitor.read_bytes()

    check_refusals(r, home, steps, packed.name, sums.read_text())
    archive.check_sums(downloads / SUMS, downloads / packed.name, b.version)
    gate(downloads / packed.name)
    out, err = r.ok("guide checksum", home, steps["verify"])
    require(out == f"{packed.name}: OK\n".encode() and not err, "guide checksum")
    r.ok("guide extraction", home, steps["extract"])
    archive.inspect_tree(downloads, b.version, target, approved, stage,
                         siblings=(packed.name, SUMS))
    before = snapshot(home)
    _, err = r.ok("guide install", home, steps["install"])
    require(not err, "guide install")
    info = os.lstat(installed_path)
    require(info.st_uid == os.getuid() and oct(info.st_mode & 0o7777) == "0o755"
            and info.st_nlink == 1 and os.path.isfile(installed_path)
            and not os.path.islink(installed_path), "installed file")
    require(b.verify(installed_path) == b.digest, "installed executable digest")
    identity = (info.st_dev, info.st_ino)
    profile = check_profile(r, home, steps, host.profile)
    for name, initial in (("absent", None), ("unterminated", b"# existing profile")):
        other = r.home(f"profile-{name}")
        if initial is not None:
            (other / host.profile).write_bytes(initial)
        r.ok("profile install", other, steps["install"], cwd=downloads)
        check_profile(r, other, steps, host.profile)
    out, _ = r.ok("PATH order", home, steps["path"] + "\n" + steps["copies"], path=path_b)
    require(out == f"{installed_path}\n{competitor}\n".encode(), "PATH order")
    first_run(r, home, steps, b, installed_path)
    if host.native:
        r.launch = host.native
        first_run(r, home, steps, b, installed_path)
        r.launch = host.confined
    require(os.lstat(installed_path).st_ino == identity[1], "installed identity")
    added = {Path(".local/bin/sweep")}
    changed = {Path(host.profile)}
    now = snapshot(home)
    require(set(now) - set(before) == added and not set(before) - set(now)
            and {k for k in before if before[k] != now[k]} == changed,
            "home changes after first use")
    print("installed from the packaged guide · PATH resolves the installed copy · "
          "first run and scan, artifacts and plan reports passed"
          + (" in the clean userland and on this runner" if host.native else ""), flush=True)

    # The supervisor launches target/release/sweep. Use the installed bytes.
    blocked = []
    replaced = os.lstat(b.binary)
    b.binary.unlink()
    shutil.copyfile(installed_path, b.binary)
    os.chmod(b.binary, 0o755)
    copied = os.lstat(b.binary)
    require(copied.st_ino != replaced.st_ino
            and b.binary.read_bytes() == installed_path.read_bytes(), "PTY copy")
    require(b.verify(b.binary) == b.digest, "pre-PTY digest")
    try:
        host.smoke(b)
    except Failure as error:
        blocked.append(str(error))
        print(f"BLOCKED · {error} · continuing independent checks", flush=True)
    require(os.lstat(b.binary).st_ino == copied.st_ino
            and b.verify(b.binary) == b.digest
            and b.verify(installed_path) == b.digest, "post-PTY digest")
    if not blocked:
        print("confined PTY on the installed bytes passed · digest unchanged", flush=True)

    # Refuse silent replacement.
    source = downloads
    for name, setup in (
        ("file", lambda t: (t.write_text("#!/bin/sh\necho existing\n"), os.chmod(t, 0o755))),
        ("link", lambda t: (t.parent.parent.joinpath("decoy").mkdir(),
                            t.parent.parent.joinpath("decoy/sweep").write_text("decoy\n"),
                            t.symlink_to("../decoy/sweep"))),
        ("dangling", lambda t: t.symlink_to("../missing/sweep")),
    ):
        check_collision(r, r.home(f"collision-{name}"), source, steps, setup)
        check_backup(r, r.home(f"fresh-{name}"), source, steps, setup, b.digest,
                     try_upgrade=False)
        check_backup(r, r.home(f"upgrade-{name}"), source, steps, setup, b.digest,
                     try_upgrade=True)

    # Upgrade, roll back and uninstall with the packaged guide.
    upgrade = downloads / "upgrade"
    upgrade.mkdir()
    for item in (packed, sums):
        shutil.copyfile(item, upgrade / item.name)
    archive.check_sums(upgrade / SUMS, upgrade / packed.name, b.version)
    gate(upgrade / packed.name)
    r.ok("upgrade checksum", home, steps["verify"], cwd=upgrade)
    r.ok("upgrade extraction", home, steps["extract"], cwd=upgrade)
    archive.inspect_tree(upgrade, b.version, target, approved, stage,
                         siblings=(packed.name, SUMS))
    r.ok("guide upgrade", home, steps["upgrade"], cwd=upgrade)
    previous = home / ".local/bin/sweep.previous"
    saved = os.lstat(previous)
    upgraded = os.lstat(installed_path)
    require((saved.st_dev, saved.st_ino) == identity
            and (upgraded.st_dev, upgraded.st_ino) != identity
            and b.verify(installed_path) == b.digest, "upgrade result")
    out, _ = r.ok("upgraded version", home, steps["path"] + "\nsweep version")
    require(out.decode().startswith(f"sweep {b.version} "), "upgraded version")
    r.ok("guide rollback", home, steps["rollback"])
    restored = os.lstat(installed_path)
    require((restored.st_dev, restored.st_ino) == identity
            and not os.path.lexists(previous), "rollback result")
    r.ok("guide uninstall", home, steps["uninstall"])
    code, out, _ = r.shell(home, steps["path"] + "\ncommand -v sweep")
    require(code != 0 and not out and not os.path.lexists(installed_path), "uninstall PATH")
    out, _ = r.ok("competing copy survives", home, steps["path"] + "\ncommand -v sweep",
                  path=path_b)
    require(out == f"{competitor}\n".encode() and competitor.read_bytes() == competitor_bytes,
            "competing copy survives")
    require((home / ".local/bin/unrelated-tool").read_text() == "unrelated\n"
            and (home / host.profile).read_bytes() == profile, "unrelated files survive")
    print("collisions refused · occupied backups preserved · upgrade, rollback and uninstall passed · "
          "unrelated and competing files intact", flush=True)
    require(not blocked, "blocked: " + ", ".join(blocked))

    record = archive.record_bytes(target, b.version, b.sha, packed.name, packed.read_bytes(),
                                  approved, evidence)
    archive.require_clear(record, b.roots, RECORD)
    publish(dest, rollback, packed, digest, record, package_report(b, evidence, packed.name, size,
                                                                   digest), b.symbols, gate)
    return packed.name


def package_report(b, evidence, name, size, digest):
    lines = [
        "UNSIGNED PACKAGE - PRIVATE REPORT",
        "No publisher signature. macOS packages have the linker's ad hoc signature only.",
        f"Release assembly inputs: {name} and {RECORD}",
        "Keep this report, symbols/ and all local rehearsal output private.",
        "",
        f"Archive: {name}",
        f"Archive size: {size} bytes",
        f"Archive SHA-256: {digest}",
        "Executable SHA-256 (built, staged, archived, extracted, installed and",
        f"  PTY-tested): {b.digest}",
    ]
    lines += [f"{key}: {value}" for key, value in evidence.items()]
    lines += [
        "Checks: version provenance, help, schema v1 scan, executable format and",
        "  dependencies, notices coverage, staging, archive gate, extraction, tree",
        "  and payload comparison, guide checksum with refusals, extraction,",
        "  install, PATH, profile, first run, scan, artifacts and plan reports,",
        "  confined PTY smoke on installed bytes, collision refusals, occupied",
        "  backup preservation, upgrade, rollback and uninstall.",
    ]
    return "\n".join(lines) + "\n"


def write_new(path, data):
    """Create a file that must not exist yet. Never follows or replaces an entry."""
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o644)
    with os.fdopen(fd, "wb") as handle:
        handle.write(data)


def discard_package(dest, created):
    try:
        if created is None:
            # The initial stat failed before any files were written.
            dest.rmdir()
            return
        # The destination may have been moved while the build lab was removed.
        if not os.path.samestat(created, dest.lstat()):
            raise Failure("package rollback failed · output directory changed")
        shutil.rmtree(dest)
    except OSError:
        raise Failure("package rollback failed · discard any remaining output") from None


def publish(dest, rollback, packed, digest, record, report, symbols, gate):
    """Verify the final copy before writing the record and the private report."""
    # Only a successful exclusive mkdir gives this run ownership of dest.
    created = None
    dest.mkdir(mode=0o700)
    rollback.callback(lambda: discard_package(dest, created))
    created = dest.lstat()
    expected = {packed.name, RECORD}
    write_new(dest / packed.name, packed.read_bytes())
    if symbols:
        shutil.copytree(symbols, dest / "symbols/sweep.dSYM")
        expected.add("symbols")
    require(digest_of(dest / packed.name) == digest, "published archive digest")
    gate(dest / packed.name)
    write_new(dest / RECORD, record)
    require(set(os.listdir(dest)) == expected and all(
        stat.S_ISREG(os.lstat(dest / name).st_mode) for name in (packed.name, RECORD))
            and digest_of(dest / RECORD) == archive.sha256(record), "package output")
    write_new(dest / REPORT, report.encode("utf-8"))


def package_destination(path):
    dest = path.absolute()
    require(not os.path.lexists(dest), "output exists")
    require(dest.parent.is_dir(), "output parent")
    require(not dest.resolve().is_relative_to(ROOT), "output inside checkout")
    require(os.geteuid() != 0, "ordinary account")
    return dest


def run_package(host, dest):
    # Lab cleanup and buffered console writes can still fail after the copy.
    with ExitStack() as rollback:
        with tempfile.TemporaryDirectory(dir=host.labs, prefix=MARKER) as lab:
            name = package(host, Path(lab).resolve(), dest, rollback)
        print(f"verified release assembly inputs · {name} and {RECORD}")
        print(f"keep {REPORT}, symbols/ and all local rehearsal output private")
        sys.stdout.flush()
        rollback.pop_all()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--output", type=Path, help="keep verified files in a new directory")
    mode.add_argument("--check", type=Path, help="check existing executable bytes only")
    mode.add_argument("--package", type=Path,
                      help="build and verify this host's unsigned archive in a new "
                           "directory outside the checkout. Keep local rehearsals private.")
    mode.add_argument("--check-notices", action="store_true",
                      help="check packaging/third-party.toml against each target's locked graph")
    parser.add_argument("--prefix", action="append", type=Path, default=[],
                        help="additional build root to reject with --check, such as a "
                             "checkout outside your home directory (repeatable)")
    args = parser.parse_args()
    try:
        if args.check is not None:
            roots = local_roots()
            roots.update({f"extra-{i}": p for i, p in enumerate(args.prefix)})
            kind, digest = check(args.check, roots)
            print(f"{kind} · paths clear · SHA-256 {digest}")
        elif args.check_notices:
            require(not args.prefix, "prefix requires check mode")
            check_notices()
        else:
            require(not args.prefix, "prefix requires check mode")
            dest = None if args.package is None else package_destination(args.package)
            host = native_host()
            host.start()
            os.umask(0o022)
            if dest is None:
                with tempfile.TemporaryDirectory(dir=host.labs, prefix=MARKER) as lab:
                    candidate(host, Path(lab).resolve(), args.output)
            else:
                run_package(host, dest)
    except Failure as error:
        print(f"FAIL · {error}", file=sys.stderr)
        return 1
    except (OSError, ValueError, KeyError, IndexError, TypeError, RuntimeError):
        print("FAIL · environment, file or output validation", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
