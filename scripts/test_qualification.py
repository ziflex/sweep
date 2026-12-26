#!/usr/bin/env python3
"""Offline contracts for the CI, Release and Performance graphs. Use Ubuntu's python3-yaml."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

import yaml

import release_gate as gate
from release_archive import TARGETS

ROOT = Path(__file__).resolve().parents[1]
MAIN = "refs/heads/main"
TAG = "refs/tags/v1.2.3"
TRIPLES = {target.triple for target in TARGETS}


def workflow(name):
    # Keep "on", booleans and expressions as written, resolving YAML aliases.
    return yaml.load((ROOT / ".github/workflows" / name).read_text(), Loader=yaml.BaseLoader)


CI = workflow("ci.yml")
RELEASE = workflow("release.yml")
QUALIFY = workflow("qualify.yml")
PACKAGE = workflow("package.yml")
PERFORMANCE = workflow("performance.yml")
ci, release, qualify, performance = (flow["jobs"] for flow in (CI, RELEASE, QUALIFY, PERFORMANCE))
package = PACKAGE["jobs"]["package"]


def shell(step, directory, **env):
    """Run a workflow fragment with the runner's bash flags and no credentials."""
    return subprocess.run(["bash", "-eo", "pipefail", "-c", step["run"]], cwd=directory,
                          env={"PATH": os.environ["PATH"], **env}, capture_output=True)


class Routing(unittest.TestCase):
    def test_pr_push_schedule_and_dispatch(self):
        self.assertEqual(CI["on"], {
            "pull_request": {"types": ["opened", "synchronize", "reopened", "ready_for_review"]},
            "push": {"branches": ["main"]}, "workflow_dispatch": "",
            "schedule": [{"cron": "23 4 * * *"}],
        })
        self.assertEqual(ci["qualify"]["if"],
                         "!cancelled() && (github.event_name == 'workflow_dispatch' || "
                         "(github.event_name == 'schedule' && github.ref == 'refs/heads/main'))")
        self.assertEqual(RELEASE["on"], {"push": {"tags": ["v*"]}})
        for caller in (ci, release):
            self.assertEqual(caller["qualify"]["uses"], "./.github/workflows/qualify.yml")
        self.assertEqual(set(QUALIFY["on"]), {"workflow_call"})
        self.assertEqual(set(PACKAGE["on"]), {"workflow_call"})
        self.assertEqual(qualify["package"]["uses"], "./.github/workflows/package.yml")
        self.assertNotIn("artifact@", json.dumps(ci))
        self.assertEqual([job for job in ci if ci[job].get("runs-on") == "macos-latest"], ["macos"])
        self.assertEqual(ci["macos"]["steps"][-1]["if"], "github.event_name != 'pull_request'")
        self.assertIn("matrix.arch == 'x86-64' || github.event_name != 'pull_request'",
                      ci["linux"]["steps"][-1]["if"])

    def test_trusted_formula_diff_or_native_fallback_and_draft_to_ready(self):
        formula = ci["formula"]
        self.assertEqual(formula["if"], "github.event_name == 'pull_request' && "
                         "github.repository == 'ziflex/sweep' && github.base_ref == 'main'")
        checkout, check = formula["steps"]
        self.assertEqual(checkout["with"]["ref"], MAIN)
        self.assertIn("scripts/homebrew_pr.py --check-pr", check["run"])
        self.assertEqual(formula["outputs"]["only"], "${{ steps.check.outputs.only }}")
        for key in ("macos", "asan-linux", "deny", "miri"):
            self.assertEqual(ci[key]["if"], "${{ !cancelled() && needs.formula.outputs.only != 'true' }}")
        self.assertEqual(ci["linux"]["if"], "${{ !cancelled() }}")
        for step in ci["linux"]["steps"][1:]:
            self.assertIn("needs.formula.outputs.only != 'true'", step["if"])
        self.assertEqual(ci["miri"]["name"], "${{ github.event.pull_request.draft && "
                         "'Miri (discovery only)' || 'Miri (pure modules)' }}")
        discovery, full = ci["miri"]["steps"][-2:]
        self.assertEqual((discovery["if"], discovery["run"]),
                         ("github.event.pull_request.draft", "python3 scripts/miri.py --check"))
        self.assertEqual((full["if"], full["run"]),
                         ("${{ !github.event.pull_request.draft }}", "python3 scripts/miri.py"))

    def test_two_runners_including_nested_calls_and_no_wait_for_rehearsal(self):
        # Exact edges: two serial chains join before the only call. No
        # ordinary job has an edge back from qualification, even indirectly.
        def edges(jobs):
            return {key: job.get("needs") for key, job in jobs.items()}

        self.assertEqual(edges(ci), {
            "formula": None, "linux": "formula", "macos": ["formula", "linux"],
            "deny": ["formula", "macos"], "asan-linux": "formula",
            "miri": ["formula", "asan-linux"], "qualify": ["deny", "miri"],
        })
        self.assertEqual(edges(release), {"tag": None, "qualify": "tag", "draft": ["tag", "qualify"]})
        self.assertEqual(edges(qualify), {
            "transfer": None, "asan": "transfer", "homebrew": "transfer",
            "package": ["transfer", "asan", "homebrew"],
            "draft": ["transfer", "asan", "homebrew", "package"],
        })
        self.assertEqual(edges(PACKAGE["jobs"]), {"package": None})
        for jobs, matrix in ((ci, ["linux"]), (release, []), (qualify, ["homebrew"]),
                             (PACKAGE["jobs"], ["package"])):
            self.assertEqual([key for key in jobs if "strategy" in jobs[key]], matrix)
        for job in (ci["linux"], qualify["homebrew"], package):
            self.assertEqual(job["strategy"]["fail-fast"], "false")
            self.assertEqual(job["runs-on"], "${{ matrix.runner }}")
        for job in (ci["linux"], qualify["homebrew"]):
            self.assertEqual(job["strategy"]["max-parallel"], "1")
        self.assertEqual(package["strategy"]["max-parallel"], "${{ inputs.max-parallel }}")
        self.assertEqual(qualify["package"]["with"]["max-parallel"], "2")

    def test_gate_matches_the_expanded_main_checks(self):
        ordinary = [ci[key]["name"] for key in ("macos", "asan-linux", "deny")]
        ordinary.append(ci["miri"]["name"].split("'")[-2])
        ordinary.extend(ci["linux"]["name"].replace("${{ matrix.arch }}", leg["arch"])
                        for leg in ci["linux"]["strategy"]["matrix"]["include"])
        self.assertCountEqual(ordinary, gate.ORDINARY)
        rehearsal = [qualify[key]["name"].replace("${{ github.ref }}", MAIN)
                     for key in ("transfer", "asan", "draft")]
        for job, prefix in ((qualify["homebrew"], ""), (package, qualify["package"]["name"] + " / ")):
            rehearsal.extend(prefix + job["name"].replace("${{ matrix.target }}", leg["target"])
                             for leg in job["strategy"]["matrix"]["include"])
        self.assertCountEqual([ci["qualify"]["name"] + " / " + name for name in rehearsal],
                              gate.REHEARSAL)

    def test_no_bypass_to_the_writer(self):
        self.assertEqual(release["tag"]["if"], "${{ !github.event.deleted }}")
        self.assertNotIn("if", release["qualify"])
        self.assertEqual(release["draft"]["if"], "success() && needs.qualify.outputs.qualified != ''")
        self.assertEqual(release["draft"]["runs-on"], "ubuntu-latest")
        self.assertEqual(QUALIFY["on"]["workflow_call"]["outputs"]["qualified"]["value"],
                         "${{ jobs.draft.outputs.qualified }}")
        self.assertEqual(qualify["draft"]["outputs"]["qualified"], "${{ steps.simulate.outputs.qualified }}")
        for flow in (CI, QUALIFY, PACKAGE, RELEASE):
            self.assertNotIn("continue-on-error", json.dumps(flow))
        for flow in (CI, QUALIFY, PACKAGE):
            self.assertNotIn(': "write"', json.dumps(flow))
            self.assertEqual(flow["permissions"], {"contents": "read"})
        # Default success() on the rehearsal requires all direct needs,
        # even though package deliberately collects independent failures.
        for job in (qualify["draft"], qualify["asan"], qualify["homebrew"], package):
            self.assertNotIn("if", job)
        for job in (qualify["asan"], qualify["homebrew"], qualify["draft"], package,
                    release["tag"], release["draft"]):
            self.assertEqual(job["steps"][0]["with"]["ref"], "${{ github.sha }}")
        asan = qualify["asan"]["steps"][-1]
        for job in (qualify["asan"], qualify["homebrew"], package, release["draft"]):
            self.assertFalse(any("if" in step for step in job["steps"]))
        self.assertEqual(asan["env"]["RUSTFLAGS"], "-Zsanitizer=address")
        self.assertIn("--lib --test darwin --test scanner --test cli --test tui --test qualification",
                      asan["run"])


class Fragments(unittest.TestCase):
    def setUp(self):
        self.lab = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.output = self.lab / "output"

    def test_bad_version_or_missing_or_malformed_certificate_stops_tag(self):
        (self.lab / "Cargo.toml").write_text('[package]\nversion = "1.2.3"\n')
        step = release["tag"]["steps"][-1]
        for ref, cert in ((TAG, ""), (TAG, "invalid"), ("refs/tags/v9", "invalid")):
            with self.subTest(ref=ref, cert=cert):
                result = shell(step, self.lab, GITHUB_REF=ref, GITHUB_REF_NAME=ref.split("/")[-1],
                               SWEEP_PACKAGE_CERT=cert)
                self.assertNotEqual(result.returncode, 0)
                if ref != TAG:
                    self.assertIn(b"Expected tag", result.stdout)

    def test_transfer_selection_never_downgrades_tags_or_lends_the_key_to_branches(self):
        step, = qualify["transfer"]["steps"]
        self.assertEqual(qualify["package"]["with"]["records-only"],
                         "${{ fromJSON(needs.transfer.outputs.records-only) }}")
        for event, ref, cert, expected in (
                ("push", MAIN, "cert", None), ("pull_request", MAIN, "cert", None),
                ("schedule", "refs/heads/dev", "cert", None), ("schedule", MAIN, "cert", "false"),
                ("workflow_dispatch", MAIN, "cert", "false"), ("workflow_dispatch", MAIN, "", "true"),
                ("workflow_dispatch", "refs/heads/dev", "cert", "true"),
                ("workflow_dispatch", "refs/heads/Main", "cert", "true"),
                ("workflow_dispatch", TAG, "cert", "true"), ("push", TAG, "", "false")):
            with self.subTest(event=event, ref=ref, cert=cert):
                self.output.write_text("")
                result = shell(step, self.lab, GITHUB_EVENT_NAME=event, GITHUB_REF=ref,
                               SWEEP_PACKAGE_CERT=cert, GITHUB_OUTPUT=str(self.output))
                self.assertEqual(result.returncode == 0, expected is not None)
                self.assertEqual(self.output.read_text(), f"records-only={expected}\n" if expected else "")

    def test_each_homebrew_leg_must_report_success(self):
        brew = qualify["homebrew"]
        self.assertEqual(set(brew["outputs"]), TRIPLES)
        self.assertIn('homebrew_smoke.py --rehearse --target "$TARGET"', brew["steps"][-1]["run"])
        check = qualify["draft"]["steps"][1]
        self.assertEqual(check["env"]["HOMEBREW"], "${{ toJSON(needs.homebrew.outputs) }}")
        for target in TRIPLES:
            for result in ("failure", "skipped", "cancelled", None, "success"):
                with self.subTest(target=target, result=result):
                    outputs = dict.fromkeys(TRIPLES, "success")
                    if result is None:
                        del outputs[target]
                    else:
                        outputs[target] = result
                    status = shell(check, self.lab, HOMEBREW=json.dumps(outputs))
                    self.assertEqual(status.returncode == 0, result == "success")

    def test_only_successful_simulation_forwards_the_digest_map(self):
        step = qualify["draft"]["steps"][-1]
        self.assertEqual((step["id"], step["shell"]), ("simulate", "bash"))
        self.assertEqual(step["env"]["RECORDS_ONLY"], "${{ needs.transfer.outputs.records-only }}")
        scripts = self.lab / "scripts"
        scripts.mkdir()
        digests = dict.fromkeys(TRIPLES, "a" * 64)
        for result in (1, 0):
            (scripts / "draft_smoke.py").write_text(
                f"import sys\nassert sys.argv[1] == '--artifacts'\nsys.exit({result})\n")
            status = shell(step, self.lab, RUNNER_TEMP=str(self.lab), GITHUB_OUTPUT=str(self.output),
                           RECORDS_ONLY="false", QUALIFIED=json.dumps(digests, indent=2))
            self.assertEqual(status.returncode, result)
            self.assertEqual(self.output.exists(), result == 0)
        self.assertEqual(json.loads(self.output.read_text().removeprefix("qualified=")), digests)


class BenchmarkHistory(unittest.TestCase):
    """Run the publishing fragments against a local origin and stand-in artifacts."""

    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.lab = Path(temporary.name)
        self.origin = self.lab / "origin.git"
        self.git("init", "--quiet", "--bare", "--initial-branch=main", str(self.origin))
        seed = self.lab / "seed"
        self.git("clone", "--quiet", str(self.origin), str(seed))
        (seed / "README.md").write_text("source\n")
        self.git("-C", str(seed), "add", "README.md")
        self.git("-C", str(seed), "-c", "user.name=test", "-c", "user.email=test@example.invalid",
                 "commit", "--quiet", "-m", "source")
        self.git("-C", str(seed), "push", "--quiet", "origin", "HEAD:refs/heads/main")

    def git(self, *args):
        return subprocess.run(["git", *args], check=True, capture_output=True, text=True,
                              env={"PATH": os.environ["PATH"]}).stdout

    def upload(self, system, run):
        """What the measure job of one platform stores, as paths within its artifact."""
        temp = self.lab / f"measure-{system}-{run}"
        results = temp / "measurements/current"
        results.mkdir(parents=True)
        (results / "observation.json").write_text(json.dumps({"run": run, "system": system}) + "\n")
        (results / "summary.md").write_text(f"{system} {run}\n")
        env = {"RUNNER_TEMP": str(temp), "RUNNER_OS": system, "RESULTS": str(temp / "measurements")}
        steps = performance["measure"]["steps"]
        for step in steps:
            if step.get("name", "").startswith("Stage"):
                self.assertEqual(shell(step, temp, **env).returncode, 0)
        paths = steps[-1]["with"]["path"].replace("${{ env.RESULTS }}", env["RESULTS"])
        paths = [Path(p) for p in paths.replace("${{ runner.temp }}", str(temp)).split()]
        root = paths[0] if len(paths) == 1 else Path(os.path.commonpath(paths))
        files = [f for p in paths for f in ([p] if p.is_file() else p.rglob("*")) if f.is_file()]
        self.assertEqual(len(files), 2)
        return {file.relative_to(root): file for file in files}

    def record(self, run, *systems):
        """Extract like download-artifact, which gives a lone match no directory of its own."""
        checkout, download, append = performance["record"]["steps"]
        self.assertEqual(checkout["with"]["fetch-depth"], "0")
        temp = self.lab / f"record-{run}"
        merge = download["with"].get("merge-multiple") == "true"
        for system in systems:
            root = temp / "observations"
            if len(systems) > 1 and not merge:
                root /= f"observation-{system}-1"
            for name, file in self.upload(system, run).items():
                target = root / name
                target.parent.mkdir(parents=True, exist_ok=True)
                self.assertFalse(target.exists(), "artifacts overwrite each other")
                shutil.copyfile(file, target)
        clone = self.lab / f"clone-{run}"
        self.git("clone", "--quiet", str(self.origin), str(clone))
        return shell(append, clone, RUNNER_TEMP=str(temp), GITHUB_SHA="a" * 40,
                     GITHUB_RUN_ID=str(run), GITHUB_RUN_ATTEMPT="1")

    def history(self):
        """Runs recorded per platform. Each summary must match the last of them."""
        found = {}
        ref = "benchmark-history"
        for name in self.git("-C", str(self.origin), "ls-tree", "--name-only", ref).split():
            text = self.git("-C", str(self.origin), "show", f"{ref}:{name}")
            system, kind = name.split(".")
            if kind == "jsonl":
                records = [json.loads(line) for line in text.splitlines()]
                self.assertEqual({record["system"] for record in records}, {system})
                found[system] = [record["run"] for record in records]
                summary = self.git("-C", str(self.origin), "show", f"{ref}:{system}.md")
                self.assertEqual(summary, f"{system} {found[system][-1]}\n")
        return found

    def test_each_completed_platform_is_recorded_whatever_its_sibling_did(self):
        for run, systems, expected in (
                (1, ["Linux"], {"Linux": [1]}),
                (2, ["Linux", "macOS"], {"Linux": [1, 2], "macOS": [2]}),
                (3, ["macOS"], {"Linux": [1, 2], "macOS": [2, 3]}),
                (4, ["Linux"], {"Linux": [1, 2, 4], "macOS": [2, 3]})):
            with self.subTest(run=run, systems=systems):
                result = self.record(run, *systems)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertEqual(self.history(), expected)

    def test_nothing_to_record_fails_with_the_reason_and_pushes_nothing(self):
        for run, prior in ((1, False), (3, True)):
            with self.subTest(prior=prior):
                if prior:
                    self.assertEqual(self.record(2, "Linux", "macOS").returncode, 0)
                before = self.git("-C", str(self.origin), "for-each-ref")
                result = self.record(run)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(b"::error::No platform", result.stdout)
                self.assertEqual(self.git("-C", str(self.origin), "for-each-ref"), before)


if __name__ == "__main__":
    unittest.main()
