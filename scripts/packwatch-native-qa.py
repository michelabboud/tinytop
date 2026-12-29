#!/usr/bin/env python3
"""Exercise one built PackWatch binary against disposable local targets.

    python3 scripts/packwatch-native-qa.py agent/target/debug/tinytop

--service NAME additionally observes an already-running native service. No
service is installed or controlled. Restart means the fixture process only.
--report PATH creates a new sanitized JSON receipt, including on a failed drill.
Private diagnostics remain in the local tinytop-packwatch-* temp directory on
failure. Never publish the fixture or its logs. Hosted runners are ephemeral.
"""

import argparse
from contextlib import contextmanager
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import traceback


# Allow for native process enumeration and slower hosted CI filesystems.
PHASE_SECONDS = 45
COMMAND_SECONDS = 15
SHUTDOWN_SECONDS = 10
POLL_SECONDS = 0.5


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def isolated_env(root):
    allowed = {"SYSTEMROOT", "WINDIR", "COMSPEC", "PATH", "PATHEXT", "LANG", "LC_ALL"}
    env = {key: value for key, value in os.environ.items() if key.upper() in allowed}
    env.update(TEMP=str(root), TMP=str(root), TMPDIR=str(root))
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
    with (root / "children.log").open("ab") as log:
        child = subprocess.Popen(command, cwd=root, env=env, stdin=subprocess.DEVNULL,
                                 stdout=log, stderr=subprocess.STDOUT)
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


def exercise(binary, service, root, server, worker, env, steps):
    def cli(*args):
        # Keep even partial CLI output on timeout. Only the parent parses it.
        with (root / "cli.log").open("ab+") as log, (root / "cli-errors.log").open("ab") as errors:
            start = log.tell()
            subprocess.run([binary, "packwatch", *args], cwd=root, env=env,
                           stdin=subprocess.DEVNULL, stdout=log, stderr=errors,
                           timeout=COMMAND_SECONDS, check=True)
            log.seek(start)
            return json.loads(log.read())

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

    def wait_for(phase, agent, expected, incidents, *, newer_than=None):
        deadline = time.monotonic() + PHASE_SECONDS
        while True:
            require(agent.poll() is None, f"{phase}: agent exited with {agent.returncode}")
            status = cli("status")
            observed = {s["key"]: (s["state"], s["reason"]) for s in status["states"]}
            current = {i["key"]: i["state"] for i in status["incidents"]}
            fresh = newer_than is None or all(
                row["observed_at"] > newer_than[row["key"]] for row in status["states"]
            )
            if status["running"] and observed == expected and current == incidents and fresh:
                return status
            if time.monotonic() >= deadline:
                raise RuntimeError(f"{phase} timed out: {observed}, incidents {current}")
            time.sleep(POLL_SECONDS)

    command = [binary, "serve"]
    opened = {"local/ready": "open"}
    steps["configuration"] = "passed"
    steps["initial"] = "started"
    with launch(command, root, env) as agent:
        initial = wait_for("initial", agent, healthy, {})
        steps["initial"] = "passed"
        steps["http_failure"] = "started"
        server.fault.set()
        status = wait_for("HTTP 503 while worker stays up", agent, failed, opened)
        incident_id = status["incidents"][0]["id"]
        check_history(status, incident_id)

    steps["http_failure"] = "passed"
    steps["stale_after_stop"] = "started"
    stopped = cli("status")
    require(not stopped["running"] and len(stopped["states"]) == len(healthy)
            and all(s["state"] == "stale" for s in stopped["states"]),
            "stopped runner still advertised current observations")
    check_history(stopped, incident_id)
    steps["stale_after_stop"] = "passed"
    steps["restart_during_outage"] = "started"

    with launch(command, root, env) as agent:
        previous = {row["key"]: row["observed_at"] for row in stopped["states"]}
        status = wait_for("restart during outage", agent, failed, opened, newer_than=previous)
        require(status["observer_id"] == initial["observer_id"], "observer changed across restart")
        check_history(status, incident_id)
        steps["restart_during_outage"] = "passed"
        steps["http_recovery"] = "started"
        server.fault.clear()
        recovered = {"local/ready": "recovered"}
        status = wait_for("fresh HTTP recovery", agent, healthy, recovered)
        check_history(status, incident_id, recovered=True)
        steps["http_recovery"] = "passed"
        steps["process_exit"] = "started"
        require(worker.poll() is None, "fixture worker exited unexpectedly")
        stop(worker)
        missing = dict(healthy)
        missing["local/worker"] = ("unhealthy", "process_missing")
        status = wait_for("worker exits while HTTP stays up", agent, missing,
                          {**recovered, "local/worker": "open"})
        require(len(status["incidents"]) == 2, "unexpected duplicate incident")
    steps["process_exit"] = "passed"


def run(args, receipt):
    steps = receipt["steps"]
    steps["binary"] = "started"
    binary = args.binary.resolve(strict=True)
    require(binary.is_file(), "binary must be a regular file")
    digest = hashlib.sha256()
    with binary.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    receipt["sha256"] = digest.hexdigest()
    steps["binary"] = "passed"
    steps["configuration"] = "started"
    root = Path(tempfile.mkdtemp(prefix="tinytop-packwatch-")).resolve()
    try:
        require(sys.executable and Path(sys.executable).is_file(), "Python executable unavailable")
        env = isolated_env(root)
        # A private child gives the process check an independently controlled PID.
        command = [sys.executable, "-I", "-c", "import time; time.sleep(600)"]
        with endpoint() as server, launch(command, root, env) as worker:
            exercise(binary, args.service, root, server, worker, env, steps)
    except BaseException:
        with (root / "failure.log").open("a", encoding="utf-8") as log:
            traceback.print_exc(file=log)
        raise
    # Only a successful run removes its own new, private, disposable fixture.
    steps["cleanup"] = "started"
    shutil.rmtree(root)
    steps["cleanup"] = "passed"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--service", help="also query this running service without changing it")
    parser.add_argument("--report", type=Path, help="create a new sanitized JSON receipt")
    args = parser.parse_args()
    system = platform.system()
    arch = platform.machine().lower()
    receipt = {
        "schema": 1,
        "os": system if system in ("Linux", "Darwin", "Windows") else "other",
        "architecture": arch if arch in ("x86_64", "amd64", "arm64", "aarch64") else "other",
        "sha256": None,
        "service_requested": bool(args.service),
        "steps": {},
        "result": "failed",
    }
    try:
        report = args.report.open("x", encoding="utf-8") if args.report else None
    except OSError:
        parser.error("cannot create a new report file; existing files are never overwritten")
    try:
        run(args, receipt)
        receipt["result"] = "passed"
    except (Exception, KeyboardInterrupt):
        for step, outcome in receipt["steps"].items():
            if outcome == "started":
                receipt["steps"][step] = "failed"
        print("FAIL PackWatch native drill. Inspect private diagnostics locally.", file=sys.stderr)
    # Only fixed fields, controlled step names and the executable digest leave the fixture.
    data = json.dumps(receipt, sort_keys=True)
    if report:
        with report:
            report.write(data + "\n")
        # Publish a boolean only after closing our own exclusive receipt. A preexisting
        # file must never be picked up by the workflow, even on an unsuccessful run.
        if os.environ.get("GITHUB_ACTIONS") == "true" and os.environ.get("GITHUB_OUTPUT"):
            with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
                output.write("receipt=true\n")
    print(data, flush=True)
    return 0 if receipt["result"] == "passed" else 1


if __name__ == "__main__":
    sys.exit(main())
