import { afterEach, describe, expect, runCommandAsync, test } from "./harness.ts";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const repoRoot = new URL("..", import.meta.url).pathname;
const scriptPath = join(repoRoot, "tinytop");
const bashPath = existsSync("/bin/bash") ? "/bin/bash" : "/usr/bin/bash";

const tempDirs: string[] = [];

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

type RunResult = {
  exitCode: number;
  stdout: string;
  stderr: string;
  home: string;
  runtimeDir: string;
};

function installCommandStubs(directory: string): void {
  for (const [name, body] of [
    ["systemctl", "#!/bin/sh\nexit 1\n"],
    ["ss", "#!/bin/sh\nexit 0\n"],
    ["curl", "#!/bin/sh\nexit 7\n"],
    ["pgrep", "#!/bin/sh\nexit 1\n"],
  ]) {
    const path = join(directory, name);
    if (existsSync(path)) continue;
    writeFileSync(path, body);
    chmodSync(path, 0o755);
  }
}

async function runTinytop(args: string[], env: Record<string, string | undefined> = {}): Promise<RunResult> {
  const root = makeTempDir("tinytop-home-");
  const home = root;
  const configHome = join(root, "config");
  const dataHome = join(root, "data");
  const stateHome = join(root, "state");
  const cacheHome = join(root, "cache");
  const runtimeDir = join(root, "runtime");
  const unitDir = join(root, "systemd-units");
  const stubDir = join(root, "stubs");
  for (const path of [configHome, dataHome, stateHome, cacheHome, runtimeDir, unitDir, stubDir]) {
    mkdirSync(path, { recursive: true });
  }
  installCommandStubs(stubDir);

  const res = await runCommandAsync(bashPath, [scriptPath, ...args], {
    cwd: repoRoot,
    env: {
      ...process.env,
      NO_COLOR: "1",
      HOME: home,
      XDG_CONFIG_HOME: configHome,
      XDG_DATA_HOME: dataHome,
      XDG_STATE_HOME: stateHome,
      XDG_CACHE_HOME: cacheHome,
      XDG_RUNTIME_DIR: runtimeDir,
      TINYTOP_SYSTEMD_UNIT_DIR: unitDir,
      PATH: `${stubDir}:/usr/bin:/bin`,
      ...env,
    },
  });

  return {
    ...res,
    home: env.HOME ?? home,
    runtimeDir: env.XDG_RUNTIME_DIR ?? runtimeDir,
  };
}

describe("tinytop Rust-only command center", () => {
  test("version prints the trimmed repository VERSION", async () => {
    const result = await runTinytop(["version"]);

    expect(result.exitCode).toBe(0);
    expect(result.stdout.trim()).toBe(readFileSync(join(repoRoot, "VERSION"), "utf8").trim());
    expect(result.stderr).toBe("");
  });

  test("help documents Rust, MCP, systemd, launchd, and db operations without Bun", async () => {
    const result = await runTinytop(["help"]);

    expect(result.exitCode).toBe(0);
    expect(result.stdout).toContain("TinyTop");
    expect(result.stdout).toContain("./tinytop --llm-guide");
    expect(result.stdout).toContain("./tinytop rust collect");
    expect(result.stdout).toContain("./tinytop mcp");
    expect(result.stdout).toContain("./tinytop systemd install");
    expect(result.stdout).toContain("./tinytop launchd install");
    expect(result.stdout).toContain("./tinytop db backup");
    expect(result.stdout).not.toContain("install-bun");
    expect(result.stdout).not.toContain("bun run setup");
  });

  test("doctor reports missing Cargo without failing and does not mention Bun", async () => {
    const result = await runTinytop(["doctor"]);

    expect(result.exitCode).toBe(0);
    expect(result.stdout).not.toContain("Bun:");
    expect(result.stdout).toContain("Rust/Cargo: missing");
    expect(result.stdout).toContain("rustup.rs");
  });

  test("db reset refuses to run without --yes", async () => {
    const result = await runTinytop(["db", "reset"]);

    expect(result.exitCode).toBe(1);
    expect(result.stderr).toContain("Refusing to reset history without --yes");
  });

  test("rust build reports missing Cargo with install guidance", async () => {
    const result = await runTinytop(["rust", "build"]);

    expect(result.exitCode).toBe(1);
    expect(result.stderr).toContain("Rust/Cargo is required");
    expect(result.stderr).toContain("https://rustup.rs");
  });

  test("rust build command selects the Windows collector feature on Windows", async () => {
    const result = await runTinytop(["--plain", "rust", "build", "--print-command"], {
      TINYTOP_RELEASE_OS: "windows",
    });

    expect(result.exitCode).toBe(0);
    expect(result.stdout.trim()).toBe(
      "cargo build --release --manifest-path agent/Cargo.toml -p tinytop-agent --no-default-features --features windows-collector",
    );
  });

  test("rust build command leaves Linux on the default collector feature", async () => {
    const result = await runTinytop(["--plain", "rust", "build", "--print-command"], {
      TINYTOP_RELEASE_OS: "linux",
    });

    expect(result.exitCode).toBe(0);
    expect(result.stdout.trim()).toBe("cargo build --release --manifest-path agent/Cargo.toml -p tinytop-agent");
  });

  test("legacy Bun runtime directories are removed from main", () => {
    expect(existsSync(join(repoRoot, "legacy"))).toBe(false);
    expect(existsSync(join(repoRoot, "src"))).toBe(false);
    expect(existsSync(join(repoRoot, "bun.lock"))).toBe(false);
  });

  test("systemd render emits a single Rust collector/dashboard daemon and rejects --bun", async () => {
    const result = await runTinytop(["systemd", "render"]);

    expect(result.exitCode).toBe(0);
    expect(result.stdout).toContain("tinytop.service");
    expect(result.stdout).toContain("ExecStart=");
    expect(result.stdout).toContain("tinytop-agent serve");
    expect(result.stdout).not.toContain("--public-dir");
    expect(result.stdout).not.toContain("TINYTOP_PUBLIC_DIR");
    expect(result.stdout).not.toContain("User=");

    const rejected = await runTinytop(["systemd", "render", "--bun"]);
    expect(rejected.exitCode).not.toBe(0);
    expect(rejected.stderr).toContain("legacy/bun");
  });

  test("systemd render prefers the current repo Rust binary over an installed local binary", async () => {
    const targetPath = join(repoRoot, "agent/target/release/tinytop-agent");
    if (!existsSync(targetPath)) return;

    const home = makeTempDir("tinytop-home-");
    const localBinDir = join(home, ".local/bin");
    mkdirSync(localBinDir, { recursive: true });
    const localPath = join(localBinDir, "tinytop-agent");
    writeFileSync(localPath, "#!/usr/bin/env bash\nprintf 'stale-local-agent\\n'\n");
    chmodSync(localPath, 0o755);

    const result = await runTinytop(["systemd", "render"], {
      HOME: home,
    });

    expect(result.exitCode).toBe(0);
    expect(result.stdout).toContain(`ExecStart=${targetPath} serve`);
    expect(result.stdout).not.toContain(localPath);
  });

  test("start launches the Rust collector/dashboard daemon and rejects TINYTOP_RUNTIME=bun", async () => {
    const dir = makeTempDir("tinytop-runtime-");
    const agentPath = join(dir, "tinytop-agent");
    writeFileSync(agentPath, "#!/usr/bin/env bash\nprintf 'agent:%s\\n' \"$*\"\n");
    chmodSync(agentPath, 0o755);

    const result = await runTinytop(["start"], {
      TINYTOP_AGENT_BIN: agentPath,
      TINYTOP_RUNTIME: "auto",
    });

    expect(result.exitCode).toBe(0);
    expect(result.stdout).toContain("agent:serve");

    const rejected = await runTinytop(["start"], {
      TINYTOP_RUNTIME: "bun",
    });
    expect(rejected.exitCode).not.toBe(0);
    expect(rejected.stderr).toContain("legacy/bun");
  });

  test("start writes its pid file only under the test runtime dir", async () => {
    const dir = makeTempDir("tinytop-runtime-");
    const agentPath = join(dir, "tinytop-agent");
    writeFileSync(agentPath, "#!/usr/bin/env bash\nprintf 'agent:%s\\n' \"$*\"\n");
    chmodSync(agentPath, 0o755);

    const result = await runTinytop(["start"], {
      TINYTOP_AGENT_BIN: agentPath,
      TINYTOP_RUNTIME: "auto",
    });
    expect(result.exitCode).toBe(0);
    const pidFiles = readdirSync(join(result.runtimeDir, "tinytop")).filter((name) => name.endsWith(".pid"));
    expect(pidFiles).toHaveLength(1);
    expect(existsSync(join(result.home, ".local", "state"))).toBe(false);
  });

  test("status reports the version endpoint when a daemon is running", async () => {
    const dir = makeTempDir("tinytop-runtime-");
    const curlPath = join(dir, "curl");
    writeFileSync(
      curlPath,
      [
        "#!/usr/bin/env bash",
        "case \"$*\" in",
        "  */api/version*) printf '%s\\n' '{\"version\":\"9.9.9\",\"runtime\":\"rust\",\"component\":\"collector-dashboard-daemon\",\"dashboard\":\"embedded\"}' ;;",
        "  *) exit 22 ;;",
        "esac",
        "",
      ].join("\n"),
    );
    chmodSync(curlPath, 0o755);
    installCommandStubs(dir);

    const result = await runTinytop(["status"], {
      PATH: `${dir}:/usr/bin:/bin`,
    });

    expect(result.exitCode).toBe(0);
    expect(result.stdout).toContain("Running daemon: rust collector-dashboard-daemon v9.9.9 (embedded dashboard)");
  });

  test("stop does not kill unrelated installed tinytop-agent processes", async () => {
    const dir = makeTempDir("tinytop-runtime-");
    const pgrepPath = join(dir, "pgrep");
    writeFileSync(
      pgrepPath,
      [
        "#!/usr/bin/env bash",
        "printf '%s\\n' '999999 /home/demo/.local/bin/tinytop-agent serve'",
        "",
      ].join("\n"),
    );
    chmodSync(pgrepPath, 0o755);
    installCommandStubs(dir);

    const result = await runTinytop(["stop"], {
      PATH: `${dir}:/usr/bin:/bin`,
      XDG_RUNTIME_DIR: makeTempDir("tinytop-runtime-dir-"),
    });

    expect(result.exitCode).toBe(0);
    expect(result.stdout).toContain("no foreground TinyTop runtime was detected");
    expect(result.stdout).not.toContain("Stopping foreground TinyTop runtime");
  });

  test("stop with an installed unit under the override runs systemctl on that unit only", async () => {
    const dir = makeTempDir("tinytop-runtime-");
    const home = makeTempDir("tinytop-home-");
    const unitDir = makeTempDir("tinytop-systemd-units-");
    const callsPath = join(dir, "systemctl-calls.txt");
    const systemctlPath = join(dir, "systemctl");
    writeFileSync(
      systemctlPath,
      [
        "#!/usr/bin/env bash",
        "printf '%s\\n' \"$*\" >> \"$TINYTOP_SYSTEMCTL_CALLS\"",
        "",
      ].join("\n"),
    );
    chmodSync(systemctlPath, 0o755);
    installCommandStubs(dir);
    writeFileSync(join(unitDir, "tinytop.service"), "[Unit]\nDescription=TinyTop test unit\n");

    const result = await runTinytop(["stop"], {
      HOME: home,
      PATH: `${dir}:/usr/bin:/bin`,
      TINYTOP_SYSTEMD_UNIT_DIR: unitDir,
      TINYTOP_SYSTEMCTL_CALLS: callsPath,
    });

    expect(result.exitCode).toBe(0);
    expect(existsSync(callsPath)).toBe(true);
    expect(readFileSync(callsPath, "utf8").trim()).toBe("--user stop tinytop.service");
    expect(result.stdout).not.toContain("foreground");
  });

  test("systemd render propagates TINYTOP_HISTORY_DB and XDG_DATA_HOME into the Rust unit", async () => {
    const customDb = "/srv/tinytop-data/custom.sqlite";
    const rustCustom = await runTinytop(["systemd", "render"], {
      TINYTOP_HISTORY_DB: customDb,
    });
    expect(rustCustom.exitCode).toBe(0);
    expect(rustCustom.stdout).toContain(`Environment="TINYTOP_HISTORY_DB=${customDb}"`);

    const xdgDir = "/srv/xdg-custom";
    const rustXdg = await runTinytop(["systemd", "render"], {
      TINYTOP_HISTORY_DB: "",
      XDG_DATA_HOME: xdgDir,
    });
    expect(rustXdg.exitCode).toBe(0);
    expect(rustXdg.stdout).toContain(`Environment="TINYTOP_HISTORY_DB=${xdgDir}/tinytop/history.sqlite"`);
  });

  test("systemd render rejects newline characters in propagated environment values", async () => {
    const result = await runTinytop(["systemd", "render"], {
      TINYTOP_HISTORY_DB: "/tmp/evil.sqlite\nExecStartPre=/bin/true",
    });

    expect(result.exitCode).toBe(1);
    expect(result.stderr).toContain("newline");
  });

  test("db backup delegates to tinytop-agent db backup when an agent binary is available", async () => {
    const dir = makeTempDir("tinytop-backup-");
    const dbPath = join(dir, "history.sqlite");
    const backupTarget = join(dir, "snapshot.sqlite");
    const argsLog = join(dir, "agent-args.txt");
    writeFileSync(dbPath, "placeholder");
    const agentPath = join(dir, "tinytop-agent");
    writeFileSync(
      agentPath,
      [
        "#!/usr/bin/env bash",
        `printf '%s\\n' "$*" > "${argsLog}"`,
        `printf 'backed-up' > "${backupTarget}"`,
        "",
      ].join("\n"),
    );
    chmodSync(agentPath, 0o755);

    const result = await runTinytop(["db", "backup", backupTarget], {
      TINYTOP_AGENT_BIN: agentPath,
      TINYTOP_HISTORY_DB: dbPath,
    });

    expect(result.exitCode).toBe(0);
    expect(result.stdout).toContain(`Backed up verified SQLite database to ${backupTarget}`);
    expect(readFileSync(argsLog, "utf8").trim()).toBe(`db backup ${backupTarget} --sqlite ${dbPath}`);
  });
});
