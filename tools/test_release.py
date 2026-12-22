import hashlib
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from release import assemble, release_tag


class ReleaseTest(unittest.TestCase):
    def setUp(self):
        work = TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.root = Path(work.name)
        for system, suffixes in [
            ("windows", ["-x86_64-setup.exe", "-x86_64.zip"]),
            ("linux-x86_64", [".tar.gz"]), ("macos-aarch64", [".tar.gz"])
        ]:
            rows = []
            for suffix in suffixes:
                name = f"kiln-1.2.3-{system}{suffix}"
                data = name.encode()
                (self.root / name).write_bytes(data)
                rows.append(f"{hashlib.sha256(data).hexdigest()}  {name}")
            (self.root / f"SHA256SUMS-{system}.txt").write_text("\n".join(rows))

    def build(self):
        assemble(self.root, "1.2.3", "https://example.org/releases/download/v1.2.3")

    def test_feed(self):
        self.build()
        feed = json.loads((self.root / "latest.json").read_text())
        self.assertEqual(set(feed["files"]), {"windows-x86_64", "linux-x86_64", "macos-aarch64"})
        self.assertTrue(feed["files"]["windows-x86_64"]["url"].endswith("-setup.exe"))
        self.assertEqual(len((self.root / "SHA256SUMS").read_text().splitlines()), 8)

    def test_binary_marker(self):
        p = self.root / "SHA256SUMS-linux-x86_64.txt"
        p.write_text(p.read_text().replace("  ", " *"))
        self.build()

    def test_changed_package(self):
        (self.root / "kiln-1.2.3-windows-x86_64.zip").write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "Checksum"):
            self.build()

    def test_extra_asset(self):
        (self.root / "local.log").touch()
        with self.assertRaisesRegex(ValueError, "Unexpected"):
            self.build()

    def test_missing_package(self):
        (self.root / "kiln-1.2.3-linux-x86_64.tar.gz").unlink()
        with self.assertRaisesRegex(ValueError, "Missing"):
            self.build()

    def test_release_tag(self):
        self.assertEqual(release_tag("v1.2.3", "1.2.3"), "v1.2.3")
        # A branch or manual run rehearses under the workspace version.
        self.assertEqual(release_tag("main", "1.2.3"), "v1.2.3")
        self.assertEqual(release_tag("", "1.2.3"), "v1.2.3")
        # A tag that disagrees with Cargo.toml must not publish.
        with self.assertRaisesRegex(ValueError, "Expected tag"):
            release_tag("v1.2.4", "1.2.3")
        with self.assertRaisesRegex(ValueError, "plain version"):
            release_tag("v1.2.3", "1.2.3+build")


class DocumentationTest(unittest.TestCase):
    def test_only_public_guides_are_shipped(self):
        from package_docs import GUIDES, stage
        with TemporaryDirectory() as work:
            root = Path(work)
            stage(root)
            self.assertIn("WORKBENCH.md", GUIDES)
            files = {f.name for f in root.rglob("*") if f.is_file()}
            self.assertFalse({"AGENT-HANDOFF.md", "IMPLEMENTATION-LOG.md", "HANDOFF.md"} & files)
            with self.assertRaises(FileExistsError):
                stage(root)
