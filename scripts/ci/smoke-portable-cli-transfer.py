#!/usr/bin/env python3
"""Exercise a real packaged Pira CLI in disposable directories, not an installer."""

import argparse
import json
from pathlib import Path
import re
import subprocess
import tempfile


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def run(cli, work, *argv, code=0):
    result = subprocess.run(
        [str(cli), *map(str, argv)],
        cwd=work,
        capture_output=True,
        encoding="utf-8",
        timeout=20,
        check=False,
    )
    require(
        result.returncode == code,
        f"{argv[0]}: expected exit {code}, got {result.returncode}: {result.stderr.strip()}",
    )
    return result


def files(directory):
    return {path.name: path.read_bytes() for path in directory.iterdir()}


def approval(review, occupied, paths, dest, contents):
    rows = review["files"]
    require(len(rows) == len(paths), "Review file count differs from the selection")
    for row, path, exists in zip(rows, paths, occupied):
        require(
            Path(row["source"]).name == path.name
            and Path(row["destination"]).name == path.name
            and row["bytes"] == len(contents[path.name])
            and row["destination_exists_at_review"] is exists
            and Path(row["source"]).samefile(path)
            and Path(row["destination"]).parent.samefile(dest),
            f"Review did not preserve the exact selected pair for {path.name}",
        )
    token = review["approval"]
    require(re.fullmatch(r"[0-9a-f]{64}", token), "No usable approval in the review")
    return token


def smoke(cli, work):
    source = work / "source folder"
    dest = work / "destination folder"
    source.mkdir()
    dest.mkdir()
    contents = {
        "گزارش & (2026).txt": b"\x00Pira fixture A\xff\n",
        "literal %1 and spaces.txt": b"Pira fixture B with different bytes\r\n",
    }
    paths = []
    for name, payload in contents.items():
        paths.append(source / name)
        paths[-1].write_bytes(payload)
    copy = ("copy-files", dest, *paths)
    first = approval(json.loads(run(cli, work, *copy).stdout), [False, False], paths, dest, contents)
    require(not files(dest), "Read-only review wrote to the destination")

    occupied = {paths[0].name: b"Existing destination must stay untouched"}
    (dest / paths[0].name).write_bytes(occupied[paths[0].name])
    stale = run(cli, work, *copy, "--approve", first, code=1)
    require(
        "copy approval does not match this review" in stale.stderr and not stale.stdout,
        "A stale approval was not rejected before a copy report",
    )
    require(files(dest) == occupied, "Rejected approval changed the destination")

    second = approval(json.loads(run(cli, work, *copy).stdout), [True, False], paths, dest, contents)
    require(files(dest) == occupied, "Second review changed the occupied destination")
    report = json.loads(run(cli, work, *copy, "--approve", second, code=1).stdout)
    rows = report["files"]
    require(
        [row["status"] for row in rows] == ["destination_exists", "copied"],
        "Incorrect partial-copy outcomes or order",
    )
    for row, path in zip(rows, paths):
        reported_source = Path(row["file"]["source"])
        reported_dest = Path(row["file"]["destination"])
        require(
            reported_source.name == path.name
            and reported_source.samefile(path)
            and reported_dest.name == path.name
            and reported_dest.samefile(dest / path.name),
            "Transfer receipt changed the reviewed paths",
        )
    require(report["copied_bytes"] == len(contents[paths[1].name]), "Bad copied byte count")
    expected = {**occupied, paths[1].name: contents[paths[1].name]}
    require(files(source) == contents, "Packaged copy changed a source file")
    require(files(dest) == expected, "Packaged copy changed occupied bytes or left unexpected files")

    equal = json.loads(run(cli, work, "verify-files", paths[1], dest / paths[1].name).stdout)
    different = json.loads(
        run(cli, work, "verify-files", paths[0], dest / paths[0].name, code=1).stdout
    )
    require(equal["matches"] is True and different["matches"] is False, "Bad verification receipt")
    require(files(source) == contents and files(dest) == expected, "Verification changed fixture bytes")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    args = parser.parse_args()
    cli = args.cli.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="pira-portable-transfer-") as work:
        smoke(cli, Path(work).resolve())
    print("Packaged CLI passed review, stale approval, no overwrite and Verify smoke.")


if __name__ == "__main__":
    main()
