import { describe, expect, test } from "./harness.ts";
import { readFileSync } from "node:fs";

const VERSION = readFileSync("packaging/RELEASE_VERSION", "utf8").trim();

describe("cross-platform packaging manifests (Track 4D)", () => {
  test("Scoop manifest is valid JSON matching the published binary version and Windows release asset", () => {
    const manifest = JSON.parse(readFileSync("packaging/scoop/tinytop.json", "utf8"));
    expect(manifest.version).toBe(VERSION);
    expect(manifest.bin).toBe("tinytop.exe");
    expect(manifest.architecture["64bit"].url).toContain(
      `/releases/download/v${VERSION}/tinytop-windows-x86_64.exe`,
    );
    expect(manifest.autoupdate.architecture["64bit"].hash.url).toBe("$url.sha256");
  });

  test("Homebrew formula matches the published binary version and covers macOS ARM64, macOS Intel, and Linux", () => {
    const formula = readFileSync("Formula/tinytop.rb", "utf8");
    const packagingMirror = readFileSync("packaging/homebrew/tinytop.rb", "utf8");
    expect(packagingMirror).toBe(formula);
    expect(formula).toContain(`version "${VERSION}"`);
    expect(formula).toContain("tinytop-macos-aarch64");
    expect(formula).toContain("tinytop-macos-x86_64");
    expect(formula).toContain("tinytop-linux-aarch64");
    expect(formula).toContain("tinytop-linux-x86_64");
    expect(formula).toContain('bin.install binary => "tinytop"');
    expect(formula).toContain("service do");
    expect(formula).toContain("keep_alive true");
  });

  test("Winget 1.28.0 manifests match the published binary version and Windows portable binary", () => {
    const base = `packaging/winget/manifests/m/MichelAbboud/TinyTop/${VERSION}`;
    const versionYaml = readFileSync(`${base}/MichelAbboud.TinyTop.yaml`, "utf8");
    const installerYaml = readFileSync(`${base}/MichelAbboud.TinyTop.installer.yaml`, "utf8");
    const localeYaml = readFileSync(`${base}/MichelAbboud.TinyTop.locale.en-US.yaml`, "utf8");
    const scoop = JSON.parse(readFileSync("packaging/scoop/tinytop.json", "utf8"));

    expect(versionYaml).toContain("PackageIdentifier: MichelAbboud.TinyTop");
    expect(versionYaml).toContain(`PackageVersion: ${VERSION}`);
    expect(versionYaml).toContain("ManifestVersion: 1.28.0");
    expect(installerYaml).toContain("InstallerType: portable");
    expect(installerYaml).toContain("- tinytop");
    expect(installerYaml).toContain(`/releases/download/v${VERSION}/tinytop-windows-x86_64.exe`);
    expect(installerYaml).toContain(`InstallerSha256: ${scoop.architecture["64bit"].hash.toUpperCase()}`);
    expect(localeYaml).toContain("PackageName: TinyTop");
    expect(localeYaml).toContain("License: Apache-2.0");
  });
});
