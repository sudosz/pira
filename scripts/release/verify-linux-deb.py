#!/usr/bin/env python3
"""Check a local Pira release candidate. Never fetch, install, or execute it."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import sys
from tempfile import TemporaryDirectory

SCHEMA = "pira.release.v1"
REPOSITORY = "sudosz/pira"
TARGET = "linux-amd64-deb"
SHA256 = re.compile(r"[0-9a-f]{64}")
COMMIT = re.compile(r"[0-9a-f]{40}")
NUMBER = r"(?:0|[1-9][0-9]*)"
VERSION = re.compile(rf"{NUMBER}\.{NUMBER}\.{NUMBER}(?:-alpha\.{NUMBER})?")
ED25519_SPKI = bytes.fromhex("302a300506032b6570032100")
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


def verify_signature(work, manifest, signature, public_key, expected_pin):
    require(
        len(public_key) == len(ED25519_SPKI) + 32 and public_key.startswith(ED25519_SPKI),
        "expected a DER Ed25519 public key",
    )
    require(hashlib.sha256(public_key).hexdigest() == expected_pin, "trusted key fingerprint differs")
    require(len(signature) == 64, "expected a raw 64-byte Ed25519 signature")
    for name, data in (
        ("public.der", public_key), ("manifest.json", manifest), ("manifest.sig", signature),
    ):
        (work / name).write_bytes(data)
    run(
        [
            "openssl", "pkeyutl", "-verify", "-rawin", "-pubin", "-keyform", "DER",
            "-inkey", work / "public.der", "-in", work / "manifest.json",
            "-sigfile", work / "manifest.sig",
        ],
        "release manifest signature verification failed",
    )


def unique_keys(items):
    result = {}
    for key, value in items:
        require(key not in result, "duplicate key in release manifest")
        result[key] = value
    return result


def check_manifest(raw, args):
    manifest = json.loads(raw.decode("utf-8"), object_pairs_hook=unique_keys)
    expected = {
        "schema": SCHEMA,
        "repository": REPOSITORY,
        "version": args.version,
        "commit": args.commit,
        "target": TARGET,
        "artifact": f"pira-{args.version}-linux-amd64.deb",
    }
    require(isinstance(manifest, dict), "expected a release manifest object")
    require(manifest.keys() == expected.keys() | {"sha256", "size_bytes"}, "unexpected manifest fields")
    for key, value in expected.items():
        require(manifest[key] == value, f"release manifest {key} differs")
    size = manifest["size_bytes"]
    require(type(size) is int and 0 < size <= MAX_ARTIFACT_BYTES, "invalid signed artifact size")
    digest = manifest["sha256"]
    require(isinstance(digest, str) and SHA256.fullmatch(digest), "invalid signed artifact digest")
    require(args.artifact.name == expected["artifact"], "artifact filename differs")
    return size, digest


def check_package(work, artifact, size, digest, version):
    # Inspect the exact bytes hashed, in a private scratch file; no extraction
    # of package payload, maintainer script, or application execution.
    snapshot = work / "candidate.deb"
    computed = hashlib.sha256()
    seen = 0
    with open_regular(artifact) as src, snapshot.open("wb") as dst:
        require(os.fstat(src.fileno()).st_size == size, "artifact size differs")
        while chunk := src.read(1024 * 1024):
            seen += len(chunk)
            require(seen <= size, "artifact size differs")
            computed.update(chunk)
            dst.write(chunk)
    require(seen == size, "artifact size differs")
    require(computed.hexdigest() == digest, "artifact digest differs")
    control = run(
        ["dpkg-deb", "--field", snapshot, "Package", "Version", "Architecture"],
        "unable to read the verified Debian package metadata",
    ).decode("utf-8").splitlines()
    deb_version = version.replace("-alpha.", "~alpha.")
    require(
        control == ["Package: pira", f"Version: {deb_version}", "Architecture: amd64"],
        "Debian package name, version, or architecture differs",
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("manifest", "signature", "artifact", "trusted-key"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    for name in ("trusted-key-sha256", "version", "commit"):
        parser.add_argument(f"--{name}", required=True)
    args = parser.parse_args()
    try:
        require(VERSION.fullmatch(args.version), "expected a stable or numeric alpha version")
        require(COMMIT.fullmatch(args.commit), "expected an exact lowercase commit SHA")
        require(SHA256.fullmatch(args.trusted_key_sha256), "expected an independently pinned key SHA-256")
        manifest = read_small(args.manifest, 8192)
        signature = read_small(args.signature, 64)
        public_key = read_small(args.trusted_key, len(ED25519_SPKI) + 32)
        with TemporaryDirectory(prefix="pira-release-verify-") as directory:
            work = Path(directory)
            verify_signature(work, manifest, signature, public_key, args.trusted_key_sha256)
            size, digest = check_manifest(manifest, args)
            check_package(work, args.artifact, size, digest, args.version)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        return f"Release verification failed: {error}"
    print(f"Verified Pira {args.version}, {TARGET}, commit {args.commit}, SHA-256 {digest}. Nothing installed.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
