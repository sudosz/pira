#!/usr/bin/env python3
"""Exercise the downloaded-bundle preflight with disposable Linux fixtures."""
import hashlib
import platform
import subprocess
import tempfile
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CHECK = ROOT / "scripts/ci/verify-linux-inventory.sh"
COMMIT = "c" * 40
LOCK = hashlib.sha256((ROOT / "Cargo.lock").read_bytes()).hexdigest()
VERSION = tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]["package"]["version"]
ARCH = {"x86_64": "amd64", "aarch64": "arm64"}[platform.machine()]
BASE = f"pira-{VERSION}-linux-{ARCH}"
NAMES = (f"{BASE}.deb", f"{BASE}.tar.gz", "BUILD-INFO.txt", "Pira-Source.tar.zst")


def write_sums(bundle):
    (bundle / "SHA256SUMS").write_text("".join(
        f"{hashlib.sha256((bundle / name).read_bytes()).hexdigest()}  {name}\n"
        for name in NAMES
    ))


def expect(case, message=None):
    with tempfile.TemporaryDirectory(prefix="pira-inventory-") as folder:
        bundle = Path(folder) / "bundle"
        bundle.mkdir()
        for name in NAMES:
            (bundle / name).write_text(f"synthetic {name}\n")
        (bundle / "BUILD-INFO.txt").write_text(
            f"commit={COMMIT}\narchitecture={ARCH}\nprofile=release\n"
            f"rust=rustc fixture\ncargo_lock_sha256={LOCK}\n"
        )
        write_sums(bundle)
        case(bundle)
        result = subprocess.run(
            ["bash", str(CHECK), str(bundle), COMMIT],
            capture_output=True, text=True, timeout=5, check=False,
        )
        if message is None:
            assert result.returncode == 0, result.stderr
        else:
            assert result.returncode != 0 and message in result.stderr, (
                message, result.returncode, result.stdout, result.stderr
            )


def duplicate_manifest_row(bundle):
    path = bundle / "SHA256SUMS"
    lines = path.read_text().splitlines(keepends=True)
    lines[1] = lines[0]
    path.write_text("".join(lines))


def outside_manifest_path(bundle):
    path = bundle / "SHA256SUMS"
    data = (bundle / NAMES[0]).read_bytes()
    (bundle.parent / "outside").write_bytes(data)
    path.write_text(path.read_text().replace(NAMES[0], "../outside"))


def symlink_payload(bundle):
    path = bundle / NAMES[0]
    sibling = bundle.parent / path.name
    path.rename(sibling)
    path.symlink_to(sibling)


def mutate_info(bundle, old, new):
    path = bundle / "BUILD-INFO.txt"
    path.write_text(path.read_text().replace(old, new))
    write_sums(bundle)


def main():
    manifest = "checksum manifest"
    metadata = "build metadata"
    expect(lambda _: None)
    expect(lambda p: (p / NAMES[0]).write_bytes(b"changed payload"), manifest)
    expect(lambda p: (p / NAMES[0]).unlink(), "exactly five")
    expect(lambda p: (p / ".unreviewed").touch(), "exactly five")
    expect(duplicate_manifest_row, manifest)
    expect(outside_manifest_path, manifest)
    expect(symlink_payload, "nonempty regular file")
    expect(lambda p: mutate_info(p, COMMIT, "d" * 40), metadata)
    expect(lambda p: mutate_info(p, LOCK, "0" * 64), metadata)
    expect(lambda p: mutate_info(p, "profile=release", "profile=debug"), metadata)
    expect(lambda p: mutate_info(p, "profile=release", "profile=release\nprofile=debug"), metadata)
    print("Linux unsigned bundle inventory: one accepted fixture, ten rejected fixtures.")


if __name__ == "__main__":
    main()
