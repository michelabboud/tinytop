"""Exercise local recovery on a disposable Linux user unit. Never select an existing service."""
import argparse
import json
import os
from pathlib import Path
import secrets
import socket
import subprocess
import sys
import tempfile
import time


def fixture(root, port):
    from http.server import HTTPServer, BaseHTTPRequestHandler

    class Ready(BaseHTTPRequestHandler):
        def do_GET(self):
            self.send_response(200 if self.path == "/ready" else 404)
            self.end_headers()

    with HTTPServer(("127.0.0.1", int(port)), Ready) as server:
        server.timeout = 0.2
        with (root / "starts").open("a") as starts:
            print(os.getpid(), file=starts)
        while not (root / "exit").exists():
            server.handle_request()
        (root / "exit").unlink()
        return 17


def exercise(binary, root):
    runtime = Path(f"/run/user/{os.getuid()}")
    env = dict(HOME=str(root), XDG_RUNTIME_DIR=str(runtime), PATH="/usr/bin:/bin",
               TINYTOP_HISTORY_DB=str(root / "history.sqlite"), TOKIO_WORKER_THREADS="2")
    unit = f"pw-drill-{secrets.token_hex(12)}.service"
    directory = runtime / "systemd/user"
    path = directory / unit
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]

    def run(*args, check=True):
        result = subprocess.run(args, cwd=root, env=env, capture_output=True, text=True, timeout=15)
        if check and result.returncode:
            with (root / "errors.log").open("a") as log:
                log.write(result.stderr)
            result.check_returncode()
        return result.stdout.strip()

    def cli(*args):
        return json.loads(run(binary, "packwatch", *args))

    def manager(*args, **kwargs):
        return run("/usr/bin/systemctl", "--user", *args, **kwargs)

    def wait(label, test, seconds=30):
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            if agent.poll() is not None:
                raise RuntimeError("runner exited")
            if test():
                print(label, flush=True)
                return
            time.sleep(1)
        raise RuntimeError(f"{label} timed out")

    def status():
        return cli("recovery", "status")

    def reason(value):
        events = status()["events"]
        return bool(events) and events[0]["reason"] == value

    def healthy():
        states = cli("status")["states"]
        return len(states) == 2 and all(s["state"] == "healthy" for s in states)

    def starts(count):
        if len((root / "starts").read_text().splitlines()) != count:
            raise RuntimeError("unexpected service start count")

    def arm():
        preview = cli("recovery", "observe", *pair)
        cli("recovery", "arm", "--confirm", preview["confirm"])

    if status()["mode"] != "off":
        raise RuntimeError("expected recovery off")
    cli("profile", "set", "watchdog-only")
    cli("policy", "set", "--interval", "3", "--timeout", "1", "--failures", "2", "--recoveries", "2")
    cli("check", "add", "service", "--name", "user:" + unit, "--id", "svc")
    cli("check", "add", "http", "--url", f"http://127.0.0.1:{port}/ready", "--id", "ready")
    pair = ["--service", "svc", "--ready", "ready"]
    marker = cli("recovery", "preview", *pair)["documentation"]
    script = root / "fixture.py"
    script.write_bytes(Path(__file__).read_bytes())
    definition = (f"[Unit]\nDescription=PackWatch disposable test\nDocumentation={marker}\n"
                  f"[Service]\nType=exec\nExecStart=/usr/bin/python3 {script} fixture {root} {port}\nRestart=no\n")
    made_dir = not directory.exists()
    directory.mkdir(exist_ok=True)
    with path.open("x") as stream:
        stream.write(definition)
    agent = None
    try:
        manager("daemon-reload")
        if manager("show", "-p", "FragmentPath", "--value", unit) != str(path):
            raise RuntimeError("unexpected unit identity")
        manager("start", unit)
        with (root / "runner.log").open("xb") as log:
            agent = subprocess.Popen([binary, "serve"], env=env, cwd=root, stdout=log, stderr=log)
        wait("healthy", healthy)
        arm()
        manager("stop", unit)
        wait("intentional stop suppressed", lambda: reason("manager_unconfirmed"))
        starts(1)
        manager("start", unit)
        wait("manually restored", healthy)
        (root / "exit").touch()
        wait("failure entered grace", lambda: reason("grace"))
        cli("recovery", "off")
        time.sleep(65)
        starts(2)
        if status()["mode"] != "off" or any(e["decision"] == "reserved" for e in status()["events"]):
            raise RuntimeError("off did not cancel pending work")
        print("off suppressed recovery past grace", flush=True)
        manager("start", unit)
        wait("maintenance complete", healthy)
        starts(3)
        arm()
        (root / "exit").touch()
        wait("new failure entered grace", lambda: reason("grace"))
        wait("verified", lambda: status()["services"][0]["phase"] == "verified", 195)
        starts(4)
        if sum(e["decision"] == "reserved" for e in status()["events"]) != 1 or not healthy():
            raise RuntimeError("expected exactly one verified recovery")
        cli("recovery", "off")
        print("one reservation, one automatic start, both checks healthy, policy off")
    finally:
        if agent is not None and agent.poll() is None:
            agent.terminate()
            agent.wait(timeout=15)
        if path.read_text() == definition and manager("show", "-p", "FragmentPath", "--value", unit, check=False) == str(path):
            manager("stop", unit)
            manager("reset-failed", unit, check=False)
            path.unlink()
            manager("daemon-reload")
            if made_dir and not any(directory.iterdir()):
                directory.rmdir()
        else:
            raise RuntimeError("unit changed, inspect fixture manually")


if __name__ == "__main__":
    if sys.argv[1:2] == ["fixture"]:
        sys.exit(fixture(Path(sys.argv[2]), sys.argv[3]))
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--run", required=True, action="store_true")
    args = parser.parse_args()
    if sys.platform != "linux" or os.getuid() == 0:
        parser.error("requires a non-root Linux user manager")
    root = Path(tempfile.mkdtemp(prefix="pw-recovery-", dir="/tmp"))
    print(f"Private evidence in {root}", flush=True)
    exercise(args.binary.resolve(strict=True), root)
