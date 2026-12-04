import { afterEach, describe, expect, test } from "bun:test";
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

  const proc = Bun.spawn([bashPath, scriptPath, ...args], {
    cwd: repoRoot,
    stdout: "pipe",
    stderr: "pipe",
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

  const [stdout, stderr, exitCode] = await Promise.all([
    new Response(proc.stdout).text(),
    new Response(proc.stderr).text(),
    proc.exited,
  ]);

  return {
    exitCode,
    stdout,
    stderr,
    home: env.HOME ?? home,
    runtimeDir: env.XDG_RUNTIME_DIR ?? runtimeDir,
  };
}

describe("tinytop command center", () => {
  test("version prints the trimmed repository VERSION", async () => {
    const result = await runTinytop(["version"]);

    expect(result.exitCode).toBe(0);
    expect(result.stdout.trim()).toBe(readFileSync(join(repoRoot, "VERSION"), "utf8").trim());
    expect(result.stderr).toBe("");
  });

  test("help works before Bun-specific commands and documents operations", async () => {
    const result = await runTinytop(["help"]);

    expect(result.exitCode).toBe(0);
    expect(result.stdout).toContain("TinyTop");
    expect(result.stdout).toContain("./tinytop setup");
    expect(result.stdout).toContain("./tinytop rust collect");
    expect(result.stdout).toContain("./tinytop systemd install");
    expect(result.stdout).toContain("./tinytop systemd render [--rust|--bun]");
    expect(result.stdout).toContain("./tinytop db backup");
    expect(result.stdout).toContain("bun run setup");
  });

  test("install-bun --print-only prints the official command without running it", async () => {
    const result = await runTinytop(["install-bun", "--print-only"]);

    expect(result.exitCode).toBe(0);
    expect(result.stdout.trim()).toBe("curl -fsSL https://bun.com/install | bash");
    expect(result.stderr).toBe("");
  });

  test("doctor reports missing Bun without failing", async () => {
    const result = await runTinytop(["doctor"]);

    expect(result.exitCode).toBe(0);
    expect(result.stdout).toContain("Bun: missing");
    expect(result.stdout).toContain("./tinytop install-bun --yes");
    expect(result.stdout).toContain("Rust/Cargo: missing");
    expect(result.stdout).toContain("rustup.rs");
  });

  test("setup stops with clear Bun guidance when Bun is missing", async () => {
    const result = await runTinytop(["setup"]);

    expect(result.exitCode).toBe(1);
    expect(result.stderr).toContain("Bun is required before the Bun setup wizard can run");
    expect(result.stderr).toContain("./tinytop install-bun --yes");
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

  test("systemd render emits a single Rust collector/dashboard daemon by default", async () => {
    const result = await runTinytop(["systemd", "render"]);

    expect(result.exitCode).toBe(0);
    expect(result.stdout).toContain("tinytop.service");
    expect(result.stdout).toContain("ExecStart=");
    expect(result.stdout).toContain("tinytop-agent serve");
    expect(result.stdout).not.toContain("--public-dir");
    expect(result.stdout).not.toContain("TINYTOP_PUBLIC_DIR");
    expect(result.stdout).not.toContain("tinytop-writer.service");
    expect(result.stdout).not.toContain("tinytop-dashboard.service");
    expect(result.stdout).not.toContain("run src/collector-daemon.ts");
    expect(result.stdout).not.toContain("run legacy/bun-collector.ts");
    expect(result.stdout).not.toContain("run src/server.ts");
    expect(result.stdout).not.toContain("User=");
  });

  test("legacy Bun collector lives under legacy and not src", () => {
    expect(existsSync(join(repoRoot, "legacy/bun-collector.ts"))).toBe(true);
    expect(existsSync(join(repoRoot, "src/collector-daemon.ts"))).toBe(false);
  });

  test("systemd render can still emit the legacy Bun collector", async () => {
    const result = await runTinytop(["systemd", "render", "--bun"]);

    expect(result.exitCode).toBe(0);
    expect(result.stdout).toContain("tinytop-collector.service");
    expect(result.stdout).not.toContain("tinytop-writer.service");
    expect(result.stdout).toContain("run legacy/bun-collector.ts");
    expect(result.stdout).toContain("Description=TinyTop legacy Bun collector");
    expect(result.stdout).not.toContain("tinytop-agent serve");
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

  test("start auto-selects the Rust collector/dashboard when an agent binary is available", async () => {
    const dir = makeTempDir("tinytop-runtime-");
    const agentPath = join(dir, "tinytop-agent");
    writeFileSync(agentPath, "#!/usr/bin/env bash\nprintf 'agent:%s\\n' \"$*\"\n");
    chmodSync(agentPath, 0o755);

    const result = await runTinytop(["start"], {
      TINYTOP_AGENT_BIN: agentPath,
      TINYTOP_RUNTIME: "auto",
    });

    expect(result.exitCode).toBe(0);
    expect(result.stdout).toContain("Auto-selected Rust collector/dashboard daemon");
    expect(result.stdout).toContain("agent:serve");
  });

  test("start_writes_its_pid_file_only_under_the_test_runtime_dir", async () => {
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

  test("start honors the legacy Bun runtime override", async () => {
    const dir = makeTempDir("tinytop-runtime-");
    const bunPath = join(dir, "bun");
    writeFileSync(bunPath, "#!/usr/bin/env bash\nprintf 'bun:%s\\n' \"$*\"\n");
    chmodSync(bunPath, 0o755);
    installCommandStubs(dir);

    const result = await runTinytop(["start"], {
      PATH: `${dir}:/usr/bin:/bin`,
      TINYTOP_RUNTIME: "legacy",
    });

    expect(result.exitCode).toBe(0);
    expect(result.stdout).toContain("Auto-selected legacy Bun dashboard");
    expect(result.stdout).toContain("bun:run dev");
  });

  test("start honors bun as an alias for the legacy runtime override", async () => {
    const dir = makeTempDir("tinytop-runtime-");
    const bunPath = join(dir, "bun");
    writeFileSync(bunPath, "#!/usr/bin/env bash\nprintf 'bun:%s\\n' \"$*\"\n");
    chmodSync(bunPath, 0o755);
    installCommandStubs(dir);

    const result = await runTinytop(["start"], {
      PATH: `${dir}:/usr/bin:/bin`,
      TINYTOP_RUNTIME: "bun",
    });

    expect(result.exitCode).toBe(0);
    expect(result.stdout).toContain("Auto-selected legacy Bun dashboard");
    expect(result.stdout).toContain("bun:run dev");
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

  test("systemd render propagates TINYTOP_HISTORY_DB and XDG_DATA_HOME into Rust and Bun units", async () => {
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

    const bunCustom = await runTinytop(["systemd", "render", "--bun"], {
      TINYTOP_HISTORY_DB: customDb,
      HOST: "127.0.0.1",
      PORT: "4311",
      HISTORY_WRITER_HOST: "127.0.0.1",
      HISTORY_WRITER_PORT: "4312",
    });
    expect(bunCustom.exitCode).toBe(0);
    expect(bunCustom.stdout).toContain(`Environment="TINYTOP_HISTORY_DB=${customDb}"`);
    expect(bunCustom.stdout).toContain('Environment="HOST=127.0.0.1"');
    expect(bunCustom.stdout).toContain('Environment="PORT=4311"');
    expect(bunCustom.stdout).toContain('Environment="HISTORY_WRITER_HOST=127.0.0.1"');
    expect(bunCustom.stdout).toContain('Environment="HISTORY_WRITER_PORT=4312"');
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
