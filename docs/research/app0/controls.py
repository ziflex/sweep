"""Small offline regressions. Mutate a copy of saved facts or supply nodes in memory."""
from copy import deepcopy
import json
from pathlib import Path
import plistlib

from fixtures import ATLAS, OTHER
from lookup import Lookup
from tables import verify_case


def wrong_copy(mac):
    path = Path(__file__).parent / ("macos" if mac else "linux") / "cases.jsonl"
    original = next(r for r in map(json.loads, path.read_text().splitlines()) if r["case"] == "namesake")
    verify_case(original, mac)
    for problem in ("reference", "measurement"):
        row = deepcopy(original)
        refs = {v[0]: v for v in row["evidence"]["refs"].values()}
        if problem == "reference":
            refs[ATLAS][3] = refs[OTHER][3]
        else:
            row["evidence"]["payloads"][refs[ATLAS][3]][1] = 0
        try:
            verify_case(row, mac)
        except ValueError as error:
            assert str(error) == f"namesake {problem} mismatch"
        else:
            raise AssertionError(f"wrong {problem} accepted")


class Synthetic(Lookup):
    def read(self, path, header=False):
        if path.endswith(".desktop"):
            return b"[Desktop Entry]\nType=Application\nName=Atlas\nExec=/home/bin/atlas\n"
        return plistlib.dumps({"CFBundleIdentifier": ATLAS, "CFBundleExecutable": "Atlas",
                               "CFBundleName": "Atlas", "CFBundlePackageType": "APPL"})


def target_states():
    app = "/Applications/Atlas.app"
    launcher = "/usr/share/applications/org.example.Atlas.desktop"
    for state in ("scanned", "unreadable", "other_filesystem", "not_scanned", "excluded"):
        target = dict(kind="file", state=state, complete=state not in ("unreadable", "not_scanned"),
                      logical_bytes=0, allocated_bytes=0)
        partial = dict(kind="dir", state="scanned", complete=False, logical_bytes=777, allocated_bytes=4096)
        mac = Synthetic(-1, {app: partial, app + "/Contents/MacOS/Atlas": target}, {})
        mac.mac()
        linux = Synthetic(-1, {launcher: dict(target, state="scanned"), "/home/bin/atlas": target}, {})
        linux.linux({"XDG_DATA_DIRS": "/usr/share"})
        if state == "scanned":
            assert linux.payloads == {"/home/bin/atlas": [0, 0, True]}
            assert mac.payloads == {app: [777, 4096, False]}
        else:
            for result in (mac, linux):
                assert not result.payloads and result.gaps
                assert [r[3] for r in result.refs.values()] == [None]


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Enable assertions")
    wrong_copy(True)
    wrong_copy(False)
    target_states()
    print("Passed wrong-copy, changed-size and target-state controls on both layouts")
