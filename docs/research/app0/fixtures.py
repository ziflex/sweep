"""APP.0 generator and oracle. Only run.py imports this module."""
import json
import os
import plistlib
from pathlib import Path

ATLAS = "org.example.Atlas"
BEACON = "org.example.Beacon"
OTHER = "org.other.Atlas"
COMMON = """one other-writer duplicate namesake absent elsewhere denied lost-root restored partial conflict
missing malformed oversized changed fifo symlink escape missing-target""".split()
MAC = ["suffix", "system"]
LINUX = "two-refs hidden priority complex bad-image override relative".split()


def layout(mac, case):
    # All absolute names here are virtual, below a newly created private root.
    if mac:
        return {}, {
            "shared apps": "/Applications", "user apps": "/home/Applications",
            "system": "/System/Applications",
            "cache": "/home/Library/Caches", "profile": "/home/Library/Application Support",
            "preferences": "/home/Library/Preferences", "logs": "/home/Library/Logs",
            "container": "/home/Library/Containers", "suite": "/home/Library/Group Containers",
        }

    env = {"XDG_DATA_DIRS": "/usr/share"}
    roles = {"images": "/opt", "bin": "/home/bin", "launchers": "/usr/share/applications",
             "flatpak": "/home/.var/app"}
    for key, default in [("cache", ".cache"), ("config", ".config"),
                         ("data", ".local/share"), ("state", ".local/state")]:
        roles[key] = f"/home/{default}"
        if case == "override":
            roles[key] = f"/redirect/{key}"
            env[f"XDG_{key.upper()}_HOME"] = roles[key]
        elif case == "relative":
            env[f"XDG_{key.upper()}_HOME"] = "invalid/relative"
    return env, roles


def generate(base, mac, case, scale=0):
    fs = base / "fs"
    fs.mkdir(mode=0o700)
    env, roles = layout(mac, case)
    for root in [*roles.values(), "/records", "/home"]:
        (fs / root[1:]).mkdir(parents=True, exist_ok=True)

    lengths = {}
    denied = []
    stale = {}

    def put(name, contents, mode=0o600):
        file = fs / name[1:]
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_bytes(bytes(contents) if isinstance(contents, int) else contents)
        file.chmod(mode)
        lengths[name] = contents if isinstance(contents, int) else len(contents)
        return file

    def metadata(name, blob):
        # Capture a real prior observation during construction. No edits after sealing.
        if case == "changed":
            stale[name] = put(name, blob + b" ").stat().st_size
        if case == "fifo":
            os.mkfifo(fs / name[1:])
        elif case == "symlink":
            (base / "outside").write_bytes(blob)
            link = fs / name[1:]
            link.symlink_to(os.path.relpath(base / "outside", link.parent))
        elif case != "missing":
            put(name, {"malformed": b"!?bad", "oversized": 1048577}.get(case, blob))

    def bundle(root, app_id, label, size, *, primary=False, binary=False):
        (fs / root[1:] / "Contents").mkdir(parents=True)
        executable = "../../escape" if primary and case == "escape" else label
        info = plistlib.dumps({
            "CFBundlePackageType": "APPL", "CFBundleIdentifier": app_id,
            "CFBundleExecutable": executable, "CFBundleName": label, "CFBundleVersion": "1",
        }, fmt=plistlib.FMT_BINARY if binary else plistlib.FMT_XML)
        (metadata if primary else put)(root + "/Contents/Info.plist", info)
        if not primary or case != "missing-target":
            put(f"{root}/Contents/MacOS/{label}", size, 0o700)

    def desktop(folder, app_id, label, target, *, primary=False, extra=""):
        # Deliberately unusable TryExec. No launcher field is ever invoked.
        text = (f"[Desktop Entry]\nType=Application\nName={label}\nExec={target}\n"
                f"TryExec=/outside/never\n{extra}")
        (metadata if primary else put)(f"{folder}/{app_id}.desktop", text.encode())

    present = case not in ("absent", "elsewhere")
    if mac:
        first = "/Applications/Atlas.app"
        second = "/home/Applications/Renamed.app"
        beacon = "/home/Applications/Beacon.app"
        bundle(beacon, BEACON, "Beacon", 12289, binary=True)
        if present:
            bundle(first, ATLAS, "Atlas", 8193, primary=True)
            bundle(first + "/Contents/Helpers/Worker.app", ATLAS + ".Worker", "Worker", 313)
            put(first + "/Contents/Resources/icon", 617)
        elif case == "elsewhere":
            bundle("/unselected/Atlas.app", ATLAS, "Atlas", 8193)
        if case in ("duplicate", "namesake", "lost-root"):
            bundle(second, OTHER if case == "namesake" else ATLAS, "Atlas", 24577, binary=True)
        if case == "suffix":
            put("/Applications/Empty.app/padding", 197)
        if case == "system":
            bundle("/System/Applications/Clock.app", "org.example.Clock", "Clock", 4097)
        if case in ("denied", "lost-root"):
            denied.append("/Applications")
        managers = ["installer", "cask"]
    else:
        first, second, beacon = "/opt/Atlas.AppImage", "/home/bin/Renamed.AppImage", "/home/bin/beacon"
        ux, system = roles["data"] + "/applications", roles["launchers"]
        (fs / ux[1:]).mkdir()
        put(beacon, 12289, 0o700)
        desktop(ux, BEACON, "Beacon", beacon, extra="NoDisplay=true\n")
        header = b"\x7fELF\x02\x01\x01\x00AI\x02"
        if present:
            if case != "missing-target":
                put(first, 0 if case == "bad-image" else header.ljust(8193, b"\0"), 0o700)
            target = {"escape": "/outside/never", "complex": "wrapper %U"}.get(case, first)
            desktop(system, ATLAS, "Atlas", target, primary=True)
        elif case == "elsewhere":
            put("/unselected/Atlas.AppImage", header.ljust(8193, b"\0"), 0o700)
            desktop("/unselected", ATLAS, "Atlas", first)
        if case in ("duplicate", "namesake", "lost-root"):
            put(second, header.ljust(24577, b"\0"), 0o700)
            desktop(ux, OTHER if case == "namesake" else ATLAS, "Atlas", second)
        if case == "two-refs":
            desktop(ux, ATLAS + ".Edit", "Atlas Editor", first)
        if case in ("hidden", "priority"):
            desktop(ux, ATLAS, "Atlas", first if case == "hidden" else "/opt/gone",
                    extra="Hidden=true\n" if case == "hidden" else "")
        if case == "denied":
            denied.extend(["/opt", system])
        if case == "lost-root":
            denied.append(system)
        managers = ["dpkg", "flatpak", "snap"]

    if case == "conflict":
        put("/records/claims.json", json.dumps([[m, first] for m in managers]).encode())

    cache, profile = roles["cache"] + "/" + ATLAS, roles["profile" if mac else "data"] + "/" + ATLAS
    suite = (roles["suite"] if mac else roles["data"]) + "/EXAMPLETEA.Suite"
    put(cache + "/tiles/map", 5003)
    put(cache + "/index", 137)
    put(profile + "/profile", 10007)
    os.link(fs / cache[1:] / "index", fs / profile[1:] / "alias")
    lengths[profile + "/alias"] = 137
    put(roles["cache"] + "/" + BEACON + "/block", 229)
    put(roles["cache"] + "/Atlas-old/unrelated", 347)
    put(suite + "/shared", 463)
    if mac:
        put(roles["preferences"] + "/" + ATLAS + ".plist", 563)
        put(roles["logs"] + "/" + ATLAS + "/log", 659)
        put(roles["container"] + "/" + ATLAS + "/Data/item", 769)
    else:
        put(roles["config"] + "/" + ATLAS + "/settings", 563)
        put(roles["state"] + "/" + ATLAS + "/log", 659)
        put(roles["flatpak"] + "/" + ATLAS + "/cache/item", 769)
    if case == "partial":
        denied.append(cache + "/tiles")
        if mac:
            denied.append(first + "/Contents/Resources")
    for i in range(scale):
        put(roles["cache"] + f"/unrelated-{i // 100:02d}/part-{i:04d}", 17)

    roots = [*roles.values(), "/records", cache, cache + "/index", cache]
    # A covered subtree and file plus a duplicate. Record true identities off-tree.
    identity = {}
    for name, length in lengths.items():
        info = (fs / name[1:]).stat()
        assert info.st_size == length
        identity[name] = [info.st_dev, info.st_ino]
    assert identity[cache + "/index"] == identity[profile + "/alias"]
    atlas = [first] if present and case != "missing-target" else []
    if case == "elsewhere":
        atlas = ["/unselected/Atlas.app" if mac else "/unselected/Atlas.AppImage"]
    truth = {
        ATLAS: atlas, BEACON: [beacon], "paths": lengths, "objects": identity,
        "data": {cache: [ATLAS], profile: [ATLAS], suite: [ATLAS, BEACON],
                 roles["cache"] + "/Atlas-old": [], roles["cache"] + "/" + BEACON: [BEACON]},
    }
    if case in ("duplicate", "lost-root"):
        truth[ATLAS].append(second)
    if case == "namesake":
        truth[OTHER] = [second]
    for app_id in (ATLAS, BEACON, OTHER):
        for path in truth.get(app_id, []):
            info = (fs / path[1:]).lstat()
            identity[path] = [info.st_dev, info.st_ino]
    for category in ["preferences", "logs", "container"] if mac else ["config", "state", "flatpak"]:
        suffix = {"preferences": ".plist", "flatpak": "/cache"}.get(category, "")
        truth["data"][roles[category] + "/" + ATLAS + suffix] = [ATLAS]
    if case == "other-writer":
        # Counterfactual provenance. Only the oracle changes.
        truth["data"][cache if mac else roles["flatpak"] + "/" + ATLAS + "/cache"] = []
    (base / "answers.json").write_text(json.dumps(truth))
    if case == "restored":
        for name in (["/Applications"] if mac else ["/opt", system]):
            (fs / name[1:]).chmod(0)
            (fs / name[1:]).chmod(0o700)
    for name in denied:
        (fs / name[1:]).chmod(0)
    return fs, roots, {"env": env, "prior_lengths": stale}, denied
