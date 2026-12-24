#!/usr/bin/env python3
"""Cross-platform runtime QA smoke suite for TinyTop release binaries.

Runs identically on Linux, Windows, and macOS CI runners after building the
native `tinytop` binary. Exercises:
  1. CLI `--help` and non-loopback `--host 0.0.0.0` refusal (`C-HIGH bind`)
  2. Live `collect --json` telemetry structure across OS-native collectors
  3. Live `serve` daemon startup, `/api/version` (`dashboardAssetsSha256`),
     `/api/snapshot`, `/api/history/coverage`, embedded `/` HTML,
     `GET`/`PUT /api/settings` with the `tinytop token` value,
     `POST /api/alerts/test` (400), JSON 404
  4. `db stats --json` (`userVersion == 8`) and WAL-safe `db backup`
  5. Clean daemon shutdown
"""

import json
import os
import platform
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path


def expected_platform_name() -> str:
    system = platform.system().lower()
    if system == "darwin":
        return "macos"
    if system == "windows":
        return "windows"
    return "linux"


def find_free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def http_request(url: str, method: str = "GET", body: bytes | None = None, headers: dict[str, str] | None = None):
    req = urllib.request.Request(url, data=body, method=method, headers=headers or {})
    try:
        with urllib.request.urlopen(req, timeout=5) as resp:
            return resp.status, resp.read()
    except urllib.error.HTTPError as err:
        return err.code, err.read()


def wait_for_version(base_url: str, proc: subprocess.Popen, timeout_sec: float = 20.0) -> dict:
    deadline = time.monotonic() + timeout_sec
    last_err = None
    while time.monotonic() < deadline:
        if proc.poll() is not None:
            out, err = proc.communicate(timeout=5)
            raise RuntimeError(
                f"tinytop serve exited early with code {proc.returncode}\n"
                f"stdout: {out.decode('utf-8', 'replace')}\n"
                f"stderr: {err.decode('utf-8', 'replace')}"
            )
        try:
            status, payload = http_request(f"{base_url}/api/version")
            if status == 200:
                return json.loads(payload.decode("utf-8"))
        except Exception as exc:
            last_err = exc
        time.sleep(0.25)
    raise RuntimeError(f"Timed out waiting for {base_url}/api/version (last error: {last_err})")


def run_qa(binary_path: Path, expected_version: str) -> None:
    expected_os = expected_platform_name()
    print(f"[QA] Binary: {binary_path}")
    print(f"[QA] Expected OS: {expected_os}, version: {expected_version}")

    expected_port = "4275" if expected_os == "windows" else "4274"
    # 1. --version, --help, service render & --llm-guide smoke checks
    ver_res = subprocess.run([str(binary_path), "--version"], capture_output=True, text=True, encoding="utf-8", timeout=15)
    assert ver_res.returncode == 0, f"--version failed: {ver_res.stderr}"
    assert expected_version in ver_res.stdout, f"expected {expected_version} in --version: {ver_res.stdout}"

    help_res = subprocess.run([str(binary_path), "--help"], capture_output=True, text=True, encoding="utf-8", timeout=15)
    assert help_res.returncode == 0, f"--help failed: {help_res.stderr}"
    assert "serve" in help_res.stdout and "--allow-remote" in help_res.stdout and "--llm-guide" in help_res.stdout, (
        "missing serve/--allow-remote/--llm-guide in --help"
    )
    print("[QA] PASS: --version & --help")

    svc_res = subprocess.run([str(binary_path), "service", "render"], capture_output=True, text=True, encoding="utf-8", timeout=15)
    assert svc_res.returncode == 0, f"service render failed: {svc_res.stderr}"
    assert "serve" in svc_res.stdout and expected_port in svc_res.stdout, f"unexpected service render: {svc_res.stdout}"
    print("[QA] PASS: service render")

    guide_res = subprocess.run(
        [str(binary_path), "--llm-guide", "--full"],
        capture_output=True,
        text=True,
        encoding="utf-8",
        timeout=20,
    )
    assert guide_res.returncode == 0, f"--llm-guide --full failed: {guide_res.stderr}"
    assert "# tinytop for agents" in guide_res.stdout and "## LIVE STATE (read at invocation)" in guide_res.stdout
    assert "2026-07-28" in guide_res.stdout and "## Full HTTP JSON API reference" in guide_res.stdout
    print("[QA] PASS: --llm-guide --full")

    # 2. Loopback-only guard (C-HIGH bind)
    with tempfile.TemporaryDirectory(prefix="tinytop-qa-") as tmp_str:
        tmp_dir = Path(tmp_str)
        db_path = tmp_dir / "history.sqlite"
        backup_path = tmp_dir / "backup.sqlite"

        remote_res = subprocess.run(
            [str(binary_path), "serve", "--host", "0.0.0.0", "--port", "4299", "--sqlite", str(db_path)],
            capture_output=True,
            text=True,
            encoding="utf-8",
            timeout=15,
        )
        assert remote_res.returncode != 0, "0.0.0.0 bind without --allow-remote must fail"
        combined = f"{remote_res.stdout}\n{remote_res.stderr}"
        assert "--allow-remote" in combined, f"expected --allow-remote guidance, got: {combined}"
        assert not db_path.exists(), "refused bind must not create database"
        print("[QA] PASS: loopback-only bind guard")

        # 3. Live telemetry collection (`collect --json`)
        collect_res = subprocess.run(
            [str(binary_path), "collect", "--json"],
            capture_output=True,
            text=True,
            encoding="utf-8",
            timeout=30,
        )
        assert collect_res.returncode == 0, f"collect --json failed: {collect_res.stderr}"
        snap = json.loads(collect_res.stdout)
        assert snap["identity"]["platform"] == expected_os, f"unexpected platform: {snap['identity']}"
        assert snap["identity"]["hostname"], "hostname must be non-empty"
        assert snap["cpu"]["cores"] >= 1, f"expected >=1 core: {snap['cpu']}"
        assert 0.0 <= snap["cpu"]["usagePercent"] <= 100.0, f"invalid cpu percent: {snap['cpu']}"
        assert snap["memory"]["totalBytes"] > 0, f"expected totalBytes > 0: {snap['memory']}"
        assert len(snap["filesystems"]) >= 1, "expected at least one filesystem"
        assert len(snap["processes"]) >= 1, "expected at least one process"
        first_proc = snap["processes"][0]
        assert first_proc["pid"] >= 0 and first_proc["command"], f"bad process entry: {first_proc}"
        assert first_proc.get("cpuRank") is not None or first_proc.get("memoryRank") is not None, (
            f"expected process rank on native collector: {first_proc}"
        )
        print(
            f"[QA] PASS: collect --json (platform={snap['identity']['platform']}, "
            f"cores={snap['cpu']['cores']}, cpu={snap['cpu']['usagePercent']}%, "
            f"fs={len(snap['filesystems'])}, procs={len(snap['processes'])}, "
            f"diskIo={'yes' if snap.get('diskIo') else 'no'}, "
            f"netIo={'yes' if snap.get('networkIo') else 'no'}, "
            f"gpus={len(snap.get('gpus', []))})"
        )

        # 4. Live HTTP server (`serve`) + SQLite schema v8 + embedded dashboard + API contract
        port = find_free_port()
        base_url = f"http://127.0.0.1:{port}"
        proc = subprocess.Popen(
            [
                str(binary_path),
                "serve",
                "--host",
                "127.0.0.1",
                "--port",
                str(port),
                "--sqlite",
                str(db_path),
            ],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
        try:
            version = wait_for_version(base_url, proc)
            assert version["version"] == expected_version, f"version mismatch: {version}"
            assert version["runtime"] == "rust", f"unexpected runtime: {version}"
            assert version["dashboard"] == "embedded", f"expected embedded dashboard: {version}"
            sha = version.get("dashboardAssetsSha256", "")
            assert len(sha) == 64 and all(c in "0123456789abcdef" for c in sha), (
                f"invalid dashboardAssetsSha256: {sha!r}"
            )
            assert version["daemon"]["os"] == expected_os, f"unexpected daemon.os: {version['daemon']}"
            assert version["sampler"]["lastSampleAtMs"] > 0, f"expected live sampler: {version['sampler']}"
            print(f"[QA] PASS: GET /api/version (v{version['version']}, sha256={sha[:12]}...)")

            status, snap_bytes = http_request(f"{base_url}/api/snapshot")
            assert status == 200, f"/api/snapshot status={status}"
            live_snap = json.loads(snap_bytes.decode("utf-8"))
            assert live_snap["identity"]["platform"] == expected_os
            assert live_snap["sampler"]["pollIntervalMs"] >= 250
            print("[QA] PASS: GET /api/snapshot")

            status, cov_bytes = http_request(f"{base_url}/api/history/coverage")
            assert status == 200, f"/api/history/coverage status={status}"
            cov = json.loads(cov_bytes.decode("utf-8"))
            assert cov["sampleCount"] >= 1, f"expected sampleCount >= 1: {cov}"
            assert cov["alerts"]["enabled"] is False, f"alerts must default to off: {cov['alerts']}"
            print("[QA] PASS: GET /api/history/coverage")

            status, html_bytes = http_request(f"{base_url}/")
            assert status == 200, f"GET / status={status}"
            html = html_bytes.decode("utf-8")
            for hook in ("disk-io-value", "network-io-value", "process-group-mode", "alerts-settings-group"):
                assert hook in html, f"missing embedded UI hook {hook!r}"
            print("[QA] PASS: GET / (embedded dashboard HTML hooks)")

            status, settings_bytes = http_request(f"{base_url}/api/settings")
            assert status == 200, f"GET /api/settings status={status}"
            settings = json.loads(settings_bytes.decode("utf-8"))
            settings["topProcessCount"] = 8
            status, refused_bytes = http_request(
                f"{base_url}/api/settings",
                method="PUT",
                body=json.dumps(settings).encode("utf-8"),
                headers={"Content-Type": "application/json"},
            )
            assert status == 401, f"PUT /api/settings without the token expected 401, got {status}: {refused_bytes}"
            print("[QA] PASS: PUT /api/settings needs the settings token")
            token_res = subprocess.run(
                [str(binary_path), "token", "--sqlite", str(db_path)],
                capture_output=True,
                text=True,
                encoding="utf-8",
                timeout=15,
            )
            assert token_res.returncode == 0, f"token failed: {token_res.stdout} {token_res.stderr}"
            token = token_res.stdout.strip()
            status, put_bytes = http_request(
                f"{base_url}/api/settings",
                method="PUT",
                body=json.dumps(settings).encode("utf-8"),
                headers={"Content-Type": "application/json", "X-TinyTop-Token": token},
            )
            assert status == 200, f"PUT /api/settings status={status}: {put_bytes}"
            updated = json.loads(put_bytes.decode("utf-8"))
            assert updated["topProcessCount"] == 8
            print("[QA] PASS: GET/PUT /api/settings round-trip")

            status, test_alert_bytes = http_request(
                f"{base_url}/api/alerts/test", method="POST", body=b"{}", headers={"X-TinyTop-Token": token}
            )
            assert status == 400, f"POST /api/alerts/test without URL expected 400, got {status}: {test_alert_bytes}"
            print("[QA] PASS: POST /api/alerts/test validation (400)")

            status, not_found_bytes = http_request(f"{base_url}/api/does-not-exist")
            assert status == 404, f"unknown route expected 404, got {status}"
            assert "error" in json.loads(not_found_bytes.decode("utf-8"))
            print("[QA] PASS: JSON 404 fallback")

            # 4b. MCP 2026-07-28 Streamable HTTP endpoint (/mcp)
            mcp_list_body = json.dumps({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/list",
                "params": {
                    "_meta": {
                        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                        "io.modelcontextprotocol/clientInfo": {"name": "ci-qa", "version": "1.0"},
                    }
                },
            }).encode("utf-8")
            status, mcp_list_bytes = http_request(
                f"{base_url}/mcp",
                method="POST",
                body=mcp_list_body,
                headers={
                    "Content-Type": "application/json",
                    "MCP-Protocol-Version": "2026-07-28",
                    "Mcp-Method": "tools/list",
                },
            )
            assert status == 200, f"POST /mcp tools/list status={status}: {mcp_list_bytes}"
            mcp_list = json.loads(mcp_list_bytes.decode("utf-8"))
            assert len(mcp_list["result"]["tools"]) == 8, f"expected 8 MCP tools: {mcp_list}"
            assert mcp_list["result"]["_meta"]["io.modelcontextprotocol/protocolVersion"] == "2026-07-28"

            mcp_call_body = json.dumps({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "get_system_snapshot",
                    "arguments": {"includeProcesses": False},
                    "_meta": {"io.modelcontextprotocol/protocolVersion": "2026-07-28"},
                },
            }).encode("utf-8")
            status, mcp_call_bytes = http_request(
                f"{base_url}/mcp",
                method="POST",
                body=mcp_call_body,
                headers={
                    "Content-Type": "application/json",
                    "MCP-Protocol-Version": "2026-07-28",
                    "Mcp-Method": "tools/call",
                    "Mcp-Name": "get_system_snapshot",
                },
            )
            assert status == 200, f"POST /mcp tools/call status={status}"
            mcp_call = json.loads(mcp_call_bytes.decode("utf-8"))
            assert mcp_call["result"]["isError"] is False
            assert mcp_call["result"]["structuredContent"]["identity"]["platform"] == expected_os

            status, _ = http_request(
                f"{base_url}/mcp",
                method="POST",
                body=b'{"jsonrpc":"2.0","id":3,"method":"ping"}',
                headers={"Content-Type": "application/json", "Origin": "https://evil.example"},
            )
            assert status == 403, f"foreign Origin on /mcp expected 403, got {status}"

            status, _ = http_request(f"{base_url}/mcp", method="GET")
            assert status == 405, f"GET /mcp expected 405, got {status}"
            print("[QA] PASS: MCP 2026-07-28 Streamable HTTP (/mcp)")

            # 4c. Smart port conflict detection (`port check`)
            pc_self = subprocess.run(
                [str(binary_path), "port", "check", "--host", "127.0.0.1", "--port", str(port), "--json"],
                capture_output=True,
                text=True,
                encoding="utf-8",
                timeout=10,
            )
            assert pc_self.returncode == 0, f"port check on live daemon failed: {pc_self.stderr}"
            pc_self_json = json.loads(pc_self.stdout)
            assert pc_self_json["status"] == "tinytop", f"expected tinytop status: {pc_self_json}"
            with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as occupied:
                occupied.bind(("127.0.0.1", 0))
                occupied.listen(1)
                busy_port = occupied.getsockname()[1]
                pc_busy = subprocess.run(
                    [
                        str(binary_path),
                        "port",
                        "check",
                        "--host",
                        "127.0.0.1",
                        "--port",
                        str(busy_port),
                        "--pick-free",
                        "--json",
                    ],
                    capture_output=True,
                    text=True,
                    encoding="utf-8",
                    timeout=10,
                )
                assert pc_busy.returncode == 0, f"port check --pick-free failed: {pc_busy.stderr}"
                pc_busy_json = json.loads(pc_busy.stdout)
                assert pc_busy_json["status"] == "in_use", f"expected in_use: {pc_busy_json}"
                assert pc_busy_json["selectedPort"] and pc_busy_json["selectedPort"] != busy_port
            print("[QA] PASS: port check (tinytop detection & --pick-free)")

            # 5. Online db stats (schema v8) & WAL-safe db backup while daemon is running
            stats_res = subprocess.run(
                [str(binary_path), "db", "stats", "--sqlite", str(db_path), "--json"],
                capture_output=True,
                text=True,
                encoding="utf-8",
                timeout=15,
            )
            assert stats_res.returncode == 0, f"db stats failed: {stats_res.stderr}"
            stats_json = json.loads(stats_res.stdout)
            assert stats_json["value"]["userVersion"] == 8, f"expected schema v8: {stats_json}"
            print("[QA] PASS: db stats --json (userVersion=8)")

            backup_res = subprocess.run(
                [str(binary_path), "db", "backup", str(backup_path), "--sqlite", str(db_path)],
                capture_output=True,
                text=True,
                encoding="utf-8",
                timeout=15,
            )
            assert backup_res.returncode == 0, f"db backup failed: {backup_res.stderr}"
            assert backup_path.exists() and backup_path.stat().st_size > 0, "backup file missing or empty"
            print("[QA] PASS: online WAL-safe db backup (VACUUM INTO)")
        finally:
            if expected_os == "windows":
                proc.terminate()
            else:
                proc.send_signal(signal.SIGTERM)
            try:
                proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=5)
            out = proc.stdout.read().decode("utf-8", "replace") if proc.stdout else ""
            if expected_os != "windows":
                assert proc.returncode == 0, f"daemon did not exit 0 on SIGTERM: code={proc.returncode}"
                assert "stopped cleanly" in out, f"missing clean shutdown log: {out}"
            print(f"[QA] PASS: daemon shutdown (rc={proc.returncode})")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        print("Usage: ci-runtime-qa.py <path-to-tinytop>", file=sys.stderr)
        sys.exit(2)
    repo_root = Path(__file__).resolve().parent.parent
    version = (repo_root / "VERSION").read_text(encoding="utf-8").strip()
    run_qa(Path(sys.argv[1]).resolve(), version)
    print("[QA] ALL RUNTIME CHECKS PASSED.")
