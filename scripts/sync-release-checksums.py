#!/usr/bin/env python3
"""Sync TinyTop release SHA-256 checksums into Homebrew and Scoop manifests.

Reads `<asset>.sha256` files produced by `.github/workflows/build-binaries.yml`
for all five release targets and updates:
  - Formula/tinytop.rb
  - packaging/homebrew/tinytop.rb
  - packaging/scoop/tinytop.json
  - packaging/winget/manifests/m/MichelAbboud/TinyTop/<version>/
"""

from __future__ import annotations

import argparse
import datetime
import json
import re
from pathlib import Path

ASSETS = {
    "macos_arm64": "tinytop-macos-aarch64",
    "macos_x86_64": "tinytop-macos-x86_64",
    "linux_arm64": "tinytop-linux-aarch64",
    "linux_x86_64": "tinytop-linux-x86_64",
    "windows_x86_64": "tinytop-windows-x86_64.exe",
}

HEX64_RE = re.compile(r"^[0-9a-f]{64}$")


def read_sha256(checksums_dir: Path, asset_name: str) -> str:
    matches = list(checksums_dir.rglob(f"{asset_name}.sha256"))
    if not matches:
        raise SystemExit(f"missing checksum file for {asset_name}.sha256 under {checksums_dir}")
    raw = matches[0].read_text(encoding="utf-8").strip()
    digest = raw.split()[0].lower() if raw else ""
    if not HEX64_RE.match(digest):
        raise SystemExit(f"invalid SHA-256 in {matches[0]}: {raw!r}")
    return digest


def render_homebrew_formula(version: str, hashes: dict[str, str]) -> str:
    return f'''class Tinytop < Formula
  desc "Standalone local workstation monitoring dashboard and Rust telemetry daemon"
  homepage "https://github.com/michelabboud/tinytop"
  version "{version}"
  license "Apache-2.0"

  on_macos do
    on_arm do
      url "https://github.com/michelabboud/tinytop/releases/download/v#{{version}}/tinytop-macos-aarch64"
      sha256 "{hashes["macos_arm64"]}"
    end

    on_intel do
      url "https://github.com/michelabboud/tinytop/releases/download/v#{{version}}/tinytop-macos-x86_64"
      sha256 "{hashes["macos_x86_64"]}"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/michelabboud/tinytop/releases/download/v#{{version}}/tinytop-linux-aarch64"
      sha256 "{hashes["linux_arm64"]}"
    end

    on_intel do
      url "https://github.com/michelabboud/tinytop/releases/download/v#{{version}}/tinytop-linux-x86_64"
      sha256 "{hashes["linux_x86_64"]}"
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
    assert_match "TinyTop", shell_output("#{{bin}}/tinytop --help")
  end
end
'''


def render_winget_manifests(version: str, windows_sha256: str, release_date: str) -> dict[str, str]:
    sha_upper = windows_sha256.upper()
    return {
        "MichelAbboud.TinyTop.yaml": f"""# yaml-language-server: $schema=https://aka.ms/winget-manifest.version.1.28.0.schema.json

PackageIdentifier: MichelAbboud.TinyTop
PackageVersion: {version}
DefaultLocale: en-US
ManifestType: version
ManifestVersion: 1.28.0
""",
        "MichelAbboud.TinyTop.installer.yaml": f"""# yaml-language-server: $schema=https://aka.ms/winget-manifest.installer.1.28.0.schema.json

PackageIdentifier: MichelAbboud.TinyTop
PackageVersion: {version}
InstallerType: portable
Commands:
- tinytop
ReleaseDate: {release_date}
Installers:
- Architecture: x64
  InstallerUrl: https://github.com/michelabboud/tinytop/releases/download/v{version}/tinytop-windows-x86_64.exe
  InstallerSha256: {sha_upper}
ManifestType: installer
ManifestVersion: 1.28.0
""",
        "MichelAbboud.TinyTop.locale.en-US.yaml": f"""# yaml-language-server: $schema=https://aka.ms/winget-manifest.defaultLocale.1.28.0.schema.json

PackageIdentifier: MichelAbboud.TinyTop
PackageVersion: {version}
PackageLocale: en-US
Publisher: Michel Abboud
PublisherUrl: https://github.com/michelabboud
PublisherSupportUrl: https://github.com/michelabboud/tinytop/issues
Author: Michel Abboud
PackageName: TinyTop
PackageUrl: https://github.com/michelabboud/tinytop
License: Apache-2.0
LicenseUrl: https://github.com/michelabboud/tinytop/blob/main/LICENSE
Copyright: Copyright (c) Michel Abboud
ShortDescription: Standalone local workstation monitoring dashboard and Rust telemetry daemon
Description: |-
  TinyTop is a lightweight, private, local system monitor shipped as a single Rust binary with an embedded web dashboard, zero-scroll Cockpit modes, built-in SQLite history, OTLP metrics export, and an MCP server.
Moniker: tinytop
Tags:
- cli
- dashboard
- mcp
- monitoring
- performance
- rust
- sqlite
- system-monitor
- telemetry
ReleaseNotesUrl: https://github.com/michelabboud/tinytop/releases/tag/v{version}
InstallationNotes: Run 'tinytop serve' or 'tinytop service install --now' to register a zero-admin per-user startup task. Default Windows dashboard URL is http://127.0.0.1:4275.
Documentations:
- DocumentLabel: Documentation
  DocumentUrl: https://github.com/michelabboud/tinytop#readme
ManifestType: defaultLocale
ManifestVersion: 1.28.0
""",
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="Sync TinyTop Homebrew and Scoop checksums.")
    parser.add_argument("--version", required=True, help="SemVer version (with or without leading v)")
    parser.add_argument("--checksums-dir", required=True, type=Path, help="Directory containing *.sha256 files")
    parser.add_argument("--repo-root", default=Path("."), type=Path, help="Repository root")
    args = parser.parse_args()

    version = args.version.lstrip("v").strip()
    if not re.match(r"^\d+\.\d+\.\d+$", version):
        raise SystemExit(f"expected SemVer version, got {args.version!r}")

    hashes = {key: read_sha256(args.checksums_dir, asset) for key, asset in ASSETS.items()}
    formula = render_homebrew_formula(version, hashes)

    for rel in ("Formula/tinytop.rb", "packaging/homebrew/tinytop.rb"):
        path = args.repo_root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(formula, encoding="utf-8")

    scoop_path = args.repo_root / "packaging/scoop/tinytop.json"
    scoop = json.loads(scoop_path.read_text(encoding="utf-8"))
    scoop["version"] = version
    scoop["architecture"]["64bit"]["url"] = (
        f"https://github.com/michelabboud/tinytop/releases/download/v{version}/tinytop-windows-x86_64.exe#/tinytop.exe"
    )
    scoop["architecture"]["64bit"]["hash"] = hashes["windows_x86_64"]
    scoop_path.write_text(json.dumps(scoop, indent=2) + "\n", encoding="utf-8")

    release_date = datetime.date.today().isoformat()
    winget_dir = args.repo_root / "packaging/winget/manifests/m/MichelAbboud/TinyTop" / version
    winget_dir.mkdir(parents=True, exist_ok=True)
    for filename, content in render_winget_manifests(version, hashes["windows_x86_64"], release_date).items():
        (winget_dir / filename).write_text(content, encoding="utf-8")

    (args.repo_root / "packaging/RELEASE_VERSION").write_text(version + "\n", encoding="utf-8")
    print(f"Synced Homebrew, Scoop, and Winget manifests for v{version}:")
    for key, digest in hashes.items():
        print(f"  {key}: {digest}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
