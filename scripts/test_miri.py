"""Negative controls for the CI Miri gate. No interpreter or toolchain needed."""

import io
import json
import sys
import unittest
from unittest.mock import patch

import miri


NAME = "arena::tests::borrow"
POLICY = f"A arena Borrow a slice.\n{NAME}\n\nC docs Check a table of contents.\ndocs::inventory"
DISCOVERY = [
    dict(type="suite", event="discovery"),
    dict(type="test", event="discovered", name=NAME, ignore=False),
    dict(type="suite", event="completed", tests=1, ignored=0),
]
PASS = [
    dict(type="suite", event="started", test_count=1),
    dict(type="test", event="started", name=NAME),
    dict(type="test", event="ok", name=NAME),
    dict(type="suite", event="ok", passed=1, failed=0, ignored=0, measured=0),
]


class Qualification(unittest.TestCase):
    def test_inventory(self):
        self.assertEqual(miri.inventory(POLICY), {
            NAME: ("A", "arena"), "docs::inventory": ("C", "docs")
        })
        both = POLICY.replace("C docs", "B docs")
        self.assertEqual(miri.selected_ids(miri.inventory(both)), {NAME, "docs::inventory"})
        self.assertEqual(miri.selected_ids(miri.inventory(POLICY)), {NAME})
        for bad in ("", POLICY + "\n" + NAME, POLICY.replace("A ", "C "),
                    POLICY.replace("A ", "X "), POLICY.replace("Check a table of contents.", ""),
                    POLICY.replace(NAME, "arena::*")):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                miri.inventory(bad)

    def test_discovery(self):
        miri.check_discovery({NAME}, DISCOVERY)
        start, row, end = DISCOVERY
        for bad in ([start, row, row, end], [start, end], [start, dict(row, ignore=True), end],
                    [start, dict(row, name="other"), end], [start, row, dict(end, tests=2)],
                    [start, row, dict(end, ignored=1)], [start, row, dict(end, event="failed")]):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                miri.check_discovery({NAME}, bad)

    def test_incomplete_and_failed_runs(self):
        miri.check_run({NAME}, PASS)
        start, begin, ok, end = PASS
        for bad in ([], PASS[:-1], [start, end], [start, ok, end], [start, begin, end],
                    [start, begin, ok, begin, ok, end], [start, begin, ok, begin, end],
                    [start, begin, dict(ok, event="failed"), end],
                    [start, begin, dict(ok, event="ignored"), end],
                    [start, dict(begin, name="other"), ok, end],
                    [start, begin, ok, dict(end, event="failed")],
                    [start, begin, ok, dict(end, ignored=1)],
                    [dict(start, test_count=0), begin, ok, end]):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                miri.check_run({NAME}, bad)

    def test_native_requires_one_complete_passing_suite(self):
        rows = [f"test {NAME} ... ok", "test docs::inventory ... ok", "test result: ok. 2 passed"]
        expected = set(miri.inventory(POLICY))
        miri.check_native(expected, rows)
        for bad in ([rows[0], *rows], rows[:-1], rows[1:], [rows[0], "test docs::inventory ... ignored", rows[-1]],
                    [rows[0], rows[-1], *rows[1:]], [*rows[:-1], "test result: FAILED."]):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                miri.check_native(expected, bad)

    @patch("sys.stdout", new_callable=io.StringIO)
    @patch("sys.stderr", new_callable=io.StringIO)
    def test_runner_rejects_bad_json_and_nonzero_exit_after_success(self, stderr, stdout):
        # A successful libtest summary can precede a Miri error at process shutdown.
        for program in ("print('truncated')", f"print({json.dumps(PASS[-1])!r})\nraise SystemExit(1)"):
            with patch.object(miri, "MIRI", [sys.executable, "-c", program]), self.assertRaises(ValueError):
                miri.run(["--list"])


if __name__ == "__main__":
    unittest.main()
