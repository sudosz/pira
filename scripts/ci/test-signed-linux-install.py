"""Fail-closed installer policy tests; no APT changes or network."""
import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts/release"))
spec = importlib.util.spec_from_file_location("installer", ROOT / "scripts/release/install-linux-deb.py")
installer = importlib.util.module_from_spec(spec)
spec.loader.exec_module(installer)
VERSION = "0.1.0-alpha.4"
COMMIT = "d330c13828fecb23badfb53c9edabbecf35c2b2b"


class InstallerTests(unittest.TestCase):
    def test_only_https_expected_hosts(self):
        for url in ("http://github.com/a", "https://github.com.evil.example/a", "https://evil@example.com/a", "https://github.com:10443/a"):
            with self.assertRaises(ValueError):
                installer.check_url(url)
        installer.check_url("https://release-assets.githubusercontent.com/a")

    def test_release_must_be_immutable_exact(self):
        m = {"tag_name": f"v{VERSION}", "draft": False, "immutable": True,
             "prerelease": True, "target_commitish": COMMIT, "assets": []}
        self.assertEqual(installer.release_metadata(json.dumps(m), VERSION, COMMIT), {})
        for key, value in (("immutable", False), ("draft", True), ("target_commitish", "0" * 40), ("prerelease", False)):
            with self.assertRaises(ValueError):
                installer.release_metadata(json.dumps({**m, key: value}), VERSION, COMMIT)
        with self.assertRaises(ValueError):
            installer.release_metadata(json.dumps({**m, "assets": [{"name": "same"}, {"name": "same"}]}), VERSION, COMMIT)

    def test_local_file_bounds_no_symlink(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d); src = p / "real"; src.write_bytes(b"abc"); link = p / "link"; link.symlink_to(src)
            with self.assertRaises(OSError): installer.copy_local(link, p / "out", 10)
            with self.assertRaises(ValueError): installer.copy_local(src, p / "too-small", 2)

    def test_no_implicit_admin_or_downgrade(self):
        with patch.object(installer.os, "geteuid", return_value=1000):
            with self.assertRaises(ValueError): installer.install(Path('/unused'), Path('/unused'), VERSION)
        with patch.object(installer.os, "geteuid", return_value=0), patch.object(installer, "installed_version", return_value="0.1.0~alpha.5"), patch.object(installer.subprocess, "run", return_value=subprocess.CompletedProcess([], 1)) as cmd:
            with self.assertRaises(ValueError): installer.install(Path('/unused'), Path('/unused'), VERSION)
            self.assertEqual(cmd.call_count, 1)
            self.assertEqual(cmd.call_args.args[0], ["dpkg", "--compare-versions", "0.1.0~alpha.5", "lt", "0.1.0~alpha.4"])

    def test_already_installed_no_change(self):
        with patch.object(installer.os, "geteuid", return_value=0), patch.object(installer, "installed_version", return_value="0.1.0~alpha.4"), patch.object(installer.subprocess, "run") as cmd:
            installer.install(Path('/unused'), Path('/unused'), VERSION)
            cmd.assert_not_called()

    def test_alpha_requires_opt_in(self):
        with patch.object(sys, "argv", ["install-linux-deb.py", "--version", VERSION, "--commit", COMMIT]), patch.object(installer, "review") as review:
            self.assertEqual(installer.main(), 1)
            review.assert_not_called()


if __name__ == "__main__":
    unittest.main()
