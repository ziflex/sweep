"""Serial mount transition for the private lab created by linux_mounts.sh.

Run as the ordinary test account, after the stable mount tests and before
the caller's unconditional teardown. Only setup and teardown use sudo.
"""

import os
from pathlib import Path
import socket
import subprocess
import tempfile


CASE = "execute::linux_fixtures::mount_identity_transition"


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def stack(lab, target):
    """Verify the private loop mount and the ordered layers at tree/bind."""
    records = [line.split() for line in Path("/proc/self/mountinfo").read_bytes().splitlines()]

    def at(path):
        raw = os.fsencode(path)
        # Only unescaped fixture paths can match. Never guess a mount.
        return [row for row in records if row[4] == raw]

    def private_ext4(row, root):
        return (row[3] == root and row[6:8] == [b"-", b"ext4"]
                and b"rw" in row[5].split(b","))

    base, = at(lab)
    require(private_ext4(base, b"/") and base[8].startswith(b"/dev/loop"),
            "expected a private ext4 loop fixture")
    require(not at(lab / "tree") and not at(lab / "src"), "unexpected submount")
    require(os.path.samefile(lab / "src", target), "wrong bind source")
    layers = at(target)
    ids = [base[0]]
    while layers:
        layer, = [row for row in layers if row[1] == ids[-1]]
        require(private_ext4(layer, b"/src") and layer[2] == base[2],
                "unexpected bind layer")
        ids.append(layer[0])
        layers.remove(layer)
    return ids


def main():
    require(os.getuid() != 0, "run the controller as the test account")
    lab = Path(os.environ["SWEEP_LINUX_MOUNTS"]).resolve(strict=True)
    target = lab / "tree/bind"
    for path in [lab / "src", target]:
        require(path.resolve(strict=True) == path, "unexpected fixture symlink")
    lower = stack(lab, target)
    require(len(lower) == 2, "expected one bind before setup")
    subprocess.run(["sudo", "-n", "mount", "--bind", "--", lab / "src", target],
                   check=True, timeout=20)
    upper = stack(lab, target)
    require(len(upper) == 3 and upper[:-1] == lower, "unexpected upper mount")

    with tempfile.TemporaryDirectory(dir="/tmp") as tmp, socket.socket(socket.AF_UNIX) as gate:
        address = str(Path(tmp) / "gate")
        gate.bind(address)
        gate.listen(1)
        gate.settimeout(60)
        env = dict(os.environ, SWEEP_MOUNT_CHANGE=address, SWEEP_REMOVAL_FIXTURES="required")
        command = ["cargo", "test", "--locked", "--lib", CASE, "--", "--exact", "--nocapture"]
        with subprocess.Popen(command, env=env) as test:
            try:
                connection, _ = gate.accept()
                with connection:
                    connection.settimeout(30)
                    require(connection.recv(1) == b"R", "missing ready signal")
                    require(stack(lab, target) == upper, "stack changed before teardown")
                    subprocess.run(["sudo", "-n", "umount", "--", target],
                                   check=True, timeout=20)
                    require(stack(lab, target) == lower, "wrong mount exposed")
                    connection.sendall(b"K")
                require(test.wait(timeout=60) == 0, "mount transition failed")
            finally:
                if test.poll() is None:
                    test.kill()


if __name__ == "__main__":
    main()
