import { afterEach, describe, expect, runCommandAsync, test } from "./harness.ts";
import { execFileSync } from "node:child_process";
import { chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";

// The script runs with a `curl` that answers from a folder and a `cargo` that only
// writes down what it was asked, so nothing here can publish anything.
const CRATES = ["tinytop-types", "tinytop-collectors", "tinytop-store", "tinytop-link", "tinytop"];
const FOLDERS: Record<string, string> = { tinytop: "agent" };
const tempDirs: string[] = [];

afterEach(() => {
  while (tempDirs.length > 0) {
    rmSync(tempDirs.pop()!, { recursive: true, force: true });
  }
});

function folderOf(crate: string): string {
  return FOLDERS[crate] ?? `agent/crates/${crate}`;
}

function versionOf(crate: string): string {
  const manifest = readFileSync(`${folderOf(crate)}/Cargo.toml`, "utf8");
  return /^version\s*=\s*"([^"]+)"/mu.exec(manifest)![1];
}

function write(path: string, text: string): void {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, text);
}

/// crates.io with these versions of crates, each packed from this checkout.
function setUp(published: Record<string, string[]>, changedSource?: string) {
  const root = mkdtempSync(join(tmpdir(), "tinytop-publish-"));
  tempDirs.push(root);
  const web = join(root, "web");
  for (const [crate, versions] of Object.entries(published)) {
    const index = versions.map((vers) => JSON.stringify({ name: crate, vers })).join("\n");
    write(join(web, "index.crates.io", crate.slice(0, 2), crate.slice(2, 4), crate), `${index}\n`);
    for (const version of versions) {
      const name = `${crate}-${version}`;
      const packed = join(root, "packed", name);
      const manifest = readFileSync(`${folderOf(crate)}/Cargo.toml`, "utf8");
      write(join(packed, "Cargo.toml.orig"), manifest);
      write(join(packed, "Cargo.toml"), "# what Cargo makes of it\n");
      const source = crate === "tinytop" ? "crates/tinytop-agent/src" : "src";
      cpSync(`${folderOf(crate)}/${source}`, join(packed, source), { recursive: true });
      if (crate === changedSource) write(join(packed, source, "lib.rs"), "// older\n");
      const target = join(web, "static.crates.io", "crates", crate, `${name}.crate`);
      mkdirSync(dirname(target), { recursive: true });
      execFileSync("tar", ["-czf", target, "-C", join(root, "packed"), name]);
    }
  }
  const bin = join(root, "bin");
  write(
    join(bin, "curl"),
    `#!/usr/bin/env bash
out="" ; code="" ; fail="" ; url=""
while (($#)); do
  case "$1" in
    --output) out=$2; shift ;;
    --write-out) code=1; shift ;;
    --retry) shift ;;
    --fail) fail=1 ;;
    https://*) url=$1 ;;
  esac
  shift
done
file="${web}/\${url#https://}"
if [[ -f "$file" ]]; then cp "$file" "$out"; [[ -z "$code" ]] || printf 200; exit 0; fi
echo missing >"$out"; [[ -z "$code" ]] || printf "\${MISSING_STATUS:-404}"
[[ -z "$fail" ]] || exit 22
`,
  );
  write(join(bin, "cargo"), `#!/usr/bin/env bash\necho "$@" >>"${join(root, "cargo.log")}"\n`);
  for (const name of ["curl", "cargo"]) chmodSync(join(bin, name), 0o755);
  return {
    run: (env: Record<string, string> = {}) =>
      runCommandAsync("bash", ["scripts/publish-crates.sh"], {
        env: {
          ...process.env,
          PATH: `${bin}:${process.env.PATH}`,
          CARGO_REGISTRY_TOKEN: "not-a-token",
          ...env,
        },
      }),
    publishedNow: () => {
      const log = join(root, "cargo.log");
      if (!existsSync(log)) return [];
      return readFileSync(log, "utf8")
        .trim()
        .split("\n")
        .map((line) => line.split(" ").at(-1));
    },
  };
}

if (process.platform !== "win32") {
  describe("scripts/publish-crates.sh", () => {
    test("publishes everything with dependencies first", async () => {
      const registry = setUp({ tinytop: ["0.0.1"] });
      const result = await registry.run();
      expect(result.stderr).toBe("");
      expect(result.exitCode).toBe(0);
      expect(registry.publishedNow()).toEqual(CRATES);
    });

    test("skips tinytop-link when its version has not changed", async () => {
      const registry = setUp({ "tinytop-link": ["0.0.1", versionOf("tinytop-link")] });
      const result = await registry.run();
      expect(result.stdout).toContain("tinytop-link");
      expect(result.exitCode).toBe(0);
      expect(registry.publishedNow()).toEqual(CRATES.filter((crate) => crate !== "tinytop-link"));
    });

    test("a run that stopped half-way can be started again", async () => {
      const done = Object.fromEntries(CRATES.slice(0, 4).map((crate) => [crate, [versionOf(crate)]]));
      const half = setUp(done);
      expect((await half.run()).exitCode).toBe(0);
      expect(half.publishedNow()).toEqual(["tinytop"]);

      const all = setUp({ ...done, tinytop: [versionOf("tinytop")] });
      expect((await all.run()).exitCode).toBe(0);
      expect(all.publishedNow()).toEqual([]);
    });

    test("publishes nothing when tinytop-link changed and kept its version", async () => {
      const registry = setUp({ "tinytop-link": [versionOf("tinytop-link")] }, "tinytop-link");
      const result = await registry.run();
      expect(result.exitCode).toBe(1);
      expect(result.stderr).toContain("give it a new version");
      expect(registry.publishedNow()).toEqual([]);
    });

    test("publishes nothing without a token or when crates.io gives no clear answer", async () => {
      const registry = setUp({});
      expect((await registry.run({ CARGO_REGISTRY_TOKEN: "" })).exitCode).toBe(1);
      expect((await registry.run({ MISSING_STATUS: "503" })).exitCode).toBe(1);
      expect(registry.publishedNow()).toEqual([]);
    });

    test("the release workflow uses it", () => {
      const workflow = readFileSync(".github/workflows/build-binaries.yml", "utf8");
      expect(workflow).toContain("run: scripts/publish-crates.sh");
      expect(workflow).not.toContain("cargo publish");
    });
  });
}
