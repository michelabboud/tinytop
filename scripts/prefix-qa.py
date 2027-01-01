"""Exercise both path-preserving proxies with disposable data and browser profiles."""
import argparse
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import time
import urllib.request
from contextlib import contextmanager


def port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


@contextmanager
def running(command, url, folder, env):
    child = subprocess.Popen(command, cwd=folder, env=env, stdout=subprocess.DEVNULL)
    try:
        for _ in range(100):
            if child.poll() is not None:
                raise RuntimeError(f"{command[0]} exited with {child.returncode}")
            try:
                with urllib.request.urlopen(url, timeout=1) as response:
                    if response.status == 200:
                        break
            except OSError:
                time.sleep(0.1)
        else:
            raise RuntimeError(f"no response from {url}")
        yield
    finally:
        if child.poll() is None:
            child.terminate()
        child.wait(timeout=20)


def main():
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("binary", type=Path)
    args.add_argument("--nginx", default="nginx")
    args.add_argument("--caddy", default="caddy")
    opts = args.parse_args()
    binary = str(opts.binary.resolve())
    with tempfile.TemporaryDirectory(prefix="tinytop-proxy-") as folder:
        root = Path(folder)
        env = {**os.environ, **dict.fromkeys(
            ["HOME", "XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_DATA_HOME"], folder)}
        daemon = port()
        db = str(root / "qa.sqlite")
        command = [binary, "serve", "--host", "127.0.0.1", "--port", str(daemon),
                   "--base-path", "/tools/mon", "--sqlite", db]
        for proxy in ("nginx", "caddy"):
            with running(command, f"http://127.0.0.1:{daemon}/health", folder, env):
                secret = subprocess.check_output([binary, "token", "--sqlite", db],
                                                 env=env, cwd=folder)
                public = port()
                url = f"http://127.0.0.1:{public}/tools/mon"
                if proxy == "nginx":
                    config = root / "nginx.conf"
                    locations = " ".join(
                        f"location {match} {{ proxy_set_header Host $http_host; "
                        f"proxy_pass http://127.0.0.1:{daemon}; }}"
                        for match in ("= /tools/mon", "^~ /tools/mon/"))
                    config.write_text(
                        "daemon off; worker_processes 1; error_log stderr; pid nginx.pid; "
                        "events {} http { access_log off; client_body_temp_path body; "
                        "proxy_temp_path proxy; fastcgi_temp_path fcgi; uwsgi_temp_path uwsgi; "
                        f"scgi_temp_path scgi; server {{ listen 127.0.0.1:{public}; "
                        f"{locations} }} }}")
                    launch = [opts.nginx, "-p", folder, "-c", str(config)]
                else:
                    config = root / "Caddyfile"
                    config.write_text(
                        "{\n admin off\n auto_https off\n}\n"
                        f"http://127.0.0.1:{public} {{\n bind 127.0.0.1\n"
                        " @monitor path /tools/mon /tools/mon/*\n"
                        f" reverse_proxy @monitor 127.0.0.1:{daemon}\n}}\n")
                    launch = [opts.caddy, "run", "--config", str(config)]
                with running(launch, url + "/health", folder, env):
                    subprocess.run(["node", str(Path(__file__).with_suffix(".cjs").resolve()), url],
                                   cwd=folder, env=env, input=secret, check=True, timeout=60)
                    print(proxy, "dashboard, embed and authorized settings save passed")


if __name__ == "__main__":
    main()
