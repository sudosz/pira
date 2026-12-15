#!/usr/bin/env python3
"""Check a local Pira release candidate. Never fetch, install, or execute it."""

import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

from linux_deb import (
    MAX_ARTIFACT_BYTES, SHA256, TARGET, check_package, identity, read_small, require, run,
)

ED25519_SPKI = bytes.fromhex("302a300506032b6570032100")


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
    expected = identity(args.version, args.commit)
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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("manifest", "signature", "artifact", "trusted-key"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    for name in ("trusted-key-sha256", "version", "commit"):
        parser.add_argument(f"--{name}", required=True)
    args = parser.parse_args()
    try:
        identity(args.version, args.commit)
        require(SHA256.fullmatch(args.trusted_key_sha256), "expected an independently pinned key SHA-256")
        manifest = read_small(args.manifest, 8192)
        signature = read_small(args.signature, 64)
        public_key = read_small(args.trusted_key, len(ED25519_SPKI) + 32)
        with TemporaryDirectory(prefix="pira-release-verify-") as directory:
            work = Path(directory)
            verify_signature(work, manifest, signature, public_key, args.trusted_key_sha256)
            size, digest = check_manifest(manifest, args)
            check_package(work, args.artifact, digest, args.version, expected_size=size)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        return f"Release verification failed: {error}"
    print(f"Verified Pira {args.version}, {TARGET}, commit {args.commit}, SHA-256 {digest}. Nothing installed.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
