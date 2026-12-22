"""Host filesystem model of the exact board helper. Never opens serial ports."""
import hashlib
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

HELPER = (Path(__file__).resolve().parents[1] / "crates/kiln-build/src/mp_transaction.py").read_text()
DATA = {"lib/nested/motor.py": b"new module", "other.py": b"new", "main.py": b"new main"}
FILES = [(name, hashlib.sha256(data).hexdigest()) for name, data in DATA.items()]
TOKEN = "a" * 64


def run_helper(preparing, token=TOKEN):
    exec(HELPER, dict(files=FILES, token=token, preparing=preparing))


class Transaction(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.addCleanup(os.chdir, Path.cwd())
        os.chdir(tmp.name)
        Path("main.py").write_bytes(b"old main")
        Path("other.py").write_bytes(b"old")
        Path("untouched").write_bytes(b"user data")
        run_helper(True)
        for i, data in enumerate(DATA.values()):
            Path(".kiln-transfer", str(i)).write_bytes(data)

    def check_previous(self):
        self.assertEqual(Path("main.py").read_bytes(), b"old main")
        self.assertEqual(Path("other.py").read_bytes(), b"old")
        self.assertEqual(Path("untouched").read_bytes(), b"user data")
        self.assertFalse(Path("lib/nested/motor.py").exists())

    def test_success(self):
        run_helper(False)
        for name, data in DATA.items():
            self.assertEqual(Path(name).read_bytes(), data)
        self.assertFalse(Path(".kiln-transfer").exists())

    def test_staging_corruption(self):
        Path(".kiln-transfer/1").write_bytes(b"damaged")
        with self.assertRaises(ValueError):
            run_helper(False)
        self.check_previous()

    def test_refuse_other_plan(self):
        with self.assertRaises(ValueError):
            run_helper(True, "b" * 64)
        self.check_previous()

    def test_disconnect_while_rolling_back(self):
        rename = os.rename

        def fault(src, dst):
            if dst == "main.py" and src == ".kiln-transfer/2":
                raise OSError("promotion failed")
            if src == ".kiln-transfer/1.bak":
                raise KeyboardInterrupt()
            return rename(src, dst)

        with patch.object(os, "rename", fault), self.assertRaises(KeyboardInterrupt):
            run_helper(False)
        run_helper(True)
        self.check_previous()

    def test_disconnect_during_cleanup_preserves_completed_release(self):
        with patch.object(os, "remove", side_effect=KeyboardInterrupt), self.assertRaises(KeyboardInterrupt):
            run_helper(False)
        self.assertTrue(Path(".kiln-transfer/done").exists())
        run_helper(True)
        self.assertFalse(Path(".kiln-transfer/done").exists())
        for name, data in DATA.items():
            self.assertEqual(Path(name).read_bytes(), data)

    def test_faults_at_every_promotion_boundary(self):
        rename = os.rename
        for error in (OSError, KeyboardInterrupt):
            for step in range(1, 7):
                count = 0

                def fault(src, dst):
                    nonlocal count
                    count += 1
                    if count == step:
                        raise error()
                    rename(src, dst)

                with patch.object(os, "rename", fault), self.assertRaises(error):
                    run_helper(False)
                if error == KeyboardInterrupt:
                    run_helper(True)
                self.check_previous()


if __name__ == "__main__":
    unittest.main()
