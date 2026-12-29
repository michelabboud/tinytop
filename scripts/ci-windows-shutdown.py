#!/usr/bin/env python3
"""Native Windows Ctrl+C smoke, with an isolated console and disposable database.

From agent/: python ../scripts/ci-windows-shutdown.py target/debug/tinytop.exe
The internal sender runs separately so the CI runner never attaches to, ignores
signals in, or broadcasts to its own console. No TCP listener is created.

Console semantics: https://learn.microsoft.com/windows/console/generateconsolectrlevent
"""

import ctypes
from ctypes import wintypes
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import time

READY_MESSAGE = "TinyTop Rust daemon running in headless mode (no dashboard listener bound)"
STARTUP_TIMEOUT_SECONDS = 30
SENDER_TIMEOUT_SECONDS = 10
SHUTDOWN_TIMEOUT_SECONDS = 20
CLEANUP_TIMEOUT_SECONDS = 5
READINESS_POLL_SECONDS = 0.1
SIGNAL_DISPATCH_SECONDS = 0.2
MAX_OUTPUT_CHUNK = 65536
CTRL_C_EVENT = 0
ALL_ATTACHED_PROCESSES = 0
EXPECTED_CONSOLE_PROCESSES = 2  # The fixture daemon and this dedicated sender.


def send_ctrl_c(daemon_pid: int, runner_pid: int) -> None:
    """Broadcast only after proving the target console is private to our pair."""
    if daemon_pid <= 0 or runner_pid <= 0 or daemon_pid == runner_pid:
        raise RuntimeError("refusing an invalid or runner target PID")
    if os.getppid() != runner_pid or os.getpid() in (daemon_pid, runner_pid):
        raise RuntimeError("sender must be a separate direct child of the runner")

    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.FreeConsole.argtypes = []
    kernel.FreeConsole.restype = wintypes.BOOL
    kernel.AttachConsole.argtypes = [wintypes.DWORD]
    kernel.AttachConsole.restype = wintypes.BOOL
    kernel.SetConsoleCtrlHandler.argtypes = [ctypes.c_void_p, wintypes.BOOL]
    kernel.SetConsoleCtrlHandler.restype = wintypes.BOOL
    kernel.GetConsoleProcessList.argtypes = [
        ctypes.POINTER(wintypes.DWORD), wintypes.DWORD
    ]
    kernel.GetConsoleProcessList.restype = wintypes.DWORD
    kernel.GenerateConsoleCtrlEvent.argtypes = [wintypes.DWORD, wintypes.DWORD]
    kernel.GenerateConsoleCtrlEvent.restype = wintypes.BOOL

    # CREATE_NO_WINDOW normally leaves this helper unattached. Detaching here
    # also ensures AttachConsole cannot accidentally retain an inherited console.
    kernel.FreeConsole()
    if not kernel.AttachConsole(daemon_pid):
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        # AttachConsole resets handlers: install the ignore attribute afterwards,
        # in the sender alone. The already-running daemon keeps its own handler.
        if not kernel.SetConsoleCtrlHandler(None, True):
            raise ctypes.WinError(ctypes.get_last_error())
        members = (wintypes.DWORD * EXPECTED_CONSOLE_PROCESSES)()
        count = kernel.GetConsoleProcessList(members, len(members))
        if count == 0:
            raise ctypes.WinError(ctypes.get_last_error())
        if count != EXPECTED_CONSOLE_PROCESSES:
            raise RuntimeError("refusing Ctrl+C: console process count is not two")
        member_pids = set(members)
        if runner_pid in member_pids or member_pids != {daemon_pid, os.getpid()}:
            raise RuntimeError("refusing Ctrl+C: console membership is not isolated")
        # CTRL_C_EVENT cannot be limited to a process group. Zero broadcasts to
        # the verified private console, never the GitHub runner's console.
        if not kernel.GenerateConsoleCtrlEvent(CTRL_C_EVENT, ALL_ATTACHED_PROCESSES):
            raise ctypes.WinError(ctypes.get_last_error())
        time.sleep(SIGNAL_DISPATCH_SECONDS)
    finally:
        if not kernel.FreeConsole():
            raise ctypes.WinError(ctypes.get_last_error())


def read_readiness(stream, ready: threading.Event) -> None:
    # Drain continuously so stdout cannot block shutdown. Only the readiness
    # boolean is retained; daemon output is neither copied nor persisted.
    while True:
        chunk = stream.readline(MAX_OUTPUT_CHUNK)
        if not chunk:
            return
        if READY_MESSAGE in chunk:
            ready.set()


def isolated_environment(root: Path) -> dict[str, str]:
    root.mkdir(parents=True, exist_ok=True)
    env = {
        key: value for key, value in os.environ.items()
        if key.upper() not in {"HOST", "PORT"}
        and not key.upper().startswith(("TINYTOP_", "HISTORY_"))
    }
    for key in ("HOME", "USERPROFILE", "LOCALAPPDATA", "APPDATA",
                "XDG_DATA_HOME", "XDG_CONFIG_HOME"):
        directory = root / key.lower()
        directory.mkdir()
        env[key] = str(directory)
    return env


def run_smoke(binary: Path) -> None:
    with tempfile.TemporaryDirectory(prefix="tinytop-windows-ctrl-c-") as temporary:
        root = Path(temporary)
        ready = threading.Event()
        daemon = subprocess.Popen(
            [str(binary), "serve", "--headless", "--sqlite", str(root / "history.sqlite")],
            cwd=root,
            env=isolated_environment(root),
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            encoding="utf-8",
            errors="replace",
            creationflags=subprocess.CREATE_NEW_CONSOLE,
            close_fds=True,
        )
        reader = threading.Thread(
            target=read_readiness, args=(daemon.stdout, ready), daemon=True
        )
        reader.start()
        try:
            deadline = time.monotonic() + STARTUP_TIMEOUT_SECONDS
            while not ready.wait(READINESS_POLL_SECONDS):
                if daemon.poll() is not None:
                    raise RuntimeError(f"daemon exited before readiness: code {daemon.returncode}")
                if time.monotonic() >= deadline:
                    raise RuntimeError("daemon did not announce headless readiness before timeout")
            if daemon.poll() is not None:
                raise RuntimeError("daemon exited before Ctrl+C could be tested")
            print("PASS: disposable headless daemon announced readiness", flush=True)
            sender = subprocess.run(
                [sys.executable, str(Path(__file__).resolve()), "--send-ctrl-c",
                 str(daemon.pid), str(os.getpid())],
                cwd=root,
                env=isolated_environment(root / "sender"),
                stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
                encoding="utf-8",
                errors="replace",
                creationflags=subprocess.CREATE_NO_WINDOW,
                timeout=SENDER_TIMEOUT_SECONDS,
                check=False,
            )
            if sender.returncode != 0:
                raise RuntimeError(
                    f"isolated Ctrl+C sender failed: code {sender.returncode}; "
                    f"{sender.stderr.strip()}"
                )
            print("PASS: sender verified the private console and delivered native Ctrl+C", flush=True)
            code = daemon.wait(timeout=SHUTDOWN_TIMEOUT_SECONDS)
            if code != 0:
                raise RuntimeError(f"Ctrl+C did not exit gracefully: code {code}")
            print("PASS: isolated native Ctrl+C produced graceful exit code 0", flush=True)
        finally:
            # This handle belongs to the disposable child from this run. A
            # timeout is always a failure; forced cleanup never establishes pass.
            if daemon.poll() is None:
                daemon.kill()
                daemon.wait(timeout=CLEANUP_TIMEOUT_SECONDS)
            reader.join(timeout=CLEANUP_TIMEOUT_SECONDS)
            if reader.is_alive():
                raise RuntimeError("daemon output reader did not close after exit")
            daemon.stdout.close()
    print("PASS: disposable fixture closed and removed", flush=True)


def main() -> int:
    if os.name != "nt":
        print("FAIL: this smoke requires native Windows", file=sys.stderr)
        return 1
    try:
        if len(sys.argv) == 4 and sys.argv[1] == "--send-ctrl-c":
            send_ctrl_c(int(sys.argv[2]), int(sys.argv[3]))
            return 0
        if len(sys.argv) != 2:
            raise RuntimeError("usage: ci-windows-shutdown.py path/to/tinytop.exe")
        binary = Path(sys.argv[1]).resolve(strict=True)
        if not binary.is_file():
            raise RuntimeError("binary must be a regular file")
        run_smoke(binary)
        return 0
    except (OSError, RuntimeError, ValueError, subprocess.SubprocessError) as error:
        print(f"FAIL: {error}", file=sys.stderr, flush=True)
        return 1


if __name__ == "__main__":
    sys.exit(main())
