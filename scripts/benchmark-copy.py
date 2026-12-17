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


def cli_json(arguments):
    reply = subprocess.run(arguments, check=True, capture_output=True, timeout=90)
    return json.loads(reply.stdout)


def run(binary, workspace, size, count, runs, mode="single"):
    if shutil.disk_usage(workspace).free < RESERVE + 2 * size * count + 8 * MIB:
        raise SystemExit("not enough scratch space above the safety reserve")
    inputs = [workspace / f"source-{index:05d}" for index in range(count)]
    destination_dir = workspace / "destination"
    if mode == "job":
        destination_dir.mkdir(mode=0o700)
        outputs = [destination_dir / source.name for source in inputs]
    else:
        outputs = [workspace / f"target-{index:05d}" for index in range(count)]
    for source in inputs:
        generate(source, size)
    expected = [digest(source) for source in inputs]
    times = []
    review_times = []
    for _ in range(runs):
        if shutil.disk_usage(workspace).free < RESERVE + size * count + 8 * MIB:
            raise SystemExit("scratch space changed: stopping before copy")
        if mode == "job":
            args = [binary, "copy-files", destination_dir, *inputs]
            start = time.perf_counter()
            review = cli_json(args)
            review_times.append(time.perf_counter() - start)
            expected_pairs = list(zip(map(str, inputs), map(str, outputs), strict=True))
            rows = review.get("files", [])
            if (
                [(row.get("source"), row.get("destination")) for row in rows] != expected_pairs
                or any(
                    row.get("bytes") != size or row.get("destination_exists_at_review") is not False
                    for row in rows
                )
                or any(destination_dir.iterdir())
            ):
                raise SystemExit("job review reports unexpected paths or changed the destination")
            approval = review.get("approval")
            if not isinstance(approval, str) or len(approval) != 64:
                raise SystemExit("job review did not provide approval")
            start = time.perf_counter()
            receipt = cli_json([*args, "--approve", approval])
            results = receipt.get("files", [])
            if (
                receipt.get("copied_bytes") != size * count
                or len(results) != count
                or [
                    (row.get("file", {}).get("source"), row.get("file", {}).get("destination"))
                    for row in results
                ] != expected_pairs
                or any(row.get("status") != "copied" or row.get("error") is not None for row in results)
            ):
                raise SystemExit("batch receipt did not confirm every file")
        else:
            start = time.perf_counter()
            for source, destination in zip(inputs, outputs, strict=True):
                receipt = cli_json([binary, "copy", source, destination])
                if receipt != {"copied_bytes": size, "verified": True}:
                    raise SystemExit("copy receipt reports an unexpected result")
        times.append(time.perf_counter() - start)
        if mode == "job" and set(destination_dir.iterdir()) != set(outputs):
            raise SystemExit("batch left an unexpected destination entry")
        for source, destination, sha in zip(inputs, outputs, expected, strict=True):
            if digest(source) != sha or digest(destination) != sha:
                raise SystemExit("source or destination bytes changed unexpectedly")
            destination.unlink()
    mid = statistics.median(times)
    report = {
        "mode": mode,
        "files_per_run": count,
        "bytes_per_file": size,
        "seconds_each_run": times,
        "median_seconds": mid,
        "median_logical_mib_per_second": size * count / (MIB * mid),
        "scope": (
            "one reviewed CLI job, warm cache, same scratch volume"
            if mode == "job" else "one verified CLI process per file, warm cache, same scratch volume"
        ),
    }
    if review_times:
        report["review_seconds_each_run"] = review_times
        report["median_review_seconds"] = statistics.median(review_times)
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("pira", type=Path, help="explicit Pira CLI binary to benchmark")
    parser.add_argument("--scratch", type=Path, required=True, help="parent directory for a disposable fixture")
    parser.add_argument("--mode", choices=("single", "job"), default="single")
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
    with tempfile.TemporaryDirectory(prefix="pira-copy-bench-", dir=args.scratch.resolve(strict=True)) as folder:
        result = run(binary, Path(folder), args.size_mib * MIB, args.files, args.runs, args.mode)
        print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
