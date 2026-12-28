class Sweep < Formula
  desc "Storage analyzer for developer machines"
  homepage "https://github.com/ziflex/sweep"
  version "0.1.0"
  license "MIT"

  on_macos do
    depends_on arch: :arm64
    url "https://github.com/ziflex/sweep/releases/download/v0.1.0/sweep-0.1.0-aarch64-apple-darwin.zip"
    sha256 "a9837935e8b4bf55497f7a59ca3cfc48003c3832d368247a69020def0e99f38c"
  end

  on_linux do
    on_arm do
      depends_on arch: :arm64
      url "https://github.com/ziflex/sweep/releases/download/v0.1.0/sweep-0.1.0-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "685051f7c0bab62887d24a7770ab305e3f0037aa18fc3980ef63914488f5fd57"
    end
    on_intel do
      depends_on arch: :x86_64
      url "https://github.com/ziflex/sweep/releases/download/v0.1.0/sweep-0.1.0-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "af6c1643ab8f64f1d6d8ebac151a7b0997914ed04476fd9935a4018d306caacf"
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
