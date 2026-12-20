"""Shared local Linux release manifest and Debian identity checks."""

import hashlib
import os
import re
import stat
import subprocess
import tarfile

from deb_control import check_package_control
from deb_payload import check_package_payload

SCHEMA = "pira.release.v1"
REPOSITORY = "sudosz/pira"
TARGET = "linux-amd64-deb"
SHA256 = re.compile(r"[0-9a-f]{64}")
COMMIT = re.compile(r"[0-9a-f]{40}")
NUMBER = r"(?:0|[1-9][0-9]*)"
VERSION = re.compile(rf"{NUMBER}\.{NUMBER}\.{NUMBER}(?:-alpha\.{NUMBER})?")
MAX_ARTIFACT_BYTES = 1024**3


def require(condition, message):
    if not condition:
        raise ValueError(message)


def open_regular(path):
    # Do not follow a symlink or block on a FIFO in a downloaded bundle.
    flags = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK
    src = os.fdopen(os.open(path, flags), "rb")
    if not stat.S_ISREG(os.fstat(src.fileno()).st_mode):
        src.close()
        raise ValueError(f"expected a regular file: {path.name}")
    return src


def read_small(path, limit):
    with open_regular(path) as src:
        data = src.read(limit + 1)
    require(0 < len(data) <= limit, f"unexpected file size: {path.name}")
    return data


def run(command, message):
    result = subprocess.run(
        command, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL, check=False, timeout=30,
        env={**os.environ, "LC_ALL": "C"},
    )
    require(result.returncode == 0, message)
    return result.stdout


def identity(version, commit):
    require(VERSION.fullmatch(version), "expected a stable or numeric alpha version")
    require(COMMIT.fullmatch(commit), "expected an exact lowercase commit SHA")
    return {
        "schema": SCHEMA,
        "repository": REPOSITORY,
        "version": version,
        "commit": commit,
        "target": TARGET,
        "artifact": f"pira-{version}-linux-amd64.deb",
    }


def check_package(work, artifact, digest, version, expected_size=None):
    # Inspect the exact bytes hashed, in a private scratch file; no extraction
    # of package payload, maintainer script, or application execution.
    snapshot = work / "candidate.deb"
    computed = hashlib.sha256()
    seen = 0
    with open_regular(artifact) as src, snapshot.open("wb") as dst:
        size = os.fstat(src.fileno()).st_size
        require(0 < size <= MAX_ARTIFACT_BYTES, "invalid artifact size")
        require(expected_size is None or expected_size == size, "artifact size differs")
        while chunk := src.read(1024 * 1024):
            seen += len(chunk)
            require(seen <= size, "artifact size differs")
            computed.update(chunk)
            dst.write(chunk)
    require(seen == size, "artifact size differs")
    require(computed.hexdigest() == digest, "artifact digest differs")
    control = run(
        ["dpkg-deb", "--field", snapshot, "Package", "Version", "Architecture"],
        "unable to read the Debian package metadata",
    ).decode("utf-8").splitlines()
    deb_version = version.replace("-alpha.", "~alpha.")
    require(
        control == ["Package: pira", f"Version: {deb_version}", "Architecture: amd64"],
        "Debian package name, version, or architecture differs",
    )

    try:
        check_package_control(snapshot)
    except tarfile.TarError as error:
        raise ValueError("invalid Debian control archive") from error
    check_package_payload(snapshot)
    return size
