#!/usr/bin/env python3
"""Every workflow runs only code named by content: pinned actions and a dated nightly.

The benchmark recorder keeps every platform that completed.
"""

import os
from pathlib import Path
import re
import subprocess
import tempfile
import textwrap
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

    def test_every_caller_of_the_qualification_names_the_transfer_key(self):
        # GitHub gives a called workflow an empty string for a secret of its
        # job's environment that the caller did not name, without an error.
        call = "    uses: ./.github/workflows/qualify.yml\n"
        named = re.compile(re.escape(call) + r"(?:    #.*\n)*    secrets:\n"
                           r"      SWEEP_PACKAGE_KEY: \$\{\{ secrets\.SWEEP_PACKAGE_KEY \}\}\n")
        callers = {name for name, text in self.texts.items() if call in text}
        self.assertEqual(callers, {"ci.yml", "release.yml"})
        for name in callers:
            with self.subTest(workflow=name):
                self.assertEqual(self.texts[name].count(call), 1)
                self.assertRegex(self.texts[name], named)
        self.assertIn("    secrets:\n      SWEEP_PACKAGE_KEY:\n        required: true\n",
                      self.texts["qualify.yml"])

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


class BenchmarkRecord(unittest.TestCase):
    """Run the recorder's own shell step against a disposable remote."""

    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.observations = self.root / "observations"
        self.env = {**os.environ, "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1",
                    "RUNNER_TEMP": str(self.root), "GITHUB_SHA": "0" * 40,
                    "GITHUB_RUN_ID": "7", "GITHUB_RUN_ATTEMPT": "1"}
        self.git("init", "--quiet", "--bare", "remote.git")
        self.git("init", "--quiet", "--initial-branch=main", "work")
        self.git("-C", "work", "-c", "user.name=t", "-c", "user.email=t@example.invalid",
                 "commit", "--quiet", "--allow-empty", "-m", "main")
        self.git("-C", "work", "remote", "add", "origin", str(self.root / "remote.git"))
        workflow = (WORKFLOWS / "performance.yml").read_text()
        _, step = workflow.split("- name: Append completed observations on the data branch\n")
        self.script = textwrap.dedent(step.split("run: |\n", 1)[1])

    def git(self, *args):
        return subprocess.run(["git", *args], cwd=self.root, env=self.env, check=True,
                              capture_output=True, text=True).stdout

    def record(self, *platforms):
        """Lay out what the merged download leaves, then run the step as Actions does."""
        self.observations.mkdir()
        for platform in platforms:
            (self.observations / f"{platform}.json").write_text(f'{{"os": "{platform}"}}\n')
            (self.observations / f"{platform}.md").write_text(f"{platform} summary\n")
        return subprocess.run(["bash", "-e", "-c", self.script], cwd=self.root / "work",
                              env=self.env, capture_output=True, text=True)

    def published(self):
        names = self.git("-C", "remote.git", "ls-tree", "--name-only", "benchmark-history")
        return {name: self.git("-C", "remote.git", "show", f"benchmark-history:{name}")
                for name in names.split()}

    def test_it_records_whichever_platforms_completed(self):
        for platforms in (["Linux"], ["macOS"], ["Linux", "macOS"]):
            with self.subTest(platforms=platforms):
                self.setUp()  # A fresh remote for each case.
                result = self.record(*platforms)
                self.assertEqual(result.returncode, 0, result.stderr)
                expected = {}
                for platform in platforms:
                    expected[f"{platform}.jsonl"] = f'{{"os": "{platform}"}}\n'
                    expected[f"{platform}.md"] = f"{platform} summary\n"
                self.assertEqual(self.published(), expected)
                self.assertEqual(result.stdout.count("::warning::"), 2 - len(platforms))

    def test_it_appends_to_the_existing_history(self):
        self.git("-C", "work", "switch", "--quiet", "--orphan", "seed")
        for platform in ("Linux", "macOS"):
            (self.root / f"work/{platform}.jsonl").write_text("old\n")
            (self.root / f"work/{platform}.md").write_text("old\n")
        self.git("-C", "work", "add", ".")
        self.git("-C", "work", "-c", "user.name=t", "-c", "user.email=t@example.invalid",
                 "commit", "--quiet", "-m", "seed")
        self.git("-C", "work", "push", "--quiet", "origin", "HEAD:refs/heads/benchmark-history")
        self.git("-C", "work", "fetch", "--quiet", "origin")
        self.git("-C", "work", "switch", "--quiet", "main")
        result = self.record("Linux")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.published(), {
            "Linux.jsonl": 'old\n{"os": "Linux"}\n', "Linux.md": "Linux summary\n",
            "macOS.jsonl": "old\n", "macOS.md": "old\n"})

    def test_it_fails_clearly_when_no_platform_completed(self):
        result = self.record()
        self.assertEqual(result.returncode, 1)
        self.assertIn("::error::No platform uploaded an observation", result.stdout)
        self.assertEqual(self.git("-C", "remote.git", "for-each-ref"), "")


if __name__ == "__main__":
    unittest.main()
