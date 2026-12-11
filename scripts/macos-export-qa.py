#!/usr/bin/env python3
"""CLI QA for TinyTop export, headless mode and mode switching.

Usage: python3 scripts/macos-export-qa.py <path-to-tinytop-binary>

Runs against a throwaway HOME + SQLite file and local mock servers, so it needs
no cloud credentials, no sshd, and never touches a real TinyTop install.

Covers:
  * `tinytop export` -> jsonl/json/toml/csv x none/gzip, content validated
  * Local destination (`export --push`)
  * S3-compatible destination: real SigV4-signed PUT received by a mock S3
    (Authorization scope, x-amz-content-sha256 == sha256(body), path-style key)
  * Azure Blob destination: BlockBlob PUT + SAS query received by a mock server
  * SCP destination: native `scp` invoked as an argument array (a recording shim
    stands in for scp), with -B -q -o BatchMode=yes -P <port> -i <key> -- ...
  * Credentials never persisted in SQLite / config exports
  * `config show/get/set` incl. TOML output and refusal of bad values
  * `mode` switching and true headless (zero TCP listener, SQLite keeps growing,
    clean SIGTERM shutdown)
"""

import gzip
import hashlib
import json
import os
import platform
import signal
import socket
import stat
import subprocess
import sys
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

BIN = str(Path(sys.argv[1] if len(sys.argv) > 1 else "agent/target/release/tinytop").resolve())
failures: list[str] = []
passes = 0


def check(name: str, ok: bool, detail: str = "") -> None:
    global passes
    if ok:
        passes += 1
        print(f"PASS  {name}")
    else:
        failures.append(f"{name} — {detail}" if detail else name)
        print(f"FAIL  {name}{' — ' + detail if detail else ''}")


def free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


class Recorder(BaseHTTPRequestHandler):
    received: list[dict] = []

    def do_PUT(self):  # noqa: N802
        length = int(self.headers.get("content-length", "0"))
        body = self.rfile.read(length)
        Recorder.received.append(
            {"path": self.path, "headers": {k.lower(): v for k, v in self.headers.items()}, "body": body}
        )
        self.send_response(201)
        self.send_header("content-length", "0")
        self.end_headers()

    def log_message(self, *_args):
        pass


mock_port = free_port()
mock = HTTPServer(("127.0.0.1", mock_port), Recorder)
threading.Thread(target=mock.serve_forever, daemon=True).start()

work = Path(tempfile.mkdtemp(prefix="tinytop-export-qa-"))
home = work / "home"
home.mkdir()
db = work / "history.sqlite"
db_url = f"sqlite://{db}"
shim_dir = work / "shim"
shim_dir.mkdir()
scp_log = work / "scp-args.log"

# Recording `scp` shim: proves tinytop calls scp as an argv array (never `sh -c`).
shim = shim_dir / "scp"
shim.write_text(f'#!/bin/sh\nfor a in "$@"; do printf \'%s\\n\' "$a" >> "{scp_log}"; done\nprintf -- \'--END--\\n\' >> "{scp_log}"\nexit 0\n')
shim.chmod(shim.stat().st_mode | stat.S_IEXEC)

BASE_ENV = {
    **os.environ,
    "HOME": str(home),
    "USERPROFILE": str(home),
    "TINYTOP_S3_ACCESS_KEY_ID": "AKIAQAEXAMPLE",
    "TINYTOP_S3_SECRET_ACCESS_KEY": "qa-secret-never-stored-0123456789",
    "TINYTOP_AZURE_BLOB_SAS": "sv=2024-11-04&sig=QASIGNATURE&sp=w",
}


def run(*args: str, env_extra: dict | None = None, ok: bool = True, input_: str | None = None):
    env = {**BASE_ENV, **(env_extra or {})}
    proc = subprocess.run([BIN, *args], capture_output=True, text=True, env=env, timeout=120, input=input_)
    if ok and proc.returncode != 0:
        raise RuntimeError(f"tinytop {' '.join(args)} failed ({proc.returncode}): {proc.stdout}\n{proc.stderr}")
    return proc


def cfg(key: str, value: str) -> None:
    run("config", "set", key, value, "--sqlite", db_url)


def push() -> dict:
    return json.loads(run("export", "--push", "--json", "--sqlite", db_url).stdout)


print(f"TinyTop export/headless QA on {platform.system()} {platform.machine()} using {BIN}")

# --- bootstrap a database with real samples --------------------------------
for _ in range(3):
    run("collect", "--json", "--sqlite", db_url)
    time.sleep(1.1)
check("bootstrap: collect created SQLite with samples", db.exists())

# --- 1. formats x compression ---------------------------------------------
for fmt in ("jsonl", "json", "toml", "csv"):
    for comp in ("none", "gzip"):
        out = work / f"out-{fmt}-{comp}.{fmt}{'.gz' if comp == 'gzip' else ''}"
        meta = json.loads(run("export", "--format", fmt, "--compress", comp, "--window", "1h", "--out", str(out), "--json", "--sqlite", db_url).stdout)
        raw = out.read_bytes()
        if comp == "gzip":
            check(f"export {fmt}/{comp}: gzip magic", raw[:2] == b"\x1f\x8b")
            raw = gzip.decompress(raw)
        text = raw.decode()
        check(f"export {fmt}/{comp}: sample count >= 3", meta["samples"] >= 3, str(meta))
        if fmt == "jsonl":
            rows = [json.loads(line) for line in text.splitlines() if line.strip()]
            check("export jsonl: every line is a snapshot", len(rows) == meta["samples"] and "cpu" in rows[0])
        elif fmt == "json":
            doc = json.loads(text)
            check("export json: envelope + samples", doc["count"] == meta["samples"] and len(doc["samples"]) == doc["count"])
        elif fmt == "toml":
            check("export toml: [[samples]] tables", text.count("[[samples]]") == meta["samples"])
        else:
            lines = text.strip().splitlines()
            check("export csv: header + rows", lines[0].startswith("captured_at_ms,hostname,cpu_percent") and len(lines) == meta["samples"] + 1)

stdout_latest = run("export", "--latest", "--format", "json", "--out", "-", "--sqlite", db_url).stdout
check("export --latest to stdout is valid JSON", json.loads(stdout_latest)["count"] == 1)

# --- 2. local destination --------------------------------------------------
local_dir = work / "local-exports"
cfg("export.destination", "local")
cfg("export.localDir", str(local_dir))
cfg("export.format", "jsonl")
cfg("export.compression", "gzip")
res = push()
check("local push: ok + file exists", res["status"] == "ok" and Path(res["location"]).exists() and res["location"].endswith(".jsonl.gz"), str(res))

# --- 3. S3-compatible destination (SigV4) ---------------------------------
Recorder.received.clear()
cfg("export.destination", "s3")
cfg("export.s3Endpoint", f"http://127.0.0.1:{mock_port}")
cfg("export.s3Region", "us-east-1")
cfg("export.s3Bucket", "qa-bucket")
cfg("export.s3PathStyle", "true")
cfg("export.prefix", "qa-prefix")
res = push()
req = Recorder.received[-1] if Recorder.received else {}
auth = req.get("headers", {}).get("authorization", "")
check("s3: push reports ok", res["status"] == "ok" and res["destination"] == "s3", str(res))
check("s3: path-style bucket + prefix key", req.get("path", "").startswith("/qa-bucket/qa-prefix/"), req.get("path", ""))
check("s3: SigV4 Authorization header", auth.startswith("AWS4-HMAC-SHA256 Credential=AKIAQAEXAMPLE/") and "/us-east-1/s3/aws4_request" in auth and "Signature=" in auth, auth[:120])
check("s3: x-amz-content-sha256 matches body", req.get("headers", {}).get("x-amz-content-sha256") == hashlib.sha256(req.get("body", b"")).hexdigest())
check("s3: body is gzip", req.get("body", b"")[:2] == b"\x1f\x8b")
check("s3: secret key never sent in clear", b"qa-secret-never-stored" not in req.get("body", b"") and "qa-secret" not in json.dumps(req.get("headers", {})))

# --- 4. Azure Blob destination --------------------------------------------
Recorder.received.clear()
cfg("export.destination", "azure")
cfg("export.azureAccount", f"http://127.0.0.1:{mock_port}")
cfg("export.azureContainer", "qa-container")
res = push()
req = Recorder.received[-1] if Recorder.received else {}
check("azure: push reports ok", res["status"] == "ok" and res["destination"] == "azure", str(res))
check("azure: container path + SAS query", req.get("path", "").startswith("/qa-container/") and "sig=QASIGNATURE" in req.get("path", ""), req.get("path", ""))
check("azure: x-ms-blob-type BlockBlob", req.get("headers", {}).get("x-ms-blob-type") == "BlockBlob", str(req.get("headers", {})))
check("azure: body is gzip", req.get("body", b"")[:2] == b"\x1f\x8b")

# --- 5. SCP destination ----------------------------------------------------
cfg("export.destination", "scp")
cfg("export.scpTarget", "qa@backup.invalid:/srv/tinytop/")
cfg("export.scpPort", "2222")
cfg("export.scpIdentityFile", "/tmp/qa_key")
scp_env = {"PATH": f"{shim_dir}{os.pathsep}{os.environ['PATH']}"}
res = json.loads(run("export", "--push", "--json", "--sqlite", db_url, env_extra=scp_env).stdout)
argv = scp_log.read_text().splitlines() if scp_log.exists() else []
check("scp: push reports ok", res["status"] == "ok" and res["destination"] == "scp", str(res))
check("scp: batch-mode argv", argv[:5] == ["-B", "-q", "-o", "BatchMode=yes", "-P"] and argv[5] == "2222", str(argv[:8]))
check("scp: identity file + `--` separator", "-i" in argv and "/tmp/qa_key" in argv and "--" in argv, str(argv))
check("scp: remote destination", any(a.startswith("qa@backup.invalid:/srv/tinytop/") for a in argv), str(argv))
bad = run("config", "set", "export.scpTarget", "-oProxyCommand=evil", "--sqlite", db_url, ok=False)
check("scp: option-injection target is refused", bad.returncode != 0)
bad = run("config", "set", "export.s3Endpoint", "https://user:pw@s3.example.com", "--sqlite", db_url, ok=False)
check("s3: credentials-in-URL endpoint is refused", bad.returncode != 0)
bad = run("config", "set", "export.format", "xml", "--sqlite", db_url, ok=False)
check("config: invalid format refused", bad.returncode != 0)

# --- 6. secrets never persisted -------------------------------------------
dump = run("config", "show", "--format", "json", "--sqlite", db_url).stdout + run("config", "export", "--format", "toml", "--sqlite", db_url).stdout
check("secrets: key material absent from config show/export", "qa-secret-never-stored" not in dump and "QASIGNATURE" not in dump and "AKIAQAEXAMPLE" not in dump)
check("secrets: only env var NAMES persisted", "TINYTOP_S3_SECRET_ACCESS_KEY" in dump)
check("secrets: absent from the SQLite file itself", b"qa-secret-never-stored" not in db.read_bytes() and b"QASIGNATURE" not in db.read_bytes())

# --- 7. config show/get/set + TOML ----------------------------------------
toml_cfg = run("config", "show", "--format", "toml", "--sqlite", db_url).stdout
check("config show --format toml", 'mode = "' in toml_cfg and "[export]" in toml_cfg)
cfg("defaultTheme", "thermal")
check("config get after set", run("config", "get", "defaultTheme", "--sqlite", db_url).stdout.strip() == "thermal")

# --- 8. mode switching + true headless ------------------------------------
switched = json.loads(run("mode", "headless", "--no-restart", "--json", "--sqlite", db_url).stdout)
check("mode: full -> headless", switched["mode"] == "headless" and switched["headless"] is True, str(switched))
check("mode: headless disables api/mcp/dashboard", not switched["dashboard"] and not switched["externalApi"] and not switched["mcp"])

hp = free_port()
before = len(run("export", "--format", "jsonl", "--window", "1h", "--out", "-", "--sqlite", db_url).stdout.splitlines())
proc = subprocess.Popen(
    [BIN, "serve", "--host", "127.0.0.1", "--port", str(hp), "--sqlite", db_url, "--poll-ms", "1000"],
    env=BASE_ENV, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
)
time.sleep(6)
with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
    s.settimeout(1)
    listening = s.connect_ex(("127.0.0.1", hp)) == 0
check("headless: zero TCP listener on requested port", not listening)
check("headless: process still running", proc.poll() is None)
status = json.loads(run("status", "--json", "--sqlite", db_url, env_extra={"PORT": str(hp)}).stdout)
check("headless: `status` reports headless mode", status.get("mode") == "headless", str(status.get("mode")))
proc.send_signal(signal.SIGTERM)
try:
    out, err = proc.communicate(timeout=15)
except subprocess.TimeoutExpired:
    proc.kill()
    out, err = proc.communicate()
check("headless: clean SIGTERM exit 0", proc.returncode == 0, f"rc={proc.returncode} {err[-300:]}")
check("headless: banner printed", "running in headless mode" in out, out[-300:])
after = len(run("export", "--format", "jsonl", "--window", "1h", "--out", "-", "--sqlite", db_url).stdout.splitlines())
check("headless: collected new samples into SQLite", after > before, f"{before} -> {after}")

restored = json.loads(run("mode", "full", "--no-restart", "--json", "--sqlite", db_url).stdout)
check("mode: headless -> full restores api/mcp/dashboard", restored["mode"] == "full" and restored["dashboard"] and restored["externalApi"] and restored["mcp"], str(restored))
check("mode: invalid mode refused", run("mode", "bogus", "--no-restart", "--sqlite", db_url, ok=False).returncode != 0)

mock.shutdown()
print(f"\n{passes} passed, {len(failures)} failed")
if failures:
    print("\n".join(f" - {f}" for f in failures))
    sys.exit(1)
