"""Verify a local release candidate and a negative control. Never install or execute it."""
import argparse
import hashlib
import os
from pathlib import Path
import platform
import re
import stat
import subprocess
import sys
import tempfile


REPO = "michelabboud/tinytop"
WORKFLOW = f"{REPO}/.github/workflows/build-binaries.yml"
MAX_BYTES = 256 * 1024 * 1024


def stable(value):
    if not re.fullmatch(r"(?:0|[1-9][0-9]{0,18})(?:\.(?:0|[1-9][0-9]{0,18})){2}", value):
        raise ValueError("expected a stable version in X.Y.Z form")
    return tuple(map(int, value.split(".")))


def check_offer(args):
    arch = platform.machine()
    if platform.system() != "Linux" or arch not in ("x86_64", "aarch64"):
        raise ValueError("qualification requires a supported native Linux host")
    if args.binary.name != f"tinytop-linux-{arch}":
        raise ValueError("unexpected native asset name")
    if stable(args.version) <= max(stable(args.installed), stable(args.floor)):
        raise ValueError("refusing a replay or downgrade")
    if not re.fullmatch("[0-9a-f]{40}", args.commit):
        raise ValueError("expected a full source commit")
    if not re.fullmatch("[0-9a-f]{64}", args.digest):
        raise ValueError("expected SHA-256 in lowercase hex")
    if not 0 < args.size <= MAX_BYTES:
        raise ValueError("invalid asset size")


def stage(args, directory):
    path = directory / args.binary.name
    digest = hashlib.sha256()
    with os.fdopen(os.open(args.binary, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as src:
        info = os.fstat(src.fileno())
        if not stat.S_ISREG(info.st_mode) or info.st_size != args.size:
            raise ValueError("expected a regular file of the confirmed size")
        with path.open("xb") as dst:
            remaining = args.size
            while remaining:
                block = src.read(min(remaining, 1024 * 1024))
                if not block:
                    raise ValueError("short file")
                remaining -= len(block)
                digest.update(block)
                dst.write(block)
            if src.read(1) or digest.hexdigest() != args.digest:
                raise ValueError("candidate changed or digest mismatch")
            dst.flush()
            os.fsync(dst.fileno())
    return path


def verify(path, args):
    subprocess.run([
        "gh", "attestation", "verify", str(path), "--repo", REPO,
        "--signer-workflow", WORKFLOW, "--source-ref", f"refs/tags/v{args.version}",
        "--source-digest", args.commit, "--deny-self-hosted-runners",
        "--predicate-type", "https://slsa.dev/provenance/v1",
    ], check=True, timeout=90, stderr=subprocess.PIPE, text=True,
       env={**os.environ, "NO_COLOR": "1"})


def qualify(args):
    check_offer(args)
    with tempfile.TemporaryDirectory(prefix="tinytop-proof-") as directory:
        path = stage(args, Path(directory))
        try:
            verify(path, args)
        except subprocess.CalledProcessError as error:
            print(error.stderr, file=sys.stderr)
            raise
        # Keep the name, length and policy constant. Compare against the same
        # independently supplied digest before considering any execution.
        with path.open("r+b") as dst:
            first = dst.read(1)
            dst.seek(0)
            dst.write(bytes([first[0] ^ 1]))
        with path.open("rb") as control:
            changed = hashlib.file_digest(control, "sha256").hexdigest()
            if changed == args.digest:
                raise RuntimeError("negative control did not change the digest")
        try:
            verify(path, args)
        except subprocess.CalledProcessError as error:
            # Only the CLI's explicit no-attestation response for these bytes
            # qualifies. Unknown diagnostics and connection errors fail closed.
            expected = f"✗ No attestations found for subject sha256:{changed}"
            if error.returncode != 1 or expected not in (error.stderr or "").splitlines():
                print(error.stderr, file=sys.stderr)
                raise SystemExit(2) from error
            print("Original proof verified. No attestation for the altered digest.")
        else:
            raise RuntimeError("unexpected proof for the changed file")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    for name in ("version", "installed", "floor", "commit", "digest"):
        parser.add_argument("--" + name, required=True)
    parser.add_argument("--size", required=True, type=int)
    qualify(parser.parse_args())
