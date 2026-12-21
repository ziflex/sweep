#!/usr/bin/env python3
"""Report advisory Rust style findings. See docs/rust-style.md."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import tomllib


ROOT = Path(__file__).resolve().parents[1]
REQUIRED_STYLE_KEYS = {
    "source-item-ordering",
    "module-items-ordered-within-groupings",
    "inherent-impl-lint-scope",
    "too-many-lines-threshold",
    "too-many-arguments-threshold",
    "excessive-nesting-threshold",
    "cognitive-complexity-threshold",
}
LINTS = (
    "clippy::arbitrary_source_item_ordering",
    "clippy::multiple_inherent_impl",
    "clippy::too_many_lines",
    "clippy::too_many_arguments",
    "clippy::excessive_nesting",
    "clippy::cognitive_complexity",
    "clippy::items_after_statements",
    "clippy::items_after_test_module",
    "clippy::tests_outside_test_module",
    "clippy::allow_attributes_without_reason",
)


def configuration():
    # CLIPPY_CONF_DIR replaces normal lookup. Keep the live read-only policy
    # and reject duplicate keys before invoking Clippy.
    policy = (ROOT / "clippy.toml").read_text(encoding="utf-8")
    if not tomllib.loads(policy).get("disallowed-methods"):
        raise ValueError("missing read-only guard in clippy.toml")

    style = (ROOT / "scripts/clippy-style.toml").read_text(encoding="utf-8")
    missing = sorted(REQUIRED_STYLE_KEYS.difference(tomllib.loads(style)))
    if missing:
        raise ValueError(f"missing required keys in scripts/clippy-style.toml: {', '.join(missing)}")

    combined = policy + "\n" + style
    tomllib.loads(combined)
    return combined


def collect(lines):
    findings = {lint: {} for lint in LINTS}
    finished = False
    for line in lines:
        event = json.loads(line)
        if event["reason"] == "build-finished":
            finished = event["success"]
        if event["reason"] != "compiler-message":
            continue

        message = event["message"]
        lint = (message["code"] or {}).get("code")
        if message["level"] != "warning" or lint not in findings:
            print(message["rendered"] or message["message"], file=sys.stderr)
            continue

        # Cargo can compile a file for several targets, including via #[path].
        span = next((s for s in message["spans"] if s["is_primary"]), None)
        if span is None:
            raise ValueError(f"{lint} has no primary location")
        location = os.path.normpath(span["file_name"]), span["line_start"], span["column_start"]
        findings[lint][location] = message["message"]
    if not finished:
        raise ValueError("Clippy did not finish successfully")
    return findings


def audit():
    command = [
        "cargo", "clippy", "--locked", "--all-targets", "--all-features",
        "--message-format=json", "--", "-Dunknown_lints", "-Drenamed_and_removed_lints",
        *(f"-W{lint}" for lint in LINTS),
    ]
    with tempfile.TemporaryDirectory(prefix="sweep-style-") as directory:
        Path(directory, "clippy.toml").write_text(configuration(), encoding="utf-8")
        env = dict(os.environ, CLIPPY_CONF_DIR=directory)
        with subprocess.Popen(command, cwd=ROOT, env=env, stdout=subprocess.PIPE,
                              encoding="utf-8") as cargo:
            findings = collect(cargo.stdout)
            if cargo.wait():
                raise ValueError(f"Clippy exited with {cargo.returncode}")
    return findings


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--details", action="store_true", help="print every location")
    args = parser.parse_args()
    findings = audit()
    print("Advisory Rust style diagnostics" + ("" if args.details else " (first example per lint)"))
    for lint, locations in findings.items():
        files = {path for path, _, _ in locations}
        print(f"{lint}: {len(locations)} findings in {len(files)} files")
        rows = sorted(locations.items())
        if not args.details:
            rows = rows[:1]
        for (path, line, column), message in rows:
            print(f"  {path}:{line}:{column}: {message}")


if __name__ == "__main__":
    try:
        main()
    except (KeyError, OSError, TypeError, ValueError) as error:
        sys.exit(f"Style audit failed: {error}")
