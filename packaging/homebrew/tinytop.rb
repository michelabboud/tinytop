class Tinytop < Formula
  desc "Standalone local workstation monitoring dashboard and Rust telemetry daemon"
  homepage "https://github.com/michelabboud/tinytop"
  version "0.32.0"
  license "Apache-2.0"

  on_macos do
    on_arm do
      url "https://github.com/michelabboud/tinytop/releases/download/v#{version}/tinytop-macos-aarch64"
      sha256 "a3d339299bf9b0acaa59a3bb1843b40cfa9ee6a13debfcaf789b2640639ec281"
    end

    on_intel do
      url "https://github.com/michelabboud/tinytop/releases/download/v#{version}/tinytop-macos-x86_64"
      sha256 "9e7567d94414426c57094c06c2463bd73ac1e8eaf515b7ab427215a136e07b62"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/michelabboud/tinytop/releases/download/v#{version}/tinytop-linux-aarch64"
      sha256 "c214461fece63aa35e02b6a81b1adfc868755873a3373d21309a2f8ccdbffe73"
    end

    on_intel do
      url "https://github.com/michelabboud/tinytop/releases/download/v#{version}/tinytop-linux-x86_64"
      sha256 "0bbc125da9aab0ac6b07096d29708784c574d57ee462225fc6ac73fc2db4a248"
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
