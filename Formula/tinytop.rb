class Tinytop < Formula
  desc "Standalone local workstation monitoring dashboard and Rust telemetry daemon"
  homepage "https://github.com/michelabboud/tinytop"
  version "0.31.1"
  license "Apache-2.0"

  on_macos do
    on_arm do
      url "https://github.com/michelabboud/tinytop/releases/download/v#{version}/tinytop-macos-aarch64"
      sha256 "bf43accc1ca477ec3043d023d7590a79b1f20c0f9489f2e6485feb17d5d8e4c8"
    end

    on_intel do
      url "https://github.com/michelabboud/tinytop/releases/download/v#{version}/tinytop-macos-x86_64"
      sha256 "93fa0ec80783a0c93fefdb51f626826dc53eff8e4c2fbf9cd2e0938b95939e96"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/michelabboud/tinytop/releases/download/v#{version}/tinytop-linux-aarch64"
      sha256 "2c947ad52d08e28f21b8845e2882d10e81856d0eadf32b02968152efe6cade17"
    end

    on_intel do
      url "https://github.com/michelabboud/tinytop/releases/download/v#{version}/tinytop-linux-x86_64"
      sha256 "2d4e6256be9fc1ef6e417ae40ec00707f501b589bac4c21288c0beb498ea9af1"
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
