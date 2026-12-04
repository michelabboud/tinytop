import { describe, expect, test } from "./harness.ts";
import { readFileSync } from "node:fs";

const version = readFileSync("VERSION", "utf8").trim();
const CRATES = ["tinytop-agent", "tinytop-types", "tinytop-store", "tinytop-collectors"];

describe("every restatement of the version agrees with the VERSION file", () => {
  test("VERSION itself is a bare semver string", () => {
    expect(version).toMatch(/^\d+\.\d+\.\d+$/u);
  });

  test.each(CRATES)("crate %s is at the VERSION file's version", (crate) => {
    const manifest = readFileSync(`agent/crates/${crate}/Cargo.toml`, "utf8");
    const declared = /^\s*version\s*=\s*"([^"]+)"/mu.exec(manifest)?.[1];
    expect(declared).toBe(version);
  });

  test("package.json matches VERSION", () => {
    const pkg = JSON.parse(readFileSync("package.json", "utf8")) as { version: string };
    expect(pkg.version).toBe(version);
  });

  test("the newest CHANGELOG section is this version", () => {
    const changelog = readFileSync("CHANGELOG.md", "utf8");
    expect(/^## (\d+\.\d+\.\d+)/mu.exec(changelog)?.[1]).toBe(version);
  });
});
