#!/usr/bin/env python3
"""Prepare unsigned manifest bytes from one explicitly selected local Pira CI .deb."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
from tempfile import TemporaryDirectory

from linux_deb import SHA256, check_package, identity, read_small, require


def inventory(raw, names):
    entries = {}
    for line in raw.decode("ascii").splitlines():
        entry = re.fullmatch(r"([0-9a-f]{64}) [ *]([a-zA-Z0-9_.+-]+)", line)
        require(entry, "invalid SHA256SUMS entry")
        digest, name = entry.groups()
        require(name in names and name not in entries, "unexpected or duplicate SHA256SUMS entry")
        entries[name] = digest
    require(entries.keys() == names, "incomplete Linux CI inventory")
    return entries


def build_claims(raw):
    claims = {}
    keys = {"architecture", "cargo_lock_sha256", "commit", "profile", "rust"}
    for line in raw.decode("ascii").splitlines():
        key, sep, value = line.partition("=")
        require(
            sep and key in keys and key not in claims and value
            and all(" " <= char <= "~" for char in value),
            "invalid or duplicate BUILD-INFO.txt field",
        )
        claims[key] = value
    require(claims.keys() == keys, "BUILD-INFO.txt lacks required release provenance fields")
    return claims


def prepare(args):
    manifest = identity(args.version, args.commit)
    deb = manifest["artifact"]
    require(args.artifact.name == deb, "artifact filename differs")
    require(args.build_info.name == "BUILD-INFO.txt", "expected the CI BUILD-INFO.txt")
    require(args.cargo_lock.name == "Cargo.lock", "expected the exact source Cargo.lock")
    require(SHA256.fullmatch(args.checksums_sha256), "expected a pinned SHA256SUMS SHA-256")
    sums = read_small(args.checksums, 8192)
    require(hashlib.sha256(sums).hexdigest() == args.checksums_sha256, "inventory fingerprint differs")
    hashes = inventory(
        sums, {deb, deb.removesuffix(".deb") + ".tar.gz", "BUILD-INFO.txt", "Pira-Source.tar.zst"},
    )

    info = read_small(args.build_info, 8192)
    require(hashlib.sha256(info).hexdigest() == hashes["BUILD-INFO.txt"], "BUILD-INFO.txt digest differs")
    claims = build_claims(info)
    require(claims["profile"] == "release", "expected an optimized release-profile build")
    require(claims["commit"] == args.commit, "BUILD-INFO.txt commit differs")
    require(claims["architecture"] == "amd64", "BUILD-INFO.txt architecture differs")
    require(claims["rust"].startswith("rustc "), "BUILD-INFO.txt lacks a Rust version")
    lock = read_small(args.cargo_lock, 4 * 1024 * 1024)
    require(
        hashlib.sha256(lock).hexdigest() == claims["cargo_lock_sha256"],
        "Cargo.lock digest differs from BUILD-INFO.txt",
    )

    digest = hashes[deb]
    with TemporaryDirectory(prefix="pira-prepare-release-") as directory:
        size = check_package(Path(directory), args.artifact, digest, args.version)
    return {**manifest, "sha256": digest, "size_bytes": size}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("artifact", "build-info", "cargo-lock", "checksums"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    for name in ("checksums-sha256", "version", "commit"):
        parser.add_argument(f"--{name}", required=True)
    args = parser.parse_args()
    try:
        manifest = prepare(args)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        return f"Manifest preparation failed: {error}"
    # Stable key order, compact UTF-8 ASCII subset and one trailing LF.
    sys.stdout.write(json.dumps(manifest, sort_keys=True, separators=(",", ":")) + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
