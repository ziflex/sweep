#!/usr/bin/env python3
"""Negative controls for measure.py. Needs neither root nor Sweep: stand-ins
report prepared scans, each wrong in one way that must reject the whole run."""

import contextlib
import copy
import io
import json
import os
from pathlib import Path
import signal
import sys
import tempfile
import unittest
from unittest.mock import patch

import measure

HOME = "/work/home"
ROOTS = ["/", "/data"]
SCANNED = 15 + 5 + 9
EVERY_ROW = SCANNED + 5 + 9


def walked(paths, counts):
    """What the independent walk finds: every root readable, numbered in order."""
    roots = {p: dict(status="scanned", identity=[1, 10 + i, 20 + i], readable=True)
             for i, p in enumerate(paths)}
    return dict(roots=roots, counts=list(counts))


class Machine:
    """A stand-in for the programs, the walk and the mounts. Correct until a
    test changes it."""

    def __init__(self):
        self.plan = list(ROOTS)
        defaults = [p.replace("~", HOME, 1) for p in measure.DEFAULTS.values()]
        present = {f"{HOME}/.cache", "/tmp", "/var/tmp"}
        self.walks = {
            "default": walked(defaults, (30, 3000, 0)),
            "home": walked([HOME], (200, 20000, 0)),
            "full": walked(ROOTS, (400, 40000, 7)),
        }

        for path in defaults:
            if path not in present:
                self.walks["default"]["roots"][path] = dict(status="missing")

        self.calls = []
        self.identified = 0
        self.edit = lambda scope, report: None
        self.edit_refresh = lambda evidence: None
        self.last_walk = lambda scope, walk: None
        self.replaced = lambda path, count: False
        self.interrupted_code = measure.INTERRUPTED

    def planned(self):
        return list(self.plan)

    def preview(self):
        return (0.002, 0.001, 0.001, 1 << 20)

    def scope(self, roots):
        return {tuple(w["roots"]): s for s, w in self.walks.items()}[tuple(roots)]

    def reference(self, roots):
        scope = self.scope(roots)
        walk = copy.deepcopy(self.walks[scope])

        if self.calls:
            self.last_walk(scope, walk)

        return walk

    def identify(self, path):
        self.identified += 1

        if self.replaced(path, self.identified):
            return [9, 9, 9]

        for walk in self.walks.values():
            if path in walk["roots"]:
                return walk["roots"][path].get("identity")

        return None

    def scan(self, arguments, expect=(0,), interrupt_after=None):
        self.calls.append(arguments)
        scope = {(): "default", ("--home",): "home"}.get(tuple(arguments), "full")
        walk = self.walks[scope]
        entries, unique, unreadable = walk["counts"]
        stopped = interrupt_after is not None
        report = dict(
            scan=dict(entries=entries, interrupted=stopped),
            totals=dict(unique_bytes=unique, unreadable=unreadable),
            roots=[dict(requested=p, status=r["status"], entry=dict(state="scanned"))
                   for p, r in walk["roots"].items() if r["status"] != "missing"])

        if scope == "default":
            report["targets_not_present"] = [
                t for t, p in measure.DEFAULTS.items()
                if walk["roots"][p.replace("~", HOME, 1)]["status"] == "missing"]

        self.edit(scope, report)
        return (0.4, 1.0, 0.5, 1 << 26), report, self.interrupted_code if stopped else 0

    def refresh(self):
        full = self.walks["full"]
        entries, unique, unreadable = full["counts"]
        one = dict(
            interrupted=False, as_planned=True, withheld=[], changed=[], uncertain=[],
            figures=dict(entries=entries, unique_bytes=unique, unreadable=unreadable),
            roots=[dict(path=p, status=r["status"], state="scanned", device=r["identity"][0],
                        inode=r["identity"][1],
                        figures={} if r["status"] == "scanned" else None)
                   for p, r in full["roots"].items()])
        evidence = dict(
            plan=dict(roots=[dict(path=p, device=r["identity"][0], inode=r["identity"][1],
                                  mount=r["identity"][2]) for p, r in full["roots"].items()]),
            passes=[one, copy.deepcopy(one)], exit_code=0)
        self.edit_refresh(evidence)
        return (0.8, 2.0, 1.0, 1 << 27), evidence

    def measure(self):
        return measure.measure("case", self, HOME, ROOTS, forget=lambda: None,
                               identify=self.identify)


SECTIONS = ("plan", "pass 1", "pass 2")


def section(evidence, name):
    """The records of the plan or of one pass."""
    if name == "plan":
        return evidence["plan"]["roots"]

    return evidence["passes"][int(name.split()[1]) - 1]["roots"]


def repeated():
    """A refresh with one record too many, in each section and in each way.
    The figures of the passes stay correct."""
    def identical(records):
        records.append(copy.deepcopy(records[1]))

    def conflicting(records):
        records.append(dict(records[1], inode=99))

    def conflicting_first(records):
        records.insert(1, dict(records[1], inode=99))

    for name in SECTIONS:
        for edit in (identical, conflicting, conflicting_first):
            machine = Machine()
            machine.edit_refresh = lambda e, name=name, edit=edit: edit(section(e, name))
            yield name, edit.__name__, machine


class Accepted(unittest.TestCase):
    def test_a_correct_machine_yields_every_row(self):
        rows = Machine().measure()
        self.assertEqual(len(rows), EVERY_ROW)
        refresh = [r for r in rows if r[3] == "scan twice"]
        self.assertEqual({r[8:] for r in refresh}, {(400, 40000, 7)})

    def test_an_alias_and_a_nested_target_are_no_error(self):
        machine = Machine()
        roots = machine.walks["default"]["roots"]
        roots[f"{HOME}/.yarn"] = dict(status="duplicate", identity=[1, 10, 20])
        roots[f"{HOME}/.cache/pip"] = dict(status="covered", identity=[1, 50, 20], readable=True)
        self.assertEqual(len(machine.measure()), EVERY_ROW)

    def test_two_paths_of_one_directory_are_two_records(self):
        machine = Machine()
        roots = machine.walks["full"]["roots"]
        roots["/again"] = dict(status="duplicate", identity=[1, 11, 22])
        roots["/part"] = dict(status="covered", identity=[1, 12, 23], readable=True)
        _, evidence = machine.refresh()
        self.assertEqual([len(section(evidence, name)) for name in SECTIONS], [4, 4, 4])
        measure.check_refresh(evidence, machine.walks["full"])

    def test_a_path_outside_utf_8(self):
        machine = Machine()
        roots = machine.walks["full"]["roots"]
        roots[os.fsdecode(b"/\xff")] = dict(status="scanned", identity=[1, 12, 22])
        _, evidence = machine.refresh()

        for name in SECTIONS:
            section(evidence, name)[-1]["path"] = list(b"/\xff")

        measure.check_refresh(evidence, machine.walks["full"])

        for name in SECTIONS:
            again = copy.deepcopy(evidence)
            section(again, name).append(section(again, name)[-1])

            with self.assertRaisesRegex(measure.Rejected, f"^refresh, {name}: .* is listed twice"):
                measure.check_refresh(again, machine.walks["full"])


class Rejections(unittest.TestCase):
    def rejects(self, machine, text):
        with self.assertRaisesRegex(measure.Rejected, text):
            machine.measure()

        return machine

    def test_an_empty_plan_never_reaches_the_scanner(self):
        machine = Machine()
        machine.plan = []
        self.assertEqual(self.rejects(machine, "the plan is empty").calls, [])

    def test_a_plan_other_than_the_intended_scope(self):
        for plan, text in ((["/"], r"dropped \['/data'\]"),
                           (["/", "/data", "/usb"], r"extra \['/usb'\]"),
                           (["/", "/other"], "dropped"),
                           (["/", "/data", "/data"], "not the intended scope")):
            with self.subTest(plan=plan):
                machine = Machine()
                machine.plan = plan
                self.assertEqual(self.rejects(machine, text).calls, [])

    def test_a_planned_root_that_cannot_be_read(self):
        for root, text in ((dict(status="inaccessible"), "not readable"),
                           (dict(status="scanned", identity=[1, 11, 21], readable=False),
                            "not readable"),
                           (dict(status="missing"), "/data is missing"),
                           (dict(status="duplicate", identity=[1, 10, 20]), "is duplicate"),
                           (dict(status="covered", identity=[1, 11, 20], readable=True),
                            "is covered")):
            with self.subTest(root=root):
                machine = Machine()
                machine.walks["full"]["roots"]["/data"] = root
                self.assertEqual(self.rejects(machine, text).calls, [])

    def test_a_scan_with_other_roots_and_the_same_counts(self):
        def drop(report):
            report["roots"].pop()

        def add(report):
            report["roots"].append(dict(requested="/usb", status="scanned",
                                        entry=dict(state="scanned")))

        def repeat(report):
            report["roots"].append(report["roots"][-1])

        def deny(report):
            report["roots"][-1] = dict(requested="/data", status="inaccessible")

        def skip(report):
            report["roots"][-1]["entry"]["state"] = "unreadable"

        for edit in (drop, add, repeat, deny, skip):
            with self.subTest(edit=edit.__name__):
                machine = Machine()
                machine.edit = lambda scope, r, edit=edit: scope == "full" and edit(r)
                self.rejects(machine, "^full: ")

    def test_a_scan_with_other_figures(self):
        for part, name in (("scan", "entries"), ("totals", "unique_bytes"),
                           ("totals", "unreadable")):
            for scope in measure.SCOPES:
                with self.subTest(name=name, scope=scope):
                    machine = Machine()

                    def edit(found, report, part=part, name=name, scope=scope):
                        if found == scope:
                            report[part][name] += 1

                    machine.edit = edit
                    self.rejects(machine, f"^{scope}: scanned")

    def test_an_unexpected_interruption_of_a_scan(self):
        machine = Machine()

        def edit(scope, report):
            report["scan"]["interrupted"] = True

        machine.edit = edit
        self.rejects(machine, "was interrupted")

    def test_a_default_target_that_appears_or_goes(self):
        machine = Machine()
        machine.edit = lambda scope, r: scope == "default" and r["targets_not_present"].pop()
        self.rejects(machine, "other targets are absent")

        # A target absent for the walk, but read by Sweep.
        machine = Machine()
        machine.edit = lambda scope, r: scope == "default" and r["roots"].append(
            dict(requested=f"{HOME}/.npm", status="scanned", entry=dict(state="scanned")))
        self.rejects(machine, "^default: read")

    def test_a_root_replaced_around_a_scan(self):
        for count in (1, 2, 60, 250):
            with self.subTest(count=count):
                machine = Machine()
                machine.replaced = lambda path, n, count=count: n >= count and path in ROOTS
                self.rejects(machine, "a root was replaced")

    def test_the_last_walk_differs(self):
        for scope in measure.SCOPES:
            with self.subTest(scope=scope):
                machine = Machine()

                def edit(found, walk, scope=scope):
                    if found == scope:
                        walk["counts"][1] += 512

                machine.last_walk = edit
                self.rejects(machine, f"^{scope}: the filesystem changed")

    def test_either_pass_of_a_refresh(self):
        def entries(one):
            one["figures"]["entries"] += 1

        def size(one):
            one["figures"]["unique_bytes"] -= 512

        def unreadable(one):
            one["figures"]["unreadable"] = 0

        def interrupted(one):
            one["interrupted"] = True

        def withheld(one):
            one.update(as_planned=False, withheld=["/data"])

        def uncertain(one):
            one.update(as_planned=False, uncertain=["/data"])

        def dropped(one):
            one["roots"].pop()

        def other(one):
            one["roots"][1]["inode"] = 99

        def unread(one):
            one["roots"][1]["state"] = "unreadable"

        def covered(one):
            one["roots"][1].update(status="covered", figures=None)

        def duplicate(one):
            one["roots"][1].update(status="duplicate", figures=None)

        for number in (1, 2):
            for edit in (entries, size, unreadable, interrupted, withheld, uncertain, dropped,
                         other, unread, covered, duplicate):
                with self.subTest(number=number, edit=edit.__name__):
                    machine = Machine()
                    machine.edit_refresh = (
                        lambda e, edit=edit, number=number: edit(e["passes"][number - 1]))
                    self.rejects(machine, f"^refresh, pass {number}")

    def test_an_alias_the_walk_does_not_know(self):
        # The walk found an alias of one kind. Another kind, a tree of its own
        # and figures for a shared directory are all wrong.
        def scanned(one):
            one["roots"][2].update(status="scanned", figures={})

        def other_kind(one):
            one["roots"][2]["status"] = "covered"

        def counted_again(one):
            one["roots"][2]["figures"] = {}

        def unread(one):
            one["roots"][2]["state"] = "unreadable"

        for number in (1, 2):
            for edit in (scanned, other_kind, counted_again, unread):
                with self.subTest(number=number, edit=edit.__name__):
                    machine = Machine()
                    machine.walks["full"]["roots"]["/again"] = dict(
                        status="duplicate", identity=[1, 11, 22])
                    _, evidence = machine.refresh()
                    edit(evidence["passes"][number - 1])

                    with self.assertRaisesRegex(measure.Rejected, f"^refresh, pass {number}: read"):
                        measure.check_refresh(evidence, machine.walks["full"])

    def test_a_refresh_of_another_plan_or_with_one_pass(self):
        def moved(evidence):
            evidence["plan"]["roots"][1]["mount"] = 99

        def dropped(evidence):
            evidence["plan"]["roots"].pop()

        def single(evidence):
            evidence["passes"].pop()

        def failed(evidence):
            evidence["exit_code"] = 1

        for edit in (moved, dropped, single, failed):
            with self.subTest(edit=edit.__name__):
                machine = Machine()
                machine.edit_refresh = edit
                self.rejects(machine, "^refresh: ")

    def test_cancellation_trials(self):
        # Every scan ends before the interrupt arrives.
        machine = Machine()
        machine.interrupted_code = 0
        machine.edit = lambda scope, r: r["scan"].update(interrupted=False)
        self.rejects(machine, "too few scans were still running")

        machine = Machine()
        machine.interrupted_code = 0
        self.rejects(machine, "contradicts the report")


class Published(unittest.TestCase):
    """The script as it is started, up to the file it writes."""

    def run_main(self, machine, file, *more, forget=lambda: None):
        arguments = ["measure.py", "--bin", "/bin", "--home", HOME, "--uid", "1000", "--case", "c",
                     "--append", str(file), *more]

        for root in ROOTS:
            arguments += ["--root", root]

        with patch.object(sys, "argv", arguments), \
                patch.object(measure.os, "geteuid", lambda: 0), \
                patch.object(measure, "Runner", lambda *_: machine), \
                patch.object(measure.measure, "__defaults__", (forget, machine.identify)), \
                contextlib.redirect_stdout(io.StringIO()) as out:
            measure.main()

        return out.getvalue()

    def test_a_rejected_run_leaves_the_samples_alone(self):
        with tempfile.TemporaryDirectory() as d:
            file = Path(d) / "trials.tsv"
            self.assertIn("| warm | full | scan twice |", self.run_main(Machine(), file))
            before = file.read_text()
            self.assertEqual(len(before.splitlines()), 1 + EVERY_ROW)
            self.assertNotIn("/", before.replace("cancel at", ""))

            # The last thing that can go wrong, after every sample was taken.
            machine = Machine()
            machine.last_walk = lambda scope, walk: walk["counts"].reverse()

            with self.assertRaises(SystemExit) as stop:
                self.run_main(machine, file)

            self.assertIn("rejected, nothing written", stop.exception.code)
            self.assertEqual(file.read_text(), before)

    def test_warm_runs_alone_leave_the_cache_alone(self):
        forgotten = []

        with tempfile.TemporaryDirectory() as d:
            file = Path(d) / "trials.tsv"
            self.run_main(Machine(), file, "--warm-only", forget=lambda: forgotten.append(1))
            caches = [line.split("\t")[1] for line in file.read_text().splitlines()[1:]]
            self.assertEqual((caches, forgotten), (["warm"] * (EVERY_ROW - 9), []))
            self.run_main(Machine(), file, forget=lambda: forgotten.append(1))
            self.assertEqual(len(forgotten), 9)

    def test_a_repeated_record_is_never_published(self):
        for name, edit, machine in repeated():
            with self.subTest(section=name, edit=edit), tempfile.TemporaryDirectory() as d:
                file = Path(d) / "trials.tsv"

                with self.assertRaises(SystemExit) as stop:
                    self.run_main(machine, file)

                self.assertEqual(
                    stop.exception.code,
                    f"rejected, nothing written: refresh, {name}: '/data' is listed twice")
                self.assertFalse(file.exists())


class Processes(unittest.TestCase):
    """The supervised child processes, with stand-in programs."""

    def programs(self, directory, body):
        for name in ("sweep", "full_scan"):
            file = Path(directory) / name
            file.write_text(f"#!{sys.executable}\n{body}")
            file.chmod(0o755)

        return measure.Runner(directory, HOME, None)

    def test_an_interrupted_refresh_is_no_sample(self):
        body = "import sys\nprint('{\"passes\": []}')\nsys.exit(130 if '--rescan' in sys.argv else 3)\n"

        with tempfile.TemporaryDirectory() as d:
            runner = self.programs(d, body)

            with self.assertRaisesRegex(measure.Rejected, r"full_scan was interrupted \(exit code 130\)"):
                runner.refresh()

            with self.assertRaisesRegex(measure.Rejected, r"full_scan failed \(exit code 3\)"):
                runner.planned()

    def test_paths_keep_every_byte(self):
        with tempfile.TemporaryDirectory() as d:
            runner = self.programs(d, "import os\nos.write(1, b'/a b\\0/n\\nl\\0/\\xff\\0')\n")
            self.assertEqual(runner.planned(), ["/a b", "/n\nl", os.fsdecode(b"/\xff")])

    def test_an_interrupt_reaches_the_child(self):
        # The child says that it is ready by stopping itself, and holds the
        # signal back until it waits for it. Nothing depends on timing.
        body = ("import os, signal, sys\n"
                "signal.pthread_sigmask(signal.SIG_BLOCK, [signal.SIGINT])\n"
                "os.kill(os.getpid(), signal.SIGSTOP)\nsignal.sigwait([signal.SIGINT])\n"
                "print('{\"scan\": {\"interrupted\": true}}')\nsys.exit(130)\n")

        def until_ready(_):
            pid, status = os.waitpid(-1, os.WUNTRACED)
            self.assertTrue(os.WIFSTOPPED(status))
            os.kill(pid, signal.SIGCONT)

        with tempfile.TemporaryDirectory() as d, \
                patch.object(measure.time, "sleep", until_ready):
            _, report, code = self.programs(d, body).scan([], expect=(0, 130), interrupt_after=1)
            self.assertEqual((report["scan"]["interrupted"], code), (True, 130))


@unittest.skipUnless(sys.platform == "linux", "the walk reads /proc")
class Walk(unittest.TestCase):
    def test_outcomes_and_counts(self):
        with tempfile.TemporaryDirectory() as d:
            base = Path(d).resolve()
            (base / "a/inner").mkdir(parents=True)
            (base / "a/one").write_bytes(b"x" * 9000)
            os.link(base / "a/one", base / "a/inner/two")
            (base / "b").mkdir()
            (base / "link").symlink_to("a")
            roots = [str(base / p) for p in ("a", "a/inner", "link/inner", "none", "b/../a", "b")]
            found = measure.Runner(d, HOME, None).reference(roots)
            self.assertEqual([r["status"] for r in found["roots"].values()],
                             ["scanned", "covered", "duplicate", "missing", "duplicate", "scanned"])
            # Below `a`: one, inner and two. `b` is empty.
            blocks = {p.stat().st_ino: p.stat().st_blocks * 512
                      for p in (base / "a", base / "a/one", base / "a/inner", base / "b")}
            self.assertEqual(found["counts"], [3, sum(blocks.values()), 0])
            self.assertEqual(found["roots"][roots[0]]["identity"], measure.mounted_at(roots[0]))
            self.assertIsNone(measure.mounted_at(roots[3]))

            if os.geteuid() == 0:
                self.skipTest("running as root, which bypasses permission checks")

            (base / "a/inner").chmod(0)
            denied = measure.Runner(d, HOME, None).reference(roots[:1] + roots[-1:])
            alone = measure.Runner(d, HOME, None).reference([roots[1]])
            (base / "a/inner").chmod(0o700)
            self.assertEqual(denied["counts"][2], 1)
            self.assertTrue(denied["roots"][roots[0]]["readable"])

            with self.assertRaisesRegex(measure.Rejected, "is not readable"):
                measure.check_reference("full", alone)


if __name__ == "__main__":
    unittest.main()
