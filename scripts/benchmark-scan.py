#!/usr/bin/env python3
"""Linux warm-cache benchmark of the real Pira scan CLI on synthetic data.

Example:
    cargo build --release --locked -p pira-cli
    python3 scripts/benchmark-scan.py target/release/pira --files 100000 --runs 7

The timed commands include process startup, traversal, metadata, category
aggregation, result sorting, and pretty JSON serialization to /dev/null.
Deliberately sparse files model enumeration, not content I/O or cold disks.
All generated files are automatically removed; no real user paths are scanned.
"""
import argparse
import json
import itertools
import hashlib
import math
import os
import platform
import statistics
import subprocess
import tempfile
import time
from pathlib import Path

MIXED = (".JpG", ".mp4", ".mp3", ".pdf", ".ZIP", ".rs", ".deb", ".tmp", ".unknown")


def file_with_size(path, size):
    with path.open("xb") as stream:
        stream.truncate(size)


def scan(binary, root, *extra):
    command = [binary, "scan", root, *extra]
    return json.loads(subprocess.check_output(command))


def verify_semantics(binaries, workspace, summary_binary=None):
    root = workspace / "correctness"
    root.mkdir()
    outside = workspace / "outside"
    outside.mkdir()
    (outside / "do-not-index.pdf").write_bytes(b"x" * 19)
    a = root / "a.PDF"
    a.write_bytes(b"a" * 4096)
    b = root / "b.PNG"
    b.write_bytes(b"b" * 5)
    os.link(a, root / "alias.pdf")
    (root / "other-folder").symlink_to(outside, target_is_directory=True)
    (root / "other-file").symlink_to(outside / "do-not-index.pdf")
    (root / "dangling").symlink_to(outside / "missing")
    blocked = root / "restricted"
    blocked.mkdir()
    (blocked / "hidden.txt").write_bytes(b"never counted")
    blocked.chmod(0)
    try:
        if os.access(blocked, os.R_OK | os.X_OK):
            raise SystemExit("permission fixture remains readable; run without root or DAC override")
        for binary in binaries:
            report = scan(binary, root)
            paths = {Path(entry["path"]).relative_to(root).as_posix() for entry in report["files"]}
            assert paths == {"a.PDF", "alias.pdf", "b.PNG"}, paths
            assert report["logical_bytes"] == 8197, report
            assert report["allocated_bytes"] == (a.stat().st_blocks + b.stat().st_blocks) * 512
            assert report["category_bytes"] == {"document": 8192, "image": 5}, report
            assert report["skipped_links"] == 3, report
            assert report["error_count"] == 1 and "restricted" in report["errors"][0], report
            assert not report["cancelled"] and not report["truncated"], report
            limited = scan(binary, root, "--max-entries", "1")
            assert limited["truncated"] and len(limited["files"]) == 1, limited
            rejected = subprocess.run([binary, "compare", root, root], capture_output=True)
            assert rejected.returncode != 0 and b"incomplete inventories" in rejected.stderr
            symlink_root = subprocess.run([binary, "scan", root / "other-folder"], capture_output=True)
            assert symlink_root.returncode != 0
        if summary_binary:
            assert_summary_matches(scan(summary_binary, root), scan(summary_binary, root, "--summary"))
    finally:
        blocked.chmod(0o700)


def generate(root, files, extensions, reserve_bytes):
    for i in range(files):
        if i % 128 == 0:
            space = os.statvfs(root)
            if space.f_bavail * space.f_frsize < reserve_bytes + 8 * 1024 * 1024:
                raise SystemExit("scratch free space approaches reserve; stopped before generating more files")
            directory = root / f"branch-{i // 16384:05d}" / f"leaf-{i // 128:05d}"
            directory.mkdir(parents=True)
        file_with_size(directory / f"file-{i:07d}{extensions[i % len(extensions)]}", i % 4096 + 1)


def measure(binary, root, result_file, usage_wrapper, *extra):
    command = ([usage_wrapper, result_file] if usage_wrapper else
               ["/usr/bin/time", "-f", "%M %U %S", "-o", result_file])
    start = time.perf_counter()
    subprocess.run([*command, binary, "scan", root, *extra],
                   check=True, stdout=subprocess.DEVNULL)
    sec = time.perf_counter() - start
    peak, user, system = result_file.read_text().split()
    return {"seconds": sec, "peak_rss_kib": int(peak), "user_seconds": float(user), "system_seconds": float(system)}


def assert_summary_matches(full, summary):
    assert summary["mode"] == "logical_summary" and summary["allocated_bytes"] is None
    assert summary["files"] == len(full["files"])
    for field in ("root", "directories", "logical_bytes", "category_bytes", "skipped_links",
                  "excluded_directories", "errors", "error_count", "cancelled", "truncated"):
        assert summary[field] == full[field], field


def verify_fixture(binary, against, root, files, summary_lane):
    primary = scan(binary, root)
    assert len(primary["files"]) == files and not primary["truncated"]
    assert not primary["cancelled"] and not primary["errors"]
    if against:
        baseline = scan(against, root)
        for report in (primary, baseline):
            report["files"].sort(key=lambda entry: entry["path"])
        assert primary == baseline, "full inventory differs between binaries"
    if summary_lane:
        assert_summary_matches(primary, scan(binary, root, "--summary"))


def summarize(samples, files):
    times = [sample["seconds"] for sample in samples]
    median = statistics.median(times)
    return {
        "median_ms": round(median * 1000, 1),
        "min_ms": round(min(times) * 1000, 1),
        "max_ms": round(max(times) * 1000, 1),
        "files_per_second_at_median": round(files / median),
        "peak_rss_mib_median": round(statistics.median(s["peak_rss_kib"] for s in samples) / 1024, 2),
        "samples": samples,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, help="Pira CLI build (prefer release)")
    parser.add_argument("--against", type=Path, help="optional second CLI; measurements alternate on the same fixture")
    parser.add_argument("--summary-lane", action="store_true", help="also measure primary logical-only summary; not equivalent to full inventory output")
    parser.add_argument("--usage-wrapper", type=Path, help="optional separately compiled scripts/benchmark-child-usage.c instead of GNU time")
    parser.add_argument("--files", type=int, default=10000, help="files per fixture; max 1000000")
    parser.add_argument("--runs", type=int, default=7, help="measured warm runs per fixture and binary")
    parser.add_argument("--scratch", type=Path, default=None, help="parent directory for isolated fixture; defaults to the OS temp directory")
    parser.add_argument("--reserve-mib", type=int, default=1024, help="minimum free scratch space to preserve in MiB")
    args = parser.parse_args()
    if args.reserve_mib < 0:
        parser.error("reserve-mib cannot be negative")
    reserve_bytes = args.reserve_mib * 1024 * 1024
    if platform.system() != "Linux":
        parser.error("requires Linux")
    wrapper = args.usage_wrapper.resolve(strict=True) if args.usage_wrapper else None
    if not wrapper and not Path("/usr/bin/time").is_file():
        parser.error("requires GNU time at /usr/bin/time or an explicit --usage-wrapper")
    if wrapper and (not wrapper.is_file() or not os.access(wrapper, os.X_OK)):
        parser.error("usage wrapper must be an executable file")
    if not 1 <= args.files <= 1_000_000 or not 1 <= args.runs <= 100:
        parser.error("files must be 1–1000000 and runs must be 1–100")
    binaries = {"primary": args.binary.resolve(strict=True)}
    if args.against:
        binaries["against"] = args.against.resolve(strict=True)
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="pira-scan-bench-", dir=args.scratch) as temp:
        work = Path(temp).resolve()
        filesystem = subprocess.check_output(["stat", "-f", "-c", "%T", work], text=True).strip()
        capacity = os.statvfs(work)
        required_inodes = args.files + math.ceil(args.files / 128) + math.ceil(args.files / 16384)
        if capacity.f_files and capacity.f_favail < required_inodes + 1024:
            parser.error("not enough free inodes for this fixture")
        if capacity.f_bavail * capacity.f_frsize < reserve_bytes + 64 * 1024 * 1024 + required_inodes * 1024:
            parser.error("not enough free scratch space for fixture metadata and requested reserve")
        cpu = next((s.partition(":")[2].strip() for s in Path("/proc/cpuinfo").read_text().splitlines() if s.startswith("model name")), None)
        def sha256(path):
            with path.open("rb") as stream:
                return hashlib.file_digest(stream, "sha256").hexdigest()
        report = {
            "resource_accounting": ("standalone Linux wait4 wrapper" if wrapper else "GNU time"),
            "usage_wrapper_sha256": sha256(wrapper) if wrapper else None,
            "binary_sha256": {key: sha256(binary) for key, binary in binaries.items()},
            "host": {"os": platform.platform(), "cpu": cpu, "available_cpu_count": len(os.sched_getaffinity(0)), "filesystem_stat_type": filesystem},
            "method": "pre-warmed synthetic sparse fixture; timed CLI with JSON sent to /dev/null; primary_summary is logical-only when enabled",
            "files_per_fixture": args.files,
            "directories_per_fixture_excluding_root": math.ceil(args.files / 128) + math.ceil(args.files / 16384),
            "runs_per_binary": args.runs,
            "binaries": {name: subprocess.check_output([binary, "--version"], text=True).strip() for name, binary in binaries.items()},
            "fixtures": {},
        }
        verify_semantics(binaries.values(), work, binaries["primary"] if args.summary_lane else None)
        report["summary_lane"] = args.summary_lane

        report["semantics"] = "static directory/file/dangling symlink skips, hardlink accounting, mixed-case categories, permission-denied errors, truncation, and rejection of incomplete comparison"
        for name, extensions in (("mixed_extensions", MIXED), ("uniform_unknown_extension", (".unknown",))):
            with tempfile.TemporaryDirectory(prefix="fixture-", dir=work) as fixture:
                root = Path(fixture)
                generate(root, args.files, extensions, reserve_bytes)
                usage = work / "time-output"
                verify_fixture(binaries["primary"], binaries.get("against"), root, args.files, args.summary_lane)
                lanes = [(key, binary, ()) for key, binary in binaries.items()]
                if args.summary_lane:
                    lanes.append(("primary_summary", binaries["primary"], ("--summary",)))
                samples = {key: [] for key, _, _ in lanes}
                orders = list(itertools.permutations(lanes))
                for _, binary, flags in lanes:
                    measure(binary, root, usage, wrapper, *flags)  # warm-up, not reported
                for repeat in range(args.runs):
                    for key, binary, flags in orders[repeat % len(orders)]:
                        samples[key].append(measure(binary, root, usage, wrapper, *flags))
                report["fixtures"][name] = {name: summarize(values, args.files) for name, values in samples.items()}
        print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
