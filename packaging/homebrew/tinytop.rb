class Tinytop < Formula
  desc "Standalone local workstation monitoring dashboard and Rust telemetry daemon"
  homepage "https://github.com/michelabboud/tinytop"
  version "0.33.0"
  license "Apache-2.0"

  on_macos do
    on_arm do
      url "https://github.com/michelabboud/tinytop/releases/download/v#{version}/tinytop-macos-aarch64"
      sha256 "dfd3302a383c302b292617b8de399674a7cd66e41944cb9bce35a9262100c9db"
    end

    on_intel do
      url "https://github.com/michelabboud/tinytop/releases/download/v#{version}/tinytop-macos-x86_64"
      sha256 "ca6f60553b96af9f23c44fe6324be88883611d8f046f49fe1bcb86aeae8646ba"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/michelabboud/tinytop/releases/download/v#{version}/tinytop-linux-aarch64"
      sha256 "66caf66ea053c55afc8ffa05ffa3d3c974e8eb5a54711c816e72547062bc962a"
    end

    on_intel do
      url "https://github.com/michelabboud/tinytop/releases/download/v#{version}/tinytop-linux-x86_64"
      sha256 "846133c1fae5bd68a63aedc8373711ddbeda6365e150aa2091484b07fa24345c"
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
