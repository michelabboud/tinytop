import { describe, expect, test } from "./harness.ts";
import { readFileSync } from "node:fs";

const version = readFileSync("VERSION", "utf8").trim();
const CRATE_MANIFESTS: Array<[string, string]> = [
  ["tinytop", "agent/Cargo.toml"],
  ["tinytop-types", "agent/crates/tinytop-types/Cargo.toml"],
  ["tinytop-store", "agent/crates/tinytop-store/Cargo.toml"],
  ["tinytop-collectors", "agent/crates/tinytop-collectors/Cargo.toml"],
];

describe("every restatement of the version agrees with the VERSION file", () => {
  test("VERSION itself is a bare semver string", () => {
    expect(version).toMatch(/^\d+\.\d+\.\d+$/u);
  });

  test.each(CRATE_MANIFESTS)("crate %s is at the VERSION file's version", ([_crate, path]) => {
    const manifest = readFileSync(path, "utf8");
    const declared = /^\s*version\s*=\s*"([^"]+)"/mu.exec(manifest)?.[1];
    expect(declared).toBe(version);
  });

  test("agent/assets/SKILL.md stays byte-identical to skills/tinytop/SKILL.md", () => {
    const repoSkill = readFileSync("skills/tinytop/SKILL.md");
    const bundledSkill = readFileSync("agent/assets/SKILL.md");
    expect(bundledSkill.equals(repoSkill)).toBe(true);
  });

  test("package.json matches VERSION", () => {
    const pkg = JSON.parse(readFileSync("package.json", "utf8")) as { version: string };
    expect(pkg.version).toBe(version);
  });

  test("the newest CHANGELOG section is this version", () => {
    const changelog = readFileSync("CHANGELOG.md", "utf8");
    expect(/^## (\d+\.\d+\.\d+)/mu.exec(changelog)?.[1]).toBe(version);
  });

  test("README.md uses absolute GitHub URLs so images and links render cleanly on crates.io", () => {
    const readme = readFileSync("README.md", "utf8");
    // Because agent/Cargo.toml lives under agent/, crates.io rewrites relative paths
    // under .../HEAD/agent/...; every image and file link in README.md must be absolute.
    const relativeLinks = [...readme.matchAll(/\]\((?!https?:\/\/|#)([^)]+)\)/gu)].map((m) => m[1]);
    expect(relativeLinks).toEqual([]);
  });
});
