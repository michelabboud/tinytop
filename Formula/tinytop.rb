class Tinytop < Formula
  desc "Standalone local workstation monitoring dashboard and Rust telemetry daemon"
  homepage "https://github.com/michelabboud/tinytop"
  version "0.29.3"
  license "Apache-2.0"

  on_macos do
    on_arm do
      url "https://github.com/michelabboud/tinytop/releases/download/v#{version}/tinytop-macos-aarch64"
      sha256 "a942a0f8a7c7b04956ce86401df7a0ade03ce4f9c571d73182273c49846983a3"
    end

    on_intel do
      url "https://github.com/michelabboud/tinytop/releases/download/v#{version}/tinytop-macos-x86_64"
      sha256 "6de352b3aefcaa54d90bab9f618b22e03d30ec86fc86e4d87c900ddf3e522ba4"
    end
  end

  on_linux do
    on_intel do
      url "https://github.com/michelabboud/tinytop/releases/download/v#{version}/tinytop-linux-x86_64"
      sha256 "f4835a10758ad9d6cc4b7ea80457438e764fe6a2d77d8128d0f2e58b3c6abe23"
    end
  end

  def install
    binary = Dir["tinytop-*"].first
    bin.install binary => "tinytop"
  end

  service do
    run [opt_bin/"tinytop", "serve", "--host", "127.0.0.1", "--port", "4274"]
    keep_alive true
    log_path var/"log/tinytop.log"
    error_log_path var/"log/tinytop.err.log"
  end

  test do
    assert_match "TinyTop", shell_output("#{bin}/tinytop --help")
  end
end
