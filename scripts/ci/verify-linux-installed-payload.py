#!/usr/bin/env python3
"""Read-only comparison of installed files to a verified Debian archive."""

import os
from pathlib import Path
import stat
import subprocess
import sys
import tarfile

FILES = (
    "usr/bin/pira",
    "usr/bin/pira-desktop",
    "usr/share/applications/io.github.sudosz.pira.desktop",
    "usr/share/icons/hicolor/scalable/apps/io.github.sudosz.pira.svg",
)
CHUNK = 64 * 1024


def compare_member(archive, member, installed):
    source = archive.extractfile(member)
    if source is None:
        raise ValueError(f"Unreadable package member: {member.name}")
    # Do not follow a replacement symlink or block on a replacement FIFO.
    with source, os.fdopen(os.open(installed, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as target:
        info = os.fstat(target.fileno())
        if not stat.S_ISREG(info.st_mode) or info.st_size != member.size:
            raise ValueError(f"Installed type or size does not match package: {installed}")
        while chunk := source.read(CHUNK):
            if target.read(len(chunk)) != chunk:
                raise ValueError(f"Installed bytes do not match package: {installed}")
        if target.read(1):
            raise ValueError(f"Installed bytes do not match package: {installed}")


def compare_stream(stream, root):
    expected = {f"./{name}": root / name for name in FILES}
    seen = set()
    with tarfile.open(fileobj=stream, mode="r|") as archive:
        for member in archive:
            installed = expected.get(member.name)
            if installed is None:
                continue
            if (
                member.name in seen
                or member.type not in (tarfile.REGTYPE, tarfile.AREGTYPE)
                or member.sparse is not None
                or member.size <= 0
            ):
                raise ValueError(f"Repeated or invalid package member: {member.name}")
            seen.add(member.name)
            compare_member(archive, member, installed)
    if missing := expected.keys() - seen:
        raise ValueError(f"Missing required package members: {', '.join(sorted(missing))}")


def verify(package, installed_root):
    with subprocess.Popen(
        ["dpkg-deb", "--fsys-tarfile", str(package.resolve(strict=True))], stdout=subprocess.PIPE
    ) as process:
        assert process.stdout is not None
        try:
            compare_stream(process.stdout, installed_root)
            # tarfile stops at archive EOF; still observe dpkg-deb's exit status.
            while process.stdout.read(CHUNK):
                pass
        except BaseException:
            process.terminate()
            raise
        if process.wait() != 0:
            raise ValueError("Cannot read the complete Debian payload.")


if __name__ == "__main__":
    try:
        if len(sys.argv) != 3:
            raise ValueError("Usage: verify-linux-installed-payload.py DEB INSTALLED_ROOT")
        verify(Path(sys.argv[1]), Path(sys.argv[2]))
    except (OSError, ValueError, tarfile.TarError) as error:
        sys.exit(str(error))
