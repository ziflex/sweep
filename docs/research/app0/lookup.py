"""Read only the fixture metadata selected from one full Sweep report.

Run by run.py in a separate isolated Python interpreter. No fixture generator,
oracle, user's environment, live inventory API, external tools or path search.
"""
from collections import Counter
import json
import os
import plistlib
import re
import stat
import sys
import time
from xml.parsers.expat import ExpatError

LIMIT = 1 << 20
ID = re.compile(r"[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+")
NAME = re.compile(r"[A-Za-z0-9_-]+")
FLAGS = os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC | os.O_NONBLOCK | os.O_NOCTTY


def stamp(info):
    return (info.st_dev, info.st_ino, info.st_mode, info.st_nlink, info.st_size,
            info.st_blocks, info.st_mtime_ns, info.st_ctime_ns)


class Lookup:
    def __init__(self, root_fd, view, prior):
        self.fd = root_fd
        self.view = view
        self.prior = prior
        self.reads = {}
        self.gaps = {}
        self.payloads = {}
        self.refs = {}
        self.data = {}
        self.managers = {}
        self.paths = 0
        self.non_text = []

    def children(self, root, suffix=""):
        return sorted(p for p in self.view
                      if p.rpartition("/")[0] == root and p.endswith(suffix))

    def scanned(self, path, kind):
        # A listing can retain a kind even after its metadata lookup failed.
        node = self.view.get(path)
        return node is not None and node["kind"] == kind and node["state"] == "scanned"

    def measure(self, name):
        node = self.view[name]
        return [node["logical_bytes"], node["allocated_bytes"], node["complete"]]

    def read(self, path, header=False):
        """Only names from the scan. Reject all links, including parent links."""
        node = self.view.get(path)
        if not self.scanned(path, "file"):
            self.gaps[path] = "missing" if node is None else "wrong kind"
            return None
        size = node["logical_bytes"]
        if self.prior.get(path, size) != size:
            self.gaps[path] = "changed"
            return None
        if not header and size > LIMIT:
            self.gaps[path] = "oversized"
            return None
        parts = path[1:].split("/")
        if (not path.startswith("/") or len(parts) > 16 or self.paths >= 64
                or any(p in ("", ".", "..") for p in parts)):
            raise ValueError("outside fixture bounds")
        self.paths += 1
        parent = os.dup(self.fd)
        try:
            for part in parts[:-1]:
                child = os.open(part, FLAGS | os.O_DIRECTORY, dir_fd=parent)
                os.close(parent)
                parent = child
            leaf = parts[-1]
            before = os.stat(leaf, dir_fd=parent, follow_symlinks=False)
            if (not stat.S_ISREG(before.st_mode) or before.st_nlink != 1
                    or before.st_size != size):
                self.gaps[path] = "changed"
                return None
            if header and not before.st_mode & 0o111:
                self.gaps[path] = "no execute bit"
                return None
            file = os.open(leaf, FLAGS, dir_fd=parent)
            try:
                if stamp(os.fstat(file)) != stamp(before):
                    self.gaps[path] = "changed"
                    return None
                buf = bytearray()
                cap = 11 if header else size + 1
                while len(buf) < cap:
                    part = os.read(file, min(65536, cap - len(buf)))
                    if not part:
                        break
                    buf.extend(part)
                self.reads[path] = len(buf)
                if (len(buf) != (min(size, 11) if header else size)
                        or stamp(os.fstat(file)) != stamp(before)
                        or stamp(os.stat(leaf, dir_fd=parent, follow_symlinks=False)) != stamp(before)):
                    self.gaps[path] = "changed"
                    return None
                return bytes(buf)
            finally:
                os.close(file)
        except OSError:
            self.gaps[path] = "access"
            return None
        finally:
            os.close(parent)

    def bundle(self, path, system):
        info = path + "/Contents/Info.plist"
        raw = self.read(info)
        if raw is None:
            return
        try:
            raw.decode("utf-8")
        except UnicodeDecodeError:
            self.non_text.append(info)
        try:
            if b"<!ENTITY" in raw:
                raise ValueError
            meta = plistlib.loads(raw)
            app, exe = meta["CFBundleIdentifier"], meta["CFBundleExecutable"]
            name = meta["CFBundleName"]
            if (meta["CFBundlePackageType"] != "APPL" or not ID.fullmatch(app)
                    or not NAME.fullmatch(exe) or not NAME.fullmatch(name)):
                raise ValueError
        except (KeyError, TypeError, ValueError, plistlib.InvalidFileException,
                ExpatError, RecursionError, OverflowError):
            self.gaps[info] = "invalid plist"
            return
        # No open by executable name. Require a regular file in the observed directory.
        target = path + "/Contents/MacOS/" + exe
        source = "binary" if raw.startswith(b"bplist00") else "XML"
        self.refs[info] = [app, name, source, path]
        if not self.scanned(target, "file"):
            self.gaps[target] = "no measured main file"
            self.refs[info][-1] = None
            return
        self.payloads[path] = self.measure(path)
        if system:
            self.managers[path] = ["system scope"]

    def launcher(self, path, shadowed):
        raw = self.read(path)
        if raw is None:
            return
        try:
            lines = raw.decode("utf-8").splitlines()
            if not lines or lines[0] != "[Desktop Entry]":
                raise ValueError
            fields = {}
            for line in lines[1:]:
                key, value = line.split("=", 1)
                if key in fields or key not in {"Name", "Type", "Exec", "TryExec", "Hidden", "NoDisplay"}:
                    raise ValueError
                fields[key] = value
            if (fields["Type"] != "Application" or not re.fullmatch(r"[A-Za-z ]+", fields["Name"])
                    or any(fields.get(k, "false") not in ("true", "false") for k in ("Hidden", "NoDisplay"))):
                raise ValueError
        except (KeyError, ValueError):
            self.gaps[path] = "invalid desktop"
            return
        # Ignore TryExec. Preserve declarations even when masked. No PATH, shell or DBus.
        state = ("shadowed" if shadowed else "hidden" if fields.get("Hidden") == "true"
                 else "no-display" if fields.get("NoDisplay") == "true" else "first")
        target = fields.get("Exec")
        if target not in self.payloads:
            self.gaps[path] = "no bound target"
            target = None
        self.refs[path] = [path.rsplit("/", 1)[1][:-8], fields["Name"], state, target]

    def linux(self, env):
        bases = {}
        for key, default in [("cache", ".cache"), ("config", ".config"),
                             ("data", ".local/share"), ("state", ".local/state")]:
            value = env.get(f"XDG_{key.upper()}_HOME", "")
            bases[key] = value if value.startswith("/") else "/home/" + default
        for path in self.children("/opt") + self.children("/home/bin"):
            if not self.scanned(path, "file"):
                continue
            if path.endswith(".AppImage"):
                prefix = self.read(path, header=True)
                if prefix is None:
                    continue
                if not (prefix.startswith(b"\x7fELF") and prefix[8:] == b"AI\x02"):
                    self.gaps[path] = "no type 2 marker"
                    continue
            self.payloads[path] = self.measure(path)
        seen = set()
        for root in (bases["data"], *env["XDG_DATA_DIRS"].split(":")):
            for path in self.children(root + "/applications", ".desktop"):
                name = path.rsplit("/", 1)[1]
                self.launcher(path, name in seen)
                seen.add(name)
        # A regular file without a format marker needs an observed direct reference.
        refs = {ref[-1] for ref in self.refs.values()}
        self.payloads = {p: v for p, v in self.payloads.items() if p.endswith(".AppImage") or p in refs}
        for kind, root in bases.items():
            for path in self.children(root):
                if self.scanned(path, "dir") and path != bases["data"] + "/applications":
                    self.data[path] = [kind, None, *self.measure(path)]
        for root in self.children("/home/.var/app"):
            path = root + "/cache"
            app = root.rsplit("/", 1)[1]
            if ID.fullmatch(app) and self.scanned(path, "dir"):
                self.data[path] = ["flatpak cache", app, *self.measure(path)]

    def mac(self):
        for root in ("/Applications", "/home/Applications", "/System/Applications"):
            for path in self.children(root, ".app"):
                if self.scanned(path, "dir"):
                    self.bundle(path, root == "/System/Applications")
        for folder in ("Caches", "Application Support", "Preferences", "Logs", "Containers", "Group Containers"):
            prefs = folder == "Preferences"
            for path in self.children("/home/Library/" + folder, ".plist" if prefs else ""):
                if not self.scanned(path, "file" if prefs else "dir"):
                    continue
                app = path.rsplit("/", 1)[1]
                if prefs:
                    app = app.removesuffix(".plist")
                if not ID.fullmatch(app) or folder in ("Logs", "Group Containers"):
                    app = None
                self.data[path] = [folder, app, *self.measure(path)]

    def records(self, claims):
        # A deliberately small normalized simulation. No manager or receipt database.
        raw = self.read(claims)
        if raw is None:
            return
        try:
            records = json.loads(raw)
            if not isinstance(records, list) or any(
                not isinstance(r, list) or len(r) != 2 or not all(isinstance(k, str) for k in r)
                for r in records
            ):
                raise ValueError
        except (ValueError, RecursionError):
            self.gaps[claims] = "invalid records"
            return
        for source, path in records:
            if source in ("installer", "cask", "dpkg", "snap", "flatpak") and path in self.payloads:
                self.managers.setdefault(path, []).append(source)

    def observe(self, env):
        if sys.platform == "darwin":
            self.mac()
        else:
            self.linux(env)
        claims = "/records/claims.json"
        if claims in self.view:
            self.records(claims)
        return {"payloads": self.payloads, "refs": self.refs, "data": self.data,
                "claims": self.managers, "gaps": self.gaps, "reads": self.reads,
                "non_utf8_plists": self.non_text}


def audit(event, args):
    if event == "open":
        name, _, flags = args
        if (not isinstance(name, str) or "/" in name or name in (".", "..")
                or not flags & os.O_NOFOLLOW or flags & (os.O_WRONLY | os.O_RDWR | os.O_CREAT | os.O_TRUNC)):
            raise ValueError("unexpected open")
        opens.append(name)
    if event in {"os.listdir", "os.scandir", "os.system", "os.exec", "subprocess.Popen", "socket.__new__"}:
        raise ValueError("unexpected lookup operation")


if __name__ == "__main__":
    request = json.load(sys.stdin)
    opens = []
    sys.addaudithook(audit)
    start = time.perf_counter_ns()
    result = Lookup(int(sys.argv[1]), request["view"], request["prior_lengths"]).observe(request["env"])
    elapsed = time.perf_counter_ns() - start
    # Match every Python open to the components of the reported reads.
    assert Counter(opens) == Counter(part for path in result["reads"] for part in path[1:].split("/"))
    result["opens"] = len(opens)
    print(json.dumps([elapsed, result], sort_keys=True))
