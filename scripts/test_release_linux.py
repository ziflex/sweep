#!/usr/bin/env python3
"""Portable controls for the Linux tar.gz and ELF checks. Synthetic inputs only.

No test runs a process, and no fixture executable is ever executed: the ELF
fixtures are headers and dynamic sections without code.
"""

import gzip
import io
import os
from pathlib import Path
import struct
import subprocess
import tarfile
import tempfile
import unittest
from unittest.mock import patch
import zlib

import release_archive as archive
from release_archive import LINUX_ARM64, LINUX_X86_64, MACOS, SUMS, Failure
import release_linux as linux
from test_release_archive import macho, sums_with

VERSION = "9.8.7"
MTIME = 1_700_000_000
TARGET = LINUX_X86_64
PKG = archive.package_name(VERSION, TARGET)
NEEDED = ("libgcc_s.so.1", "libm.so.6", "libc.so.6")
VERSIONS = {"libgcc_s.so.1": ["GCC_3.0", "GCC_4.2.0"], "libm.so.6": ["GLIBC_2.29"],
            "libc.so.6": ["GLIBC_2.2.5", "GLIBC_2.34"]}
BASE = 0x1000


def elf(target=TARGET, *, needed=NEEDED, versions=VERSIONS, interpreter=None, extra=(),
        flags=None, flags_1=linux.DF_1_PIE, stack=6, kind=3, machine=None, abi=0, load=5,
        drop=(), padding=b""):
    """A dynamic executable's headers and tables, mapped by one segment."""
    machine = linux.MACHINES[target].number if machine is None else machine
    interpreter = linux.MACHINES[target].interpreter if interpreter is None else interpreter
    strings = bytearray(b"\0")

    def string(text):
        offset = len(strings)
        strings.extend(text.encode() + b"\0")
        return offset

    names = [string(name) for name in needed]
    entries = []
    for library, found in versions.items():
        entries.append((string(library), [string(name) for name in found]))
    table = b""
    for index, (library, found) in enumerate(entries):
        size = 16 + 16 * len(found)
        table += struct.pack("<HHIII", 1, len(found), library, 16,
                             size if index + 1 < len(entries) else 0)
        for at, name in enumerate(found):
            table += struct.pack("<IHHII", 0, 0, 0, name, 16 if at + 1 < len(found) else 0)

    segments = 5
    start = 64 + 56 * segments
    loader = interpreter.encode() + b"\0"
    loader_at = start
    strings_at = loader_at + len(loader)
    table_at = strings_at + len(strings)
    dynamic_at = table_at + len(table)
    dynamic = [(linux.DT_NEEDED, name) for name in names]
    dynamic += [(linux.DT_STRTAB, BASE + strings_at), (linux.DT_STRSZ, len(strings)),
                (linux.DT_VERNEED, BASE + table_at), (linux.DT_VERNEEDNUM, len(entries))]
    if flags is not None:
        dynamic.append((linux.DT_FLAGS, flags))
    if flags_1 is not None:
        dynamic.append((linux.DT_FLAGS_1, flags_1))
    dynamic = [*dynamic, *extra, (0, 0)]
    section = b"".join(struct.pack("<QQ", *entry) for entry in dynamic)
    end = dynamic_at + len(section)

    def segment(kind, flags, start, size):
        return struct.pack("<IIQQQQQQ", kind, flags, start, BASE + start, BASE + start, size, size, 8)

    headers = {
        "load": segment(linux.PT_LOAD, load, 0, end),
        "interp": segment(linux.PT_INTERP, 4, loader_at, len(loader)),
        "dynamic": segment(linux.PT_DYNAMIC, 6, dynamic_at, len(section)),
        "stack": segment(linux.PT_GNU_STACK, stack, 0, 0),
        "relro": segment(linux.PT_GNU_RELRO, 4, dynamic_at, len(section)),
    }
    # A dropped header becomes a PT_NULL entry, so nothing else moves.
    table_of_segments = b"".join(bytes(56) if name in drop else header
                                 for name, header in headers.items())
    ident = b"\x7fELF\x02\x01\x01" + bytes([abi]) + bytes(8)
    header = ident + struct.pack("<HHIQQQIHHHHHH", kind, machine, 1, 0, 64, 0, 0, 64, 56,
                                 segments, 0, 0, 0)
    return header + table_of_segments + loader + bytes(strings) + table + section + padding


class Elf(unittest.TestCase):
    def check(self, raw, target=TARGET):
        try:
            linux.inspect_elf(raw, target)
        except Failure as error:
            return str(error)
        return None

    def test_expected_executables(self):
        for target, label in ((LINUX_X86_64, "x86-64"), (LINUX_ARM64, "arm64")):
            with self.subTest(target=target.triple):
                self.assertEqual(linux.inspect_elf(elf(target), target), {
                    "architecture": label,
                    "interpreter": linux.MACHINES[target].interpreter,
                    "libraries": sorted(NEEDED),
                    "versions": {"libc.so.6": ["GLIBC_2.2.5", "GLIBC_2.34"],
                                 "libgcc_s.so.1": ["GCC_3.0", "GCC_4.2.0"],
                                 "libm.so.6": ["GLIBC_2.29"]},
                    "glibc": "2.34"})
        # The loader itself can appear as a library.
        loader = {**VERSIONS, "ld-linux-aarch64.so.1": ["GLIBC_2.17"]}
        self.assertIsNone(self.check(elf(LINUX_ARM64, needed=tuple(loader), versions=loader),
                                     LINUX_ARM64))

    def test_each_target_accepts_only_its_own_machine(self):
        self.assertEqual(self.check(elf(LINUX_ARM64)), "linux/x86_64 ELF")
        self.assertEqual(self.check(elf(), LINUX_ARM64), "linux/aarch64 ELF")
        self.assertEqual(self.check(elf(machine=183)), "linux/x86_64 ELF")
        self.assertEqual(self.check(macho()), "linux/x86_64 ELF")
        self.assertEqual(self.check(elf(kind=2)), "linux/x86_64 ELF")
        self.assertEqual(self.check(elf()[:60]), "linux/x86_64 ELF")
        self.assertEqual(self.check(elf(abi=9)), "ELF ABI")
        # The right machine with the other one's loader, or with musl's.
        for loader in ("/lib/ld-linux-aarch64.so.1", "/lib/ld-musl-x86_64.so.1",
                       "/opt/lib/ld-linux-x86-64.so.2"):
            with self.subTest(loader=loader):
                self.assertEqual(self.check(elf(interpreter=loader)), "dynamic loader")
        self.assertEqual(self.check(elf(drop={"interp"})), "dynamic loader")

    def test_symbol_versions_stay_within_the_baseline(self):
        def needs(*names, library="libc.so.6"):
            return self.check(elf(versions={**VERSIONS, library: list(names)}))

        self.assertIsNone(needs("GLIBC_2.35"))
        self.assertEqual(needs("GLIBC_2.2.5", "GLIBC_2.36"), "needs glibc 2.36")
        # Numeric, not textual order.
        self.assertIsNone(needs("GLIBC_2.9"))
        self.assertEqual(needs("GLIBC_2.100"), "needs glibc 2.100")
        self.assertEqual(needs("GLIBC_2.38", library="libm.so.6"), "needs glibc 2.38")
        self.assertEqual(needs("GCC_4.3.0", library="libgcc_s.so.1"), "unexpected symbol version")
        for name in ("GLIBC_PRIVATE", "GLIBC_ABI_DT_RELR", "GLIBC_2", "CXXABI_1.3", "GCC_3.0"):
            with self.subTest(name=name):
                self.assertEqual(needs("GLIBC_2.34", name), "unexpected symbol version")
        self.assertEqual(self.check(elf(versions={"libgcc_s.so.1": ["GCC_3.0"]})), "needs glibc 0")

    def test_dependencies_and_search_paths(self):
        for library in ("libssl.so.3", "libstdc++.so.6", "/usr/lib/libc.so.6", "libc.so.6",
                        "ld-linux-aarch64.so.1"):
            with self.subTest(library=library):
                self.assertEqual(self.check(elf(needed=(*NEEDED, library))),
                                 "unexpected runtime dependency")
        self.assertEqual(self.check(elf(needed=NEEDED[:2])), "unexpected runtime dependency")
        self.assertEqual(self.check(elf(needed=("libc.so.6",))), "ELF version requirements")
        for tag in (linux.DT_RPATH, linux.DT_RUNPATH):
            self.assertEqual(self.check(elf(extra=[(tag, 1)])), "runtime search path")
        self.assertEqual(self.check(elf(flags=linux.DF_ORIGIN)), "runtime search path")
        self.assertEqual(self.check(elf(flags_1=linux.DF_1_PIE | linux.DF_1_ORIGIN)),
                         "runtime search path")
        for tag in (linux.DT_CONFIG, linux.DT_AUDIT, linux.DT_DEPAUDIT, linux.DT_FILTER,
                    linux.DT_AUXILIARY):
            self.assertEqual(self.check(elf(extra=[(tag, 1)])), "unexpected dynamic entry")

    def test_hardening(self):
        self.assertEqual(self.check(elf(stack=7)), "executable stack")
        self.assertEqual(self.check(elf(drop={"stack"})), "executable stack")
        self.assertEqual(self.check(elf(drop={"relro"})), "read-only relocations")
        self.assertEqual(self.check(elf(load=7)), "writable code")
        self.assertEqual(self.check(elf(extra=[(linux.DT_TEXTREL, 0)])), "text relocations")
        self.assertEqual(self.check(elf(flags=linux.DF_TEXTREL)), "text relocations")
        self.assertEqual(self.check(elf(flags_1=None)), "position-independent executable")
        self.assertEqual(self.check(elf(flags_1=1)), "position-independent executable")

    def test_malformed_tables(self):
        raw = elf()
        self.assertEqual(self.check(raw[:100]), "ELF program headers")
        self.assertEqual(self.check(elf(drop={"dynamic"})), "ELF dynamic section")
        self.assertEqual(self.check(elf(drop={"load"})), "ELF dynamic section")
        self.assertEqual(self.check(elf(extra=[(linux.DT_STRTAB, BASE)])), "ELF dynamic section")
        self.assertEqual(self.check(elf(extra=[(linux.DT_NEEDED, 1 << 40)])), "ELF strings")
        self.assertEqual(self.check(elf(versions={})), "ELF version requirements")
        # No truncation reaches anything but a fixed category.
        for length in range(64, len(raw)):
            self.assertIsNotNone(self.check(raw[:length]), length)


def header(name, data=b"", mode=0o644, kind=tarfile.REGTYPE, **fields):
    info = tarfile.TarInfo(name)
    info.size, info.mode, info.type, info.mtime = len(data), mode, kind, MTIME
    for field, value in fields.items():
        setattr(info, field, value)
    return info.tobuf(tarfile.USTAR_FORMAT) + data + bytes(-len(data) % linux.BLOCK)


def finish(blocks):
    size = len(blocks) + 2 * linux.BLOCK
    return blocks + bytes(size - len(blocks) + -size % linux.RECORD_SIZE)


def compressed(plain):
    # As gzip would write it, without a file name or time.
    return gzip.compress(plain, mtime=0)


class Gate(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.temp = Path(temp.name)
        self.root = self.temp / "synthetic-build-root"
        self.stage = self.temp / "stage"
        self.top = self.stage / PKG
        self.top.mkdir(parents=True)
        self.payload = {
            "sweep": elf(),
            "LICENSE": b"MIT License\n\nCopyright (c) synthetic\n",
            "INSTALL.txt": b"Install the synthetic package.\n",
            "THIRD-PARTY-NOTICES.txt": b"Third-party notices\n",
        }
        for name, data in self.payload.items():
            (self.top / name).write_bytes(data)
            os.chmod(self.top / name, archive.MODES[name])
        os.chmod(self.top, archive.DIRECTORY_MODE)
        self.approved = archive.inspect_tree(self.stage, VERSION, TARGET)
        (self.temp / "out").mkdir()
        self.path = self.temp / "out" / archive.archive_name(VERSION, TARGET)
        self.sums = self.path.with_name(SUMS)
        self.dest = self.temp / "extract"
        self.dest.mkdir()
        self.calls = []
        for name in ("run", "Popen", "call", "check_call", "check_output"):
            self.enterContext(patch.object(subprocess, name,
                                           side_effect=AssertionError("no process")))

    def blocks(self, **replace):
        found = {"": header(PKG, mode=0o755, kind=tarfile.DIRTYPE)}
        for name in archive.MODES:
            found[name] = header(f"{PKG}/{name}", self.payload[name], archive.MODES[name])
        found.update({name.replace("_", "."): value for name, value in replace.items()})
        return found

    def extractor(self, source, dest):
        self.calls.append(source)
        with tarfile.open(source) as tar:
            tar.extractall(dest, filter="tar")

    def gate(self, blocks=None, raw=None):
        if raw is None:
            blocks = b"".join(blocks.values()) if isinstance(blocks, dict) else blocks
            raw = compressed(finish(blocks))
        self.path.write_bytes(raw)
        self.sums.write_text(sums_with(self.path.name, archive.sha256(raw)))
        try:
            archive.verify_then_extract(
                self.path, self.sums, VERSION, TARGET,
                lambda path: linux.inspect_tar(path, VERSION, TARGET, {"root": self.root},
                                               self.approved),
                self.approved, self.dest, self.extractor, reference=self.stage)
        except Failure as error:
            message = str(error)
            self.assertNotIn(str(self.temp), message)
            self.assertNotIn("synthetic-build-root", message)
            self.assertEqual(self.calls, [], "extracted after a rejected gate")
            self.assertEqual(os.listdir(self.dest), [])
            return message
        return None

    def test_packed_archive_is_extracted_once_after_the_gate(self):
        raw = linux.pack(self.top, VERSION, TARGET, MTIME)
        self.assertIsNone(self.gate(raw=raw))
        self.assertEqual(self.calls, [self.path])
        self.assertEqual(linux.inspect_tar(self.path, VERSION, TARGET, {}), self.payload)

    def test_packing_is_deterministic(self):
        raw = linux.pack(self.top, VERSION, TARGET, MTIME)
        for name in archive.MODES:
            os.utime(self.top / name, (1, 1))
        self.assertEqual(linux.pack(self.top, VERSION, TARGET, MTIME), raw)
        with tarfile.open(fileobj=io.BytesIO(raw)) as tar:
            members = tar.getmembers()
        self.assertEqual([m.name for m in members], [PKG, *(f"{PKG}/{n}" for n in archive.MODES)])
        self.assertEqual({(m.uid, m.gid, m.uname, m.gname, m.mtime) for m in members},
                         {(0, 0, "", "", MTIME)})
        self.assertNotEqual(linux.pack(self.top, VERSION, TARGET, MTIME + 1), raw)

    def test_standard_writer_is_accepted(self):
        self.assertIsNone(self.gate(self.blocks()))
        self.assertEqual(self.calls, [self.path])

    def test_damaged_compression(self):
        good = linux.pack(self.top, VERSION, TARGET, MTIME)
        self.assertEqual(self.gate(raw=good[:-20]), "archive integrity")
        self.assertEqual(self.gate(raw=good[:-1]), "archive integrity")
        flipped = bytearray(good)
        flipped[-8] ^= 1  # the stored CRC
        self.assertEqual(self.gate(raw=bytes(flipped)), "archive integrity")
        self.assertEqual(self.gate(raw=good + b"\0"), "archive structure")
        self.assertEqual(self.gate(raw=good + good), "archive structure")
        self.assertEqual(self.gate(raw=b"PK\x03\x04" + good), "archive structure")
        # An embedded file name is optional gzip metadata.
        named = good[:3] + b"\x08" + good[4:10] + b"name\0" + good[10:]
        self.assertEqual(gzip.decompress(named), gzip.decompress(good))
        self.assertEqual(self.gate(raw=named), "archive structure")

    def test_expansion_is_bounded(self):
        bomb = zlib.compressobj(9, zlib.DEFLATED, 31)
        raw = b"".join(bomb.compress(bytes(1 << 20)) for _ in range(4)) + bomb.flush()
        self.assertEqual(self.gate(raw=raw), "archive expansion")
        with patch.object(linux, "MAX_TAR", 1000):
            self.assertEqual(self.gate(raw=linux.pack(self.top, VERSION, TARGET, MTIME)),
                             "archive expansion")

    def test_archive_structure(self):
        blocks = b"".join(self.blocks().values())
        whole = finish(blocks)
        for case, plain in {
            "no end": blocks,
            "short record": whole[:-512],
            "one zero block": blocks + bytes(512),
            "extra record": whole + bytes(linux.RECORD_SIZE),
            "data after the end": whole[:-1] + b"x",
            "member after the end": finish(whole + header(f"{PKG}/extra", b"x\n")),
            "truncated member": blocks[:-600],
        }.items():
            with self.subTest(case=case):
                self.assertIn(self.gate(raw=compressed(plain)),
                              ("archive structure", "header checksum"))
        damaged = bytearray(whole)
        damaged[0] ^= 1
        self.assertEqual(self.gate(raw=compressed(bytes(damaged))), "header checksum")
        gnu = tarfile.TarInfo(PKG)
        gnu.type, gnu.mode, gnu.mtime = tarfile.DIRTYPE, 0o755, MTIME
        blocks = self.blocks()
        blocks[""] = gnu.tobuf(tarfile.GNU_FORMAT)
        self.assertEqual(self.gate(blocks), "archive structure")
        # Bytes between a member's end and its block are part of the archive.
        padded = bytearray(self.blocks()["LICENSE"])
        padded[-1] = 1
        self.assertEqual(self.gate(self.blocks(LICENSE=bytes(padded))), "member padding")

    def test_links_and_special_entries(self):
        for kind in (tarfile.SYMTYPE, tarfile.LNKTYPE):
            link = header(f"{PKG}/sweep", mode=0o755, kind=kind, linkname="/bin/sh")
            self.assertEqual(self.gate(self.blocks(sweep=link)), "link member")
        for kind in (tarfile.FIFOTYPE, tarfile.CHRTYPE, tarfile.BLKTYPE, tarfile.CONTTYPE,
                     tarfile.XHDTYPE, tarfile.XGLTYPE, tarfile.GNUTYPE_LONGNAME,
                     tarfile.GNUTYPE_SPARSE, tarfile.AREGTYPE):
            with self.subTest(kind=kind):
                special = header(f"{PKG}/sweep", mode=0o755, kind=kind)
                self.assertEqual(self.gate(self.blocks(sweep=special)), "member type")

    def test_unsafe_paths(self):
        for name in (f"{PKG}/../evil", "../evil", "/evil", f"{PKG}\\evil", f"{PKG}//x",
                     f"{PKG}/./x", f"./{PKG}/x", "\u00e9/x", f"{PKG}/new\nline"):
            with self.subTest(name=name):
                self.assertEqual(self.gate({**self.blocks(), "x": header(name, b"x\n")}),
                                 "unsafe path")

    def test_unexpected_missing_and_duplicate_members(self):
        def extra(*added):
            return self.gate(b"".join(self.blocks().values()) + b"".join(added))

        self.assertEqual(extra(header(f"{PKG}/extra.txt", b"x\n")), "unexpected member")
        self.assertEqual(extra(header("other", mode=0o755, kind=tarfile.DIRTYPE)),
                         "unexpected member")
        license_text = self.payload["LICENSE"]
        for name in (f"{PKG}/LICENSE", f"{PKG}/license"):
            self.assertEqual(extra(header(name, license_text)), "duplicate member")
        self.assertEqual(extra(header(PKG, mode=0o755, kind=tarfile.DIRTYPE)), "duplicate member")
        blocks = self.blocks()
        del blocks["LICENSE"]
        self.assertEqual(self.gate(blocks), "missing member")
        blocks = self.blocks()
        top = blocks.pop("")
        self.assertEqual(self.gate(blocks), "missing member")
        self.assertEqual(self.gate({**blocks, "": top}), "archive layout")
        # A file cannot stand in for the directory, nor the reverse.
        self.assertEqual(self.gate({**self.blocks(), "": header(PKG, mode=0o755)}),
                         "missing member")
        regular = header(PKG + "/", mode=0o755, kind=tarfile.REGTYPE)
        self.assertEqual(self.gate({**self.blocks(), "": regular}), "member type")
        folder = header(f"{PKG}/LICENSE", mode=0o755, kind=tarfile.DIRTYPE)
        self.assertEqual(self.gate(self.blocks(LICENSE=folder)), "missing member")

    def test_modes_and_owners(self):
        sweep, license_text = self.payload["sweep"], self.payload["LICENSE"]
        for mode in (0o644, 0o4755, 0o777):
            self.assertEqual(self.gate(self.blocks(sweep=header(f"{PKG}/sweep", sweep, mode))),
                             "member mode (sweep)")
        self.assertEqual(self.gate({**self.blocks(), "": header(PKG, mode=0o700,
                                                                kind=tarfile.DIRTYPE)}),
                         "member mode")
        for field, value in (("uid", 501), ("gid", 20), ("uname", "builder"), ("gname", "staff"),
                             ("mtime", MTIME + 1), ("devmajor", 1)):
            with self.subTest(field=field):
                owned = header(f"{PKG}/LICENSE", license_text, **{field: value})
                if field == "devmajor":
                    # tarfile writes device numbers only for devices.
                    raw = bytearray(owned)
                    raw[329:337] = b"0000001\0"
                    raw[148:156] = b" " * 8
                    raw[148:156] = b"%06o\0 " % sum(raw[:512])
                    owned = bytes(raw)
                self.assertEqual(self.gate(self.blocks(LICENSE=owned)), "member metadata")

    def test_contents(self):
        def replaced(name, data):
            return self.gate(self.blocks(**{name.replace(".", "_"): header(
                f"{PKG}/{name}", data, archive.MODES[name])}))

        root = os.fsencode(self.root)
        self.assertEqual(replaced("sweep", elf(padding=bytes(8))), "payload digest (sweep)")
        self.assertEqual(replaced("sweep", elf(LINUX_ARM64)), "linux/x86_64 ELF")
        self.assertEqual(replaced("sweep", macho()), "linux/x86_64 ELF")
        self.assertEqual(replaced("sweep", elf(padding=root)), "embedded paths in sweep (root)")
        self.assertEqual(replaced("INSTALL.txt", b"Built in " + root + b"\n"),
                         "embedded paths in INSTALL.txt (root)")
        self.assertEqual(replaced("INSTALL.txt", b"/x/sweep-candidate-y\n"),
                         "embedded paths in INSTALL.txt (synthetic prefix)")
        self.assertEqual(replaced("INSTALL.txt", b"Install.\r\n"), "text member (INSTALL.txt)")
        self.assertEqual(replaced("LICENSE", b""), "member size")
        with patch.dict(linux.MAX_MEMBER, {"sweep": 10}):
            self.assertEqual(self.gate(self.blocks()), "member size")

    def test_other_packages_are_refused(self):
        raw = linux.pack(self.top, VERSION, TARGET, MTIME)
        self.path.write_bytes(raw)
        for version, target in ((VERSION, LINUX_ARM64), (VERSION, MACOS), ("9.8.8", TARGET)):
            with self.subTest(version=version, target=target.triple), self.assertRaisesRegex(
                    Failure, "^missing member$"):
                linux.inspect_tar(self.path, version, target, {})
        link = self.path.with_name("link")
        link.symlink_to(self.path)
        with self.assertRaisesRegex(Failure, "^archive input$"):
            linux.inspect_tar(link, VERSION, TARGET, {})


if __name__ == "__main__":
    unittest.main()
