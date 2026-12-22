#!/usr/bin/env python3
"""Run the documented download commands with this system's own tools.

Takes the text of each command from the README, the packaged guides and the
release notes. Every folder holds only one synthetic archive and SHA256SUMS,
as after a real download. Needs macOS or a glibc Linux system.
"""

from pathlib import Path
import platform
import re
import subprocess
import tempfile
import textwrap
import unittest

from draft_smoke import pack, payload
import release_archive as archive
from release_archive import LINUX_ARM64, LINUX_X86_64, MACOS, SUMS, TARGETS, sha256
from release_candidate import SYSTEM_PATH, refusals
import release_draft
from test_release_archive import REVISION, VERSION
from test_release_draft import TESTED

ROOT = Path(__file__).resolve().parents[1]
# These commands use tools of one system, so each system runs its own.
NATIVE = [MACOS] if platform.system() == "Darwin" else [LINUX_ARM64, LINUX_X86_64]


def shell_blocks(text):
    """Fenced or indented command blocks, without their markup."""
    fenced = re.findall(r"^```sh\n(.*?)^```$", text, re.M | re.S)
    indented = re.findall(r"(?:^    .*\n)+", text, re.M)
    return fenced + [textwrap.dedent(block) for block in indented]


def documented(target):
    """{document: (check, extraction)} exactly as a user would copy them."""
    name = archive.archive_name(VERSION, target)
    readme = (ROOT / "README.md").read_text()
    # The README tells arm64 users to make this one replacement.
    if target == LINUX_ARM64:
        readme = readme.replace("x86_64-unknown", "aarch64-unknown")
    readme = readme.replace("VERSION", VERSION)
    guide = archive.render_guide((ROOT / archive.guide_template(target)).read_text(), VERSION,
                                 target, REVISION)
    packages = [release_draft.Package(other, archive.archive_name(VERSION, other), b"",
                                      {"Tested": TESTED[other]}) for other in TARGETS]
    notes = release_draft.render_notes(release_draft.NOTES.read_text(), "ziflex/sweep", VERSION,
                                       REVISION, packages)
    found = {}
    for document, text in (("README", readme), ("INSTALL", guide), ("notes", notes)):
        blocks = [block for block in shell_blocks(text) if name in block]
        check, = (block for block in blocks if SUMS in block)
        extraction, = (block for block in blocks if block.startswith(("ditto ", "tar ")))
        found[document] = check, extraction
    return found


class Download(unittest.TestCase):
    def setUp(self):
        self.temp = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.count = 0

    def folder(self, target, text=None, data=None):
        """A new download folder with one archive and SHA256SUMS."""
        self.count += 1
        folder = self.temp / f"Downloads {self.count}"
        folder.mkdir()
        path = folder / archive.archive_name(VERSION, target)
        pack(target, VERSION, payload(target), path)
        digests = {name: sha256(name.encode()) for name in archive.archive_names(VERSION)}
        digests[path.name] = sha256(path.read_bytes())
        good = archive.sums_text(digests)
        (folder / SUMS).write_text(good if text is None else text(good))
        if data:
            path.write_bytes(data(path.read_bytes()))
        return folder, path.name

    def shell(self, folder, script):
        shell = "/bin/zsh" if platform.system() == "Darwin" else "/bin/sh"
        return subprocess.run([shell, "-c", script], cwd=folder, capture_output=True, text=True,
                              env={"PATH": SYSTEM_PATH, "HOME": str(self.temp), "LC_ALL": "C"})

    def test_check_then_extract_with_only_one_archive(self):
        for target in NATIVE:
            for document, (check, extraction) in documented(target).items():
                with self.subTest(target=target.triple, document=document):
                    folder, name = self.folder(target)
                    result = self.shell(folder, check)
                    self.assertEqual((result.returncode, result.stdout, result.stderr),
                                     (0, f"{name}: OK\n", ""))
                    result = self.shell(folder, extraction)
                    self.assertEqual((result.returncode, result.stdout, result.stderr), (0, "", ""))
                    archive.inspect_tree(folder, VERSION, target, siblings=(name, SUMS))

    def test_all_documents_show_the_same_commands(self):
        for target in TARGETS:
            commands = documented(target)
            self.assertEqual(len({(check.strip(), extraction.strip())
                                  for check, extraction in commands.values()}), 1, target.triple)

    def test_bad_rows_and_bytes_stop_before_extraction(self):
        changed_bytes = {
            "last byte": lambda data: data[:-1] + bytes([data[-1] ^ 1]),
            "truncated": lambda data: data[:-1], "appended": lambda data: data + b"\0",
            "empty": lambda data: b"",
        }
        for target in NATIVE:
            check, extraction = documented(target)["README"]
            name = archive.archive_name(VERSION, target)
            cases = {case: dict(text=lambda good, case=case: refusals(good, name)[case])
                     for case in refusals(archive.sums_text(
                         {n: sha256(n.encode()) for n in archive.archive_names(VERSION)}), name)}
            cases.update({case: dict(data=change) for case, change in changed_bytes.items()})
            for case, change in cases.items():
                with self.subTest(target=target.triple, case=case):
                    folder, _ = self.folder(target, **change)
                    before = sorted(path.name for path in folder.iterdir())
                    result = self.shell(folder, check)
                    self.assertNotEqual(result.returncode, 0)
                    self.assertNotIn(": OK", result.stdout)
                    # Also as one pasted block, the failed check stops the rest.
                    self.shell(folder, f"set -e\n{check}{extraction}")
                    self.assertEqual(sorted(path.name for path in folder.iterdir()), before)

    def test_missing_files_and_unreplaced_placeholder(self):
        for target in NATIVE:
            check, _ = documented(target)["README"]
            folder, name = self.folder(target)
            for script in (check.replace(VERSION, "VERSION"), check.replace(VERSION, "9.8.8")):
                self.assertNotEqual(self.shell(folder, script).returncode, 0)
            (folder / name).rename(folder / "renamed")
            self.assertNotEqual(self.shell(folder, check).returncode, 0)
            (folder / "renamed").rename(folder / name)
            (folder / SUMS).unlink()
            self.assertNotEqual(self.shell(folder, check).returncode, 0)

    def test_every_package_manifest_row_can_be_selected(self):
        """One manifest serves all three systems. Only the tools differ."""
        for target in NATIVE:
            check, _ = documented(target)["README"]
            own = archive.archive_name(VERSION, target)
            folder, _ = self.folder(target)
            text = (folder / SUMS).read_text()
            for other in archive.archive_names(VERSION):
                (folder / other).write_bytes(b"other")
                sums = {row.split("  ")[1]: row.split("  ")[0] for row in text.splitlines()}
                sums[other] = sha256(b"other")
                (folder / SUMS).write_text(archive.sums_text(sums))
                result = self.shell(folder, check.replace(own, other))
                self.assertEqual((result.returncode, result.stdout), (0, f"{other}: OK\n"))


if __name__ == "__main__":
    unittest.main()
