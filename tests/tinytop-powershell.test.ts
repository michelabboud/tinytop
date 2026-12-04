import { describe, expect, test } from "./harness.ts";
import { existsSync, readFileSync } from "node:fs";

function readPowerShellScript(): string {
  expect(existsSync("tinytop.ps1")).toBe(true);
  return readFileSync("tinytop.ps1", "utf8");
}

function readCmdWrapper(): string {
  expect(existsSync("tinytop.cmd")).toBe(true);
  return readFileSync("tinytop.cmd", "utf8");
}

describe("Windows PowerShell command center", () => {
  test("ships a native Windows command center", () => {
    const script = readPowerShellScript();

    expect(script).toContain("TinyTop");
    expect(script).toContain("function Invoke-TinyTopRustBuild");
    expect(script).toContain("function Install-TinyTopRustBinary");
    expect(script).toContain("function Start-TinyTop");
    expect(script).toContain("function Stop-TinyTop");
  });

  test("uses Windows-local install, state, and log paths", () => {
    const script = readPowerShellScript();

    expect(script).toContain("$env:LOCALAPPDATA");
    expect(script).toContain("TinyTop");
    expect(script).toContain("tinytop-agent.exe");
    expect(script).toContain("tinytop.log");
    expect(script).toContain("tinytop.pid");
    expect(script).toContain("history.sqlite");
  });

  test("defaults Windows to its own dashboard port to avoid WSL loopback collisions", () => {
    const script = readPowerShellScript();

    expect(script).toContain("$WslDashboardPort = 4274");
    expect(script).toContain("else { 4275 }");
    expect(script).toContain("Detected another TinyTop daemon");
    expect(script).toContain("http://$DefaultHost`:$DefaultPort");
  });

  test("builds the Windows collector feature explicitly", () => {
    const script = readPowerShellScript();

    expect(script).toContain("--no-default-features");
    expect(script).toContain("--features");
    expect(script).toContain("windows-collector");
  });

  test("manages a per-user Windows Scheduled Task without requiring SCM or elevation (ADR 0043)", () => {
    const script = readPowerShellScript();

    expect(script).toContain("function Install-TinyTopService");
    expect(script).toContain("function Uninstall-TinyTopService");
    expect(script).toContain("Register-ScheduledTask");
    expect(script).toContain("Unregister-ScheduledTask");
    expect(script).toContain("Start-ScheduledTask");
    expect(script).toContain("Stop-ScheduledTask");
    expect(script).toContain("Get-ScheduledTask");
    expect(script).toContain("-LogonType Interactive -RunLevel Limited");
    expect(script).toContain("-AtLogOn");
    expect(script).toContain("-ExecutionTimeLimit ([TimeSpan]::Zero)");
    expect(script).toContain("-RestartCount 3");
    expect(script).not.toContain("New-Service");
    expect(script).toContain('"task" {');
  });

  test("keeps service subcommands as an array under strict mode", () => {
    const script = readPowerShellScript();

    expect(script).toContain(
      "[string[]]$Rest = if (@($args).Count -gt 1) { @($args[1..(@($args).Count - 1)]) } else { @() }",
    );
    expect(script).toContain("if (@($Rest).Count -gt 0)");
  });

  test("ships an execution-policy-safe cmd wrapper", () => {
    const wrapper = readCmdWrapper();

    expect(wrapper).toContain("powershell.exe");
    expect(wrapper).toContain("-ExecutionPolicy Bypass");
    expect(wrapper).toContain('set "PSModulePath="');
    expect(wrapper).toContain("tinytop.ps1");
  });

  test("verifies the downloaded binary against its .sha256 sidecar before installing (F-H1)", () => {
    const script = readPowerShellScript();

    expect(script).toContain('$checksumUrl = "$url.sha256"');
    expect(script).toContain("[System.Security.Cryptography.SHA256]::Create()");
    expect(script).toContain("SHA-256 checksum mismatch");
    expect(script).toContain("Move-Item -LiteralPath $tempPath -Destination $destination -Force");
  });

  test("does not contain unescaped PowerShell $var: drive-syntax parser traps", () => {
    const script = readPowerShellScript();
    const matches = [...script.matchAll(/\$([A-Za-z0-9_]+):/g)].map((m) => m[1]!.toLowerCase());
    const allowedScopes = new Set(["env", "global", "script", "local", "private", "using"]);
    const bad = matches.filter((name) => !allowedScopes.has(name));

    expect(bad).toEqual([]);
  });

  test("does not mention systemd as the Windows service mechanism", () => {
    const script = readPowerShellScript();

    expect(script).not.toContain("systemd");
  });
});
