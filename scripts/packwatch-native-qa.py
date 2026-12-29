#!/usr/bin/env python3
"""Exercise one built PackWatch binary against disposable local targets.

    python3 scripts/packwatch-native-qa.py agent/target/debug/tinytop

--service NAME additionally observes an already-running native service. No
service is installed or controlled. Restart means the fixture process only.
"""

import argparse
from contextlib import contextmanager
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import platform
import subprocess
import sys
import tempfile
import threading
import time


# Allow for native process enumeration and slower hosted CI filesystems.
PHASE_SECONDS = 45
COMMAND_SECONDS = 15
SHUTDOWN_SECONDS = 10
POLL_SECONDS = 0.5


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def isolated_env(root):
    env = {key: value for key, value in os.environ.items()
           if key.upper() not in {"HOST", "PORT", "DATABASE_URL"}
           and not key.upper().startswith(("TINYTOP_", "HISTORY_"))}
    for key in ("HOME", "USERPROFILE", "LOCALAPPDATA", "APPDATA",
                "XDG_DATA_HOME", "XDG_CONFIG_HOME"):
        directory = root / key.lower()
        directory.mkdir()
        env[key] = str(directory)
    env.update(TINYTOP_HISTORY_DB=str(root / "history.sqlite"), TOKIO_WORKER_THREADS="2")
    return env


class Readiness(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path != "/ready":
            self.send_error(404)
            return
        self.send_response(503 if self.server.fault.is_set() else 200)
        self.send_header("Content-Length", "0")
        self.end_headers()

    def log_message(self, *args):
        pass  # The test records transitions, not individual probe requests.


@contextmanager
def endpoint():
    with ThreadingHTTPServer(("127.0.0.1", 0), Readiness) as server:
        server.fault = threading.Event()
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield server
        finally:
            server.shutdown()
            thread.join(SHUTDOWN_SECONDS)
            require(not thread.is_alive(), "readiness fixture failed to close")


def stop(child):
    if child.poll() is None:
        child.terminate()
        try:
            child.wait(timeout=SHUTDOWN_SECONDS)
        except subprocess.TimeoutExpired:
            child.kill()
            child.wait(timeout=SHUTDOWN_SECONDS)
            raise


@contextmanager
def launch(command, root, env):
    child = subprocess.Popen(command, cwd=root, env=env, stdin=subprocess.DEVNULL,
                             stdout=subprocess.DEVNULL)
    try:
        yield child
    finally:
        stop(child)


def check_history(status, incident_id, recovered=False):
    incidents = status["incidents"]
    require(len(incidents) == 1, "expected precisely one HTTP incident")
    incident = incidents[0]
    expected = [(1, "opened", "http_unexpected_status")]
    if recovered:
        expected.append((2, "recovered", "http_expected_status"))
    require(incident["id"] == incident_id and incident["key"] == "local/ready"
            and incident["state"] == ("recovered" if recovered else "open"),
            "HTTP incident changed identity or state")
    events = status["transitions"]
    require(all(e["key"] == "local/ready" and e["incident_id"] == incident_id for e in events),
            "transition references a different incident")
    actual = [(e["sequence"], e["transition"], e["reason"]) for e in reversed(events)]
    require(actual == expected, f"expected {expected}, got {actual}")
    require(status["notifications"]["attempts"] == 0, "unexpected delivery attempt")


def exercise(binary, service, root, server, worker, env):
    def cli(*args):
        result = subprocess.run([binary, "packwatch", *args], cwd=root, env=env,
                                stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                timeout=COMMAND_SECONDS, check=True)
        return json.loads(result.stdout)

    require(cli("status")["configuration"]["profile"] == "monitor", "unexpected default profile")
    cli("profile", "set", "watchdog-only")
    cli("policy", "set", "--interval", "3", "--timeout", "2",
        "--failures", "2", "--recoveries", "2")
    cli("check", "add", "agent", "--id", "pulse")
    cli("check", "add", "process", "--id", "worker", "--name", f"pid:{worker.pid}")
    cli("check", "add", "http", "--id", "ready", "--url",
        f"http://127.0.0.1:{server.server_port}/ready")
    healthy = {"local/pulse": ("healthy", "scheduler_alive"),
               "local/worker": ("healthy", "process_present"),
               "local/ready": ("healthy", "http_expected_status")}
    if service:
        cli("check", "add", "service", "--id", "unit", "--name", service)
        healthy["local/unit"] = ("healthy", "service_running")
    failed = dict(healthy)
    failed["local/ready"] = ("unhealthy", "http_unexpected_status")

    def wait_for(phase, agent, expected, incidents):
        deadline = time.monotonic() + PHASE_SECONDS
        while True:
            require(agent.poll() is None, f"{phase}: agent exited with {agent.returncode}")
            status = cli("status")
            observed = {s["key"]: (s["state"], s["reason"]) for s in status["states"]}
            current = {i["key"]: i["state"] for i in status["incidents"]}
            if status["running"] and observed == expected and current == incidents:
                print(f"PASS {phase}: {observed}, incidents {current}", flush=True)
                return status
            if time.monotonic() >= deadline:
                raise RuntimeError(f"{phase} timed out: {observed}, incidents {current}")
            time.sleep(POLL_SECONDS)

    command = [binary, "serve"]
    opened = {"local/ready": "open"}
    with launch(command, root, env) as agent:
        initial = wait_for("initial", agent, healthy, {})
        server.fault.set()
        status = wait_for("HTTP 503 while worker stays up", agent, failed, opened)
        incident_id = status["incidents"][0]["id"]
        check_history(status, incident_id)

    stopped = cli("status")
    require(not stopped["running"] and len(stopped["states"]) == len(healthy)
            and all(s["state"] == "stale" for s in stopped["states"]),
            "stopped runner still advertised current observations")
    check_history(stopped, incident_id)
    print("PASS stopped runner shows stale evidence and preserves the open incident", flush=True)

    with launch(command, root, env) as agent:
        status = wait_for("restart during outage", agent, failed, opened)
        require(status["observer_id"] == initial["observer_id"], "observer changed across restart")
        check_history(status, incident_id)
        server.fault.clear()
        recovered = {"local/ready": "recovered"}
        status = wait_for("fresh HTTP recovery", agent, healthy, recovered)
        check_history(status, incident_id, recovered=True)
        require(worker.poll() is None, "fixture worker exited unexpectedly")
        stop(worker)
        missing = dict(healthy)
        missing["local/worker"] = ("unhealthy", "process_missing")
        status = wait_for("worker exits while HTTP stays up", agent, missing,
                          {**recovered, "local/worker": "open"})
        require(len(status["incidents"]) == 2, "unexpected duplicate incident")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--service", help="also query this running service without changing it")
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    digest = hashlib.sha256()
    with binary.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    print(f"{platform.system()} {platform.machine()} SHA256 {digest.hexdigest()}", flush=True)
    with tempfile.TemporaryDirectory(prefix="tinytop-packwatch-") as directory, endpoint() as server:
        root = Path(directory).resolve()
        env = isolated_env(root)
        # A private child gives the process check an independently controlled PID.
        with launch([sys.executable, "-I", "-c", "import time; time.sleep(600)"], root, env) as worker:
            exercise(binary, args.service, root, server, worker, env)


if __name__ == "__main__":
    main()
