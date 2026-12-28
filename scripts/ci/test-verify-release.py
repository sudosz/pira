#!/usr/bin/env python3
"""Offline integration test using only synthetic packages and throwaway keys."""

import hashlib
import json
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest

RELEASE = Path(__file__).resolve().parent.parent / "release"
VERIFY = RELEASE / "verify-linux-deb.py"
PREPARE = RELEASE / "prepare-linux-deb.py"
VERSION = "0.1.0-alpha.1"
COMMIT = "0" * 39 + "1"
ARTIFACT = f"pira-{VERSION}-linux-amd64.deb"
# Model the distributable file list explicitly, independent of the verifier.
EXECUTABLES = ("usr/bin/pira", "usr/bin/pira-desktop")
NONEXECUTABLES = (
    "usr/share/applications/io.github.sudosz.pira.desktop",
    "usr/share/icons/hicolor/scalable/apps/io.github.sudosz.pira.svg",
    *(
        f"usr/share/doc/pira/{name}" for name in (
            "README.md", "CHANGELOG.md", "LICENSE", "LICENSE-APACHE", "MIT-legacy.txt",
            "licensing.md", "Inter-OFL.txt", "Vazirmatn-OFL.txt", "JetBrainsMono-OFL.txt",
        )
    ),
)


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
        for name in EXECUTABLES + NONEXECUTABLES:
            path = self.root / "pkg" / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(b"synthetic file; must not run\n")
            path.chmod(0o755 if name in EXECUTABLES else 0o644)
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
        (stage / "DEBIAN" / "control").chmod(0o644)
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

    def handoff(self, **fields):
        lock = self.root / "Cargo.lock"
        lock.write_bytes((RELEASE.parents[1] / "Cargo.lock").read_bytes())
        info = self.root / "BUILD-INFO.txt"
        claims = {
            "commit": COMMIT, "architecture": "amd64", "profile": "release",
            "rust": "rustc 1.100.1 (fixture)",
            "cargo_lock_sha256": self.sha(lock),
        }
        claims.update(fields)
        info.write_text("".join(f"{key}={value}\n" for key, value in claims.items() if value is not None))
        sums = self.root / "SHA256SUMS"
        sums.write_text(
            f"{self.sha(self.artifact)}  {ARTIFACT}\n"
            f"{'a' * 64}  {ARTIFACT.removesuffix('.deb')}.tar.gz\n"
            f"{self.sha(info)}  {info.name}\n"
            f"{'b' * 64}  Pira-Source.tar.zst\n",
            encoding="ascii",
        )
        return {
            "artifact": self.artifact, "build-info": info, "cargo-lock": lock,
            "checksums": sums, "checksums-sha256": self.sha(sums), "version": VERSION,
            "commit": COMMIT,
        }

    def prepare(self, fields, message=None):
        args = [sys.executable, PREPARE]
        for name, value in fields.items():
            args.extend((f"--{name}", value))
        result = subprocess.run(args, capture_output=True, timeout=30)
        if message:
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(message, result.stderr.decode())
            self.assertEqual(result.stdout, b"")
        else:
            self.assertEqual(result.returncode, 0, result.stderr.decode())
        return result.stdout

    def test_prepared_bytes_are_deterministic_and_accepted_only_after_signing(self):
        fields = self.handoff()
        prepared = self.prepare(fields)
        self.assertEqual(prepared, self.prepare(fields))
        self.assertEqual(json.loads(prepared), self.release)
        self.assertTrue(prepared.endswith(b"\n"))
        self.manifest.write_bytes(prepared)
        self.signature.unlink()
        self.verify("Release verification failed")
        self.sign()
        self.verify()

    def test_prepare_rejects_wrong_pin_and_unlinked_files(self):
        fields = self.handoff()
        self.prepare({**fields, "checksums-sha256": "f" * 64}, "inventory fingerprint differs")
        lock = fields["cargo-lock"]
        lock.write_bytes(lock.read_bytes() + b"\n")
        self.prepare(fields, "Cargo.lock digest differs")
        fields = self.handoff()
        info = fields["build-info"]
        info.write_bytes(info.read_bytes() + b"\n")
        self.prepare(fields, "BUILD-INFO.txt digest differs")
        fields = self.handoff()
        original = self.artifact.read_bytes()
        self.artifact.write_bytes(original[:-1] + bytes([original[-1] ^ 1]))
        self.prepare(fields, "artifact digest differs")

    def test_prepare_rejects_unmatched_build_claims_even_if_inventory_pin_is_valid(self):
        for claims, message in (
            ({"profile": "debug"}, "release-profile"),
            ({"architecture": "arm64"}, "architecture differs"),
            ({"commit": "f" * 40}, "commit differs"),
            ({"cargo_lock_sha256": None}, "lacks required release provenance fields"),
        ):
            with self.subTest(**claims):
                self.prepare(self.handoff(**claims), message)

    def test_prepare_rejects_wrong_native_metadata_in_pinned_inventory(self):
        self.build_package(architecture="arm64")
        self.prepare(self.handoff(), "Debian package name, version, or architecture differs")

    def test_prepare_never_follows_inventory_paths(self):
        fields = self.handoff()
        sums = fields["checksums"]
        sums.write_text(sums.read_text().replace(ARTIFACT, "../" + ARTIFACT))
        fields["checksums-sha256"] = self.sha(sums)
        self.prepare(fields, "invalid SHA256SUMS entry")

    def test_signed_candidate_verifies(self):
        self.verify()

    def test_signed_package_with_maintainer_hook_is_rejected_before_install(self):
        hook = self.root / "pkg" / "DEBIAN" / "postinst"
        hook.write_text("#!/bin/sh\nexit 0\n", encoding="ascii")
        hook.chmod(0o755)
        self.build_package()
        self.release["sha256"] = self.sha(self.artifact)
        self.release["size_bytes"] = self.artifact.stat().st_size
        self.write_signed()
        self.verify("unexpected Debian control member")
        self.prepare(self.handoff(), "unexpected Debian control member")

    def test_both_entry_points_refuse_incomplete_and_wrong_mode_payloads(self):
        path = self.root / "pkg" / "usr/bin/pira"
        path.chmod(0o644)
        self.assert_signed_payload_refused("unexpected Debian payload file")
        path.unlink()
        self.assert_signed_payload_refused("Debian payload is missing required files")

    def test_both_entry_points_refuse_extra_payload_files(self):
        extra = self.root / "pkg" / "usr/share/doc/pira/UNEXPECTED"
        extra.write_bytes(b"benign fixture")
        extra.chmod(0o644)
        self.assert_signed_payload_refused("unexpected Debian payload file")

    def assert_signed_payload_refused(self, message):
        self.build_package()
        self.release["sha256"] = self.sha(self.artifact)
        self.release["size_bytes"] = self.artifact.stat().st_size
        self.write_signed()
        self.verify(message)
        self.prepare(self.handoff(), message)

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
