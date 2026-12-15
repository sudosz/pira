#!/usr/bin/env python3
"""Offline integration test using only synthetic packages and throwaway keys."""

import hashlib
import json
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest

VERIFY = Path(__file__).resolve().parent.parent / "release" / "verify-linux-deb.py"
VERSION = "0.1.0-alpha.1"
COMMIT = "0" * 39 + "1"
ARTIFACT = f"pira-{VERSION}-linux-amd64.deb"


def run(*args):
    subprocess.run(args, capture_output=True, check=True, timeout=30)


class ReleaseVerification(unittest.TestCase):
    def setUp(self):
        holder = TemporaryDirectory(prefix="pira-release-test-")
        self.addCleanup(holder.cleanup)
        self.root = Path(holder.name)
        self.artifact = self.root / ARTIFACT
        self.manifest = self.root / "manifest.json"
        self.signature = self.root / "manifest.sig"
        self.key, self.public = self.create_key("fixture")
        self.pin = self.sha(self.public)
        self.build_package()
        self.release = {
            "schema": "pira.release.v1",
            "repository": "sudosz/pira",
            "version": VERSION,
            "commit": COMMIT,
            "target": "linux-amd64-deb",
            "artifact": ARTIFACT,
            "sha256": self.sha(self.artifact),
            "size_bytes": self.artifact.stat().st_size,
        }
        self.write_signed()

    @staticmethod
    def sha(path):
        return hashlib.sha256(path.read_bytes()).hexdigest()

    def create_key(self, name):
        key = self.root / f"{name}.pem"
        public = self.root / f"{name}.der"
        run("openssl", "genpkey", "-algorithm", "ED25519", "-out", key)
        run("openssl", "pkey", "-in", key, "-pubout", "-outform", "DER", "-out", public)
        return key, public

    def build_package(self, package="pira", version="0.1.0~alpha.1", architecture="amd64"):
        stage = self.root / "pkg"
        (stage / "DEBIAN").mkdir(parents=True, exist_ok=True)
        (stage / "DEBIAN" / "control").write_text(
            f"Package: {package}\nVersion: {version}\nArchitecture: {architecture}\n"
            "Maintainer: Throwaway test <fixture@example.invalid>\n"
            "Description: Synthetic release verification fixture\n",
            encoding="utf-8",
        )
        run("dpkg-deb", "--root-owner-group", "--build", stage, self.artifact)

    def sign(self, key=None):
        run(
            "openssl", "pkeyutl", "-sign", "-rawin", "-inkey", key or self.key,
            "-in", self.manifest, "-out", self.signature,
        )

    def write_signed(self):
        self.manifest.write_text(json.dumps(self.release), encoding="utf-8")
        self.sign()

    def verify(self, message=None, **override):
        fields = {
            "manifest": self.manifest, "signature": self.signature, "artifact": self.artifact,
            "trusted-key": self.public, "trusted-key-sha256": self.pin,
            "version": VERSION, "commit": COMMIT,
        }
        fields.update(override)
        args = [sys.executable, VERIFY]
        for name, value in fields.items():
            args.extend((f"--{name}", value))
        result = subprocess.run(args, capture_output=True, text=True, timeout=30)
        if message:
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(message, result.stderr)
            self.assertEqual(result.stdout, "")
        else:
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn("Nothing installed.", result.stdout)

    def test_signed_candidate_verifies(self):
        self.verify()

    def test_unsigned_or_changed_manifest_is_rejected(self):
        original = self.signature.read_bytes()
        self.signature.unlink()
        self.verify("Release verification failed")
        self.signature.write_bytes(original)
        self.manifest.write_bytes(self.manifest.read_bytes() + b"\n")
        self.verify("signature verification failed")

    def test_wrong_key_or_wrong_pin_is_rejected(self):
        other_key, other_public = self.create_key("other")
        self.sign(other_key)
        self.verify("trusted key fingerprint differs", **{"trusted-key": other_public})
        self.verify("signature verification failed")

    def test_wrong_version_or_commit_is_rejected(self):
        self.verify("manifest version differs", version="0.1.0-alpha.2")
        self.verify("manifest commit differs", commit="f" * 40)

    def test_signed_wrong_repository_target_or_name_is_rejected(self):
        for field, value in (
            ("repository", "elsewhere/pira"), ("target", "macos-arm64-app"),
            ("artifact", "../" + ARTIFACT),
        ):
            with self.subTest(field=field):
                original = self.release[field]
                self.release[field] = value
                self.write_signed()
                self.verify(f"manifest {field} differs")
                self.release[field] = original

    def test_bad_digest_or_size_is_rejected(self):
        original = self.artifact.read_bytes()
        self.artifact.write_bytes(original[:-1] + bytes([original[-1] ^ 1]))
        self.verify("artifact digest differs")
        self.artifact.write_bytes(original + b"x")
        self.verify("artifact size differs")

    def test_signed_duplicate_fields_are_rejected(self):
        raw = self.manifest.read_bytes().replace(b"{", b'{"version":"0.1.0-alpha.1",', 1)
        self.manifest.write_bytes(raw)
        self.sign()
        self.verify("duplicate key in release manifest")

    def test_signed_wrong_native_metadata_is_rejected(self):
        for metadata in ({"version": "0.1.0~alpha.2"}, {"architecture": "arm64"}, {"package": "wrong"}):
            with self.subTest(**metadata):
                self.build_package(**metadata)
                self.release["sha256"] = self.sha(self.artifact)
                self.release["size_bytes"] = self.artifact.stat().st_size
                self.write_signed()
                self.verify("Debian package name, version, or architecture differs")

    def test_wrong_filename_and_symlink_are_rejected(self):
        wrong = self.root / "wrong.deb"
        self.artifact.rename(wrong)
        self.verify("artifact filename differs", artifact=wrong)
        self.artifact.symlink_to(wrong)
        self.verify("Release verification failed")


if __name__ == "__main__":
    unittest.main(verbosity=2)
