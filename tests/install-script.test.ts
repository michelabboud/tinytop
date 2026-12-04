import { afterEach, describe, expect, test } from "bun:test";
import { createHash } from "node:crypto";
import { existsSync, mkdtempSync, readFileSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const tempDirs: string[] = [];

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop()!;
    rmSync(dir, { recursive: true, force: true });
  }
});

async function runSh(args: string[], env: Record<string, string> = {}) {
  const proc = Bun.spawn(["sh", ...args], {
    env: { ...process.env, ...env },
    stdout: "pipe",
    stderr: "pipe",
  });
  const [stdout, stderr, exitCode] = await Promise.all([
    new Response(proc.stdout).text(),
    new Response(proc.stderr).text(),
    proc.exited,
  ]);
  return { exitCode, stdout, stderr };
}

function sha256Hex(payload: string): string {
  return createHash("sha256").update(payload).digest("hex");
}

describe("standalone POSIX install.sh (Linux & macOS)", () => {
  test("passes POSIX sh syntax check and prints usage for --help", async () => {
    const syntax = await runSh(["-n", "./install.sh"]);
    expect(syntax.exitCode).toBe(0);

    const help = await runSh(["./install.sh", "--help"]);
    expect(help.exitCode).toBe(0);
    expect(help.stdout).toContain("curl -fsSL https://raw.githubusercontent.com/michelabboud/tinytop/main/install.sh | sh");
    expect(help.stdout).toContain("--service");
    expect(help.stdout).toContain("--version");
  });

  test("downloads, verifies SHA-256, installs binary, and writes Linux systemd unit with --service --no-start", async () => {
    const payload = "#!/bin/sh\necho tinytop-linux-ok\n";
    const digest = sha256Hex(payload);
    const server = Bun.serve({
      port: 0,
      fetch(req) {
        const path = new URL(req.url).pathname;
        if (path === "/tinytop-agent-linux-x86_64") {
          return new Response(payload);
        }
        if (path === "/tinytop-agent-linux-x86_64.sha256") {
          return new Response(`${digest}  tinytop-agent-linux-x86_64\n`);
        }
        return new Response("not found", { status: 404 });
      },
    });

    try {
      const home = makeTempDir("tinytop-install-linux-");
      const res = await runSh(["./install.sh", "--service", "--no-start", "--port", "4281"], {
        HOME: home,
        TINYTOP_OS: "Linux",
        TINYTOP_ARCH: "x86_64",
        TINYTOP_DOWNLOAD_BASE_URL: `http://127.0.0.1:${server.port}`,
      });

      expect(res.exitCode).toBe(0);
      expect(res.stdout).toContain(`Verified SHA-256 (${digest})`);

      const binPath = join(home, ".local/bin/tinytop-agent");
      expect(existsSync(binPath)).toBe(true);
      expect(readFileSync(binPath, "utf8")).toBe(payload);
      expect(statSync(binPath).mode & 0o111).toBeGreaterThan(0);

      const unitPath = join(home, ".config/systemd/user/tinytop.service");
      expect(existsSync(unitPath)).toBe(true);
      const unit = readFileSync(unitPath, "utf8");
      expect(unit).toContain(`ExecStart=${binPath} serve --host 127.0.0.1 --port 4281`);
      expect(unit).toContain("TINYTOP_HISTORY_DB=");
    } finally {
      server.stop(true);
    }
  });

  test("selects macOS aarch64/x86_64 assets and writes XML-escaped LaunchAgent plist", async () => {
    const armPayload = "#!/bin/sh\necho tinytop-macos-arm64\n";
    const armDigest = sha256Hex(armPayload);
    const x86Payload = "#!/bin/sh\necho tinytop-macos-x86_64\n";
    const x86Digest = sha256Hex(x86Payload);

    const server = Bun.serve({
      port: 0,
      fetch(req) {
        const path = new URL(req.url).pathname;
        if (path === "/tinytop-agent-macos-aarch64") return new Response(armPayload);
        if (path === "/tinytop-agent-macos-aarch64.sha256") return new Response(`${armDigest}  tinytop-agent-macos-aarch64\n`);
        if (path === "/tinytop-agent-macos-x86_64") return new Response(x86Payload);
        if (path === "/tinytop-agent-macos-x86_64.sha256") return new Response(`${x86Digest}  tinytop-agent-macos-x86_64\n`);
        return new Response("not found", { status: 404 });
      },
    });

    try {
      const homeArm = makeTempDir("tinytop-install-mac-arm-");
      const resArm = await runSh(["./install.sh", "--service", "--no-start"], {
        HOME: homeArm,
        TINYTOP_OS: "Darwin",
        TINYTOP_ARCH: "arm64",
        TINYTOP_HISTORY_DB: join(homeArm, "data & <db>", "history.sqlite"),
        TINYTOP_DOWNLOAD_BASE_URL: `http://127.0.0.1:${server.port}`,
      });
      expect(resArm.exitCode).toBe(0);
      expect(readFileSync(join(homeArm, ".local/bin/tinytop-agent"), "utf8")).toBe(armPayload);

      const plistPath = join(homeArm, "Library/LaunchAgents/io.tinytop.agent.plist");
      const plist = readFileSync(plistPath, "utf8");
      expect(plist).toContain("<string>io.tinytop.agent</string>");
      expect(plist).toContain("data &amp; &lt;db&gt;/history.sqlite");

      const homeX86 = makeTempDir("tinytop-install-mac-x86-");
      const resX86 = await runSh(["./install.sh"], {
        HOME: homeX86,
        TINYTOP_OS: "Darwin",
        TINYTOP_ARCH: "x86_64",
        TINYTOP_DOWNLOAD_BASE_URL: `http://127.0.0.1:${server.port}`,
      });
      expect(resX86.exitCode).toBe(0);
      expect(readFileSync(join(homeX86, ".local/bin/tinytop-agent"), "utf8")).toBe(x86Payload);
    } finally {
      server.stop(true);
    }
  });

  test("refuses to install when SHA-256 checksum mismatches or sidecar is missing", async () => {
    const payload = "#!/bin/sh\necho tampered\n";
    const server = Bun.serve({
      port: 0,
      fetch(req) {
        const path = new URL(req.url).pathname;
        if (path === "/bad/tinytop-agent-linux-x86_64") return new Response(payload);
        if (path === "/bad/tinytop-agent-linux-x86_64.sha256") {
          return new Response(`${"0".repeat(64)}  tinytop-agent-linux-x86_64\n`);
        }
        if (path === "/missing/tinytop-agent-linux-x86_64") return new Response(payload);
        return new Response("not found", { status: 404 });
      },
    });

    try {
      const homeBad = makeTempDir("tinytop-install-bad-");
      const bad = await runSh(["./install.sh"], {
        HOME: homeBad,
        TINYTOP_OS: "Linux",
        TINYTOP_ARCH: "x86_64",
        TINYTOP_DOWNLOAD_BASE_URL: `http://127.0.0.1:${server.port}/bad`,
      });
      expect(bad.exitCode).not.toBe(0);
      expect(bad.stderr).toContain("SHA-256 checksum mismatch");
      expect(existsSync(join(homeBad, ".local/bin/tinytop-agent"))).toBe(false);

      const homeMissing = makeTempDir("tinytop-install-missing-");
      const missing = await runSh(["./install.sh"], {
        HOME: homeMissing,
        TINYTOP_OS: "Linux",
        TINYTOP_ARCH: "x86_64",
        TINYTOP_DOWNLOAD_BASE_URL: `http://127.0.0.1:${server.port}/missing`,
      });
      expect(missing.exitCode).not.toBe(0);
      expect(existsSync(join(homeMissing, ".local/bin/tinytop-agent"))).toBe(false);
    } finally {
      server.stop(true);
    }
  });

  test("guides Windows users to Scoop or tinytop.cmd when invoked under MINGW/MSYS", async () => {
    const res = await runSh(["./install.sh"], {
      TINYTOP_OS: "MINGW64_NT-10.0",
      TINYTOP_ARCH: "x86_64",
    });
    expect(res.exitCode).not.toBe(0);
    expect(res.stderr).toContain("tinytop.cmd");
  });

  test("auto-selects a free port during install when 4274 is occupied by another process, and fails when explicit --port is busy", async () => {
    const mockAgent = `#!/bin/sh
if [ "$1" = "port" ] && [ "$2" = "check" ]; then
  printf '{"host":"127.0.0.1","requestedPort":4274,"status":"in_use","selectedPort":4277}\\n'
  exit 0
fi
exit 0
`;
    const digest = sha256Hex(mockAgent);
    const server = Bun.serve({
      port: 0,
      fetch(req) {
        const path = new URL(req.url).pathname;
        if (path === "/tinytop-agent-linux-x86_64") return new Response(mockAgent);
        if (path === "/tinytop-agent-linux-x86_64.sha256") return new Response(`${digest}  tinytop-agent-linux-x86_64\n`);
        return new Response("not found", { status: 404 });
      },
    });

    try {
      // Default port busy -> auto-selects 4277 and writes it to systemd unit
      const homeAuto = makeTempDir("tinytop-install-autoport-");
      const autoRes = await runSh(["./install.sh", "--service", "--no-start"], {
        HOME: homeAuto,
        TINYTOP_OS: "Linux",
        TINYTOP_ARCH: "x86_64",
        TINYTOP_DOWNLOAD_BASE_URL: `http://127.0.0.1:${server.port}`,
      });
      expect(autoRes.exitCode).toBe(0);
      expect(autoRes.stderr).toContain("using free port 4277");
      expect(autoRes.stdout).toContain("http://127.0.0.1:4277");
      const unit = readFileSync(join(homeAuto, ".config/systemd/user/tinytop.service"), "utf8");
      expect(unit).toContain("--port 4277");

      // Explicit --port busy -> fails clearly with suggestion instead of silently overriding
      const homeExplicit = makeTempDir("tinytop-install-explicitport-");
      const explicitRes = await runSh(["./install.sh", "--port", "4274"], {
        HOME: homeExplicit,
        TINYTOP_OS: "Linux",
        TINYTOP_ARCH: "x86_64",
        TINYTOP_DOWNLOAD_BASE_URL: `http://127.0.0.1:${server.port}`,
      });
      expect(explicitRes.exitCode).not.toBe(0);
      expect(explicitRes.stderr).toContain("already in use");
      expect(explicitRes.stderr).toContain("4277");
    } finally {
      server.stop(true);
    }
  });
});
