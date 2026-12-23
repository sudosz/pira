#!/usr/bin/env python3
"""A/B benchmark of explicit local SQLite catalog refreshes on synthetic data."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import sqlite3
import statistics
import tempfile
import time


def executable(raw):
    path = Path(raw).resolve(strict=True)
    if not path.is_file() or not os.access(path, os.X_OK):
        raise argparse.ArgumentTypeError("Choose a regular executable CLI binary")
    return path


def measure(binary, root, store, temp, name):
    stdout, stderr = temp / (name + ".json"), temp / (name + ".err")
    actions = [
        (os.POSIX_SPAWN_OPEN, 1, str(stdout), os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600),
        (os.POSIX_SPAWN_OPEN, 2, str(stderr), os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600),
    ]
    argv = [str(binary), "catalog", "--store", str(store), "refresh", str(root)]
    env = {"LC_ALL": "C.UTF-8", "HOME": str(temp), "TMPDIR": str(temp)}
    start = time.perf_counter()
    pid = os.posix_spawn(str(binary), argv, env, file_actions=actions)
    _, status, usage = os.wait4(pid, 0)
    elapsed = time.perf_counter() - start
    if not os.WIFEXITED(status) or os.WEXITSTATUS(status):
        raise RuntimeError(stderr.read_text(errors="replace")[-1000:])
    result = json.loads(stdout.read_text())
    if result["truncated"] or result["error_count"] != 0:
        raise RuntimeError("Incomplete fixture index; reject this measurement")
    db, = store.glob("*.sqlite3")
    digest = hashlib.sha256()
    rows, total = 0, 0
    conn = sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)
    try:
        for path, category, size in conn.execute(
                "SELECT path, category, bytes FROM files ORDER BY path"):
            rows += 1
            total += int.from_bytes(size, "big")
            digest.update(json.dumps([path, category, size.hex()],
                                     separators=(",", ":")).encode() + b"\n")
    finally:
        conn.close()
    return dict(seconds=round(elapsed, 6), max_rss_kib=usage.ru_maxrss,
                db_bytes=db.stat().st_size, files=rows, logical_bytes=total,
                row_sha256=digest.hexdigest())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("candidate", type=executable)
    parser.add_argument("--against", required=True, type=executable)
    parser.add_argument("--scratch", required=True, type=lambda p: Path(p).resolve(strict=True))
    parser.add_argument("--files", type=int, default=50000)
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--reserve-mib", type=int, default=1024)
    args = parser.parse_args()
    if platform.system() != "Linux" or not hasattr(os, "wait4"):
        parser.error("The current benchmark records Linux wait4 peak RSS")
    if not (1000 <= args.files <= 200000 and 3 <= args.runs <= 9 and args.reserve_mib >= 1024):
        parser.error("Choose 1000–200000 files, 3–9 runs, and reserve at least 1024 MiB")
    if not args.scratch.is_dir():
        parser.error("Scratch must be an existing directory")
    # Conservative estimates and a reserved disk floor; never use user folders
    # as the fixture itself. All cleanup is confined to the temporary child.
    reserve = args.reserve_mib * 1024 * 1024
    estimate = args.files * 8192
    if shutil.disk_usage(args.scratch).free < reserve + estimate:
        parser.error("Not enough free space for the bounded synthetic fixture and index")
    stat = os.statvfs(args.scratch)
    if stat.f_favail and stat.f_favail < args.files * 2 + 10000:
        parser.error("Not enough available filesystem entries")
    with tempfile.TemporaryDirectory(prefix="pira-catalog-bench-", dir=args.scratch) as directory:
        temp = Path(directory)
        root = temp / "files"
        root.mkdir(mode=0o700)
        logical_bytes = 0
        for i in range(args.files):
            folder = root / f"folder-{i // 500:04d}"
            folder.mkdir(mode=0o700, exist_ok=True)
            name = folder / f"file-{i % 500:04d}.{'txt' if i % 2 == 0 else 'png'}"
            data = bytes([i % 256]) * 64 if i % 10 == 0 else b""
            name.write_bytes(data)
            logical_bytes += len(data)
        records = []
        expected = None
        binaries = {"baseline": args.against, "candidate": args.candidate}
        for index in range(args.runs):
            order = ("baseline", "candidate") if index % 2 == 0 else ("candidate", "baseline")
            for label in order:
                if shutil.disk_usage(temp).free < reserve:
                    raise RuntimeError("Scratch free-space reserve reached")
                name = f"{label}-{index}"
                store = temp / name
                store.mkdir(mode=0o700)
                row = measure(binaries[label], root, store, temp, name)
                if row["files"] != args.files or row["logical_bytes"] != logical_bytes:
                    raise RuntimeError("Incorrect catalog count or logical bytes")
                expected = expected or row["row_sha256"]
                if expected != row["row_sha256"]:
                    raise RuntimeError("Different indexed paths, categories or sizes")
                row.update(label=label, run=index + 1)
                records.append(row)
                # Only the catalog generated for this run, never user data.
                shutil.rmtree(store)
        medians = {
            label: {key: statistics.median(row[key] for row in records if row["label"] == label)
                    for key in ("seconds", "max_rss_kib", "db_bytes")}
            for label in binaries
        }
        print(json.dumps(dict(
            files=args.files, logical_bytes=logical_bytes, runs=args.runs,
            kernel=platform.release(), architecture=platform.machine(),
            row_sha256=expected, records=records, medians=medians,
            rss_reduction_pct=round(100 * (medians["baseline"]["max_rss_kib"] -
                                         medians["candidate"]["max_rss_kib"]) /
                                    medians["baseline"]["max_rss_kib"], 2)
        ), indent=2))


if __name__ == "__main__":
    main()
