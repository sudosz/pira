"""Shared Debian payload layout and a streaming check for signed releases."""

import os
from pathlib import Path
import selectors
import subprocess
import tarfile
import time

BINARIES = {"usr/bin/pira", "usr/bin/pira-desktop"}
DOC = "usr/share/doc/pira"
COPIED_SOURCES = {
    "usr/share/applications/io.github.sudosz.pira.desktop": "packaging/linux/io.github.sudosz.pira.desktop",
    "usr/share/icons/hicolor/scalable/apps/io.github.sudosz.pira.svg": "packaging/linux/io.github.sudosz.pira.svg",
    **{f"{DOC}/{name}": name for name in ("README.md", "CHANGELOG.md", "LICENSE", "LICENSE-APACHE")},
    f"{DOC}/MIT-legacy.txt": "docs/licenses/MIT-legacy.txt",
    f"{DOC}/licensing.md": "docs/licensing.md",
    f"{DOC}/Inter-OFL.txt": "apps/desktop/fonts/Inter-OFL.txt",
    f"{DOC}/Vazirmatn-OFL.txt": "apps/desktop/fonts/Vazirmatn-OFL.txt",
    f"{DOC}/JetBrainsMono-OFL.txt": "apps/desktop/fonts/JetBrainsMono-OFL.txt",
}
FILES = BINARIES | COPIED_SOURCES.keys()
DIRECTORIES = {""} | {
    str(parent) for path in FILES for parent in Path(path).parents if parent != Path(".")
}
MAX_BINARY_BYTES = 128 * 1024 * 1024

MAX_NOTICE_BYTES = 64 * 1024


BLOCK = tarfile.BLOCKSIZE
ZERO = bytes(BLOCK)
CHUNK = 64 * 1024
DEADLINE_SECONDS = 30


def check_payload(stream):
    """Check a producer-format tar stream without allocating or extracting members."""
    seen = set()
    while True:
        header = stream.read(BLOCK)
        if len(header) != BLOCK:
            raise ValueError("incomplete Debian payload archive")
        if header == ZERO:
            end = stream.read(BLOCK)
            padding = stream.read(CHUNK + 1)
            if end != ZERO or len(padding) > CHUNK or any(padding):
                raise ValueError("invalid Debian payload terminator")
            break
        # Decode an individual header, never interpreting GNU/PAX extensions.
        member = tarfile.TarInfo.frombuf(header, "utf-8", "strict")
        raw = member.name
        name = "" if raw == "." else raw[2:] if raw.startswith("./") else None
        if name is None or name in seen or member.uid != 0 or member.gid != 0:
            raise ValueError("unexpected Debian payload path, owner or duplicate member")
        if member.isdir():
            if name not in DIRECTORIES or member.mode != 0o755 or member.size != 0 or member.linkname:
                raise ValueError("unexpected Debian payload directory")
        else:
            limit = MAX_BINARY_BYTES if name in BINARIES else MAX_NOTICE_BYTES
            mode = 0o755 if name in BINARIES else 0o644
            if (
                name not in FILES or member.type not in (tarfile.REGTYPE, tarfile.AREGTYPE)
                or member.linkname or member.mode != mode or not 0 < member.size <= limit
            ):
                raise ValueError("unexpected Debian payload file, mode, size or member type")
            left = member.size
            while left:
                size = min(left, CHUNK)
                if len(stream.read(size)) != size:
                    raise ValueError("truncated Debian payload member")
                left -= size
            padding_bytes = -member.size % BLOCK
            if stream.read(padding_bytes) != bytes(padding_bytes):
                raise ValueError("invalid Debian payload member padding")
        seen.add(name)
    if seen != DIRECTORIES | FILES:
        raise ValueError("Debian payload is missing required files or directories")


def check_package_payload(package):
    """Inspect the exact already hashed snapshot with a single overall deadline."""
    with subprocess.Popen(
        ["dpkg-deb", "--fsys-tarfile", package], stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, env={**os.environ, "LC_ALL": "C"},
    ) as process, selectors.DefaultSelector() as selector:
        selector.register(process.stdout, selectors.EVENT_READ)
        deadline = time.monotonic() + DEADLINE_SECONDS

        class Pipe:
            @staticmethod
            def read(size):
                data = bytearray()
                while len(data) < size:
                    left = deadline - time.monotonic()
                    if left <= 0 or not selector.select(left):
                        raise ValueError("Debian payload check timed out")
                    chunk = os.read(process.stdout.fileno(), size - len(data))
                    if not chunk:
                        break
                    data.extend(chunk)
                return data

        try:
            check_payload(Pipe())
            if process.wait(timeout=max(0, deadline - time.monotonic())):
                raise ValueError("unable to read the complete Debian payload archive")
        except (tarfile.TarError, UnicodeError) as error:
            raise ValueError("invalid Debian payload header") from error
        finally:
            if process.poll() is None:
                process.kill()
