#!/usr/bin/env python3
"""Synthetic, cross-host checks of the real macOS offline review CLI."""
import hashlib
import io
import json
import os
from pathlib import Path
import plistlib
import re
import runpy
import struct
import subprocess
import sys
import tarfile
import tempfile
import unittest
from unittest.mock import patch

SCRIPT = Path(__file__).with_name("macos-portable.py")
API = runpy.run_path(str(SCRIPT))
GIT = API["git"]
COMMIT = GIT("rev-parse", "HEAD").decode().strip()
VERSION = re.search(rb'^version = "([\d.]+-alpha\.\d+)"$', GIT("show", f"{COMMIT}:Cargo.toml"), re.M)[1].decode()
INFO, SOURCE = API["INFO"], API["SOURCE"]
SOURCE_PREFIX = "pira-source/"
ARCH = "x86_64"
BUNDLE = f"Pira-macOS-{ARCH}-debug.tar.gz"


def add(archive, name, data, mode=0o644):
    item = tarfile.TarInfo(name)
    item.mode, item.size = mode, len(data)
    archive.addfile(item, io.BytesIO(data))


def mach_o(arch):
    return struct.pack("<8I", 0xFEEDFACF, API["ARCHES"][arch], 0, 2, 0, 0, 0, 0)


def source_archive(destination, *, altered=False, missing=False, duplicate=False):
    tracked = GIT("-c", "core.autocrlf=false", "-c", "core.eol=lf", "-c", "tar.umask=0022",
                  "archive", "--format=tar", f"--prefix={SOURCE_PREFIX}", COMMIT)
    with tarfile.open(fileobj=io.BytesIO(tracked), mode="r:") as tree:
        with tarfile.open(destination, mode="w:gz") as output:
            for item in tree:
                if item.name == f"{SOURCE_PREFIX}README.md":
                    if missing:
                        continue
                    if altered:
                        add(output, item.name, b"Other content")
                        continue
                if item.isfile():
                    with tree.extractfile(item) as stream:
                        output.addfile(item, stream)
                else:
                    output.addfile(item)
            add(output, f"{SOURCE_PREFIX}.cargo/config.toml", b'[source.vendored]\ndirectory = "vendor"\n')
            add(output, f"{SOURCE_PREFIX}vendor/synthetic-1.0.0/Cargo.toml", b'[package]\nname = "synthetic"\n')
            if duplicate:
                add(output, f"{SOURCE_PREFIX}README.md", b"Duplicate")


class Review(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(prefix="pira-macos-review-test-")
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.candidate = self.root / "candidate"
        self.candidate.mkdir()

    def fixture(self, *, arch=ARCH, actual_arch=None, source_kwargs=None,
                replace_metadata=False, unexpected_item=False, duplicate_key=False, profile="debug"):
        bundle = f"Pira-macOS-{arch}-{profile}.tar.gz"
        info = json.dumps({
            "commit": COMMIT, "arch": arch, "profile": profile, "version": VERSION,
            "source": SOURCE, "distribution_signed": False, "rust": "fixture",
        }).encode()
        if duplicate_key:
            info = b'{"distribution_signed": true, ' + info[1:]
        (self.candidate / INFO).write_bytes(info)
        source_archive(self.candidate / SOURCE, **(source_kwargs or {}))
        with tarfile.open(self.candidate / bundle, "w:gz") as archive:
            for name in API["EXECUTABLES"]:
                add(archive, name, mach_o(actual_arch or arch), 0o755)
            add(archive, API["PLIST"], plistlib.dumps(API["plist"](VERSION)))
            add(archive, INFO, b"{}" if replace_metadata else info)
            for name, original in API["NOTICES"].items():
                add(archive, name, GIT("show", f"{COMMIT}:{original}"))
            if unexpected_item:
                add(archive, "Pira.app/Contents/MacOS/../unexpected", b"escape")
        (self.candidate / "SHA256SUMS").write_text(API["manifest"](self.candidate, bundle), encoding="ascii")
        return self.pin()

    def pin(self):
        return hashlib.sha256((self.candidate / "SHA256SUMS").read_bytes()).hexdigest()

    def review(self, pin, *, arch=ARCH, error=None, candidate=None, commit=COMMIT, profile="debug"):
        result = subprocess.run(
            [sys.executable, str(SCRIPT), "review", str(candidate or self.candidate),
             commit, arch, "--inventory-sha256", pin, "--profile", profile],
            capture_output=True, encoding="utf-8", timeout=20,
        )
        if error:
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertIn(error, result.stderr)
            self.assertNotIn("review passed", result.stdout)
        else:
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn("No application or installer ran", result.stdout)

    def test_accepted_intel_and_apple_silicon(self):
        for arch in ("x86_64", "arm64"):
            with self.subTest(arch=arch):
                pin = self.fixture(arch=arch)
                self.review(pin, arch=arch)

    def test_optimized_profiles_and_reject_wrong_profile(self):
        for arch in ("x86_64", "arm64"):
            with self.subTest(arch=arch):
                pin = self.fixture(arch=arch, profile="release")
                self.review(pin, arch=arch, profile="release")
                self.review(pin, arch=arch, error="inventory")

    def test_real_pack_entry_point_to_review_with_synthetic_toolchain(self):
        tools = self.root / "tools"
        tools.mkdir()
        binaries = self.root / "synthetic binaries"
        binaries.mkdir()
        for name in ("pira", "pira-desktop"):
            binary = binaries / name
            binary.write_bytes(mach_o(ARCH))
            binary.chmod(0o755)
        (tools / "cargo").write_text(
            "#!/bin/sh\nset -eu\ncase $1 in\n"
            'vendor) mkdir -p vendor/synthetic; echo "[package]" > vendor/synthetic/Cargo.toml; '
            """printf '[source.vendored]\\ndirectory = "vendor"\\n';;\n"""
            "metadata) exit 0;;\n"
            "*) exit 2;;\nesac\n",
            encoding="utf-8",
        )
        (tools / "rustc").write_text("#!/bin/sh\necho synthetic rustc\n", encoding="utf-8")
        for tool in tools.iterdir():
            tool.chmod(0o755)
        destination = self.root / "packed output"
        result = subprocess.run(
            [sys.executable, str(SCRIPT), "pack", str(destination), COMMIT, ARCH,
             "--binaries", str(binaries)],
            env={**os.environ, "PATH": str(tools) + os.pathsep + os.environ["PATH"]},
            capture_output=True, text=True, timeout=30, umask=0o077,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.candidate = destination
        self.review(self.pin())
        compatibility = subprocess.run(
            [sys.executable, str(SCRIPT), "inspect", str(destination), COMMIT, ARCH],
            capture_output=True, text=True, timeout=20,
        )
        self.assertEqual(compatibility.returncode, 0, compatibility.stderr)

    def test_pin_and_exact_commit_required(self):
        pin = self.fixture()
        self.review("0" * 64, error="Inventory does not match approved SHA-256")
        self.review(pin, commit="0" * 40, error="Wrong checkout")

    def test_mismatch_in_pinned_member(self):
        pin = self.fixture()
        with (self.candidate / BUNDLE).open("ab") as stream:
            stream.write(b"new bytes")
        self.review(pin, error="Candidate does not match pinned inventory")

    def test_rejects_noncanonical_inventory_even_if_pinned(self):
        self.fixture()
        sums = self.candidate / "SHA256SUMS"
        sums.write_bytes(sums.read_bytes().replace(BUNDLE.encode(), b"../../outside"))
        self.review(self.pin(), error="Unexpected inventory name, order or format")

    def test_rejects_bundle_and_member_symlinks(self):
        pin = self.fixture()
        link = self.root / "bundle link"
        link.symlink_to(self.candidate, target_is_directory=True)
        self.review(pin, candidate=link, error="without following links")
        source = self.candidate / SOURCE
        original_source = source.rename(self.root / "outside")
        source.symlink_to(original_source)
        self.review(pin, error="without following links")

    def test_refuses_fifo_without_waiting(self):
        pin = self.fixture()
        artifact = self.candidate / BUNDLE
        artifact.unlink()
        os.mkfifo(artifact)
        self.review(pin, error="Expected a regular file")

    def test_refuses_corrupt_gzip_even_if_pinned(self):
        self.fixture()
        artifact = self.candidate / BUNDLE
        data = bytearray(artifact.read_bytes())
        data[-8] ^= 1  # Gzip CRC field; do not alter the Mach-O or plist.
        artifact.write_bytes(data)
        sums = self.candidate / "SHA256SUMS"
        sums.write_text(API["manifest"](self.candidate, BUNDLE), encoding="ascii")
        self.review(self.pin(), error="CRC check failed")

    def test_checks_verified_snapshot_even_if_origin_is_replaced(self):
        pin = self.fixture()
        work = self.root / "review"
        work.mkdir()
        action = API["review"]
        inspect = action.__globals__["inspect"]

        def replaced_after_snapshot(*args, **kwargs):
            original = self.candidate / BUNDLE
            alternate = self.candidate / "replacement"
            alternate.write_bytes(b"changed after digest")
            alternate.replace(original)
            return inspect(*args, **kwargs)

        with patch.dict(action.__globals__, {"inspect": replaced_after_snapshot}):
            action(self.candidate, BUNDLE, COMMIT, ARCH, VERSION, work, pin)
        self.assertFalse((work / "verified").exists(), "Review extracted package contents")
        self.assertEqual((work / "snapshot" / BUNDLE).stat().st_mode & 0o111, 0)

    def test_wrong_architecture_even_if_pinned(self):
        self.review(self.fixture(actual_arch="arm64"), error="Expected a thin x86_64 Mach-O")

    def test_rejects_unexpected_extraction_paths(self):
        self.review(self.fixture(unexpected_item=True), error="Unexpected bundle layout")

    def test_outer_and_inner_metadata_must_match(self):
        self.review(self.fixture(replace_metadata=True), error="Bundle metadata differs")

    def test_duplicate_metadata_key_even_if_pinned(self):
        self.review(self.fixture(duplicate_key=True), error="Duplicate build metadata key")

    def test_changed_tracked_file_even_if_pinned(self):
        self.review(self.fixture(source_kwargs={"altered": True}), error="Wrong corresponding source")

    def test_missing_tracked_file_even_if_pinned(self):
        self.review(self.fixture(source_kwargs={"missing": True}), error="Missing tracked source files")

    def test_duplicate_source_path_even_if_pinned(self):
        self.review(self.fixture(source_kwargs={"duplicate": True}), error="Duplicate source archive entry")


if __name__ == "__main__":
    unittest.main()
