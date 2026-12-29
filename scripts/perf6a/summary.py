#!/usr/bin/env python3
"""Offline only. One validated campaign per section, never pool revisions or hosts."""
import argparse
import json
from pathlib import Path
import re
from statistics import median

from protocol import (FILE_CHECKS, LEGS, PHASES, SHAPES, plan, profile_plan, require,
                      verify_header, verify_leg, verify_profile)


def unique(items):
    result = {}
    for key, value in items:
        require(key not in result, "duplicate JSON key")
        result[key] = value
    return result


def read(path):
    with path.open(encoding="utf-8") as stream:
        return [json.loads(line, object_pairs_hook=unique) for line in stream]


def validate(rows):
    """A partial file is never silently trimmed to the successful observations."""
    meta, *body, end = rows
    verify_header(meta)
    require(meta["mode"] == "full", "smoke checks are not measurements")
    require(set(end) == {"complete"} and end["complete"], "unfinished campaign")
    order = list(plan())
    legs = body[:len(order)]
    for expected, row in zip(order, legs, strict=True):
        verify_leg(meta, expected, row)
    require(len({r["usage"]["landlock"] for r in legs}) == 1, "grant changed")
    patch, *profiles = body[len(order):]
    require(re.fullmatch("[0-9a-f]{64}", patch["diagnostic_patch_sha256"]), "no diagnostic patch")
    for (shape, i), row in zip(profile_plan(), profiles, strict=True):
        verify_profile(meta["system"], row, shape, i)
    return legs, profiles


def pairs(legs, shape):
    """Only join by validated membership, including the reverse-order pairs."""
    result = {}
    for row in legs:
        if row["kind"] == "primary" and row["shape"] == shape:
            result.setdefault(row["pair"], {})[row["leg"]] = row
    return [(pair["sweep"], pair["rm"]) for pair in result.values()]


def comparison(pair):
    sweep, rm = pair
    a = sweep["pty"]["execution_ns"]
    b = rm["usage"]["invocation_ns"]
    entries = sweep["verified"]
    return (a / 1e6, b / 1e6, a / b, (a - b) / 1e6, entries * 1e9 / a, entries * 1e9 / b)


def spread(values, digits=2):
    data = list(values)
    return f"{median(data):,.{digits}f} ({min(data):,.{digits}f}–{max(data):,.{digits}f})"


def table(out, columns, rows):
    out.append("| " + " | ".join(columns) + " |")
    out.append("|---" + "|---:" * (len(columns) - 1) + "|")
    for row in rows:
        require(len(row) == len(columns), "inconsistent table")
        out.append("| " + " | ".join(map(str, row)) + " |")
    out.append("")


def estimate(execution_ms, passes, field):
    shares = [r["phases"][field] / r["executor_ns"] for r in passes]
    return execution_ms * median(shares)


def section(rows):
    meta = rows[0]
    if "stopped" in rows[-1]:
        failures = [r["failure"] for r in rows if "failure" in r]
        why = ", ".join(failures) or rows[-1]["reason"]
        return [f'## {meta["system"]} stopped at {rows[-1]["stopped"]}', "",
                f"Excluded the whole campaign ({why}). No pairs reported.", ""]
    legs, profiles = validate(rows)
    mac = meta["system"] == "Darwin"
    os_name = "macOS" if mac else "Linux"
    tool = meta["tool_version"] if mac else legs[1]["usage"]["tool_version"]
    title = f'{os_name} {meta["architecture"]} on {meta["filesystem"]}'
    out = [f"## {title}", "",
           f'{meta["os"]}, kernel {meta["kernel"]}, {meta["tool"]} ({tool}). '
           f'Measured `{meta["measured"]}`. One-minute load before primary legs '
           f'{spread(r["load"][0] for r in legs if r["kind"] == "primary")}.', "",
           "36 valid pairs. Six warm-ups, one link control and six descriptor pairs "
           "are separate. No failed or excluded primary pairs.", "",
           "### Confirmation to report and invocation to exit", ""]
    main, ui, order, resources = [], [], [], []
    details, shares, nested, savings = [], [], [], []
    for shape in SHAPES:
        group = pairs(legs, shape)
        values = [comparison(pair) for pair in group]
        main.append([shape, group[0][0]["verified"], len(group)]
                    + [spread(column, 0 if i >= 4 else 2)
                       for i, column in enumerate(zip(*values))])
        times = [a["pty"] for a, _ in group]
        ui.append([shape] + [spread((r[k + "_ns"] / 1e6 for r in times), 3)
                             for k in ("selection", "review", "first", "execution", "refresh", "fresh")]
                  + [sum(r["coalesced"] for r in times)])
        order.append([shape] + [spread(v[2] for pair, v in zip(group, values)
                                       if pair[0]["order"] == first) for first in LEGS]
                     + [spread((r["polls"] for r in times), 0)])
        for side, leg in enumerate(LEGS):
            usage = [pair[side]["usage"] for pair in group]
            fds, = [r["usage"]["fds"] for r in legs if r["kind"] == "fds"
                    and r["shape"] == shape and r["leg"] == leg]
            resources.append([f"{shape} / {leg}", spread(r["user_us"] / 1000 for r in usage),
                              spread(r["system_us"] / 1000 for r in usage),
                              spread(r["rss_bytes"] / 2**20 for r in usage),
                              fds["peak"] or "unobserved", fds["samples"]])
        passes = [r for r in profiles if r["shape"] == shape]
        details.append([shape] + [spread((r[k] / 1e6 for r in passes), 3)
                                  for k in ("selection_ns", "prepare_ns", "executor_ns")])
        for k in PHASES + ("other",):
            amounts = [(r["phases"][k] if k != "other" else
                        r["executor_ns"] - sum(r["phases"][f] for f in PHASES)) for r in passes]
            shares.append([shape, k.removesuffix("_ns"), spread((v / 1e6 for v in amounts), 3),
                           spread((100 * v / r["executor_ns"] for r, v in zip(passes, amounts)), 1)])
        for k in FILE_CHECKS + (("first_stat_ns",) if mac else ()):
            nested.append([shape, k.removesuffix("_ns"),
                           spread((r["phases"][k] / 1e6 for r in passes), 3),
                           spread((100 * r["phases"][k] / r["executor_ns"] for r in passes), 1)])
        base = median(v[0] for v in values)
        metadata = estimate(base, passes, "checked_entry_ns")
        stat = estimate(base, passes, "first_stat_ns") if mac else None
        opens = estimate(base, passes, "open_parent_ns")
        savings.append([shape, f"{base:.2f}", f"{metadata:.2f}",
                        f"{stat:.2f}" if mac else "—", f"{stat / 2:.2f}" if mac else "—",
                        f"{opens:.2f}", f"{opens * .10:.2f}", f"{base / 2:.2f}"])

    table(out, ["Shape", "Entries", "Pairs", "Sweep ms", "rm ms", "Ratio", "Sweep − rm ms",
                "Sweep entries/s", "rm entries/s"], main)
    out.extend(["### PTY intervals in milliseconds", ""])
    table(out, ["Shape", "Select", "Review", "First ≤", "Report", "After report",
                "Enter to fresh", "Same read"], ui)
    table(out, ["Shape", "Sweep first ratio", "rm first ratio", "First-leaf probes"], order)
    out.extend(["### Child lifetime resources", ""])
    table(out, ["Shape / process", "User ms", "System ms", "Peak RSS MiB",
                "Sampled peak FDs", "Samples"], resources)
    out.extend(["### Separate native diagnostics in milliseconds", ""])
    table(out, ["Shape", "Accounting", "Preparation", "Executor"], details)
    table(out, ["Shape", "Phase", "Time ms", "Executor share %"], shares)
    out.extend(["The following timers are nested in ordinary file binding. On macOS "
                "first_stat is inside checked_entry. Shares still use the whole executor.", ""])
    table(out, ["Shape", "File check", "Time ms", "Executor share %"], nested)
    out.extend(["### Conditional budgets in milliseconds", "",
                "Scale median report time by the median diagnostic phase fraction. "
                "Full phase columns are optimistic limits under that model. The 50% and 10% "
                "columns are sensitivity examples. Linux has no separate first stat. "
                "No variant was run.", ""])
    table(out, ["Shape", "Report", "Checked entry", "First stat", "50% of stat",
                "Parent open", "10% of open", "Needed for 2×"], savings)
    return out


def render(campaigns):
    out = ["# PERF.6a tables", "",
           "Every spread is the median (minimum–maximum). Throughput, ratios and signed time "
           "differences are computed per pair before aggregation. First absence is an upper "
           "bound inside execution. Refresh can overlap the report. Same read counts coalesced "
           "observations. See the [method and decisions](README.md).", ""]
    for rows in campaigns:
        out.extend(section(rows))
    return "\n".join(out)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("files", nargs="+", type=Path)
    args = parser.parse_args()
    try:
        print(render(read(path) for path in args.files), end="")
    except (ValueError, KeyError, TypeError, IndexError) as exc:
        parser.error(f"invalid evidence ({exc})")
