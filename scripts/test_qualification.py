#!/usr/bin/env python3
"""Offline contracts for the CI and Release graphs. Use Ubuntu's python3-yaml."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

import yaml

import homebrew_evidence as evidence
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
HOMEBREW = workflow("homebrew.yml")
ci, release, qualify = (flow["jobs"] for flow in (CI, RELEASE, QUALIFY))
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
        self.assertEqual(formula["name"], "Homebrew formula review")
        self.assertEqual(formula["permissions"], {"actions": "read", "attestations": "read",
                                                 "contents": "read", "pull-requests": "read"})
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
            "miri": ["formula", "asan-linux"],
            "passed": ["linux", "macos", "asan-linux", "deny", "miri"],
            "qualify": ["deny", "miri", "passed"],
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

    def test_only_main_source_runs_report_ci_passed(self):
        passed = ci["passed"]
        self.assertEqual(passed["name"], "CI passed")
        self.assertEqual(passed["if"], "always() && github.ref == 'refs/heads/main' && "
                         "(github.event_name == 'push' || github.event_name == 'schedule' || "
                         "github.event_name == 'workflow_dispatch')")
        self.assertEqual(passed["runs-on"], "ubuntu-latest")
        self.assertNotIn("secrets", json.dumps(passed))
        step, = passed["steps"]
        self.assertEqual(step["shell"], "bash")
        self.assertNotIn("if", step)
        self.assertEqual(step["env"], {"NEEDS": "${{ toJSON(needs) }}"})

    def test_both_linux_architectures_and_all_native_rehearsals_are_mandatory(self):
        matrix = ci["linux"]["strategy"]["matrix"]
        self.assertEqual(set(matrix), {"include"})
        self.assertCountEqual([(leg["arch"], leg["runner"], leg["uname"]) for leg in matrix["include"]],
                              [("x86-64", "ubuntu-latest", "x86_64"),
                               ("arm64", "ubuntu-26.04-arm", "aarch64")])
        for job in (qualify["homebrew"], package):
            matrix = job["strategy"]["matrix"]
            self.assertEqual(set(matrix), {"include"})
            self.assertCountEqual([leg["target"] for leg in matrix["include"]], TRIPLES)

    def test_publication_history_names_match_the_workflows(self):
        # Actions uses the job ID when no display name is given. Called
        # workflows add their caller's name at each nesting level.
        def label(jobs, key):
            return jobs[key].get("name", key)

        prefix = label(release, "qualify") + " / "
        gates = (label(release, "tag"),
                 prefix + label(qualify, "transfer").replace("${{ github.ref }}", TAG),
                 prefix + label(qualify, "asan"), prefix + label(qualify, "draft"))
        self.assertEqual(gates, evidence.prerequisites("1.2.3"))
        package_prefix = prefix + label(qualify, "package") + " / "
        names = [package_prefix + package["name"].replace("${{ matrix.target }}", leg["target"])
                 for leg in package["strategy"]["matrix"]["include"]]
        self.assertCountEqual(names, [evidence.PACKAGE + target for target in TRIPLES])
        record, = [step for step in package["steps"] if step.get("id") == "record"]
        self.assertEqual(record["name"], "${{ steps.build.outputs.check }}")
        self.assertEqual(label(release, "draft"), evidence.DRAFT)
        attest, upload, receipt = release["draft"]["steps"][-3:]
        self.assertIn("actions/attest-build-provenance@", attest["uses"])
        self.assertEqual(attest["name"], evidence.ATTEST)
        self.assertEqual(upload["id"], "upload")
        self.assertEqual(upload["name"], evidence.UPLOAD)
        self.assertEqual(receipt["name"], evidence.RECEIPT + "${{ steps.upload.outputs.receipt }}")
        self.assertEqual(label(HOMEBREW["jobs"], "propose"), evidence.PROPOSAL)
        public, = [s for s in HOMEBREW["jobs"]["propose"]["steps"] if s.get("id") == "public"]
        self.assertEqual(public["name"], evidence.PUBLIC + "${{ steps.release.outputs.proof }}")

    def test_no_bypass_to_the_writer(self):
        self.assertEqual(release["tag"]["if"], "${{ !github.event.deleted }}")
        self.assertNotIn("if", release["qualify"])
        self.assertEqual(release["draft"]["if"], "success() && needs.qualify.outputs.qualified != ''")
        self.assertEqual(release["draft"]["runs-on"], "ubuntu-latest")
        self.assertEqual(QUALIFY["on"]["workflow_call"]["outputs"]["qualified"]["value"],
                         "${{ jobs.draft.outputs.qualified }}")
        self.assertEqual(qualify["draft"]["outputs"]["qualified"], "${{ steps.simulate.outputs.qualified }}")
        for flow in (CI, QUALIFY, PACKAGE, RELEASE, HOMEBREW):
            self.assertNotIn("continue-on-error", json.dumps(flow))
        for flow in (CI, QUALIFY, PACKAGE):
            self.assertNotIn(': "write"', json.dumps(flow))
            self.assertEqual(flow["permissions"], {"contents": "read"})
        self.assertEqual(qualify["homebrew"]["if"], "needs.transfer.outputs.rehearse == 'true'")
        self.assertEqual(qualify["package"]["if"],
                         "${{ !cancelled() && needs.transfer.result == 'success' }}")
        # The sole allowed skip is a deliberately omitted upgrade matrix.
        self.assertEqual(" ".join(qualify["draft"]["if"].split()),
                         "!cancelled() && needs.transfer.result == 'success' && "
                         "needs.asan.result == 'success' && needs.package.result == 'success' && "
                         "((github.event_name == 'push' && needs.transfer.outputs.rehearse == 'false' && "
                         "needs.homebrew.result == 'skipped') || "
                         "(needs.transfer.outputs.rehearse == 'true' && needs.homebrew.result == 'success'))")
        for job in (qualify["asan"], package):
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

    def test_only_publication_and_manual_retry_can_use_the_one_proposal_job(self):
        self.assertEqual(set(HOMEBREW["on"]), {"release", "workflow_dispatch"})
        self.assertEqual(HOMEBREW["on"]["release"]["types"], ["published"])
        self.assertEqual(set(HOMEBREW["jobs"]), {"propose"})
        job = HOMEBREW["jobs"]["propose"]
        self.assertEqual(" ".join(job["if"].split()), "github.repository == 'ziflex/sweep' && "
                         "((github.event_name == 'release' && !github.event.release.draft && "
                         "!github.event.release.prerelease) || (github.event_name == 'workflow_dispatch' "
                         "&& github.ref == 'refs/heads/main'))")
        self.assertEqual(job["permissions"], {"actions": "read", "attestations": "read",
                                              "contents": "write", "pull-requests": "write"})
        self.assertNotIn("strategy", job)
        self.assertEqual(job["runs-on"], "ubuntu-latest")
        checkout, resolve, verify, propose, recovery = job["steps"]
        self.assertEqual(checkout["with"], {"ref": MAIN, "persist-credentials": "false", "fetch-depth": "0"})
        for step, mode in ((resolve, "--resolve"), (verify, "--verify"), (propose, "--propose")):
            self.assertNotIn("if", step)
            self.assertTrue(step["run"].endswith(mode))
        self.assertEqual(verify["env"]["RESOLVED_PROOF"], "${{ steps.release.outputs.proof }}")
        self.assertEqual(propose["env"]["VALIDATED_PROOF"], verify["env"]["RESOLVED_PROOF"])
        self.assertEqual(propose["env"]["ATTESTED"], "${{ steps.public.outputs.attested }}")
        self.assertEqual(recovery["if"], "failure()")
        self.assertNotIn("GH_TOKEN", json.dumps(recovery))


class Fragments(unittest.TestCase):
    def setUp(self):
        self.lab = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.output = self.lab / "output"

    def test_ci_passed_checks_each_prerequisite_even_when_both_chains_end_green(self):
        step, = ci["passed"]["steps"]
        success = {key: {"result": "success"} for key in ci["passed"]["needs"]}
        self.assertEqual(shell(step, self.lab, NEEDS=json.dumps(success)).returncode, 0)
        for key in success:
            for result in ("failure", "skipped", "cancelled", None):
                with self.subTest(job=key, result=result):
                    needs = success.copy()
                    if result is None:
                        del needs[key]
                    else:
                        needs[key] = {"result": result}
                    status = shell(step, self.lab, NEEDS=json.dumps(needs))
                    self.assertNotEqual(status.returncode, 0)
                    self.assertIn(key.encode(), status.stdout)
                    self.assertIn((result or "missing").encode(), status.stdout)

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
        self.assertEqual(qualify["transfer"]["outputs"]["rehearse"], "${{ steps.mode.outputs.rehearse }}")
        for event, ref, cert, expected in (
                ("push", MAIN, "cert", None), ("pull_request", MAIN, "cert", None),
                ("schedule", "refs/heads/dev", "cert", None), ("schedule", MAIN, "cert", "false"),
                ("workflow_dispatch", MAIN, "cert", "false"), ("workflow_dispatch", MAIN, "", "true"),
                ("workflow_dispatch", "refs/heads/dev", "cert", "true"),
                ("workflow_dispatch", "refs/heads/Main", "cert", "true"),
                ("workflow_dispatch", TAG, "cert", "true"), ("push", TAG, "", "false"),
                ("push", TAG + "-rc.1", "cert", "false"), ("push", TAG + "+metadata", "cert", "false")):
            with self.subTest(event=event, ref=ref, cert=cert):
                self.output.write_text("")
                result = shell(step, self.lab, GITHUB_EVENT_NAME=event, GITHUB_REF=ref,
                               SWEEP_PACKAGE_CERT=cert, GITHUB_OUTPUT=str(self.output))
                self.assertEqual(result.returncode == 0, expected is not None)
                rehearse = "false" if event == "push" and ref == TAG else "true"
                text = f"records-only={expected}\nrehearse={rehearse}\n" if expected else ""
                self.assertEqual(self.output.read_text(), text)

    def test_transfer_requires_successful_package_step_and_original_digest(self):
        step = package["steps"][-2]
        self.assertEqual(step["env"]["PASSED"], "${{ steps.record.outcome }}")
        self.assertEqual(step["env"]["PACKAGE_QUALIFIED"], "${{ steps.record.outputs[matrix.target] }}")
        self.assertEqual(step["env"]["ORIGINAL"], "${{ steps.build.outputs.record }}")
        scripts = self.lab / "scripts"
        scripts.mkdir()
        (scripts / "release_transfer.py").write_text("print('staged')")
        for state, original, record, expected in (
                ("skipped", "a", "a", False), ("cancelled", "a", "a:proof", False),
                ("failure", "a", "a:proof", False), ("success", "a", "", False),
                ("success", "", "", False), ("success", "a", "b:proof", False),
                ("success", "a", "a", True), ("success", "a", "a:proof", True)):
            with self.subTest(state=state, original=original, record=record):
                result = shell(step, self.lab, PASSED=state, PACKAGE_QUALIFIED=record, ORIGINAL=original,
                               RECORDS_ONLY="true", TARGET="target", RUNNER_OS="Linux")
                self.assertEqual(b"staged" in result.stdout, expected)
                self.assertEqual(result.returncode == 0, expected)

    def test_each_homebrew_leg_must_report_success(self):
        brew = qualify["homebrew"]
        self.assertEqual(set(brew["outputs"]), TRIPLES)
        self.assertIn('homebrew_smoke.py --rehearse --target "$TARGET"', brew["steps"][-1]["run"])
        check = qualify["draft"]["steps"][1]
        self.assertEqual(check["if"], qualify["homebrew"]["if"])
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


if __name__ == "__main__":
    unittest.main()
