"""Frozen order, workload sizes and evidence checks for PERF.6a."""
import math
import re

REFERENCE = "2907cc69f1909741ad9c4ebfef2bec74cf558a98"
MEASURED = "fd4665cee5092f5dac918353995f84aa0eafd0ed"
# Ordinary one-byte files, selected directories, regular survivors including control.
SHAPES = {
    "mixed": (10000, 134, 1),
    "wide": (10000, 1, 1),
    "deep": (10000, 101, 1),
    "marks": (10000, 4, 1),
    "small": (100, 1, 11),
    "large": (100, 1, 20001),
}
LEGS = ("sweep", "rm")
FILE_CHECKS = ("paths_ns", "open_parent_ns", "checked_entry_ns", "parent_recheck_ns",
               "final_stat_ns")
PHASES = ("binding_ns", "members_ns", "unlinkat_ns", "returned_ns")


def schedule():
    """The reference goes first in trials 1, 3 and 5. Never pool extra passes."""
    yield "links", "control", 0
    for shape in SHAPES:
        yield shape, "warmup", 0
        for i in range(1, 7):
            yield shape, "primary", i
    for shape in SHAPES:
        yield shape, "fds", 0


def plan():
    for shape, kind, i in schedule():
        order = LEGS if i % 2 == 0 else LEGS[::-1]
        for leg in order:
            yield {"pair": f"{shape}-{kind}-{i}", "shape": shape, "kind": kind,
                   "order": order[0], "leg": leg}


def profile_plan():
    return [(s, i) for i in range(1, 4) for s in SHAPES]


class CheckFailed(ValueError):
    """A fixed protocol check name suitable for the stopped record."""


def require(condition, what):
    if not condition:
        raise CheckFailed(what)


def reason(exc):
    return str(exc) if isinstance(exc, CheckFailed) else type(exc).__name__


def integer(value, minimum=1):
    return type(value) is int and minimum <= value < 2**63


def verify_header(meta):
    system = meta["system"]
    require(system in ("Darwin", "Linux") and meta["schema"] == 1, "unsupported campaign")
    require(meta["reference"] == REFERENCE and re.fullmatch("[0-9a-f]{40}", meta["measured"]),
            "unknown revision")
    require(meta["mode"] in ("full", "smoke"), "unknown mode")
    require(meta["filesystem"] == ("apfs" if system == "Darwin" else "ext4"), "wrong filesystem")
    require(meta["workers"] == 2 and meta["terminal"] == [120, 24]
            and meta["shapes"] == {s: list(v) for s, v in SHAPES.items()}, "wrong fixtures")
    for key in ("release_sha256", "patch_sha256", "test_sha256", "rm_sha256", "generator_sha256"):
        require(re.fullmatch("[0-9a-f]{64}", meta[key]), "invalid digest")
    require(integer(meta["cpus"]) and integer(meta["ram_bytes"]), "bad host capacity")
    require(system != "Darwin" or meta["architecture"] == "arm64", "unsupported macOS")
    # Ubuntu 26.04 installs /usr/bin/rm as a symlink to gnurm. Only the
    # fixed system entry point is ever invoked by the confined Rust child.
    launcher = "/bin/rm" if system == "Darwin" else "/usr/bin/rm"
    tools = (launcher,) if system == "Darwin" else (launcher, "/usr/bin/gnurm")
    require(meta["launcher"] == launcher and meta["tool"] in tools, "unexpected tool")
    for key in ("kernel", "architecture", "os", "vm", "cpu", "rustc", "cargo", "python",
                "tool_version", "started"):
        require(isinstance(meta[key], str) and meta[key], f"missing {key}")


def verify_leg(meta, expected, row):
    require("failure" not in row and "stopped" not in row, "failed leg")
    for key, value in expected.items():
        require(row[key] == value, f"unexpected {key}, expected {value}")
    require(row["measured"] == meta["measured"], "revision changed")
    require(isinstance(row["started"], str) and row["started"], "missing timestamp")
    require(all(row[key] is True for key in ("confined", "control", "sentinel", "restored"))
            and integer(row["exit"], 0) and row["exit"] == 0, "failed control")
    require(len(row["load"]) == 3 and all(type(n) in (int, float) and math.isfinite(n)
                                          and n >= 0 for n in row["load"]), "bad load")
    linux = meta["system"] == "Linux"
    shape = row["shape"]
    files, dirs, survived = SHAPES[shape] if shape != "links" else (11 + int(linux), 1, 1)
    require(integer(row["verified"]) and row["verified"] == files + dirs
            and integer(row["survivors"]) and row["survivors"] == survived, "wrong counts")
    usage = row["usage"]
    require(integer(usage["landlock"], 3) if linux else usage["landlock"] is None, "bad grant")
    require(integer(usage["invocation_ns"]) and integer(usage["rss_bytes"])
            and integer(usage["user_us"], 0) and integer(usage["system_us"], 0), "invalid usage")
    if row["kind"] == "fds":
        fds = usage["fds"]
        require(fds and integer(fds["samples"], 0) and integer(fds["peak"], 0)
                and bool(fds["samples"]) == bool(fds["peak"]), "invalid descriptor sample")
    else:
        require(usage["fds"] is None, "overlapping sampling")
    t = row["pty"]
    if row["leg"] == "rm":
        if linux and shape == "links":
            require(usage["tool_version"].startswith("rm "), "unknown system tool")
        require(t is None, "unexpected reference PTY timing")
        return
    require(t and integer(t["confirmed"]) and t["confirmed"] == row["verified"], "receipt mismatch")
    require(all(integer(t[key]) for key in ("selection_ns", "review_ns", "first_ns", "polls",
                                             "execution_ns", "fresh_ns")), "invalid duration")
    require(type(t["coalesced"]) is bool and integer(t["refresh_ns"], 0)
            and t["first_ns"] <= t["execution_ns"]
            and t["fresh_ns"] == t["execution_ns"] + t["refresh_ns"]
            and (t["refresh_ns"] > 0 or t["coalesced"])
            and t["selection_ns"] + t["review_ns"] + t["fresh_ns"] <= usage["invocation_ns"],
            "inconsistent PTY intervals")


def verify_profile(system, row, shape, trial, *, mount_timer=False):
    require(row["shape"] == shape and integer(row["trial"]) and row["trial"] == trial
            and "failure" not in row, "wrong diagnostic")
    files, dirs, _ = SHAPES[shape]
    p = row["phases"]
    checks = FILE_CHECKS + (("mount_verify_ns",) if mount_timer else ())
    fields = PHASES + checks + (("first_stat_ns",) if system == "Darwin" else ())
    if mount_timer:
        require(system == "Linux" and p["mount_checks"] == files, "wrong mount check count")
        fields += ("mount_checks",)
    require(set(p) == set(fields) | {"files", "listings", "calls"}, "unknown diagnostic fields")
    require(all(integer(v) for v in p.values()) and integer(row["verified"]), "bad diagnostic")
    require(p["files"] == files and p["listings"] == 2 * dirs
            and p["calls"] == row["verified"] == files + dirs, "wrong diagnostic counts")
    require(all(integer(row[k]) for k in ("executor_ns", "selection_ns", "prepare_ns"))
            and p.get("first_stat_ns", 0) <= p["checked_entry_ns"]
            and sum(p[k] for k in checks) <= p["binding_ns"]
            and sum(p[k] for k in PHASES) <= row["executor_ns"], "invalid diagnostic intervals")
