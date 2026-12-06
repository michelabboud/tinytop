class Tinytop < Formula
  desc "Standalone local workstation monitoring dashboard and Rust telemetry daemon"
  homepage "https://github.com/michelabboud/tinytop"
  version "0.32.0"
  license "Apache-2.0"

  on_macos do
    on_arm do
      url "https://github.com/michelabboud/tinytop/releases/download/v#{version}/tinytop-macos-aarch64"
      sha256 "24b4c3b515df920a76e09b67f622e8a6fd33e2c97c9b67f6440c63ee2025ddf6"
    end

    on_intel do
      url "https://github.com/michelabboud/tinytop/releases/download/v#{version}/tinytop-macos-x86_64"
      sha256 "ed02deaef5ee06ebb4c876285a9cfb7953aa8fe27308c42ea48a1a4c9c909250"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/michelabboud/tinytop/releases/download/v#{version}/tinytop-linux-aarch64"
      sha256 "5c6ea1d3ff5634709b29424e6f4081967bfebdecbf09aaf0dc37f946557a0d37"
    end

    on_intel do
      url "https://github.com/michelabboud/tinytop/releases/download/v#{version}/tinytop-linux-x86_64"
      sha256 "71f46784b945b7055776582047e9d730d3624dec1402f790cadffdc7ee831aa0"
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
