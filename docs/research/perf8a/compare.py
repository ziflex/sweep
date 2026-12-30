"""Repeat unchanged Explorer rescans with a process-local malloc control."""

import argparse
from pathlib import Path
import sys
import tempfile

from observe import emit, measure


def run(root, home, case, trial, cache_off):
    home.mkdir()
    stages = {}
    files, width, depth, _ = measure.CASES[case]

    def record(pid, name, reading):
        if name == "first" or name.startswith("rescan"):
            label = "0" if name == "first" else name[6:]
            if int(label) != len(stages):
                raise ValueError("unexpected rescan ordinal")
            rss, footprint = measure.memory(pid)
            stages[label] = dict(rss=rss, footprint=footprint)

    measure.explorer(
        Path("target/release/sweep").resolve(),
        home,
        root,
        10,
        False,
        files,
        False,
        True,
        1.0,
        observe=record,
        cache_off=cache_off,
    )
    if len(stages) != 11:
        raise ValueError("missing samples")
    emit(
        dict(
            case=case,
            mode="direct",
            build="release",
            trial=trial,
            files=files,
            dirs=1 + files // width * (1 + depth),
            cache_off=cache_off,
            stages=stages,
        )
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("case", choices=("large", "long"))
    case = parser.parse_args().case
    if sys.platform != "darwin":
        parser.error("requires macOS")
    with tempfile.TemporaryDirectory(dir=".") as tmp:
        base = Path(tmp).resolve()
        root = base / "sample"
        measure.fixture(root, *measure.CASES[case])
        for n, off in enumerate([False, True, True, False], 1):
            run(root, base / f"home{n}", case, n, off)
