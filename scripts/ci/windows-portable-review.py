#!/usr/bin/env python3
"""Offline, pinned review of the Windows x64 portable rehearsal; no extraction or execution."""
import argparse
from pathlib import Path
import re
import stat
import struct
import subprocess
import tempfile
import tarfile
import zipfile
import zlib

from portable_review import (
    MAX_ARTIFACT, MAX_METADATA, checked_json, git, inspect_source, require, snapshot_pinned,
)

BUNDLE = "Pira-Windows-x64-debug.zip"
SOURCE = "Pira-Source.tar.gz"
INFO = "BUILD-INFO.json"
EXECUTABLES = {"pira.exe", "pira-desktop.exe"}
NOTICES = {
    Path(path).name: path for path in (
        "README.md", "CHANGELOG.md", "LICENSE", "LICENSE-APACHE",
        "docs/licenses/MIT-legacy.txt", "docs/licensing.md",
        "apps/desktop/fonts/Inter-OFL.txt", "apps/desktop/fonts/Vazirmatn-OFL.txt",
        "apps/desktop/fonts/JetBrainsMono-OFL.txt",
    )
}
EXPECTED = EXECUTABLES | set(NOTICES) | {INFO}
MAX_CENTRAL = 64 * 1024
MAX_PE_OFFSET = 1024 * 1024
CHUNK = 64 * 1024


def check_zip_end(path):
    # Bound directory allocations before zipfile parses any central records.
    # This narrowly shaped debug package has 11 files and never needs ZIP64,
    # a comment, split volumes, a prefix, or adjacent archive directory data.
    size = path.stat().st_size
    require(22 <= size <= MAX_ARTIFACT, "Unexpected ZIP size")
    with path.open("rb") as raw:
        raw.seek(-22, 2)
        signature, disk, central_disk, local_count, count, directory_size, offset, comment = struct.unpack(
            "<4s4H2IH", raw.read(22)
        )
        require(signature == b"PK\x05\x06" and disk == central_disk == comment == 0
                and local_count == count == len(EXPECTED)
                and 0 < directory_size <= MAX_CENTRAL
                and 0 < offset and offset + directory_size == size - 22,
                "ZIP directory is not the bounded expected layout")
        raw.seek(0)
        require(raw.read(4) == b"PK\x03\x04", "ZIP has an unexpected prefix")


def read_exact(source, count):
    data = source.read(count)
    require(len(data) == count, "Truncated ZIP member")
    return data


def check_pe(source, size, name):
    header = read_exact(source, 64)
    require(header[:2] == b"MZ", f"Not a PE executable: {name}")
    offset = struct.unpack_from("<I", header, 0x3C)[0]
    require(64 <= offset <= MAX_PE_OFFSET and offset + 26 <= size, f"Invalid PE offset: {name}")
    remaining = offset - len(header)
    while remaining:
        count = min(remaining, CHUNK)
        read_exact(source, count)
        remaining -= count
    pe = read_exact(source, 26)
    machine = struct.unpack_from("<H", pe, 4)[0]
    optional_size, characteristics, magic = struct.unpack_from("<3H", pe, 20)
    require(pe[:4] == b"PE\x00\x00" and machine == 0x8664 and optional_size >= 2
            and offset + 24 + optional_size <= size
            and characteristics & 2 != 0 and characteristics & 0x2000 == 0 and magic == 0x20B,
            f"Not an AMD64 PE32+ executable: {name}")
    # Read to EOF to validate the ZIP CRC, without holding executable data
    # or writing a runnable file anywhere.
    count = offset + len(pe)
    while chunk := source.read(CHUNK):
        count += len(chunk)
        require(count <= size, "Unexpected executable expansion")
    require(count == size, "Unexpected executable length")


def inspect_zip(path, info_bytes, commit):
    check_zip_end(path)
    with zipfile.ZipFile(path, "r") as archive:
        files = archive.infolist()
        require(len(files) == len(EXPECTED) and {item.filename for item in files} == EXPECTED,
                "Unexpected ZIP member names")
        total = 0
        for item in files:
            name = item.filename
            limit = MAX_ARTIFACT if name in EXECUTABLES else MAX_METADATA
            mode = item.external_attr >> 16
            require(item.orig_filename == name and not item.is_dir()
                    and stat.S_IFMT(mode) in (0, stat.S_IFREG)
                    and item.external_attr & (0x10 | 0x400) == 0,
                    f"Unexpected file type: {name}")
            require(item.compress_type in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED)
                    and not item.flag_bits & 1 and 0 < item.file_size <= limit
                    and 0 < item.compress_size <= MAX_ARTIFACT,
                    f"Unsupported or excessive ZIP member: {name}")
            total += item.file_size
            require(total <= 2 * MAX_ARTIFACT + len(EXPECTED) * MAX_METADATA, "ZIP expansion exceeds limit")
            with archive.open(item) as source:
                if name in EXECUTABLES:
                    check_pe(source, item.file_size, name)
                else:
                    data = source.read(limit + 1)
                    require(len(data) == item.file_size and source.read(1) == b"", "Unexpected member length")
                    expected = info_bytes if name == INFO else git("show", f"{commit}:{NOTICES[name]}")
                    require(data == expected, f"ZIP contents differ: {name}")


def review(directory, commit, pin, work, profile="debug"):
    bundle = f"Pira-Windows-x64-{profile}.zip"
    require(re.fullmatch(r"[a-f0-9]{40}", commit), "Expected a full selected commit")
    try:
        kind = git("cat-file", "-t", commit).strip()
    except subprocess.CalledProcessError as error:
        raise ValueError("Expected a locally available Git commit") from error
    require(kind == b"commit", "Expected a locally available Git commit")
    snapshot = snapshot_pinned(directory, (bundle, SOURCE, INFO), INFO, work, pin, allow_crlf=True)
    info_bytes = (snapshot / INFO).read_bytes()
    info = checked_json(info_bytes.decode("utf-8-sig"))
    expected = {"commit": commit, "architecture": "x64", "profile": profile, "unsigned": True, "source": SOURCE}
    require(isinstance(info, dict) and info.keys() == expected.keys() | {"rust"}
            and all(info[k] == v for k, v in expected.items()) and info["unsigned"] is True
            and isinstance(info["rust"], str) and info["rust"].startswith("rustc "),
            "Unexpected Windows build metadata")
    inspect_zip(snapshot / bundle, info_bytes, commit)
    inspect_source(snapshot / SOURCE, commit, exact_checkout=True)
    print(f"Pinned Windows x64 {profile} ZIP, exact notices and full tracked source verified for {commit}.")
    print("No application or installer ran; Authenticode and native release trust are not verified.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("commit")
    parser.add_argument("--inventory-sha256", required=True,
                        help="Independently approved SHA-256 of SHA256SUMS itself")
    parser.add_argument("--profile", choices=("debug", "release"), default="debug")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="pira-win-offline-review-") as temp:
        review(args.directory, args.commit, args.inventory_sha256, Path(temp), args.profile)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, EOFError, RuntimeError, zipfile.BadZipFile, zlib.error,
            tarfile.TarError, subprocess.SubprocessError) as error:
        raise SystemExit(f"Windows artifact review failed: {error}") from None
