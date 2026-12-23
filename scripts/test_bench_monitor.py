"""Offline controls for the performance workflow. No timings or external tools."""

import copy
import json
from pathlib import Path
import tempfile
import unittest

import bench_monitor as monitor


NAME = "engine/workers/4"


def sample(ns, margin=1):
    return dict(ns=ns, low=ns - margin, high=ns + margin)


def observation(ns, **overrides):
    record = dict(sha="a" * 40, time="2026-01-01T00:00:00Z", quick=False,
                  environment=dict(system="Linux", arch="x86_64", cpu="test", cpus=4,
                                   rustc="rustc test", image="test", options=monitor.OPTIONS),
                  build_and_list_s=10, measurement_s=20,
                  suites={"engine": "fixture"}, rows={NAME: sample(ns)})
    record.update(overrides)
    return record


class Results(unittest.TestCase):
    def test_inventory(self):
        listing = "fixture diagnostic\n" + "".join(f"{s}/work: benchmark\n" for s in monitor.TARGETS)
        self.assertEqual(len(monitor.inventory(listing, False)), len(monitor.TARGETS))
        for invalid in ["", listing + listing, listing.replace("engine/", "other/")]:
            with self.assertRaises(ValueError):
                monitor.inventory(invalid, False)
        quick = "".join(f"{s}: benchmark\n" for s in monitor.QUICK)
        self.assertEqual(monitor.inventory(quick, True), set(monitor.QUICK))
        with self.assertRaises(ValueError):
            monitor.inventory(quick.replace(NAME, "unknown"), True)

    def test_fresh_complete_data_only(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for leaf in ["base", "new"]:
                path = root / "engine" / leaf
                path.mkdir(parents=True)
                (path / "benchmark.json").write_text(json.dumps(dict(full_id=NAME, title="short")))
                bounds = dict(lower_bound=99, upper_bound=101)
                estimate = dict(point_estimate=100, confidence_interval=bounds)
                (path / "estimates.json").write_text(json.dumps(dict(median=estimate)))
                (path / "sample.json").write_text(json.dumps(dict(iters=[1] * 10, times=[100] * 10)))
            self.assertEqual(monitor.collect(root, {"short"}), {NAME: sample(100)})
            with self.assertRaises(ValueError):
                monitor.collect(root, {"short", "missing"})
            (path / "sample.json").write_text('{"iters": [], "times": []}')
            with self.assertRaises(ValueError):
                monitor.collect(root, {"short"})

    def test_invalid_values(self):
        for bad in [0, -4, float("nan"), float("inf")]:
            with self.assertRaises(ValueError):
                monitor.validate(sample(bad))
        with self.assertRaises(ValueError):
            monitor.validate(sample(10, -1))


class Comparison(unittest.TestCase):
    def test_noise_and_improvements(self):
        for value, margin in [(80, 1), (114, 1), (120, 25)]:
            self.assertFalse(monitor.compare(sample(value, margin), [sample(100)])[2])
        self.assertFalse(monitor.compare(sample(120), [sample(x) for x in [90, 100, 110]])[2])
        self.assertTrue(monitor.compare(sample(115), [sample(100)])[2])

    def test_no_false_baselines(self):
        current = observation(130)
        history = [observation(100, quick=True), observation(100, suites={"engine": "changed"})]
        for key in current["environment"]:
            other = copy.deepcopy(current)
            other["environment"][key] = "different"
            history.append(other)
        for records in [[], history]:
            summary, warnings = monitor.report(current, records)
            self.assertIn("No comparable baseline", summary)
            self.assertIn("0 compared", summary)
            self.assertEqual(warnings, [])

    def test_history_window_and_advisory(self):
        history = [observation(150)] * 6 + [observation(100)] * 4 + [observation(500)]
        summary, warnings = monitor.report(observation(125), history)
        self.assertEqual(len(warnings), 1)
        self.assertIn("+25.0%", summary)
        self.assertIn("Check slowdown", summary)
        self.assertIn("100 ns → 100 ns → 100 ns → 100 ns → 500 ns", summary)
        self.assertIn("Timing is advisory", summary)

    def test_pr_uses_base_and_reports_missing_cases(self):
        base = observation(100, quick=True)
        base["rows"]["engine/removed"] = sample(100)
        summary, warnings = monitor.report(observation(150, quick=True), [observation(150)], base)
        self.assertEqual(len(warnings), 1)
        self.assertIn("+50.0%", summary)
        self.assertIn("engine/removed", summary)
        self.assertIn("Same-runner PR base", summary)


if __name__ == "__main__":
    unittest.main()
