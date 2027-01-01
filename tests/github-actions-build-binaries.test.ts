import { describe, expect, test } from "./harness.ts";
import { existsSync, readFileSync } from "node:fs";

function readWorkflow(): string {
  const path = ".github/workflows/build-binaries.yml";
  expect(existsSync(path)).toBe(true);
  return readFileSync(path, "utf8");
}

describe("on-demand binary build workflow", () => {
  test("is manually dispatched with platform and release controls", () => {
    const workflow = readWorkflow();

    expect(workflow).toContain("workflow_dispatch:");
    expect(workflow).toContain("platform:");
    expect(workflow).toContain("type: choice");
    expect(workflow).toContain("- all");
    expect(workflow).toContain("- linux");
    expect(workflow).toContain("- windows");
    expect(workflow).toContain("- macos");
    expect(workflow).toContain("release_tag:");
    expect(workflow).toContain("upload_to_release:");
    expect(workflow).toContain("type: boolean");
  });

  test("builds the supported tinytop release asset matrix on native hosted runners", () => {
    const workflow = readWorkflow();

    expect(workflow).toContain("ubuntu-24.04");
    expect(workflow).toContain("ubuntu-24.04-arm");
    expect(workflow).toContain("windows-2025");
    expect(workflow).toContain("macos-15-intel");
    expect(workflow).toContain("macos-15");
    expect(workflow).toContain("tinytop-linux-x86_64");
    expect(workflow).toContain("tinytop-linux-aarch64");
    expect(workflow).toContain("tinytop-windows-x86_64.exe");
    expect(workflow).toContain("tinytop-macos-x86_64");
    expect(workflow).toContain("tinytop-macos-aarch64");
    expect(workflow).toContain("--no-default-features");
    expect(workflow).toContain("--features");
    expect(workflow).toContain("linux-collector");
    expect(workflow).toContain("windows-collector");
    expect(workflow).toContain("macos-collector");
  });

  test("uploads artifacts and can attach binaries to an existing release", () => {
    const workflow = readWorkflow();

    expect(workflow).toContain("actions/checkout@v7");
    expect(workflow).toContain("actions/upload-artifact@v7");
    expect(workflow).toContain("actions/download-artifact@v8");
    expect(workflow).not.toContain("@v4");
    expect(workflow).toContain("sha256sum");
    expect(workflow).toContain("shasum -a 256");
    expect(workflow).toContain("gh release upload");
    expect(workflow).toContain("--clobber");
    expect(workflow).toContain("contents: write");
    expect(workflow).toContain("sync-manifests:");
    expect(workflow).toContain("scripts/sync-release-checksums.py");
    expect(workflow).toContain("publish-crates:");
    expect(workflow).toContain("CARGO_REGISTRY_TOKEN");
  });

  test("signing is confined to tagged publication and precedes binary upload", () => {
    const [build, publish] = readWorkflow().split("\n  publish-assets:");
    expect(build).not.toContain("id-token: write");
    expect(publish).toContain("startsWith(github.ref, 'refs/tags/v')");
    expect(publish).toContain("attestations: write");
    expect(publish).toContain("subject-path: dist/${{ matrix.asset_name }}");
    expect(publish.indexOf("actions/attest@")).toBeGreaterThan(publish.indexOf("sha256sum --check"));
    expect(publish.indexOf("gh release upload")).toBeGreaterThan(publish.indexOf("actions/attest@"));
    expect(publish).toContain("needs: publish-assets");
  });

  test("runs native collector tests, runtime QA, and native OS service QA on every platform", () => {
    const workflow = readWorkflow();

    expect(workflow).toContain("scripts/ci-runtime-qa.py");
    expect(workflow).toContain("cargo test --manifest-path agent/Cargo.toml -p tinytop-collectors");
    expect(workflow).toContain("Windows native service and lifecycle QA");
    expect(workflow).toContain("service install");
    expect(workflow).toContain("macOS native service and install.sh QA");
    expect(workflow).toContain("plutil -lint -");
    expect(workflow).toContain("Linux native service and install.sh QA");
  });
});
