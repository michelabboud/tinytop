import { afterEach, describe, expect, runCommandAsync, startFixtureServer, test } from "./harness.ts";
import { createHash } from "node:crypto";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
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

function runSh(args: string[], env: Record<string, string> = {}) {
  return runCommandAsync("sh", args, { env: { ...process.env, ...env } });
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

  test("downloads, verifies SHA-256, installs tinytop binary, and writes Linux systemd unit with --service --no-start", async () => {
    const payload = "#!/bin/sh\necho tinytop-linux-ok\n";
    const digest = sha256Hex(payload);
    const server = await startFixtureServer((path) => {
      if (path === "/tinytop-linux-x86_64") return { body: payload };
      if (path === "/tinytop-linux-x86_64.sha256") return { body: `${digest}  tinytop-linux-x86_64\n` };
      return null;
    });

    try {
      const home = makeTempDir("tinytop-install-linux-");
      const res = await runSh(["-c", "umask 000 && exec sh ./install.sh --service --no-start --port 4281 --base-path /tools/mon"], {
        TINYTOP_HISTORY_DB: join(home, "data", "history.sqlite"),
        HOME: home,
        TINYTOP_OS: "Linux",
        TINYTOP_ARCH: "x86_64",
        TINYTOP_DOWNLOAD_BASE_URL: `http://127.0.0.1:${server.port}`,
      });

      expect(res.exitCode).toBe(0);
      expect(res.stdout).toContain(`Verified SHA-256 (${digest})`);

      const binPath = join(home, ".local/bin/tinytop");
      expect(existsSync(binPath)).toBe(true);
      expect(existsSync(join(home, ".local/bin", `.tinytop-install-sh-${digest}`))).toBe(true);
      expect(readFileSync(binPath, "utf8")).toBe(payload);
      expect(statSync(binPath).mode & 0o111).toBeGreaterThan(0);

      const unitPath = join(home, ".config/systemd/user/tinytop.service");
      expect(existsSync(unitPath)).toBe(true);
      const unit = readFileSync(unitPath, "utf8");
      expect(unit).toContain(`ExecStart=${binPath} serve --host 127.0.0.1 --port 4281 --base-path /tools/mon`);
      expect(unit).toContain("TINYTOP_HISTORY_DB=");
      expect(statSync(join(home, "data")).mode & 0o777).toBe(0o700);
    } finally {
      await server.close();
    }
  });

  test("selects macOS aarch64/x86_64 assets (and falls back to legacy tinytop-agent-* names for <=v0.27.0)", async () => {
    const armPayload = "#!/bin/sh\necho tinytop-macos-arm64\n";
    const armDigest = sha256Hex(armPayload);
    const linuxArmPayload = "#!/bin/sh\necho tinytop-linux-arm64\n";
    const linuxArmDigest = sha256Hex(linuxArmPayload);
    const x86LegacyPayload = "#!/bin/sh\necho tinytop-macos-x86_64-legacy\n";
    const x86LegacyDigest = sha256Hex(x86LegacyPayload);

    const server = await startFixtureServer((path) => {
      if (path === "/tinytop-macos-aarch64") return { body: armPayload };
      if (path === "/tinytop-macos-aarch64.sha256") return { body: `${armDigest}  tinytop-macos-aarch64\n` };
      if (path === "/tinytop-linux-aarch64") return { body: linuxArmPayload };
      if (path === "/tinytop-linux-aarch64.sha256") return { body: `${linuxArmDigest}  tinytop-linux-aarch64\n` };
      if (path === "/tinytop-agent-macos-x86_64") return { body: x86LegacyPayload };
      if (path === "/tinytop-agent-macos-x86_64.sha256") return { body: `${x86LegacyDigest}  tinytop-agent-macos-x86_64\n` };
      return null;
    });

    try {
      const homeLinuxArm = makeTempDir("tinytop-install-linux-arm-");
      const resLinuxArm = await runSh(["./install.sh"], {
        HOME: homeLinuxArm,
        TINYTOP_OS: "Linux",
        TINYTOP_ARCH: "aarch64",
        TINYTOP_DOWNLOAD_BASE_URL: `http://127.0.0.1:${server.port}`,
      });
      expect(resLinuxArm.exitCode).toBe(0);
      expect(readFileSync(join(homeLinuxArm, ".local/bin/tinytop"), "utf8")).toBe(linuxArmPayload);
      const homeArm = makeTempDir("tinytop-install-mac-arm-");
      const resArm = await runSh(["./install.sh", "--service", "--no-start"], {
        HOME: homeArm,
        TINYTOP_BASE_PATH: "/tools/mon",
        TINYTOP_OS: "Darwin",
        TINYTOP_ARCH: "arm64",
        TINYTOP_HISTORY_DB: join(homeArm, "data & <db>", "history.sqlite"),
        TINYTOP_DOWNLOAD_BASE_URL: `http://127.0.0.1:${server.port}`,
      });
      expect(resArm.exitCode).toBe(0);
      expect(statSync(join(homeArm, "data & <db>")).mode & 0o777).toBe(0o700);
      expect(readFileSync(join(homeArm, ".local/bin/tinytop"), "utf8")).toBe(armPayload);

      const plistPath = join(homeArm, "Library/LaunchAgents/io.tinytop.agent.plist");
      const plist = readFileSync(plistPath, "utf8");
      expect(plist).toContain("<string>io.tinytop.agent</string>");
      expect(plist).toContain("data &amp; &lt;db&gt;/history.sqlite");
      expect(plist).toContain("<string>--base-path</string><string>/tools/mon</string>");

      const homeX86 = makeTempDir("tinytop-install-mac-x86-");
      const resX86 = await runSh(["./install.sh"], {
        HOME: homeX86,
        TINYTOP_OS: "Darwin",
        TINYTOP_ARCH: "x86_64",
        TINYTOP_DOWNLOAD_BASE_URL: `http://127.0.0.1:${server.port}`,
      });
      expect(resX86.exitCode).toBe(0);
      expect(readFileSync(join(homeX86, ".local/bin/tinytop"), "utf8")).toBe(x86LegacyPayload);
    } finally {
      await server.close();
    }
  });

  test("refuses to install when SHA-256 checksum mismatches or sidecar is missing", async () => {
    const payload = "#!/bin/sh\necho tampered\n";
    const server = await startFixtureServer((path) => {
      if (path === "/bad/tinytop-linux-x86_64") return { body: payload };
      if (path === "/bad/tinytop-linux-x86_64.sha256") return { body: `${"0".repeat(64)}  tinytop-linux-x86_64\n` };
      if (path === "/missing/tinytop-linux-x86_64") return { body: payload };
      return null;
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
      expect(existsSync(join(homeBad, ".local/bin/tinytop"))).toBe(false);

      const homeMissing = makeTempDir("tinytop-install-missing-");
      const missing = await runSh(["./install.sh"], {
        HOME: homeMissing,
        TINYTOP_OS: "Linux",
        TINYTOP_ARCH: "x86_64",
        TINYTOP_DOWNLOAD_BASE_URL: `http://127.0.0.1:${server.port}/missing`,
      });
      expect(missing.exitCode).not.toBe(0);
      expect(existsSync(join(homeMissing, ".local/bin/tinytop"))).toBe(false);
    } finally {
      await server.close();
    }
  });

  test("guides Windows users to Scoop or GitHub Releases when invoked under MINGW/MSYS", async () => {
    const res = await runSh(["./install.sh"], {
      TINYTOP_OS: "MINGW64_NT-10.0",
      TINYTOP_ARCH: "x86_64",
    });
    expect(res.exitCode).not.toBe(0);
    expect(res.stderr).toContain("Scoop");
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
    const server = await startFixtureServer((path) => {
      if (path === "/tinytop-linux-x86_64") return { body: mockAgent };
      if (path === "/tinytop-linux-x86_64.sha256") return { body: `${digest}  tinytop-linux-x86_64\n` };
      return null;
    });

    try {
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
      await server.close();
    }
  });

  test("restarts an already-active systemd user service on upgrade (with or without --service) and warns on unmanaged daemon", async () => {
    const mockAgent = `#!/bin/sh
if [ "$1" = "port" ] && [ "$2" = "check" ]; then
  printf '{"host":"127.0.0.1","requestedPort":4274,"status":"tinytop","selectedPort":4274,"tinytopVersion":"0.27.0"}\\n'
  exit 0
fi
exit 0
`;
    const digest = sha256Hex(mockAgent);
    const server = await startFixtureServer((path) => {
      if (path === "/tinytop-linux-x86_64") return { body: mockAgent };
      if (path === "/tinytop-linux-x86_64.sha256") return { body: `${digest}  tinytop-linux-x86_64\n` };
      return null;
    });

    try {
      // 1. Plain upgrade when tinytop.service is already installed and active -> restarts it cleanly
      const homeManaged = makeTempDir("tinytop-install-upgrade-managed-");
      const fakeBin = join(homeManaged, "fake-bin");
      const logFile = join(homeManaged, "systemctl.log");
      mkdirSync(fakeBin, { recursive: true });
      mkdirSync(join(homeManaged, ".config/systemd/user"), { recursive: true });
      writeFileSync(join(homeManaged, ".config/systemd/user/tinytop.service"), "[Unit]\nDescription=old\n");
      const fakeSystemctl = join(fakeBin, "systemctl");
      writeFileSync(
        fakeSystemctl,
        `#!/bin/sh\necho "$*" >> "${logFile}"\nexit 0\n`,
      );
      chmodSync(fakeSystemctl, 0o755);

      const managedRes = await runSh(["./install.sh"], {
        HOME: homeManaged,
        PATH: `${fakeBin}:${process.env.PATH ?? ""}`,
        TINYTOP_OS: "Linux",
        TINYTOP_ARCH: "x86_64",
        TINYTOP_DOWNLOAD_BASE_URL: `http://127.0.0.1:${server.port}`,
      });
      expect(managedRes.exitCode).toBe(0);
      expect(managedRes.stdout).toContain("Restarted existing systemd user service (tinytop.service)");
      const calls = readFileSync(logFile, "utf8");
      expect(calls).toContain("--user is-active --quiet tinytop.service");
      expect(calls).toContain("--user restart tinytop.service");

      // 2. --service upgrade uses enable + restart (not enable --now)
      writeFileSync(logFile, "");
      const svcRes = await runSh(["./install.sh", "--service"], {
        HOME: homeManaged,
        PATH: `${fakeBin}:${process.env.PATH ?? ""}`,
        TINYTOP_OS: "Linux",
        TINYTOP_ARCH: "x86_64",
        TINYTOP_DOWNLOAD_BASE_URL: `http://127.0.0.1:${server.port}`,
      });
      expect(svcRes.exitCode).toBe(0);
      const svcCalls = readFileSync(logFile, "utf8");
      expect(svcCalls).toContain("--user daemon-reload");
      expect(svcCalls).toContain("--user enable tinytop.service");
      expect(svcCalls).toContain("--user restart tinytop.service");

      // 3. Unmanaged foreground daemon (no unit file) -> prints restart note, does not invoke systemctl
      const homeForeground = makeTempDir("tinytop-install-upgrade-fg-");
      const fgRes = await runSh(["./install.sh"], {
        HOME: homeForeground,
        TINYTOP_OS: "Linux",
        TINYTOP_ARCH: "x86_64",
        TINYTOP_DOWNLOAD_BASE_URL: `http://127.0.0.1:${server.port}`,
      });
      expect(fgRes.exitCode).toBe(0);
      expect(fgRes.stdout).toContain("foreground TinyTop daemon is still running");
    } finally {
      await server.close();
    }
  });
});
