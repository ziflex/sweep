"""Negative controls for the Sweep and gdu benchmark. Needs neither tool:
stand-ins print prepared reports about small temporary trees."""

import contextlib
import copy
import io
import json
import os
from pathlib import Path
import shlex
import struct
import sys
import tempfile
import unittest
from unittest.mock import patch

import bench_gdu


SWEEP_CLEAN = dict(unreadable=0, not_scanned=0, skipped=0, warnings=0, errors=0, lower_bound=False)


def plant(root):
    """Nested directories, an empty one, a sparse file and three hard links."""
    (root / "a" / "b").mkdir(parents=True)
    (root / "empty").mkdir()
    (root / "a" / "file").write_bytes(b"x" * 5000)
    (root / "a" / "b" / "one").write_bytes(b"y" * 9000)
    os.link(root / "a" / "b" / "one", root / "a" / "two")
    os.link(root / "a" / "b" / "one", root / "three")
    with open(root / "sparse", "wb") as f:
        f.write(b"head")
        f.truncate(1 << 20)
    os.sync()


def children(ref, rel):
    return [p for p in sorted(ref.entries) if p and p.rpartition("/")[0] == rel]


def sweep_report(ref):
    def entry(rel):
        kind, allocated = ref.entries[rel]
        return dict(name=rel.rpartition("/")[2] or "/root", kind=kind, state="scanned", complete=True,
                    allocated_bytes=allocated, children=[entry(p) for p in children(ref, rel)])

    totals = dict(SWEEP_CLEAN, unique_bytes=ref.unique, files=ref.counts["file"], dirs=ref.counts["dir"] - 1,
                  symlinks=0, others=ref.counts["other"])
    return dict(schema_version=1, kind="scan", scan=dict(complete=True, interrupted=False, workers=3),
                totals=totals, roots=[dict(status="scanned", entry=entry(""))], issues=dict(total=0))


def gdu_report(ref):
    def item(rel):
        kind, allocated = ref.entries[rel]
        info = dict(name=rel.rpartition("/")[2] or "/root", dsize=allocated)
        if kind != "dir":
            return info
        return [info, *(item(p) for p in children(ref, rel))]

    top = item("")
    top[0]["gdu_dsize"] = ref.unique
    return [1, 2, dict(progname="gdu"), top]


def encode(doc):
    return json.dumps(doc).encode()


def named(item, name):
    """The entry called `name` in a gdu export, and the list that holds it."""
    for child in item[1:]:
        info = child[0] if isinstance(child, list) else child
        if info["name"] == name:
            return child, item
        if isinstance(child, list) and (found := named(child, name)):
            return found
    return None


class Fixture(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.base = Path(directory.name).resolve()
        self.root = self.base / "root"
        self.root.mkdir()
        plant(self.root)
        self.ref = bench_gdu.Reference(self.root)


class Checks(Fixture):
    def rejects(self, tool, output, pattern, mode="full"):
        with self.assertRaisesRegex(bench_gdu.Mismatch, pattern):
            bench_gdu.CHECKS[tool](mode, output, self.ref)

    def test_reference_counts_each_allocation_once(self):
        sizes = {rel: os.lstat(f"{self.root}{rel}").st_blocks * 512 for rel in self.ref.entries}
        self.assertEqual(self.ref.counts, {"dir": 4, "file": 5, "other": 0})
        self.assertEqual(self.ref.unique, sum(sizes.values()) - 2 * sizes["/three"])

    def test_agreeing_reports_pass(self):
        for mode in bench_gdu.MODES:
            self.assertEqual(bench_gdu.check_sweep(mode, encode(sweep_report(self.ref)), self.ref), self.ref.unique)
        self.assertEqual(bench_gdu.check_gdu("full", encode(gdu_report(self.ref)), self.ref), self.ref.unique)
        self.assertEqual(bench_gdu.check_gdu("summary", b"%d root\n" % self.ref.unique, self.ref), self.ref.unique)

    def test_sweep_disagreements(self):
        def scan(doc): doc["scan"]["complete"] = False
        def interrupted(doc): doc["scan"]["interrupted"] = True
        def skipped(doc): doc["totals"]["skipped"] = 1
        def lower(doc): doc["totals"]["lower_bound"] = True
        def issue(doc): doc["issues"]["total"] = 1
        def missing_root(doc): doc["roots"][0]["status"] = "missing"
        def count(doc): doc["totals"]["files"] += 1
        def links(doc): doc["totals"]["unique_bytes"] += self.ref.entries["/three"][1]
        for change, pattern in ((scan, "incomplete"), (interrupted, "incomplete"), (skipped, "skipped"),
                                (lower, "incomplete"), (issue, "incomplete"), (missing_root, "one scanned root"),
                                (count, "entry counts"), (links, "unique allocation")):
            doc = sweep_report(self.ref)
            change(doc)
            for mode in bench_gdu.MODES:
                with self.subTest(change=change.__name__, mode=mode):
                    self.rejects("sweep", encode(doc), pattern, mode)

    def test_sweep_tree_disagreements(self):
        def omitted(entry): entry["children_omitted"] = 1
        def missing(entry): entry["children"].pop()
        def twice(entry): entry["children"].append(entry["children"][0])
        def unread(entry): entry["children"][0]["state"] = "unreadable"
        def partial(entry): entry["children"][0]["complete"] = False
        def kind(entry): entry["children"][-1]["kind"] = "symlink"
        def allocation(entry): entry["children"][-1]["allocated_bytes"] += 512
        for change, pattern in ((omitted, "incomplete"), (missing, "1 missing entries"), (twice, "listed twice"),
                                (unread, "incomplete"), (partial, "incomplete"), (kind, "reported as other"),
                                (allocation, "allocated bytes")):
            doc = sweep_report(self.ref)
            change(doc["roots"][0]["entry"])
            with self.subTest(change=change.__name__):
                self.rejects("sweep", encode(doc), pattern)

    def test_gdu_disagreements(self):
        def unread(top): named(top, "b")[0][0]["read_error"] = True
        def missing(top): named(top, "file")[1].remove(named(top, "file")[0])
        def extra(top): top.append(dict(name="extra", dsize=0))
        def allocation(top): named(top, "file")[0]["dsize"] += 4096
        def absent_size(top): del named(top, "file")[0]["dsize"]
        def special(top): named(top, "file")[0]["notreg"] = True
        def links(top): top[0]["gdu_dsize"] += self.ref.entries["/three"][1]
        def old_format(top): del top[0]["gdu_dsize"]
        for change, pattern in ((unread, "'/a/b' could not be read"), (missing, "1 missing entries, first '/a/file'"),
                                (extra, "1 unexpected entries"), (allocation, "allocated bytes"),
                                (absent_size, "has 0 allocated bytes"), (special, "reported as other"),
                                (links, "unique allocation"), (old_format, "gdu 6.0.0 or later")):
            doc = copy.deepcopy(gdu_report(self.ref))
            change(doc[3])
            with self.subTest(change=change.__name__):
                self.rejects("gdu", encode(doc), pattern)

    def test_unusable_output(self):
        for tool, report in (("sweep", sweep_report), ("gdu", gdu_report)):
            whole = encode(report(self.ref))
            for bad in (b"", whole[:-1], whole + b"{}", b"{}", b"[]"):
                with self.subTest(tool=tool, bad=bad[-10:]), self.assertRaises((bench_gdu.Mismatch, AttributeError)):
                    bench_gdu.CHECKS[tool]("full", bad, self.ref)
        for bad in (b"", b"12.0 KiB root\n", b"%d\n" % self.ref.unique, b"%d root\n" % (self.ref.unique + 512)):
            with self.subTest(bad=bad), self.assertRaises(bench_gdu.Mismatch):
                bench_gdu.check_gdu("summary", bad, self.ref)


class Runs(Fixture):
    """The whole harness with stand-in tools."""

    def setUp(self):
        super().setUp()
        self.work = self.base / "work"
        self.work.mkdir()
        self.out = self.base / "results"
        probe = self.base / "probe"
        (probe / "sub").mkdir(parents=True)
        (probe / "sub" / "file").write_bytes(b"probe")
        os.sync()
        for name, ref in (("tree", self.ref), ("probe", bench_gdu.Reference(probe))):
            for mode in bench_gdu.MODES:
                (self.base / f"{name}.sweep.{mode}").write_bytes(encode(sweep_report(ref)))
            (self.base / f"{name}.gdu.full").write_bytes(encode(gdu_report(ref)))
            (self.base / f"{name}.gdu.summary").write_bytes(b"%d root\n" % ref.unique)
        self.tools = {tool: self.stand_in(tool) for tool in bench_gdu.TOOLS}
        self.mkfixture = self.script("mkfixture", sys.executable + " -B", f"""
import pathlib, sys
sys.path.insert(0, {str(bench_gdu.ROOT / 'scripts')!r})
import test_bench_gdu
root = pathlib.Path(sys.argv[2])
root.mkdir()
test_bench_gdu.plant(root)
""")

    def script(self, name, interpreter, body):
        path = self.base / name
        path.write_text(f"#!{interpreter}\n{body}")
        path.chmod(0o755)
        return path

    def stand_in(self, tool, misbehave=":"):
        """Prints the report prepared for its root and mode. `misbehave` runs
        first for the fixture, never for the probe, with `seen` counting this
        tool's runs in this mode and `report` naming the file to print."""
        return self.script(tool, "/bin/sh", f"""
base={shlex.quote(str(self.base))}
case " $* " in
  *" version "*) echo "sweep 0"; exit ;;
  *" --version "*) printf 'Version:\\t v0\\nBuilt time:\\t then\\nBuilt user:\\t someone\\n'; exit ;;
  *" disk "*) echo '{{"volumes": [{{"fs_type": "testfs"}}]}}'; exit ;;
  *" --summarize "* | *" --depth 0 "*) mode=summary ;;
  *) mode=full ;;
esac
for arg; do case "$arg" in "$base"/*) root=$arg ;; esac; done
report="$base/${{root##*/}}.{tool}.$mode"
if [ "${{root##*/}}" != probe ]; then
  echo "{tool} $mode" >>"$base/calls"
  seen=$(grep -c "^{tool} $mode$" "$base/calls")
  {misbehave}
fi
cat "$report"
""")

    def run_main(self, *args, expect):
        stdout, stderr = io.StringIO(), io.StringIO()
        with (patch.object(bench_gdu, "build", return_value=(self.tools["sweep"], self.mkfixture)),
              patch.object(bench_gdu, "architecture", return_value=bench_gdu.platform.machine().replace("arm64", "aarch64")),
              patch.object(bench_gdu, "SYSTEM_CONFIG", self.base / "absent.yaml"),
              contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr)):
            code = bench_gdu.main(["--gdu", str(self.tools["gdu"]), "--work", str(self.work), "--out", str(self.out),
                                   "--fixtures", "tree", *args])
        self.assertEqual(code, expect, stderr.getvalue())
        self.assertEqual(list(self.work.iterdir()), [], "the work directory was not removed")
        return stderr.getvalue()

    def results(self):
        record = json.loads((self.out / "record.json").read_text())
        header, *rows = (self.out / "trials.tsv").read_text().splitlines()
        trials = [dict(zip(header.split("\t"), row.split("\t"), strict=True)) for row in rows]
        return record, trials, (self.out / "summary.md").read_text()

    def test_valid_comparison(self):
        self.run_main("--runs", "4", expect=0)
        record, trials, summary = self.results()
        verdicts = {(v["fixture"], v["mode"]): v["status"] for v in record["comparisons"]}
        self.assertEqual({v for k, v in verdicts.items() if k[0] == "tree"}, {"valid"})
        self.assertEqual({v for k, v in verdicts.items() if k[0] != "tree"}, {"skipped"})
        self.assertEqual(len(verdicts), 10)
        self.assertEqual(record["concurrency"]["sweep"], "3 workers (default)")
        self.assertEqual(record["host"]["filesystem"], "testfs")
        self.assertIn("**skipped, not compared:** not requested", summary)

        for mode in bench_gdu.MODES:
            rows = [t for t in trials if t["mode"] == mode]
            self.assertEqual([(t["phase"], t["round"], t["tool"]) for t in rows],
                             [("warmup", "0", "sweep"), ("warmup", "0", "gdu"),
                              ("trial", "1", "sweep"), ("trial", "1", "gdu"),
                              ("trial", "2", "gdu"), ("trial", "2", "sweep"),
                              ("trial", "3", "sweep"), ("trial", "3", "gdu"),
                              ("trial", "4", "gdu"), ("trial", "4", "sweep")])
            self.assertEqual({t["unique_bytes"] for t in rows}, {str(record["fixtures"]["tree"]["unique_bytes"])})

    def test_results_hold_no_local_paths(self):
        self.run_main("--runs", "2", expect=0)
        self.tools["gdu"] = self.stand_in("gdu", 'echo "cannot read $root" >&2; exit 1')
        self.out = self.base / "failed"
        self.run_main("--runs", "2", expect=1)
        for path in self.base.glob("*/*.*"):
            text = path.read_text()
            for private in (str(self.base), str(bench_gdu.ROOT), str(Path.home()), "someone"):
                self.assertNotIn(private, text, path.name)
        record, trials, _ = self.results()
        self.assertEqual(record["commands"]["summary"]["sweep"][:3], ["$SWEEP", "scan", "$WORK/FIXTURE"])
        self.assertIn("cannot read $WORK/tree", trials[-1]["reason"])

    def test_one_bad_run_invalidates_the_comparison(self):
        for number, (misbehave, reason) in enumerate((
            ('[ "$seen" = 3 ] && exit 4', "exit status 4"),
            ('[ "$seen" = 3 ] && echo note >&2', "stderr: note"),
            ('[ "$seen" = 3 ] && { cut -c2- "$report"; exit; }', ""),
            ('[ "$seen" = 1 ] && exit 1', "exit status 1"),
        )):
            with self.subTest(misbehave=misbehave):
                (self.base / "calls").unlink(missing_ok=True)
                self.out = self.base / f"results-{number}"
                self.tools["gdu"] = self.stand_in("gdu", misbehave)
                stderr = self.run_main("--runs", "4", expect=1)
                record, trials, summary = self.results()
                self.assertIn("INVALID tree, full", stderr)
                self.assertIn("**invalid, not compared:**", summary)
                self.assertNotIn("| tree (", summary)
                bad = [t for t in trials if t["status"] == "invalid"]
                self.assertEqual([t["mode"] for t in bad], ["full", "summary"])
                for row in bad:
                    self.assertIn(reason, row["reason"])
                self.assertEqual(record["comparisons"][0]["status"], "invalid")

    def test_changed_fixture_invalidates_both_modes(self):
        # Sweep goes last in an even round, so no later run can notice.
        self.tools["sweep"] = self.stand_in("sweep", '[ "$mode$seen" = summary3 ] && : >"$root/late"')
        self.run_main("--runs", "2", expect=1)
        record, trials, _ = self.results()
        self.assertEqual({t["status"] for t in trials}, {"ok"})
        self.assertEqual([v["reason"] for v in record["comparisons"] if v["fixture"] == "tree"],
                         ["the fixture changed during the runs"] * 2)

    def test_uncreated_fixture_is_invalid(self):
        self.mkfixture = self.script("mkfixture", "/bin/sh", "echo no space >&2; exit 1\n")
        self.run_main("--runs", "2", expect=1)
        record, trials, _ = self.results()
        self.assertEqual(trials, [])
        self.assertEqual([v["reason"] for v in record["comparisons"] if v["fixture"] == "tree"],
                         ["fixture not created: no space"] * 2)

    def test_unsupported_gdu_is_refused_before_any_fixture(self):
        self.tools["gdu"] = self.script("gdu", "/bin/sh", """echo '[1,2,{},[{"name":"root"}]]'\n""")
        stderr = self.run_main("--runs", "2", expect=2)
        self.assertIn("gdu failed the full probe: the export has no gdu_dsize", stderr)
        self.assertFalse(self.out.exists())

    def test_wrong_digest_and_existing_output_are_refused(self):
        self.assertIn("has SHA-256", self.run_main("--gdu-sha256", "0" * 64, expect=2))
        self.run_main("--gdu-sha256", bench_gdu.sha256(self.tools["gdu"]).upper(), "--smoke", expect=0)
        self.assertIn("**Smoke run", (self.out / "summary.md").read_text())
        self.assertIn("already exists", self.run_main("--smoke", expect=2))


class Preflight(Fixture):
    def test_architecture_comes_from_the_executable(self):
        elf = b"\x7fELF\x02\x01" + bytes(12)
        for head, expected in ((elf + struct.pack("<H", 62), "x86_64"), (elf + struct.pack("<H", 183), "aarch64"),
                               (elf + struct.pack("<H", 40), None),
                               (b"\xcf\xfa\xed\xfe" + struct.pack("<I", 0x0100000C) + bytes(12), "aarch64"),
                               (b"\xcf\xfa\xed\xfe" + struct.pack("<I", 0x01000007) + bytes(12), "x86_64"),
                               (b"#!/bin/sh\n", None), (b"\x7fELF", None)):
            path = self.base / "binary"
            path.write_bytes(head)
            with self.subTest(head=head):
                self.assertEqual(bench_gdu.architecture(path), expected)

    def test_foreign_binary_and_system_configuration_are_refused(self):
        path = self.base / "binary"
        path.write_bytes(b"#!/bin/sh\n")
        with patch.object(bench_gdu, "SYSTEM_CONFIG", self.base / "gdu.yaml"):
            with self.assertRaisesRegex(bench_gdu.Refused, "unrecognized format"):
                bench_gdu.check_binaries({"gdu": path}, None)
            with patch.object(bench_gdu.platform, "machine", return_value="arm64"), \
                 patch.object(bench_gdu, "architecture", return_value="x86_64"), \
                 self.assertRaisesRegex(bench_gdu.Refused, "built for x86_64, this host is aarch64"):
                bench_gdu.check_binaries({"gdu": path}, None)
            with self.assertRaisesRegex(bench_gdu.Refused, "no gdu executable"):
                bench_gdu.check_binaries({"gdu": self.base / "nothing"}, None)
            (self.base / "gdu.yaml").write_text("no-cross: false\n")
            with self.assertRaisesRegex(bench_gdu.Refused, "no option to ignore it"):
                bench_gdu.check_binaries({"gdu": path}, None)

    @patch("sys.stderr", new_callable=io.StringIO)
    def test_arguments(self, stderr):
        self.assertEqual(bench_gdu.parse(["--gdu", "x", "--smoke"]).runs, 2)
        for bad in (["--runs", "3"], ["--runs", "0"], ["--cores", "0"], ["--fixtures", "home"], ["--fixtures", ""]):
            with self.subTest(bad=bad), self.assertRaises(SystemExit):
                bench_gdu.parse(["--gdu", "x", *bad])

    def test_cores_caps_both_tools(self):
        work = self.base / "work"
        work.mkdir()
        bench = bench_gdu.Bench(work, {"sweep": Path("/s"), "gdu": Path("/g")}, 4)
        for mode in bench_gdu.MODES:
            self.assertEqual(bench.command("sweep", mode, self.root)[-2:], ["--workers", "4"])
            self.assertEqual(bench.command("gdu", mode, self.root)[:3], ["/g", "--max-cores", "4"])
            self.assertIn("--no-cross", bench.command("gdu", mode, self.root))

    def test_peak_rss_below_the_floor_is_shown_as_a_bound(self):
        rows = [dict(fixture="deep", mode=mode, phase="trial", tool=tool, wall_s="0.1", user_s="0", system_s="0",
                     peak_rss_bytes=str(rss), output_bytes=1, unique_bytes=1)
                for mode in bench_gdu.MODES for tool, rss in (("sweep", 10 << 20), ("gdu", 40 << 20))]
        host = dict(cpu="c", logical_cpus=1, memory_bytes=1 << 30, os="o", kernel="k", filesystem="f")
        record = dict(smoke=False, host=host, builds=dict(sweep=dict(version="s"), gdu=dict(version="g", architecture="a")),
                      concurrency=dict(sweep="1", gdu="1"), runs=2, rss_floor_bytes=11 << 20,
                      fixtures=dict(deep=dict(entries=1, unique_bytes=1)),
                      comparisons=[dict(fixture="deep", mode=m, status="valid", reason="") for m in bench_gdu.MODES])
        text = bench_gdu.render(record, rows)
        self.assertIn("| ≤ 11.0 |", text)
        self.assertIn("| 40.0 |", text)


if __name__ == "__main__":
    unittest.main()
