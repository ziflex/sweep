"""Move qualified packages between runners without publishing executable bytes.

The artifact store is readable by repository readers. Only the assembly
runner can open the CMS envelopes. The record digest still travels separately.
"""

import argparse
import os
from pathlib import Path
import subprocess
import sys

import release_archive as archive
from release_archive import Failure, RECORD, TARGETS, require
from release_draft import ARTIFACT, candidate, checkout_identity

ENVELOPE = "archive.cms"


def cms(path, pem, *options):
    """Keep key material off disk and release output only after a successful exit."""
    require(pem.strip(), "missing package transfer certificate or key")
    result = subprocess.run(["openssl", "cms", "-binary", "-in", path, *options],
                            input=pem.encode(), capture_output=True)
    require(result.returncode == 0 and result.stdout, "package transfer failed")
    return result.stdout


def stage(package, output, name, certificate):
    """Build a fresh allowlist for upload. None explicitly selects record-only CI."""
    output.mkdir(mode=0o700)
    if certificate is not None:
        encrypted = cms(package / name, certificate, "-encrypt", "-outform", "DER",
                        "-aes-256-gcm", "-recip", "/dev/stdin", "-keyopt",
                        "rsa_padding_mode:oaep", "-keyopt", "rsa_oaep_md:sha256")
        (output / ENVELOPE).write_bytes(encrypted)
    (output / RECORD).write_bytes((package / RECORD).read_bytes())


def unseal(artifacts, output, version, key):
    """Restore just the two inputs per target for the existing draft gates."""
    require(set(os.listdir(artifacts)) == {ARTIFACT + t.triple for t in TARGETS},
            "package artifacts")
    output.mkdir(mode=0o700)
    for target in TARGETS:
        source = artifacts / (ARTIFACT + target.triple)
        require(not source.is_symlink() and set(os.listdir(source)) == {RECORD, ENVELOPE},
                "expected encrypted package")
        for name, limit in ((RECORD, 1 << 20), (ENVELOPE, archive.MAX_ARCHIVE + (1 << 20))):
            file = source / name
            require(not file.is_symlink() and file.is_file() and 0 < file.stat().st_size <= limit,
                    "package transfer input")
        data = cms(source / ENVELOPE, key, "-decrypt", "-inform", "DER", "-inkey", "/dev/stdin")
        dest = output / source.name
        dest.mkdir()
        (dest / archive.archive_name(version, target)).write_bytes(data)
        (dest / RECORD).write_bytes((source / RECORD).read_bytes())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--stage", choices=[t.triple for t in TARGETS])
    mode.add_argument("--unseal", action="store_true")
    parser.add_argument("--records-only", action="store_true")
    parser.add_argument("source", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    key = os.environ.pop("SWEEP_PACKAGE_KEY", "")
    try:
        version, revision = checkout_identity()
        if args.unseal:
            require(not args.records_only, "cannot decrypt a record-only rehearsal")
            unseal(args.source, args.output, version, key)
        else:
            target = next(t for t in TARGETS if t.triple == args.stage)
            _, qualified, _ = candidate(args.source, target, version, revision)
            require(qualified == os.environ.get("PACKAGE_QUALIFIED"),
                    "missing or changed package qualification")
            cert = None if args.records_only else os.environ.get("SWEEP_PACKAGE_CERT", "")
            stage(args.source, args.output, archive.archive_name(version, target), cert)
    except (Failure, OSError, subprocess.CalledProcessError) as error:
        print(error if isinstance(error, Failure) else "package transfer failed", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
