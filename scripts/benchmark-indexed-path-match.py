#!/usr/bin/env python3
"""Run the checked-in indexed path-match microbenchmark with rustc -O.

This intentionally extracts the exact pure path helpers and ignored benchmark
from indexed_search.rs, so the measurement does not link the GUI, open files
being indexed, or time a different implementation. The normal core tests still
exercise the real crate.
"""
import argparse
import hashlib
import json
import platform
import re
import statistics
import subprocess
import tempfile
from pathlib import Path

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rustc", default="rustc")
    parser.add_argument("--passes", type=int, default=2, choices=range(1, 6))
    args = parser.parse_args()
    source = Path(__file__).resolve().parents[1] / "crates/core/src/indexed_search.rs"
    raw_source = source.read_bytes()
    text = raw_source.decode("utf-8")
    a = text.index("pub fn normalized_query(")
    b = text.index("pub fn matching_indices_cancellable(", a)
    c = text.index("    fn legacy_contains(")
    e = text.index("    #[test]", c)
    f = text.index("    fn benchmark_indexed_path_match()")
    g = text.index("    #[test]", f)
    code = text[a:b] + text[c:e] + text[f:g].replace("fn benchmark_indexed_path_match()", "fn main()", 1)
    rows = []
    pattern = re.compile(r"indexed-path-match (\S+) (\d+) run=(\d+) legacy_ms=([\d.]+) candidate_ms=([\d.]+)")
    with tempfile.TemporaryDirectory(prefix="pira-indexed-match-") as scratch:
        file = Path(scratch) / "bench.rs"
        binary = Path(scratch) / ("bench.exe" if platform.system() == "Windows" else "bench")
        file.write_text(code)
        subprocess.run([args.rustc, "--edition=2024", "-C", "opt-level=3", str(file), "-o", str(binary)], check=True)
        for run in range(1, args.passes + 1):
            output = subprocess.run([str(binary)], capture_output=True, text=True, check=True).stdout
            for line in output.splitlines():
                match = pattern.fullmatch(line)
                if not match:
                    raise ValueError(f"Unexpected benchmark output: {line}")
                lane, count, iteration, legacy, candidate = match.groups()
                rows.append({"pass": run, "lane": lane, "paths": int(count), "pair": int(iteration),
                             "legacy_ms": float(legacy), "candidate_ms": float(candidate)})
            if len(rows) != 14 * run:
                raise ValueError("Incomplete timing pairs")
    medians = []
    for run in range(1, args.passes + 1):
        for lane in sorted({row["lane"] for row in rows}):
            subset = [row for row in rows if row["pass"] == run and row["lane"] == lane]
            old = statistics.median(row["legacy_ms"] for row in subset)
            new = statistics.median(row["candidate_ms"] for row in subset)
            medians.append({"pass": run, "lane": lane, "legacy_ms": old, "candidate_ms": new,
                            "reduction_pct": round(100 * (1 - new / old), 1)})
    print(json.dumps({"source_sha256": hashlib.sha256(raw_source).hexdigest(),
                      "compiler": subprocess.check_output([args.rustc, "-V"], text=True).strip(),
                      "optimization": "rustc -C opt-level=3",
                      "system": platform.system(), "kernel": platform.release(),
                      "architecture": platform.machine(),
                      "method": "200000 synthetic strings per lane; exact result vector prechecked; warmed alternating pairs; CPU-only path match; no file or full-index traversal",
                      "rows": rows, "medians": medians}, indent=2))

if __name__ == "__main__":
    main()

