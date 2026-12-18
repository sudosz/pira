#!/usr/bin/env python3
import io
import subprocess
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).with_name("verify-public-docs.py").resolve()


def run(*args, cwd=None, data=None):
    return subprocess.run(args, cwd=cwd, input=data, capture_output=True, check=False)


def tar(*names):
    output = io.BytesIO()
    with tarfile.open(fileobj=output, mode="w") as package:
        for name in names:
            package.addfile(tarfile.TarInfo(name))
    return output.getvalue()


class PublicDocs(unittest.TestCase):
    def test_archive(self):
        self.assertEqual(run(sys.executable, SCRIPT, "archive",
                             data=tar("pira-source/vendor/x/KNOWLEDGE_BASE.md")).returncode, 0)
        for unsafe in ("pira-source/knOWLEDGE_BASE.md", "pira-source/docs/STATUS.MD",
                       "pira-source/x/../docs/STATUS.md", "another-root/README.md"):
            self.assertNotEqual(run(sys.executable, SCRIPT, "archive", data=tar(unsafe)).returncode, 0)

    def test_concatenated_archive(self):
        self.assertNotEqual(run(sys.executable, SCRIPT, "archive",
                                data=tar("pira-source/README.md")
                                + tar("pira-source/docs/STATUS.md")).returncode, 0)

    def test_refuse_historical_disclosure(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)

            def git(*cmd):
                p = run("git", *cmd, cwd=root)
                self.assertEqual(p.returncode, 0, p.stderr)
                return p.stdout.decode().strip()

            git("init", "-q")
            git("config", "user.email", "test@example.invalid")
            git("config", "user.name", "Synthetic")
            git("commit", "-qm", "base", "--allow-empty")
            base = git("rev-parse", "HEAD")
            private = root / "Knowledge_Base.md"
            private.write_text("fake", encoding="utf-8")
            git("add", private.name)
            self.assertNotEqual(run(sys.executable, SCRIPT, "index", cwd=root).returncode, 0)
            git("commit", "-qm", "bad")
            self.assertNotEqual(run(sys.executable, SCRIPT, "tree", "HEAD", cwd=root).returncode, 0)
            git("rm", "-q", private.name)
            git("commit", "-qm", "remove")
            self.assertEqual(run(sys.executable, SCRIPT, "tree", "HEAD", cwd=root).returncode, 0)
            self.assertNotEqual(run(sys.executable, SCRIPT, "range", base, git("rev-parse", "HEAD"),
                                    cwd=root).returncode, 0)


if __name__ == "__main__":
    unittest.main()
