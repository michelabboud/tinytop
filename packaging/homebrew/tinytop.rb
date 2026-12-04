class Tinytop < Formula
  desc "Standalone local workstation monitoring dashboard and Rust telemetry daemon"
  homepage "https://github.com/michelabboud/tinytop"
  version "0.26.1"
  license "Apache-2.0"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/michelabboud/tinytop/releases/download/v#{version}/tinytop-agent-macos-aarch64"
      sha256 "094814c0852a340eeac862eb14e75556d716570c01090a78d773b27d049768b6"
    else
      url "https://github.com/michelabboud/tinytop/releases/download/v#{version}/tinytop-agent-macos-x86_64"
      sha256 "71f80f9864c73d9411539c036efba7d50936fb510ff073584d926332d377d02e"
    end
  end

  on_linux do
    if Hardware::CPU.intel?
      url "https://github.com/michelabboud/tinytop/releases/download/v#{version}/tinytop-agent-linux-x86_64"
      sha256 "98ab0ab68ce6210c5147097aaf0babf47a77cbb587d175cd27948d7c7d8b3de6"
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
