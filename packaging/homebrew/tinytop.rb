class Tinytop < Formula
  desc "Standalone local workstation monitoring dashboard and Rust telemetry daemon"
  homepage "https://github.com/michelabboud/tinytop"
  version "0.26.1"
  license "Apache-2.0"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/michelabboud/tinytop/releases/download/v#{version}/tinytop-agent-macos-aarch64"
      sha256 "64d0f2fef69c5049af49e5e4dd28d347880edf1dacb3c930e368dcbd071df27f"
    else
      url "https://github.com/michelabboud/tinytop/releases/download/v#{version}/tinytop-agent-macos-x86_64"
      sha256 "ad3fa8940c24a0bcb8e4605035f43a78695ffe7ca72addd3a47c583abf015029"
    end
  end

  on_linux do
    if Hardware::CPU.intel?
      url "https://github.com/michelabboud/tinytop/releases/download/v#{version}/tinytop-agent-linux-x86_64"
      sha256 "a17b510c63b41b71c08f66961ebedbbdd5fda6931eb7f6b969e9806c3782e006"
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
