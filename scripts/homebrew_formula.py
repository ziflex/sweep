"""One Ruby renderer and the inputs each native package job can prove."""

import json
import re

import release_archive as archive
from release_archive import LINUX_ARM64, LINUX_X86_64, MACOS, require, sha256

REPO = "ziflex/sweep"
FORMULA = "Formula/sweep.rb"
NUMBER = r"(?:0|[1-9][0-9]*)"
VERSION = re.compile(rf"{NUMBER}\.{NUMBER}\.{NUMBER}")
DIGEST = re.compile("[0-9a-f]{64}")


def version_of(tag):
    require(tag.startswith("v") and VERSION.fullmatch(tag[1:]), "expected stable tag vX.Y.Z")
    return tag[1:]


def url(version, name):
    return f"https://github.com/{REPO}/releases/download/v{version}/{name}"


def formula(version, digests):
    """The tap's one formula. digests maps all three archive names to their SHA-256.

    Homebrew applies on_macos to Intel Macs too, so the requirement there refuses them.
    Without any URL the formula would fail to load instead, on every host
    that checks the tap for all systems.
    """
    require(VERSION.fullmatch(version) and digests.keys() == set(archive.archive_names(version))
            and all(DIGEST.fullmatch(digest) for digest in digests.values()), "formula inputs")
    mac, arm, intel = (archive.archive_name(version, target)
                       for target in (MACOS, LINUX_ARM64, LINUX_X86_64))
    return f'''class Sweep < Formula
  desc "Storage analyzer for developer machines"
  homepage "https://github.com/{REPO}"
  version "{version}"
  license "MIT"

  on_macos do
    depends_on arch: :arm64
    url "{url(version, mac)}"
    sha256 "{digests[mac]}"
  end

  on_linux do
    on_arm do
      depends_on arch: :arm64
      url "{url(version, arm)}"
      sha256 "{digests[arm]}"
    end
    on_intel do
      depends_on arch: :x86_64
      url "{url(version, intel)}"
      sha256 "{digests[intel]}"
    end
  end

  def install
    bin.install "sweep"
    doc.install "LICENSE", "THIRD-PARTY-NOTICES.txt"
  end

  test do
    assert_match "sweep #{{version}} (commit ", shell_output("#{{bin}}/sweep version")
    assert_match "Usage: sweep", shell_output("#{{bin}}/sweep --help")
    (testpath/"fixture").mkpath
    (testpath/"fixture/sample").write "sweep"
    report = JSON.parse(shell_output("#{{bin}}/sweep scan fixture --json --no-progress"))
    assert_equal "scan", report.fetch("kind")
    assert_equal 1, report.fetch("schema_version")
    assert_equal true, report.dig("scan", "complete")
    assert_equal 1, report.dig("totals", "files")
  end
end
'''.encode("ascii")


def native_digests(version, name, digest):
    """Only the other two archives are unavailable to a package job."""
    return {other: digest if other == name else sha256(other.encode())
            for other in archive.archive_names(version)}


def install_proof(version, revision, target, size, digest):
    """Reproducible after publication, without the private tap's random port."""
    name = archive.archive_name(version, target)
    ruby = formula(version, native_digests(version, name, digest))
    identity = ["BREW.4", version, revision, target.triple, name, size, digest]
    return sha256(json.dumps(identity).encode() + ruby)


def check_name(target, digest, proof):
    return (f"Test Homebrew {target.triple} {digest} {proof}" if proof
            else f"Verify prerelease {target.triple}")


def check_formula(version, digests, ruby):
    """Substitute only the two stand-in checksum fields in each native recipe."""
    blocks = ("on_macos", "on_arm", "on_intel")
    lines = "\n".join(line.strip() for line in ruby.decode().splitlines())
    for block, name in zip(blocks, archive.archive_names(version), strict=True):
        digest = digests[name]
        arch = "x86_64" if block == "on_intel" else "arm64"
        fields = [f"{block} do", f"depends_on arch: :{arch}",
                  f'url "{url(version, name)}"', f'sha256 "{digest}"']
        require("\n".join(fields) in lines, "Homebrew platform mapping")
        local = native_digests(version, name, digest)
        tested = formula(version, local)
        for other in local:
            if other == name:
                continue
            field = f'sha256 "{local[other]}"'.encode()
            require(tested.count(field) == 1, "ambiguous Homebrew checksum")
            tested = tested.replace(field, f'sha256 "{digests[other]}"'.encode())
        require(tested == ruby, "formula differs from the native install")
