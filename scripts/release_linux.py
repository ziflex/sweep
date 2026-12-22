"""tar.gz and ELF checks for the Linux release packages. See docs/release-build.md.

Like release_archive.py, everything here reads bytes only. It never runs a
process, extracts an archive or executes a fixture.
"""

from dataclasses import dataclass
import io
import re
import struct
import tarfile
import zlib

from release_archive import (DIRECTORY_MODE, EXECUTABLE, LINUX_ARM64, LINUX_X86_64, MAX_MEMBER,
                             MAX_RATIO, MAX_TEXT, MODES, Failure, check_members, package_name,
                             read_archive, require, require_clear)

# The oldest glibc a package may need. The build image and the clean userland
# that runs the package both provide exactly this version.
GLIBC = (2, 35)

# tar.gz ------------------------------------------------------------------

BLOCK = 512
# Two zero blocks end the archive, then zeros fill the last 10 KiB record.
RECORD_SIZE = tarfile.RECORDSIZE
MAX_TAR = sum(MAX_MEMBER.get(name, MAX_TEXT) for name in MODES) + RECORD_SIZE
# name, mode, uid, gid, size, mtime, checksum, type, link name, magic and
# version, owner, group, device major, device minor, prefix, padding.
USTAR = struct.Struct("100s8s8s8s12s12s8s1s100s8s32s32s8s8s155s12s")
MEMBER_NAME = re.compile(rb"[A-Za-z0-9._-]+(/[A-Za-z0-9._-]+)*/?")


def pack(top, version, target, mtime):
    """The package's bytes: fixed order, owner, modes, times and headers."""
    package = package_name(version, target)
    plain = io.BytesIO()
    with tarfile.open(fileobj=plain, mode="w", format=tarfile.USTAR_FORMAT) as tar:
        for name in ("", *MODES):
            info = tarfile.TarInfo(f"{package}/{name}" if name else package)
            info.mtime = mtime
            if name:
                data = (top / name).read_bytes()
                info.mode, info.size = MODES[name], len(data)
                tar.addfile(info, io.BytesIO(data))
            else:
                info.type, info.mode = tarfile.DIRTYPE, DIRECTORY_MODE
                tar.addfile(info)
    deflate = zlib.compressobj(9, zlib.DEFLATED, 31)
    return deflate.compress(plain.getvalue()) + deflate.flush()


def _text(field, where):
    """A NUL-padded string with nothing after the first NUL."""
    text = field.rstrip(b"\0")
    require(b"\0" not in text, where)
    return text


def _octal(field, where):
    # Only the plain form: digits to the end of the field, then one NUL.
    require(re.fullmatch(rb"[0-7]+\0", field) is not None, where)
    return int(field[:-1], 8)


def _inflate(raw):
    """Exactly one gzip member without optional header fields, within bounds."""
    require(raw[:4] == b"\x1f\x8b\x08\0", "archive structure")
    stream = zlib.decompressobj(31)
    try:
        plain = stream.decompress(raw, MAX_TAR + 1)
    except zlib.error:
        raise Failure("archive integrity") from None
    require(len(plain) <= min(MAX_TAR, MAX_RATIO * len(raw)), "archive expansion")
    require(stream.eof, "archive integrity")
    require(not stream.unused_data, "archive structure")
    return plain


def _entries(plain):
    """(name, type, mode, contents) for each header, in archive order.

    Reads the headers directly. Extended headers can rename or redefine the
    entry after them, and tar programs disagree on the details, so only plain
    ustar files and directories are accepted.
    """
    offset, times = 0, set()
    while True:
        require(offset + BLOCK <= len(plain), "archive structure")
        header = plain[offset:offset + BLOCK]
        if header == bytes(BLOCK):
            break
        (name, mode, uid, gid, size, mtime, checksum, kind, link, magic, owner, group,
         major, minor, prefix, padding) = USTAR.unpack(header)
        require(magic == b"ustar\x0000", "archive structure")
        signed = header[:148] + b" " * 8 + header[156:]
        require(checksum == b"%06o\0 " % sum(signed), "header checksum")
        require(kind in (tarfile.REGTYPE, tarfile.DIRTYPE),
                "link member" if kind in (tarfile.LNKTYPE, tarfile.SYMTYPE) else "member type")
        name = _text(name, "unsafe path")
        require(MEMBER_NAME.fullmatch(name) is not None
                and not {b".", b".."} & set(name.rstrip(b"/").split(b"/")), "unsafe path")
        zero = {b"\0" * 8, b"0000000\0"}
        require(not (prefix + padding + link + owner + group).strip(b"\0")
                and uid in zero and gid in zero and major in zero and minor in zero,
                "member metadata")
        size, times = _octal(size, "member size"), times | {_octal(mtime, "member metadata")}
        start = offset + BLOCK
        end = start + size
        offset = start + -(-size // BLOCK) * BLOCK
        require(offset <= len(plain), "archive structure")
        require(not plain[end:offset].strip(b"\0"), "member padding")
        yield name.decode("ascii"), kind, _octal(mode, "member mode"), plain[start:end]
    require(len(times) == 1, "member metadata")
    require(len(plain) - offset >= 2 * BLOCK and len(plain) % RECORD_SIZE == 0
            and len(plain) - offset < 2 * BLOCK + RECORD_SIZE
            and not plain[offset:].strip(b"\0"), "archive structure")


def inspect_tar(path, version, target, roots, approved=None):
    """Check the finished archive before anything extracts or runs it.

    Returns the contents of the four files as {member: bytes}.
    """
    package = package_name(version, target)
    found = {}
    for name, kind, mode, data in _entries(_inflate(read_archive(path))):
        require_clear(name.encode(), roots, "archive metadata")
        # A directory entry is spelled with a trailing slash, which some
        # writers leave out.
        key = name.rstrip("/") + "/" if kind == tarfile.DIRTYPE else name
        require(key.casefold().rstrip("/") not in {k.casefold().rstrip("/") for k in found},
                "duplicate member")
        found[key] = (kind, mode, data)
    expected = {f"{package}/{name}" for name in MODES} | {package + "/"}
    require(not expected - found.keys(), "missing member")
    require(not found.keys() - expected, "unexpected member")
    require(next(iter(found)) == package + "/", "archive layout")
    kind, mode, data = found.pop(package + "/")
    require(kind == tarfile.DIRTYPE, "member type")
    require(mode == DIRECTORY_MODE and not data, "member mode")
    members = {}
    for name, (kind, mode, data) in found.items():
        member = name.split("/", 1)[1]
        require(kind == tarfile.REGTYPE, "member type")
        require(mode == MODES[member], f"member mode ({member})")
        require(0 < len(data) <= MAX_MEMBER.get(member, MAX_TEXT), "member size")
        members[member] = data
    require(is_executable(members[EXECUTABLE], target), f"{target.platform} ELF")
    check_members(members, roots, approved)
    return members


# ELF ---------------------------------------------------------------------

@dataclass(frozen=True)
class Machine:
    label: str
    number: int
    interpreter: str


MACHINES = {
    LINUX_X86_64: Machine("x86-64", 62, "/lib64/ld-linux-x86-64.so.2"),
    LINUX_ARM64: Machine("arm64", 183, "/lib/ld-linux-aarch64.so.1"),
}
# Part of glibc and of GCC's support library. Every glibc distribution has
# both. A new entry needs review in release-build.md.
SYSTEM_LIBRARIES = frozenset({"libc.so.6", "libm.so.6", "libgcc_s.so.1"})
# The unwinder functions the Rust standard library calls.
GCC = (4, 2, 0)
ET_DYN = 3
PT_LOAD, PT_DYNAMIC, PT_INTERP = 1, 2, 3
PT_GNU_STACK, PT_GNU_RELRO = 0x6474E551, 0x6474E552
PF_X, PF_W = 1, 2
DT_NEEDED, DT_STRTAB, DT_STRSZ, DT_RPATH, DT_TEXTREL, DT_RUNPATH = 1, 5, 10, 15, 22, 29
DT_FLAGS, DT_FLAGS_1, DT_VERNEED, DT_VERNEEDNUM = 30, 0x6FFFFFFB, 0x6FFFFFFE, 0x6FFFFFFF
DT_CONFIG, DT_DEPAUDIT, DT_AUDIT = 0x6FFFFEFA, 0x6FFFFEFB, 0x6FFFFEFC
DT_AUXILIARY, DT_FILTER = 0x7FFFFFFD, 0x7FFFFFFF
DF_ORIGIN, DF_TEXTREL, DF_1_ORIGIN, DF_1_PIE = 0x1, 0x4, 0x80, 0x08000000
# At most once each. The loader would use one of several without saying which.
SINGLE = {DT_STRTAB, DT_STRSZ, DT_FLAGS, DT_FLAGS_1, DT_VERNEED, DT_VERNEEDNUM}


def is_executable(raw, target):
    # Little-endian, 64-bit ELF for this machine, ET_DYN.
    return (len(raw) >= 64 and raw[:7] == b"\x7fELF\x02\x01\x01"
            and struct.unpack_from("<HH", raw, 16) == (ET_DYN, MACHINES[target].number))


def dotted(version):
    return ".".join(map(str, version))


def _unpack(layout, raw, offset, where):
    require(0 <= offset and offset + struct.calcsize(layout) <= len(raw), where)
    return struct.unpack_from(layout, raw, offset)


def _segments(raw):
    where = "ELF program headers"
    offset, = _unpack("<Q", raw, 32, where)
    size, count = _unpack("<HH", raw, 54, where)
    require(size == 56 and 0 < count < 64, where)
    found = []
    for index in range(count):
        kind, flags, start, address, _, length, memory, _ = _unpack(
            "<IIQQQQQQ", raw, offset + index * size, where)
        require(start + length <= len(raw), where)
        found.append((kind, flags, start, address, length, memory))
    return found


def _single(segments, kind, where):
    matches = [segment for segment in segments if segment[0] == kind]
    require(len(matches) == 1, where)
    return matches[0]


class _Dynamic:
    """The dynamic section: what the loader reads before the program starts."""

    def __init__(self, raw, segments):
        self.raw, self.segments = raw, segments
        _, _, start, _, length, _ = _single(segments, PT_DYNAMIC, "ELF dynamic section")
        require(length % 16 == 0, "ELF dynamic section")
        self.entries = []
        for offset in range(start, start + length, 16):
            tag, value = struct.unpack_from("<QQ", raw, offset)
            if tag == 0:
                break
            self.entries.append((tag, value))
        else:
            raise Failure("ELF dynamic section")
        tags = [tag for tag, _ in self.entries]
        require(all(tags.count(tag) <= 1 for tag in SINGLE), "ELF dynamic section")
        size = self.value(DT_STRSZ)
        start = self.offset(self.value(DT_STRTAB))
        require(0 < size <= len(raw) - start, "ELF dynamic section")
        self.strings = raw[start:start + size]

    def value(self, tag, default=None):
        values = [value for found, value in self.entries if found == tag]
        require(values or default is not None, "ELF dynamic section")
        return values[0] if values else default

    def offset(self, address):
        for kind, _, start, base, length, _ in self.segments:
            if kind == PT_LOAD and base <= address < base + length:
                return start + address - base
        raise Failure("ELF dynamic section")

    def string(self, offset):
        end = self.strings.find(b"\0", offset)
        require(0 <= offset < end, "ELF strings")
        try:
            return self.strings[offset:end].decode("ascii")
        except UnicodeDecodeError:
            raise Failure("ELF strings") from None

    def required_versions(self):
        """{library: sorted symbol versions} from the version requirements."""
        found = {}
        where = "ELF version requirements"
        offset, count = self.offset(self.value(DT_VERNEED)), self.value(DT_VERNEEDNUM)
        require(0 < count < 64, where)
        for index in range(count):
            revision, names, library, first, following = _unpack("<HHIII", self.raw, offset, where)
            library = self.string(library)
            require(revision == 1 and 0 < names < 256 and library not in found, where)
            versions, at = set(), offset + first
            for name in range(names):
                _, _, _, text, step = _unpack("<IHHII", self.raw, at, where)
                versions.add(self.string(text))
                require((step == 0) == (name == names - 1), where)
                at += step
            require((following == 0) == (index == count - 1), where)
            offset += following
            found[library] = versions
        return found


def _version(name, library):
    """(family, number). Anything but a plain GLIBC or GCC version fails."""
    match = re.fullmatch(r"(GLIBC|GCC)_([0-9]+(?:\.[0-9]+){1,2})", name)
    require(match is not None and (match[1] == "GCC") == library.startswith("libgcc"),
            "unexpected symbol version")
    return match[1], tuple(map(int, match[2].split(".")))


def inspect_elf(raw, target):
    """What the executable needs at runtime, all of it within the baseline."""
    machine = MACHINES[target]
    require(is_executable(raw, target), f"{target.platform} ELF")
    # System V, or GNU when the file uses a GNU extension.
    require(raw[7] in (0, 3) and raw[8] == 0, "ELF ABI")
    segments = _segments(raw)
    _, _, start, _, length, _ = _single(segments, PT_INTERP, "dynamic loader")
    require(raw[start:start + length] == machine.interpreter.encode() + b"\0", "dynamic loader")
    require(not _single(segments, PT_GNU_STACK, "executable stack")[1] & PF_X, "executable stack")
    _single(segments, PT_GNU_RELRO, "read-only relocations")
    require(not any(kind == PT_LOAD and flags & PF_X and flags & PF_W
                    for kind, flags, *_ in segments), "writable code")

    dynamic = _Dynamic(raw, segments)
    tags = {tag for tag, _ in dynamic.entries}
    flags, flags_1 = dynamic.value(DT_FLAGS, 0), dynamic.value(DT_FLAGS_1, 0)
    require(not tags & {DT_RPATH, DT_RUNPATH} and not flags & DF_ORIGIN
            and not flags_1 & DF_1_ORIGIN, "runtime search path")
    require(not tags & {DT_CONFIG, DT_DEPAUDIT, DT_AUDIT, DT_AUXILIARY, DT_FILTER},
            "unexpected dynamic entry")
    require(DT_TEXTREL not in tags and not flags & DF_TEXTREL, "text relocations")
    require(flags_1 & DF_1_PIE, "position-independent executable")
    libraries = [dynamic.string(value) for tag, value in dynamic.entries if tag == DT_NEEDED]
    allowed = SYSTEM_LIBRARIES | {machine.interpreter.rsplit("/", 1)[1]}
    require(set(libraries) <= allowed and len(set(libraries)) == len(libraries)
            and "libc.so.6" in libraries, "unexpected runtime dependency")

    versions = dynamic.required_versions()
    require(versions.keys() <= set(libraries), "ELF version requirements")
    numbers = {"GLIBC": [], "GCC": []}
    for library, names in versions.items():
        for name in names:
            family, number = _version(name, library)
            numbers[family].append(number)
    newest = max(numbers["GLIBC"], default=(0,))
    require(numbers["GLIBC"] and newest <= GLIBC, f"needs glibc {dotted(newest)}")
    require(max(numbers["GCC"], default=GCC) <= GCC, "unexpected symbol version")
    return {
        "architecture": machine.label,
        "interpreter": machine.interpreter,
        "libraries": sorted(libraries),
        "versions": {library: sorted(names, key=lambda n: _version(n, library))
                     for library, names in sorted(versions.items())},
        "glibc": dotted(newest),
    }
