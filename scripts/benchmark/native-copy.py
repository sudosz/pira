#!/usr/bin/env python3
"""Windows CopyFileW versus Pira, independent of any third-party app."""
import argparse
import ctypes
import json
import os
from pathlib import Path
import platform
import random
import runpy
import shutil
import statistics
import subprocess
import tempfile
import time

api = runpy.run_path(str(Path(__file__).with_name("paired-copy.py")))
fixture, sha, pira_copy, verify_outputs = (
    api[k] for k in ("fixture", "sha", "pira_copy", "verify_outputs")
)
CASES = [("small", 256, 64 << 10), ("large-1g", 1, 1 << 30), ("large-2g", 1, 2 << 30)]


def measure(root, pira, copy_file, repeats):
    report = {}
    rng = random.Random(5831)
    for name, count, size in CASES:
        scope = root / name
        scope.mkdir()
        sources = fixture(scope, count, size, rng)
        expected = [sha(p) for p in sources]
        samples = []
        for i in range(repeats + 1):
            order = ["pira", "windows"]
            rng.shuffle(order)
            pair = {"order": order}
            for mode in order:
                target = scope / f"{mode}-{i}"
                target.mkdir()
                if [sha(p) for p in sources] != expected:
                    raise RuntimeError("Source changed before the measured operation")
                if mode == "pira":
                    pair["pira_review_copy_verify_ms"] = pira_copy(pira, sources, target, count * size)
                    verify_outputs(sources, target, expected)
                else:
                    start = time.perf_counter_ns()
                    for source in sources:
                        if not copy_file(str(source), str(target / source.name), 1):
                            raise ctypes.WinError(ctypes.get_last_error())
                    end = time.perf_counter_ns()
                    verify_outputs(sources, target, expected)
                    pair["windows_copy_ms"] = (end - start) / 1e6
                    pair["windows_copy_external_sha256_ms"] = (time.perf_counter_ns() - start) / 1e6
                for source in sources:
                    (target / source.name).unlink()
                target.rmdir()
            if i:
                samples.append(pair)
        report[name] = {"files": count, "bytes_per_file": size, "pairs": samples,
                        "median_ms": {k: statistics.median(p[k] for p in samples)
                                      for k in samples[0] if k != "order"}}
        print("Completed workload: " + name, flush=True)
    return report


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--pira", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    p.add_argument("--repeats", type=int, default=5, choices=range(3, 10))
    args = p.parse_args()
    if os.name != "nt":
        p.error("requires native Windows")
    pira = args.pira.resolve(strict=True)
    output = args.output.resolve()
    if not pira.is_file() or output.exists():
        p.error("expected an existing executable and a new report")
    copy_file = ctypes.WinDLL("kernel32", use_last_error=True).CopyFileW
    copy_file.argtypes = [ctypes.c_wchar_p, ctypes.c_wchar_p, ctypes.c_int]
    copy_file.restype = ctypes.c_int
    scratch = Path(tempfile.gettempdir()).resolve(strict=True)
    if shutil.disk_usage(scratch).free < (7 << 30):
        p.error("synthetic runner needs at least 7 GiB scratch space")
    # Keep the report free of paths, host names, personal files and credentials.
    with tempfile.TemporaryDirectory(prefix="pira-native-bench-", dir=scratch) as folder:
        data = {"commit": subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip(),
                "windows": platform.win32_ver(), "pira_sha256": sha(pira),
                "repeats": args.repeats, "warmups": 1,
                "method": "Warm source, randomized paired trials, fresh destinations on same virtual volume",
                "limitations": "CopyFileW is not Explorer UI. Pira uses internal BLAKE3 verification; external SHA-256 audits all outputs. Sync and atomic publication differ.",
                "workloads": measure(Path(folder), pira, copy_file, args.repeats)}
    with output.open("x", encoding="utf-8") as f:
        json.dump(data, f, indent=2)


if __name__ == "__main__":
    main()
