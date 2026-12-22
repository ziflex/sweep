"""Portable checks for the release packages. See docs/release-build.md.

The rules every package shares, then the ZIP and Mach-O checks of the Apple
silicon package. release_linux.py has the tar.gz and ELF checks.

Everything here reads bytes and files only. It never runs a process,
extracts an archive or executes a fixture, so the controls run on any host.
Failures carry fixed categories, crate names or member names, never local
paths or file contents.
"""

from dataclasses import dataclass
import hashlib
import html.parser
import io
import json
import os
from pathlib import Path
import re
import stat
import struct
import textwrap
import tomllib
import zipfile
import zlib

MARKER = "sweep-candidate-"
CARGO_PACKAGE = "sweep-disk"
EXECUTABLE = "sweep"
MODES = {"sweep": 0o755, "LICENSE": 0o644, "INSTALL.txt": 0o644,
         "THIRD-PARTY-NOTICES.txt": 0o644}
DIRECTORY_MODE = 0o755
MAX_ARCHIVE = 64 << 20
MAX_MEMBER = {"sweep": 48 << 20}
MAX_TEXT = 8 << 20
MAX_RATIO = 100
# Info-ZIP Unix extra field, type 1, as written by ditto: access and
# modification times, plus numeric uid and gid in local headers only.
UNIX_EXTRA = 0x5855


@dataclass(frozen=True)
class Target:
    """One released platform. Names and rendered texts derive from it."""

    triple: str
    suffix: str
    title: str
    # The last word of `sweep version`.
    platform: str
    # What `uname -m` prints there.
    machine: str
    # What the executable uses without shipping it.
    system: str


MACOS = Target("aarch64-apple-darwin", ".zip", "macOS on Apple silicon", "macos/aarch64",
               "arm64", "macOS system libraries and frameworks, which are part of macOS and not "
               "included here")
_GLIBC = ("the GNU C library and the GCC support library of your distribution, which are "
          "not included here")
LINUX_ARM64 = Target("aarch64-unknown-linux-gnu", ".tar.gz", "Linux on arm64 with glibc",
                     "linux/aarch64", "aarch64", _GLIBC)
LINUX_X86_64 = Target("x86_64-unknown-linux-gnu", ".tar.gz", "Linux on x86-64 with glibc",
                      "linux/x86_64", "x86_64", _GLIBC)
# Every release has one archive for each, in this order, which is also the
# order of their file names in SHA256SUMS.
TARGETS = (MACOS, LINUX_ARM64, LINUX_X86_64)
SUMS = "SHA256SUMS"


def target_of(triple):
    """The released platform of this name. ValueError suits argparse types."""
    for target in TARGETS:
        if target.triple == triple:
            return target
    raise ValueError("not a released target")


class Failure(Exception):
    """Only fixed categories, never native error messages or paths."""


def require(condition, category):
    if not condition:
        raise Failure(category)


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def package_name(version, target):
    return f"sweep-{version}-{target.triple}"


def archive_name(version, target):
    return package_name(version, target) + target.suffix


def archive_names(version):
    return [archive_name(version, target) for target in TARGETS]


def asset_names(version):
    """The exact uploaded files of one release."""
    return [*archive_names(version), SUMS]


def aliases(path):
    # rustc, Cargo and the linker may use different spellings of one root.
    for root in {path.absolute(), path.resolve()}:
        yield root
        for prefix in ("tmp", "var", "etc"):
            private = Path("/private") / prefix
            if root.is_relative_to(private):
                yield Path("/") / prefix / root.relative_to(private)


def private_matches(raw, roots):
    """Labels of roots, in any spelling, and the lab marker found in raw."""
    matches = [label for label, path in roots.items()
               if any(os.fsencode(alias) in raw for alias in aliases(path))]
    # Also catches shortened synthetic paths after the build lab is gone.
    if MARKER.encode() in raw:
        matches.append("synthetic prefix")
    return matches


def require_clear(raw, roots, where):
    found = private_matches(raw, roots)
    require(not found, f"embedded paths in {where} (" + ", ".join(found) + ")")


# Checksums ---------------------------------------------------------------

SUMS_LINE = re.compile(r"([0-9a-f]{64})  ([A-Za-z0-9._-]+)\n")


def sums_text(digests):
    """SHA256SUMS from {archive name: digest}, in file name order."""
    return "".join(f"{digests[name]}  {name}\n" for name in sorted(digests))


def read_sums(sums, version):
    """{archive name: digest}, with exactly one ordered row per archive."""
    try:
        require(sums.is_file() and not sums.is_symlink(), "checksum file")
        require(sums.stat().st_size <= 4096, "checksum file")
        # Not read_text(), which would accept other line endings.
        text = sums.read_bytes().decode("ascii")
    except (OSError, UnicodeDecodeError):
        raise Failure("checksum file") from None
    rows = [SUMS_LINE.fullmatch(line) for line in text.splitlines(keepends=True)]
    require(all(rows), "checksum format")
    require([row.group(2) for row in rows] == archive_names(version), "checksum names")
    return {row.group(2): row.group(1) for row in rows}


def check_sums(sums, archive, version):
    """The archive matches its own row of a complete SHA256SUMS."""
    digests = read_sums(sums, version)
    require(archive.name in digests, "checksum name")
    try:
        digest = sha256(archive.read_bytes())
    except OSError:
        raise Failure("checksum file") from None
    require(digests[archive.name] == digest, "checksum mismatch")
    return digest


# Mach-O ------------------------------------------------------------------

# The system runtime, the standard library's iconv dependency and the
# public Core Foundation capacity API.
# A new entry needs review in release-build.md.
SYSTEM_LIBRARIES = frozenset({
    "/usr/lib/libSystem.B.dylib",
    "/usr/lib/libiconv.2.dylib",
    "/System/Library/Frameworks/CoreFoundation.framework/Versions/A/CoreFoundation",
})
ARM64_HEADER = bytes.fromhex("cffaedfe0c000001")
LC_LOAD_DYLIB, LC_LOAD_DYLINKER, LC_CODE_SIGNATURE = 0xC, 0xE, 0x1D
LC_LAZY_LOAD_DYLIB, LC_DYLD_ENVIRONMENT, LC_BUILD_VERSION = 0x20, 0x27, 0x32
LC_VERSION_MIN_MACOSX = 0x24
LC_LOAD_WEAK_DYLIB, LC_RPATH = 0x80000018, 0x8000001C
LC_REEXPORT_DYLIB, LC_LOAD_UPWARD_DYLIB = 0x8000001F, 0x80000023
DYLIB_COMMANDS = {LC_LOAD_DYLIB, LC_LAZY_LOAD_DYLIB, LC_LOAD_WEAK_DYLIB,
                  LC_REEXPORT_DYLIB, LC_LOAD_UPWARD_DYLIB}
MH_EXECUTE, MH_PIE, PLATFORM_MACOS, TOOL_LD = 2, 0x200000, 1, 3


def is_arm64_executable(raw):
    # Little-endian, 64-bit Mach-O, CPU_TYPE_ARM64, MH_EXECUTE.
    return (len(raw) >= 32 and raw[:8] == ARM64_HEADER
            and int.from_bytes(raw[12:16], "little") == MH_EXECUTE)


def macos_version(value):
    major, minor, patch = value >> 16, (value >> 8) & 0xFF, value & 0xFF
    return f"{major}.{minor}" + (f".{patch}" if patch else "")


def _command_string(raw, start, size, offset):
    require(8 <= offset < size, "Mach-O load commands")
    text = raw[start + offset:start + size].split(b"\0", 1)[0]
    try:
        return text.decode("ascii")
    except UnicodeDecodeError:
        raise Failure("Mach-O load commands") from None


def inspect_macho(raw):
    """Load commands of a thin arm64 executable: what it needs at runtime."""
    require(is_arm64_executable(raw), "arm64 Mach-O")
    ncmds, sizeofcmds, flags = struct.unpack_from("<III", raw, 16)
    require(32 + sizeofcmds <= len(raw), "Mach-O load commands")
    require(flags & MH_PIE, "position-independent executable")
    libraries, dylinkers, builds, signed = [], [], [], False
    offset = 32
    for _ in range(ncmds):
        require(offset + 8 <= 32 + sizeofcmds, "Mach-O load commands")
        cmd, size = struct.unpack_from("<II", raw, offset)
        require(size >= 8 and size % 8 == 0 and offset + size <= 32 + sizeofcmds,
                "Mach-O load commands")
        if cmd in DYLIB_COMMANDS:
            name_offset = struct.unpack_from("<I", raw, offset + 8)[0]
            libraries.append(_command_string(raw, offset, size, name_offset))
        elif cmd == LC_LOAD_DYLINKER:
            name_offset = struct.unpack_from("<I", raw, offset + 8)[0]
            dylinkers.append(_command_string(raw, offset, size, name_offset))
        elif cmd == LC_BUILD_VERSION:
            require(size >= 24, "Mach-O load commands")
            platform, minos, sdk, ntools = struct.unpack_from("<IIII", raw, offset + 8)
            require(size >= 24 + 8 * ntools, "Mach-O load commands")
            tools = dict(struct.unpack_from("<II", raw, offset + 24 + 8 * i)
                         for i in range(ntools))
            builds.append((platform, minos, sdk, tools))
        elif cmd == LC_RPATH:
            raise Failure("runtime search path")
        elif cmd in (LC_DYLD_ENVIRONMENT, LC_VERSION_MIN_MACOSX):
            raise Failure("unexpected load command")
        elif cmd == LC_CODE_SIGNATURE:
            signed = True
        offset += size
    require(len(builds) == 1 and builds[0][0] == PLATFORM_MACOS, "build platform")
    require(dylinkers == ["/usr/lib/dyld"], "dynamic linker")
    unexpected = sorted(set(libraries) - SYSTEM_LIBRARIES)
    require(not unexpected and len(set(libraries)) == len(libraries),
            "unexpected runtime dependency")
    require(signed, "code signature")
    _, minos, sdk, tools = builds[0]
    ld = tools.get(TOOL_LD)
    return {
        "architecture": "arm64",
        "deployment_target": macos_version(minos),
        "sdk": macos_version(sdk),
        "linker": None if ld is None else macos_version(ld),
        "libraries": sorted(libraries),
    }


# ZIP ---------------------------------------------------------------------

NAME = re.compile(r"[A-Za-z0-9._-]+(/[A-Za-z0-9._-]+)*/?")
EOCD = struct.Struct("<4s4H2LH")
LOCAL = struct.Struct("<4s5H3L2H")
DESCRIPTOR = struct.Struct("<3L")


def _extra_fields(extra, where):
    fields, offset = [], 0
    while offset < len(extra):
        require(offset + 4 <= len(extra), f"extra field in {where}")
        header, size = struct.unpack_from("<HH", extra, offset)
        require(offset + 4 + size <= len(extra), f"extra field in {where}")
        fields.append((header, size))
        offset += 4 + size
    require(all(header == UNIX_EXTRA and size in (8, 12) for header, size in fields),
            f"extra field in {where}")


def _local_layout(raw, infos, start_dir):
    """Members are contiguous from offset 0 up to the central directory."""
    ordered = sorted(infos, key=lambda i: i.header_offset)
    require(ordered and ordered[0].header_offset == 0, "archive layout")
    for index, info in enumerate(ordered):
        position = info.header_offset
        limit = ordered[index + 1].header_offset if index + 1 < len(ordered) else start_dir
        require(position + LOCAL.size <= limit <= start_dir, "archive layout")
        (signature, _, flags, method, _, _, crc, compressed, size, name_size,
         extra_size) = LOCAL.unpack_from(raw, position)
        require(signature == b"PK\x03\x04", "archive layout")
        start = position + LOCAL.size
        end = start + name_size + extra_size + info.compress_size
        require(end <= limit, "archive layout")
        name = raw[start:start + name_size]
        extra = raw[start + name_size:start + name_size + extra_size]
        require(name == info.orig_filename.encode("ascii"), "archive layout")
        require(flags == info.flag_bits and method == info.compress_type, "archive layout")
        local = (crc, compressed, size)
        expected = (info.CRC, info.compress_size, info.file_size)
        if flags & 0x8:
            require(all(value in (0, actual) for value, actual in zip(local, expected)),
                    "local member values")
            # The CRC itself can equal the optional signature. Use the next
            # record boundary to distinguish the two non-ZIP64 layouts.
            length = limit - end
            require(length in (DESCRIPTOR.size, DESCRIPTOR.size + 4), "data descriptor length")
            if length == DESCRIPTOR.size + 4:
                require(raw[end:end + 4] == b"PK\x07\x08", "data descriptor signature")
                end += 4
            require(DESCRIPTOR.unpack_from(raw, end) == expected, "data descriptor values")
        else:
            require(end == limit, "archive layout")
            require(local == expected, "local member values")
        yield info, extra


def read_archive(path):
    try:
        require(path.is_file() and not path.is_symlink(), "archive input")
        require(0 < path.stat().st_size <= MAX_ARCHIVE, "archive size")
        return path.read_bytes()
    except OSError:
        raise Failure("archive input") from None


def check_members(members, roots, approved):
    """Content rules every package shares, once its structure is accepted."""
    for member, data in members.items():
        if member != EXECUTABLE:
            check_text(data, member)
        require_clear(data, roots, member)
    if approved is not None:
        for member, entry in approved.items():
            found = members.get(member)
            require(found is not None and (len(found), sha256(found)) == entry,
                    f"payload digest ({member})")


def inspect_zip(path, version, roots, approved=None):
    """Check the finished archive before anything extracts or runs it.

    Returns the contents of the four files as {member: bytes}.
    """
    package = package_name(version, MACOS)
    raw = read_archive(path)
    require(raw[:4] == b"PK\x03\x04", "archive structure")
    require(len(raw) >= EOCD.size and raw[-EOCD.size:-EOCD.size + 4] == b"PK\x05\x06",
            "archive structure")
    (_, disk, cd_disk, _, count, cd_size, cd_offset,
     comment_size) = EOCD.unpack_from(raw, len(raw) - EOCD.size)
    require(disk == cd_disk == 0 and comment_size == 0, "archive structure")
    require(cd_offset + cd_size + EOCD.size == len(raw), "archive structure")
    try:
        archive = zipfile.ZipFile(io.BytesIO(raw))
        infos = archive.infolist()
    except (zipfile.BadZipFile, zipfile.LargeZipFile, ValueError, EOFError,
            NotImplementedError):
        raise Failure("archive structure") from None
    require(len(infos) == count and archive.start_dir == cd_offset, "archive structure")
    names = [info.orig_filename for info in infos]
    require(len(set(names)) == len(names)
            and len({n.casefold() for n in names}) == len(names), "duplicate member")
    for info in infos:
        name = info.orig_filename
        require(NAME.fullmatch(name) is not None
                and not {".", ".."} & set(name.rstrip("/").split("/")), "unsafe path")
        require_clear(name.encode() + info.extra + info.comment, roots, "archive metadata")
        require(not info.comment, "member comment")
        require(info.create_system == 3, "member metadata")
        require(not info.flag_bits & 0x1, "encrypted member")
        require(info.flag_bits & ~0x808 == 0, "member metadata")
        require(info.compress_type in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED),
                "member metadata")
        _extra_fields(info.extra, "central directory")
        mode = info.external_attr >> 16
        require(not stat.S_ISLNK(mode), "link member")
    for info, extra in _local_layout(raw, infos, cd_offset):
        _extra_fields(extra, "local header")
        require_clear(extra, roots, "archive metadata")
    expected = {f"{package}/{name}" for name in MODES} | {package + "/"}
    present = set(names)
    require(not expected - present, "missing member")
    require(not present - expected, "unexpected member")
    members = {}
    for info in infos:
        mode = info.external_attr >> 16
        if info.orig_filename == package + "/":
            require(stat.S_ISDIR(mode), "member type")
            require(stat.S_IMODE(mode) == DIRECTORY_MODE and info.file_size == 0,
                    "member mode")
            continue
        member = info.orig_filename.split("/", 1)[1]
        require(stat.S_ISREG(mode), "member type")
        require(stat.S_IMODE(mode) == MODES[member], f"member mode ({member})")
        limit = MAX_MEMBER.get(member, MAX_TEXT)
        require(info.file_size <= limit
                and info.file_size <= MAX_RATIO * max(info.compress_size, 1),
                "member size")
        try:
            data = archive.read(info)
        except (zipfile.BadZipFile, zipfile.LargeZipFile, zlib.error, ValueError,
                EOFError, NotImplementedError, OSError):
            raise Failure("archive integrity") from None
        require(len(data) == info.file_size, "archive integrity")
        members[member] = data
    require(is_arm64_executable(members[EXECUTABLE]), "arm64 Mach-O")
    check_members(members, roots, approved)
    return members


# Contents ----------------------------------------------------------------

def check_text(data, member):
    try:
        text = data.decode("utf-8")
    except UnicodeDecodeError:
        raise Failure(f"text member ({member})") from None
    require(text and text.endswith("\n") and "\r" not in text and "\0" not in text
            and not text.startswith("﻿"), f"text member ({member})")


def inspect_tree(base, version, target, approved=None, reference=None, siblings=()):
    """Check an extracted or staged package directory, never repairing it.

    Returns {member: (size, sha256)}. With reference, compares bytes with the
    staged files.
    """
    package = package_name(version, target)
    try:
        entries = sorted(os.listdir(base))
        require(entries == sorted([package, *siblings]), "extracted tree")
        top = base / package
        info = os.lstat(top)
        require(stat.S_ISDIR(info.st_mode), "extracted type")
        require(stat.S_IMODE(info.st_mode) == DIRECTORY_MODE, "extracted mode")
        require(sorted(os.listdir(top)) == sorted(MODES), "extracted tree")
        manifest = {}
        for member, mode in MODES.items():
            path = top / member
            info = os.lstat(path)
            require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1,
                    f"extracted type ({member})")
            require(stat.S_IMODE(info.st_mode) == mode, f"extracted mode ({member})")
            data = path.read_bytes()
            manifest[member] = (len(data), sha256(data))
            if reference is not None:
                require(data == (reference / package / member).read_bytes(),
                        f"payload bytes ({member})")
    except OSError:
        raise Failure("extracted tree") from None
    if approved is not None:
        require(manifest == approved, "payload digest")
    return manifest


def verify_then_extract(archive_path, sums, version, target, gate, approved, dest,
                        extractor, reference=None):
    """Checksum and archive gate first. Only then extract into an empty dest."""
    check_sums(sums, archive_path, version)
    gate(archive_path)
    try:
        require(dest.is_dir() and not dest.is_symlink() and not os.listdir(dest),
                "extraction directory")
    except OSError:
        raise Failure("extraction directory") from None
    extractor(archive_path, dest)
    return inspect_tree(dest, version, target, approved, reference)


def package_revision(members):
    """The source revision a complete package names, with no open obligation."""
    try:
        notices = members["THIRD-PARTY-NOTICES.txt"].decode()
        guide = members["INSTALL.txt"].decode()
    except UnicodeDecodeError:
        raise Failure("text member") from None
    require_no_open_obligations(notices)
    revisions = re.findall(r"^Built from commit ([0-9a-f]{40})\.$", guide, re.M)
    require(len(revisions) == 1, "package revision")
    return revisions[0]


# Qualification record ----------------------------------------------------

# Travels with the archive from the job that qualified it to the one that
# assembles the release. Its digest takes a separate route, as a job output.
RECORD = "record.json"
RECORD_KEYS = {"schema", "target", "version", "revision", "archive", "members", "evidence"}


def record_bytes(target, version, revision, name, data, members, evidence):
    """members maps each name to (size, sha256). evidence has no local paths."""
    return (json.dumps({
        "schema": 1, "target": target.triple, "version": version, "revision": revision,
        "archive": {"name": name, "size": len(data), "sha256": sha256(data)},
        "members": {member: {"size": size, "sha256": digest}
                    for member, (size, digest) in members.items()},
        "evidence": evidence,
    }, indent=2, ensure_ascii=False) + "\n").encode()


def read_record(data):
    try:
        record = json.loads(data)
        require(isinstance(record, dict) and record.keys() == RECORD_KEYS
                and record["schema"] == 1, "qualification record")
        archive = record["archive"]
        entries = [archive, *record["members"].values()]
        require(record["members"].keys() == MODES.keys() and archive.keys() == {
            "name", "size", "sha256"} and all(
                type(e["size"]) is int and re.fullmatch("[0-9a-f]{64}", e["sha256"])
                for e in entries) and isinstance(record["evidence"], dict),
            "qualification record")
    except (ValueError, KeyError, TypeError, AttributeError):
        raise Failure("qualification record") from None
    return record


# Build inputs ------------------------------------------------------------

def depinfo_paths(text):
    """Inputs of the first rule in a Makefile-style dependency file."""
    line = text.split("\n", 1)[0]
    paths, current, chars = [], [], iter(line)
    for c in chars:
        if c == "\\":
            current.append(next(chars, ""))
        elif c.isspace():
            if current:
                paths.append("".join(current))
                current = []
        else:
            current.append(c)
    if current:
        paths.append("".join(current))
    require(paths and paths[0].endswith(":"), "dependency info")
    return paths[1:]


# Third-party notices -----------------------------------------------------

LICENSE_FILE = re.compile(r"(LICEN[CS]E|COPYING|COPYRIGHT|NOTICE|UNLICENSE)", re.I)
TREE_LINE = re.compile(r"(\S+) v(\S+)((?: \([^)]*\))*)")


def parse_tree(text):
    """Registry packages from `cargo tree --prefix none --format {p}`.

    The root line carries a local path. It is recognised and dropped here.
    """
    packages, roots = set(), 0
    for line in text.splitlines():
        line = line.strip()
        if not line:
            continue
        match = TREE_LINE.fullmatch(line)
        require(match is not None, "dependency graph")
        notes = match.group(3)
        if "(/" in notes:
            require(match.group(1) == CARGO_PACKAGE, "dependency graph")
            roots += 1
            continue
        require(re.fullmatch(r"( \((proc-macro|\*)\))*", notes) is not None,
                "dependency graph")
        packages.add((match.group(1), match.group(2)))
    require(roots >= 1, "dependency graph")
    return packages


def load_inventory(text):
    try:
        data = tomllib.loads(text)
    except tomllib.TOMLDecodeError:
        raise Failure("notice inventory") from None
    std = data.get("rust-std", {})
    obligations = data.get("obligations", {})
    require(isinstance(std.get("toolchain"), str) and isinstance(std.get("notice"), str),
            "notice inventory")
    known = [target.triple for target in TARGETS]
    entries = {}
    for entry in data.get("packages", []):
        key = (entry.get("name"), entry.get("version"))
        require(all(isinstance(v, str) for v in key) and key not in entries,
                "notice inventory")
        require(isinstance(entry.get("license"), str)
                and entry.get("role") in ("linked", "build-time")
                and isinstance(entry.get("files"), list)
                and all(isinstance(f, str) for f in entry["files"]), "notice inventory")
        reason = entry.get("unresolved")
        require(reason is None or (reason in obligations and not entry["files"]),
                "notice inventory")
        require(reason is not None or entry["files"], "notice inventory")
        targets = entry.get("targets", known)
        require(isinstance(targets, list) and targets and len(targets) == len(set(targets))
                and set(targets) <= set(known), "notice inventory")
        entries[key] = entry
    for name, obligation in obligations.items():
        require(all(isinstance(obligation.get(k), str)
                    for k in ("summary", "source", "fallback")), "notice inventory")
    return {"packages": entries, "std": std, "obligations": obligations}


def for_target(inventory, target):
    """The reviewed entries of one package. Most are shared by all of them."""
    packages = {key: entry for key, entry in inventory["packages"].items()
                if target.triple in entry.get("targets", [target.triple])}
    return dict(inventory, packages=packages)


def label(key):
    return f"{key[0]} {key[1]}"


def check_coverage(inventory, graph, linked, details, pin):
    """The reviewed inventory must describe exactly the locked target graph.

    graph and linked are sets of (name, version); details maps each package
    to {"license": str, "files": [license-like file names]}. Returns the open
    obligations as [(package label, obligation name)].
    """
    packages = inventory["packages"]
    require(inventory["std"]["toolchain"] == pin, "notice toolchain")
    missing = sorted(graph - packages.keys())
    stale = sorted(packages.keys() - graph)
    require(not missing and not stale, "notice coverage ("
            + "; ".join([f"missing {label(k)}" for k in missing]
                        + [f"stale {label(k)}" for k in stale]) + ")")
    blockers = []
    for key in sorted(graph):
        entry = packages[key]
        role = "linked" if key in linked else "build-time"
        require(entry["role"] == role, f"notice role ({label(key)})")
        found = details.get(key)
        require(found is not None, f"notice source ({label(key)})")
        require(entry["license"] == found["license"], f"notice license ({label(key)})")
        require(sorted(entry["files"]) == sorted(found["files"]),
                f"notice files ({label(key)})")
        if "unresolved" in entry:
            blockers.append((label(key), entry["unresolved"]))
    return blockers


def check_lockfile(inventory, lock_text, manifest_version):
    """Inventory versions exist in Cargo.lock, and the workspace version matches."""
    try:
        lock = tomllib.loads(lock_text)
    except tomllib.TOMLDecodeError:
        raise Failure("lockfile") from None
    registry = {(p["name"], p["version"]) for p in lock.get("package", [])
                if str(p.get("source", "")).startswith("registry+")}
    local = [p for p in lock.get("package", []) if "source" not in p]
    require([(p["name"], p["version"]) for p in local] == [(CARGO_PACKAGE, manifest_version)],
            "lockfile workspace version")
    stale = sorted(inventory["packages"].keys() - registry)
    require(not stale, "notice coverage (" + "; ".join(
        f"not in Cargo.lock {label(k)}" for k in stale) + ")")


OPEN_SECTION = "\nOpen obligations\n----------------\n\n"
CRATES_SECTION = "\nRust crates\n-----------\n"


def require_no_open_obligations(text):
    """The rendered notices state no open obligation.

    Coverage checks can pass while the inventory still names unresolved
    entries. A release needs the section itself to hold only "None.".
    """
    section = text.split(CRATES_SECTION, 1)[0]
    require(CRATES_SECTION in text and section.count(OPEN_SECTION) == 1
            and section.endswith(OPEN_SECTION + "None.\n"), "open notice obligations")


def license_text(data, where):
    try:
        text = data.decode("utf-8")
    except UnicodeDecodeError:
        raise Failure(f"notice text ({where})") from None
    text = text.removeprefix("﻿").replace("\r\n", "\n").replace("\r", "\n")
    require("\0" not in text, f"notice text ({where})")
    text = "\n".join(line.rstrip() for line in text.split("\n")).strip("\n")
    require(text, f"notice text ({where})")
    return text + "\n"


class _Text(html.parser.HTMLParser):
    BLOCKS = {"p", "div", "h1", "h2", "h3", "h4", "li", "ul", "ol", "details",
              "summary", "pre", "br", "tr", "table", "title", "section"}
    SKIP = {"style", "script", "head"}

    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.parts, self.pre, self.skip = [], 0, 0

    def handle_starttag(self, tag, attrs):
        if tag in self.SKIP:
            self.skip += 1
        elif tag in self.BLOCKS:
            self.parts.append("\n")
            self.pre += tag == "pre"

    def handle_endtag(self, tag):
        if tag in self.SKIP:
            self.skip = max(0, self.skip - 1)
        elif tag in self.BLOCKS:
            self.parts.append("\n")
            self.pre = max(0, self.pre - (tag == "pre"))

    def handle_data(self, data):
        if self.skip:
            return
        if not self.pre:
            data = re.sub(r"\s+", " ", data)
            if not self.parts or self.parts[-1].endswith("\n"):
                data = data.lstrip(" ")
        self.parts.append(data)


def html_text(data):
    """Deterministic plain text of the Rust standard library notice."""
    parser = _Text()
    parser.feed(license_text(data, "rust-std"))
    parser.close()
    text = "\n".join(line.rstrip() for line in "".join(parser.parts).split("\n"))
    return re.sub(r"\n{3,}", "\n\n", text).strip("\n") + "\n"


def render_notices(version, target, inventory, sources, std_text, fallbacks, lock_digest,
                   startup=None):
    """THIRD-PARTY-NOTICES.txt for one target's inventory.

    sources maps each package to {"authors": [...], "repository": str or
    None, "texts": {file name: bytes}}. fallbacks maps an SPDX id to the
    standard license text used where a crate publishes none. startup covers the
    C library objects that every Linux executable contains.
    """
    require((startup is None) == (target == MACOS), "startup notice")
    packages = inventory["packages"]
    obligations = inventory["obligations"]
    pin = inventory["std"]["toolchain"]
    blockers = [(key, packages[key]["unresolved"]) for key in sorted(packages)
                if "unresolved" in packages[key]]
    texts, uses = {}, {}

    def reference(text, use):
        if text not in texts:
            texts[text] = f"T{len(texts) + 1}"
            uses[text] = []
        uses[text].append(use)
        return texts[text]

    out = [
        "Third-party notices",
        f"Sweep {version} for {target.title} ({target.triple})",
        "",
        *textwrap.wrap(
            "The sweep executable contains the Rust standard library and the "
            "Rust crates marked \"linked\" below, as resolved by the Cargo.lock "
            f"of this release (SHA-256 {lock_digest}). Crates marked "
            "\"build-time\" ran only while compiling and are listed for "
            f"completeness. Sweep also uses {target.system}.", 76),
        "",
        "Open obligations",
        "----------------",
        "",
    ]
    if not blockers:
        out.append("None.")
    for name in sorted({reason for _, reason in blockers}):
        affected = ", ".join(label(k) for k, reason in blockers if reason == name)
        out += [f"[{name}] {affected}",
                *textwrap.wrap(obligations[name]["summary"], 76),
                *textwrap.wrap("Source: " + obligations[name]["source"], 76), ""]
    out += ["", "Rust crates", "-----------", ""]
    for key in sorted(packages):
        entry, source = packages[key], sources[key]
        out += [f"{label(key)} ({entry['role']})",
                f"  License: {entry['license']}",
                f"  Source: https://crates.io/crates/{key[0]}/{key[1]}"]
        if source.get("repository"):
            out.append(f"  Repository: {source['repository']}")
        if "unresolved" in entry:
            obligation = obligations[entry["unresolved"]]
            if source.get("authors"):
                out.append("  Authors: " + "; ".join(source["authors"]))
            ref = reference(fallbacks[obligation["fallback"]],
                            f"standard {obligation['fallback']} text")
            out.append(f"  Files: none published. Standard {obligation['fallback']} "
                       f"text [{ref}]. Open obligation [{entry['unresolved']}].")
        else:
            refs = []
            for name in sorted(entry["files"]):
                text = license_text(source["texts"][name], label(key))
                refs.append(f"{name} [{reference(text, f'{label(key)} {name}')}]")
            out.append("  Files: " + ", ".join(refs))
        out.append("")
    out += ["", "License texts", "-------------", ""]
    for text, ref in texts.items():
        out += [f"[{ref}] " + "; ".join(uses[text]), "", text.rstrip("\n"), "", ""]
    out += [f"Rust standard library (rustc {pin})",
            "-" * len(f"Rust standard library (rustc {pin})"), "",
            std_text.rstrip("\n"), ""]
    if startup:
        out += ["", "GNU C Library startup code", "--------------------------", "",
                startup.rstrip("\n"), ""]
    return "\n".join(out)


# Packaged guide ----------------------------------------------------------

# Pass only if SHA256SUMS has exactly one row for this archive and the digest
# matches. A plain `-c SHA256SUMS` fails without the other two archives, and
# --ignore-missing would accept a check of some other file. The digest length
# matters because shasum picks its algorithm from it.
VERIFY = """\
LC_ALL=C awk -v name=@ARCHIVE@ '
  length($1) != 64 || $0 !~ /^[0-9a-f]+  [A-Za-z0-9._-]+$/ { bad = 1 }
  $2 == name { rows++; row = $0 }
  END { if (!bad && rows == 1) print row }
' SHA256SUMS | @SHA256@ -c -"""

# Exact commands from INSTALL.txt. The rehearsal runs these strings, and
# guide_steps() proves that the packaged guide shows each one verbatim.
STEPS = {
    "verify": VERIFY,
    "extract": "@EXTRACT@",
    "install": """\
mkdir -p "$HOME/.local/bin"
if [ -e "$HOME/.local/bin/sweep" ] || [ -L "$HOME/.local/bin/sweep" ]; then
  echo "sweep: $HOME/.local/bin/sweep already exists; see Upgrade" >&2; false
else
  cp @PACKAGE@/sweep "$HOME/.local/bin/sweep"
fi""",
    "path": 'export PATH="$HOME/.local/bin:$PATH"',
    "profile": r'''printf '\n%s\n' 'export PATH="$HOME/.local/bin:$PATH"' >> "$HOME/@PROFILE@"''',
    "which": "command -v sweep\nsweep version",
    "scan": "sweep scan . --depth 1 --top 10",
    "copies": "which -a sweep",
    "upgrade": """\
if [ -e "$HOME/.local/bin/sweep.previous" ] || [ -L "$HOME/.local/bin/sweep.previous" ]; then
  echo "sweep: move $HOME/.local/bin/sweep.previous aside first" >&2; false
else
  mv "$HOME/.local/bin/sweep" "$HOME/.local/bin/sweep.previous" &&
    cp @PACKAGE@/sweep "$HOME/.local/bin/sweep"
fi""",
    "rollback": 'mv "$HOME/.local/bin/sweep.previous" "$HOME/.local/bin/sweep"',
    "uninstall": 'rm "$HOME/.local/bin/sweep"',
}
# Commands that differ by system: checksum tool, extraction and login profile.
TOOLS = {
    ".zip": {"SHA256": "shasum -a 256", "EXTRACT": "ditto -x -k @ARCHIVE@ .",
             "PROFILE": ".zprofile"},
    ".tar.gz": {"SHA256": "sha256sum", "EXTRACT": "tar -xzf @ARCHIVE@", "PROFILE": ".profile"},
}
REVISION = re.compile(r"[0-9a-f]{40}(?:[0-9a-f]{24})?")


def fill(template, version, target, revision=None):
    values = {**TOOLS[target.suffix], "ARCHIVE": archive_name(version, target),
              "PACKAGE": package_name(version, target), "TITLE": target.title,
              "MACHINE": target.machine,
              "VERSION": version}
    if revision is not None:
        values["REVISION"] = revision
    # EXTRACT itself names the archive, so it comes first.
    for name, value in values.items():
        template = template.replace(f"@{name}@", value)
    return template


def guide_template(target):
    return "packaging/INSTALL.txt.in" if target == MACOS else "packaging/INSTALL-linux.txt.in"


def render_guide(template, version, target, revision):
    """INSTALL.txt names the source revision, so a blocked user can build it."""
    require(REVISION.fullmatch(revision) is not None, "guide revision")
    text = fill(template, version, target, revision)
    require(re.search(r"@[A-Z0-9_]+@", text) is None, "guide template")
    check_text(text.encode(), "INSTALL.txt")
    return text


def guide_steps(guide, version, target):
    """The rendered steps, each shown verbatim and indented in the guide."""
    steps = {}
    for name, step in STEPS.items():
        step = fill(step, version, target)
        require(textwrap.indent(step, "    ") + "\n" in guide, f"guide step ({name})")
        steps[name] = step
    return steps
