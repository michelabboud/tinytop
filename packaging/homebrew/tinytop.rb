class Tinytop < Formula
  desc "Standalone local workstation monitoring dashboard and Rust telemetry daemon"
  homepage "https://github.com/michelabboud/tinytop"
  version "0.27.0"
  license "Apache-2.0"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/michelabboud/tinytop/releases/download/v#{version}/tinytop-agent-macos-aarch64"
      sha256 "f26f74d1e211c31c0c55deb400281c7c57a2da54a52da039a16a85e1d0896a1a"
    else
      url "https://github.com/michelabboud/tinytop/releases/download/v#{version}/tinytop-agent-macos-x86_64"
      sha256 "ca4292e2e421219ba6344773bdecbf16b26516bd0443430f8d4980b4f4ad207d"
    end
  end

  on_linux do
    if Hardware::CPU.intel?
      url "https://github.com/michelabboud/tinytop/releases/download/v#{version}/tinytop-agent-linux-x86_64"
      sha256 "37d5d8689b902439a6e1c8c14953bef6606e668d3876185734ac2fbd35c207c1"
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
