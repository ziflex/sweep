"""Opt-in Task 7a.D lab. Run from the checkout with the built test binary.
No project paths or existing target directory are accepted as experiment inputs.
"""
from collections import Counter
import fcntl
import os
from pathlib import Path
import selectors
import subprocess
import sys
import tempfile
import time

# An offline build and an empty HOME alone would leave the real Keychain reachable.
# Restrict Mach services by default and limit reads of file data to runtime inputs.
PROFILE = """
(version 1)
(deny default)
(import "dyld-support.sb")
(allow file-test-existence)
(allow file-read* (literal "/private" "/private/tmp"))
(allow sysctl-read process-fork process-exec file-read-metadata file-map-executable)
(allow file-read* (subpath (param "RUST")) (literal (param "TEST"))
    (subpath (param "PYTHON")) (subpath "/usr/lib") (subpath "/System/Library")
    (subpath "/dev/fd") (literal "/dev/null" "/dev/urandom" "/dev/random")
    (literal "/private/etc/localtime" "/private/etc/ssl/openssl.cnf"))
(allow file-read* file-write* (subpath (param "ROOT")))
(allow file-write-data (literal "/dev/null"))
"""

# This code runs only as a sandboxed child, never against a caller-supplied path.
MAPPINGS = """
import ctypes, mmap, os
unlinkat = ctypes.CDLL(None, use_errno=True).unlinkat
unlinkat.argtypes = (ctypes.c_int, ctypes.c_char_p, ctypes.c_int)
unlinkat.restype = ctypes.c_int
parent = os.open(".", os.O_RDONLY | os.O_DIRECTORY)
for mode in [mmap.ACCESS_READ, mmap.ACCESS_COPY, mmap.ACCESS_WRITE]:
    name = f"mapped-{mode}".encode()
    with open(name, "x+b") as f:
        f.truncate(4096)
        view = mmap.mmap(f.fileno(), 4096, access=mode, trackfd=False)
        st = os.fstat(f.fileno())
    with view:
        for fd in os.listdir("/dev/fd"):
            try:
                other = os.fstat(int(fd))
            except OSError:
                continue
            assert not os.path.samestat(st, other)
        assert view[0] == 0
        rc = unlinkat(parent, name, 0x4000)  # SDK AT_NODELETEBUSY
        error = ctypes.get_errno() if rc else 0
        assert os.path.exists(name) == (rc != 0)
        if mode != mmap.ACCESS_READ:
            view[0] = 42
            assert view[0] == 42
        print("mapped", mode, "errno", error)
    if rc:
        print("after unmap", mode, "rc", unlinkat(parent, name, 0x4000))
os.close(parent)
"""


def run_lab(root, binary, rust, *, e5_only=False):
    env = dict(HOME=str(root), TMPDIR=str(root), CARGO_HOME=str(root / "cargo"),
               PATH=str(rust / "bin"), CARGO_NET_OFFLINE="true")
    sandbox = ["/usr/bin/sandbox-exec", "-D", f"ROOT={root}", "-D", f"TEST={binary}",
               "-D", f"RUST={rust}", "-D", f"PYTHON={Path(sys.base_prefix).resolve()}",
               "-p", PROFILE]

    def run(*args, lock=None):
        # The supervisor releases its own lock on a contention event, EOF or deadline.
        # The process group is isolated. No signal is sent on a timeout.
        with subprocess.Popen([*sandbox, *args], cwd=root, env=env,
                              stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                              stderr=subprocess.STDOUT, start_new_session=True) as child:
            output = bytearray()
            if lock is not None:
                try:
                    with selectors.DefaultSelector() as selector:
                        selector.register(child.stdout, selectors.EVENT_READ)
                        deadline = time.monotonic() + 20
                        while b"Blocking" not in output:
                            remaining = deadline - time.monotonic()
                            if remaining <= 0 or not selector.select(remaining):
                                raise TimeoutError("no lock event or exit")
                            block = os.read(child.stdout.fileno(), 4096)
                            if not block:
                                break
                            output.extend(block)
                finally:
                    fcntl.flock(lock, fcntl.LOCK_UN)
            output.extend(child.communicate(timeout=60)[0])
            if child.returncode:
                raise RuntimeError(child.returncode, output.decode(errors="replace").replace(str(root), "<lab>"))
            return output.decode(errors="replace")

    if e5_only:
        print(run(binary, "--ignored", "--exact", "qualification_contexts", "--nocapture"))
        return
    print(run(binary, "--ignored", "--test-threads=1", "--nocapture"))
    print(run(Path(sys.executable).resolve(), "-I", "-B", "-c", MAPPINGS))
    (root / "src").mkdir()
    (root / "src/lib.rs").write_text("pub fn example() {}\n")
    (root / "Cargo.toml").write_text('[package]\nname="lab"\nversion="0.1.0"\nedition="2024"\n')
    check = (rust / "bin/cargo", "check", "--offline", "--color", "never")
    run(*check)
    print("markers", [name for name in ["CACHEDIR.TAG", ".rustc_info.json"]
                      if (root / "target" / name).is_file()])
    # cargo check does not normally lock the artifact directory. Compare cargo build.
    for operation in ["check", "build"]:
        command = (check[0], operation, *check[2:])
        if operation == "build":
            run(*command)
        members = [(base / name).lstat() for base, _, names in (root / "target").walk()
                   for name in names]
        groups = Counter((m.st_dev, m.st_ino, m.st_birthtime) for m in members)
        print(operation, "non-directories", len(members), "multiple links",
              sum(m.st_nlink > 1 for m in members), "link discrepancies",
              sum(m.st_nlink != groups[m.st_dev, m.st_ino, m.st_birthtime] for m in members))
        compare_locks(root, run, command)


def compare_locks(root, run, command):
    for name in [".cargo-build-lock", ".cargo-lock", ".cargo-artifact-lock"]:
        path = root / "target/debug" / name
        if not path.exists():
            print(command[1], name, "absent")
            continue
        with path.open("rb") as held:
            for extra in [(), ("--release",)]:
                fcntl.flock(held, fcntl.LOCK_EX | fcntl.LOCK_NB)
                output = run(*command, *extra, lock=held)
                print(command[1], name, "release" if extra else "debug", "Blocking" in output)


if __name__ == "__main__":
    if sys.platform != "darwin" or sys.version_info < (3, 13) or not __debug__:
        sys.exit("Requires Darwin and Python 3.13+ with assertions")
    exe = Path(sys.argv[1]).resolve(strict=True)
    if not (exe.is_relative_to(Path("target/debug").resolve())
            and exe.name.startswith("execution_safety-") and os.access(exe, os.X_OK)):
        sys.exit("Expected the local execution_safety test binary")
    toolchain = Path(subprocess.check_output(
        ["rustup", "which", "--toolchain", "1.100.1", "rustc"], text=True).strip()).parent.parent
    with tempfile.TemporaryDirectory(dir="/private/tmp") as temp:
        if sys.argv[2:] not in ([], ["--e5-only"]):
            sys.exit("Expected no option or --e5-only")
        run_lab(Path(temp), exe, toolchain, e5_only=bool(sys.argv[2:]))
