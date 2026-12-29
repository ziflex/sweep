"""Offline controls. No test here starts a process or uses a native fixture."""
from copy import deepcopy
import hashlib
import json
from pathlib import Path
import signal
import subprocess
from tempfile import TemporaryDirectory
from statistics import median
import unittest
from unittest.mock import patch

import protocol
import run
import summary


def fixture():
    rows = [{
        "schema": 1, "reference": protocol.REFERENCE, "measured": "a" * 40,
        "system": "Linux", "filesystem": "ext4", "mode": "full",
        "workers": 2, "terminal": [120, 24], "shapes": {k: list(v) for k, v in protocol.SHAPES.items()},
        "cpus": 4, "ram_bytes": 2**32, "launcher": "/usr/bin/rm", "tool": "/usr/bin/rm",
        **{k: "b" * 64 for k in ("release_sha256", "test_sha256", "patch_sha256", "rm_sha256", "generator_sha256")},
        **{k: "test" for k in ("architecture", "os", "vm", "kernel", "cargo", "rustc",
                               "cpu", "python", "started", "tool_version")},
    }]
    for slot in protocol.plan():
        files, dirs, survivors = protocol.SHAPES.get(slot["shape"], (12, 1, 1))
        n = files + dirs
        sweep = slot["leg"] == "sweep"
        usage = {"landlock": 3, "user_us": 0, "system_us": 10, "rss_bytes": 2**20,
                 "invocation_ns": 100000000 if sweep else 1000000,
                 "fds": {"peak": 8, "samples": 1} if slot["kind"] == "fds" else None}
        if not sweep and slot["kind"] == "control":
            usage["tool_version"] = "rm (test)"
        pty = {"confirmed": n, "selection_ns": 100, "review_ns": 100, "first_ns": 30,
               "execution_ns": 4000000, "refresh_ns": 500000, "fresh_ns": 4500000,
               "coalesced": False, "polls": 1}
        rows.append({**slot, "load": [1, 2, 3], "started": "test", "measured": rows[0]["measured"],
                     "usage": usage, "pty": pty if sweep else None,
                     "verified": n, "survivors": survivors, "exit": 0, "control": True,
                     "confined": True, "restored": True, "sentinel": True})
    rows.append({"diagnostic_patch_sha256": "c" * 64})
    for i in range(1, 4):
        for shape, (files, dirs, _) in protocol.SHAPES.items():
            rows.append({"shape": shape, "trial": i, "verified": files + dirs,
                         "prepare_ns": 100, "executor_ns": 10000, "selection_ns": 100,
                         "phases": {"files": files, "listings": 2 * dirs, "calls": files + dirs,
                                    **{k: 1000 for k in protocol.PHASES + protocol.FILE_CHECKS},
                                    "binding_ns": 6000}})
    return rows + [{"complete": "test"}]


class Summary(unittest.TestCase):
    def setUp(self):
        self.rows = fixture()
        self.first = next(i for i, r in enumerate(self.rows) if r.get("kind") == "primary")

    def test_valid_and_deterministic(self):
        output = summary.render([self.rows])
        self.assertEqual(output, summary.render([deepcopy(self.rows)]))
        self.assertIn("mixed | 10134 | 6 | 4.00 (4.00–4.00)", output)
        self.assertIn("mixed | 4.00 | 0.40 | — | — | 0.40 | 0.04 | 2.00", output)
        self.assertIn("2,533,500", output)
        self.assertIn("10,134,000", output)

    def test_nested_mac_stat_not_counted_twice(self):
        self.rows[0].update(system="Darwin", filesystem="apfs", launcher="/bin/rm",
                            tool="/bin/rm", architecture="arm64")
        for row in self.rows[1:-1]:
            if "phases" in row:
                row["phases"]["first_stat_ns"] = 600
            if "usage" in row:
                row["usage"]["landlock"] = None
                if row["shape"] == "links":
                    row["verified"] = 12
                    if row["pty"]:
                        row["pty"]["confirmed"] = 12
        output = summary.render([self.rows])
        self.assertIn("mixed | 4.00 | 0.40 | 0.24 | 0.12 | 0.40 | 0.04 | 2.00", output)
        self.assertIn("mixed | other | 0.001 (0.001–0.001) | 10.0", output)
        self.rows[-2]["phases"]["first_stat_ns"] = 1001
        with self.assertRaises(ValueError):
            summary.validate(self.rows)

    def test_fixed_entry_point_and_resolved_system_tool(self):
        header = self.rows[0]
        protocol.verify_header(dict(header, tool="/usr/bin/gnurm"))
        for bad in (dict(header, launcher="/usr/bin/gnurm"), dict(header, tool="/tmp/rm"),
                    dict(header, launcher="rm"), dict(header, tool="/usr/bin/other")):
            with self.assertRaises(ValueError):
                protocol.verify_header(bad)

    def test_round_only_after_the_median(self):
        group = summary.pairs(summary.validate(self.rows)[0], "wide")
        for (_, rm), us in zip(group, [100000, 100000, 742632, 764278, 900000, 900000]):
            rm["usage"].update(system_us=us, invocation_ns=10**9)
        self.assertIn("753.46 (100.00–900.00)", summary.render([self.rows]))

    def test_pair_before_aggregation(self):
        legs, _ = summary.validate(self.rows)
        group = summary.pairs(legs, "mixed")
        self.assertEqual([p[0]["order"] for p in group], ["rm", "sweep"] * 3)
        for (a, b), t, r in zip(group, [5, 12, 6] * 2, [1, 3, 4] * 2):
            a["pty"]["execution_ns"] = t * 10**6
            a["pty"]["fresh_ns"] = t * 10**6 + 500000
            b["usage"]["invocation_ns"] = r * 10**6
        stats = [summary.comparison(pair) for pair in group]
        self.assertEqual(median(t[2] for t in stats), 4)
        # Both paired medians are 4. Ratio and difference of medians are 2 and 3.
        self.assertEqual(median(t[3] for t in stats), 4)
        self.assertEqual(stats[1][2], 4)
        self.rows[3]["pty"].update(execution_ns=85000000, fresh_ns=85500000)
        self.assertIn("4.00 (1.50–5.00) | 4.00 (2.00–9.00)", summary.render([self.rows]))

    def test_missing_extra_duplicate_and_reordered_legs(self):
        i = self.first
        for replace in ([], [self.rows[i]] * 2, [self.rows[i+1]], [self.rows[i+2]]):
            with self.assertRaises(ValueError):
                summary.validate(self.rows[:i] + replace + self.rows[i+1:])
        with self.assertRaises(ValueError):
            json.loads('{"exit":1,"exit":0}', object_pairs_hook=summary.unique)

    def test_bad_membership_or_controls(self):
        for key, bad in (("shape", "wide"), ("verified", 10000), ("survivors", 2),
                         ("measured", "1" * 40), ("pair", "mixed-primary-2"), ("exit", 1),
                         ("sentinel", False), ("control", 1), ("confined", False),
                         ("restored", False), ("order", "sweep"), ("load", [0, 0, float("nan")])):
            with self.subTest(key=key), self.assertRaises(ValueError):
                rows = deepcopy(self.rows)
                rows[self.first][key] = bad
                summary.validate(rows)

    def test_impossible_times_or_receipt(self):
        for key, bad in (("first_ns", 4000001), ("selection_ns", 0), ("review_ns", True),
                         ("execution_ns", -1), ("fresh_ns", 4000000), ("confirmed", 100),
                         ("coalesced", 0), ("polls", 0)):
            with self.subTest(key=key), self.assertRaises(ValueError):
                rows = deepcopy(self.rows)
                rows[self.first+1]["pty"][key] = bad
                summary.validate(rows)
        self.rows[self.first+1]["pty"].update(coalesced=True, refresh_ns=0, fresh_ns=4000000)
        summary.validate(self.rows)

    def test_reference_usage_and_sampling(self):
        for key, bad in (("invocation_ns", 0), ("system_us", -1), ("rss_bytes", None),
                         ("landlock", 2), ("landlock", 4), ("fds", {"peak": 1, "samples": 1})):
            with self.subTest(key=key), self.assertRaises(ValueError):
                rows = deepcopy(self.rows)
                rows[self.first]["usage"][key] = bad
                summary.validate(rows)

    def test_entire_contended_campaign_is_retained_and_excluded(self):
        def line(row):
            return json.dumps(row).encode() + b"\n"

        raw = b"".join(map(line, self.rows))
        note = {"excluded": "competing-builds", "raw_sha256": hashlib.sha256(raw).hexdigest()}
        with TemporaryDirectory() as tmp:
            path = Path(tmp, "run.jsonl")
            path.write_bytes(raw + line(note))
            rows = summary.read(path)
            output = summary.render([rows])
            self.assertIn("Excluded all 36 pairs", output)
            self.assertNotIn("entries/s", output)
            other = rows[:-1] + [dict(note, excluded="competing-tests")]
            self.assertIn("Other tests overlapped", summary.render([other]))
            self.assertNotIn("entries/s", summary.render([other]))
            with self.assertRaises(ValueError):
                summary.render([rows[:-1] + [dict(note, excluded="unknown")]])
            with self.assertRaises(ValueError):
                summary.validate(rows)
            with self.assertRaises(ValueError):
                summary.render([rows[:3] + rows[4:]])
            path.write_bytes(b" " + raw + line(note))
            with self.assertRaises(ValueError):
                summary.read(path)

    def test_errors_keep_independent_results_but_no_private_output(self):
        self.assertEqual(protocol.reason(ValueError("private text")), "ValueError")
        with self.assertRaises(protocol.CheckFailed) as error:
            protocol.require(False, "wrong counts")
        self.assertEqual(protocol.reason(error.exception), "wrong counts")
        slot = next(protocol.plan())
        for name in ("terminal restoration", "outside sentinel", "survivors", "grant proof"):
            audit = {"failure": "confirmation and receipt, " + name + ", removed roots",
                     "checks": {"confirmation and receipt": False, name: False,
                                "removed roots": None, "cleanup": True},
                     "launcher_exit": 101, "child_exit": 9}
            out = "private text\nPERF6A_FAILED " + json.dumps(audit) + "\nprivate error"
            with patch.object(run, "supervise", return_value=(out, 101, None)):
                row = run.leg(None, slot)
            self.assertEqual(row["child_exit"], 9)
            self.assertEqual(row["launcher_exit"], 101)
            self.assertEqual(row["checks"], audit["checks"])
            self.assertNotIn("private", json.dumps(row))
            result = summary.render([[self.rows[0], row, {"stopped": slot["pair"]}]])
            self.assertIn(audit["failure"], result)
            self.assertNotIn("entries/s", result)
            with self.assertRaises(ValueError):
                run.failure_record(out.replace(name, "private text"), 101, None)

    def test_interrupt_waits_for_owner_and_never_accepts_the_leg(self):
        handlers = {}

        def install(sig, handler):
            previous = handlers.get(sig)
            handlers[sig] = handler
            return previous

        def communicate(timeout):
            if not owner.send_signal.called:
                handlers[signal.SIGINT](signal.SIGINT, None)
                raise subprocess.TimeoutExpired("test", timeout)
            return 'PERF6A {}\n1 passed', None

        with patch.object(run.signal, "signal", install), patch.object(run.subprocess, "Popen") as popen:
            owner = popen.return_value.__enter__.return_value
            owner.communicate.side_effect = communicate
            owner.returncode = 0
            row = run.leg(None, next(protocol.plan()))
        owner.send_signal.assert_called_once_with(signal.SIGINT)
        self.assertEqual(owner.communicate.call_count, 2)
        self.assertEqual(row["failure"], "interrupted")
        self.assertEqual(row["signal"], signal.SIGINT)
        self.assertFalse(any(handlers.values()))

    def test_profile_and_completeness(self):
        for key, bad in (("listings", 1), ("files", 0), ("unlinkat_ns", 10000),
                         ("binding_ns", 4999), ("paths_ns", -1), ("open_parent_ns", 3000)):
            with self.assertRaises(ValueError):
                rows = deepcopy(self.rows)
                rows[-2]["phases"][key] = bad
                summary.validate(rows)
        with self.assertRaises(ValueError):
            summary.validate(self.rows[:-1])
        partial = self.rows[:self.first+1] + [{"failure": "first control failed"},
                                             {"stopped": "mixed", "reason": "ValueError"}]
        output = summary.render([partial])
        self.assertIn("first control failed", output)
        self.assertNotIn("entries/s", output)

    def test_separate_mount_timer(self):
        _, passes = summary.validate(self.rows)
        header = dict(self.rows[0], mode="mount-timer", measured=protocol.MEASURED)
        for row in passes:
            p = row["phases"]
            p.update(mount_checks=p["files"], mount_verify_ns=900)
        timers = {"diagnostic_patch_sha256": "c" * 64, "mount_patch_sha256": "e" * 64}
        rows = [header, timers, *passes, {"landlock": 8, "confined": True}, self.rows[-1]]
        output = summary.render([rows])
        self.assertIn("9.0 (9.0–9.0) | 15.0 (15.0–15.0)", output)
        self.assertNotIn("entries/s", output)
        with self.assertRaises(ValueError):
            summary.validate(self.rows)  # Reject extra timers in the original measurements.
        for i, changes in [(0, {"measured": "a" * 40}), (-2, {"landlock": 2}),
                           (-2, {"confined": False}), (1, {"mount_patch_sha256": "x"})]:
            bad = deepcopy(rows)
            bad[i].update(changes)
            with self.assertRaises(ValueError):
                summary.render([bad])
        for key, value in [("mount_checks", 9999), ("mount_verify_ns", 1001)]:
            bad = deepcopy(rows)
            bad[2]["phases"][key] = value
            with self.assertRaises(ValueError):
                summary.render([bad])


if __name__ == "__main__":
    unittest.main()
