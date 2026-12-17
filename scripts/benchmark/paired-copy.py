#!/usr/bin/env python3
"""Private Windows benchmark of two already provisioned executables."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import random
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

CASES = [("small", 256, 64 << 10), ("mixed", 24, 1 << 20), ("large", 1, 64 << 20)]


def sha(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def checked(cmd, *, environment=None):
    proc = subprocess.run(cmd, capture_output=True, timeout=180, check=False, env=environment)
    if proc.returncode:
        raise RuntimeError(f"{Path(cmd[0]).name} exited with code {proc.returncode}")
    return proc.stdout


def pira_copy(executable, sources, target, total):
    command = [executable, "copy-files", target, *sources]
    start = time.perf_counter_ns()
    review = json.loads(checked(command))
    if len(review["files"]) != len(sources) or any(row["destination_exists_at_review"] for row in review["files"]):
        raise RuntimeError("Pira review does not match the empty fixture destination")
    done = checked([*command, "--approve", review["approval"]])
    ms = (time.perf_counter_ns() - start) / 1e6
    report = json.loads(done)
    if report["copied_bytes"] != total or len(report["files"]) != len(sources) or any(row["status"] != "copied" for row in report["files"]):
        raise RuntimeError("Pira did not verify every fixture")
    return ms


def comparator_copy(executable, filelist, target, sources, expected, profile):
    start = time.perf_counter_ns()
    for name in ("temp", "local", "roaming"):
        (profile / name).mkdir(parents=True, exist_ok=True)
    env = {k: os.environ[k] for k in ("SystemRoot", "WINDIR", "SystemDrive") if k in os.environ}
    env.update(PATH=str(Path(env["SystemRoot"]) / "System32") if "SystemRoot" in env else "",
               TEMP=str(profile / "temp"), TMP=str(profile / "temp"),
               USERPROFILE=str(profile), LOCALAPPDATA=str(profile / "local"),
               APPDATA=str(profile / "roaming"))
    checked([executable, "Copy", "*" + str(filelist), target, "/SkipAll", "/Close"], environment=env)
    copied = time.perf_counter_ns()
    verify_outputs(sources, target, expected)
    return ((copied - start) / 1e6, (time.perf_counter_ns() - start) / 1e6)


def verify_outputs(sources, target, hashes):
    desired = {item.name for item in sources}
    if {item.name for item in target.iterdir()} != desired:
        raise RuntimeError("destination not exact: process may have returned before copy finished")
    if any(sha(p) != h or sha(target / p.name) != h for p, h in zip(sources, hashes, strict=True)):
        raise RuntimeError("source or destination byte verification failed")


def fixture(scope, count, size, rng):
    sources = []
    for i in range(count):
        name = scope / f"payload-{i:03}.bin"
        with name.open("xb") as stream:
            for j in range(0, size, 1 << 20):
                stream.write(rng.randbytes(min(size-j, 1 << 20)))
        sources.append(name)
    return sources


def benchmark(root, cases, repeats, pira, tera):
    report = {}
    rng = random.Random(54609)
    for name, count, size in cases:
        scope = root / name
        scope.mkdir()
        sources = fixture(scope, count, size, rng)
        hashes = [sha(source) for source in sources]
        filelist = root / (name + "-filelist.txt")
        try:
            filelist.write_text("".join(str(p) + "\r\n" for p in sources), encoding="ascii", newline="")
        except UnicodeEncodeError as error:
            raise RuntimeError("use an ASCII-only scratch path (for file-list compatibility)") from error
        samples = []
        for trial in range(repeats + 1):
            order = ["pira", "comparator"]
            rng.shuffle(order)
            pair = {}
            for mode in order:
                target = root / f"{name}-{trial}-{mode}"
                target.mkdir()
                if [sha(source) for source in sources] != hashes:
                    raise RuntimeError("input changed before measurement")
                if mode == "pira":
                    ms = pira_copy(pira, sources, target, count * size)
                else:
                    raw_ms, ms = comparator_copy(tera, filelist, target, sources, hashes, root / "program-profile")
                    pair["comparator_copy_only"] = round(raw_ms, 3)
                if mode == "pira":
                    verify_outputs(sources, target, hashes)
                if any(p.is_symlink() or not p.is_file() for p in target.iterdir()):
                    raise RuntimeError("unexpected destination item")
                for source in sources:
                    (target / source.name).unlink()
                target.rmdir()
                pair[mode] = round(ms, 3)
            if trial:
                samples.append(pair)
        report[name] = {
            "files": count, "size_per_file_bytes": size,
            "median_ms": {mode: statistics.median(pair[mode] for pair in samples) for mode in ("pira", "comparator", "comparator_copy_only")},
            "median_paired_pira_minus_comparator_ms": statistics.median(pair["pira"]-pair["comparator"] for pair in samples),
            "samples_ms": samples,
        }
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pira", type=Path, required=True)
    parser.add_argument("--comparator", type=Path, required=True)
    parser.add_argument("--scratch", type=Path, required=True, help="existing ASCII-only folder on the test volume")
    parser.add_argument("--output", type=Path, default=Path("pira-vs-comparator.json"))
    parser.add_argument("--repeats", type=int, default=9, choices=range(3, 16))
    parser.add_argument("--native-verify-observed", action="store_true", help="record only if explicitly observed separately; the scored case uses the independent SHA-256 audit")
    parser.add_argument("--comparator-version", required=True, help="version observed in Comparator About")
    args = parser.parse_args()
    if os.name != "nt":
        parser.error("real benchmark requires native Windows; compatibility layers aren't equivalent")
    pira = args.pira.resolve(strict=True)
    tera = args.comparator.resolve(strict=True)
    if not (pira.is_file() and tera.is_file()) or pira == tera:
        parser.error("supply two different existing executables")
    scratch = args.scratch.resolve(strict=True)
    if not scratch.is_dir() or not str(scratch).isascii() or shutil.disk_usage(scratch).free < (2 << 30):
        parser.error("choose an existing ASCII-only scratch path with at least 2 GiB free")
    if args.output.exists():
        parser.error("the report path already exists; choose a fresh report filename")
    root = Path(tempfile.mkdtemp(prefix="pira-copy-synthetic-", dir=scratch))
    try:
        preflight = root / "smoke"
        preflight.mkdir()
        srcs = fixture(preflight, 1, 65536, random.Random(41))
        target = preflight / "target"
        target.mkdir()
        prelist = preflight / "list.txt"
        prelist.write_text(str(srcs[0]) + "\r\n", encoding="ascii", newline="")
        comparator_copy(tera, prelist, target, srcs, [sha(srcs[0])], root / "program-profile")
        (target / srcs[0].name).unlink()
        target.rmdir()
        prelist.unlink()
        srcs[0].unlink()
        preflight.rmdir()
        # Keep external settings and real user content out of the result.
        result = {
            "system": platform.platform(),
            "pira_version": checked([pira, "--version"]).decode(errors="replace").strip(),
            "comparator_version_operator_observed": args.comparator_version,
            "exe_sha256s": {"pira": sha(pira), "comparator": sha(tera)},
            "mode": "native Windows, randomized paired runs, fresh targets on one volume, warm sources",
            "timing": "Comparator copy-only and copy plus external SHA-256 verification; Pira review plus approved built-in verified copy",
            "limitations": "External verification is not Comparator Verify. Distinct hashing, source reread, publication and durability semantics.",
            "comparator_native_verify_observed_separately": args.native_verify_observed,
            "workloads": benchmark(root, CASES, args.repeats, pira, tera),
        }
        with args.output.open("x", encoding="utf-8") as stream:
            json.dump(result, stream, indent=2)
    except BaseException:
        print(f"Stopped without a result; synthetic fixtures retained at {root}", file=sys.stderr)
        raise
    else:
        # The disposable CI runner reclaims the isolated profile and fixtures.
        print("Paired synthetic benchmark completed.")


if __name__ == "__main__":
    main()
