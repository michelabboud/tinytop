class Tinytop < Formula
  desc "Standalone local workstation monitoring dashboard and Rust telemetry daemon"
  homepage "https://github.com/michelabboud/tinytop"
  version "0.26.0"
  license "Apache-2.0"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/michelabboud/tinytop/releases/download/v#{version}/tinytop-agent-macos-aarch64"
      # Populate from tinytop-agent-macos-aarch64.sha256 when publishing a release.
      sha256 :no_check
    else
      url "https://github.com/michelabboud/tinytop/releases/download/v#{version}/tinytop-agent-macos-x86_64"
      # Populate from tinytop-agent-macos-x86_64.sha256 when publishing a release.
      sha256 :no_check
    end
  end

  on_linux do
    if Hardware::CPU.intel?
      url "https://github.com/michelabboud/tinytop/releases/download/v#{version}/tinytop-agent-linux-x86_64"
      # Populate from tinytop-agent-linux-x86_64.sha256 when publishing a release.
      sha256 :no_check
    end
  end

  def install
    binary = Dir["tinytop-agent*"].first
    bin.install binary => "tinytop-agent"
  end

  service do
    run [opt_bin/"tinytop-agent", "serve", "--host", "127.0.0.1", "--port", "4274"]
    keep_alive true
    log_path var/"log/tinytop.log"
    error_log_path var/"log/tinytop.err.log"
  end

  test do
    assert_match "TinyTop", shell_output("#{bin}/tinytop-agent --help")
  end
end
