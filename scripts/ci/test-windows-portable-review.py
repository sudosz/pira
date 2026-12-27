#!/usr/bin/env python3
"""Exercise the real offline Windows reviewer with tiny synthetic PE archives."""
import hashlib
import io
import json
import re
from pathlib import Path
import runpy
import struct
import subprocess
import sys
import tarfile
import tempfile
import unittest
import zipfile
from unittest.mock import patch

# Reuse the exact-source fixture generator already exercised for macOS.
from portable_review import git

SCRIPT = Path(__file__).with_name("windows-portable-review.py")
API = runpy.run_path(str(SCRIPT))
COMMIT = git("rev-parse", "HEAD").decode().strip()
BUNDLE, SOURCE, INFO = API["BUNDLE"], API["SOURCE"], API["INFO"]


def pe(machine=0x8664, flags=2):
    header = bytearray(256)
    header[:2] = b"MZ"
    struct.pack_into("<I", header, 0x3C, 128)
    struct.pack_into("<4sH", header, 128, b"PE\0\0", machine)
    struct.pack_into("<3H", header, 148, 2, flags, 0x20B)
    return bytes(header)


def add(archive, name, data):
    item = tarfile.TarInfo(name)
    item.size, item.mode = len(data), 0o644
    archive.addfile(item, io.BytesIO(data))


def source_archive(output, altered=False, group_write=False):
    tree = git("-c", "core.autocrlf=false", "-c", "core.eol=lf", "-c", "tar.umask=0022",
               "archive", "--prefix=pira-source/", "--format=tar", COMMIT)
    with tarfile.open(fileobj=io.BytesIO(tree), mode="r:") as source, tarfile.open(output, "w:gz") as archive:
        for item in source:
            if altered and item.name == "pira-source/README.md":
                add(archive, item.name, b"changed")
            elif item.isfile():
                if group_write:
                    item.mode |= 0o020
                with source.extractfile(item) as contents:
                    archive.addfile(item, contents)
            else:
                archive.addfile(item)
        add(archive, "pira-source/.cargo/config.toml", b'[source.vendored]\ndirectory = "vendor"\n')
        add(archive, "pira-source/vendor/fixture-1.0.0/Cargo.toml", b'[package]\nname="fixture"\n')


class Review(unittest.TestCase):
    def setUp(self):
        self.area = tempfile.TemporaryDirectory(prefix="pira-win-review-test-")
        self.addCleanup(self.area.cleanup)
        self.root = Path(self.area.name)
        self.candidate = self.root / "candidate"
        self.candidate.mkdir()

    def fixture(self, *, machine=0x8664, flags=2, crlf=True, change_source=False,
                extra=False, metadata_mismatch=False, symlink=False, duplicate=False,
                group_write=False, profile="debug"):
        self.bundle = f"Pira-Windows-x64-{profile}.zip"
        info = json.dumps({"commit": COMMIT, "architecture": "x64", "profile": profile,
                           "unsigned": True, "source": SOURCE, "rust": "rustc fixture"}).encode()
        (self.candidate / INFO).write_bytes(info)
        source_archive(self.candidate / SOURCE, altered=change_source, group_write=group_write)
        with zipfile.ZipFile(self.candidate / self.bundle, "w", compression=zipfile.ZIP_DEFLATED) as archive:
            for name in sorted(API["EXECUTABLES"]):
                item = zipfile.ZipInfo(name)
                if symlink and name == "pira.exe":
                    item.create_system = 3
                    item.external_attr = 0o120777 << 16
                archive.writestr(item, pe(machine, flags))
            for name, original in API["NOTICES"].items():
                archive.writestr(name, git("show", f"{COMMIT}:{original}"))
            archive.writestr(INFO, b"{}" if metadata_mismatch else info)
            if extra:
                archive.writestr("../outside", b"x")
            if duplicate:
                import warnings
                with warnings.catch_warnings():
                    warnings.simplefilter("ignore", UserWarning)
                    archive.writestr("README.md", b"duplicate")
        return self.repin(crlf)

    def repin(self, crlf=True):
        end = "\r\n" if crlf else "\n"
        data = "".join(f"{hashlib.sha256((self.candidate / name).read_bytes()).hexdigest()}  {name}{end}"
                       for name in (self.bundle, SOURCE, INFO)).encode("ascii")
        (self.candidate / "SHA256SUMS").write_bytes(data)
        return hashlib.sha256(data).hexdigest()

    def review(self, pin, error=None, commit=COMMIT, profile="debug"):
        result = subprocess.run(
            [sys.executable, str(SCRIPT), str(self.candidate), commit, "--inventory-sha256", pin, "--profile", profile],
            capture_output=True, encoding="utf-8", timeout=30,
        )
        if error:
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertIn(error, result.stderr)
            self.assertNotIn("No application or installer ran", result.stdout)
        else:
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn("No application or installer ran", result.stdout)

    def test_valid_archive_and_crlf_or_lf(self):
        self.review(self.fixture())
        self.review(self.repin(crlf=False))

    def test_build_profile_and_desktop_fixture_variables_are_distinct(self):
        # PowerShell variable names are case-insensitive, including validated
        # parameters and later assignments. A path must not overwrite a profile.
        packer = SCRIPT.with_name("windows-portable.ps1").read_text(encoding="utf-8")
        parameter = re.search(
            r"\[ValidateSet\('debug', 'release'\)\]\[string\] \$([A-Za-z]+)", packer
        )
        fixture = re.search(
            r"\$([A-Za-z]+) = \(New-Item -ItemType Directory -Path \(Join-Path \$work 'synthetic desktop profile'\)\).FullName",
            packer,
        )
        self.assertIsNotNone(parameter)
        self.assertIsNotNone(fixture)
        profile_name, fixture_name = parameter[1], fixture[1]
        self.assertNotEqual(profile_name.casefold(), fixture_name.casefold())
        self.assertNotEqual(profile_name.casefold(), "profile")  # automatic $PROFILE
        self.assertIn(f"'-Fixture',${fixture_name}", packer)
        self.assertIn(f"${profile_name} -ceq 'release'", packer)
        for workflow in ("alpha-windows.yml", "platform.yml"):
            content = (SCRIPT.parents[2] / ".github" / "workflows" / workflow).read_text(encoding="utf-8")
            self.assertIn(f"-{profile_name} release", content)

    def test_optimized_profile_and_reject_wrong_profile(self):
        pin = self.fixture(profile="release")
        self.review(pin, profile="release")
        self.review(pin, "inventory")

    def test_wrong_pin_and_changed_archive(self):
        pin = self.fixture()
        self.review("0" * 64, "Inventory does not match")
        with (self.candidate / BUNDLE).open("ab") as output:
            output.write(b"changed")
        self.review(pin, "Candidate does not match pinned inventory")

    def test_wrong_native_image(self):
        self.review(self.fixture(machine=0x14C), "Not an AMD64 PE32+")
        self.review(self.fixture(flags=0x2002), "Not an AMD64 PE32+")

    def test_source_change_and_metadata_mismatch(self):
        self.review(self.fixture(change_source=True), "Wrong corresponding source")
        self.review(self.fixture(metadata_mismatch=True), "ZIP contents differ")
        self.review(self.fixture(group_write=True), "Wrong corresponding source")

    def test_refuse_unexpected_members_and_links(self):
        for options, error in [
            ({"extra": True}, "ZIP directory is not the bounded"),
            ({"duplicate": True}, "ZIP directory is not the bounded"),
            ({"symlink": True}, "Unexpected file type"),
        ]:
            with self.subTest(options=options):
                self.review(self.fixture(**options), error)

    def test_wrong_commit_and_trailing_zip_bytes_even_if_pinned(self):
        self.review(self.fixture(), "Expected a locally available Git commit", commit="0"*40)
        with (self.candidate / BUNDLE).open("ab") as output:
            output.write(b"extra")
        self.review(self.repin(), "ZIP directory is not the bounded")

    def test_real_source_consumer_checks_every_tracked_blob_and_mode(self):
        for options, valid in [({}, True), ({"change_source": True}, False), ({"group_write": True}, False)]:
            self.fixture(**options)
            result = subprocess.run([sys.executable, str(SCRIPT.with_name("windows-source.py")),
                "verify", str(self.candidate / SOURCE), COMMIT], capture_output=True, text=True, timeout=30)
            self.assertEqual(result.returncode == 0, valid, result.stderr)
            if valid:
                self.assertIn("Every tracked corresponding source blob and mode matched", result.stdout)
            else:
                self.assertIn("Wrong corresponding source", result.stderr)

    def test_pinned_snapshot_not_origin_used_for_review(self):
        pin = self.fixture()
        work = self.root / "review"
        work.mkdir()
        action = API["review"]
        inspect_zip = action.__globals__["inspect_zip"]

        def replace_source(*args, **kwargs):
            (self.candidate / BUNDLE).write_bytes(b"replaced")
            return inspect_zip(*args, **kwargs)

        with patch.dict(action.__globals__, {"inspect_zip": replace_source}):
            action(self.candidate, COMMIT, pin, work)
        self.assertEqual({p.name for p in (work / "snapshot").iterdir()}, {BUNDLE, SOURCE, INFO})
        self.assertFalse(any(p.suffix == ".exe" for p in work.rglob("*")))


if __name__ == "__main__":
    unittest.main()
