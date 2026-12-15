#!/usr/bin/env python3
"""Windows rehearsal source archive I/O without the runner's system tar."""
import argparse
from pathlib import Path, PurePosixPath
import re
import stat
import subprocess
import sys
import tarfile

ROOT = Path(__file__).resolve().parents[2]
PREFIX = "pira-source"
CONFIG = f"{PREFIX}/.cargo/config.toml"
EXACT = {f"{PREFIX}/{name}": name for name in ("Cargo.lock", "LICENSE")}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def members(archive):
    seen = set()
    for item in archive:
        parts = PurePosixPath(item.name).parts
        require(
            bool(parts) and parts[0] == PREFIX and ".." not in parts
            and "\\" not in item.name and ":" not in item.name
            and PurePosixPath(item.name).as_posix() == item.name,
            f"Unexpected source archive path: {item.name}",
        )
        require(item.isfile() or item.isdir(), f"Unexpected source archive type: {item.name}")
        require(item.name not in seen, f"Duplicate source archive entry: {item.name}")
        seen.add(item.name)
        yield item


def pack(tracked, source, output):
    with tarfile.open(tracked, "r:") as checkout, tarfile.open(output, "x:gz", compresslevel=6) as archive:
        for item in members(checkout):
            require(
                item.name != CONFIG and item.name != f"{PREFIX}/vendor"
                and not item.name.startswith(f"{PREFIX}/vendor/"),
                f"Tracked Git archive path conflicts with vendored source: {item.name}",
            )
            # Reuse Git's original bytes and modes, including executable bits.
            if item.isfile():
                with checkout.extractfile(item) as contents:
                    archive.addfile(item, contents)
            else:
                archive.addfile(item)

        def regular_only(item):
            local = source.parent.joinpath(*PurePosixPath(item.name).parts)
            reparse = getattr(local.lstat(), "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
            require(not reparse and (item.isfile() or item.isdir()), f"Unexpected vendored entry: {item.name}")
            return item

        archive.add(source / ".cargo/config.toml", arcname=CONFIG, filter=regular_only)
        archive.add(source / "vendor", arcname=f"{PREFIX}/vendor", filter=regular_only)
    print(f"Packed corresponding source with Python {sys.version.split()[0]} tarfile.")


def verify(path, commit):
    require(bool(re.fullmatch(r"[a-f0-9]{40}", commit)), "Expected a full commit SHA")
    found = set()
    vendored = False
    with tarfile.open(path, "r|gz") as archive:
        for item in members(archive):
            if item.name in EXACT or item.name == CONFIG:
                require(item.isfile(), f"Not a regular source entry: {item.name}")
                found.add(item.name)
                with archive.extractfile(item) as content:
                    data = content.read()
                if item.name == CONFIG:
                    require(b'directory = "vendor"' in data, "Missing offline Cargo vendor configuration")
                else:
                    from_git = subprocess.check_output(["git", "-C", ROOT, "show", f"{commit}:{EXACT[item.name]}"])
                    require(data == from_git, f"Wrong corresponding source: {item.name}")
            vendored |= bool(item.isfile() and re.fullmatch(rf"{PREFIX}/vendor/[^/]+/Cargo\.toml", item.name))
    require(vendored and found == EXACT.keys() | {CONFIG}, "Missing locked or vendored Cargo source")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    create = commands.add_parser("pack")
    create.add_argument("tracked", type=Path)
    create.add_argument("source", type=Path)
    create.add_argument("output", type=Path)
    inspect = commands.add_parser("verify")
    inspect.add_argument("archive", type=Path)
    inspect.add_argument("commit")
    args = parser.parse_args()
    if args.command == "pack":
        pack(args.tracked, args.source, args.output)
    else:
        verify(args.archive, args.commit)


if __name__ == "__main__":
    main()
