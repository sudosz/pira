#!/usr/bin/env python3
"""Paired warm-cache benchmark of scanner and purpose/cleanup analysis.

Build the core scan-stages example at both revisions and pass the two exact
executables. The harness creates and removes only a private synthetic tree and
checks matching complete inventory, purpose summary and cleanup-plan hashes.
No file bodies are read in the timed phases. No cold-cache or GUI claim.
"""
import argparse
import hashlib
import json
import os
import platform
from pathlib import Path
import statistics
import subprocess
import tempfile

PHASES = ("walk_ms", "full_scan_ms", "purpose_and_cleanup_ms")
PARITY = ("files", "inventory_blake3", "plan_blake3", "purpose_blake3")
ROOTS = (
    "personal/Documents",
    "personal/Downloads",
    "projects/normal",
    ".cache/google-chrome/Default/Cache",
    ".local/share/Trash/files",
    "projects/.git",
)
EXTENSIONS = ("txt", "JpG", "unknown", "RS", "json", "tmp", "zip", "PDF")


def generate(root, files, reserve, ordinary):
    roots = ROOTS[:3] if ordinary else ROOTS
    for i in range(files):
        if i % 128 == 0:
            stat = os.statvfs(root)
            if stat.f_bavail * stat.f_frsize < reserve + 8 * 1024 * 1024:
                raise SystemExit("scratch free space approaches reserve")
            directory = root / roots[(i // 128) % len(roots)] / f"branch-{i // 128:06d}" / "deep" / "nested"
            directory.mkdir(parents=True)
        with (directory / f"file-{i:07d}.{EXTENSIONS[i % len(EXTENSIONS)]}").open("xb") as stream:
            stream.truncate(i % 4096 + 1)
    # Exercise an actual marker-free bytecode suggestion and its protected lookalike.
    for relative in ("projects/normal/__pycache__/mod.cpython-313.pyc",
                     "projects/ordinary/__pycache__/mod.cpython-313.pyc" if ordinary else
                     "projects/.git/__pycache__/mod.cpython-313.pyc"):
        path = root / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(b"synthetic")


def measure(binary, root):
    return json.loads(subprocess.check_output([binary, root], text=True, timeout=120))


def digest(binary):
    with binary.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--files", type=int, default=100000)
    parser.add_argument("--runs", type=int, default=9)
    parser.add_argument("--scratch", type=Path)
    parser.add_argument("--ordinary", action="store_true", help="no browser, Trash or Git namespaces")
    parser.add_argument("--reserve-mib", type=int, default=1024)
    args = parser.parse_args()
    if not 1 <= args.files <= 500000 or not 1 <= args.runs <= 50 or args.reserve_mib < 1024:
        parser.error("files must be 1–500000, runs 1–50 and reserve at least 1024 MiB")
    if platform.system() != "Linux":
        parser.error("this benchmark has been validated on Linux")
    binaries = {k: getattr(args, k).resolve(strict=True) for k in ("baseline", "candidate")}
    os.umask(0o077)
    reserve = args.reserve_mib * 1024 * 1024
    with tempfile.TemporaryDirectory(prefix="pira-scan-stages-", dir=args.scratch) as temp:
        root = Path(temp) / "fixture"
        root.mkdir()
        stat = os.statvfs(root)
        required_inodes = args.files + ((args.files + 127) // 128) * 4 + 1024
        if stat.f_favail and stat.f_favail < required_inodes:
            parser.error("scratch inode capacity is insufficient")
        if stat.f_bavail * stat.f_frsize < reserve + 64 * 1024 * 1024 + required_inodes * 1024:
            parser.error("scratch space is insufficient")
        generate(root, args.files, reserve, args.ordinary)
        warm = {k: measure(b, root) for k, b in binaries.items()}
        expected = {k: warm["baseline"][k] for k in PARITY}
        assert expected["files"] == args.files + 2
        samples = {k: [] for k in binaries}
        assert {k: warm["candidate"][k] for k in PARITY} == expected
        for repeat in range(args.runs):
            order = tuple(binaries)
            if repeat % 2:
                order = order[::-1]
            for key in order:
                sample = measure(binaries[key], root)
                assert {k: sample[k] for k in PARITY} == expected
                samples[key].append({k: sample[k] for k in PHASES})
        report = {
            "platform": platform.platform(),
            "filesystem": subprocess.check_output(["stat", "-f", "-c", "%T", root], text=True).strip(),
            "cpu_available": len(os.sched_getaffinity(0)),
            "mode": "warm metadata only; process runs counterbalanced; phase timings exclude JSON/digest work",
            "files": expected["files"],
            "fixture": "ordinary" if args.ordinary else "mixed_protected_and_ordinary",
            "runs": args.runs,
            "sha256": {k: digest(b) for k, b in binaries.items()},
            "parity": expected,
            "lanes": {
                k: {"median_ms": {p: statistics.median(s[p] for s in v) for p in PHASES},
                    "samples": v} for k, v in samples.items()
            },
        }
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
