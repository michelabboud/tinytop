"""Exercise the proof gate with disposable bytes. No commands or network access."""
from argparse import Namespace
import hashlib
import os
from pathlib import Path
import platform
import runpy
import subprocess
import tempfile
import unittest
from unittest.mock import patch

gate = runpy.run_path(str(Path(__file__).with_name("qualify-update-proof.py")))


class ProofTest(unittest.TestCase):
    def setUp(self):
        root = tempfile.TemporaryDirectory()
        self.addCleanup(root.cleanup)
        binary = Path(root.name) / ("tinytop-linux-" + platform.machine())
        binary.write_bytes(b"fixture")
        self.offer = Namespace(binary=binary, size=7, digest=hashlib.sha256(b"fixture").hexdigest(),
                               version="0.35.0", installed="0.34.0", floor="0.34.0", commit="a" * 40)

    @patch("subprocess.run")
    def test_bad_offers_never_reach_verification(self, run):
        for key, bad in (("version", "0.34.0"), ("version", "0.35.0-beta"),
                         ("floor", "0.35.0"), ("commit", "v0.35.0"), ("size", 8),
                         ("size", 6), ("digest", "0" * 64), ("binary", Path("other"))):
            with self.subTest(key=key, bad=bad), self.assertRaises(ValueError):
                gate["qualify"](Namespace(**{**vars(self.offer), key: bad}))
        path = self.offer.binary
        path.rename(path.with_suffix(".source"))
        path.symlink_to(path.with_suffix(".source"))
        with self.assertRaises(OSError):
            gate["qualify"](self.offer)
        run.assert_not_called()

    @patch("subprocess.run")
    def test_failed_original_never_qualifies(self, run):
        run.side_effect = subprocess.CalledProcessError(1, "gh")
        with self.assertRaises(subprocess.CalledProcessError):
            gate["qualify"](self.offer)
        run.assert_called_once()

    @patch("subprocess.run")
    def test_changed_file_requires_an_explicit_rejection_for_its_digest(self, run):
        changed = hashlib.sha256(b"gixture").hexdigest()
        expected = f"✗ No attestations found for subject sha256:{changed}"
        for diagnostic in ("network error", expected[:-1], "", None):
            run.side_effect = [None, subprocess.CalledProcessError(1, "gh", stderr=diagnostic)]
            with self.assertRaises(SystemExit) as exit_status:
                gate["qualify"](self.offer)
            self.assertEqual(exit_status.exception.code, 2)
        run.side_effect = [None, subprocess.CalledProcessError(1, "gh", stderr=expected)]
        gate["qualify"](self.offer)

    def test_policy_on_both_controls(self):
        observed = []

        def capture(command, **kwargs):
            self.assertTrue(kwargs["check"])
            path = Path(command[3])
            self.assertFalse(os.access(path, os.X_OK))
            self.assertEqual(path.parent.stat().st_mode & 0o077, 0)
            observed.append(path.read_bytes())
            for flag, expected in [
                ("--repo", "michelabboud/tinytop"),
                ("--source-ref", "refs/tags/v0.35.0"),
                ("--source-digest", self.offer.commit),
                ("--signer-workflow", "michelabboud/tinytop/.github/workflows/build-binaries.yml"),
            ]:
                self.assertEqual(command[command.index(flag) + 1], expected)
            self.assertIn("--deny-self-hosted-runners", command)

        with patch("subprocess.run", side_effect=capture), self.assertRaisesRegex(
            RuntimeError, "unexpected proof"
        ):
            gate["qualify"](self.offer)
        self.assertEqual(observed, [b"fixture", b"gixture"])
        self.assertEqual(self.offer.binary.read_bytes(), b"fixture")


if __name__ == "__main__":
    unittest.main()
