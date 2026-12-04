import { afterEach, describe, expect, test } from "bun:test";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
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

function runTinyTop(args: string[], env: Record<string, string> = {}) {
  const result = Bun.spawnSync(["bash", "./tinytop", "--plain", ...args], {
    env: { ...process.env, ...env },
    stdout: "pipe",
    stderr: "pipe",
  });
  return {
    exitCode: result.exitCode,
    stdout: result.stdout.toString("utf8"),
    stderr: result.stderr.toString("utf8"),
  };
}

describe("macOS launchd LaunchAgent commands (Track 4C, ADR 0043)", () => {
  test("launchd render outputs a valid plist with HOST, PORT, and TINYTOP_HISTORY_DB", () => {
    const home = makeTempDir("tinytop-launchd-home-");
    const dbPath = join(home, "custom & <state>", "history.sqlite");
    const res = runTinyTop(["launchd", "render"], {
      HOME: home,
      HOST: "127.0.0.1",
      PORT: "4279",
      TINYTOP_HISTORY_DB: dbPath,
      TINYTOP_LOG_DIR: join(home, "Logs"),
    });

    expect(res.exitCode).toBe(0);
    expect(res.stdout).toContain("<key>Label</key>");
    expect(res.stdout).toContain("<string>io.tinytop.agent</string>");
    expect(res.stdout).toContain("<key>RunAtLoad</key>\n  <true/>");
    expect(res.stdout).toContain("<key>KeepAlive</key>\n  <true/>");
    expect(res.stdout).toContain("<string>4279</string>");
    expect(res.stdout).toContain("custom &amp; &lt;state&gt;/history.sqlite");
    expect(res.stdout).toContain(`${home}/Logs/tinytop.out.log`);
  });

  test("launchd render rejects newline injection in environment values", () => {
    const res = runTinyTop(["launchd", "render"], {
      TINYTOP_HISTORY_DB: "/tmp/bad\n</string><key>Evil</key>",
    });

    expect(res.exitCode).not.toBe(0);
    expect(res.stderr).toContain("must not contain newline characters");
  });

  test("launchd install writes plist to TINYTOP_LAUNCHD_DIR and uninstall removes it", () => {
    const home = makeTempDir("tinytop-launchd-install-");
    const launchdDir = join(home, "LaunchAgents");
    const logDir = join(home, "Logs");

    const installed = runTinyTop(["launchd", "install"], {
      HOME: home,
      TINYTOP_LAUNCHD_DIR: launchdDir,
      TINYTOP_LOG_DIR: logDir,
    });
    expect(installed.exitCode).toBe(0);

    const plistPath = join(launchdDir, "io.tinytop.agent.plist");
    const plist = readFileSync(plistPath, "utf8");
    expect(plist).toContain("<string>io.tinytop.agent</string>");

    const status = runTinyTop(["launchd", "status"], {
      HOME: home,
      TINYTOP_LAUNCHD_DIR: launchdDir,
    });
    expect(status.exitCode).toBe(0);
    expect(status.stdout).toContain("(installed)");

    const removed = runTinyTop(["launchd", "uninstall"], {
      HOME: home,
      TINYTOP_LAUNCHD_DIR: launchdDir,
    });
    expect(removed.exitCode).toBe(0);

    const statusAfter = runTinyTop(["launchd", "status"], {
      HOME: home,
      TINYTOP_LAUNCHD_DIR: launchdDir,
    });
    expect(statusAfter.stdout).toContain("(not installed)");
  });
});
