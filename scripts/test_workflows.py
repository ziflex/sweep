#!/usr/bin/env python3
"""Every workflow runs only code named by content: pinned actions and a dated nightly."""

from pathlib import Path
import re
import unittest

import miri

WORKFLOWS = Path(__file__).resolve().parents[1] / ".github/workflows"
USES = re.compile(r"^\s*(?:- )?uses:\s*(\S+)(?:\s+#\s*(\S+))?\s*$", re.M)
PINNED = re.compile(r"[\w.-]+/[\w.-]+(?:/[\w./-]+)?@[0-9a-f]{40}")
RELEASE = re.compile(r"v\d+\.\d+\.\d+")


def unpinned(text):
    """The `uses:` references of a workflow that a tag or branch could move."""
    return [action for action, release in USES.findall(text)
            if not action.startswith("./")
            and not (PINNED.fullmatch(action) and release and RELEASE.fullmatch(release))]


class Pins(unittest.TestCase):
    def setUp(self):
        self.texts = {path.name: path.read_text() for path in sorted(WORKFLOWS.glob("*.yml"))}

    def test_every_action_is_a_commit_with_its_release_named(self):
        self.assertGreaterEqual(len(self.texts), 5)
        found = 0
        for name, text in self.texts.items():
            with self.subTest(workflow=name):
                self.assertEqual(unpinned(text), [])
                # Nothing but the parsed lines mentions `uses`.
                self.assertEqual(len(USES.findall(text)), len(re.findall(r"\buses:", text)))
                found += len(USES.findall(text))
        self.assertGreater(found, 20)

    def test_one_commit_per_release_of_an_action(self):
        commits = {}
        for text in self.texts.values():
            for action, release in USES.findall(text):
                if not action.startswith("./"):
                    name, commit = action.split("@")
                    commits.setdefault((name, release), set()).add(commit)
        self.assertEqual({key: found for key, found in commits.items() if len(found) != 1}, {})

    def test_the_matcher_rejects_what_can_move(self):
        commit = "0123456789abcdef0123456789abcdef01234567"
        for line in ("uses: actions/checkout@v6", "uses: actions/checkout@main",
                     f"uses: actions/checkout@{commit}", f"uses: actions/checkout@{commit} # v6",
                     f"uses: actions/checkout@{commit[:12]} # v6.1.0",
                     f"uses: actions/checkout@{commit.upper()} # v6.1.0",
                     "uses: docker://alpine:3", f"- uses: owner/repo/path@{commit} # latest"):
            with self.subTest(line=line):
                self.assertEqual(len(unpinned(f"    {line}\n")), 1)
        for line in (f"uses: actions/checkout@{commit} # v6.1.0",
                     f"- uses: owner/repo/path@{commit} # v1.0.6",
                     "uses: ./.github/workflows/package.yml"):
            with self.subTest(line=line):
                self.assertEqual(unpinned(f"      {line}\n"), [])

    def test_the_nightly_is_dated_wherever_it_runs(self):
        ci = self.texts["ci.yml"]
        dated, = re.findall(r"^  SWEEP_NIGHTLY: (\S+)$", ci, re.M)
        self.assertRegex(dated, r"^nightly-\d{4}-\d{2}-\d{2}$")
        qualify = self.texts["qualify.yml"]
        self.assertIn(f"SWEEP_NIGHTLY: {dated}\n", qualify)
        self.assertEqual(ci.count("SWEEP_NIGHTLY"), 6)
        self.assertEqual(qualify.count("SWEEP_NIGHTLY"), 3)
        for name, text in self.texts.items():
            with self.subTest(workflow=name):
                self.assertNotRegex(text, r"\+nightly\b|toolchain install nightly\b")
        # The Miri runner follows the same variable, and the default stays local.
        self.assertEqual(miri.MIRI[1], f"+{miri.TOOLCHAIN}")
        self.assertIn('os.environ.get("SWEEP_NIGHTLY") or "nightly"',
                      Path(miri.__file__).read_text())


if __name__ == "__main__":
    unittest.main()
