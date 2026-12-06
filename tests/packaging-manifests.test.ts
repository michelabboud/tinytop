import { describe, expect, test } from "./harness.ts";
import { readFileSync } from "node:fs";

const VERSION = readFileSync("VERSION", "utf8").trim();

describe("cross-platform packaging manifests (Track 4D)", () => {
  test("Scoop manifest is valid JSON matching VERSION and Windows release asset", () => {
    const manifest = JSON.parse(readFileSync("packaging/scoop/tinytop.json", "utf8"));
    expect(manifest.version).toBe(VERSION);
    expect(manifest.bin).toBe("tinytop.exe");
    expect(manifest.architecture["64bit"].url).toContain(
      `/releases/download/v${VERSION}/tinytop-windows-x86_64.exe`,
    );
    expect(manifest.autoupdate.architecture["64bit"].hash.url).toBe("$url.sha256");
  });

  test("Homebrew formula matches VERSION and covers macOS ARM64, macOS Intel, and Linux", () => {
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
});
