import { afterEach, describe, expect, test } from "bun:test";
import { createHash } from "node:crypto";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const tempDirs: string[] = [];
const servers: Array<ReturnType<typeof Bun.serve>> = [];

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

afterEach(() => {
  while (servers.length > 0) {
    servers.pop()!.stop(true);
  }
  while (tempDirs.length > 0) {
    rmSync(tempDirs.pop()!, { recursive: true, force: true });
  }
});

async function runInstall(url: string, home: string) {
  const proc = Bun.spawn(["bash", "./tinytop", "--plain", "rust", "install-binary", url], {
    env: { ...process.env, HOME: home },
    stdout: "pipe",
    stderr: "pipe",
  });
  const [exitCode, stdout, stderr] = await Promise.all([
    proc.exited,
    new Response(proc.stdout).text(),
    new Response(proc.stderr).text(),
  ]);
  return { exitCode, stdout, stderr };
}

describe("tinytop rust install-binary SHA-256 verification (F-H1)", () => {
  test("installs binary when .sha256 sidecar matches", async () => {
    const payload = Buffer.from("#!/bin/sh\necho tinytop-fixture\n");
    const hash = createHash("sha256").update(payload).digest("hex");
    const server = Bun.serve({
      port: 0,
      hostname: "127.0.0.1",
      fetch(req) {
        const path = new URL(req.url).pathname;
        if (path === "/tinytop-agent") return new Response(payload);
        if (path === "/tinytop-agent.sha256") return new Response(`${hash}  tinytop-agent\n`);
        return new Response("not found", { status: 404 });
      },
    });
    servers.push(server);

    const home = makeTempDir("tinytop-install-ok-");
    const res = await runInstall(`http://127.0.0.1:${server.port}/tinytop-agent`, home);
    expect(res.exitCode).toBe(0);
    expect(res.stdout).toContain(`Verified SHA-256 (${hash})`);

    const installed = join(home, ".local", "bin", "tinytop-agent");
    expect(existsSync(installed)).toBe(true);
    expect(readFileSync(installed)).toEqual(payload);
  });

  test("refuses installation when .sha256 checksum mismatches", async () => {
    const payload = Buffer.from("tampered-binary");
    const wrongHash = "0".repeat(64);
    const server = Bun.serve({
      port: 0,
      hostname: "127.0.0.1",
      fetch(req) {
        const path = new URL(req.url).pathname;
        if (path === "/tinytop-agent") return new Response(payload);
        if (path === "/tinytop-agent.sha256") return new Response(`${wrongHash}  tinytop-agent\n`);
        return new Response("not found", { status: 404 });
      },
    });
    servers.push(server);

    const home = makeTempDir("tinytop-install-bad-");
    const res = await runInstall(`http://127.0.0.1:${server.port}/tinytop-agent`, home);
    expect(res.exitCode).not.toBe(0);
    expect(res.stderr).toContain("SHA-256 checksum mismatch");
    expect(existsSync(join(home, ".local", "bin", "tinytop-agent"))).toBe(false);
  });

  test("refuses installation when .sha256 sidecar is missing", async () => {
    const server = Bun.serve({
      port: 0,
      hostname: "127.0.0.1",
      fetch(req) {
        const path = new URL(req.url).pathname;
        if (path === "/tinytop-agent") return new Response("binary-without-checksum");
        return new Response("not found", { status: 404 });
      },
    });
    servers.push(server);

    const home = makeTempDir("tinytop-install-missing-");
    const res = await runInstall(`http://127.0.0.1:${server.port}/tinytop-agent`, home);
    expect(res.exitCode).not.toBe(0);
    expect(res.stderr).toContain("Refusing to install an unverified binary");
    expect(existsSync(join(home, ".local", "bin", "tinytop-agent"))).toBe(false);
  });
});
