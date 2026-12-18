#!/usr/bin/env python3
"""Refuse private notes in first-party files destined for sharing."""
import argparse
import re
import subprocess
import sys
import tarfile
from pathlib import PurePosixPath

PRIVATE = {"knowledge_base.md", "docs/status.md"}
FULL = re.compile(r"[a-f0-9]{40}")


def git(*args):
    return subprocess.check_output(["git", *args])


def reject(paths):
    for path in paths:
        if path.casefold() in PRIVATE:
            raise ValueError(f"Private document would be shared: {path}")


def git_paths(*args):
    return (x.decode("utf-8", "surrogateescape") for x in git(*args).split(b"\0") if x)


def tree(ref):
    reject(git_paths("ls-tree", "-r", "-z", "--name-only", ref))


def outgoing(base, tip):
    if not FULL.fullmatch(base) or not FULL.fullmatch(tip):
        raise ValueError("Provide full base and tip commit hashes")
    git("merge-base", "--is-ancestor", base, tip)
    shallow = set()
    if git("rev-parse", "--is-shallow-repository").strip() == b"true":
        from pathlib import Path
        shallow = set(Path(git("rev-parse", "--git-path", "shallow").decode().strip()).read_text().split())
    pending = git("rev-list", f"{base}..{tip}").decode().split()
    if shallow.intersection(pending):
        raise ValueError("Outgoing history is shallow; fetch all outgoing parents")
    for commit in pending:
        tree(commit)
    tree(tip)


def archive(src):
    with tarfile.open(fileobj=src, mode="r|", ignore_zeros=True) as archive_file:
        for entry in archive_file:
            path = PurePosixPath(entry.name)
            parts = path.parts
            if not parts or parts[0] != "pira-source" or ".." in parts:
                raise ValueError("Unexpected path in corresponding source")
            reject(["/".join(parts[1:])])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    choices = parser.add_subparsers(dest="command", required=True)
    t = choices.add_parser("tree")
    t.add_argument("ref", choices=["HEAD"])
    r = choices.add_parser("range")
    r.add_argument("base")
    r.add_argument("tip")
    choices.add_parser("index")
    choices.add_parser("archive")
    args = parser.parse_args()
    try:
        if args.command == "tree":
            tree(args.ref)
        elif args.command == "range":
            outgoing(args.base, args.tip)
        elif args.command == "index":
            reject(git_paths("ls-files", "-z"))
        else:
            archive(sys.stdin.buffer)
    except (ValueError, subprocess.CalledProcessError, tarfile.TarError, OSError) as error:
        print(error, file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
