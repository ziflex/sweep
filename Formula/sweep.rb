class Sweep < Formula
  desc "Storage analyzer for developer machines"
  homepage "https://github.com/ziflex/sweep"
  version "0.2.0"
  license "MIT"

  on_macos do
    depends_on arch: :arm64
    url "https://github.com/ziflex/sweep/releases/download/v0.2.0/sweep-0.2.0-aarch64-apple-darwin.zip"
    sha256 "6c6552898adec443268693acaac49d1cee89f281401ff8db85e7de70738beb2b"
  end

  on_linux do
    on_arm do
      depends_on arch: :arm64
      url "https://github.com/ziflex/sweep/releases/download/v0.2.0/sweep-0.2.0-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "14b187849cd423a42435af04535ca9f481a00714cf64ad19aad1f8394d0c1429"
    end
    on_intel do
      depends_on arch: :x86_64
      url "https://github.com/ziflex/sweep/releases/download/v0.2.0/sweep-0.2.0-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "64fb4370f3e9f217859ca347e2962af468ed5ec2939a1bcd1f0fd3f3fe7fdbc8"
    end
  end

  def install
    bin.install "sweep"
    doc.install "LICENSE", "THIRD-PARTY-NOTICES.txt"
  end

  test do
    assert_match "sweep #{version} (commit ", shell_output("#{bin}/sweep version")
    assert_match "Usage: sweep", shell_output("#{bin}/sweep --help")
    (testpath/"fixture").mkpath
    (testpath/"fixture/sample").write "sweep"
    report = JSON.parse(shell_output("#{bin}/sweep scan fixture --json --no-progress"))
    assert_equal "scan", report.fetch("kind")
    assert_equal 1, report.fetch("schema_version")
    assert_equal true, report.dig("scan", "complete")
    assert_equal 1, report.dig("totals", "files")
  end
end
