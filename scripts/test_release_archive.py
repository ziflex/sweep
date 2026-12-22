#!/usr/bin/env python3
"""Portable controls for the release packages. Synthetic inputs only.

No test runs a process, and no fixture executable is ever executed: the
Mach-O fixtures are headers and load commands without code.
"""

import io
import os
from pathlib import Path
import stat
import struct
import subprocess
import tempfile
import textwrap
import tomllib
import unittest
from unittest.mock import patch
import warnings
import zipfile

import release_archive as archive
from release_archive import LINUX_ARM64, LINUX_X86_64, MACOS, SUMS, TARGETS, Failure

ROOT = Path(__file__).resolve().parents[1]
VERSION = "9.8.7"
REVISION = "0123456789abcdef" * 2 + "01234567"
# Advice that would weaken Gatekeeper or remove quarantine. Never in user docs.
WEAKENING = ("xattr", "com.apple.quarantine", "master-disable", "global-disable",
             "--add --label", "Open Anyway")
PKG = archive.package_name(VERSION, MACOS)
LIBRARIES = ["/usr/lib/libSystem.B.dylib", "/usr/lib/libiconv.2.dylib"]


def padded(data):
    return data + bytes(-len(data) % 8)


def command(cmd, body):
    data = padded(struct.pack("<II", cmd, 0) + body)
    return struct.pack("<II", cmd, len(data)) + data[8:]


def macho(libraries=LIBRARIES, cpu=0x0100000C, platform=1, flags=0x200085, rpath=None,
          signed=True, filetype=2, padding=b""):
    """Header and load commands of a thin Mach-O. Never executable."""
    commands = [command(archive.LC_LOAD_DYLINKER, struct.pack("<I", 12) + b"/usr/lib/dyld\0"),
                struct.pack("<IIIIIIII", archive.LC_BUILD_VERSION, 32, platform, 11 << 16,
                            27 << 16 | 3 << 8, 1, archive.TOOL_LD, 1272 << 16)]
    for name in libraries:
        commands.append(command(archive.LC_LOAD_DYLIB, struct.pack("<IIII", 24, 2, 1 << 16, 1 << 16)
                                + name.encode() + b"\0"))
    if rpath is not None:
        commands.append(command(archive.LC_RPATH, struct.pack("<I", 12) + rpath.encode() + b"\0"))
    if signed:
        commands.append(struct.pack("<IIII", archive.LC_CODE_SIGNATURE, 16, 0, 0))
    body = b"".join(commands)
    header = struct.pack("<IIIIIIII", 0xFEEDFACF, cpu, 0, filetype, len(commands), len(body),
                         flags, 0)
    return header + body + padding


def entry(name, data=b"", mode=0o644, kind=stat.S_IFREG, extra=b"", comment=b""):
    return {"name": name, "data": data, "mode": mode, "kind": kind, "extra": extra,
            "comment": comment}


def write_zip(path, members, comment=b""):
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")  # duplicate names are deliberate
        with zipfile.ZipFile(path, "w") as z:
            z.comment = comment
            for m in members:
                info = zipfile.ZipInfo(m["name"], date_time=(2026, 1, 1, 0, 0, 0))
                info.create_system = 3
                info.external_attr = (m["kind"] | m["mode"]) << 16
                if m["kind"] == stat.S_IFDIR:
                    info.external_attr |= 0x10
                else:
                    info.compress_type = zipfile.ZIP_DEFLATED
                info.extra = m["extra"]
                info.comment = m["comment"]
                z.writestr(info, m["data"])


class StreamingZip(io.BytesIO):
    """Force zipfile to emit data descriptors instead of patching the headers."""

    def seek(self, *args):
        raise io.UnsupportedOperation("stream")


def descriptor_zip(members, signed, change=lambda descriptor: descriptor):
    stream = StreamingZip()
    write_zip(stream, members)
    raw = stream.getvalue()
    # Vary only the last descriptor. No member offsets need adjusting.
    end = len(raw) - archive.EOCD.size
    trailer = list(archive.EOCD.unpack_from(raw, end))
    central = trailer[6]
    descriptor = raw[central - 16:central]
    assert descriptor[:4] == b"PK\x07\x08"
    replacement = change(descriptor if signed else descriptor[4:])
    trailer[6] += len(replacement) - 16
    return (raw[:central - 16] + replacement + raw[central:end]
            + archive.EOCD.pack(*trailer))


def flip_byte(raw, offset):
    changed = bytearray(raw)
    changed[offset] ^= 1
    return bytes(changed)


def sums_with(name, digest):
    """A complete SHA256SUMS with this digest in the archive's own row."""
    return archive.sums_text({
        **{other: archive.sha256(other.encode()) for other in archive.archive_names(VERSION)},
        name: digest})


def python_extract(source, dest):
    """Test extractor: recreate names and modes as an archive tool would."""
    with zipfile.ZipFile(source) as z:
        for info in z.infolist():
            path = dest / info.filename
            mode = stat.S_IMODE(info.external_attr >> 16)
            if info.filename.endswith("/"):
                path.mkdir()
            else:
                path.write_bytes(z.read(info))
            os.chmod(path, mode)


class Fixture(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.temp = Path(temp.name)
        self.root = self.temp / "synthetic-build-root"
        self.roots = {"root": self.root}
        self.stage = self.temp / "stage"
        top = self.stage / PKG
        top.mkdir(parents=True)
        self.payload = {
            "sweep": macho(),
            "LICENSE": b"MIT License\n\nCopyright (c) synthetic\n",
            "INSTALL.txt": b"Install the synthetic package.\n",
            "THIRD-PARTY-NOTICES.txt": b"Third-party notices\n",
        }
        for name, data in self.payload.items():
            (top / name).write_bytes(data)
            os.chmod(top / name, archive.MODES[name])
        os.chmod(top, archive.DIRECTORY_MODE)
        self.approved = archive.inspect_tree(self.stage, VERSION, MACOS)
        self.zip = self.temp / "out" / archive.archive_name(VERSION, MACOS)
        self.zip.parent.mkdir()
        self.sums = self.zip.parent / SUMS
        self.dest = self.temp / "extract"
        self.dest.mkdir()
        self.calls = []
        for name in ("run", "Popen", "call", "check_call", "check_output"):
            patcher = patch.object(subprocess, name, side_effect=AssertionError("no process"))
            patcher.start()
            self.addCleanup(patcher.stop)

    def members(self, **replace):
        found = [entry(PKG + "/", mode=0o755, kind=stat.S_IFDIR)]
        for name, data in self.payload.items():
            found.append(entry(f"{PKG}/{name}", data, archive.MODES[name]))
        for name, value in replace.items():
            name = name.replace("_", ".")
            found = [m for m in found if m["name"] != f"{PKG}/{name}"]
            if value is not None:
                found.append(value)
        return found

    def extractor(self, source, dest):
        self.calls.append(source)
        python_extract(source, dest)

    def gate(self, members=None, comment=b"", damage=None, sums=None, raw=None):
        if raw is None:
            write_zip(self.zip, self.members() if members is None else members, comment)
        else:
            self.zip.write_bytes(raw)
        if damage is not None:
            self.zip.write_bytes(damage(self.zip.read_bytes()))
        digest = archive.sha256(self.zip.read_bytes())
        self.sums.write_text(sums if sums is not None else sums_with(self.zip.name, digest))
        try:
            archive.verify_then_extract(
                self.zip, self.sums, VERSION, MACOS,
                lambda path: archive.inspect_zip(path, VERSION, self.roots, self.approved),
                self.approved, self.dest, self.extractor, reference=self.stage)
        except Failure as error:
            message = str(error)
            self.assertNotIn(str(self.temp), message)
            self.assertNotIn("synthetic-build-root", message)
            self.assertEqual(self.calls, [], "extracted after a rejected gate")
            self.assertEqual(os.listdir(self.dest), [])
            return message
        return None


class Gate(Fixture):
    def reject_metadata(self, category, **kwargs):
        with patch.object(self, "extractor", side_effect=AssertionError("extractor called")) as extract:
            self.assertEqual(self.gate(**kwargs), category)
            extract.assert_not_called()
        self.assertEqual(os.listdir(self.dest), [])

    def test_explicit_directory_required(self):
        self.reject_metadata("missing member", members=self.members()[1:])
        wrong_mode = entry(PKG + "/", kind=stat.S_IFDIR, mode=0o700)
        self.reject_metadata("member mode", members=[wrong_mode, *self.members()[1:]])
        wrong_type = entry(PKG + "/", mode=0o755)
        self.reject_metadata("member type", members=[wrong_type, *self.members()[1:]])

    def test_local_fields_match_central_directory(self):
        def damage(raw):
            with zipfile.ZipFile(io.BytesIO(raw)) as z:
                offset = z.getinfo(f"{PKG}/sweep").header_offset
            return flip_byte(raw, offset + 14 + field * 4)

        for field in range(3):
            with self.subTest(field=field):
                self.reject_metadata("local member values", damage=damage)

    def test_signed_descriptors(self):
        self.assertIsNone(self.gate(raw=descriptor_zip(self.members(), True)))
        self.assertEqual(self.calls, [self.zip])

    def test_unsigned_descriptor(self):
        self.assertIsNone(self.gate(raw=descriptor_zip(self.members(), False)))
        self.assertEqual(self.calls, [self.zip])

    def test_descriptor_fields_match_central_directory(self):
        for signed in (False, True):
            for field in range(3):
                with self.subTest(signed=signed, field=field):
                    raw = descriptor_zip(self.members(), signed, lambda d: flip_byte(d, -12 + field * 4))
                    self.reject_metadata("data descriptor values", raw=raw)

    def test_descriptor_boundaries_and_signature(self):
        for signed in (False, True):
            for case, change in (("short", lambda d: d[:-1]), ("extra", lambda d: d + b"\0"),
                                 ("missing", lambda d: b"")):
                with self.subTest(signed=signed, case=case):
                    self.reject_metadata("data descriptor length",
                                         raw=descriptor_zip(self.members(), signed, change))
        raw = descriptor_zip(self.members(), True, lambda d: flip_byte(d, 0))
        self.reject_metadata("data descriptor signature", raw=raw)

    def test_valid_package_is_extracted_once_after_the_gate(self):
        self.assertIsNone(self.gate())
        self.assertEqual(self.calls, [self.zip])
        self.assertEqual(archive.inspect_tree(self.dest, VERSION, MACOS), self.approved)
        self.assertEqual(archive.inspect_zip(self.zip, VERSION, self.roots), self.payload)

    def test_damaged_archive(self):
        self.assertEqual(self.gate(damage=lambda raw: raw[:-30]), "archive structure")

        def flip(raw):
            with zipfile.ZipFile(self.zip) as z:
                info = z.getinfo(f"{PKG}/sweep")
            at = (info.header_offset + 30 + len(info.orig_filename) + len(info.extra)
                  + info.compress_size // 2)
            return raw[:at] + bytes([raw[at] ^ 0xFF]) + raw[at + 1:]
        self.assertEqual(self.gate(damage=flip), "archive integrity")
        self.assertEqual(self.gate(damage=lambda raw: b"junk" + raw), "archive structure")

    def test_bad_checksum(self):
        self.assertEqual(self.gate(sums=sums_with(self.zip.name, "0" * 64)), "checksum mismatch")
        # The archive has another package's digest.
        other = archive.archive_name(VERSION, LINUX_X86_64)
        write_zip(self.zip, self.members())
        digest = archive.sha256(self.zip.read_bytes())
        self.assertEqual(self.gate(sums=sums_with(other, digest)), "checksum mismatch")
        self.sums.unlink()
        with self.assertRaisesRegex(Failure, "^checksum file$"):
            archive.check_sums(self.sums, self.zip, VERSION)

    def test_substituted_executable_with_recomputed_checksum(self):
        other = entry(f"{PKG}/sweep", macho(padding=b"\0" * 8), 0o755)
        self.assertEqual(self.gate(self.members(sweep=other)), "payload digest (sweep)")

    def test_wrong_architecture(self):
        x86 = entry(f"{PKG}/sweep", macho(cpu=0x01000007), 0o755)
        self.assertEqual(self.gate(self.members(sweep=x86)), "arm64 Mach-O")

    def test_missing_notice_and_lost_execute_bit(self):
        self.assertEqual(self.gate(self.members(**{"THIRD-PARTY-NOTICES_txt": None})),
                         "missing member")
        lost = entry(f"{PKG}/sweep", self.payload["sweep"], 0o644)
        self.assertEqual(self.gate(self.members(sweep=lost)), "member mode (sweep)")
        writable = entry(f"{PKG}/LICENSE", self.payload["LICENSE"], 0o666)
        self.assertEqual(self.gate(self.members(LICENSE=writable)), "member mode (LICENSE)")

    def test_unexpected_and_duplicate_members(self):
        extra = self.members() + [entry(f"{PKG}/extra.txt", b"x\n")]
        self.assertEqual(self.gate(extra), "unexpected member")
        other = self.members() + [entry("other/", mode=0o755, kind=stat.S_IFDIR)]
        self.assertEqual(self.gate(other), "unexpected member")
        twice = self.members() + [entry(f"{PKG}/LICENSE", self.payload["LICENSE"])]
        self.assertEqual(self.gate(twice), "duplicate member")
        folded = self.members() + [entry(f"{PKG}/license", self.payload["LICENSE"])]
        self.assertEqual(self.gate(folded), "duplicate member")

    def test_unsafe_paths_and_links(self):
        for name in (f"{PKG}/../evil", "/evil", f"{PKG}\\evil", f"{PKG}//x", f"{PKG}/./x",
                     "é/x"):
            self.assertEqual(self.gate(self.members() + [entry(name, b"x\n")]),
                             "unsafe path", name)
        link = entry(f"{PKG}/sweep", b"/bin/sh", 0o755, kind=stat.S_IFLNK)
        self.assertEqual(self.gate(self.members(sweep=link)), "link member")
        fifo = entry(f"{PKG}/sweep", b"", 0o755, kind=stat.S_IFIFO)
        self.assertEqual(self.gate(self.members(sweep=fifo)), "member type")

    def test_private_prefixes_in_contents_and_metadata(self):
        root = os.fsencode(self.root)
        text = entry(f"{PKG}/INSTALL.txt", b"Built in " + root + b"/x\n")
        self.assertEqual(self.gate(self.members(INSTALL_txt=text)),
                         "embedded paths in INSTALL.txt (root)")
        marker = entry(f"{PKG}/THIRD-PARTY-NOTICES.txt", b"/tmp/sweep-candidate-x/a\n")
        self.assertEqual(self.gate(self.members(**{"THIRD-PARTY-NOTICES_txt": marker})),
                         "embedded paths in THIRD-PARTY-NOTICES.txt (synthetic prefix)")
        binary = entry(f"{PKG}/sweep", macho(padding=root + b"/src/main.rs\0"), 0o755)
        self.assertEqual(self.gate(self.members(sweep=binary)), "embedded paths in sweep (root)")
        noted = entry(f"{PKG}/LICENSE", self.payload["LICENSE"], comment=root)
        self.assertEqual(self.gate(self.members(LICENSE=noted)),
                         "embedded paths in archive metadata (root)")
        tagged = entry(f"{PKG}/LICENSE", self.payload["LICENSE"],
                       extra=struct.pack("<HH", 0x5855, len(root)) + root)
        self.assertEqual(self.gate(self.members(LICENSE=tagged)),
                         "embedded paths in archive metadata (root)")
        named = self.members() + [entry(f"{PKG}/sweep-candidate-abc", b"x\n")]
        self.assertEqual(self.gate(named), "embedded paths in archive metadata (synthetic prefix)")
        self.assertEqual(self.gate(comment=b"note"), "archive structure")

    def test_resolved_and_private_aliases(self):
        self.root = Path("/private/tmp/synthetic-build-root")
        self.roots = {"root": self.root}
        text = entry(f"{PKG}/INSTALL.txt", b"/tmp/synthetic-build-root/lib\n")
        self.assertEqual(self.gate(self.members(INSTALL_txt=text)),
                         "embedded paths in INSTALL.txt (root)")

    def test_metadata_policy(self):
        unknown = entry(f"{PKG}/LICENSE", self.payload["LICENSE"],
                        extra=struct.pack("<HH", 0x000A, 4) + b"\0" * 4)
        self.assertEqual(self.gate(self.members(LICENSE=unknown)),
                         "extra field in central directory")
        crlf = entry(f"{PKG}/INSTALL.txt", b"Install.\r\n")
        self.assertEqual(self.gate(self.members(INSTALL_txt=crlf)), "text member (INSTALL.txt)")


class MachO(unittest.TestCase):
    def check(self, raw):
        try:
            archive.inspect_macho(raw)
        except Failure as error:
            return str(error)
        return None

    def test_expected_executable(self):
        found = archive.inspect_macho(macho())
        self.assertEqual(found["libraries"], LIBRARIES)
        self.assertEqual((found["deployment_target"], found["sdk"], found["linker"]),
                         ("11.0", "27.3", "1272.0"))

    def test_dispatch_backend_libraries_are_no_longer_allowed(self):
        for library in ("/usr/lib/libobjc.A.dylib",
                        "/System/Library/Frameworks/Foundation.framework/Versions/C/Foundation"):
            with self.subTest(library=library):
                self.assertEqual(self.check(macho(libraries=LIBRARIES + [library])),
                                 "unexpected runtime dependency")

    def test_core_foundation_capacity_link_is_exact(self):
        cf = "/System/Library/Frameworks/CoreFoundation.framework/Versions/A/CoreFoundation"
        libraries = LIBRARIES + [cf]
        self.assertEqual(archive.inspect_macho(macho(libraries=libraries))["libraries"],
                         sorted(libraries))
        for other in (cf.replace("Versions/A/", "Versions/B/"), cf.replace("/System", ""),
                      "@rpath/CoreFoundation", cf):
            with self.subTest(library=other):
                self.assertEqual(self.check(macho(libraries=libraries + [other])),
                                 "unexpected runtime dependency")

    def test_rejections(self):
        self.assertEqual(self.check(macho(libraries=LIBRARIES + ["/opt/homebrew/lib/libx.dylib"])),
                         "unexpected runtime dependency")
        self.assertEqual(self.check(macho(libraries=["@rpath/libx.dylib"])),
                         "unexpected runtime dependency")
        self.assertEqual(self.check(macho(libraries=LIBRARIES + LIBRARIES[:1])),
                         "unexpected runtime dependency")
        self.assertEqual(self.check(macho(rpath="@loader_path")), "runtime search path")
        self.assertEqual(self.check(macho(platform=2)), "build platform")
        self.assertEqual(self.check(macho(signed=False)), "code signature")
        self.assertEqual(self.check(macho(flags=0x85)), "position-independent executable")
        self.assertEqual(self.check(macho(cpu=0x01000007)), "arm64 Mach-O")
        self.assertEqual(self.check(macho(filetype=6)), "arm64 Mach-O")
        self.assertEqual(self.check(macho()[:48]), "Mach-O load commands")


class Tree(Fixture):
    def test_rejections_without_repair(self):
        top = self.stage / PKG
        (top / "._sweep").write_bytes(b"x")
        with self.assertRaisesRegex(Failure, "^extracted tree$"):
            archive.inspect_tree(self.stage, VERSION, MACOS)
        (top / "._sweep").unlink()
        os.chmod(top / "sweep", 0o700)
        with self.assertRaisesRegex(Failure, r"^extracted mode \(sweep\)$"):
            archive.inspect_tree(self.stage, VERSION, MACOS)
        self.assertEqual(stat.S_IMODE(os.lstat(top / "sweep").st_mode), 0o700)
        os.chmod(top / "sweep", 0o755)
        (top / "LICENSE").unlink()
        (top / "LICENSE").symlink_to("INSTALL.txt")
        with self.assertRaisesRegex(Failure, r"^extracted type \(LICENSE\)$"):
            archive.inspect_tree(self.stage, VERSION, MACOS)
        (top / "LICENSE").unlink()
        os.link(top / "INSTALL.txt", top / "LICENSE")
        with self.assertRaisesRegex(Failure, r"^extracted type \(LICENSE\)$"):
            archive.inspect_tree(self.stage, VERSION, MACOS)

    def test_payloads_match_staging(self):
        copy = self.temp / "copy"
        copy.mkdir()
        python_extract(self._zip(), copy)
        self.assertEqual(archive.inspect_tree(copy, VERSION, MACOS, self.approved, self.stage),
                         self.approved)
        (copy / PKG / "INSTALL.txt").write_bytes(b"Changed.\n")
        with self.assertRaisesRegex(Failure, r"^payload bytes \(INSTALL.txt\)$"):
            archive.inspect_tree(copy, VERSION, MACOS, self.approved, self.stage)
        with self.assertRaisesRegex(Failure, "^payload digest$"):
            archive.inspect_tree(copy, VERSION, MACOS, self.approved)
        with self.assertRaisesRegex(Failure, "^extracted tree$"):
            archive.inspect_tree(self.temp, VERSION, MACOS)

    def _zip(self):
        write_zip(self.zip, self.members())
        return self.zip


INVENTORY = """
packages = [
  { name = "alpha", version = "1.0.0", license = "MIT OR Apache-2.0", role = "linked", files = ["LICENSE-APACHE", "LICENSE-MIT"] },
  { name = "beta", version = "2.0.0", license = "MIT", role = "build-time", files = ["LICENSE"] },
  { name = "gamma", version = "0.1.0", license = "MIT", role = "linked", files = [], unresolved = "family" },
]

[rust-std]
toolchain = "1.2.3"
notice = "share/doc/rust/COPYRIGHT-library.html"

[obligations.family]
summary = "No license file is published."
source = "https://example.invalid/LICENSE"
fallback = "MIT"
"""


class Notices(unittest.TestCase):
    def setUp(self):
        self.inventory = archive.load_inventory(INVENTORY)
        self.graph = {("alpha", "1.0.0"), ("beta", "2.0.0"), ("gamma", "0.1.0")}
        self.linked = {("alpha", "1.0.0"), ("gamma", "0.1.0")}
        apache = b"Apache License\r\nVersion 2.0\r\n"
        self.details = {
            ("alpha", "1.0.0"): {"license": "MIT OR Apache-2.0",
                                 "files": ["LICENSE-APACHE", "LICENSE-MIT"],
                                 "texts": {"LICENSE-APACHE": apache,
                                           "LICENSE-MIT": b"MIT\nCopyright alpha\n"}},
            ("beta", "2.0.0"): {"license": "MIT", "files": ["LICENSE"],
                                "texts": {"LICENSE": b"Apache License\nVersion 2.0\n"}},
            ("gamma", "0.1.0"): {"license": "MIT", "files": [], "texts": {},
                                 "authors": ["Synthetic Author"]},
        }

    def coverage(self, **change):
        graph = change.get("graph", self.graph)
        try:
            return archive.check_coverage(self.inventory, graph, change.get("linked", self.linked),
                                          change.get("details", self.details),
                                          change.get("pin", "1.2.3"))
        except Failure as error:
            return str(error)

    def test_coverage_and_blockers(self):
        self.assertEqual(self.coverage(), [("gamma 0.1.0", "family")])

    def test_removing_the_only_unresolved_crate(self):
        gone = ("gamma", "0.1.0")
        self.graph.remove(gone)
        self.linked.remove(gone)
        del self.details[gone]
        self.assertEqual(self.coverage(), "notice coverage (stale gamma 0.1.0)")
        clean = "\n".join(line for line in INVENTORY.split("[obligations.family]")[0].splitlines()
                          if 'name = "gamma"' not in line)
        self.inventory = archive.load_inventory(clean)
        self.assertEqual(self.coverage(), [])
        self.assertEqual(self.inventory["obligations"], {})
        digest = "ab" * 32
        text = archive.render_notices(VERSION, MACOS, self.inventory, self.details,
                                      "Rust std\n", {}, digest)
        reversed_entries = dict(reversed(self.inventory["packages"].items()))
        self.assertEqual(text, archive.render_notices(
            VERSION, MACOS, dict(self.inventory, packages=reversed_entries), self.details,
            "Rust std\n", {}, digest))
        self.assertIn("Open obligations\n----------------\n\nNone.\n\nRust crates", text)
        self.assertIn(digest, text)
        self.assertNotIn("gamma", text)
        self.assertIn("alpha 1.0.0 (linked)", text)
        self.assertIn("beta 2.0.0 (build-time)", text)
        self.assertTrue(text.endswith("Rust std\n"))

    def test_release_requires_an_empty_obligations_section(self):
        def render(inventory):
            return archive.render_notices(
                VERSION, MACOS, inventory, self.details, "Rust std\n",
                {"MIT": "MIT License\n"}, "ab" * 32)

        with self.assertRaisesRegex(Failure, "^open notice obligations$"):
            archive.require_no_open_obligations(render(self.inventory))
        clean = archive.load_inventory("\n".join(
            line for line in INVENTORY.split("[obligations.family]")[0].splitlines()
            if 'name = "gamma"' not in line))
        text = render(clean)
        archive.require_no_open_obligations(text)
        for case, changed in (
            ("missing section", text.replace("Open obligations\n", "Obligations\n", 1)),
            ("missing crates", text.replace("\nRust crates\n", "\nCrates\n", 1)),
            ("extra line", text.replace("None.\n", "None.\nPending review.\n", 1)),
            ("repeated section", text.replace(
                "\nRust crates\n", "\nOpen obligations\n----------------\n\nNone.\n"
                "\nRust crates\n", 1)),
        ):
            with self.subTest(case=case), self.assertRaisesRegex(
                    Failure, "^open notice obligations$"):
                archive.require_no_open_obligations(changed)

    def test_dependency_changes_require_review(self):
        self.assertEqual(self.coverage(graph=self.graph | {("delta", "3.0.0")}),
                         "notice coverage (missing delta 3.0.0)")
        bumped = self.graph - {("beta", "2.0.0")} | {("beta", "2.0.1")}
        self.assertEqual(self.coverage(graph=bumped),
                         "notice coverage (missing beta 2.0.1; stale beta 2.0.0)")
        self.assertEqual(self.coverage(linked=self.linked | {("beta", "2.0.0")}),
                         "notice role (beta 2.0.0)")
        changed = dict(self.details)
        changed[("alpha", "1.0.0")] = dict(changed[("alpha", "1.0.0")], license="MIT")
        self.assertEqual(self.coverage(details=changed), "notice license (alpha 1.0.0)")
        changed[("alpha", "1.0.0")] = dict(self.details[("alpha", "1.0.0")],
                                           files=["LICENSE-APACHE", "LICENSE-MIT", "NOTICE"])
        self.assertEqual(self.coverage(details=changed), "notice files (alpha 1.0.0)")
        changed[("alpha", "1.0.0")] = dict(self.details[("alpha", "1.0.0")],
                                           files=["LICENSE-MIT"])
        self.assertEqual(self.coverage(details=changed), "notice files (alpha 1.0.0)")
        self.assertEqual(self.coverage(pin="1.2.4"), "notice toolchain")

    def test_inventory_schema(self):
        for broken in (INVENTORY.replace('unresolved = "family"', 'unresolved = "other"'),
                       INVENTORY.replace('files = [], unresolved = "family"', "files = []"),
                       INVENTORY.replace('role = "linked"', 'role = "bundled"', 1),
                       INVENTORY.replace('toolchain = "1.2.3"', ""),
                       *(INVENTORY.replace('files = ["LICENSE"]', 'files = ["LICENSE"], targets = '
                                           + targets)
                         for targets in ("[]", '"aarch64-apple-darwin"', '["sparc"]',
                                         '["aarch64-apple-darwin", "aarch64-apple-darwin"]'))):
            with self.assertRaisesRegex(Failure, "^notice inventory$"):
                archive.load_inventory(broken)

    def test_an_entry_can_belong_to_some_packages_only(self):
        limited = archive.load_inventory(INVENTORY.replace(
            'files = ["LICENSE"]',
            f'files = ["LICENSE"], targets = ["{LINUX_ARM64.triple}", "{LINUX_X86_64.triple}"]'))
        beta = ("beta", "2.0.0")
        for target in TARGETS:
            with self.subTest(target=target.triple):
                self.inventory = archive.for_target(limited, target)
                self.assertEqual(beta in self.inventory["packages"], target != MACOS)
                expected = "notice coverage (missing beta 2.0.0)" if target == MACOS else [
                    ("gamma 0.1.0", "family")]
                self.assertEqual(self.coverage(), expected)
        # A package without the entry must not have the crate, and the reverse.
        self.inventory = archive.for_target(limited, MACOS)
        self.assertEqual(self.coverage(graph=self.graph - {beta}), [("gamma 0.1.0", "family")])

    def test_notices_name_their_own_package(self):
        for target in TARGETS:
            startup, other = (None, "x") if target == MACOS else ("Startup terms\n", None)

            def render(startup):
                return archive.render_notices(
                    VERSION, target, self.inventory, self.details, "Rust std\n",
                    {"MIT": "MIT License\n"}, "ab" * 32, startup)

            with self.subTest(target=target.triple):
                text = render(startup)
                with self.assertRaisesRegex(Failure, "^startup notice$"):
                    render(other)
                self.assertEqual(text.endswith("\nGNU C Library startup code\n"
                                               "--------------------------\n\nStartup terms\n"),
                                 target != MACOS)
                self.assertIn(f"Sweep {VERSION} for {target.title} ({target.triple})\n", text)
                flat = " ".join(text.split())
                self.assertEqual("macOS system libraries" in flat, target == MACOS)
                self.assertEqual("GNU C library" in flat, target != MACOS)

    def test_rendering_is_deterministic_and_deduplicated(self):
        render = lambda: archive.render_notices(  # noqa: E731
            "0.0.1", MACOS, self.inventory, self.details, "Rust std notice\n",
            {"MIT": "MIT License\nCopyright (c) <year> <copyright holders>\n"}, "ab" * 32)
        text = render()
        self.assertEqual(text, render())
        archive.check_text(text.encode(), "notices")
        self.assertEqual(text.count("Apache License\nVersion 2.0"), 1)
        self.assertIn("LICENSE-APACHE [T1]", text)
        self.assertIn("[T1] alpha 1.0.0 LICENSE-APACHE; beta 2.0.0 LICENSE", text)
        self.assertIn("[family] gamma 0.1.0", text)
        self.assertIn("Authors: Synthetic Author", text)
        self.assertIn("Open obligation [family]", text)
        self.assertTrue(text.endswith("Rust std notice\n"))
        self.assertLess(text.index("\nOpen obligations\n"), text.index("\nRust crates\n"))

    def test_parse_tree(self):
        text = ("sweep-disk v0.1.0 (/somewhere/sweep)\nalpha v1.0.0\nbeta v2.0.0 (proc-macro)\n"
                "alpha v1.0.0 (*)\nbeta v2.0.0 (proc-macro) (*)\n\n")
        self.assertEqual(archive.parse_tree(text), {("alpha", "1.0.0"), ("beta", "2.0.0")})
        for bad in ("alpha v1.0.0\n", "other v0.1.0 (/x)\n", "alpha 1.0.0\n",
                    "sweep-disk v0.1.0 (/x)\nalpha v1.0.0 (git+https://x)\n"):
            with self.assertRaisesRegex(Failure, "^dependency graph$"):
                archive.parse_tree(bad)

    def test_html_notice_text(self):
        html = (b"<html><head><title>T</title><style>p{}</style></head><body>"
                b"<h1>Notices</h1>\n<p>  Two\n  words &amp; more </p>"
                b"<pre>  keep\n    indent</pre></body></html>")
        self.assertEqual(archive.html_text(html), "Notices\n\nTwo words & more\n\n  keep\n    indent\n")

    def test_depinfo_paths(self):
        rule = r"/t/a\ b/sweep: /s/main.rs /s/with\ space.rs  /s/x\\y.rs" + "\n/other: x\n"
        self.assertEqual(archive.depinfo_paths(rule), ["/s/main.rs", "/s/with space.rs", r"/s/x\y.rs"])
        with self.assertRaisesRegex(Failure, "^dependency info$"):
            archive.depinfo_paths("")


class Repository(unittest.TestCase):
    """The committed packaging inputs agree with the lockfile and the pin."""

    def test_inventory_matches_lockfile_and_toolchain(self):
        inventory = archive.load_inventory((ROOT / "packaging/third-party.toml").read_text())
        manifest = tomllib.loads((ROOT / "Cargo.toml").read_text())["package"]["version"]
        archive.check_lockfile(inventory, (ROOT / "Cargo.lock").read_text(), manifest)
        wrong = (ROOT / "Cargo.lock").read_text().replace('name = "sweep-disk"', 'name = "other"')
        with self.assertRaisesRegex(Failure, "^lockfile workspace version$"):
            archive.check_lockfile(inventory, wrong, manifest)
        pin = tomllib.loads((ROOT / "rust-toolchain.toml").read_text())["toolchain"]["channel"]
        self.assertEqual(inventory["std"]["toolchain"], pin)
        with self.assertRaisesRegex(Failure, "^lockfile workspace version$"):
            archive.check_lockfile(inventory, (ROOT / "Cargo.lock").read_text(), "0.0.0-x")
        stale = dict(inventory, packages=dict(inventory["packages"]))
        stale["packages"][("alpha", "0.0.0")] = {}
        with self.assertRaisesRegex(Failure, r"^notice coverage \(not in Cargo.lock alpha 0.0.0\)$"):
            archive.check_lockfile(stale, (ROOT / "Cargo.lock").read_text(), manifest)

    def test_startup_notice_has_the_complete_license(self):
        """The LGPL text is glibc's own COPYING.LIB, which nobody may change."""
        license_text = (ROOT / "packaging/LGPL-2.1.txt").read_bytes()
        self.assertEqual(archive.sha256(license_text),
                         "dc626520dcd53a22f727af3ee42c770e56c97a64fe3adb063799d8ab032fe551")
        notice = (ROOT / "packaging/glibc-startup.txt").read_bytes()
        archive.check_text(notice, "startup notice")
        for phrase in (b"2.1 or later", b"unlimited\n   permission to link", b"glibc-2.35",
                       b"sysdeps/aarch64/start.S", b"csu/init.c"):
            self.assertIn(phrase, notice)

    def guide(self, target, change=lambda template: template):
        template = (ROOT / archive.guide_template(target)).read_text()
        return archive.render_guide(change(template), VERSION, target, REVISION)

    def test_packaged_guides_show_every_tested_step(self):
        for target in TARGETS:
            name = archive.archive_name(VERSION, target)
            profile = ".zprofile" if target == MACOS else ".profile"
            with self.subTest(target=target.triple):
                guide = self.guide(target)
                steps = archive.guide_steps(guide, VERSION, target)
                self.assertEqual(set(steps), set(archive.STEPS))
                self.assertEqual(steps["uninstall"], 'rm "$HOME/.local/bin/sweep"')
                uninstall = guide.split("\nUninstall\n")[1].split("\nPrivacy\n")[0]
                self.assertEqual([line.strip() for line in uninstall.splitlines()
                                  if line.startswith("    ")], [steps["uninstall"]])
                self.assertEqual(steps["profile"], r'''printf '\n%s\n' 'export PATH="$HOME/'''
                                 r'''.local/bin:$PATH"' >> "$HOME/''' + profile + '"')
                self.assertIn(f"    {name}: OK\n", guide)
                self.assertLess(guide.index(textwrap.indent(steps["verify"], "    ")),
                                guide.index(steps["extract"]))
                flat = " ".join(guide.split())
                for phrase in ("bypasses the Trash", "no backup, rollback or undo",
                               "cargo uninstall sweep-disk", "which -a sweep", "sudo", "only read",
                               "before you extract", f"Built from commit {REVISION}",
                               f"git checkout --detach {REVISION}",
                               "cargo install --locked --path .", "cannot show who published",
                               "checks only the row for this", target.title):
                    self.assertIn(phrase, flat, phrase)
                for phrase in WEAKENING:
                    self.assertNotIn(phrase, guide, phrase)
                for other in TARGETS:
                    if other != target:
                        self.assertNotIn(other.triple, guide)

    def test_guides_state_their_own_platform_requirements(self):
        macos, *others = map(self.guide, TARGETS)
        for phrase in ("quarantine", "Developer ID", "notarized", "Gatekeeper"):
            self.assertIn(phrase, macos)
        for target, guide in zip(TARGETS[1:], others, strict=True):
            flat = " ".join(guide.split())
            for phrase in ("glibc 2.35 or later", "version 5.8 or later", "without glibc cannot run",
                           "no publisher signature", f'"uname -m" prints {target.machine} ', "ext4"):
                with self.subTest(target=target.triple, phrase=phrase):
                    self.assertIn(phrase, flat)
            self.assertNotIn("Gatekeeper", guide)

    def test_guides_are_complete_and_name_one_revision(self):
        for target in TARGETS:
            with self.subTest(target=target.triple):
                broken = self.guide(target, lambda t: t.replace(
                    "already exists; see Upgrade", "exists", 1))
                with self.assertRaisesRegex(Failure, r"^guide step \(install\)$"):
                    archive.guide_steps(broken, VERSION, target)
                with self.assertRaisesRegex(Failure, "^guide template$"):
                    self.guide(target, lambda t: t + "@OTHER@\n")
                template = (ROOT / archive.guide_template(target)).read_text()
                for revision in ("main", REVISION[:12], REVISION.upper(), REVISION + "\n"):
                    with self.subTest(revision=revision), self.assertRaisesRegex(
                            Failure, "^guide revision$"):
                        archive.render_guide(template, VERSION, target, revision)

    def test_user_docs_show_the_rehearsed_commands(self):
        readme = (ROOT / "README.md").read_text()
        cli = (ROOT / "docs/cli.md").read_text()
        for name, doc in (("README", readme), ("cli", cli)):
            for step in ("copies", "uninstall"):
                with self.subTest(doc=name, step=step):
                    self.assertIn(archive.STEPS[step], doc)
        for target in (MACOS, LINUX_X86_64):
            verify, extract = (archive.fill(archive.STEPS[step], "VERSION", target) + "\n"
                               for step in ("verify", "extract"))
            with self.subTest(target=target.triple):
                self.assertLess(readme.index(verify), readme.index(extract))
        flat = " ".join(readme.split())
        for name in archive.asset_names("VERSION"):
            self.assertIn(f"`{name}`", flat)
        for phrase in ("Source code", "Gatekeeper", "Developer ID", "before", "glibc 2.35",
                       "cargo install --locked --path .", "git checkout --detach",
                       "cannot show who published", "which -a sweep"):
            with self.subTest(phrase=phrase):
                self.assertIn(phrase, flat)

    def test_source_fallback_stops_at_first_failure(self):
        docs = {"README": ((ROOT / "README.md").read_text(), "COMMIT"),
                **{target.triple: (self.guide(target), REVISION) for target in TARGETS}}
        for name, (doc, revision) in docs.items():
            with self.subTest(doc=name):
                commands = [
                    "git clone https://github.com/ziflex/sweep.git sweep-source",
                    "cd sweep-source",
                    f"git checkout --detach {revision}",
                    "rustup toolchain install",
                    "cargo install --locked --path .",
                ]
                self.assertIn(" &&\n".join(commands) + "\n",
                              "\n".join(line.lstrip() for line in doc.splitlines()))

    def test_primary_source_install_stops_at_first_failure(self):
        readme = (ROOT / "README.md").read_text()
        install = readme.split("## Install from source\n", 1)[1].split("\n## ", 1)[0]
        self.assertIn("rustup toolchain install &&\ncargo install --locked --path . &&\n"
                      "sweep version\n", install)

    def test_user_docs_never_advise_weakening_security(self):
        for name in ("README.md", "docs/cli.md"):
            doc = (ROOT / name).read_text()
            for phrase in WEAKENING:
                with self.subTest(doc=name, phrase=phrase):
                    self.assertNotIn(phrase, doc)


class Checksums(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.temp = Path(temp.name)
        self.sums = self.temp / SUMS
        self.names = archive.archive_names(VERSION)
        self.digests = {}
        for name in self.names:
            (self.temp / name).write_bytes(name.encode())
            self.digests[name] = archive.sha256(name.encode())
        self.text = archive.sums_text(self.digests)

    def reject(self, text, category):
        self.sums.write_text(text)
        with self.assertRaises(Failure) as caught:
            archive.read_sums(self.sums, VERSION)
        self.assertEqual(str(caught.exception), category)

    def test_one_ordered_row_per_archive(self):
        self.assertEqual(self.names, sorted(self.names))
        self.assertEqual(archive.asset_names(VERSION), [
            "sweep-9.8.7-aarch64-apple-darwin.zip",
            "sweep-9.8.7-aarch64-unknown-linux-gnu.tar.gz",
            "sweep-9.8.7-x86_64-unknown-linux-gnu.tar.gz", "SHA256SUMS"])
        # The order of the inputs does not matter.
        self.assertEqual(archive.sums_text(dict(reversed(self.digests.items()))), self.text)
        self.assertEqual(self.text, "".join(f"{self.digests[name]}  {name}\n"
                                            for name in self.names))
        self.sums.write_text(self.text)
        self.assertEqual(archive.read_sums(self.sums, VERSION), self.digests)
        for name in self.names:
            self.assertEqual(archive.check_sums(self.sums, self.temp / name, VERSION),
                             self.digests[name])
        (self.temp / "other.zip").write_bytes(b"other")
        with self.assertRaisesRegex(Failure, "^checksum name$"):
            archive.check_sums(self.sums, self.temp / "other.zip", VERSION)

    def test_incomplete_or_ambiguous_files(self):
        rows = self.text.splitlines(keepends=True)
        for case, changed in {
            "missing": rows[1:],
            "duplicate": rows + rows[:1],
            "swapped order": [rows[1], rows[0], rows[2]],
            "extra": rows + [rows[0].replace(VERSION, "9.8.8")],
            "another version": [row.replace(VERSION, "9.8.8") for row in rows],
            "empty": [],
        }.items():
            with self.subTest(case=case):
                self.reject("".join(changed), "checksum names")
        for case, changed in {
            "binary marker": self.text.replace("  ", " *", 1),
            "upper case": self.text.replace(rows[0][:64], rows[0][:64].upper()),
            "short digest": self.text[1:],
            "blank line": self.text + "\n",
            "no final newline": self.text[:-1],
            "carriage return": self.text.replace("\n", "\r\n"),
            "path": self.text.replace("  sweep", "  ./sweep", 1),
        }.items():
            with self.subTest(case=case):
                self.reject(changed, "checksum format")
        self.reject("\u00e9" + self.text, "checksum file")
        self.reject(self.text * 30, "checksum file")


class Records(Fixture):
    def setUp(self):
        super().setUp()
        self.data = archive.record_bytes(MACOS, VERSION, REVISION, self.zip.name, b"zip bytes",
                                         self.approved, {"Tested": "synthetic"})

    def test_round_trip(self):
        record = archive.read_record(self.data)
        self.assertEqual((record["target"], record["version"], record["revision"]),
                         (MACOS.triple, VERSION, REVISION))
        self.assertEqual(record["archive"], {"name": self.zip.name, "size": 9,
                                             "sha256": archive.sha256(b"zip bytes")})
        self.assertEqual({name: (entry["size"], entry["sha256"])
                          for name, entry in record["members"].items()}, self.approved)
        self.assertEqual(record["evidence"], {"Tested": "synthetic"})

    def test_malformed_records(self):
        text = self.data.decode()
        for case, changed in {
            "not JSON": text[:-3], "list": "[]", "schema": text.replace('"schema": 1', '"schema": 2'),
            "extra key": text.replace('"schema": 1', '"schema": 1, "other": 1'),
            "missing key": text.replace('"revision"', '"commit"'),
            "missing member": text.replace('"LICENSE"', '"OTHER"'),
            "size": text.replace('"size": 9', '"size": "9"'),
            "digest": text.replace(archive.sha256(b"zip bytes"), "ab"),
            "evidence": text.replace('{\n    "Tested": "synthetic"\n  }', '"synthetic"'),
        }.items():
            self.assertNotEqual(changed, text, case)
            with self.subTest(case=case), self.assertRaisesRegex(
                    Failure, "^qualification record$"):
                archive.read_record(changed.encode())

    def test_package_revision(self):
        guide = f"Sweep\n\nBuilt from commit {REVISION}.\n".encode()
        clean = (archive.OPEN_SECTION + "None.\n" + archive.CRATES_SECTION).encode()
        members = {"INSTALL.txt": guide, "THIRD-PARTY-NOTICES.txt": clean}
        self.assertEqual(archive.package_revision(members), REVISION)
        for case, change, category in (
            ("no revision", {"INSTALL.txt": b"Sweep\n"}, "package revision"),
            ("two revisions", {"INSTALL.txt": guide * 2}, "package revision"),
            ("open obligation", {"THIRD-PARTY-NOTICES.txt": clean.replace(b"None.", b"[x] y")},
             "open notice obligations"),
        ):
            with self.subTest(case=case), self.assertRaisesRegex(Failure, f"^{category}$"):
                archive.package_revision({**members, **change})


class Graph(unittest.TestCase):
    def test_colour_is_rejected_and_never_requested(self):
        coloured = "sweep-disk v9.8.7 (/checkout)\nitoa v1.0.0 \x1b[33m(*)\x1b[39m\n"
        with self.assertRaises(Failure) as caught:
            archive.parse_tree(coloured)
        self.assertEqual(str(caught.exception), "dependency graph")

        import release_candidate
        seen = []

        def fake_run(category, *args, cwd=None, env=None, data=None):
            seen.append(env.get("CARGO_TERM_COLOR"))
            if "metadata" in args:
                return b'{"packages": []}'
            return b"sweep-disk v9.8.7 (/checkout)\nitoa v1.0.0\nitoa v1.0.0 (*)\n"

        with patch.object(release_candidate, "run", fake_run):
            graph, linked, details, dirs = release_candidate.dependency_graph(
                ["cargo"], ROOT, {"CARGO_TERM_COLOR": "always"}, MACOS)
        self.assertEqual(seen, ["never"] * 3)
        self.assertEqual(graph, {("itoa", "1.0.0")})
        self.assertEqual(linked, graph)
        self.assertEqual((details, dirs), ({}, {}))


if __name__ == "__main__":
    unittest.main()
