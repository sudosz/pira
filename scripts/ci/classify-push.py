#!/usr/bin/env python3
"""Recognize documentation-only pushes; missing or uncertain evidence runs full CI."""

import re
import subprocess
import sys

DOC = re.compile(
    rb"(?:README\.md|docs/(?:[^/]+/)*[^/]+\.md|"
    rb"docs/(?:badges|brand|screenshots)/(?:[^/]+/)*[^/]+\.(?:svg|png|jpg|jpeg|webp))"
)
SHA = re.compile(r"[0-9a-f]{40}")


def docs_only(before, after):
    if any(not SHA.fullmatch(sha) or sha == "0" * 40 for sha in (before, after)):
        return False
    try:
        subprocess.run(
            ["git", "merge-base", "--is-ancestor", before, after],
            check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )
        diff = subprocess.check_output(
            ["git", "diff", "--no-renames", "--name-only", "-z", before, after, "--"],
            stderr=subprocess.DEVNULL,
        )
    except subprocess.CalledProcessError:
        return False
    return bool(diff) and all(DOC.fullmatch(path) for path in diff[:-1].split(b"\0"))


if __name__ == "__main__":
    print("true" if docs_only(*sys.argv[1:]) else "false")
