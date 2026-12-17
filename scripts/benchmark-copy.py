#!/usr/bin/env python3
"""Measure the verified Pira Copy CLI, with generated data and no system changes."""
import argparse
import hashlib
import json
import os
import shutil
import statistics
import subprocess
import tempfile
import time
from pathlib import Path

MIB = 1024 * 1024
RESERVE = 1_600_000_000


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def generate(path, size):
    with path.open("xb") as stream:
        while size:
            count = min(size, MIB)
            stream.write(os.urandom(count))
            size -= count


def run(binary, workspace, size, count, runs):
    if shutil.disk_usage(workspace).free < RESERVE + 2 * size * count + 8 * MIB:
        raise SystemExit("not enough scratch space above the safety reserve")
    inputs = [workspace / f"source-{index:05d}" for index in range(count)]
    outputs = [workspace / f"target-{index:05d}" for index in range(count)]
    for source in inputs:
        generate(source, size)
    expected = [digest(source) for source in inputs]
    times = []
    for _ in range(runs):
        if shutil.disk_usage(workspace).free < RESERVE + size * count + 8 * MIB:
            raise SystemExit("scratch space changed: stopping before copy")
        start = time.perf_counter()
        for source, destination in zip(inputs, outputs, strict=True):
            result = subprocess.run(
                [binary, "copy", source, destination],
                check=True, capture_output=True, timeout=60,
            )
            receipt = json.loads(result.stdout)
            if receipt != {"copied_bytes": size, "verified": True}:
                raise SystemExit("copy receipt reports an unexpected result")
        times.append(time.perf_counter() - start)
        for source, destination, sha in zip(inputs, outputs, expected, strict=True):
            if digest(source) != sha or digest(destination) != sha:
                raise SystemExit("source or destination bytes changed unexpectedly")
            destination.unlink()
    mid = statistics.median(times)
    return {
        "files_per_run": count,
        "bytes_per_file": size,
        "seconds_each_run": times,
        "median_seconds": mid,
        "median_logical_mib_per_second": size * count / (MIB * mid),
        "scope": "one verified CLI process per file, warm cache, same scratch volume",
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("pira", type=Path, help="explicit Pira CLI binary to benchmark")
    parser.add_argument("--scratch", type=Path, required=True, help="parent directory for a disposable fixture")
    parser.add_argument("--size-mib", type=int, default=8)
    parser.add_argument("--files", type=int, default=1)
    parser.add_argument("--runs", type=int, default=5)
    args = parser.parse_args()
    if not (1 <= args.size_mib <= 256 and 1 <= args.files <= 64 and 1 <= args.runs <= 15):
        parser.error("size 1–256 MiB, files 1–64, runs 1–15")
    if args.size_mib * args.files > 512:
        parser.error("limit each run to 512 MiB of fixture contents")
    binary = args.pira.resolve(strict=True)
    if not binary.is_file():
        parser.error("pira must be a file")
    with tempfile.TemporaryDirectory(prefix="pira-copy-bench-", dir=args.scratch) as folder:
        print(json.dumps(run(binary, Path(folder), args.size_mib * MIB, args.files, args.runs), indent=2))


if __name__ == "__main__":
    main()
